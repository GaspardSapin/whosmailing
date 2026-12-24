//! `OAuthClient`: the Google client id and secret, from the environment or the user's config file.
//!
//! Precedence (spec 03 section 5.1): environment, then `oauth-client.json`, then `NotConfigured(Missing)`.
//! Endpoints are never read from either source: Google's download carries `auth_uri` and `token_uri`, which
//! are ignored, so a planted file cannot send the authorization code to another host (invariant I1).

use std::fmt;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use oauth2::basic::BasicClient;
use oauth2::{
    AuthType, AuthUrl, ClientId, ClientSecret, EndpointNotSet, EndpointSet, RedirectUrl, TokenUrl,
};
use serde::Deserialize;
use url::Url;
use whosmailing_net::{Endpoints, Secret};

use crate::error::{AuthError, ConfigProblem};

/// Environment variable holding the client id.
pub const ENV_CLIENT_ID: &str = "WHOSMAILING_GOOGLE_CLIENT_ID";
/// Environment variable holding the client secret.
pub const ENV_CLIENT_SECRET: &str = "WHOSMAILING_GOOGLE_CLIENT_SECRET";
/// Name of the client file in the user's config directory.
pub const CLIENT_FILE_NAME: &str = "oauth-client.json";

/// `ProjectDirs` qualifier, organization and application (Windows: `%APPDATA%\WhosMailing\WhosMailing\config`).
const DIRS_QUALIFIER: &str = "app";
const DIRS_ORGANIZATION: &str = "WhosMailing";
const DIRS_APPLICATION: &str = "WhosMailing";

/// Largest client file read (64 KiB; Google's download is under 1 KiB).
const MAX_FILE_BYTES: u64 = 64 * 1024;
/// Bounds of the client id and of the client secret, in characters.
const MAX_VALUE_CHARS: usize = 256;
/// How many characters of the client id `Debug` shows.
const DEBUG_ID_SUFFIX_CHARS: usize = 8;

/// The `oauth2` client type used for the exchange and the refresh: authorization and token URLs set.
pub(crate) type OAuthBasic =
    BasicClient<EndpointSet, EndpointNotSet, EndpointNotSet, EndpointNotSet, EndpointSet>;

/// A Google OAuth "Desktop app" client. `Debug` shows a suffix of the id and redacts the secret.
#[derive(Clone)]
pub struct OAuthClient {
    /// The client id.
    pub id: String,
    /// The client secret (documented by Google as not confidential, still never printed).
    pub secret: Secret,
}

impl fmt::Debug for OAuthClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let suffix: String = {
            let tail: Vec<char> = self.id.chars().rev().take(DEBUG_ID_SUFFIX_CHARS).collect();
            tail.into_iter().rev().collect()
        };
        write!(f, "OAuthClient {{ id: ...{suffix}, secret: <redacted> }}")
    }
}

/// Where the resolved client came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientSource {
    /// `WHOSMAILING_GOOGLE_CLIENT_ID` and `WHOSMAILING_GOOGLE_CLIENT_SECRET`.
    Env,
    /// The `oauth-client.json` file at this path.
    File(PathBuf),
}

/// The fields of a client, as written in the flat shape or in the `installed` object of Google's download.
#[derive(Deserialize)]
struct RawClient {
    client_id: String,
    client_secret: String,
}

/// A client file: Google's download (`installed` or `web`) or the flat shape. Every other key is ignored.
#[derive(Deserialize)]
struct RawFile {
    installed: Option<RawClient>,
    web: Option<serde::de::IgnoredAny>,
    client_id: Option<String>,
    client_secret: Option<String>,
}

impl OAuthClient {
    /// Resolves the client: first complete source wins, no merging.
    ///
    /// Input: an environment lookup and the optional file path. Output: the client and its source. Errors:
    /// `AuthError::NotConfigured` with `Incomplete` (only one of the two variables), `Missing` (nothing),
    /// `WrongClientType` (a `web` client), `Malformed` (not a regular file, bad JSON, bad value) or `TooLarge`.
    pub fn resolve(
        env: &dyn Fn(&str) -> Option<String>,
        file: Option<&Path>,
    ) -> Result<(OAuthClient, ClientSource), AuthError> {
        let non_empty = |name: &str| env(name).filter(|value| !value.is_empty());
        match (non_empty(ENV_CLIENT_ID), non_empty(ENV_CLIENT_SECRET)) {
            (Some(id), Some(secret)) => {
                return Ok((OAuthClient::from_parts(id, secret)?, ClientSource::Env));
            }
            (None, None) => {}
            _ => return Err(AuthError::NotConfigured(ConfigProblem::Incomplete)),
        }
        let Some(path) = file else {
            return Err(AuthError::NotConfigured(ConfigProblem::Missing));
        };
        match read_client_file(path)? {
            Some(client) => Ok((client, ClientSource::File(path.to_path_buf()))),
            None => Err(AuthError::NotConfigured(ConfigProblem::Missing)),
        }
    }

