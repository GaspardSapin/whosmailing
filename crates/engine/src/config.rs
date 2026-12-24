//! `EngineConfig`: where the engine reads and writes, and which servers it talks to.

use std::path::PathBuf;
use std::sync::Arc;

use whosmailing_auth::{CredentialStore, KeyringStore, OAuthClient};
use whosmailing_imap::Timeouts;
use whosmailing_net::Endpoints;

/// Everything the engine needs from its caller.
pub struct EngineConfig {
    /// The SQLite database holding the accounts.
    pub db_path: PathBuf,
    /// The network destinations.
    pub endpoints: Endpoints,
    /// Where refresh tokens live (OAuth accounts).
    pub credentials: Arc<dyn CredentialStore>,
    /// Where app passwords live (app-password accounts, spec 09 D3, D12): a second store instance, so that the
    /// two kinds of secret never share an entry.
    pub app_passwords: Arc<dyn CredentialStore>,
    /// The OAuth client; `None` means "resolve it at login" (environment, then the config file).
    pub client: Option<OAuthClient>,
    /// Whether a missing `client` is looked for in the environment and the user's config file (production), or
    /// is simply missing (the fake: a test never reads the developer's own profile, and "no OAuth client" is a
    /// state it can really reach).
    pub resolve_client: bool,
    /// The OAuth client file that `resolve_client` reads after the environment; `None` is
    /// `OAuthClient::default_file()`. Only the Store version of the desktop app sets it (spec 10 section 2.3).
    pub client_file: Option<PathBuf>,
    /// IMAP time budgets.
    pub timeouts: Timeouts,
}

impl EngineConfig {
    /// The production configuration: Google's endpoints, the OS keyring, the client resolved at login.
    ///
    /// Called only by `cmd/auth/mod.rs`, `cmd/imap.rs` and `app/src-tauri/src/accounts.rs` (invariant I5).
    pub fn production(db_path: PathBuf) -> EngineConfig {
        EngineConfig {
            db_path,
            endpoints: Endpoints::production(),
            credentials: Arc::new(KeyringStore::for_oauth()),
            app_passwords: Arc::new(KeyringStore::for_app_passwords()),
            client: None,
            resolve_client: true,
            client_file: None,
            timeouts: Timeouts::default(),
        }
    }

    /// The configuration pointing at a fake Gmail (tests only): fake endpoints, a plaintext credential store in
    /// `credentials_dir`, the fake's OAuth client.
    #[cfg(feature = "fake-endpoints")]
    pub fn fake(
        conn: &FakeConnection,
        credentials_dir: &std::path::Path,
        db_path: PathBuf,
    ) -> EngineConfig {
        EngineConfig {
            db_path,
            endpoints: Endpoints::fake(
                conn.imap.clone(),
                conn.oauth_base.clone(),
                conn.ca_der.clone(),
            ),
            credentials: Arc::new(whosmailing_auth::testing::PlaintextFileStore::new(
                credentials_dir,
            )),
            app_passwords: Arc::new(whosmailing_auth::testing::PlaintextFileStore::new(
                credentials_dir.join(APP_PASSWORD_DIR),
            )),
            client: Some(OAuthClient {
                id: conn.client_id.clone(),
                secret: conn.client_secret.clone(),
            }),
            resolve_client: false,
            client_file: None,
            timeouts: Timeouts::default(),
        }
    }
}

/// The folder of the fake credential store of app passwords, inside the test's credentials folder.
#[cfg(feature = "fake-endpoints")]
const APP_PASSWORD_DIR: &str = "app-passwords";
/// Largest connection file read, in bytes (the real one is about 2 KiB).
#[cfg(feature = "fake-endpoints")]
const MAX_CONNECTION_FILE_BYTES: u64 = 1 << 20;
/// The only hosts a connection file may name: the fake binds the loopback interface and nothing else.
#[cfg(feature = "fake-endpoints")]
const FAKE_HOSTS: [&str; 2] = ["127.0.0.1", "localhost"];

/// What a running fake Gmail publishes (its `ConnectionInfo` JSON, written by `fake-gmail --out FILE`): the IMAP
/// endpoint, the base URL of its OAuth endpoints, its test CA and the OAuth client it accepts.
#[cfg(feature = "fake-endpoints")]
#[derive(Clone, Debug)]
pub struct FakeConnection {
    imap: whosmailing_net::Endpoint,
    oauth_base: url::Url,
    ca_der: whosmailing_net::CertificateDer<'static>,
    client_id: String,
    client_secret: whosmailing_net::Secret,
}

/// The JSON of `ConnectionInfo` (camelCase). Unknown keys are ignored.
#[cfg(feature = "fake-endpoints")]
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawConnection {
    imap_host: String,
    imap_port: u16,
    oauth_base_url: String,
    ca_pem: String,
    client_id: String,
    client_secret: String,
}

