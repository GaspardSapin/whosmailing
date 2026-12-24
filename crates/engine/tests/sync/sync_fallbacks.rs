//! Fallbacks and refusals (spec 05 section 7.6): no CONDSTORE, an unusable base, a changed `UIDVALIDITY`, a
//! `UIDNEXT` that went backwards, no complete scan.

use crate::rig::*;
use whosmailing_engine::{AccountRef, EngineError, RunMode, ScanProblem};
use whosmailing_fake_imap::{Fault, FetchKind, Mutation};
use whosmailing_imap::ImapError;
use whosmailing_store::Store;

fn sync_only() -> whosmailing_engine::ScanOptions {
    let mut o = opts();
    o.mode = RunMode::SyncOnly;
    o
}

#[tokio::test]
async fn a_server_without_condstore_fails_the_sync_and_writes_nothing() {
    let (env, _) = base(800, 1_300, 41).await;
    let before = state(&env);
    let fetches = env.fake.fetch_log().len();
    env.fake.set_faults(vec![Fault::NoCondstore]);
    for mode in [RunMode::Auto, RunMode::SyncOnly] {
        let mut o = opts();
        o.mode = mode;
        let error = scan(&env, o).await.expect_err("no CONDSTORE");
        assert!(
            matches!(
                error,
                EngineError::Imap(ImapError::MissingCapability("CONDSTORE"))
            ),
            "{error:?}"
        );
        assert_eq!(error.code(), "imapProtocol");
    }
    assert_eq!(state(&env), before, "nothing was written");
    assert_eq!(env.fake.fetch_log().len(), fetches);
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

#[tokio::test]
async fn a_missing_or_too_high_base_reads_every_flag_again() {
    for forged in [None, Some(u64::MAX >> 20), Some(0)] {
        let (env, _) = base(900, 1_500, 42).await;
        let unread = pick(&env, true, 1)[0];
        env.fake
            .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::MarkSeen(unread)])
            .unwrap();
        {
            let mut store = Store::open(&env.db).unwrap();
            let mut st = store.mailbox_state(0).unwrap();
            st.highest_modseq = forged;
            store.set_mailbox_state(0, &st).unwrap();
        }
        let before = env.fake.fetch_log().len();
        let report = sync(&env).await.expect("sync");
        let s = report.status.sync.expect("counters");
        assert!(
            s.modseq_reset && s.complete && !s.up_to_date,
            "{forged:?} {s:?}"
        );
        assert_eq!(s.updated, 1);
        let since: Vec<u64> = env
            .fake
            .fetch_log()
            .into_iter()
            .skip(before)
            .filter_map(|f| match f.kind {
                FetchKind::Changes { since } => Some(since),
                _ => None,
            })
            .collect();
        assert_eq!(since, vec![1], "CHANGEDSINCE 1: every message");
        assert_eq!(
            state(&env).highest_modseq,
            counters(&env).highest_modseq,
            "a usable base again"
        );
        assert_db_equals_fake(&env);
        env.finish().await;
    }
}

#[tokio::test]
async fn a_changed_uidvalidity_rescans_in_auto_and_is_refused_in_sync_only() {
    let (env, _) = base(700, 1_200, 43).await;
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::NewUidValidity(4_242)])
        .unwrap();
    let before = state(&env);
    let fetches = env.fake.fetch_log().len();
    let error = scan(&env, sync_only()).await.expect_err("refused");
    assert!(
        matches!(error, EngineError::Scan(ScanProblem::FullScanNeeded)),
        "{error:?}"
    );
    assert_eq!(error.code(), "scanRefused");
    assert_eq!(state(&env), before, "nothing written");
    assert_eq!(env.fake.fetch_log().len(), fetches, "nothing downloaded");

    let report = scan(&env, opts()).await.expect("rescan");
    assert_eq!(report.status.kind, whosmailing_bridge::ScanKind::Scan);
    assert!(report.status.restarted);
    assert_eq!(report.status.messages_done, 700);
    assert_eq!(state(&env).uidvalidity, 4_242);
    assert_db_equals_fake(&env);
    env.finish().await;
}

#[tokio::test]
async fn a_uidnext_that_went_backwards_is_a_full_scan_too() {
    let (env, _) = base(600, 1_000, 44).await;
    // The stored chunks claim UIDs beyond what the server's UIDNEXT allows.
    {
        let conn = rusqlite::Connection::open(&env.db).unwrap();
        conn.execute(
            "UPDATE scan_chunks SET uid_hi = uid_hi + 500 WHERE uid_lo = (SELECT max(uid_lo) FROM scan_chunks)",
            [],
        )
        .unwrap();
    }
    let error = scan(&env, sync_only()).await.expect_err("refused");
    assert!(
        matches!(error, EngineError::Scan(ScanProblem::FullScanNeeded)),
        "{error:?}"
    );
    let report = scan(&env, opts()).await.expect("rescan");
    assert!(report.status.restarted && report.summary.complete);
    assert_db_equals_fake(&env);
    env.finish().await;
}

#[tokio::test]
async fn sync_only_refuses_without_a_complete_scan_and_creates_nothing() {
    let env = scan_env(400, 700, 45).await;
    let error = scan(&env, sync_only()).await.expect_err("refused");
    assert!(
        matches!(error, EngineError::Scan(ScanProblem::NoCompleteScan)),
        "{error:?}"
    );
    assert_eq!(error.code(), "scanRefused");
    assert!(
        Store::open_read_only(&env.db)
            .unwrap()
            .list_mailboxes()
            .unwrap()
            .is_empty()
    );
    // A scan that was cancelled before it completed is no complete scan either.
    let handle = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap();
    handle.cancel();
    let _ = handle.wait().await;
    if !state(&env).last_full_scan_at.is_some() {
        let error = scan(&env, sync_only()).await.expect_err("refused");
        assert!(
            matches!(error, EngineError::Scan(ScanProblem::NoCompleteScan)),
            "{error:?}"
        );
    }
    env.finish().await;
}

#[tokio::test]
async fn sync_only_on_a_complete_scan_syncs() {
    let (env, _) = base(500, 900, 46).await;
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::Append(5)])
        .unwrap();
    let report = scan(&env, sync_only()).await.expect("sync");
    assert_eq!(report.status.sync.expect("counters").new_messages, 5);
    assert_db_equals_fake(&env);
    env.finish().await;
}
