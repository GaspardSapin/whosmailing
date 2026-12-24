//! The app-password method of the engine (spec 09 sections 8 and 9): login, the credential seam, one attempt
//! after a refusal, a revocation in the middle of a run, the method mark and the switch between methods. A fake
//! Gmail with `AUTHENTICATE PLAIN`, a plaintext credential directory, no real keyring, no network.
//!
//! The passwords are test constants of 16 letters; no real password is ever typed here (I78).

mod common;

use common::*;
use whosmailing_auth::testing::PlaintextFileStore;
use whosmailing_auth::{AccountEmail, AppPassword, CredentialStore};
use whosmailing_bridge::{AccountMethod, CredentialState, LoginPhase, LoginStatus, ReplacedAccess};
use whosmailing_engine::{AccountRef, EngineError, RunMode};
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, Fault, Locale, MessageLayout, Mutation, Profile,
};
use whosmailing_net::Secret;
use whosmailing_store::Store;

const GOOD: &str = "abcdabcdabcdabcd";
const OTHER: &str = "wxyzwxyzwxyzwxyz";

/// A fake that accepts `GOOD` for `EMAIL` with `exists` messages.
fn config(exists: u32) -> FakeConfig {
    FakeConfig::default().app_passwords(true).account(
        FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
            .with_scan_layout(MessageLayout::new(exists, exists + 1).seed(3))
            .with_app_password(GOOD),
    )
}

fn password(text: &str) -> AppPassword {
    AppPassword::parse(text).expect("a well-formed test password")
}

impl Env {
    /// The app-password credential directory, a second handle on what the engine stored.
    fn app_passwords(&self) -> PlaintextFileStore {
        PlaintextFileStore::new(self.dir.path().join("credentials").join("app-passwords"))
    }

    fn stored_app_password(&self, email: &str) -> Option<Secret> {
        let email = AccountEmail::parse(email).expect("email");
        self.app_passwords().get(&email).expect("readable")
    }

    /// A complete app-password login.
    async fn login_with_password(&self, email: &str, text: &str) -> Result<(), EngineError> {
        let handle = self
            .engine
            .start_app_password_login(email, password(text), no_browser())
            .await?;
        handle.wait().await.map(|_| ())
    }

    /// Like `login_with_password`, with the finished status.
    async fn login_status_with_password(&self, email: &str, text: &str) -> LoginStatus {
        let handle = self
            .engine
            .start_app_password_login(email, password(text), no_browser())
            .await
            .expect("start");
        handle.wait().await.expect("login")
    }

    /// The method mark in the database, as text.
    fn mark(&self) -> Option<String> {
        let store = Store::open_read_only(&self.db).ok()?;
        store.meta("account.1.auth").expect("meta")
    }
}

/// An environment with no OAuth client at all.
async fn env_no_client(config: FakeConfig) -> Env {
    env_with(config, |cfg| cfg.client = None).await
}

#[tokio::test]
async fn an_app_password_login_works_with_no_oauth_client_and_stores_the_entry_and_the_mark() {
    let env = env_no_client(config(40)).await;
    let handle = env
        .engine
        .start_app_password_login(EMAIL, password(GOOD), no_browser())
        .await
        .unwrap();
    let status = handle.wait().await.unwrap();
    assert_eq!(status.phase, LoginPhase::Done);
    let account = status.account.expect("the account");
    assert_eq!(account.method, AccountMethod::AppPassword);
    assert_eq!(account.credentials, CredentialState::Present);
    assert!(status.folders.is_some());

    assert!(env.stored_app_password(EMAIL).is_some());
    assert!(env.stored_token(EMAIL).is_none(), "no OAuth entry");
    assert_eq!(env.mark().as_deref(), Some("apppassword"));
    assert_eq!(
        posts(&env.fake, "/token"),
        0,
        "Google's token endpoint is never contacted"
    );
    env.fake.assert_auth_attempts(1);
    env.fake.assert_secret_not_logged(GOOD);
    env.fake.assert_plain_only_after_capability();
    env.fake.assert_plain_continuation_only();
    env.finish().await;
}

