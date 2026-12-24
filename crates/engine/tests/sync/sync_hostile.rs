//! A hostile or buggy server cannot make a sync delete, alter or invent a wrong row (spec 05 I18, I22): every
//! poison leaves the database as it was, or the run fails with a typed error, and an empty or truncated
//! `SEARCH` never deletes.

use crate::rig::*;
use whosmailing_engine::{EngineError, ScanProblem};
use whosmailing_fake_imap::{ChangesPoison, Fault, Mutation, SearchPoison};

/// A rig with a complete base, one message deleted on the server (so the count gate fires), and the rows of
/// the database before the sync.
async fn with_a_deletion(seed: u64) -> (Env, u32, u32) {
    let (env, _) = base(1_500, 2_200, seed).await;
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let doomed = uids[40];
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::Delete(doomed)])
        .unwrap();
    let rows = reload(&env).len();
    (env, doomed, rows)
}

#[tokio::test]
async fn an_empty_or_truncated_search_is_inconsistent_and_deletes_nothing() {
    for poison in [SearchPoison::Empty, SearchPoison::Truncated] {
        let (env, doomed, rows) = with_a_deletion(51).await;
        let before = state(&env);
        env.fake.set_faults(vec![Fault::PoisonSearch(poison)]);
        let error = sync(&env).await.expect_err("inconsistent");
        assert!(
            matches!(error, EngineError::Scan(ScanProblem::SyncInconsistent)),
            "{poison:?}: {error:?}"
        );
        assert_eq!(error.code(), "imapProtocol");
        let model = reload(&env);
        assert_eq!(model.len(), rows, "{poison:?}: nothing was deleted");
        assert!(model.find_row(0, doomed).is_some());
        let after = state(&env);
        assert_eq!(
            after.highest_modseq, before.highest_modseq,
            "the base did not move"
        );
        assert_eq!(after.last_sync_at, before.last_sync_at);
        env.fake.set_faults(Vec::new());
        env.finish().await;
    }
}

#[tokio::test]
async fn a_malformed_search_answer_gives_the_window_up_and_deletes_nothing() {
    for poison in [
        SearchPoison::Unsorted,
        SearchPoison::Duplicate,
        SearchPoison::OutOfRange,
        SearchPoison::Garbage,
        SearchPoison::TooMany,
    ] {
        let (env, doomed, rows) = with_a_deletion(52).await;
        let before = state(&env);
        env.fake.set_faults(vec![Fault::PoisonSearch(poison)]);
        let report = sync(&env)
            .await
            .expect("the run ends, it is only incomplete");
        let s = report.status.sync.expect("counters");
        assert!(!s.complete, "{poison:?}: {s:?}");
        assert!(s.changes_skipped >= 1);
        assert_eq!((s.removed, s.recovered), (0, 0));
        let model = reload(&env);
        assert_eq!(model.len(), rows, "{poison:?}: nothing was deleted");
        assert!(model.find_row(0, doomed).is_some());
        assert_eq!(
            state(&env).highest_modseq,
            before.highest_modseq,
            "the base did not move"
        );
        env.fake.set_faults(Vec::new());
        // The next run, with the server honest again, finishes the job.
        let report = sync(&env).await.expect("sync");
        assert!(report.status.sync.expect("counters").complete);
        assert_db_equals_fake(&env);
        env.finish().await;
    }
}

#[tokio::test]
async fn an_answer_written_one_byte_at_a_time_is_still_exact() {
    let (env, doomed, rows) = with_a_deletion(53).await;
    env.fake
        .set_faults(vec![Fault::PoisonSearch(SearchPoison::SplitLine)]);
    let report = sync(&env).await.expect("sync");
    assert!(report.status.sync.expect("counters").complete);
    let model = reload(&env);
    assert_eq!(model.len(), rows - 1);
    assert!(model.find_row(0, doomed).is_none());
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

#[tokio::test]
async fn a_poisoned_changes_answer_never_writes_a_wrong_row() {
    for poison in [
        ChangesPoison::Garbage,
        ChangesPoison::OutOfRange,
        ChangesPoison::HugeModseq,
        ChangesPoison::Repeat,
        ChangesPoison::NoUid,
    ] {
        let (env, _) = base(1_200, 1_900, 54).await;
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
        let before = state(&env);
        let rows = reload(&env).len();
        env.fake.set_faults(vec![Fault::PoisonChanges(poison)]);
        let report = sync(&env).await.expect("the run ends");
        let s = report.status.sync.expect("counters");
        assert_eq!(
            reload(&env).len(),
            rows,
            "{poison:?}: no row was invented or lost"
        );
        env.fake.set_faults(Vec::new());
        if s.complete {
            assert_db_equals_fake(&env);
        } else {
            assert_eq!(
                state(&env).highest_modseq,
                before.highest_modseq,
                "{poison:?}: base kept"
            );
            let again = sync(&env).await.expect("sync");
            assert!(again.status.sync.expect("counters").complete);
            assert_db_equals_fake(&env);
        }
        env.finish().await;
    }
}

#[tokio::test]
async fn unsolicited_updates_never_become_phantom_messages() {
    let (env, _) = base(1_000, 1_600, 55).await;
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::Append(60)])
        .unwrap();
    env.fake
        .set_faults(vec![Fault::UnsolicitedUpdates { every: 3 }]);
    let _ = sync(&env).await.expect("the run ends");
    // Every row of the database is a real message with its real size: a flags-only line is never a row.
    let model = reload(&env);
    let truth = env.fake.existing_uids(FAKE_ALL_MAIL);
    assert_eq!(model.len() as usize, truth.len());
    let c = model.columns();
    for (row, &uid) in c.uid().iter().enumerate() {
        let real = env.fake.message(FAKE_ALL_MAIL, uid).expect("a real UID");
        assert_eq!(c.size()[row], real.size, "size of {uid}");
        assert_eq!(c.gm_msgid()[row], real.gm_msgid);
    }
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

#[tokio::test]
async fn an_exists_that_lies_makes_the_totals_disagree_and_nothing_is_deleted() {
    let (env, _) = base(1_000, 1_700, 56).await;
    let rows = reload(&env).len();
    env.fake
        .set_faults(vec![Fault::ExistsLie { reported: 1_400 }]);
    let error = sync(&env).await.expect_err("inconsistent");
    assert!(
        matches!(error, EngineError::Scan(ScanProblem::SyncInconsistent)),
        "{error:?}"
    );
    assert_eq!(reload(&env).len(), rows);
    env.fake.set_faults(Vec::new());
    env.finish().await;
}