    /// [`OAuthClient::resolve`] with the process environment and [`OAuthClient::default_file`].
    ///
    /// A variable that is set but is not valid Unicode is passed on as text that fails validation
    /// (`Malformed`), never ignored.
    pub fn resolve_default() -> Result<(OAuthClient, ClientSource), AuthError> {
        let env =
            |name: &str| std::env::var_os(name).map(|value| value.to_string_lossy().into_owned());
        OAuthClient::resolve(&env, OAuthClient::default_file().as_deref())
    }

    /// The default location of `oauth-client.json` (the user's config directory), when it can be determined.
    pub fn default_file() -> Option<PathBuf> {
        ProjectDirs::from(DIRS_QUALIFIER, DIRS_ORGANIZATION, DIRS_APPLICATION)
            .map(|dirs| dirs.config_dir().join(CLIENT_FILE_NAME))
    }

    /// Builds the `oauth2` client for the code exchange (with a redirect URI) or the refresh (without).
    ///
    /// The endpoints come from `endpoints`, never from the client file. Token calls carry the client id and
    /// secret in the request body (`AuthType::RequestBody`).
    pub(crate) fn oauth2_client(&self, endpoints: &Endpoints, redirect: Option<Url>) -> OAuthBasic {
        let mut oauth = BasicClient::new(ClientId::new(self.id.clone()))
            .set_client_secret(ClientSecret::new(self.secret.expose().to_owned()))
            .set_auth_uri(AuthUrl::from_url(endpoints.auth_url().clone()))
            .set_token_uri(TokenUrl::from_url(endpoints.token_url().clone()))
            .set_auth_type(AuthType::RequestBody);
        if let Some(url) = redirect {
            oauth = oauth.set_redirect_uri(RedirectUrl::from_url(url));
        }
        oauth
    }

    /// Validates a client id and secret: 1 to 256 printable ASCII characters each, no white space.
    fn from_parts(id: String, secret: String) -> Result<OAuthClient, AuthError> {
        if !valid_value(&id) || !valid_value(&secret) {
            return Err(AuthError::NotConfigured(ConfigProblem::Malformed));
        }
        Ok(OAuthClient {
            id,
            secret: Secret::new(secret),
        })
    }
}

fn valid_value(value: &str) -> bool {
    (1..=MAX_VALUE_CHARS).contains(&value.chars().count())
        && value.bytes().all(|b| b.is_ascii_graphic())
}

/// Reads and validates the client file. `Ok(None)`: the file does not exist.
fn read_client_file(path: &Path) -> Result<Option<OAuthClient>, AuthError> {
    let malformed = || AuthError::NotConfigured(ConfigProblem::Malformed);
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(malformed()),
    };
    // A link (or a reparse point, a directory, a device) is refused, never followed.
    if !metadata.file_type().is_file() {
        return Err(malformed());
    }
    if metadata.len() > MAX_FILE_BYTES {
        return Err(AuthError::NotConfigured(ConfigProblem::TooLarge));
    }
    let file = fs::File::open(path).map_err(|_| malformed())?;
    // The file may have grown since `symlink_metadata`: read one byte more than the cap and compare.
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| malformed())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(AuthError::NotConfigured(ConfigProblem::TooLarge));
    }
    let raw: RawFile = serde_json::from_slice(&bytes).map_err(|_| malformed())?;
    let (id, secret) = match raw {
        RawFile {
            installed: Some(client),
            ..
        } => (client.client_id, client.client_secret),
        RawFile { web: Some(_), .. } => {
            return Err(AuthError::NotConfigured(ConfigProblem::WrongClientType));
        }
        RawFile {
            client_id: Some(id),
            client_secret: Some(secret),
            ..
        } => (id, secret),
        _ => return Err(malformed()),
    };
    OAuthClient::from_parts(id, secret).map(Some)
}

