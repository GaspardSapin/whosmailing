//! A hostile token endpoint (spec 03 sections 5.2 and 14, invariant I8): redirects are not followed, bodies
//! are capped, bad JSON and slow bodies are typed errors, and nothing the server says reaches an error text.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::stub::{self, Answer};
use common::{EMAIL, Fixture, account};
use whosmailing_auth::{
    AuthError, CredentialStore, LoginFlow, MemoryStore, OAuthClient, TokenProblem, TokenProvider,
};
use whosmailing_fake_imap::{Fault, TokenFault};
use whosmailing_net::{NetError, Secret};

fn client() -> OAuthClient {
    OAuthClient {
        id: "id".to_owned(),
        secret: Secret::new("secret"),
    }
}

/// A provider over `endpoints` whose store holds a refresh token.
fn provider(endpoints: whosmailing_net::Endpoints) -> TokenProvider {
    let store = Arc::new(MemoryStore::new());
    store
        .set(&account(EMAIL), &Secret::new("REFRESH"))
        .expect("store");
    TokenProvider::new(client(), endpoints, store as Arc<dyn CredentialStore>).expect("provider")
}

#[tokio::test]
async fn a_redirect_from_the_token_endpoint_is_not_followed() {
    let answers = stub::start(|seen| {
        if seen.path.ends_with("/token") {
            Answer::Redirect(301, "/followed".to_owned())
        } else {
            Answer::json(
                200,
                r#"{"access_token":"TRAP","token_type":"Bearer","expires_in":3599}"#,
            )
        }
    })
    .await;
    let error = provider(answers.endpoints.clone())
        .access_token(&account(EMAIL))
        .await
        .expect_err("301");
    assert!(
        matches!(error, AuthError::TokenExchange(TokenProblem::Malformed)),
        "{error:?}"
    );
    assert_eq!(
        answers.count("/followed"),
        0,
        "the redirect target was requested"
    );
    assert_eq!(answers.seen().len(), 1, "no second request");
}

