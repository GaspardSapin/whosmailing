//! Tokens through the engine: expiry, the one retry on an IMAP rejection, a revoked grant, `token_status`.

mod common;

use common::*;
use whosmailing_bridge::TokenStatusReason;
use whosmailing_engine::{AccountRef, EngineError};
use whosmailing_fake_imap::Fault;
use whosmailing_imap::ImapError;

fn authenticates(env: &Env) -> usize {
    env.fake.commands_with_verb("AUTHENTICATE").len()
}

#[tokio::test]
async fn a_token_the_server_expired_is_refreshed_and_the_call_succeeds_once() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    let tokens_before = posts(&env.fake, "/token");
    let auth_before = authenticates(&env);

    // The server forgets the access token; the engine's cache still thinks it is fresh.
    env.fake.expire_access_tokens(EMAIL);
    let folders = env.engine.folders(AccountRef::Id(1)).await.unwrap();
    assert!(!folders.folders.is_empty());

    assert_eq!(
        authenticates(&env) - auth_before,
        2,
        "one rejected attempt, one retry"
    );
    assert_eq!(posts(&env.fake, "/token") - tokens_before, 1, "one refresh");
    // The refreshed token is cached: the next call needs neither a refresh nor a second attempt.
    let again = env.engine.folders(AccountRef::Id(1)).await.unwrap();
    assert_eq!(again, folders);
    assert_eq!(posts(&env.fake, "/token") - tokens_before, 1);
    assert_eq!(authenticates(&env) - auth_before, 3);
    env.finish().await;
}

#[tokio::test]
async fn a_second_rejection_is_reported_and_there_is_no_third_attempt() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    let auth_before = authenticates(&env);
    env.fake.set_faults(vec![Fault::AuthFailures(2)]);
    let result = env.engine.folders(AccountRef::Id(1)).await;
    assert!(
        matches!(result, Err(EngineError::Imap(ImapError::AuthRejected))),
        "{result:?}"
    );
    assert_eq!(authenticates(&env) - auth_before, 2);
    env.finish().await;
}

#[tokio::test]
async fn a_revoked_grant_is_auth_revoked_and_keeps_the_keyring_entry() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    env.fake.revoke_grants(EMAIL);
    let result = env.engine.folders(AccountRef::Id(1)).await;
    assert_eq!(code(&result), "authRevoked");
    assert!(
        env.stored_token(EMAIL).is_some(),
        "the entry stays for a re-login to overwrite"
    );
    let status = env.engine.token_status(AccountRef::Id(1)).await.unwrap();
    assert!(!status.valid);
    assert_eq!(status.reason, Some(TokenStatusReason::Revoked));
    assert!(status.expires_in_secs.is_none());
    env.finish().await;
}

#[tokio::test]
async fn token_status_does_one_refresh_and_no_imap() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    let tokens_before = posts(&env.fake, "/token");
    let commands_before = env.fake.commands().len();
    let status = env
        .engine
        .token_status(AccountRef::Email(EMAIL.into()))
        .await
        .unwrap();
    assert!(status.valid);
    assert!(status.reason.is_none());
    let left = status.expires_in_secs.expect("expiry");
    assert!((3500..=3599).contains(&left), "{left}");
    assert_eq!(posts(&env.fake, "/token") - tokens_before, 1);
    assert_eq!(
        env.fake.commands().len(),
        commands_before,
        "no IMAP command"
    );
    env.finish().await;
}

#[tokio::test]
async fn token_status_without_credentials_or_network_is_a_valid_false_answer() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    env.engine.logout(AccountRef::Id(1)).await.unwrap();
    // No refresh token any more: nothing to refresh with.
    let status = env.engine.token_status(AccountRef::Id(1)).await.unwrap();
    assert!(!status.valid);
    assert_eq!(status.reason, Some(TokenStatusReason::Revoked));
    env.finish().await;

    let env = self::env(standard()).await;
    env.login(EMAIL).await;
    let Env {
        fake,
        engine,
        dir,
        endpoints,
        db,
        credentials,
    } = env;
    fake.shutdown().await;
    let status = engine.token_status(AccountRef::Id(1)).await.unwrap();
    assert!(!status.valid);
    assert_eq!(status.reason, Some(TokenStatusReason::Unreachable));
    let _ = (dir, endpoints, db, credentials);
}

#[tokio::test]
async fn a_short_lived_token_is_refreshed_before_use_without_a_failed_attempt() {
    // The fake issues tokens that live 60 s: under the 120 s margin, so each use refreshes first.
    let env = env(standard().token_ttl(std::time::Duration::from_secs(60))).await;
    env.login(EMAIL).await;
    let tokens_before = posts(&env.fake, "/token");
    let auth_before = authenticates(&env);
    env.engine.folders(AccountRef::Id(1)).await.unwrap();
    assert_eq!(posts(&env.fake, "/token") - tokens_before, 1);
    assert_eq!(authenticates(&env) - auth_before, 1, "no rejected attempt");
    env.finish().await;
}

#[tokio::test]
async fn an_unreachable_imap_server_is_a_network_error_not_a_hang() {
    let env = env_with(standard(), |cfg| {
        cfg.timeouts.connect = std::time::Duration::from_millis(300);
        cfg.timeouts.tls = std::time::Duration::from_millis(300);
        cfg.timeouts.greeting = std::time::Duration::from_millis(300);
        cfg.timeouts.command = std::time::Duration::from_millis(500);
    })
    .await;
    env.login(EMAIL).await;
    env.fake.set_faults(vec![Fault::Delay(3_000)]);
    let started = std::time::Instant::now();
    let result = env.engine.folders(AccountRef::Id(1)).await;
    assert_eq!(code(&result), "networkUnavailable");
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    env.finish().await;
}
