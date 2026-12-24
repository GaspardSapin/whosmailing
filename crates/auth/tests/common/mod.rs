//! Shared fixture of the `whosmailing-auth` black-box suites: a running fake Gmail and the endpoints, client and
//! flow built from its `ConnectionInfo`. Nothing here reaches the Internet or the developer's keyring.

#![allow(dead_code)]

use std::sync::Arc;
use std::time::Duration;

use url::Url;
use whosmailing_auth::{
    AccountEmail, CredentialStore, LoginFlow, MemoryStore, OAuthClient, TokenProvider,
};
use whosmailing_fake_imap::{ConnectionInfo, FakeAccount, FakeConfig, FakeGmail};
use whosmailing_net::{CertificateDer, Endpoint, Endpoints, Secret};

/// The address of the default fake account.
pub const EMAIL: &str = "a@gmail.com";

/// A running fake and everything a test needs to talk to it.
pub struct Fixture {
    pub fake: FakeGmail,
    pub info: ConnectionInfo,
    pub endpoints: Endpoints,
    pub client: OAuthClient,
}

impl Fixture {
    /// A fake with one account (`a@gmail.com`).
    pub async fn start() -> Fixture {
        Fixture::with(FakeConfig::default().account(FakeAccount::new(EMAIL))).await
    }

    /// A fake started from `config`.
    pub async fn with(config: FakeConfig) -> Fixture {
        let fake = FakeGmail::start(config).await.expect("the fake starts");
        let info = fake.connection_info();
        let endpoints = endpoints_of(&info);
        let client = client_of(&info);
        Fixture {
            fake,
            info,
            endpoints,
            client,
        }
    }

    pub fn flow(&self) -> LoginFlow {
        LoginFlow::new(self.client.clone(), self.endpoints.clone()).expect("flow")
    }

    pub fn provider(&self, store: Arc<dyn CredentialStore>) -> TokenProvider {
        TokenProvider::new(self.client.clone(), self.endpoints.clone(), store).expect("provider")
    }

    /// A provider over a fresh `MemoryStore` that already holds a refresh token of the fake for `EMAIL`.
    pub fn provider_with_refresh_token(&self) -> (TokenProvider, Arc<MemoryStore>, Secret) {
        let store = Arc::new(MemoryStore::new());
        let refresh = Secret::new(self.fake.issue_refresh_token(EMAIL));
        store
            .set(&account(EMAIL), &refresh)
            .expect("store the token");
        let provider = self.provider(Arc::clone(&store) as Arc<dyn CredentialStore>);
        (provider, store, refresh)
    }

    pub async fn shutdown(self) {
        self.fake.shutdown().await;
    }
}

pub fn account(address: &str) -> AccountEmail {
    AccountEmail::parse(address).expect("valid address")
}

/// Endpoints of the fake, with its CA as the only extra trust anchor.
pub fn endpoints_of(info: &ConnectionInfo) -> Endpoints {
    let ca = CertificateDer::from(info.ca_der().expect("the fake exports its CA"));
    Endpoints::fake(
        Endpoint {
            host: info.imap_host.clone(),
            port: info.imap_port,
        },
        Url::parse(&info.oauth_base_url).expect("OAuth base URL"),
        ca,
    )
}

/// The OAuth client the fake accepts.
pub fn client_of(info: &ConnectionInfo) -> OAuthClient {
    OAuthClient {
        id: info.client_id.clone(),
        secret: Secret::new(info.client_secret.clone()),
    }
}

/// The value of a query parameter of an URL.
pub fn query_param(url: &Url, name: &str) -> Option<String> {
    url.query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

/// The loopback port named by the `redirect_uri` of an authorization URL.
pub fn loopback_port(auth_url: &Url) -> u16 {
    let redirect = query_param(auth_url, "redirect_uri").expect("redirect_uri");
    Url::parse(&redirect)
        .expect("redirect URI")
        .port()
        .expect("loopback port")
}

/// A generous bound for any wait in a test.
pub const PATIENCE: Duration = Duration::from_secs(20);

/// A client that plays a browser: TLS validated with the endpoints' configuration, no redirect followed, no
/// proxy, plain HTTP allowed (the loopback listener).
pub fn browser(endpoints: &Endpoints) -> reqwest::Client {
    reqwest::Client::builder()
        .tls_backend_preconfigured((*endpoints.tls()).clone())
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(PATIENCE)
        .build()
        .expect("browser client")
}

/// Asks the fake authorization endpoint for consent and returns the redirect it answers with (the loopback
/// callback URL, with the code and the state).
pub async fn consent_redirect(endpoints: &Endpoints, auth_url: &Url) -> Url {
    let response = browser(endpoints)
        .get(auth_url.clone())
        .send()
        .await
        .expect("authorization request");
    assert!(response.status().is_redirection(), "{}", response.status());
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .expect("Location");
    auth_url.join(location).expect("redirect URL")
}

/// Plays the whole browser (authorize, callback, `/done`) and returns the body of the last page.
pub async fn browse_to_the_end(endpoints: &Endpoints, auth_url: &Url) -> String {
    let client = browser(endpoints);
    let callback = consent_redirect(endpoints, auth_url).await;
    let response = client.get(callback.clone()).send().await.expect("callback");
    let Some(location) = response.headers().get(reqwest::header::LOCATION) else {
        return response.text().await.expect("page");
    };
    let done = callback
        .join(location.to_str().expect("Location"))
        .expect("done URL");
    client
        .get(done)
        .send()
        .await
        .expect("done page")
        .text()
        .await
        .expect("body")
}

/// Sends raw bytes to the loopback listener and returns what it answers (until it closes).
pub async fn raw(port: u16, request: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect to the listener");
    let _ = stream.write_all(request.as_bytes()).await;
    let mut reply = Vec::new();
    let _ = tokio::time::timeout(PATIENCE, stream.read_to_end(&mut reply)).await;
    String::from_utf8_lossy(&reply).into_owned()
}

/// A `GET` with the right `Host` header for `port`.
pub fn get(port: u16, target: &str) -> String {
    format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n")
}

/// Whether something still listens on `127.0.0.1:port`.
pub async fn is_listening(port: u16) -> bool {
    tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .is_ok()
}

pub mod stub;
