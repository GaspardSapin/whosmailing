//! The login flow against the fake Gmail (spec 03 sections 5.2 and 14): URL parameters, PKCE verified by the
//! fake, the grant, denial, timeout, cancellation, port in use, and the checks on the token response.

mod common;

use std::time::{Duration, Instant};

use common::{
    EMAIL, Fixture, PATIENCE, account, browse_to_the_end, is_listening, loopback_port, query_param,
};
use tokio_util::sync::CancellationToken;
use whosmailing_auth::testing::simulate_consent;
use whosmailing_auth::{AuthError, Grant, TokenProblem};
use whosmailing_fake_imap::{Consent, FakeAccount, FakeConfig, Fault, TokenFault};
use whosmailing_net::GMAIL_SCOPE;

/// Runs a whole login: the flow in the foreground, the simulated browser beside it.
async fn login(fixture: &Fixture) -> Result<Grant, AuthError> {
    let pending = fixture.flow().begin(&account(EMAIL)).await.expect("begin");
    let url = pending.auth_url().clone();
    let cancel = CancellationToken::new();
    let (grant, browser) = tokio::join!(
        pending.complete(PATIENCE, &cancel),
        simulate_consent(&url, &fixture.endpoints)
    );
    if grant.is_ok() {
        browser.expect("the simulated browser finishes");
    }
    grant
}

#[tokio::test]
async fn the_authorization_url_carries_exactly_what_the_spec_asks() {
    let fixture = Fixture::start().await;
    let pending = fixture
        .flow()
        .begin(&account("Me@Gmail.com"))
        .await
        .expect("begin");
    let url = pending.auth_url();
    let param = |name: &str| query_param(url, name).unwrap_or_else(|| panic!("missing {name}"));

    assert_eq!(
        url.as_str().split('?').next(),
        Some(fixture.info.auth_url().as_str())
    );
    assert_eq!(param("response_type"), "code");
    assert_eq!(param("client_id"), fixture.info.client_id);
    assert_eq!(param("scope"), GMAIL_SCOPE);
    assert_eq!(param("scope"), "https://mail.google.com/");
    assert_eq!(param("code_challenge_method"), "S256");
    assert_eq!(param("access_type"), "offline");
    assert_eq!(param("prompt"), "consent");
    assert_eq!(param("login_hint"), "me@gmail.com");
    let port = loopback_port(url);
    assert_eq!(
        param("redirect_uri"),
        format!("http://127.0.0.1:{port}/callback")
    );
    // S256 challenge: base64url of a SHA-256 digest, 43 characters, no padding.
    let challenge = param("code_challenge");
    assert_eq!(challenge.len(), 43);
    assert!(
        challenge
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    );
    // 32 random bytes of state, base64url.
    assert!(param("state").len() >= 43);
    // Nothing that must stay secret travels in the URL.
    for forbidden in [
        "code_verifier",
        "client_secret",
        "refresh_token",
        "password",
    ] {
        assert!(query_param(url, forbidden).is_none(), "{forbidden}");
    }
    assert!(!url.as_str().contains(&fixture.info.client_secret));
    // The scope is the only one asked for.
    assert_eq!(url.query_pairs().filter(|(k, _)| k == "scope").count(), 1);
    fixture.shutdown().await;
}

#[tokio::test]
async fn two_logins_never_share_a_port_a_state_or_a_challenge() {
    let fixture = Fixture::start().await;
    let flow = fixture.flow();
    let first = flow.begin(&account(EMAIL)).await.expect("first");
    let second = flow.begin(&account(EMAIL)).await.expect("second");
    for name in ["state", "code_challenge", "redirect_uri"] {
        assert_ne!(
            query_param(first.auth_url(), name),
            query_param(second.auth_url(), name),
            "{name}"
        );
    }
    fixture.shutdown().await;
}