#[tokio::test]
async fn a_refused_password_is_one_attempt_and_stores_nothing() {
    let env = env_no_client(config(10)).await;
    let result = env.login_with_password(EMAIL, OTHER).await;
    assert_eq!(code(&result), "appPasswordRejected");
    assert_eq!(env.engine.login_status().phase, LoginPhase::Failed);
    env.fake.assert_auth_attempts(1);
    assert!(env.stored_app_password(EMAIL).is_none());
    assert!(!env.db.exists(), "no database is created by a failed login");
    env.fake.assert_secret_not_logged(OTHER);
    env.finish().await;
}

#[tokio::test]
async fn a_malformed_value_never_reaches_the_network_the_keyring_or_the_database() {
    // The format is checked by `AppPassword::parse`, before the engine is called (I62).
    for bad in [
        "",
        "short",
        "ABCDABCDABCDABCD",
        "abcdabcdabcdabc1",
        "abcdabcdabcdabcdx",
    ] {
        assert!(AppPassword::parse(bad).is_err(), "{bad:?}");
    }
    let env = env_no_client(config(10)).await;
    env.fake.assert_auth_attempts(0);
    assert!(!env.db.exists());
    assert!(env.stored_app_password(EMAIL).is_none());
    env.finish().await;
}

#[tokio::test]
async fn a_bad_address_is_refused_before_any_connection() {
    let env = env_no_client(config(10)).await;
    let result = env.login_with_password("not an address", GOOD).await;
    assert_eq!(code(&result), "invalidEmail");
    env.fake.assert_auth_attempts(0);
    env.finish().await;
}

#[tokio::test]
async fn a_typed_password_with_spaces_is_the_same_password() {
    let env = env_no_client(config(10)).await;
    env.login_with_password(EMAIL, "abcd abcd\u{a0}abcd\tabcd")
        .await
        .unwrap();
    env.fake.assert_auth_attempts(1);
    env.finish().await;
}

#[tokio::test]
async fn the_account_list_the_folders_and_the_status_work_without_an_oauth_client() {
    let env = env_no_client(config(20)).await;
    env.login_with_password(EMAIL, GOOD).await.unwrap();
    let accounts = env.engine.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].method, AccountMethod::AppPassword);
    assert_eq!(accounts[0].credentials, CredentialState::Present);

    let folders = env.engine.folders(AccountRef::Id(1)).await.unwrap();
    assert!(!folders.folders.is_empty());
    let view = env.engine.token_status(AccountRef::Id(1)).await.unwrap();
    assert!(view.valid && view.expires_in_secs.is_none());
    assert_eq!(posts(&env.fake, "/token"), 0);
    env.finish().await;
}

#[tokio::test]
async fn a_scan_and_a_sync_of_an_app_password_account_read_only() {
    let env = env_no_client(config(300)).await;
    env.login_with_password(EMAIL, GOOD).await.unwrap();
    let report = scan(&env, opts()).await.unwrap();
    assert_eq!(report.status.messages_done, 300);
    // A second run on a complete scan is a sync.
    scan(&env, opts()).await.unwrap();
    assert_eq!(reload(&env).len(), 300);
    env.fake.assert_secret_not_logged(GOOD);
    env.fake.assert_plain_only_after_capability();
    env.finish().await;
}

#[tokio::test]
async fn six_connections_with_a_wrong_stored_password_make_one_attempt() {
    let env = env_no_client(config(600)).await;
    env.login_with_password(EMAIL, GOOD).await.unwrap();
    // The user revokes the password at Google: the stored one is refused from now on.
    env.fake.set_faults(vec![Fault::AppPasswordRevokedAfter(0)]);
    let before = env.fake.auth_attempts();
    let mut o = opts();
    o.connections = 6;
    let result = scan(&env, o).await;
    assert_eq!(code(&result), "appPasswordRejected");
    // The start connection is the first and only attempt, the gate stops the rest: no packet, no retry.
    assert_eq!(env.fake.auth_attempts() - before, 1);
    assert_eq!(
        env.engine.scan_status().error.expect("error").code,
        "appPasswordRejected"
    );
    // Rejected stays rejected in this process: no packet at all, whatever the operation.
    let again = env.engine.folders(AccountRef::Id(1)).await;
    assert_eq!(code(&again), "appPasswordRejected");
    let state = env.engine.accounts().await.unwrap();
    assert_eq!(state[0].credentials, CredentialState::Rejected);
    assert_eq!(env.fake.auth_attempts() - before, 1);
    env.finish().await;
}

