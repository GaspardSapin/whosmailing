//! `TokenProvider` against the fake Gmail and a small stub (spec 03 sections 5.3 and 14): cache and margin,
//! singleflight, `invalid_grant`, seed and invalidate, a rotated refresh token, network and TLS failures,
//! credential-store failures, and the access token that is never persisted.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::stub::{self, Answer};
use common::{EMAIL, Fixture, account, endpoints_of};
use whosmailing_auth::testing::PlaintextFileStore;
use whosmailing_auth::{
    AccessToken, AuthError, CredentialStore, KeyringProblem, MemoryStore, TokenProblem,
    TokenProvider,
};
use whosmailing_fake_imap::{FakeConfig, Fault, TokenFault};
use whosmailing_net::Secret;

fn token_requests(fixture: &Fixture) -> usize {
    fixture
        .fake
        .http_requests()
        .iter()
        .filter(|r| r.path.ends_with("/token"))
        .count()
}

#[tokio::test]
async fn a_fresh_token_is_cached_and_a_stale_one_is_refreshed() {
    let fixture = Fixture::start().await;
    let (provider, _store, _refresh) = fixture.provider_with_refresh_token();
    let me = account(EMAIL);

    let first = provider.access_token(&me).await.expect("first token");
    assert!(!first.secret.is_empty());
    assert_eq!(token_requests(&fixture), 1);
    let left = first.expires_at.saturating_duration_since(Instant::now());
    assert!(left > Duration::from_secs(3000), "{left:?}");

    let second = provider.access_token(&me).await.expect("cached token");
    assert!(second.secret.ct_eq(first.secret.expose()));
    assert_eq!(
        token_requests(&fixture),
        1,
        "the cached token must not trigger a request"
    );
    fixture.shutdown().await;
}

#[tokio::test]
async fn the_default_margin_is_120_seconds() {
    // A token that lives 100 s is inside the 120 s margin from the start: every call refreshes.
    let fixture = Fixture::with(FakeConfig::default().token_ttl(Duration::from_secs(100))).await;
    let (provider, _store, _refresh) = fixture.provider_with_refresh_token();
    let me = account(EMAIL);
    provider.access_token(&me).await.expect("first");
    provider.access_token(&me).await.expect("second");
    assert_eq!(token_requests(&fixture), 2);

    // A token that lives 200 s is outside the margin: cached.
    fixture.shutdown().await;
    let fixture = Fixture::with(FakeConfig::default().token_ttl(Duration::from_secs(200))).await;
    let (provider, _store, _refresh) = fixture.provider_with_refresh_token();
    provider.access_token(&me).await.expect("first");
    provider.access_token(&me).await.expect("second");
    assert_eq!(token_requests(&fixture), 1);
    fixture.shutdown().await;
}

