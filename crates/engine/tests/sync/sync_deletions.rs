//! Stage 3 (spec 05 section 7.5): the count gate, the windowed search, removals, recovery, compaction.

use crate::rig::*;
use whosmailing_fake_imap::Mutation;

#[tokio::test]
async fn a_deletion_without_a_modseq_bump_is_found_by_the_count_gate() {
    let (env, _) = base(2_500, 3_800, 31).await;
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let doomed = [uids[5], uids[900], uids[2_400]];
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &doomed
                .iter()
                .map(|&u| Mutation::Delete(u))
                .collect::<Vec<_>>(),
        )
        .unwrap();
    let report = sync(&env).await.expect("sync");
    let s = report.status.sync.expect("counters");
    assert_eq!((s.removed, s.updated, s.new_messages), (3, 0, 0));
    assert!(s.complete);
    assert!(!env.fake.search_log().is_empty(), "the gate fired");
    assert!(env.fake.search_log().iter().all(|r| r.criteria_exact));
    assert_db_equals_fake(&env);
    let model = reload(&env);
    assert!(doomed.iter().all(|&u| model.find_row(0, u).is_none()));
    assert_eq!(report.summary.messages, 2_497);
    env.finish().await;
}

#[tokio::test]
async fn windows_of_the_search_are_walked_and_a_lost_row_is_recovered() {
    let (env, _) = base(2_000, 3_000, 32).await;
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let lost = [uids[3], uids[4], uids[1_000], uids[1_990]];
    lose_rows(&env, &lost);
    let mut o = opts();
    o.search_window = 400;
    let report = scan(&env, o).await.expect("sync");
    let s = report.status.sync.expect("counters");
    assert_eq!((s.recovered, s.removed), (4, 0));
    assert!(s.complete);
    let searches = env.fake.search_log();
    assert_eq!(searches.len(), 8, "2,999 UIDs in windows of 400");
    assert!(
        searches
            .iter()
            .all(|r| r.criteria_exact && r.hi - r.lo < 400)
    );
    assert_db_equals_fake(&env);
    env.finish().await;
}

#[tokio::test]
async fn a_message_deleted_and_recreated_with_a_new_uid_is_one_removal_and_one_addition() {
    let (env, _) = base(1_000, 1_700, 33).await;
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &[Mutation::Delete(uids[10]), Mutation::Append(1)],
        )
        .unwrap();
    let report = sync(&env).await.expect("sync");
    let s = report.status.sync.expect("counters");
    assert_eq!((s.removed, s.new_messages), (1, 1));
    assert_db_equals_fake(&env);
    env.finish().await;
}

#[tokio::test]
async fn above_five_percent_of_tombstones_the_model_is_compacted_and_stays_consistent() {
    let (env, _) = base(3_000, 4_500, 34).await;
    let doomed: Vec<u32> = env
        .fake
        .existing_uids(FAKE_ALL_MAIL)
        .into_iter()
        .step_by(7)
        .take(400)
        .collect();
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &doomed
                .iter()
                .map(|&u| Mutation::Delete(u))
                .collect::<Vec<_>>(),
        )
        .unwrap();
    let handle = env
        .engine
        .start_scan(whosmailing_engine::AccountRef::Id(1), opts())
        .await
        .expect("start");
    let live = handle.model();
    let generation = live.read().unwrap().generation();
    let report = handle.wait().await.expect("sync");
    assert_eq!(report.status.sync.expect("counters").removed, 400);
    {
        let model = live.read().unwrap();
        assert_eq!(
            model.generation(),
            generation + 1,
            "the compaction bumped it once"
        );
        assert_eq!((model.len(), model.tombstones()), (2_600, 0));
    }
    assert_db_equals_fake(&env);
    env.finish().await;
}

#[tokio::test]
async fn a_few_deletions_leave_tombstones_and_the_generation_alone() {
    let (env, _) = base(3_000, 4_500, 35).await;
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &[Mutation::Delete(uids[7]), Mutation::Delete(uids[8])],
        )
        .unwrap();
    let handle = env
        .engine
        .start_scan(whosmailing_engine::AccountRef::Id(1), opts())
        .await
        .expect("start");
    let live = handle.model();
    let generation = live.read().unwrap().generation();
    handle.wait().await.expect("sync");
    {
        let model = live.read().unwrap();
        assert_eq!(model.generation(), generation);
        assert_eq!(
            model.tombstones(),
            2,
            "tombstones are never persisted and not compacted for a handful"
        );
    }
    assert_db_equals_fake(&env);
    env.finish().await;
}
