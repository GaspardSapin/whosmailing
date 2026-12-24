//! The refusals of the start sequence and the guards around a running scan (spec 04 sections 6.1, 6.2, 17):
//! hidden `\All` / `\Sent`, a demo database, a scan already running, `<db>.lock` held, a mailbox too large,
//! logout during a scan. A refused scan changes nothing on disk and sends nothing but reads.

use std::time::Duration;

use crate::common::*;
use whosmailing_engine::{AccountRef, EngineError, ScanPhase, ScanProblem};
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, Fault, Locale, MessageLayout, Profile, gmail_mailboxes,
};
use whosmailing_store::{DbLock, Store};

fn reason(error: &EngineError) -> Option<String> {
    let wire = error.to_backend_error();
    match wire.details?.get("reason")? {
        whosmailing_bridge::DetailValue::Text(t) => Some(t.clone()),
        other => panic!("{other:?}"),
    }
}

/// What the database holds (accounts, mailboxes with their state, messages), to prove a refusal wrote nothing.
fn snapshot(env: &Env) -> String {
    let store = Store::open_read_only(&env.db).unwrap();
    format!(
        "{:?} {:?} {}",
        store.list_accounts().unwrap(),
        store.list_mailboxes().unwrap(),
        store.message_count().unwrap()
    )
}

#[tokio::test]
async fn a_hidden_all_mail_is_refused_with_its_reason() {
    let config = FakeConfig::default().account(FakeAccount::with_profile(
        EMAIL,
        Locale::En,
        Profile::HiddenAll,
    ));
    let env = scan_env_with(config, |_| {}).await;
    let before = snapshot(&env);
    let error = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .expect_err("refused");
    assert!(
        matches!(error, EngineError::Scan(ScanProblem::AllMailHidden)),
        "{error:?}"
    );
    assert_eq!(error.code(), "scanRefused");
    assert_eq!(reason(&error).as_deref(), Some("allMailHidden"));
    assert_eq!(snapshot(&env), before, "nothing was written");
    let status = env.engine.scan_status();
    assert_eq!(status.phase, ScanPhase::Failed);
    assert_eq!(status.error.map(|e| e.code), Some("scanRefused".to_owned()));
    // The lock was released and a later scan is possible once the account shows All Mail.
    drop(DbLock::acquire(&env.db).expect("the lock is free"));
    env.finish().await;
}

#[tokio::test]
async fn a_hidden_sent_folder_is_refused_but_a_hidden_trash_is_not() {
    let hide = |role: &str| {
        let boxes = gmail_mailboxes(Locale::En, Profile::Standard)
            .into_iter()
            .filter(|m| !m.attributes.iter().any(|a| a == role))
            .collect::<Vec<_>>();
        FakeConfig::default().account(
            FakeAccount::new(EMAIL)
                .with_mailboxes(boxes)
                .with_scan_layout(MessageLayout::new(100, 200).seed(3)),
        )
    };
    let env = scan_env_with(hide("\\Sent"), |_| {}).await;
    let error = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .expect_err("refused");
    assert_eq!(reason(&error).as_deref(), Some("sentHidden"));
    env.finish().await;

    let env = scan_env_with(hide("\\Trash"), |_| {}).await;
    let report = scan(&env, opts()).await.expect("a hidden Trash only warns");
    assert_eq!(report.status.phase, ScanPhase::Done);
    env.finish().await;
}

#[tokio::test]
async fn a_database_with_demo_data_is_refused() {
    let env = scan_env(100, 200, 1).await;
    {
        let mut store = Store::open(&env.db).unwrap();
        store.set_meta("demo_seed", "42").unwrap();
    }
    let error = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .expect_err("refused");
    assert!(
        matches!(error, EngineError::Scan(ScanProblem::DemoDatabase)),
        "{error:?}"
    );
    assert_eq!(reason(&error).as_deref(), Some("demoDatabase"));
    // Refused before any network: the only IMAP connection is the login's check.
    assert!(env.fake.fetch_log().is_empty());
    env.finish().await;
}