#[tokio::test]
async fn a_revocation_in_the_middle_of_a_scan_ends_it_with_progress_saved_and_a_rerun_finishes() {
    let env = env_no_client(config(900)).await;
    env.login_with_password(EMAIL, GOOD).await.unwrap();
    // The start connection and two workers succeed, every later authentication is refused.
    env.fake.set_faults(vec![Fault::AppPasswordRevokedAfter(3)]);
    let mut o = opts();
    o.connections = 6;
    let first = scan(&env, o).await;
    assert_eq!(code(&first), "appPasswordRejected");
    let attempts = env.fake.auth_attempts();
    // One attempt per connection (the login, the start, at most six workers), never a second one for the same
    // connection and none after the gate closed.
    assert!(attempts <= 1 + 1 + 6, "{attempts}");
    assert_eq!(
        env.engine
            .scan_status()
            .error
            .expect("a failed status")
            .code,
        "appPasswordRejected"
    );
    let saved = Store::open_read_only(&env.db)
        .unwrap()
        .load_model()
        .unwrap()
        .len();
    assert!(saved < 900, "the run stopped before the end ({saved})");
    let again = env.engine.folders(AccountRef::Id(1)).await;
    assert_eq!(code(&again), "appPasswordRejected");
    assert_eq!(
        env.fake.auth_attempts(),
        attempts,
        "a closed gate sends nothing"
    );

    // The user enters a working password: the rerun resumes and finishes the job.
    env.fake.set_faults(Vec::new());
    env.login_with_password(EMAIL, GOOD).await.unwrap();
    scan(&env, opts()).await.unwrap();
    assert_eq!(reload(&env).len(), 900);
    env.finish().await;
}

#[tokio::test]
async fn a_foreign_value_in_the_app_password_entry_is_missing_and_never_sent() {
    let env = env_no_client(config(10)).await;
    env.login_with_password(EMAIL, GOOD).await.unwrap();
    let email = AccountEmail::parse(EMAIL).unwrap();
    // A refresh token, a bad length, a capital letter: none is an app password.
    for foreign in ["1//SENTINEL_REFRESH_TOKEN", "short", "ABCDABCDABCDABCD"] {
        env.app_passwords()
            .set(&email, &Secret::new(foreign.to_owned()))
            .unwrap();
        let before = env.fake.auth_attempts();
        let result = env.engine.folders(AccountRef::Id(1)).await;
        assert_eq!(code(&result), "authRevoked", "{foreign}");
        assert_eq!(
            env.fake.auth_attempts(),
            before,
            "nothing was sent for {foreign}"
        );
        env.fake.assert_secret_not_logged(foreign);
        // A new login resets the gate for the next round.
        env.login_with_password(EMAIL, GOOD).await.unwrap();
    }
    env.finish().await;
}

#[tokio::test]
async fn a_missing_entry_is_a_missing_credential_with_no_packet() {
    let env = env_no_client(config(10)).await;
    env.login_with_password(EMAIL, GOOD).await.unwrap();
    let email = AccountEmail::parse(EMAIL).unwrap();
    env.app_passwords().delete(&email).unwrap();
    let before = env.fake.auth_attempts();
    let result = env.engine.folders(AccountRef::Id(1)).await;
    assert_eq!(code(&result), "authRevoked");
    assert_eq!(env.fake.auth_attempts(), before);
    let accounts = env.engine.accounts().await.unwrap();
    assert_eq!(accounts[0].credentials, CredentialState::Missing);
    env.finish().await;
}

