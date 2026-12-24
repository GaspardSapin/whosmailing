//! The scan end to end against the fake Gmail (spec 04 section 16, row `engine`): the database equals the
//! fake's ground truth row by row, the usage counter equals the bytes downloaded, every UID range is fetched
//! once, the connection count is respected, the mailbox is untouched, the server saw only reads.

use crate::common::*;
use whosmailing_engine::{AccountRef, ScanPhase, ScanStopReason};
use whosmailing_store::Store;

#[tokio::test]
async fn twenty_thousand_messages_equal_the_ground_truth() {
    let env = scan_env(20_000, 30_000, 7).await;
    let digest = env.fake.mailbox_digest(FAKE_ALL_MAIL).expect("digest");
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    assert_eq!(uids.len(), 20_000);

    let mut o = opts();
    o.connections = 6;
    o.chunk_messages = 500;
    let handle = env
        .engine
        .start_scan(AccountRef::Id(1), o)
        .await
        .expect("start");
    assert_eq!(handle.status().phase, ScanPhase::Scanning);
    let live = handle.model();
    let report = handle.wait().await.expect("scan");

    let st = &report.status;
    assert_eq!(st.phase, ScanPhase::Done);
    assert_eq!(st.messages_done, 20_000);
    assert_eq!(st.messages_total, Some(20_000));
    assert_eq!(st.percent, 100);
    assert_eq!((st.chunks_failed, st.stop_reason), (0, None));
    assert_eq!(st.chunks_done, st.chunks_total);
    assert!(!st.resumed && !st.restarted);
    assert!(report.summary.complete);
    assert_eq!(report.summary.messages, 20_000);
    assert!(report.summary.last_scan_at.is_some());
    assert_eq!(
        (report.summary.chunks_pending, report.summary.chunks_failed),
        (0, 0)
    );
    assert_eq!(env.engine.scan_status().phase, ScanPhase::Done);

    // The database and the live model both equal the ground truth.
    let model = reload(&env);
    assert_eq!(model.len(), 20_000);
    assert_rows_match(&env, &model, &uids);
    assert_rows_match(&env, &live.read().unwrap(), &uids);

    // The usage counter is what was downloaded.
    let store = Store::open_read_only(&env.db).unwrap();
    let day = whosmailing_engine_day();
    assert_eq!(store.imap_bytes(1, day).unwrap(), st.bytes_downloaded);
    assert!(st.bytes_downloaded > 0);
    assert_eq!(st.bytes_today, st.bytes_downloaded);

    // The mailbox state.
    let boxes = store.list_mailboxes().unwrap();
    assert_eq!(boxes.len(), 1);
    assert_eq!(boxes[0].name, FAKE_ALL_MAIL);
    let state = &boxes[0].state;
    assert_eq!(state.special_use.as_deref(), Some("all"));
    assert_eq!(state.exists_count, Some(20_000));
    assert_eq!(state.max_uid, *uids.last().unwrap());
    assert!(state.last_full_scan_at.is_some());

    // The server side.
    env.fake.assert_ranges_disjoint();
    assert!(env.fake.max_concurrent_connections() <= 6);
    assert_eq!(env.fake.mailbox_digest(FAKE_ALL_MAIL), Some(digest));
    assert!(env.fake.fetch_log().iter().all(|f| f.items_exact));
    env.finish().await;
}

/// The UTC day of now, as the engine's default clock computes it.
fn whosmailing_engine_day() -> u32 {
    u32::try_from(whosmailing_engine::system_unix_secs().div_euclid(86_400)).unwrap()
}

#[tokio::test]
async fn an_empty_mailbox_is_done_at_once() {
    let env = scan_env(0, 1, 1).await;
    let report = scan(&env, opts()).await.expect("scan");
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(
        (report.status.messages_done, report.status.chunks_total),
        (0, 0)
    );
    assert_eq!(report.status.percent, 100);
    assert_eq!(reload(&env).len(), 0);
    env.finish().await;
}

#[tokio::test]
async fn a_running_scan_is_visible_through_the_engine_status() {
    let env = scan_env(2_000, 3_000, 3).await;
    let mut o = opts();
    o.connections = 1;
    let handle = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
    let during = env.engine.scan_status();
    assert!(matches!(
        during.phase,
        ScanPhase::Scanning | ScanPhase::Finishing | ScanPhase::Done
    ));
    assert_eq!(during.account_id, Some(1));
    assert_eq!(during.messages_total, Some(2_000));
    let report = handle.wait().await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(env.engine.scan_status().messages_done, 2_000);
    env.finish().await;
}

