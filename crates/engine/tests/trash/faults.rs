//! Every fault of a `UID MOVE` (spec 07 section 12): the outcome is always the one observed on Gmail, the run
//! never sends a second write for a slice it could not account for, and a rerun finishes the job.

use std::collections::BTreeSet;

use whosmailing_bridge::TrashStage;
use whosmailing_engine::{EngineError, ScanPhase, ScanStopReason, TrashProblem};
use whosmailing_fake_imap::Fault;
use whosmailing_store::{BatchState, ItemState};

use crate::rig::*;

/// A rig with a plan of at least three slices.
async fn big() -> (
    Env,
    whosmailing_bridge::TrashPlan,
    Vec<u32>,
    whosmailing_fake_imap::Snapshot,
) {
    let env = base(1200, 1600, 51).await;
    let plan = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, plan.batch_id));
    let before = snapshot(&env);
    (env, plan, confirmed, before)
}

#[tokio::test]
async fn a_lost_answer_after_the_move_is_observed_and_the_run_goes_on() {
    let (env, plan, confirmed, before) = big().await;
    assert!(plan.count >= 3 * SLICE, "{}", plan.count);
    env.fake.set_faults(vec![Fault::MoveDropAfter(2)]);
    let report = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
        .await
        .expect("the run survives one drop");
    let s = summary(&report);
    assert_eq!(
        (s.moved, s.failed),
        (plan.count, 0),
        "the dropped slice was applied: observed moved"
    );
    assert_eq!(report.status.trash.as_ref().unwrap().reconnects, 1);
    assert_eq!(
        store(&env).trash_move_batch_state(plan.batch_id).unwrap(),
        BatchState::Done
    );
    // The slice was never sent twice.
    let all: Vec<u32> = env
        .fake
        .move_records()
        .into_iter()
        .flat_map(|r| r.uids)
        .collect();
    assert_eq!(all.len(), BTreeSet::from_iter(all.iter()).len());
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_drop_before_the_move_leaves_the_slice_failed_and_a_rerun_moves_it() {
    let (env, plan, confirmed, before) = big().await;
    env.fake.set_faults(vec![Fault::MoveDropBefore(2)]);
    let report = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
        .await
        .expect("the run ends, partly");
    let s = summary(&report);
    assert_eq!(
        s.failed, SLICE,
        "the slice that never reached Gmail is still present"
    );
    // A slice that ends with `Failed` items stops the run (spec 07 8.3 step 6): the first slice moved, the third
    // and the rest were never sent.
    assert_eq!(s.moved, SLICE);
    assert_eq!(env.fake.move_records().len(), 2);
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(
        store(&env).trash_move_batch_state(plan.batch_id).unwrap(),
        BatchState::Aborted
    );
    // The same code resumes: the failed slice is queued again, verified again, moved.
    env.fake.set_faults(Vec::new());
    let report = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
        .await
        .expect("the rerun");
    let s = summary(&report);
    assert_eq!((s.moved, s.failed), (plan.count, 0));
    assert_eq!(
        store(&env).trash_move_batch_state(plan.batch_id).unwrap(),
        BatchState::Done
    );
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_refused_move_stops_the_run_with_the_slice_failed() {
    for fault in [Fault::MoveNo("cannot".into()), Fault::MoveBad] {
        let (env, plan, confirmed, before) = big().await;
        env.fake.set_faults(vec![fault.clone()]);
        let r = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts()).await;
        match &r {
            Err(e @ EngineError::Trash(TrashProblem::MoveRefused)) => {
                assert_eq!(e.code(), "imapProtocol");
            }
            other => panic!("{fault:?}: {other:?}"),
        }
        assert!(moved_uids(&env).is_empty());
        assert_eq!(
            in_state(&env, plan.batch_id, ItemState::Failed).len() as u32,
            SLICE
        );
        assert_eq!(
            store(&env).trash_move_batch_state(plan.batch_id).unwrap(),
            BatchState::Aborted
        );
        assert_eq!(
            env.fake.move_records().len(),
            1,
            "a refusal stops the run: no second move"
        );
        finish(env, &before, &confirmed).await;
    }
}

#[tokio::test]
async fn a_partial_move_is_counted_by_observation_not_by_the_answer() {
    let (env, plan, confirmed, before) = big().await;
    env.fake.set_faults(vec![Fault::MovePartial(3)]);
    let report = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
        .await
        .expect("the run ends");
    let s = summary(&report);
    // Three of the first slice moved although the answer said OK; the other seven are still shown, so the run stops
    // after that slice (spec 07 8.3 step 6) and no other slice is sent.
    assert_eq!(s.moved, 3, "three moved although the answer said OK");
    assert_eq!(s.failed, SLICE - 3);
    assert_eq!(env.fake.move_records().len(), 1);
    assert_eq!(
        store(&env).trash_move_batch_state(plan.batch_id).unwrap(),
        BatchState::Aborted
    );
    // The fake's own account of what moved is the oracle of the count.
    assert_eq!(moved_uids(&env).len() as u32, s.moved);
    env.fake.set_faults(Vec::new());
    let rerun = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts()).await;
    // Each rerun moves another three per slice; the batch converges without ever repeating a UID.
    assert!(rerun.is_ok());
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn throttled_moves_wait_and_succeed() {
    let (env, plan, confirmed, before) = big().await;
    env.fake.set_faults(vec![Fault::MoveThrottled(2)]);
    let report = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
        .await
        .expect("throttling is not a failure");
    assert_eq!(summary(&report).moved, plan.count);
    assert_eq!(
        report.status.trash.as_ref().unwrap().stage,
        TrashStage::Moving
    );
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn endless_throttling_stops_the_run_cleanly_and_a_rerun_finishes() {
    let (env, plan, confirmed, before) = big().await;
    env.fake.set_faults(vec![Fault::MoveThrottled(10_000)]);
    let mut o = apply_opts();
    o.throttle.give_up_after = 3;
    let report = apply(&env, plan.batch_id, Some(&plan.confirm_code), o)
        .await
        .expect("a clean stop, not an error");
    assert_eq!(report.status.phase, ScanPhase::Stopped);
    assert_eq!(report.status.stop_reason, Some(ScanStopReason::Throttled));
    assert!(moved_uids(&env).is_empty());
    assert_eq!(
        store(&env).trash_move_batch_state(plan.batch_id).unwrap(),
        BatchState::Aborted
    );
    env.fake.set_faults(Vec::new());
    let report = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
        .await
        .expect("the rerun");
    assert_eq!(summary(&report).moved, plan.count);
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn hostile_move_answers_never_decide_an_item() {
    for fault in [Fault::MoveExtraExpunge, Fault::MoveBadCopyUid] {
        let (env, plan, confirmed, before) = big().await;
        env.fake.set_faults(vec![fault.clone()]);
        let r = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts()).await;
        // An answer the reader refuses ends the run after its slice; one it tolerates changes nothing. Either
        // way what moved is what Gmail did, and the batch is consistent.
        let moved = moved_uids(&env).len() as u32;
        let c = counts(&env, plan.batch_id);
        assert_eq!(c.moved.count, moved, "{fault:?}: {r:?}");
        assert_eq!(c.sending.count, 0, "{fault:?}");
        finish(env, &before, &confirmed).await;
    }
}
