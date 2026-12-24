//! A run that stops anywhere is resumed by the same request: `Sending` items are observed first, the rest is
//! verified again, and the end state equals an uninterrupted run (spec 07 I39).

use std::collections::BTreeSet;
use std::time::Duration;

use whosmailing_engine::{RunMode, ScanPhase, ScanStopReason};
use whosmailing_fake_imap::Fault;
use whosmailing_store::{BatchState, ItemState};

use crate::rig::*;

fn no_reconnect() -> whosmailing_engine::ApplyOptions {
    let mut o = apply_opts();
    o.connections_reconnects = 0;
    o
}

#[tokio::test]
async fn a_move_applied_but_never_acknowledged_is_found_by_observation_on_resume() {
    let env = base(1200, 1600, 61).await;
    let plan = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, plan.batch_id));
    let before = snapshot(&env);
    env.fake.set_faults(vec![Fault::MoveDropAfter(2)]);
    // No reconnection allowed: the run dies with slice 2 applied on Gmail and `Sending` in the journal.
    let r = apply(
        &env,
        plan.batch_id,
        Some(&plan.confirm_code),
        no_reconnect(),
    )
    .await;
    assert!(r.is_err(), "{r:?}");
    assert_eq!(
        in_state(&env, plan.batch_id, ItemState::Sending).len() as u32,
        SLICE
    );
    assert_eq!(
        store(&env).trash_move_batch_state(plan.batch_id).unwrap(),
        BatchState::Aborted
    );
    assert_eq!(env.engine.scan_status().phase, ScanPhase::Failed);
    let rows_after_crash = db_rows(&env);
    assert!(
        rows_after_crash > 1200 - u64::from(plan.count),
        "the lost slice's rows are still local"
    );

    env.fake.set_faults(Vec::new());
    let report = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
        .await
        .expect("the resume");
    let s = summary(&report);
    assert_eq!((s.moved, s.failed, s.gone), (plan.count, 0, 0));
    assert_eq!(db_rows(&env), 1200 - u64::from(plan.count));
    assert_eq!(
        store(&env).trash_move_batch_state(plan.batch_id).unwrap(),
        BatchState::Done
    );
    // A replayed slice moved nothing twice: every UID was named in exactly one command.
    let named: Vec<u32> = env
        .fake
        .move_records()
        .into_iter()
        .flat_map(|r| r.uids)
        .collect();
    assert_eq!(named.len(), named.iter().collect::<BTreeSet<_>>().len());
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_move_that_never_reached_gmail_is_queued_again_on_resume() {
    let env = base(1200, 1600, 62).await;
    let plan = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, plan.batch_id));
    let before = snapshot(&env);
    env.fake.set_faults(vec![Fault::MoveDropBefore(2)]);
    assert!(
        apply(
            &env,
            plan.batch_id,
            Some(&plan.confirm_code),
            no_reconnect()
        )
        .await
        .is_err()
    );
    assert_eq!(
        in_state(&env, plan.batch_id, ItemState::Sending).len() as u32,
        SLICE
    );
    env.fake.set_faults(Vec::new());
    let report = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
        .await
        .unwrap();
    assert_eq!(summary(&report).moved, plan.count);
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_cancelled_run_resumes_to_the_same_end_state() {
    let env = base(1200, 1600, 63).await;
    let plan = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, plan.batch_id));
    let before = snapshot(&env);
    // Slow every move so the cancel lands between two slices.
    env.fake.set_faults(vec![Fault::MoveSlow(30)]);
    let handle = start(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;
    handle.cancel();
    let report = handle.wait().await.expect("a clean stop");
    // Either the cancel came in time (stopped) or the run was already over (done): both are consistent.
    let stopped = report.status.phase == ScanPhase::Stopped;
    if stopped {
        assert_eq!(report.status.stop_reason, Some(ScanStopReason::Cancelled));
        assert_eq!(
            store(&env).trash_move_batch_state(plan.batch_id).unwrap(),
            BatchState::Aborted
        );
        assert_eq!(
            counts(&env, plan.batch_id).sending.count,
            0,
            "the slice in flight was observed"
        );
    }
    env.fake.set_faults(Vec::new());
    if stopped {
        let report = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
            .await
            .unwrap();
        assert_eq!(summary(&report).moved, plan.count);
    }
    assert_eq!(moved_uids(&env).len() as u32, plan.count);
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_sync_after_an_unobserved_move_removes_the_leftover_rows() {
    let env = base(1200, 1600, 64).await;
    let plan = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, plan.batch_id));
    let before = snapshot(&env);
    env.fake.set_faults(vec![Fault::MoveDropAfter(1)]);
    assert!(
        apply(
            &env,
            plan.batch_id,
            Some(&plan.confirm_code),
            no_reconnect()
        )
        .await
        .is_err()
    );
    env.fake.set_faults(Vec::new());
    let moved_by_gmail = moved_uids(&env).len() as u64;
    assert_eq!(moved_by_gmail, u64::from(SLICE));
    // The sync sees fewer messages than the database holds and removes the rows of what left All Mail.
    let mut o = opts();
    o.mode = RunMode::SyncOnly;
    let report = scan(&env, o).await.expect("the sync");
    assert_eq!(
        report.status.sync.as_ref().unwrap().removed,
        u64::from(SLICE)
    );
    assert_eq!(db_rows(&env), 1200 - u64::from(SLICE));
    // The resume then finds the slice already gone locally and records it as moved.
    let report = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
        .await
        .unwrap();
    let s = summary(&report);
    assert_eq!(s.moved, plan.count);
    assert_eq!(db_rows(&env), 1200 - u64::from(plan.count));
    finish(env, &before, &confirmed).await;
}