#[tokio::test]
async fn a_database_of_the_earlier_release_has_missing_credentials_and_sends_nothing() {
    // Spec 11 I101 (I64): the database written by 0.10.0 holds an account marked `apppassword`, and the new keyring
    // entry does not exist yet.
    let env = env_no_client(config(10)).await;
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../store/tests/fixtures/db_0_10_0.db");
    std::fs::create_dir_all(env.db.parent().expect("a parent folder")).unwrap();
    std::fs::copy(fixture, &env.db).expect("copy the fixture");
    let accounts = env.engine.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].email, "user@example.com");
    assert_eq!(accounts[0].method, AccountMethod::AppPassword);
    assert_eq!(accounts[0].credentials, CredentialState::Missing);
    let result = env.engine.folders(AccountRef::Id(1)).await;
    assert_eq!(code(&result), "authRevoked");
    assert_eq!(env.fake.auth_attempts(), 0, "nothing is sent");
    env.finish().await;
}

#[tokio::test]
async fn an_unknown_method_mark_sends_nothing() {
    let env = env_no_client(config(10)).await;
    env.login_with_password(EMAIL, GOOD).await.unwrap();
    {
        let mut store = Store::open(&env.db).unwrap();
        store.set_meta("account.1.auth", "something-new").unwrap();
    }
    // A new engine: the seam remembers nothing about the mark.
    let env2 = env_with_same_db(&env).await;
    let before = env.fake.auth_attempts();
    let result = env2.folders(AccountRef::Id(1)).await;
    assert_eq!(code(&result), "authRevoked");
    assert_eq!(env.fake.auth_attempts(), before);
    let accounts = env2.accounts().await.unwrap();
    assert_eq!(accounts[0].credentials, CredentialState::Missing);
    env.finish().await;
}

/// A second engine on the same database, credential folder and fake as `env`.
async fn env_with_same_db(env: &Env) -> whosmailing_engine::Engine {
    let file = env.dir.path().join("fake-gmail.json");
    let conn = whosmailing_engine::FakeConnection::from_file(&file).unwrap();
    let cfg = whosmailing_engine::EngineConfig::fake(
        &conn,
        &env.dir.path().join("credentials"),
        env.db.clone(),
    );
    whosmailing_engine::Engine::new(cfg)
}

#[tokio::test]
async fn a_logout_deletes_the_entry_and_reports_no_revocation() {
    let env = env_no_client(config(10)).await;
    env.login_with_password(EMAIL, GOOD).await.unwrap();
    let result = env.engine.logout(AccountRef::Id(1)).await.unwrap();
    assert!(!result.revoked && result.credentials_deleted);
    assert_eq!(result.method, AccountMethod::AppPassword);
    assert!(env.stored_app_password(EMAIL).is_none());
    assert_eq!(posts(&env.fake, "/revoke"), 0);
    let accounts = env.engine.accounts().await.unwrap();
    assert_eq!(accounts[0].credentials, CredentialState::Missing);
    env.finish().await;
}

#[tokio::test]
async fn a_cancel_before_the_check_ends_ends_the_login_and_writes_nothing() {
    let env = env_no_client(config(10)).await;
    let handle = env
        .engine
        .start_app_password_login(EMAIL, password(GOOD), no_browser())
        .await
        .unwrap();
    handle.cancel();
    let result = handle.wait().await;
    // A cancel races the check: either it won (nothing stored) or the login had already completed.
    match result {
        Err(error) => {
            assert_eq!(error.code(), "authCancelled");
            assert!(env.stored_app_password(EMAIL).is_none());
            assert!(!env.db.exists());
        }
        Ok(_) => assert!(env.stored_app_password(EMAIL).is_some()),
    }
    env.finish().await;
}

