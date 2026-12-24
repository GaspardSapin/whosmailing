//! The daily budget (I32, D12): a small limit stops the pass as a state, every byte is counted, and a rerun
//! with room finishes the job.

use crate::rig::*;
use whosmailing_engine::{ScanPhase, ScanStopReason};
use whosmailing_store::Store;

fn today() -> u32 {
    u32::try_from(whosmailing_engine::system_unix_secs().div_euclid(86_400)).unwrap()
}

#[tokio::test]
async fn a_small_limit_stops_the_pass_with_daily_budget_and_counts_every_byte() {
    let env = base(600, 800, 41, 0).await;
    let d = digest(&env);
    let used = Store::open_read_only(&env.db)
        .unwrap()
        .imap_bytes(1, today())
        .unwrap();
    let mut o = pass_opts();
    o.connections = 1;
    // Room for about two windows (25 KB reserved each) above what the scan used.
    o.daily_limit_bytes = (used + 60_000) * 100 / 90;
    let report = pass(&env, o).await.expect("a budget stop is Ok");
    let st = &report.status;
    assert_eq!(st.phase, ScanPhase::Stopped);
    assert_eq!(st.stop_reason, Some(ScanStopReason::DailyBudget));
    let a = st.attachments.expect("status");
    assert!(!a.complete && a.rows_done > 0 && a.rows_done < 600, "{a:?}");
    assert!(report.summary.attachments_done_at.is_none());
    let after = Store::open_read_only(&env.db)
        .unwrap()
        .imap_bytes(1, today())
        .unwrap();
    assert!(
        after >= used + st.bytes_downloaded - 128,
        "bytes are counted"
    );

    // With room, the rerun fetches the rest and the database equals the truth.
    let rest = pass(&env, pass_opts()).await.expect("rerun");
    assert!(rest.status.attachments.expect("status").complete);
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    assert_scanned_equal_truth(&env, &reload(&env), &uids);
    finish(env, d).await;
}
