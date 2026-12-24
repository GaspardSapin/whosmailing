//! The only network destinations of the application (spec 03, invariant I1).
//!
//! This is the one file of the workspace that may hold a URL or a host literal; the source scan of
//! `tests/network_surface.rs` (stream S1) enforces it.

use std::net::Ipv4Addr;
use std::sync::Arc;

use rustls::ClientConfig;
use url::Url;

use crate::error::NetError;
use crate::tls;

const IMAP_HOST: &str = "imap.gmail.com";
const IMAP_PORT: u16 = 993;
const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const REVOCATION_URL: &str = "https://oauth2.googleapis.com/revoke";
/// Google's page where the user creates an app password. The sixth destination literal, and the only one WhosMailing
/// never connects to: Rust opens it in the user's browser, on request (spec 09 section 4, I71). UNVERIFIED address
/// (from memory of Google's help pages) until a user opens it.
const APP_PASSWORDS_URL: &str = "https://myaccount.google.com/apppasswords";

/// The one OAuth scope WhosMailing asks for: the scope IMAP requires (spec 03, section 0 decision 3). It is a
/// constant of this file because no URL literal may live anywhere else (invariant I1).
pub const GMAIL_SCOPE: &str = "https://mail.google.com/";

/// The only address the OAuth redirect listener binds and the redirect URI names (`127.0.0.1`, never
/// `localhost`, never `0.0.0.0`, never `::1`).
pub const LOOPBACK_ADDR: Ipv4Addr = Ipv4Addr::LOCALHOST;

/// The `Host` header value a request to the loopback listener on `port` must carry (DNS rebinding defence).
///
/// Input: the listener port. Output: `127.0.0.1:<port>`.
pub fn loopback_host(port: u16) -> String {
    format!("{LOOPBACK_ADDR}:{port}")
}

/// A `http://127.0.0.1:<port><path>` URL: the OAuth redirect URI (and the only HTTP, not HTTPS, URL of the
/// application).
///
/// Input: the listener port and an absolute path (`/callback`). Output: the URL. Errors:
/// [`NetError::InvalidName`] when the path is not an absolute path.
pub fn loopback_url(port: u16, path: &str) -> Result<Url, NetError> {
    if !path.starts_with('/') {
        return Err(NetError::InvalidName);
    }
    let mut url = Url::parse(&format!("http://{}/", loopback_host(port)))
        .map_err(|_| NetError::InvalidName)?;
    url.set_path(path);
    Ok(url)
}

/// A host and a TCP port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    /// DNS name or IP literal; also the name checked against the server certificate.
    pub host: String,
    /// TCP port.
    pub port: u16,
}

/// The IMAP endpoint, the three OAuth URLs and the TLS configuration, as one value.
///
/// Fields are private: [`Endpoints::production`] is the only constructor outside the `fake-endpoints` feature,
/// so the running application cannot be pointed anywhere else.
#[derive(Clone, Debug)]
pub struct Endpoints {
    imap: Endpoint,
    auth_url: Url,
    token_url: Url,
    revocation_url: Url,
    app_passwords_url: Url,
    tls: Arc<ClientConfig>,
    production: bool,
}

impl Endpoints {
    /// Google's endpoints: `imap.gmail.com:993` and the authorization, token and revocation URLs.
    ///
    /// Input: none. Output: the allow-list. Never fails: the literals are constants checked by the unit tests
    /// of this file, hence the local `expect` allowance.
    #[allow(clippy::expect_used)]
    pub fn production() -> Endpoints {
        let parse = |text: &str| Url::parse(text).expect("constant URL, checked by a unit test");
        Endpoints {
            imap: Endpoint {
                host: IMAP_HOST.to_owned(),
                port: IMAP_PORT,
            },
            auth_url: parse(AUTH_URL),
            token_url: parse(TOKEN_URL),
            revocation_url: parse(REVOCATION_URL),
            app_passwords_url: parse(APP_PASSWORDS_URL),
            tls: tls::build(None).expect("built-in provider, checked by a unit test"),
            production: true,
        }
    }

    /// The IMAP endpoint.
    pub fn imap(&self) -> &Endpoint {
        &self.imap
    }

    /// The OAuth authorization URL (the page the user opens in the browser).
    pub fn auth_url(&self) -> &Url {
        &self.auth_url
    }

    /// The OAuth token URL (code exchange and refresh).
    pub fn token_url(&self) -> &Url {
        &self.token_url
    }

    /// The OAuth revocation URL.
    pub fn revocation_url(&self) -> &Url {
        &self.revocation_url
    }

    /// Google's app-passwords page (spec 09 I71): opened in the user's browser by Rust, never requested by
    /// WhosMailing itself. For a fake server it is a loopback URL that the tests never open.
    pub fn app_passwords_url(&self) -> &Url {
        &self.app_passwords_url
    }

    /// The only way to obtain a TLS configuration: validation is always on.
    pub fn tls(&self) -> Arc<ClientConfig> {
        Arc::clone(&self.tls)
    }

    /// Whether these are Google's endpoints (`false` for a fake server).
    pub fn is_production(&self) -> bool {
        self.production
    }