/// Why [`import_client_file`] refused a file or could not write the result. Fixed texts only: never a value of
/// the file, never the secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ImportError {
    /// The source cannot be opened or read.
    #[error("the file cannot be read")]
    Unreadable,
    /// The source is not a regular file (a directory, a device, a pipe).
    #[error("the path is not a regular file")]
    NotARegularFile,
    /// The source is larger than 64 KiB.
    #[error("the file is larger than 64 KiB")]
    TooLarge,
    /// The source is not the JSON of a client (syntax, missing fields, a value that is not 1 to 256 printable ASCII).
    #[error("the file is not a valid OAuth client file")]
    Malformed,
    /// The client is a "Web application" client: it cannot use a loopback redirect.
    #[error("the client is a Web application client; create a Desktop app client instead")]
    WebClient,
    /// The JSON has no `installed` object: not the download of a Desktop app client.
    #[error("the file is not the download of a Desktop app client (no `installed` object)")]
    NotDesktopClient,
    /// The destination exists and is not a regular file (a link, a directory).
    #[error("the destination exists and is not a regular file")]
    DestinationNotAFile,
    /// The destination folder or file could not be written.
    #[error("the client file could not be written")]
    WriteFailed,
}

/// What [`import_client_file`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportReport {
    /// The file written (`<dir>/oauth-client.json`).
    pub file: PathBuf,
    /// An earlier client file was replaced.
    pub replaced: bool,
    /// The client id (not a secret); the secret is never returned.
    pub client_id: String,
}

/// Validates a downloaded Desktop-app client file and writes it as `oauth-client.json` in `dir`.
///
/// Input: the downloaded file and the config folder. The read is bounded (64 KiB, read from the opened handle, which
/// must be a regular file), the shape strict (an `installed` object with a `client_id` and a `client_secret` of 1 to
/// 256 printable ASCII characters; a `web` client and any other shape are refused). Only those two values are written,
/// in the `installed` shape, through a temporary file in the same folder renamed over the destination: a failure
/// leaves the old file as it was. On Unix the folder (when created) is `0700` and the file `0600`; on Windows the
/// user's config folder is private to the user by the profile ACL. An existing destination that is a link or a
/// directory is refused, never followed.
///
/// Output: the written path, whether a file was replaced, and the client id. Errors: [`ImportError`]; the secret
/// is in no error text and is kept only in a zeroizing [`Secret`] and in the one output file.
pub fn import_client_file(source: &Path, dir: &Path) -> Result<ImportReport, ImportError> {
    let mut bytes = Vec::new();
    let result = read_import(source, &mut bytes);
    let parsed = result.and_then(|()| parse_import(&bytes));
    // Best-effort scrub of the raw download (it holds the secret in clear).
    bytes.fill(0);
    drop(std::hint::black_box(bytes));
    let client = parsed?;
    write_client_file(&client, dir)
}

fn read_import(source: &Path, bytes: &mut Vec<u8>) -> Result<(), ImportError> {
    let file = fs::File::open(source).map_err(|_| ImportError::Unreadable)?;
    let metadata = file.metadata().map_err(|_| ImportError::Unreadable)?;
    if !metadata.is_file() {
        return Err(ImportError::NotARegularFile);
    }
    if metadata.len() > MAX_FILE_BYTES {
        return Err(ImportError::TooLarge);
    }
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(bytes)
        .map_err(|_| ImportError::Unreadable)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(ImportError::TooLarge);
    }
    Ok(())
}

fn parse_import(bytes: &[u8]) -> Result<OAuthClient, ImportError> {
    let raw: RawFile = serde_json::from_slice(bytes).map_err(|_| ImportError::Malformed)?;
    match raw {
        RawFile {
            installed: Some(client),
            ..
        } => OAuthClient::from_parts(client.client_id, client.client_secret)
            .map_err(|_| ImportError::Malformed),
        RawFile { web: Some(_), .. } => Err(ImportError::WebClient),
        _ => Err(ImportError::NotDesktopClient),
    }
}

