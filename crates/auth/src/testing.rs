//! Test-only helpers, compiled under feature `fake-endpoints` (never in a release build of the CLI or the
//! shell): a plaintext credential store and a simulated browser.

use std::fmt::Write as _;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use url::Url;
use whosmailing_net::{Endpoints, LOOPBACK_ADDR, Secret};

use crate::email::AccountEmail;
use crate::error::{AuthError, KeyringProblem, RedirectProblem};
use crate::http;
use crate::store::{CredentialStore, MAX_TOKEN_BYTES, check_storable, is_valid_token_text};

/// File extension of a stored token.
const TOKEN_FILE_EXTENSION: &str = "token";
/// Budget of the simulated browser's requests.
const BROWSER_TIMEOUT: Duration = Duration::from_secs(15);
/// The only scheme the simulated browser follows to the loopback listener.
const LOOPBACK_SCHEME: &str = "http";

/// Serializes every file operation of every [`PlaintextFileStore`] in the process: the engine and a test may
/// hold separate instances on one directory, and two concurrent `remove_file` of one file can both succeed on
/// Windows, so `delete` would report twice that it deleted the entry.
static FILE_OPS: Mutex<()> = Mutex::new(());

/// Takes [`FILE_OPS`]; a poisoned lock (a panic in another test) is recovered, the guarded data is `()`.
fn lock_files() -> MutexGuard<'static, ()> {
    FILE_OPS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A credential store that writes the refresh token in clear text, one file per account, in a directory chosen
/// by the test. It exists only so that out-of-process tests (the CLI) can keep credentials between runs; the
/// real application never has it.
///
/// The file name is the lowercase hex of the address, so no address can name a path outside the directory.
#[derive(Debug)]
pub struct PlaintextFileStore {
    dir: PathBuf,
}

impl PlaintextFileStore {
    /// A store rooted at `dir`. No I/O: the directory is created by the first `set`.
    pub fn new(dir: impl Into<PathBuf>) -> PlaintextFileStore {
        PlaintextFileStore { dir: dir.into() }
    }

    /// The directory holding the files.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path_of(&self, account: &AccountEmail) -> PathBuf {
        let mut name =
            String::with_capacity(account.as_str().len() * 2 + TOKEN_FILE_EXTENSION.len() + 1);
        for byte in account.as_str().bytes() {
            // Writing to a `String` cannot fail.
            let _ = write!(name, "{byte:02x}");
        }
        name.push('.');
        name.push_str(TOKEN_FILE_EXTENSION);
        self.dir.join(name)
    }
}

fn io_failure() -> AuthError {
    AuthError::Keyring(KeyringProblem::Other)
}

impl CredentialStore for PlaintextFileStore {
    fn kind(&self) -> &'static str {
        "plaintext-test-file"
    }

    fn get(&self, account: &AccountEmail) -> Result<Option<Secret>, AuthError> {
        let _guard = lock_files();
        let file = match fs::File::open(self.path_of(account)) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(io_failure()),
        };
        let mut text = String::new();
        file.take(MAX_TOKEN_BYTES as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|_| AuthError::Keyring(KeyringProblem::BadValue))?;
        if is_valid_token_text(&text) {
            Ok(Some(Secret::new(text)))
        } else {
            Err(AuthError::Keyring(KeyringProblem::BadValue))
        }
    }

    fn set(&self, account: &AccountEmail, refresh_token: &Secret) -> Result<(), AuthError> {
        check_storable(refresh_token)?;
        let _guard = lock_files();
        fs::create_dir_all(&self.dir).map_err(|_| io_failure())?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(self.path_of(account))
            .map_err(|_| io_failure())?;
        file.write_all(refresh_token.expose().as_bytes())
            .map_err(|_| io_failure())
    }

    fn delete(&self, account: &AccountEmail) -> Result<bool, AuthError> {
        let _guard = lock_files();
        let path = self.path_of(account);
        // Existence is checked under the lock, so exactly one of several concurrent deletes sees the file.
        if !path.try_exists().map_err(|_| io_failure())? {
            return Ok(false);
        }
        match fs::remove_file(path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(_) => Err(io_failure()),
        }
    }
}

/// Plays the user's browser against the fake authorization endpoint: requests `auth_url` over the fake's TLS
/// (the same validation as production), follows its redirect to the loopback listener, and then the
/// listener's redirect to `/done`, as a real browser would.
///
/// The redirect is followed only to `http://127.0.0.1:<port>/...`; any other target is refused. A fake that
/// never redirects (`Consent::NeverRedirect`) ends the call with `Ok(())` and nothing else is requested. The
/// last request (`/done`) is best effort: the listener may already be closed.
///
/// Input: the authorization URL of a pending login and the fake endpoints. Errors: `Network(..)` when the
/// fake or the listener cannot be reached, `Redirect(Malformed)` for a redirect target that is not the
/// loopback listener.
pub async fn simulate_consent(auth_url: &Url, endpoints: &Endpoints) -> Result<(), AuthError> {
    let client = reqwest::Client::builder()
        .tls_backend_preconfigured((*endpoints.tls()).clone())
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(BROWSER_TIMEOUT)
        .build()
        .map_err(|_| AuthError::Internal("simulated browser could not be built"))?;

    let Some(callback) = get_redirect(&client, auth_url).await? else {
        return Ok(());
    };
    require_loopback(&callback)?;

    let Some(done) = get_redirect(&client, &callback).await? else {
        return Ok(());
    };
    require_loopback(&done)?;
    // The page after the exchange: the flow may be over and the listener closed, which is not a failure.
    let _ = get_redirect(&client, &done).await;
    Ok(())
}