#[tokio::test]
async fn the_summary_and_the_account_list_come_from_the_database_alone() {
    let env = scan_env(300, 450, 5).await;
    assert_eq!(
        env.engine.scan_summary(AccountRef::Id(1)).await.unwrap(),
        None
    );
    assert_eq!(env.engine.accounts().await.unwrap()[0].scan, None);
    let report = scan(&env, opts()).await.unwrap();
    let summary = env
        .engine
        .scan_summary(AccountRef::Email(EMAIL.into()))
        .await
        .unwrap()
        .expect("scanned");
    assert_eq!(summary, report.summary);
    assert_eq!(env.engine.accounts().await.unwrap()[0].scan, Some(summary));
    // No network: the fake sees no new connection.
    let before = env.fake.imap_connections();
    env.engine.scan_summary(AccountRef::Id(1)).await.unwrap();
    env.engine.accounts().await.unwrap();
    assert_eq!(env.fake.imap_connections(), before);
    env.finish().await;
}

#[tokio::test]
async fn a_cancel_is_a_clean_stop_not_an_error() {
    let env = scan_env(5_000, 7_000, 9).await;
    let mut o = opts();
    o.connections = 2;
    o.chunk_messages = 50;
    let handle = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
    handle.cancel();
    handle.cancel();
    let report = handle.wait().await.expect("a cancel is Ok");
    assert_eq!(report.status.phase, ScanPhase::Stopped);
    assert_eq!(report.status.stop_reason, Some(ScanStopReason::Cancelled));
    assert!(!report.summary.complete);
    assert!(report.status.messages_done < 5_000);
    // What was committed is in the database, no more and no less.
    assert_eq!(u64::from(reload(&env).len()), report.status.messages_done);
    env.finish().await;
}

/// S4-3 (security round 17, invariant I15): `imap_usage` counts every byte the scan received, the control
/// connection's included. What it cannot count is the server's answer to each `LOGOUT` (the session API reports
/// the connection total only until the call): at most 128 bytes per connection.
#[tokio::test]
async fn the_usage_counter_holds_the_control_connection_and_all_but_the_logout_answers() {
    const LOGOUT_ANSWER_MAX: u64 = 128;
    let env = scan_env(1_500, 2_200, 81).await;
    let sent_before = env.fake.bytes_sent();
    let connections_before = env.fake.imap_connections() as u64;
    let report = scan(&env, opts()).await.expect("scan");
    let sent = env.fake.bytes_sent() - sent_before;
    let connections = env.fake.imap_connections() as u64 - connections_before;
    assert!(
        connections >= 2,
        "the control connection and at least one worker"
    );

    let store = Store::open_read_only(&env.db).unwrap();
    let usage = store.imap_bytes(1, whosmailing_engine_day()).unwrap();
    assert_eq!(usage, report.status.bytes_downloaded);
    assert_eq!(report.status.bytes_today, usage);
    assert!(
        usage <= sent,
        "never more than the server sent: {usage} > {sent}"
    );
    assert!(
        sent - usage <= LOGOUT_ANSWER_MAX * connections,
        "{} bytes are missing for {connections} connections",
        sent - usage
    );
    env.finish().await;
}

/// A refused start still counts what its control connection downloaded.
#[tokio::test]
async fn a_refused_start_still_counts_its_control_connection() {
    let env = scan_env(100, 200, 82).await;
    env.fake
        .set_faults(vec![whosmailing_fake_imap::Fault::ExistsLie {
            reported: 10_000_001,
        }]);
    let sent_before = env.fake.bytes_sent();
    env.engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .expect_err("too large");
    let sent = env.fake.bytes_sent() - sent_before;
    let usage = Store::open_read_only(&env.db)
        .unwrap()
        .imap_bytes(1, whosmailing_engine_day())
        .unwrap();
    assert!(
        usage > 0 && usage <= sent && sent - usage <= 128,
        "{usage} of {sent}"
    );
    env.fake.set_faults(Vec::new());
    env.finish().await;
}
