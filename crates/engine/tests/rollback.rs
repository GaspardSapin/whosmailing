//! The rollback of a login: once Google has issued a grant, every failure revokes it, and nothing half-saved is
//! left behind (spec 03 section 7, steps 3 to 5).

mod common;

use common::*;
use whosmailing_bridge::LoginPhase;
use whosmailing_engine::EngineError;
use whosmailing_fake_imap::FakeConfig;
use whosmailing_imap::ImapError;

#[tokio::test]
async fn a_typed_address_that_is_not_the_chosen_google_account_saves_nothing_and_revokes_the_grant()
{
    // The user types a@gmail.com but picks b@gmail.com at the consent screen: XOAUTH2 is refused.
    let mut config = FakeConfig::default()
        .account(whosmailing_fake_imap::FakeAccount::new(EMAIL))
        .account(whosmailing_fake_imap::FakeAccount::new("b@gmail.com"));
    config.consent_account = Some("b@gmail.com".to_owned());
    let env = env(config).await;

    let handle = env.start_and_consent(EMAIL).await.unwrap();
    let result = handle.wait().await;
    assert!(
        matches!(result, Err(EngineError::Imap(ImapError::AuthRejected))),
        "{result:?}"
    );
    assert_eq!(code(&result), "imapAuthFailed");

    let status = env.engine.login_status();
    assert_eq!(status.phase, LoginPhase::Failed);
    assert_eq!(status.error.unwrap().code, "imapAuthFailed");
    assert!(status.account.is_none() && status.folders.is_none());
    assert!(!env.db.exists(), "no database is created by a failed login");
    assert!(env.stored_token(EMAIL).is_none() && env.stored_token("b@gmail.com").is_none());
    assert_eq!(posts(&env.fake, "/token"), 1);
    assert_eq!(
        posts(&env.fake, "/revoke"),
        1,
        "the orphan grant was revoked"
    );
    env.finish().await;
}

#[tokio::test]
async fn a_keyring_that_cannot_save_revokes_the_grant_and_writes_no_row() {
    let store = arc(FailingStore::default());
    let shared = std::sync::Arc::clone(&store);
    let env = env_with(standard(), move |cfg| cfg.credentials = shared).await;

    let handle = env.start_and_consent(EMAIL).await.unwrap();
    let result = handle.wait().await;
    assert_eq!(code(&result), "keyringUnavailable");
    assert_eq!(store.sets.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(!env.db.exists(), "no database, so no row");
    assert_eq!(posts(&env.fake, "/revoke"), 1);
    assert_eq!(env.engine.login_status().phase, LoginPhase::Failed);
    env.finish().await;
}

#[tokio::test]
async fn a_store_that_cannot_save_deletes_the_entry_and_revokes_the_grant() {
    // A directory where the database file should be: `Store::open` refuses it.
    let env = env_with(standard(), |cfg| {
        std::fs::create_dir_all(&cfg.db_path).expect("a directory at the database path");
    })
    .await;

    let handle = env.start_and_consent(EMAIL).await.unwrap();
    let result = handle.wait().await;
    assert!(matches!(result, Err(EngineError::Store(_))), "{result:?}");
    assert!(
        env.stored_token(EMAIL).is_none(),
        "the entry written just before was deleted"
    );
    assert_eq!(posts(&env.fake, "/revoke"), 1);
    assert_eq!(env.engine.login_status().phase, LoginPhase::Failed);
    env.finish().await;
}

#[tokio::test]
async fn an_older_entry_is_kept_when_the_login_fails_before_the_save() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    let before = env.stored_token(EMAIL).unwrap();

    // The second login is refused at the mailbox check: the existing entry must survive untouched.
    env.fake
        .set_faults(vec![whosmailing_fake_imap::Fault::AuthFailures(1)]);
    let handle = env.start_and_consent(EMAIL).await.unwrap();
    let result = handle.wait().await;
    assert_eq!(code(&result), "imapAuthFailed");
    let after = env.stored_token(EMAIL).unwrap();
    assert!(before.ct_eq(after.expose()));
    assert_eq!(env.engine.accounts().await.unwrap().len(), 1);
    env.finish().await;
}

#[tokio::test]
async fn a_cancel_before_the_consent_leaves_no_trace() {
    let env = env(standard()).await;
    let handle = env.engine.start_login(EMAIL, no_browser()).await.unwrap();
    handle.cancel();
    handle.cancel(); // idempotent
    let result = handle.wait().await;
    assert_eq!(code(&result), "authCancelled");
    let status = env.engine.login_status();
    assert_eq!(status.phase, LoginPhase::Cancelled);
    assert_eq!(status.error.unwrap().code, "authCancelled");
    assert!(!env.db.exists());
    assert_eq!(posts(&env.fake, "/revoke"), 0);
    assert!(env.fake.commands().is_empty());
    env.finish().await;
}

#[tokio::test]
async fn an_unknown_oauth_client_is_never_redirected_and_the_waiting_login_can_be_cancelled() {
    let env = env_with(standard(), |cfg| {
        cfg.client = Some(whosmailing_auth::OAuthClient {
            id: "wrong-client".to_owned(),
            secret: whosmailing_net::Secret::new("wrong-secret"),
        });
    })
    .await;
    let handle = env.engine.start_login(EMAIL, no_browser()).await.unwrap();
    let url = handle.auth_url().unwrap();
    // The fake refuses the authorize request itself (unknown client id): the browser never gets redirected.
    whosmailing_auth::testing::simulate_consent(&url, &env.endpoints)
        .await
        .unwrap();
    handle.cancel();
    let result = handle.wait().await;
    assert_eq!(code(&result), "authCancelled");
    assert_eq!(posts(&env.fake, "/revoke"), 0);
    assert!(!env.db.exists());
    env.finish().await;
}