/// One `GET`; the body is read (bounded) and dropped. Output: the redirect target, if the answer is a `3xx`
/// with a usable `Location`.
async fn get_redirect(client: &reqwest::Client, url: &Url) -> Result<Option<Url>, AuthError> {
    let response = client
        .get(url.clone())
        .send()
        .await
        .map_err(|e| AuthError::Network(http::classify(&e)))?;
    let (status, headers, _body) = http::read_bounded(response).await?;
    let location = headers
        .get(reqwest::header::LOCATION)
        .and_then(|value| value.to_str().ok());
    Ok(resolve_redirect(status, location, url))
}

/// The redirect target of an answer, resolved against the request URL.
fn resolve_redirect(
    status: reqwest::StatusCode,
    location: Option<&str>,
    base: &Url,
) -> Option<Url> {
    if !status.is_redirection() {
        return None;
    }
    base.join(location?).ok()
}

fn require_loopback(url: &Url) -> Result<(), AuthError> {
    let host_ok = url.host_str() == Some(LOOPBACK_ADDR.to_string().as_str());
    if url.scheme() == LOOPBACK_SCHEME && host_ok {
        Ok(())
    } else {
        Err(AuthError::Redirect(RedirectProblem::Malformed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(address: &str) -> AccountEmail {
        AccountEmail::parse(address).expect("valid address")
    }

    #[test]
    fn plaintext_store_round_trip_in_a_temp_directory() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = PlaintextFileStore::new(dir.path().join("nested").join("credentials"));
        let me = account("me@gmail.com");
        assert_eq!(store.kind(), "plaintext-test-file");
        assert!(store.get(&me).expect("get").is_none());
        store.set(&me, &Secret::new("1//xabc")).expect("set");
        assert!(
            store
                .get(&me)
                .expect("get")
                .is_some_and(|s| s.ct_eq("1//xabc"))
        );
        store.set(&me, &Secret::new("1//xdef")).expect("overwrite");
        assert!(
            store
                .get(&me)
                .expect("get")
                .is_some_and(|s| s.ct_eq("1//xdef"))
        );
        assert!(store.delete(&me).expect("delete"));
        assert!(!store.delete(&me).expect("delete again"));
        assert!(store.get(&me).expect("get").is_none());
    }

    #[test]
    fn concurrent_deletes_of_one_entry_report_exactly_one_true() {
        let dir = tempfile::tempdir().expect("temp dir");
        let me = account("me@gmail.com");
        for _ in 0..50 {
            PlaintextFileStore::new(dir.path())
                .set(&me, &Secret::new("1//xabc"))
                .expect("set");
            let barrier = std::sync::Barrier::new(8);
            let deleted = std::thread::scope(|scope| {
                let handles: Vec<_> = (0..8)
                    .map(|_| {
                        scope.spawn(|| {
                            // Separate instances on one directory, as the engine and a test hold them.
                            let store = PlaintextFileStore::new(dir.path());
                            barrier.wait();
                            store.delete(&me).expect("delete")
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().expect("thread"))
                    .filter(|&b| b)
                    .count()
            });
            assert_eq!(deleted, 1);
        }
    }

    #[test]
    fn an_address_cannot_name_a_path_outside_the_directory() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = PlaintextFileStore::new(dir.path());
        let hostile = account("a/b/c@example.org");
        let path = store.path_of(&hostile);
        assert_eq!(path.parent(), Some(dir.path()));
        let name = path.file_name().and_then(|n| n.to_str()).expect("name");
        let stem = name.strip_suffix(".token").expect("token extension");
        assert!(stem.bytes().all(|b| b.is_ascii_hexdigit()));
        store.set(&hostile, &Secret::new("token")).expect("set");
        assert!(path.is_file());
    }

    #[test]
    fn a_corrupt_file_is_a_bad_value_not_a_token() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = PlaintextFileStore::new(dir.path());
        let me = account("me@gmail.com");
        for content in ["", "has space", "line\nbreak"] {
            fs::write(store.path_of(&me), content).expect("write");
            assert!(matches!(
                store.get(&me),
                Err(AuthError::Keyring(KeyringProblem::BadValue))
            ));
        }
        fs::write(store.path_of(&me), "a".repeat(5000)).expect("write");
        assert!(matches!(
            store.get(&me),
            Err(AuthError::Keyring(KeyringProblem::BadValue))
        ));
    }

    #[test]
    fn redirect_targets_are_resolved_and_checked() {
        let base = Url::parse("https://127.0.0.1:9/o/oauth2/v2/auth").expect("URL");
        let found = reqwest::StatusCode::FOUND;
        let target = resolve_redirect(found, Some("http://127.0.0.1:5000/callback?code=c"), &base)
            .expect("redirect");
        assert!(require_loopback(&target).is_ok());
        // A relative target is resolved against the request: here on the fake's own host (not loopback http).
        let relative = resolve_redirect(found, Some("/done"), &base).expect("redirect");
        assert!(matches!(
            require_loopback(&relative),
            Err(AuthError::Redirect(RedirectProblem::Malformed))
        ));

        let elsewhere =
            resolve_redirect(found, Some("http://evil.example/callback"), &base).expect("redirect");
        assert!(matches!(
            require_loopback(&elsewhere),
            Err(AuthError::Redirect(RedirectProblem::Malformed))
        ));
        let https_loopback =
            resolve_redirect(found, Some("https://127.0.0.1:5000/callback"), &base)
                .expect("redirect");
        assert!(require_loopback(&https_loopback).is_err());

        assert!(
            resolve_redirect(
                reqwest::StatusCode::OK,
                Some("http://127.0.0.1:5000/"),
                &base
            )
            .is_none()
        );
        assert!(resolve_redirect(found, None, &base).is_none());
    }
}
