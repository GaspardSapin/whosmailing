//! The pass end to end against the fake (spec 06 section 17, row `engine`): every row equals the generator's
//! ground truth, `mailboxes` and `scan_chunks` are untouched (I27), nothing left means no fetch.

use crate::rig::*;
use whosmailing_bridge::ScanKind;
use whosmailing_engine::ScanPhase;
use whosmailing_store::Store;

#[tokio::test]
async fn a_scan_then_a_pass_equals_the_ground_truth_and_writes_only_what_i27_allows() {
    let env = base(2_000, 3_000, 11, 0).await;
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let before_digest = digest(&env);
    let (boxes_before, chunks_before) = {
        let s = Store::open_read_only(&env.db).unwrap();
        (s.list_mailboxes().unwrap(), s.chunk_summary(0).unwrap())
    };
    assert_eq!(counts(&env).1, 0, "a scan leaves every row unscanned");

    let report = pass(&env, pass_opts()).await.expect("pass");
    let st = &report.status;
    assert_eq!(
        (st.phase, st.kind),
        (ScanPhase::Done, ScanKind::Attachments)
    );
    let a = st.attachments.expect("attachments status");
    assert_eq!((a.rows_total, a.rows_done), (2_000, 2_000));
    assert!(a.complete && !a.up_to_date && !a.rescan);
    assert_eq!(
        (a.unreadable, a.absent, a.windows_failed, a.oversized),
        (0, 0, 0, 0)
    );
    assert_eq!(st.percent, 100);
    assert_eq!(st.chunks_failed, 0);
    assert!(a.with_attachments > 100 && a.parts >= a.with_attachments);
    assert!(report.summary.attachments_done_at.is_some());
    assert!(report.summary.complete, "the scan state is untouched");

    let model = reload(&env);
    assert_scanned_equal_truth(&env, &model, &uids);
    let (rows, scanned, with) = counts(&env);
    assert_eq!((rows, scanned, with), (2_000, 2_000, a.with_attachments));

    // I27: the mailbox state and the chunks are byte-identical.
    let s = Store::open_read_only(&env.db).unwrap();
    assert_eq!(s.list_mailboxes().unwrap(), boxes_before);
    assert_eq!(s.chunk_summary(0).unwrap(), chunks_before);
    assert!(s.attachments_rev(0).unwrap() >= 1);
    assert!(s.attachments_done_at(0).unwrap().is_some());
    // Usage counts the bytes of the pass.
    assert!(st.bytes_downloaded > 0);
    // The pass fetched structures only, once per window.
    let fetches = structure_fetches(&env);
    assert!(!fetches.is_empty() && fetches.iter().all(|f| f.items_exact));
    let per_message = env.fake.structure_bytes() as f64 / 2_000.0;
    assert!(
        (200.0..900.0).contains(&per_message),
        "{per_message} B per message"
    );
    drop(s);
    finish(env, before_digest).await;
}

#[tokio::test]
async fn nothing_left_is_up_to_date_with_no_structure_fetch() {
    let env = base(300, 400, 12, 0).await;
    let d = digest(&env);
    pass(&env, pass_opts()).await.expect("first pass");
    let fetches = structure_fetches(&env).len();
    let report = pass(&env, pass_opts()).await.expect("second pass");
    let a = report.status.attachments.expect("status");
    assert!(a.up_to_date && a.complete);
    assert_eq!((a.rows_total, a.rows_done), (0, 0));
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(structure_fetches(&env).len(), fetches, "no FETCH at all");
    finish(env, d).await;
}

#[tokio::test]
async fn a_scan_and_a_sync_never_send_the_structure_command() {
    let env = base(200, 300, 13, 0).await;
    scan(&env, opts()).await.expect("sync");
    assert!(structure_fetches(&env).is_empty(), "I31");
    let d = digest(&env);
    finish(env, d).await;
}

#[tokio::test]
async fn the_status_is_visible_through_the_engine_while_it_runs() {
    let env = base(600, 800, 14, 0).await;
    let handle = env
        .engine
        .start_scan(whosmailing_engine::AccountRef::Id(1), pass_opts())
        .await
        .unwrap();
    let during = env.engine.scan_status();
    assert_eq!(during.kind, ScanKind::Attachments);
    assert_eq!(during.messages_total, Some(600));
    handle.wait().await.unwrap();
    let d = digest(&env);
    finish(env, d).await;
}
