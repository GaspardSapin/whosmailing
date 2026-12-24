//! Budget and throttle apply to a sync as to a scan (spec 05 D15, section 7.7).

use crate::rig::*;
use whosmailing_engine::{ScanPhase, ScanStopReason};
use whosmailing_fake_imap::{Fault, Mutation, MutationPlan};
use whosmailing_store::Store;

#[tokio::test]
async fn a_small_daily_limit_stops_a_sync_with_the_base_unchanged() {
    let (env, _) = base(2_000, 3_000, 81).await;
    let plan = MutationPlan {
        seed: 3,
        flag_bp: 1_000,
        ..MutationPlan::default()
    };
    env.fake.mutate_plan(EMAIL, FAKE_ALL_MAIL, &plan).unwrap();
    let before = state(&env);
    let mut o = opts();
    // 90 % of 1 MB is below the 1 MiB reserved for the first changes window.
    o.daily_limit_bytes = 1_000_000;
    let report = scan(&env, o)
        .await
        .expect("a stop is a state, not an error");
    assert_eq!(report.status.phase, ScanPhase::Stopped);
    assert_eq!(report.status.stop_reason, Some(ScanStopReason::DailyBudget));
    assert!(!report.status.sync.expect("counters").complete);
    let after = state(&env);
    assert_eq!(after.highest_modseq, before.highest_modseq);
    assert_eq!(after.last_sync_at, before.last_sync_at);
    let day = u32::try_from(whosmailing_engine::system_unix_secs().div_euclid(86_400)).unwrap();
    let used = Store::open_read_only(&env.db)
        .unwrap()
        .imap_bytes(1, day)
        .unwrap();
    assert!(
        used >= report.status.bytes_downloaded,
        "the control bytes are counted"
    );
    // With the budget back, the rerun completes.
    let rerun = sync(&env).await.expect("rerun");
    assert!(rerun.status.sync.expect("counters").complete);
    assert_db_equals_fake(&env);
    env.finish().await;
}

#[tokio::test]
async fn a_throttled_changes_window_backs_off_and_recovers() {
    let (env, _) = base(1_500, 2_400, 82).await;
    let unread = pick(&env, true, 3);
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &unread
                .iter()
                .map(|&u| Mutation::MarkSeen(u))
                .collect::<Vec<_>>(),
        )
        .unwrap();
    env.fake.set_faults(vec![Fault::Throttled {
        after_fetches: 0,
        count: 2,
    }]);
    let report = sync(&env).await.expect("sync");
    env.fake.set_faults(Vec::new());
    let s = report.status.sync.expect("counters");
    assert!(s.complete && s.updated == 3, "{s:?}");
    assert_db_equals_fake(&env);
    env.finish().await;
}

#[tokio::test]
async fn eight_throttle_rounds_stop_the_sync_with_the_base_unchanged() {
    let (env, _) = base(1_000, 1_700, 83).await;
    let unread = pick(&env, true, 1);
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::MarkSeen(unread[0])])
        .unwrap();
    let before = state(&env);
    env.fake.set_faults(vec![Fault::Throttled {
        after_fetches: 0,
        count: 1_000,
    }]);
    let report = sync(&env).await.expect("a stop is a state");
    env.fake.set_faults(Vec::new());
    assert_eq!(report.status.phase, ScanPhase::Stopped);
    assert_eq!(report.status.stop_reason, Some(ScanStopReason::Throttled));
    assert_eq!(state(&env).highest_modseq, before.highest_modseq);
    let rerun = sync(&env).await.expect("rerun");
    assert!(rerun.status.sync.expect("counters").complete);
    assert_db_equals_fake(&env);
    env.finish().await;
}