#[tokio::test]
async fn the_fake_redirect_fault_is_not_followed_either() {
    let fixture = Fixture::start().await;
    let (provider, _store, _refresh) = fixture.provider_with_refresh_token();
    fixture
        .fake
        .set_faults(vec![Fault::Token(TokenFault::Redirect)]);
    let error = provider
        .access_token(&account(EMAIL))
        .await
        .expect_err("301");
    assert!(
        matches!(error, AuthError::TokenExchange(TokenProblem::Malformed)),
        "{error:?}"
    );
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_body_over_64_kib_is_too_large() {
    let fixture = Fixture::start().await;
    let (provider, _store, _refresh) = fixture.provider_with_refresh_token();
    fixture
        .fake
        .set_faults(vec![Fault::Token(TokenFault::HugeBody)]);
    let error = provider
        .access_token(&account(EMAIL))
        .await
        .expect_err("70 KiB");
    assert!(
        matches!(error, AuthError::TokenExchange(TokenProblem::TooLarge)),
        "{error:?}"
    );
    assert_eq!(error.code(), "authFailed");
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_response_announcing_more_than_the_cap_is_refused() {
    // The response announces 100 KiB, over the 64 KiB cap: it is refused from its head, before the body.
    let answers =
        stub::start(|_| Answer::Reply(200, "application/json", " ".repeat(100 * 1024))).await;
    let error = provider(answers.endpoints.clone())
        .access_token(&account(EMAIL))
        .await
        .expect_err("too large");
    assert!(
        matches!(error, AuthError::TokenExchange(TokenProblem::TooLarge)),
        "{error:?}"
    );
}

#[tokio::test]
async fn bad_json_empty_and_wrongly_shaped_bodies_are_malformed() {
    for body in [
        "",
        "this is {not json",
        "[]",
        "null",
        r#"{"access_token":1}"#,
        r#"{"token_type":"Bearer"}"#,
    ] {
        let answers = stub::start(move |_| Answer::json(200, body)).await;
        let error = provider(answers.endpoints.clone())
            .access_token(&account(EMAIL))
            .await
            .expect_err(body);
        assert!(
            matches!(error, AuthError::TokenExchange(TokenProblem::Malformed)),
            "{body:?}: {error:?}"
        );
    }
}

#[tokio::test]
async fn a_slow_body_ends_at_the_total_timeout() {
    let answers = stub::start(|_| Answer::Drip {
        announced: 1000,
        sent: 1000,
        pause: Duration::from_millis(100),
    })
    .await;
    let provider = provider(answers.endpoints.clone())
        .with_http_timeouts(Duration::from_secs(2), Duration::from_millis(500))
        .expect("provider");
    let started = Instant::now();
    let error = provider
        .access_token(&account(EMAIL))
        .await
        .expect_err("slow");
    assert!(
        matches!(error, AuthError::Network(NetError::Timeout)),
        "{error:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn the_error_of_a_hostile_server_never_reaches_an_error_text() {
    let answers = stub::start(|_| {
        Answer::json(
            400,
            r#"{"error":"tok.SENTINEL_ACCESS","error_description":"refresh-SENTINEL SENTINEL_CLIENT_SECRET"}"#,
        )
    })
    .await;
    let error = provider(answers.endpoints.clone())
        .access_token(&account(EMAIL))
        .await
        .expect_err("400");
    let shown = format!("{error} {error:?}");
    assert!(
        !shown.contains("SENTINEL") && !shown.contains("tok.") && !shown.contains("1//"),
        "{shown}"
    );
    assert!(
        matches!(
            error,
            AuthError::TokenExchange(TokenProblem::Rejected("other"))
        ),
        "{error:?}"
    );
}

#[tokio::test]
async fn an_error_description_that_echoes_the_refresh_token_is_not_repeated() {
    let fixture = Fixture::start().await;
    let (provider, _store, refresh) = fixture.provider_with_refresh_token();
    fixture
        .fake
        .set_faults(vec![Fault::Token(TokenFault::ErrorEchoesSecret)]);
    let error = provider
        .access_token(&account(EMAIL))
        .await
        .expect_err("invalid_grant");
    assert!(matches!(error, AuthError::Revoked), "{error:?}");
    let shown = format!("{error} {error:?}");
    assert!(!shown.contains(refresh.expose()), "{shown}");
    fixture.shutdown().await;
}

#[tokio::test]
async fn server_errors_are_rejections_with_a_whitelisted_word() {
    for (status, body, word) in [
        (400, r#"{"error":"invalid_client"}"#, "invalid_client"),
        (401, r#"{"error":"invalid_client"}"#, "invalid_client"),
        (400, r#"{"error":"invalid_request"}"#, "invalid_request"),
        (
            400,
            r#"{"error":"unauthorized_client"}"#,
            "unauthorized_client",
        ),
        (500, r#"{"error":"server_error"}"#, "server_error"),
        (400, r#"{"error":"something_new"}"#, "other"),
    ] {
        let answers = stub::start(move |_| Answer::json(status, body)).await;
        let error = provider(answers.endpoints.clone())
            .access_token(&account(EMAIL))
            .await
            .expect_err(body);
        match error {
            AuthError::TokenExchange(TokenProblem::Rejected(found)) => {
                assert_eq!(found, word, "{body}")
            }
            other => panic!("{status} {body}: {other:?}"),
        }
    }
}

#[tokio::test]
async fn a_flood_of_garbage_does_not_panic_the_flow_exchange() {
    // The same hostile endpoint through the login flow (the code exchange rather than the refresh).
    let fixture = Fixture::start().await;
    fixture
        .fake
        .set_faults(vec![Fault::Token(TokenFault::MalformedJson)]);
    let flow = LoginFlow::new(fixture.client.clone(), fixture.endpoints.clone()).expect("flow");
    let pending = flow.begin(&account(EMAIL)).await.expect("begin");
    let url = pending.auth_url().clone();
    let cancel = tokio_util::sync::CancellationToken::new();
    let (result, _) = tokio::join!(
        pending.complete(common::PATIENCE, &cancel),
        whosmailing_auth::testing::simulate_consent(&url, &fixture.endpoints)
    );
    let error = result.expect_err("malformed");
    assert!(
        matches!(error, AuthError::TokenExchange(TokenProblem::Malformed)),
        "{error:?}"
    );
    fixture.shutdown().await;
}