#[tokio::test]
async fn the_margin_is_adjustable_for_tests() {
    let fixture = Fixture::start().await;
    let (provider, _store, _refresh) = fixture.provider_with_refresh_token();
    let provider = provider.with_margin(Duration::from_secs(3590));
    let me = account(EMAIL);
    provider.access_token(&me).await.expect("first");
    provider.access_token(&me).await.expect("second");
    assert_eq!(
        token_requests(&fixture),
        1,
        "3,599 s left against a 3,590 s margin"
    );
    let provider = provider.with_margin(Duration::from_secs(3600));
    provider.access_token(&me).await.expect("third");
    assert_eq!(
        token_requests(&fixture),
        2,
        "3,599 s left against a 3,600 s margin"
    );
    fixture.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ten_concurrent_callers_cause_one_token_request() {
    let fixture = Fixture::start().await;
    let (provider, _store, _refresh) = fixture.provider_with_refresh_token();
    let provider = Arc::new(provider);
    let mut tasks = Vec::new();
    for _ in 0..10 {
        let provider = Arc::clone(&provider);
        tasks.push(tokio::spawn(async move {
            provider.access_token(&account(EMAIL)).await
        }));
    }
    let mut tokens = Vec::new();
    for task in tasks {
        tokens.push(task.await.expect("join").expect("token"));
    }
    assert_eq!(token_requests(&fixture), 1);
    let first = tokens.first().expect("a token");
    assert!(tokens.iter().all(|t| t.secret.ct_eq(first.secret.expose())));
    fixture.shutdown().await;
}

#[tokio::test]
async fn accounts_have_their_own_tokens() {
    use whosmailing_fake_imap::FakeAccount;
    let fixture = Fixture::with(
        FakeConfig::default()
            .account(FakeAccount::new("a@gmail.com"))
            .account(FakeAccount::new("b@gmail.com")),
    )
    .await;
    let store = Arc::new(MemoryStore::new());
    for address in ["a@gmail.com", "b@gmail.com"] {
        store
            .set(
                &account(address),
                &Secret::new(fixture.fake.issue_refresh_token(address)),
            )
            .expect("store");
    }
    let provider = fixture.provider(Arc::clone(&store) as Arc<dyn CredentialStore>);
    let a = provider
        .access_token(&account("a@gmail.com"))
        .await
        .expect("a");
    let b = provider
        .access_token(&account("b@gmail.com"))
        .await
        .expect("b");
    assert!(!a.secret.ct_eq(b.secret.expose()));
    assert_eq!(token_requests(&fixture), 2);
    fixture.shutdown().await;
}

#[tokio::test]
async fn invalid_grant_is_revoked_and_the_entry_is_kept() {
    let fixture = Fixture::start().await;
    let (provider, store, refresh) = fixture.provider_with_refresh_token();
    let me = account(EMAIL);
    fixture.fake.revoke_grants(EMAIL);

    let error = provider
        .access_token(&me)
        .await
        .expect_err("the grant is revoked");
    assert!(matches!(error, AuthError::Revoked), "{error:?}");
    assert_eq!(error.code(), "authRevoked");
    // The entry stays: the user may be mid-way through a re-login.
    let kept = store
        .get(&me)
        .expect("get")
        .expect("the entry is still there");
    assert!(kept.ct_eq(refresh.expose()));
    fixture.shutdown().await;
}

#[tokio::test]
async fn no_refresh_token_means_reconnect_without_any_request() {
    let fixture = Fixture::start().await;
    let provider = fixture.provider(Arc::new(MemoryStore::new()));
    let error = provider
        .access_token(&account(EMAIL))
        .await
        .expect_err("no entry");
    assert!(matches!(error, AuthError::Revoked), "{error:?}");
    assert_eq!(token_requests(&fixture), 0);
    fixture.shutdown().await;
}

#[tokio::test]
async fn seed_avoids_the_first_refresh_and_invalidate_forces_one() {
    let fixture = Fixture::start().await;
    let (provider, _store, _refresh) = fixture.provider_with_refresh_token();
    let me = account(EMAIL);
    provider.seed(
        &me,
        AccessToken {
            secret: Secret::new("seeded-access-token"),
            expires_at: Instant::now() + Duration::from_secs(3000),
        },
    );
    let seeded = provider.access_token(&me).await.expect("seeded");
    assert!(seeded.secret.ct_eq("seeded-access-token"));
    assert_eq!(token_requests(&fixture), 0);

    provider.invalidate(&me);
    let refreshed = provider.access_token(&me).await.expect("refreshed");
    assert!(!refreshed.secret.ct_eq("seeded-access-token"));
    assert_eq!(token_requests(&fixture), 1);

    // Invalidating an account that has no cache is harmless.
    provider.invalidate(&account("nobody@gmail.com"));
    fixture.shutdown().await;
}

#[tokio::test]
async fn an_expired_seed_is_not_served() {
    let fixture = Fixture::start().await;
    let (provider, _store, _refresh) = fixture.provider_with_refresh_token();
    let me = account(EMAIL);
    provider.seed(
        &me,
        AccessToken {
            secret: Secret::new("old"),
            expires_at: Instant::now() + Duration::from_secs(60),
        },
    );
    let token = provider.access_token(&me).await.expect("refreshed");
    assert!(!token.secret.ct_eq("old"));
    assert_eq!(token_requests(&fixture), 1);
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_rotated_refresh_token_is_stored() {
    let answers = stub::start(|_| {
        Answer::json(
            200,
            r#"{"access_token":"AT-1","token_type":"Bearer","expires_in":3599,"refresh_token":"ROTATED-REFRESH","scope":"https://mail.google.com/"}"#,
        )
    })
    .await;
    let store = Arc::new(MemoryStore::new());
    let me = account(EMAIL);
    store.set(&me, &Secret::new("OLD-REFRESH")).expect("store");
    let client = whosmailing_auth::OAuthClient {
        id: "id".to_owned(),
        secret: Secret::new("secret"),
    };
    let provider = TokenProvider::new(
        client,
        answers.endpoints.clone(),
        Arc::clone(&store) as Arc<dyn CredentialStore>,
    )
    .expect("provider");

    provider.access_token(&me).await.expect("token");
    let stored = store.get(&me).expect("get").expect("entry");
    assert!(stored.ct_eq("ROTATED-REFRESH"));
    // The old token was sent, in the body, with the refresh grant.
    let seen = answers.seen();
    assert_eq!(seen.len(), 1);
    assert!(
        seen[0].body.contains("grant_type=refresh_token") && seen[0].body.contains("OLD-REFRESH")
    );
}

#[tokio::test]
async fn an_unchanged_refresh_token_is_not_rewritten() {
    // A store that counts writes.
    struct Counting(MemoryStore, std::sync::atomic::AtomicU32);
    impl CredentialStore for Counting {
        fn kind(&self) -> &'static str {
            "memory"
        }
        fn get(&self, a: &whosmailing_auth::AccountEmail) -> Result<Option<Secret>, AuthError> {
            self.0.get(a)
        }
        fn set(&self, a: &whosmailing_auth::AccountEmail, t: &Secret) -> Result<(), AuthError> {
            self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.0.set(a, t)
        }
        fn delete(&self, a: &whosmailing_auth::AccountEmail) -> Result<bool, AuthError> {
            self.0.delete(a)
        }
    }
    let answers = stub::start(|_| {
        Answer::json(
            200,
            r#"{"access_token":"AT","token_type":"Bearer","expires_in":3599,"refresh_token":"SAME","scope":"https://mail.google.com/"}"#,
        )
    })
    .await;
    let store = Arc::new(Counting(MemoryStore::new(), 0.into()));
    let me = account(EMAIL);
    store.0.set(&me, &Secret::new("SAME")).expect("store");
    let client = whosmailing_auth::OAuthClient {
        id: "id".to_owned(),
        secret: Secret::new("secret"),
    };
    let provider = TokenProvider::new(
        client,
        answers.endpoints.clone(),
        Arc::clone(&store) as Arc<dyn CredentialStore>,
    )
    .expect("provider");
    provider.access_token(&me).await.expect("token");
    assert_eq!(store.1.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_failing_store_is_a_keyring_error_and_nothing_is_requested() {
    struct Failing;
    impl CredentialStore for Failing {
        fn kind(&self) -> &'static str {
            "memory"
        }
        fn get(&self, _: &whosmailing_auth::AccountEmail) -> Result<Option<Secret>, AuthError> {
            Err(AuthError::Keyring(KeyringProblem::Unavailable))
        }
        fn set(&self, _: &whosmailing_auth::AccountEmail, _: &Secret) -> Result<(), AuthError> {
            Err(AuthError::Keyring(KeyringProblem::Unavailable))
        }
        fn delete(&self, _: &whosmailing_auth::AccountEmail) -> Result<bool, AuthError> {
            Err(AuthError::Keyring(KeyringProblem::Unavailable))
        }
    }
    let fixture = Fixture::start().await;
    let provider = fixture.provider(Arc::new(Failing));
    let error = provider
        .access_token(&account(EMAIL))
        .await
        .expect_err("keyring down");
    assert!(
        matches!(error, AuthError::Keyring(KeyringProblem::Unavailable)),
        "{error:?}"
    );
    assert_eq!(error.code(), "keyringUnavailable");
    assert_eq!(token_requests(&fixture), 0);
    fixture.shutdown().await;
}

#[tokio::test]
async fn an_unreachable_endpoint_is_a_network_error() {
    let fixture = Fixture::start().await;
    let (provider, _store, _refresh) = fixture.provider_with_refresh_token();
    let me = account(EMAIL);
    let info = fixture.info.clone();
    fixture.shutdown().await;
    let _ = info;
    let error = provider
        .access_token(&me)
        .await
        .expect_err("the fake is gone");
    assert!(matches!(error, AuthError::Network(_)), "{error:?}");
    assert_eq!(error.code(), "networkUnavailable");
}

#[tokio::test]
async fn a_server_with_an_untrusted_ca_is_a_tls_failure_and_no_token_is_sent() {
    // Two fakes: the client trusts the CA of the first and talks to the second.
    let trusted = Fixture::start().await;
    let other = Fixture::start().await;
    let mut info = other.info.clone();
    info.ca_pem = trusted.info.ca_pem.clone();
    let endpoints = endpoints_of(&info);
    let store = Arc::new(MemoryStore::new());
    store
        .set(
            &account(EMAIL),
            &Secret::new(other.fake.issue_refresh_token(EMAIL)),
        )
        .expect("store");
    let provider =
        TokenProvider::new(common::client_of(&info), endpoints, store).expect("provider");

    let error = provider
        .access_token(&account(EMAIL))
        .await
        .expect_err("untrusted CA");
    assert!(
        matches!(
            error,
            AuthError::Network(whosmailing_net::NetError::Tls(
                whosmailing_net::TlsKind::UnknownIssuer
            ))
        ),
        "{error:?}"
    );
    assert_eq!(error.code(), "tlsFailed");
    assert_eq!(
        token_requests(&other),
        0,
        "nothing reached the untrusted server"
    );
    trusted.shutdown().await;
    other.shutdown().await;
}

#[tokio::test]
async fn the_access_token_is_never_written_to_disk() {
    let fixture = Fixture::start().await;
    let dir = tempfile::tempdir().expect("temp dir");
    let store = Arc::new(PlaintextFileStore::new(dir.path()));
    let me = account(EMAIL);
    store
        .set(&me, &Secret::new(fixture.fake.issue_refresh_token(EMAIL)))
        .expect("store");
    let provider = fixture.provider(Arc::clone(&store) as Arc<dyn CredentialStore>);
    let token = provider.access_token(&me).await.expect("token");

    let mut files = 0;
    for entry in std::fs::read_dir(dir.path()).expect("read dir").flatten() {
        files += 1;
        let content = std::fs::read_to_string(entry.path()).expect("read");
        assert!(
            !content.contains(token.secret.expose()),
            "the access token is on disk"
        );
    }
    assert_eq!(files, 1, "only the refresh token is persisted");
    fixture.shutdown().await;
}

#[tokio::test]
async fn debug_output_shows_no_token() {
    let fixture = Fixture::start().await;
    let (provider, _store, refresh) = fixture.provider_with_refresh_token();
    let token = provider.access_token(&account(EMAIL)).await.expect("token");
    let shown = format!("{provider:?} {token:?}");
    assert!(!shown.contains(token.secret.expose()));
    assert!(!shown.contains(refresh.expose()));
    assert!(!shown.contains(&fixture.info.client_secret));
    fixture.shutdown().await;
}

#[tokio::test]
async fn token_endpoint_faults_become_typed_errors() {
    let fixture = Fixture::start().await;
    let (provider, _store, _refresh) = fixture.provider_with_refresh_token();
    fixture
        .fake
        .set_faults(vec![Fault::Token(TokenFault::MalformedJson)]);
    let error = provider
        .access_token(&account(EMAIL))
        .await
        .expect_err("malformed");
    assert!(
        matches!(error, AuthError::TokenExchange(TokenProblem::Malformed)),
        "{error:?}"
    );
    fixture.shutdown().await;
}