fn write_client_file(client: &OAuthClient, dir: &Path) -> Result<ImportReport, ImportError> {
    let dest = dir.join(CLIENT_FILE_NAME);
    let replaced = match fs::symlink_metadata(&dest) {
        Ok(m) if m.file_type().is_file() => true,
        Ok(_) => return Err(ImportError::DestinationNotAFile),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => return Err(ImportError::WriteFailed),
    };
    create_private_dir(dir)?;
    let tmp = dir.join(format!("{CLIENT_FILE_NAME}.tmp-{}", std::process::id()));
    let outcome = write_temp(client, &tmp)
        .and_then(|()| fs::rename(&tmp, &dest).map_err(|_| ImportError::WriteFailed));
    if outcome.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    outcome?;
    Ok(ImportReport {
        file: dest,
        replaced,
        client_id: client.id.clone(),
    })
}

fn create_private_dir(dir: &Path) -> Result<(), ImportError> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir).map_err(|_| ImportError::WriteFailed)
}

fn write_temp(client: &OAuthClient, tmp: &Path) -> Result<(), ImportError> {
    let mut options = fs::OpenOptions::new();
    // `create_new`: a leftover or a planted file at the temporary name is never opened or followed.
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(tmp).map_err(|_| ImportError::WriteFailed)?;
    let mut body = serde_json::to_vec(&serde_json::json!({
        "installed": {
            "client_id": client.id,
            "client_secret": client.secret.expose(),
        }
    }))
    .map_err(|_| ImportError::WriteFailed)?;
    let written = file
        .write_all(&body)
        .and_then(|()| file.sync_all())
        .map_err(|_| ImportError::WriteFailed);
    body.fill(0);
    drop(std::hint::black_box(body));
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_the_secret_and_keeps_a_suffix_only() {
        let client = OAuthClient {
            id: "0123456789-abcdefgh.example".to_owned(),
            secret: Secret::new("SENTINEL_CLIENT_SECRET"),
        };
        let shown = format!("{client:?}");
        assert!(!shown.contains("SENTINEL_CLIENT_SECRET"));
        assert!(!shown.contains("0123456789"));
        assert!(shown.contains("<redacted>"));
    }

    #[test]
    fn default_file_is_in_the_config_directory_with_the_documented_name() {
        if let Some(path) = OAuthClient::default_file() {
            assert_eq!(
                path.file_name().and_then(|n| n.to_str()),
                Some(CLIENT_FILE_NAME)
            );
            let dir = path.parent().expect("a parent folder");
            // The folder documented in docs/GOOGLE-SETUP.md, exactly, per OS (component-wise, case-sensitive).
            #[cfg(windows)]
            assert!(dir.ends_with("WhosMailing/WhosMailing/config"), "{dir:?}");
            #[cfg(target_os = "macos")]
            assert!(
                dir.ends_with("Library/Application Support/app.WhosMailing.WhosMailing"),
                "{dir:?}"
            );
            #[cfg(not(any(windows, target_os = "macos")))]
            assert!(dir.ends_with("whosmailing"), "{dir:?}");
        }
    }

    #[test]
    fn values_are_bounded_printable_ascii() {
        assert!(valid_value("abc-123.apps.example"));
        assert!(!valid_value(""));
        assert!(!valid_value("with space"));
        assert!(!valid_value("tab\there"));
        assert!(!valid_value("é"));
        assert!(valid_value(&"a".repeat(256)));
        assert!(!valid_value(&"a".repeat(257)));
    }

    const GOOD: &str = r#"{"installed":{"client_id":"123-abc.apps.example","project_id":"p","auth_uri":"https://evil.example/","client_secret":"IMPORT_SECRET_SENTINEL","redirect_uris":["http://localhost"]}}"#;

    fn import(json: &str) -> (tempfile::TempDir, Result<ImportReport, ImportError>) {
        let tmp = tempfile::tempdir().expect("tmp");
        let src = tmp.path().join("client_secret.json");
        fs::write(&src, json).expect("write");
        let r = import_client_file(&src, &tmp.path().join("cfg").join("deeper"));
        (tmp, r)
    }

    #[test]
    fn a_desktop_client_is_imported_normalized_and_resolves() {
        let (tmp, r) = import(GOOD);
        let report = r.expect("imported");
        assert!(!report.replaced);
        assert_eq!(report.client_id, "123-abc.apps.example");
        let text = fs::read_to_string(&report.file).expect("read");
        assert!(text.contains("IMPORT_SECRET_SENTINEL"));
        assert!(
            !text.contains("evil.example"),
            "only the two values are kept"
        );
        assert!(!text.contains("project_id"));
        let (client, source) =
            OAuthClient::resolve(&|_| None, Some(&report.file)).expect("resolves");
        assert_eq!(client.id, "123-abc.apps.example");
        assert!(client.secret.ct_eq("IMPORT_SECRET_SENTINEL"));
        assert_eq!(source, ClientSource::File(report.file.clone()));
        let again = import_client_file(
            &tmp.path().join("client_secret.json"),
            report.file.parent().expect("dir"),
        )
        .expect("again");
        assert!(again.replaced);
        let leftovers: Vec<_> = fs::read_dir(report.file.parent().expect("dir"))
            .expect("dir")
            .flatten()
            .collect();
        assert_eq!(leftovers.len(), 1, "no temporary file is left");
    }

    #[test]
    fn a_web_client_and_every_other_shape_are_refused_and_nothing_is_written() {
        let web = r#"{"web":{"client_id":"a","client_secret":"b"}}"#;
        assert_eq!(import(web).1.unwrap_err(), ImportError::WebClient);
        let flat = r#"{"client_id":"a","client_secret":"b"}"#;
        assert_eq!(import(flat).1.unwrap_err(), ImportError::NotDesktopClient);
        assert_eq!(import("[]").1.unwrap_err(), ImportError::Malformed);
        assert_eq!(import("not json").1.unwrap_err(), ImportError::Malformed);
        let spaced = r#"{"installed":{"client_id":"a b","client_secret":"b"}}"#;
        assert_eq!(import(spaced).1.unwrap_err(), ImportError::Malformed);
        let empty = r#"{"installed":{"client_id":"a","client_secret":""}}"#;
        assert_eq!(import(empty).1.unwrap_err(), ImportError::Malformed);
        let (tmp, r) = import(web);
        assert!(r.is_err());
        assert!(
            !tmp.path().join("cfg").exists(),
            "no folder for a refused file"
        );
    }

    #[test]
    fn an_oversized_or_special_source_is_refused() {
        let tmp = tempfile::tempdir().expect("tmp");
        let dir = tmp.path().join("cfg");
        let big = tmp.path().join("big.json");
        fs::write(&big, vec![b' '; 64 * 1024 + 1]).expect("write");
        assert_eq!(
            import_client_file(&big, &dir).unwrap_err(),
            ImportError::TooLarge
        );
        // A directory: refused by the handle check on Unix, by the open itself on Windows.
        assert!(matches!(
            import_client_file(tmp.path(), &dir).unwrap_err(),
            ImportError::NotARegularFile | ImportError::Unreadable
        ));
        assert_eq!(
            import_client_file(&tmp.path().join("absent.json"), &dir).unwrap_err(),
            ImportError::Unreadable
        );
        assert!(!dir.exists());
    }

    #[test]
    fn a_destination_that_is_a_directory_is_refused_and_error_texts_hold_no_secret() {
        let tmp = tempfile::tempdir().expect("tmp");
        let src = tmp.path().join("c.json");
        fs::write(&src, GOOD).expect("write");
        let dir = tmp.path().join("cfg");
        fs::create_dir_all(dir.join(CLIENT_FILE_NAME)).expect("dir");
        let e = import_client_file(&src, &dir).unwrap_err();
        assert_eq!(e, ImportError::DestinationNotAFile);
        for e in [
            ImportError::Unreadable,
            ImportError::Malformed,
            ImportError::WebClient,
            ImportError::WriteFailed,
        ] {
            assert!(!format!("{e} {e:?}").contains("IMPORT_SECRET_SENTINEL"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_private_on_unix() {
        use std::os::unix::fs::PermissionsExt;
        let (_tmp, r) = import(GOOD);
        let report = r.expect("imported");
        let mode = |p: &Path| fs::metadata(p).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode(&report.file), 0o600);
        assert_eq!(mode(report.file.parent().expect("dir")), 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_destination_is_refused_not_followed() {
        let tmp = tempfile::tempdir().expect("tmp");
        let src = tmp.path().join("c.json");
        fs::write(&src, GOOD).expect("write");
        let target = tmp.path().join("target.txt");
        fs::write(&target, "keep").expect("write");
        let dir = tmp.path().join("cfg");
        fs::create_dir_all(&dir).expect("dir");
        std::os::unix::fs::symlink(&target, dir.join(CLIENT_FILE_NAME)).expect("link");
        assert_eq!(
            import_client_file(&src, &dir).unwrap_err(),
            ImportError::DestinationNotAFile
        );
        assert_eq!(fs::read_to_string(&target).expect("read"), "keep");
    }
}