// ---------------------------------------------------------------------------------------------------------------
// Switching the method (spec 09 D4)
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn switching_from_oauth_to_an_app_password_keeps_the_account_and_removes_the_grant() {
    let env = env(config(30)).await;
    env.login(EMAIL).await;
    assert!(env.stored_token(EMAIL).is_some());
    assert_eq!(env.mark().as_deref(), Some("oauth"));

    env.login_with_password(EMAIL, GOOD).await.unwrap();
    assert_eq!(env.mark().as_deref(), Some("apppassword"));
    assert!(env.stored_app_password(EMAIL).is_some());
    assert!(
        env.stored_token(EMAIL).is_none(),
        "the old entry is deleted last"
    );
    assert_eq!(posts(&env.fake, "/revoke"), 1, "the old grant was revoked");
    let accounts = env.engine.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].id, 1, "same account row");
    assert_eq!(accounts[0].method, AccountMethod::AppPassword);
    env.finish().await;
}

#[tokio::test]
async fn switching_from_an_app_password_to_oauth_keeps_the_account_and_deletes_the_password() {
    let env = env(config(30)).await;
    env.login_with_password(EMAIL, GOOD).await.unwrap();
    env.login(EMAIL).await;
    assert_eq!(env.mark().as_deref(), Some("oauth"));
    assert!(env.stored_token(EMAIL).is_some());
    assert!(env.stored_app_password(EMAIL).is_none());
    let accounts = env.engine.accounts().await.unwrap();
    assert_eq!(accounts[0].method, AccountMethod::OAuth);
    assert_eq!(accounts[0].credentials, CredentialState::Present);
    env.finish().await;
}

#[tokio::test]
async fn a_refused_new_password_leaves_the_oauth_account_untouched() {
    let env = env(config(30)).await;
    env.login(EMAIL).await;
    let result = env.login_with_password(EMAIL, OTHER).await;
    assert_eq!(code(&result), "appPasswordRejected");
    assert_eq!(env.mark().as_deref(), Some("oauth"));
    assert!(env.stored_token(EMAIL).is_some());
    assert!(env.stored_app_password(EMAIL).is_none());
    assert_eq!(posts(&env.fake, "/revoke"), 0);
    env.finish().await;
}

#[tokio::test]
async fn a_failing_app_password_keyring_leaves_the_oauth_account_untouched() {
    let store = arc(FailingStore::default());
    let shared = std::sync::Arc::clone(&store);
    let env = env_with(config(30), move |cfg| cfg.app_passwords = shared).await;
    env.login(EMAIL).await;
    let result = env.login_with_password(EMAIL, GOOD).await;
    assert_eq!(code(&result), "keyringUnavailable");
    assert_eq!(env.mark().as_deref(), Some("oauth"));
    assert!(env.stored_token(EMAIL).is_some());
    assert_eq!(posts(&env.fake, "/revoke"), 0, "the old grant is kept");
    env.finish().await;
}

#[tokio::test]
async fn a_failing_oauth_keyring_leaves_the_app_password_account_untouched() {
    let store = arc(FailingStore::default());
    let shared = std::sync::Arc::clone(&store);
    let env = env_with(config(30), move |cfg| cfg.credentials = shared).await;
    env.login_with_password(EMAIL, GOOD).await.unwrap();
    let handle = env.start_and_consent(EMAIL).await.unwrap();
    let result = handle.wait().await;
    assert_eq!(code(&result), "keyringUnavailable");
    assert_eq!(env.mark().as_deref(), Some("apppassword"));
    assert!(env.stored_app_password(EMAIL).is_some());
    env.finish().await;
}

#[tokio::test]
async fn a_switch_is_refused_while_a_run_holds_the_account() {
    let env = env(config(20_000)).await;
    env.login(EMAIL).await;
    let mut o = opts();
    o.connections = 1;
    let run = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
    let refused = env
        .engine
        .start_app_password_login(EMAIL, password(GOOD), no_browser())
        .await;
    env.engine.cancel_scan();
    let _ = run.wait().await;
    match refused {
        Err(error) => {
            assert_eq!(error.code(), "scanBusy");
            assert_eq!(env.mark().as_deref(), Some("oauth"));
            assert!(env.stored_app_password(EMAIL).is_none());
            env.fake.assert_auth_attempts(env.fake.auth_attempts());
        }
        Ok(_) => panic!("the switch must be refused while a scan runs"),
    }
    env.finish().await;
}

