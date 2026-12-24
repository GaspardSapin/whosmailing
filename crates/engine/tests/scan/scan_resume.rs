//! Resume, restart and recovery (spec 04 section 16): a cancelled scan resumes without losing or repeating a
//! committed row, a cut connection loses nothing, a `UIDVALIDITY` change resets, a larger `UIDNEXT` plans only
//! the tail.
//!
//! The ids of the dictionaries depend on the order in which chunks complete (the queue is shuffled, and a
//! resumed run reshuffles), so two runs are compared row by row against the ground truth, not byte by byte.

use std::time::Duration;

use crate::common::*;
use whosmailing_engine::{AccountRef, EngineError, ScanPhase, ScanProblem, ScanStopReason};
use whosmailing_fake_imap::{Fault, FetchStatus, Mutation};

/// Starts a slowed scan and cancels it once `percent` of the messages are committed.
async fn cancel_at(
    env: &Env,
    total: u64,
    percent: u64,
    o: whosmailing_engine::ScanOptions,
) -> whosmailing_engine::ScanReport {
    env.fake.set_faults(vec![Fault::FetchDelay(8)]);
    let handle = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while handle.status().messages_done * 100 < total * percent {
        assert!(std::time::Instant::now() < deadline, "the scan is stuck");
        assert_eq!(
            handle.status().phase,
            ScanPhase::Scanning,
            "finished before the cancel"
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    handle.cancel();
    let report = handle.wait().await.expect("a cancel is not an error");
    env.fake.set_faults(Vec::new());
    report
}

#[tokio::test]
async fn cancel_at_thirty_percent_then_resume_gives_the_same_database_as_an_uninterrupted_scan() {
    let env = scan_env(6_000, 9_000, 11).await;
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let mut o = opts();
    o.connections = 2;

    let first = cancel_at(&env, 6_000, 30, o.clone()).await;
    assert_eq!(first.status.phase, ScanPhase::Stopped);
    assert_eq!(first.status.stop_reason, Some(ScanStopReason::Cancelled));
    let done_first = first.status.messages_done;
    assert!((1_800..6_000).contains(&done_first), "{done_first}");
    assert!(!first.summary.complete);
    assert!(first.summary.chunks_pending > 0);
    // What was committed is in the file: no more, no less.
    assert_eq!(u64::from(reload(&env).len()), done_first);

    let resumed = scan(&env, o).await.expect("resume");
    assert_eq!(resumed.status.phase, ScanPhase::Done);
    assert!(resumed.status.resumed && !resumed.status.restarted);
    assert_eq!(resumed.status.messages_done, 6_000);
    assert!(resumed.summary.complete);
    assert_eq!(resumed.status.chunks_done, resumed.status.chunks_total);
    let model = reload(&env);
    assert_eq!(model.len(), 6_000);
    assert_rows_match(&env, &model, &uids);

    // At most one chunk per connection was fetched again (the ones in flight at the cancel).
    let log = env.fake.fetch_log();
    let mut seen = std::collections::HashMap::new();
    for record in &log {
        *seen.entry((record.lo, record.hi)).or_insert(0u32) += 1;
    }
    let again = seen.values().filter(|n| **n > 1).count();
    assert!(again <= 2, "{again} chunks fetched twice");
    env.finish().await;
}

#[tokio::test]
async fn a_second_run_after_a_complete_scan_downloads_nothing() {
    let env = scan_env(500, 800, 2).await;
    scan(&env, opts()).await.unwrap();
    let fetches = env.fake.fetch_log().len();
    let again = scan(&env, opts()).await.unwrap();
    assert_eq!(again.status.phase, ScanPhase::Done);
    // A complete scan is followed by a sync (spec 05 D1): nothing changed, so it is up to date.
    assert_eq!(again.status.kind, whosmailing_bridge::ScanKind::Sync);
    assert!(again.status.sync.is_some_and(|s| s.up_to_date));
    assert_eq!(again.status.messages_done, 0, "no new message");
    assert_eq!(again.summary.messages, 500);
    // Only the control connection (capabilities, LIST, EXAMINE) was downloaded: a few KB, no message.
    assert!(
        (1..8_192).contains(&again.status.bytes_downloaded),
        "{}",
        again.status.bytes_downloaded
    );
    assert!(again.summary.complete);
    assert_eq!(env.fake.fetch_log().len(), fetches, "nothing was fetched");
    env.finish().await;
}

#[tokio::test]
async fn restart_discards_the_stored_scan_and_fetches_everything_again() {
    let env = scan_env(400, 600, 4).await;
    scan(&env, opts()).await.unwrap();
    let first = env.fake.fetch_log().len();
    let mut o = opts();
    o.restart = true;
    let report = scan(&env, o).await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert!(!report.status.resumed && !report.status.restarted);
    assert_eq!(report.status.messages_done, 400);
    assert_eq!(env.fake.fetch_log().len(), 2 * first);
    assert_rows_match(&env, &reload(&env), &env.fake.existing_uids(FAKE_ALL_MAIL));
    env.finish().await;
}

#[tokio::test]
async fn cut_connections_lose_nothing_and_duplicate_nothing() {
    let env = scan_env(2_000, 3_000, 6).await;
    env.fake.set_faults(vec![Fault::DropMidFetch {
        after_messages: 20,
        times: 5,
    }]);
    let report = scan(&env, opts()).await.expect("the scan recovers");
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(report.status.chunks_failed, 0);
    assert_eq!(report.status.messages_done, 2_000);
    let model = reload(&env);
    assert_eq!(model.len(), 2_000);
    assert_rows_match(&env, &model, &env.fake.existing_uids(FAKE_ALL_MAIL));
    let interrupted = env
        .fake
        .fetch_log()
        .iter()
        .filter(|f| f.status == FetchStatus::Interrupted)
        .count();
    assert_eq!(interrupted, 5);
    env.finish().await;
}

#[tokio::test]
async fn a_uidvalidity_change_between_runs_resets_and_says_so() {
    let env = scan_env(600, 900, 8).await;
    scan(&env, opts()).await.unwrap();
    env.fake.set_faults(vec![Fault::UidValidityChange {
        after_examines: 0,
        new_value: 4_242,
    }]);
    let report = scan(&env, opts()).await.expect("restarts");
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert!(report.status.restarted && !report.status.resumed);
    assert_eq!(report.status.messages_done, 600);
    let model = reload(&env);
    assert_eq!(
        model.len(),
        600,
        "the old rows were dropped, not kept beside the new"
    );
    assert_rows_match(&env, &model, &env.fake.existing_uids(FAKE_ALL_MAIL));
    let boxes = whosmailing_store::Store::open_read_only(&env.db)
        .unwrap()
        .list_mailboxes()
        .unwrap();
    assert_eq!(boxes[0].state.uidvalidity, 4_242);
    env.finish().await;
}

#[tokio::test]
async fn a_uidvalidity_change_during_the_scan_fails_it_with_progress_saved() {
    let env = scan_env(2_000, 3_000, 8).await;
    // The control connection sees the real value, every worker the new one.
    env.fake.set_faults(vec![Fault::UidValidityChange {
        after_examines: 1,
        new_value: 99,
    }]);
    let handle = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap();
    let error = handle.wait().await.expect_err("the scan fails");
    assert!(
        matches!(error, EngineError::Scan(ScanProblem::UidValidityChanged)),
        "{error:?}"
    );
    assert_eq!(error.code(), "imapProtocol");
    let status = env.engine.scan_status();
    assert_eq!(status.phase, ScanPhase::Failed);
    assert_eq!(
        status.error.map(|e| e.code),
        Some("imapProtocol".to_owned())
    );
    // The next run, with the fault gone, resets (the stored UIDVALIDITY is the old one: nothing changed).
    env.fake.set_faults(Vec::new());
    let report = scan(&env, opts()).await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(report.status.messages_done, 2_000);
    env.finish().await;
}

#[tokio::test]
async fn a_larger_uidnext_plans_only_the_tail() {
    // Run one: 500 messages among UIDs 1..=999.
    let env = scan_env(500, 1_000, 21).await;
    let report = scan(&env, opts()).await.unwrap();
    assert_eq!(report.status.messages_done, 500);

    // 200 messages arrive (the same UIDVALIDITY, UIDNEXT grows). The run after a complete scan is a sync whose
    // new-mail stage is the step-4 pipeline over the tail only.
    let before = env.fake.fetch_log().len();
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::Append(200)])
        .unwrap();
    let report = scan(&env, opts()).await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(report.status.kind, whosmailing_bridge::ScanKind::Sync);
    assert_eq!(report.status.messages_done, 200, "the new messages");
    let log = env.fake.fetch_log();
    let headers: Vec<_> = log
        .iter()
        .skip(before)
        .filter(|f| matches!(f.kind, whosmailing_fake_imap::FetchKind::Headers))
        .collect();
    assert!(!headers.is_empty());
    assert!(
        headers.iter().all(|f| f.lo >= 1_000),
        "only the tail from UIDNEXT 1000 is planned: {:?}",
        headers.iter().map(|f| (f.lo, f.hi)).collect::<Vec<_>>()
    );
    // The old rows are still there, the new ones were added.
    assert_eq!(reload(&env).len(), 700);
    env.finish().await;
}