#[cfg(feature = "fake-endpoints")]
impl FakeConnection {
    /// Reads and parses the connection file.
    ///
    /// The file may only point at the loopback interface (`127.0.0.1` or `localhost`) and the OAuth base URL
    /// must be `https`: a planted file cannot send a token anywhere else. Errors: `EngineError::Internal` when
    /// the file cannot be read, is larger than 1 MiB, is not valid, or names another host.
    pub fn from_file(path: &std::path::Path) -> Result<FakeConnection, crate::EngineError> {
        let internal = crate::EngineError::Internal;
        let meta = std::fs::metadata(path)
            .map_err(|_| internal("cannot read the fake connection file"))?;
        if !meta.is_file() || meta.len() > MAX_CONNECTION_FILE_BYTES {
            return Err(internal(
                "the fake connection file is not a regular file of a sane size",
            ));
        }
        let bytes =
            std::fs::read(path).map_err(|_| internal("cannot read the fake connection file"))?;
        let raw: RawConnection = serde_json::from_slice(&bytes)
            .map_err(|_| internal("the fake connection file is not valid"))?;
        let oauth_base = url::Url::parse(&raw.oauth_base_url)
            .map_err(|_| internal("the fake connection file is not valid"))?;
        let on_loopback = |host: Option<&str>| host.is_some_and(|h| FAKE_HOSTS.contains(&h));
        if !on_loopback(Some(raw.imap_host.as_str()))
            || !on_loopback(oauth_base.host_str())
            || oauth_base.scheme() != "https"
        {
            return Err(internal(
                "the fake connection file points outside the loopback interface",
            ));
        }
        let der = pem_certificate(&raw.ca_pem)
            .ok_or(internal("the fake connection file holds no certificate"))?;
        Ok(FakeConnection {
            imap: whosmailing_net::Endpoint {
                host: raw.imap_host,
                port: raw.imap_port,
            },
            oauth_base,
            ca_der: whosmailing_net::CertificateDer::from(der),
            client_id: raw.client_id,
            client_secret: whosmailing_net::Secret::new(raw.client_secret),
        })
    }
}

/// The DER bytes of the first `CERTIFICATE` block of a PEM text.
#[cfg(feature = "fake-endpoints")]
fn pem_certificate(pem: &str) -> Option<Vec<u8>> {
    let body = pem
        .split("-----BEGIN CERTIFICATE-----")
        .nth(1)?
        .split("-----END CERTIFICATE-----")
        .next()?;
    decode_base64(body)
}

/// Standard base64 (RFC 4648), white space ignored, padding optional. `None` for anything else.
#[cfg(feature = "fake-endpoints")]
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        let value = match c {
            'A'..='Z' => u32::from(c) - u32::from('A'),
            'a'..='z' => u32::from(c) - u32::from('a') + 26,
            '0'..='9' => u32::from(c) - u32::from('0') + 52,
            '+' => 62,
            '/' => 63,
            '=' => break,
            _ => return None,
        };
        acc = (acc << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((acc >> bits) & 0xFF).ok()?);
            acc &= (1 << bits) - 1;
        }
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_uses_google_endpoints_and_no_preset_client() {
        let cfg = EngineConfig::production(PathBuf::from("db.sqlite"));
        assert!(cfg.endpoints.is_production());
        assert!(cfg.client.is_none());
        assert!(cfg.client_file.is_none());
        assert_eq!(cfg.credentials.kind(), "keyring");
        assert_eq!(cfg.app_passwords.kind(), "keyring");
        assert_eq!(cfg.timeouts, Timeouts::default());
    }

    #[cfg(feature = "fake-endpoints")]
    mod fake {
        use super::super::*;

        fn write(dir: &std::path::Path, json: &str) -> std::path::PathBuf {
            let path = dir.join("fake.json");
            std::fs::write(&path, json).unwrap();
            path
        }

        const PEM: &str = "-----BEGIN CERTIFICATE-----\nAQIDBA==\n-----END CERTIFICATE-----\n";

        fn json(host: &str, base: &str) -> String {
            format!(
                r#"{{"imapHost":"{host}","imapPort":4993,"oauthBaseUrl":"{base}","caPem":{pem:?},"clientId":"id","clientSecret":"s","accounts":["a@gmail.com"],"extra":1}}"#,
                pem = PEM
            )
        }

        #[test]
        fn base64_decodes_what_the_fake_writes() {
            assert_eq!(decode_base64("AQIDBA==").unwrap(), [1, 2, 3, 4]);
            assert_eq!(decode_base64("AQID\nBA").unwrap(), [1, 2, 3, 4]);
            assert_eq!(decode_base64("TWFu").unwrap(), b"Man");
            assert!(decode_base64("A*ID").is_none());
            assert!(decode_base64("").is_none());
            assert_eq!(pem_certificate(PEM).unwrap(), [1, 2, 3, 4]);
            assert!(pem_certificate("no certificate").is_none());
        }

        #[test]
        fn a_loopback_file_is_accepted() {
            let dir = tempfile::tempdir().unwrap();
            let path = write(dir.path(), &json("127.0.0.1", "https://127.0.0.1:5555"));
            let conn = FakeConnection::from_file(&path).unwrap();
            assert_eq!(conn.imap.port, 4993);
            assert_eq!(conn.oauth_base.as_str(), "https://127.0.0.1:5555/");
            let cfg = EngineConfig::fake(&conn, dir.path(), dir.path().join("db"));
            assert!(!cfg.endpoints.is_production());
            assert_eq!(cfg.credentials.kind(), "plaintext-test-file");
            assert_eq!(cfg.app_passwords.kind(), "plaintext-test-file");
            assert!(cfg.client.is_some());
        }

        #[test]
        fn a_file_that_points_elsewhere_is_refused() {
            let dir = tempfile::tempdir().unwrap();
            for (host, base) in [
                ("imap.gmail.com", "https://127.0.0.1:5555"),
                ("127.0.0.1", "https://oauth2.googleapis.com"),
                ("127.0.0.1", "http://127.0.0.1:5555"),
                ("127.0.0.1", "https://evil.example"),
            ] {
                let path = write(dir.path(), &json(host, base));
                assert!(FakeConnection::from_file(&path).is_err(), "{host} {base}");
            }
            let path = write(dir.path(), "{ not json");
            assert!(FakeConnection::from_file(&path).is_err());
            assert!(FakeConnection::from_file(&dir.path().join("missing.json")).is_err());
            assert!(
                FakeConnection::from_file(dir.path()).is_err(),
                "a directory"
            );
        }
    }
}