#[tokio::test]
async fn pending_login_debug_hides_the_state_and_the_url() {
    let fixture = Fixture::start().await;
    let pending = fixture.flow().begin(&account(EMAIL)).await.expect("begin");
    let shown = format!("{pending:?}");
    let state = query_param(pending.auth_url(), "state").expect("state");
    let challenge = query_param(pending.auth_url(), "code_challenge").expect("challenge");
    assert!(
        !shown.contains(&state) && !shown.contains(&challenge),
        "{shown}"
    );
    assert!(
        !shown.contains("login_hint") && !shown.contains(EMAIL),
        "{shown}"
    );
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_full_login_yields_a_grant_the_fake_accepts() {
    let fixture = Fixture::start().await;
    let grant = login(&fixture).await.expect("the login succeeds");

    assert!(!grant.refresh_token.is_empty());
    assert!(!grant.access_token.secret.is_empty());
    assert!(grant.scope.split(' ').any(|s| s == GMAIL_SCOPE));
    let left = grant
        .access_token
        .expires_at
        .saturating_duration_since(Instant::now());
    assert!(
        left > Duration::from_secs(3000) && left <= Duration::from_secs(3599),
        "{left:?}"
    );
    // The fake issued exactly these tokens (the grant debug text must not show them).
    let shown = format!("{grant:?}");
    assert!(shown.contains("redacted"));

    let requests = fixture.fake.http_requests();
    let paths: Vec<&str> = requests.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(
        paths.iter().filter(|p| p.ends_with("/auth")).count(),
        1,
        "{paths:?}"
    );
    assert_eq!(
        paths.iter().filter(|p| p.ends_with("/token")).count(),
        1,
        "{paths:?}"
    );
    assert!(!paths.iter().any(|p| p.ends_with("/revoke")));
    fixture.fake.assert_no_password_login();
    fixture.shutdown().await;
}

#[tokio::test]
async fn the_loopback_listener_is_closed_when_the_login_ends() {
    let fixture = Fixture::start().await;
    let pending = fixture.flow().begin(&account(EMAIL)).await.expect("begin");
    let port = loopback_port(pending.auth_url());
    let url = pending.auth_url().clone();
    let cancel = CancellationToken::new();
    let pending =
        pending.with_loopback_timeouts(Duration::from_millis(500), Duration::from_millis(800));
    assert!(is_listening(port).await);
    let (grant, _) = tokio::join!(
        pending.complete(PATIENCE, &cancel),
        simulate_consent(&url, &fixture.endpoints)
    );
    grant.expect("grant");
    // `/done` was served: the listener closes at once (or at the end of its window at the latest).
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(!is_listening(port).await);
    fixture.shutdown().await;
}

#[tokio::test]
async fn the_page_after_the_login_shows_a_check_or_a_cross() {
    let fixture = Fixture::start().await;
    let pending = fixture.flow().begin(&account(EMAIL)).await.expect("begin");
    let url = pending.auth_url().clone();
    let cancel = CancellationToken::new();
    let (grant, page) = tokio::join!(
        pending.complete(PATIENCE, &cancel),
        browse_to_the_end(&fixture.endpoints, &url)
    );
    grant.expect("grant");
    assert!(page.contains("&#10003;"), "{page}");

    // The same login with a token endpoint that leaves the refresh token out: the exchange fails, a cross shows.
    fixture
        .fake
        .set_faults(vec![Fault::Token(TokenFault::OmitRefreshToken)]);
    let pending = fixture.flow().begin(&account(EMAIL)).await.expect("begin");
    let url = pending.auth_url().clone();
    let cancel = CancellationToken::new();
    let (result, page) = tokio::join!(
        pending.complete(PATIENCE, &cancel),
        browse_to_the_end(&fixture.endpoints, &url)
    );
    assert!(matches!(
        result,
        Err(AuthError::TokenExchange(TokenProblem::MissingRefreshToken))
    ));
    assert!(page.contains("&#10007;"), "{page}");
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_refusal_at_the_consent_screen_is_denied() {
    let fixture = Fixture::with(FakeConfig::default().consent(Consent::Deny)).await;
    let result = login(&fixture).await;
    assert!(matches!(result, Err(AuthError::Denied)), "{result:?}");
    assert_eq!(result.expect_err("denied").code(), "authDenied");
    // No code was issued, so the token endpoint was never called.
    assert!(
        !fixture
            .fake
            .http_requests()
            .iter()
            .any(|r| r.path.ends_with("/token"))
    );
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_forged_state_does_not_end_the_flow_and_never_yields_a_grant() {
    let fixture = Fixture::with(FakeConfig::default().consent(Consent::WrongState)).await;
    let pending = fixture.flow().begin(&account(EMAIL)).await.expect("begin");
    let url = pending.auth_url().clone();
    let cancel = CancellationToken::new();
    let started = Instant::now();
    let (result, _) = tokio::join!(
        pending.complete(Duration::from_secs(1), &cancel),
        simulate_consent(&url, &fixture.endpoints)
    );
    // The redirect with the wrong state is refused; nobody else answers; the flow times out.
    assert!(
        matches!(result, Err(AuthError::TimedOut { secs: 1 })),
        "{result:?}"
    );
    assert!(started.elapsed() >= Duration::from_secs(1));
    assert!(
        !fixture
            .fake
            .http_requests()
            .iter()
            .any(|r| r.path.ends_with("/token"))
    );
    fixture.shutdown().await;
}

#[tokio::test]
async fn no_redirect_means_a_timeout_and_a_closed_listener() {
    let fixture = Fixture::with(FakeConfig::default().consent(Consent::NeverRedirect)).await;
    let pending = fixture.flow().begin(&account(EMAIL)).await.expect("begin");
    let port = loopback_port(pending.auth_url());
    let url = pending.auth_url().clone();
    let cancel = CancellationToken::new();
    let (result, browser) = tokio::join!(
        pending.complete(Duration::from_secs(1), &cancel),
        simulate_consent(&url, &fixture.endpoints)
    );
    browser.expect("the consent page answers");
    let error = result.expect_err("timeout");
    assert!(
        matches!(error, AuthError::TimedOut { secs: 1 }),
        "{error:?}"
    );
    assert_eq!(error.code(), "authTimedOut");
    assert!(!is_listening(port).await);
    fixture.shutdown().await;
}

#[tokio::test]
async fn cancelling_stops_the_flow_and_closes_the_listener() {
    let fixture = Fixture::with(FakeConfig::default().consent(Consent::NeverRedirect)).await;
    let pending = fixture.flow().begin(&account(EMAIL)).await.expect("begin");
    let port = loopback_port(pending.auth_url());
    let cancel = CancellationToken::new();
    let canceller = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        canceller.cancel();
    });
    let started = Instant::now();
    let result = pending.complete(PATIENCE, &cancel).await;
    assert!(matches!(result, Err(AuthError::Cancelled)), "{result:?}");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(!is_listening(port).await);
    fixture.shutdown().await;
}

#[tokio::test]
async fn an_already_cancelled_token_ends_the_flow_at_once() {
    let fixture = Fixture::start().await;
    let pending = fixture.flow().begin(&account(EMAIL)).await.expect("begin");
    let cancel = CancellationToken::new();
    cancel.cancel();
    let result = pending.complete(PATIENCE, &cancel).await;
    assert!(matches!(result, Err(AuthError::Cancelled)), "{result:?}");
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_busy_loopback_port_is_a_bind_failure() {
    let fixture = Fixture::start().await;
    let first = fixture.flow().begin(&account(EMAIL)).await.expect("begin");
    let port = loopback_port(first.auth_url());
    let result = fixture
        .flow()
        .with_loopback_port(port)
        .begin(&account(EMAIL))
        .await;
    let error = result.expect_err("the port is taken");
    assert_eq!(error.code(), "authFailed");
    assert!(error.to_string().contains("BindFailed"), "{error}");
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_wrong_client_secret_is_rejected_by_the_token_endpoint() {
    let fixture = Fixture::start().await;
    let mut client = fixture.client.clone();
    client.secret = whosmailing_net::Secret::new("not-the-secret");
    let flow = whosmailing_auth::LoginFlow::new(client, fixture.endpoints.clone()).expect("flow");
    let pending = flow.begin(&account(EMAIL)).await.expect("begin");
    let url = pending.auth_url().clone();
    let cancel = CancellationToken::new();
    let (result, _) = tokio::join!(
        pending.complete(PATIENCE, &cancel),
        simulate_consent(&url, &fixture.endpoints)
    );
    assert!(
        matches!(
            result,
            Err(AuthError::TokenExchange(TokenProblem::Rejected(
                "invalid_client"
            )))
        ),
        "{result:?}"
    );
    fixture.shutdown().await;
}

#[tokio::test]
async fn the_token_response_is_checked_for_refresh_token_and_scope() {
    let cases = [
        (
            TokenFault::OmitRefreshToken,
            TokenProblem::MissingRefreshToken,
        ),
        (TokenFault::WrongScope, TokenProblem::MissingScope),
        (TokenFault::OmitScope, TokenProblem::MissingScope),
    ];
    for (fault, expected) in cases {
        let fixture = Fixture::start().await;
        fixture.fake.set_faults(vec![Fault::Token(fault)]);
        let result = login(&fixture).await;
        match result {
            Err(AuthError::TokenExchange(problem)) => assert_eq!(problem, expected, "{fault:?}"),
            other => panic!("{fault:?}: {other:?}"),
        }
        fixture.shutdown().await;
    }
}

#[tokio::test]
async fn a_missing_expires_in_is_treated_as_five_minutes() {
    let fixture = Fixture::start().await;
    fixture
        .fake
        .set_faults(vec![Fault::Token(TokenFault::OmitExpiresIn)]);
    let grant = login(&fixture).await.expect("the login succeeds");
    let left = grant
        .access_token
        .expires_at
        .saturating_duration_since(Instant::now());
    assert!(
        left > Duration::from_secs(290) && left <= Duration::from_secs(300),
        "{left:?}"
    );
    fixture.shutdown().await;
}

#[tokio::test]
async fn the_address_is_a_hint_only_the_user_picks_the_account() {
    // The typed address and the account the user picks at the consent screen can differ: the flow does not
    // know (the engine finds out at the IMAP check, spec 03 section 7).
    let fixture = Fixture::with(
        FakeConfig::default()
            .account(FakeAccount::new("a@gmail.com"))
            .account(FakeAccount::new("b@gmail.com")),
    )
    .await;
    let pending = fixture
        .flow()
        .begin(&account("a@gmail.com"))
        .await
        .expect("begin");
    assert_eq!(
        query_param(pending.auth_url(), "login_hint").as_deref(),
        Some("a@gmail.com")
    );
    fixture.shutdown().await;
}