#[tokio::test]
async fn a_revocation_in_the_middle_of_a_sync_ends_it_and_the_rerun_finishes() {
    let env = env_no_client(config(300)).await;
    env.login_with_password(EMAIL, GOOD).await.unwrap();
    scan(&env, opts()).await.unwrap();
    // 900 new messages: the sync needs the workers, not only the start connection.
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::Append(900)])
        .unwrap();
    env.fake.set_faults(vec![Fault::AppPasswordRevokedAfter(1)]);
    let mut o = opts();
    o.connections = 6;
    o.mode = RunMode::SyncOnly;
    let first = scan(&env, o).await;
    assert_eq!(code(&first), "appPasswordRejected");
    let attempts = env.fake.auth_attempts();
    assert_eq!(
        code(&env.engine.folders(AccountRef::Id(1)).await),
        "appPasswordRejected"
    );
    assert_eq!(
        env.fake.auth_attempts(),
        attempts,
        "a closed gate sends nothing"
    );

    env.fake.set_faults(Vec::new());
    env.login_with_password(EMAIL, GOOD).await.unwrap();
    let mut o = opts();
    o.mode = RunMode::SyncOnly;
    scan(&env, o).await.unwrap();
    assert_eq!(reload(&env).len(), 1200);
    env.finish().await;
}

#[tokio::test]
async fn a_revocation_in_the_middle_of_an_attachments_pass_ends_it_and_the_rerun_finishes() {
    let env = env_no_client(config(900)).await;
    env.login_with_password(EMAIL, GOOD).await.unwrap();
    scan(&env, opts()).await.unwrap();
    env.fake.set_faults(vec![Fault::AppPasswordRevokedAfter(1)]);
    let mut o = opts();
    o.connections = 6;
    o.mode = RunMode::Attachments;
    o.attach_window_rows = 50;
    let first = scan(&env, o).await;
    assert_eq!(code(&first), "appPasswordRejected");

    env.fake.set_faults(Vec::new());
    env.login_with_password(EMAIL, GOOD).await.unwrap();
    let mut o = opts();
    o.mode = RunMode::Attachments;
    o.attach_window_rows = 50;
    let report = scan(&env, o).await.unwrap();
    assert!(report.summary.complete || report.status.messages_done > 0);
    env.finish().await;
}

#[tokio::test]
async fn a_store_that_cannot_save_leaves_no_entry_and_no_row() {
    // A directory where the database file should be: `Store::open` refuses it.
    let env = env_with(config(10), |cfg| {
        std::fs::create_dir_all(&cfg.db_path).expect("a directory at the database path");
        cfg.client = None;
    })
    .await;
    let result = env.login_with_password(EMAIL, GOOD).await;
    assert!(matches!(result, Err(EngineError::Store(_))), "{result:?}");
    assert!(
        env.stored_app_password(EMAIL).is_none(),
        "the entry written just before was deleted"
    );
    assert_eq!(env.engine.login_status().phase, LoginPhase::Failed);
    env.fake.assert_auth_attempts(1);
    env.finish().await;
}