    /// Endpoints of a fake Gmail (tests only): IMAP endpoint, OAuth base URL and the test CA as an extra trust
    /// anchor. Validation is unchanged (chain, name, expiry).
    ///
    /// Input: the fake's IMAP endpoint, its OAuth base URL, its CA certificate in DER form. Output: the
    /// endpoints; the OAuth paths follow spec 03 section 11.2 (`/o/oauth2/v2/auth`, `/token`, `/revoke`) and a
    /// base URL that cannot take a path keeps the base itself (the request then fails, closed). Validation is
    /// the production one: the CA is only an extra trust anchor, and an unparsable CA adds nothing.
    #[cfg(feature = "fake-endpoints")]
    pub fn fake(
        imap: Endpoint,
        oauth_base: Url,
        test_root: rustls::pki_types::CertificateDer<'static>,
    ) -> Endpoints {
        let at = |path: &str| oauth_base.join(path).unwrap_or_else(|_| oauth_base.clone());
        let tls = tls::build(Some(test_root));
        Endpoints {
            imap,
            auth_url: at("/o/oauth2/v2/auth"),
            token_url: at("/token"),
            revocation_url: at("/revoke"),
            app_passwords_url: at("/apppasswords"),
            // Cannot fail with the built-in provider; the production constructor proves it in a unit test.
            tls: tls.unwrap_or_else(|_| Endpoints::production().tls),
            production: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_constants() {
        let endpoints = Endpoints::production();
        assert!(endpoints.is_production());
        assert_eq!(endpoints.imap().host, "imap.gmail.com");
        assert_eq!(endpoints.imap().port, 993);
        assert_eq!(endpoints.auth_url().as_str(), AUTH_URL);
        assert_eq!(endpoints.token_url().as_str(), TOKEN_URL);
        assert_eq!(endpoints.revocation_url().as_str(), REVOCATION_URL);
        assert_eq!(
            endpoints.app_passwords_url().as_str(),
            "https://myaccount.google.com/apppasswords"
        );
    }

    #[test]
    fn every_url_is_https() {
        let endpoints = Endpoints::production();
        for url in [
            endpoints.auth_url(),
            endpoints.token_url(),
            endpoints.revocation_url(),
            endpoints.app_passwords_url(),
        ] {
            assert_eq!(url.scheme(), "https");
        }
    }

    #[test]
    fn production_builds_a_tls_configuration_and_hands_out_shared_copies() {
        let endpoints = Endpoints::production();
        assert!(Arc::ptr_eq(&endpoints.tls(), &endpoints.tls()));
        // Cloned endpoints share the one configuration.
        let copy = endpoints.clone();
        assert!(Arc::ptr_eq(&endpoints.tls(), &copy.tls()));
    }

    #[test]
    fn the_scope_is_exactly_the_imap_scope() {
        assert_eq!(GMAIL_SCOPE, "https://mail.google.com/");
    }

    #[test]
    fn loopback_urls_name_127_0_0_1_only() {
        let url = loopback_url(51234, "/callback").expect("valid loopback URL");
        assert_eq!(url.as_str(), "http://127.0.0.1:51234/callback");
        assert_eq!(url.host_str(), Some("127.0.0.1"));
        assert_eq!(loopback_host(51234), "127.0.0.1:51234");
        assert_eq!(LOOPBACK_ADDR, Ipv4Addr::new(127, 0, 0, 1));
    }

    #[test]
    fn loopback_url_refuses_a_relative_path() {
        assert!(matches!(
            loopback_url(1, "callback"),
            Err(NetError::InvalidName)
        ));
        assert!(matches!(loopback_url(1, ""), Err(NetError::InvalidName)));
    }

    #[cfg(feature = "fake-endpoints")]
    mod fake {
        use super::*;

        fn fake_endpoints(base: &str) -> Endpoints {
            let key = rcgen::KeyPair::generate().expect("key pair");
            let params = rcgen::CertificateParams::new(vec!["localhost".to_owned()])
                .expect("certificate parameters");
            let cert = params.self_signed(&key).expect("self-signed certificate");
            Endpoints::fake(
                Endpoint {
                    host: "127.0.0.1".to_owned(),
                    port: 9993,
                },
                Url::parse(base).expect("base URL"),
                cert.der().clone(),
            )
        }

        #[test]
        fn fake_endpoints_use_the_spec_paths_and_are_not_production() {
            let endpoints = fake_endpoints("https://127.0.0.1:4444");
            assert!(!endpoints.is_production());
            assert_eq!(endpoints.imap().port, 9993);
            assert_eq!(
                endpoints.auth_url().as_str(),
                "https://127.0.0.1:4444/o/oauth2/v2/auth"
            );
            assert_eq!(
                endpoints.token_url().as_str(),
                "https://127.0.0.1:4444/token"
            );
            assert_eq!(
                endpoints.revocation_url().as_str(),
                "https://127.0.0.1:4444/revoke"
            );
            assert_eq!(
                endpoints.app_passwords_url().as_str(),
                "https://127.0.0.1:4444/apppasswords"
            );
        }

        #[test]
        fn the_feature_flag_is_reported() {
            const { assert!(crate::FAKE_ENDPOINTS_COMPILED) };
        }
    }
}
