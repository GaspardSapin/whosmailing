//! Revocation (spec 03 section 5.3): the grant is revoked at the fake, an already-invalid token is reported as
//! such, and every failure is a typed error (the caller deletes the local entry whatever happens).

mod common;

use std::time::{Duration, Instant};

use common::stub::{self, Answer};
use common::{EMAIL, Fixture, account};
use std::sync::Arc;
use whosmailing_auth::{AuthError, MemoryStore, RevokeOutcome, TokenProblem, TokenProvider};
use whosmailing_net::{NetError, Secret};

fn provider_for(endpoints: whosmailing_net::Endpoints) -> TokenProvider {
    let client = whosmailing_auth::OAuthClient {
        id: "id".to_owned(),
        secret: Secret::new("secret"),
    };
    TokenProvider::new(client, endpoints, Arc::new(MemoryStore::new())).expect("provider")
}

#[tokio::test]
async fn revoking_a_live_grant_works_and_kills_the_refresh_token() {
    let fixture = Fixture::start().await;
    let (provider, _store, refresh) = fixture.provider_with_refresh_token();
    let outcome = provider.revoke(&refresh).await.expect("revoked");
    assert_eq!(outcome, RevokeOutcome::Revoked);
    assert!(
        fixture
            .fake
            .http_requests()
            .iter()
            .any(|r| r.path.ends_with("/revoke"))
    );
    // The grant is gone: a refresh now says so.
    let error = provider
        .access_token(&account(EMAIL))
        .await
        .expect_err("revoked");
    assert!(matches!(error, AuthError::Revoked), "{error:?}");
    fixture.shutdown().await;
}

#[tokio::test]
async fn revoking_twice_reports_an_already_invalid_token() {
    let fixture = Fixture::start().await;
    let (provider, _store, refresh) = fixture.provider_with_refresh_token();
    assert_eq!(
        provider.revoke(&refresh).await.expect("first"),
        RevokeOutcome::Revoked
    );
    assert_eq!(
        provider.revoke(&refresh).await.expect("second"),
        RevokeOutcome::AlreadyInvalid
    );
    // A token the fake never issued is just as invalid.
    let unknown = Secret::new("1//fake.never-issued");
    assert_eq!(
        provider.revoke(&unknown).await.expect("unknown"),
        RevokeOutcome::AlreadyInvalid
    );
    fixture.shutdown().await;
}

#[tokio::test]
async fn the_token_travels_in_a_form_body_to_the_revocation_endpoint_only() {
    let answers = stub::start(|_| Answer::json(200, "{}")).await;
    let provider = provider_for(answers.endpoints.clone());
    let token = Secret::new("1//g+odd/chars=&x");
    provider.revoke(&token).await.expect("revoked");
    let seen = answers.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, "POST");
    assert!(seen[0].path.ends_with("/revoke"), "{}", seen[0].path);
    assert!(
        !seen[0].path.contains("1//g"),
        "the token must not be in the URL"
    );
    assert_eq!(seen[0].body, "token=1%2F%2Fg%2Bodd%2Fchars%3D%26x");
}

#[tokio::test]
async fn a_server_error_is_a_typed_error() {
    let answers =
        stub::start(|_| Answer::json(503, r#"{"error":"temporarily_unavailable"}"#)).await;
    let error = provider_for(answers.endpoints.clone())
        .revoke(&Secret::new("t"))
        .await
        .expect_err("5xx");
    assert!(
        matches!(
            error,
            AuthError::TokenExchange(TokenProblem::Rejected("server_error"))
        ),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_redirect_is_not_followed() {
    let answers = stub::start(|seen| {
        if seen.path.ends_with("/revoke") {
            Answer::Redirect(302, "/followed".to_owned())
        } else {
            Answer::json(200, "{}")
        }
    })
    .await;
    let error = provider_for(answers.endpoints.clone())
        .revoke(&Secret::new("t"))
        .await
        .expect_err("302");
    assert!(
        matches!(error, AuthError::TokenExchange(TokenProblem::Rejected(_))),
        "{error:?}"
    );
    assert_eq!(answers.seen().len(), 1);
    assert_eq!(answers.count("/followed"), 0);
}

#[tokio::test]
async fn an_unreachable_server_is_a_network_error_quickly() {
    let fixture = Fixture::start().await;
    let (provider, _store, refresh) = fixture.provider_with_refresh_token();
    fixture.shutdown().await;
    let started = Instant::now();
    let error = provider.revoke(&refresh).await.expect_err("gone");
    assert!(matches!(error, AuthError::Network(_)), "{error:?}");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn a_server_that_never_answers_hits_the_revocation_timeout() {
    // The stub sends a head and then drips: the revocation budget (shortened here) ends the call.
    let answers = stub::start(|_| Answer::Drip {
        announced: 1000,
        sent: 1000,
        pause: Duration::from_millis(100),
    })
    .await;
    let provider =
        provider_for(answers.endpoints.clone()).with_revoke_timeout(Duration::from_millis(400));
    let started = Instant::now();
    let error = provider
        .revoke(&Secret::new("t"))
        .await
        .expect_err("timeout");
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
async fn errors_never_contain_the_token() {
    let answers = stub::start(|seen| {
        Answer::json(
            400,
            format!(r#"{{"error":"x","error_description":"{}"}}"#, seen.body),
        )
    })
    .await;
    let error = provider_for(answers.endpoints.clone())
        .revoke(&Secret::new("SENTINEL_REFRESH_TOKEN"))
        .await
        .expect_err("400");
    let shown = format!("{error} {error:?}");
    assert!(!shown.contains("SENTINEL"), "{shown}");
}
