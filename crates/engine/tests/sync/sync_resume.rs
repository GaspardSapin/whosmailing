//! A sync that is cancelled, cut or failed leaves the previous base (spec 05 I19), and the run after it ends
//! with a database equal to an uninterrupted run.

use std::time::Duration;

use crate::rig::*;
use whosmailing_bridge::SyncStage;
use whosmailing_engine::{AccountRef, ScanPhase};
use whosmailing_fake_imap::{Fault, MutationPlan};

/// Mutates a rig so that every stage has work: new mail, many changes, deletions.
async fn busy_rig(seed: u64) -> Env {
    let (env, _) = base(3_000, 4_500, seed).await;
    let plan = MutationPlan {
        seed,
        flag_bp: 1_500,
        label_bp: 500,
        delete_bp: 300,
        append: 300,
        new_uidvalidity: None,
    };
    env.fake.mutate_plan(EMAIL, FAKE_ALL_MAIL, &plan).unwrap();
    env
}

#[tokio::test]
async fn a_cancel_in_every_stage_keeps_the_base_and_the_rerun_equals_an_uninterrupted_run() {
    for target in [
        SyncStage::NewMessages,
        SyncStage::Changes,
        SyncStage::Deletions,
    ] {
        let env = busy_rig(61).await;
        let before = state(&env);
        env.fake.set_faults(vec![Fault::FetchDelay(25)]);
        let handle = env
            .engine
            .start_scan(AccountRef::Id(1), opts())
            .await
            .expect("start");
        // Wait for the stage (or the end of a stage that is too short to catch), then cancel.
        for _ in 0..4_000 {
            let st = handle.status();
            if st.phase != ScanPhase::Scanning || st.sync.is_some_and(|s| s.stage == target) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        handle.cancel();
        let report = handle.wait().await.expect("a clean stop or a finished run");
        env.fake.set_faults(Vec::new());
        let after = state(&env);
        if report.status.phase == ScanPhase::Stopped {
            assert_eq!(
                after.highest_modseq, before.highest_modseq,
                "{target:?}: the base did not move"
            );
            assert_eq!(after.last_sync_at, before.last_sync_at, "{target:?}");
            assert!(!report.status.sync.expect("counters").complete);
        }
        // Whatever happened, the next run converges to the server's state.
        let rerun = sync(&env).await.expect("rerun");
        assert!(rerun.status.sync.expect("counters").complete, "{target:?}");
        assert_db_equals_fake(&env);
        let end = state(&env);
        assert_eq!(end.highest_modseq, counters(&env).highest_modseq);
        assert_eq!(end.exists_count, Some(counters(&env).exists));
        env.finish().await;
    }
}

#[tokio::test]
async fn cut_connections_during_the_sync_lose_nothing() {
    let env = busy_rig(62).await;
    env.fake.set_faults(vec![Fault::DropMidFetch {
        after_messages: 20,
        times: 3,
    }]);
    let report = sync(&env).await.expect("sync");
    env.fake.set_faults(Vec::new());
    let s = report.status.sync.expect("counters");
    if !s.complete {
        let again = sync(&env).await.expect("rerun");
        assert!(again.status.sync.expect("counters").complete);
    }
    assert_db_equals_fake(&env);
    env.finish().await;
}

#[tokio::test]
async fn a_killed_tail_resumes_on_the_next_run() {
    let (env, _) = base(1_000, 1_800, 63).await;
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &[whosmailing_fake_imap::Mutation::Append(900)],
        )
        .unwrap();
    env.fake.set_faults(vec![Fault::FetchDelay(30)]);
    let handle = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap();
    for _ in 0..4_000 {
        if handle.status().chunks_done >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    handle.cancel();
    let first = handle.wait().await.expect("clean stop");
    env.fake.set_faults(Vec::new());
    assert_eq!(first.status.phase, ScanPhase::Stopped);
    let before = state(&env);
    assert!(
        before.last_full_scan_at.is_some(),
        "a sync never resets the scan time"
    );
    let rerun = sync(&env).await.expect("rerun");
    assert!(
        rerun.status.resumed,
        "the pending chunks of the killed tail"
    );
    assert!(rerun.status.sync.expect("counters").complete);
    assert_db_equals_fake(&env);
    env.finish().await;
}

/// Live rows of mailbox 0 in a model: (all, distinct UIDs).
fn live_rows(model: &whosmailing_model::Model) -> (usize, usize) {
    let c = model.columns();
    let mut uids: Vec<u32> = c
        .src()
        .iter()
        .zip(c.flags())
        .zip(c.uid())
        .filter(|((s, f), _)| **s == 0 && **f & whosmailing_model::Flags::TOMBSTONE == 0)
        .map(|(_, u)| *u)
        .collect();
    let total = uids.len();
    uids.sort_unstable();
    uids.dedup();
    (total, uids.len())
}

/// Security finding S5-1: a tail chunk that fails four times is recovered by the deletion stage, then requeued
/// by the next run. The writer never appends a UID that has a live row, so the model holds no duplicate.
#[tokio::test]
async fn a_failed_tail_chunk_recovered_then_requeued_adds_no_duplicate_row() {
    for reload_between in [false, true] {
        let (env, _) = base(300, 450, 91).await;
        env.fake
            .mutate(
                EMAIL,
                FAKE_ALL_MAIL,
                &[whosmailing_fake_imap::Mutation::Append(45)],
            )
            .unwrap();
        env.fake.set_faults(vec![Fault::DropMidFetch {
            after_messages: 10,
            times: 4,
        }]);
        let mut o = opts();
        o.chunk_messages = 1_000;
        let first = scan(&env, o).await.expect("sync 1");
        env.fake.set_faults(Vec::new());
        let s = first.status.sync.expect("counters");
        assert_eq!(first.status.chunks_failed, 1);
        assert_eq!(
            s.recovered, 45,
            "the deletion stage fetched what the chunk could not"
        );
        assert!(!s.complete);
        if reload_between {
            invalidate_model_cache(&env);
        }
        let handle = env
            .engine
            .start_scan(AccountRef::Id(1), opts())
            .await
            .expect("start");
        let live = handle.model();
        let second = handle.wait().await.expect("sync 2");
        assert!(second.status.sync.expect("counters").complete);
        let exists = counters(&env).exists;
        assert_eq!(
            live_rows(&live.read().unwrap()),
            (exists as usize, exists as usize)
        );
        assert_eq!(second.summary.messages, u64::from(exists));
        assert_eq!(state(&env).exists_count, Some(exists));
        assert_db_equals_fake(&env);
        env.finish().await;
    }
}
