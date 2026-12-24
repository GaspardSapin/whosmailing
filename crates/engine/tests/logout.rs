//! `logout`: revoke at Google, delete the local credentials whatever the revocation's outcome, keep the row.

mod common;

use common::*;
use whosmailing_bridge::CredentialState;
use whosmailing_engine::{AccountRef, EngineError};
use whosmailing_store::Store;

#[tokio::test]
async fn logout_revokes_deletes_the_entry_and_keeps_the_row() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    assert!(env.stored_token(EMAIL).is_some());

    let result = env
        .engine
        .logout(AccountRef::Email(EMAIL.into()))
        .await
        .unwrap();
    assert!(result.revoked);
    assert!(result.credentials_deleted);
    assert_eq!(posts(&env.fake, "/revoke"), 1);
    assert!(env.stored_token(EMAIL).is_none());

    // The account row and the mark stay: it now needs a reconnection.
    let listed = env.engine.accounts().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].credentials, CredentialState::Missing);
    let store = Store::open_read_only(&env.db).unwrap();
    assert_eq!(store.list_accounts().unwrap().len(), 1);

    // The fake no longer honors the grant.
    env.fake.assert_read_only();
    let after = env.engine.folders(AccountRef::Id(1)).await;
    assert_eq!(code(&after), "authRevoked");
    env.finish().await;
}

#[tokio::test]
async fn a_second_logout_has_nothing_left_to_do() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    env.engine.logout(AccountRef::Id(1)).await.unwrap();
    let again = env.engine.logout(AccountRef::Id(1)).await.unwrap();
    assert!(!again.revoked);
    assert!(!again.credentials_deleted);
    assert_eq!(
        posts(&env.fake, "/revoke"),
        1,
        "no second revocation request"
    );
    env.finish().await;
}

#[tokio::test]
async fn an_unreachable_google_never_blocks_the_local_deletion() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    // Take the fake down: the revocation cannot be sent.
    let Env {
        fake,
        engine,
        credentials,
        db,
        dir,
        endpoints,
    } = env;
    fake.shutdown().await;
    let result = engine.logout(AccountRef::Id(1)).await.unwrap();
    assert!(!result.revoked, "Google could not be reached");
    assert!(
        result.credentials_deleted,
        "the local entry is deleted anyway"
    );
    let email = whosmailing_auth::AccountEmail::parse(EMAIL).unwrap();
    assert!(
        whosmailing_auth::CredentialStore::get(&credentials, &email)
            .unwrap()
            .is_none()
    );
    let _ = (db, dir, endpoints);
}

#[tokio::test]
async fn an_already_revoked_grant_counts_as_revoked() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    // The user removed the grant at myaccount.google.com: Google now answers 400 invalid_token.
    env.fake.revoke_grants(EMAIL);
    let result = env.engine.logout(AccountRef::Id(1)).await.unwrap();
    assert!(result.revoked);
    assert!(result.credentials_deleted);
    env.finish().await;
}

#[tokio::test]
async fn logout_of_an_unknown_account_is_a_typed_error() {
    let env = env(standard()).await;
    let result = env.engine.logout(AccountRef::Id(5)).await;
    assert!(
        matches!(result, Err(EngineError::AccountNotFound)),
        "{result:?}"
    );
    env.login(EMAIL).await;
    assert_eq!(
        code(
            &env.engine
                .logout(AccountRef::Email("nobody@gmail.com".into()))
                .await
        ),
        "accountNotFound"
    );
    assert_eq!(
        code(&env.engine.logout(AccountRef::Email("???".into())).await),
        "invalidEmail"
    );
    env.finish().await;
}