#[tokio::test]
async fn a_keyring_that_cannot_save_writes_no_row() {
    let store = arc(FailingStore::default());
    let shared = std::sync::Arc::clone(&store);
    let env = env_with(config(10), move |cfg| {
        cfg.app_passwords = shared;
        cfg.client = None;
    })
    .await;
    let result = env.login_with_password(EMAIL, GOOD).await;
    assert_eq!(code(&result), "keyringUnavailable");
    assert_eq!(store.sets.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(!env.db.exists(), "no database, so no row");
    env.finish().await;
}

// ---------------------------------------------------------------------------------------------------------------
// What a switch tells about the old access, and logout of both entries
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_first_login_and_a_same_method_login_replace_nothing() {
    let env = env_no_client(config(10)).await;
    assert_eq!(
        env.login_status_with_password(EMAIL, GOOD).await.replaced,
        None
    );
    assert_eq!(
        env.login_status_with_password(EMAIL, GOOD).await.replaced,
        None
    );
    env.finish().await;
}

#[tokio::test]
async fn a_switch_to_an_app_password_reports_the_revoked_grant() {
    let env = env(config(10)).await;
    env.login(EMAIL).await;
    let status = env.login_status_with_password(EMAIL, GOOD).await;
    assert_eq!(
        status.replaced,
        Some(ReplacedAccess {
            method: AccountMethod::OAuth,
            removed_here: true,
            revoked_at_google: true,
        })
    );
    env.finish().await;
}

#[tokio::test]
async fn an_offline_switch_with_no_oauth_client_left_still_works_and_says_not_revoked() {
    let first = env(config(10)).await;
    first.login(EMAIL).await;
    // A new engine on the same data with no OAuth client at all (and the fake no longer reachable for revoking:
    // there is no client to ask with).
    let file = first.dir.path().join("fake-gmail.json");
    let conn = whosmailing_engine::FakeConnection::from_file(&file).unwrap();
    let mut cfg = whosmailing_engine::EngineConfig::fake(
        &conn,
        &first.dir.path().join("credentials"),
        first.db.clone(),
    );
    cfg.client = None;
    let engine = whosmailing_engine::Engine::new(cfg);
    let status = engine
        .start_app_password_login(EMAIL, password(GOOD), no_browser())
        .await
        .unwrap()
        .wait()
        .await
        .expect("the login does not fail because the old grant could not be revoked");
    assert_eq!(
        status.replaced,
        Some(ReplacedAccess {
            method: AccountMethod::OAuth,
            removed_here: true,
            revoked_at_google: false,
        })
    );
    assert_eq!(posts(&first.fake, "/revoke"), 0);
    assert!(
        first.stored_token(EMAIL).is_none(),
        "the local entry is gone anyway"
    );
    assert_eq!(first.mark().as_deref(), Some("apppassword"));
    first.finish().await;
}

#[tokio::test]
async fn a_switch_to_oauth_reports_the_removed_password_and_never_a_revocation() {
    let env = env(config(10)).await;
    env.login_with_password(EMAIL, GOOD).await.unwrap();
    let handle = env.start_and_consent(EMAIL).await.unwrap();
    let status = handle.wait().await.unwrap();
    assert_eq!(
        status.replaced,
        Some(ReplacedAccess {
            method: AccountMethod::AppPassword,
            removed_here: true,
            revoked_at_google: false,
        })
    );
    env.finish().await;
}

#[tokio::test]
async fn a_switch_whose_old_entry_was_already_gone_says_nothing_is_left() {
    let env = env(config(10)).await;
    env.login(EMAIL).await;
    let email = AccountEmail::parse(EMAIL).unwrap();
    env.credentials.delete(&email).unwrap();
    let status = env.login_status_with_password(EMAIL, GOOD).await;
    assert_eq!(
        status.replaced,
        Some(ReplacedAccess {
            method: AccountMethod::OAuth,
            removed_here: true,
            revoked_at_google: false,
        })
    );
    env.finish().await;
}

#[tokio::test]
async fn logout_deletes_both_entries_whatever_the_mark_says() {
    let email = AccountEmail::parse(EMAIL).unwrap();
    // 1. An app-password account with an orphan refresh token (a kill between the keyring write and the marks).
    let env1 = env(config(10)).await;
    env1.login_with_password(EMAIL, GOOD).await.unwrap();
    env1.credentials
        .set(&email, &Secret::new("1//SENTINEL_ORPHAN".to_owned()))
        .unwrap();
    let result = env1.engine.logout(AccountRef::Id(1)).await.unwrap();
    assert!(result.credentials_deleted);
    assert_eq!(result.method, AccountMethod::AppPassword);
    assert!(env1.stored_token(EMAIL).is_none() && env1.stored_app_password(EMAIL).is_none());
    assert_eq!(
        posts(&env1.fake, "/revoke"),
        1,
        "the orphan grant is revoked: there was one"
    );
    env1.finish().await;

    // 2. An OAuth account with an orphan app password: no grant, no revocation call, both entries gone.
    let env2 = env(config(10)).await;
    env2.login(EMAIL).await;
    env2.app_passwords()
        .set(&email, &Secret::new(GOOD.to_owned()))
        .unwrap();
    let result = env2.engine.logout(AccountRef::Id(1)).await.unwrap();
    assert_eq!(result.method, AccountMethod::OAuth);
    assert!(env2.stored_token(EMAIL).is_none() && env2.stored_app_password(EMAIL).is_none());
    env2.finish().await;

    // 3. An unknown mark: still both entries, never a stuck account.
    let env3 = env_no_client(config(10)).await;
    env3.login_with_password(EMAIL, GOOD).await.unwrap();
    {
        let mut store = Store::open(&env3.db).unwrap();
        store.set_meta("account.1.auth", "something-new").unwrap();
    }
    let engine = env_with_same_db(&env3).await;
    let result = engine.logout(AccountRef::Id(1)).await.unwrap();
    assert!(result.credentials_deleted && !result.revoked);
    assert!(env3.stored_app_password(EMAIL).is_none());
    env3.finish().await;
}

/// A store that reads and writes like the plaintext one but whose deletion always fails.
#[derive(Debug)]
struct UndeletableStore(PlaintextFileStore);

impl CredentialStore for UndeletableStore {
    fn kind(&self) -> &'static str {
        "memory"
    }
    fn get(&self, account: &AccountEmail) -> Result<Option<Secret>, whosmailing_auth::AuthError> {
        self.0.get(account)
    }
    fn set(
        &self,
        account: &AccountEmail,
        secret: &Secret,
    ) -> Result<(), whosmailing_auth::AuthError> {
        self.0.set(account, secret)
    }
    fn delete(&self, _account: &AccountEmail) -> Result<bool, whosmailing_auth::AuthError> {
        Err(whosmailing_auth::AuthError::Keyring(
            whosmailing_auth::KeyringProblem::Unavailable,
        ))
    }
}

