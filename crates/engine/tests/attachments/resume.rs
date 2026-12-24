//! Cancel and resume (I29): committed windows stay, the rerun fetches only unscanned rows.

use crate::rig::*;
use whosmailing_engine::{AccountRef, ScanPhase, ScanStopReason};

#[tokio::test]
async fn a_cancel_is_a_clean_stop_and_the_rerun_fetches_only_the_rest() {
    let env = base(1_500, 2_000, 71, 0).await;
    let d = digest(&env);
    let mut o = pass_opts();
    o.connections = 1;
    let handle = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
    while handle
        .status()
        .attachments
        .is_some_and(|a| a.rows_done < 200)
    {
        tokio::task::yield_now().await;
    }
    handle.cancel();
    let stopped = handle.wait().await.expect("a cancel is Ok");
    assert_eq!(stopped.status.phase, ScanPhase::Stopped);
    assert_eq!(stopped.status.stop_reason, Some(ScanStopReason::Cancelled));
    let a = stopped.status.attachments.expect("status");
    assert!(!a.complete);
    let (_, scanned, _) = counts(&env);
    assert_eq!(
        scanned, a.rows_done,
        "what was committed is in the database, no more"
    );
    assert!(stopped.summary.attachments_done_at.is_none());

    let before = env.fake.structure_bytes();
    let rest = pass(&env, pass_opts()).await.expect("rerun");
    let r = rest.status.attachments.expect("status");
    assert_eq!(r.rows_total, 1_500 - scanned);
    assert!(r.complete);
    let first_half = before as f64;
    let second = (env.fake.structure_bytes() - before) as f64;
    assert!(second < first_half * 6.0, "bytes follow the remainder");
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    assert_scanned_equal_truth(&env, &reload(&env), &uids);
    finish(env, d).await;
}