#[tokio::test]
async fn a_mailbox_with_too_many_messages_is_refused() {
    let env = scan_env(100, 200, 1).await;
    env.fake.set_faults(vec![Fault::ExistsLie {
        reported: 10_000_001,
    }]);
    let error = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .expect_err("refused");
    assert!(
        matches!(error, EngineError::Scan(ScanProblem::MailboxTooLarge)),
        "{error:?}"
    );
    assert_eq!(reason(&error).as_deref(), Some("mailboxTooLarge"));
    assert!(env.fake.fetch_log().is_empty());
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

#[tokio::test]
async fn a_lock_held_by_another_run_is_busy_and_nothing_is_touched() {
    let env = scan_env(100, 200, 1).await;
    let held = DbLock::acquire(&env.db).unwrap();
    let before = snapshot(&env);
    let connections = env.fake.imap_connections();
    let error = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .expect_err("busy");
    assert!(matches!(error, EngineError::DatabaseBusy), "{error:?}");
    assert_eq!(error.code(), "busy");
    assert_eq!(snapshot(&env), before);
    assert_eq!(
        env.fake.imap_connections(),
        connections,
        "no connection before the lock"
    );
    drop(held);
    let report = scan(&env, opts()).await.expect("free again");
    assert_eq!(report.status.phase, ScanPhase::Done);
    env.finish().await;
}

#[tokio::test]
async fn a_second_scan_and_a_logout_are_refused_while_one_runs() {
    let env = scan_env(2_000, 3_000, 2).await;
    env.fake.set_faults(vec![Fault::FetchDelay(15)]);
    let mut o = opts();
    o.connections = 1;
    let handle = env
        .engine
        .start_scan(AccountRef::Id(1), o.clone())
        .await
        .unwrap();

    let second = env
        .engine
        .start_scan(AccountRef::Id(1), o)
        .await
        .expect_err("busy");
    assert!(
        matches!(second, EngineError::Scan(ScanProblem::Busy)),
        "{second:?}"
    );
    assert_eq!(second.code(), "scanBusy");
    assert_eq!(reason(&second), None);
    // The refused second start must not disturb the status of the first.
    assert_eq!(env.engine.scan_status().phase, ScanPhase::Scanning);

    let logout = env
        .engine
        .logout(AccountRef::Id(1))
        .await
        .expect_err("busy");
    assert_eq!(logout.code(), "scanBusy");
    assert!(env.stored_token(EMAIL).is_some(), "the credentials stayed");

    handle.cancel();
    handle.wait().await.unwrap();
    env.fake.set_faults(Vec::new());
    // Once it ended, both work again.
    env.engine
        .logout(AccountRef::Id(1))
        .await
        .expect("logout after the scan");
    assert!(env.stored_token(EMAIL).is_none());
    env.finish().await;
}

#[tokio::test]
async fn unknown_accounts_and_missing_databases_are_typed_errors() {
    let env = env(standard()).await;
    let error = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap_err();
    assert!(matches!(error, EngineError::AccountNotFound), "{error:?}");
    let error = env
        .engine
        .start_scan(AccountRef::Email("not an address".into()), opts())
        .await
        .unwrap_err();
    assert!(matches!(error, EngineError::InvalidEmail), "{error:?}");
    assert_eq!(env.engine.scan_status().phase, ScanPhase::Idle);
    let summary = env.engine.scan_summary(AccountRef::Id(1)).await;
    assert!(matches!(summary, Err(EngineError::AccountNotFound)));
    env.finish().await;
}

#[tokio::test]
async fn a_revoked_grant_ends_the_scan_failed_with_its_code() {
    let env = scan_env(2_000, 3_000, 2).await;
    env.fake.set_faults(vec![Fault::FetchDelay(10)]);
    let mut o = opts();
    o.connections = 1;
    // Recycle the connection at once so that the next chunk asks for a token again.
    o.timeouts.connection_max_age = Duration::from_millis(20);
    let handle = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
    while handle.status().messages_done < 100 {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    // The user revokes the grant at Google and the access token expires: the next token refresh fails.
    env.fake.revoke_grants(EMAIL);
    env.fake.expire_access_tokens(EMAIL);
    let outcome = handle.wait().await;
    let error = outcome.expect_err("the scan fails");
    assert_eq!(error.code(), "authRevoked", "{error:?}");
    let status = env.engine.scan_status();
    assert_eq!(status.phase, ScanPhase::Failed);
    assert!(status.messages_done >= 100, "progress was saved");
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

/// S4-2 (security round 17, invariant I13): dropping the future of `start_scan` while the start sequence plans
/// (the CLI's first Ctrl-C) must not release `<db>.lock` while the detached planning still writes.
///
/// A second SQLite connection holds the write lock, so the planning (`ensure_mailbox` needs it) is stuck in
/// SQLite's busy wait for several seconds: the window is wide and the test is not a race.
#[tokio::test]
async fn dropping_the_start_during_planning_keeps_the_lock_until_planning_is_done() {
    let env = scan_env(300, 450, 71).await;
    scan(&env, opts()).await.expect("a first, complete scan");
    let blocker = rusqlite::Connection::open(&env.db).unwrap();
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();

    let mut o = opts();
    o.restart = true;
    tokio::select! {
        outcome = env.engine.start_scan(AccountRef::Id(1), o) => {
            panic!("the start cannot finish while the database is write-locked: {:?}", outcome.map(|_| ()));
        }
        () = async {
            while env.engine.scan_status().phase != ScanPhase::Planning {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        } => {}
    }
    // The future is dropped. The lock is still held by the planning that already started.
    assert!(
        matches!(
            DbLock::acquire(&env.db),
            Err(whosmailing_store::LockError::Busy)
        ),
        "the lock must outlive the dropped future"
    );
    let status = env.engine.scan_status();
    assert_eq!(
        status.phase,
        ScanPhase::Failed,
        "an abandoned start is not a running scan"
    );

    // Planning can proceed once SQLite is free; then, and only then, the lock is released.
    blocker.execute_batch("ROLLBACK").unwrap();
    drop(blocker);
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        match DbLock::acquire(&env.db) {
            Ok(lock) => {
                drop(lock);
                break;
            }
            Err(whosmailing_store::LockError::Busy) => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "the lock was never released"
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(other) => panic!("{other:?}"),
        }
    }
    // A new scan is possible and completes.
    let report = scan(&env, opts())
        .await
        .expect("a scan after the abandoned start");
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(report.status.messages_done, 300);
    env.finish().await;
}