fn credentials_root(cfg: &whosmailing_engine::EngineConfig) -> std::path::PathBuf {
    cfg.db_path
        .parent()
        .and_then(std::path::Path::parent)
        .expect("the test root")
        .join("credentials")
}

#[tokio::test]
async fn a_failing_deletion_of_the_old_grant_entry_says_it_is_still_there_and_the_login_works() {
    let env = env_with(config(10), |cfg| {
        let base = credentials_root(cfg);
        cfg.credentials = arc(UndeletableStore(PlaintextFileStore::new(base)));
    })
    .await;
    env.login(EMAIL).await;
    let status = env.login_status_with_password(EMAIL, GOOD).await;
    let replaced = status.replaced.expect("a switch");
    assert_eq!(replaced.method, AccountMethod::OAuth);
    assert!(
        !replaced.removed_here,
        "the deletion failed: an entry is left"
    );
    assert!(env.stored_token(EMAIL).is_some());
    assert_eq!(env.mark().as_deref(), Some("apppassword"));
    env.finish().await;
}

#[tokio::test]
async fn a_failing_deletion_of_the_old_password_entry_says_it_is_still_there_and_the_login_works() {
    let env = env_with(config(10), |cfg| {
        let base = credentials_root(cfg).join("app-passwords");
        cfg.app_passwords = arc(UndeletableStore(PlaintextFileStore::new(base)));
    })
    .await;
    env.login_with_password(EMAIL, GOOD).await.unwrap();
    let handle = env.start_and_consent(EMAIL).await.unwrap();
    let status = handle.wait().await.unwrap();
    let replaced = status.replaced.expect("a switch");
    assert_eq!(replaced.method, AccountMethod::AppPassword);
    assert!(!replaced.removed_here);
    assert!(!replaced.revoked_at_google);
    assert!(env.stored_app_password(EMAIL).is_some());
    assert_eq!(env.mark().as_deref(), Some("oauth"));
    env.finish().await;
}
