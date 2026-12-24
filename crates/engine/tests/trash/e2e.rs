//! The whole flow against the fake: plan, dry run, confirm, move, local removal, and what comes after.

use std::collections::BTreeSet;

use rusqlite::Connection;
use whosmailing_bridge::ScanKind;
use whosmailing_engine::{RunMode, ScanPhase, TrashProblem};
use whosmailing_fake_imap::Mutation;
use whosmailing_store::{BatchState, ItemState};

use crate::rig::*;

#[tokio::test]
async fn a_confirmed_batch_moves_every_message_to_trash_and_leaves_the_database_coherent() {
    let env = base(600, 900, 21).await;
    let plan = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, plan.batch_id));
    let rows_before = db_rows(&env);
    let state_before = store(&env).mailbox_state(0).unwrap();
    let before = snapshot(&env);
    let mark = env.fake.log_mark();

    let handle = start(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
        .await
        .expect("start");
    let model = handle.model();
    let report = handle.wait().await.expect("the move");
    assert_eq!(report.status.kind, ScanKind::Trash);
    assert_eq!(report.status.phase, ScanPhase::Done);
    let s = summary(&report);
    assert_eq!(s.moved, plan.count);
    assert_eq!(s.moved_bytes, plan.bytes);
    assert_eq!((s.gone, s.protected, s.failed), (0, 0, 0));
    assert!(s.moved_at.is_some());
    assert_eq!(report.status.trash.as_ref().unwrap().moved, plan.count);
    assert!(
        report.status.revision > 0,
        "the UI reloads on a revision change"
    );

    // Gmail: exactly the planned set is in Trash.
    assert_eq!(
        moved_uids(&env),
        confirmed.iter().copied().collect::<BTreeSet<_>>()
    );
    assert_eq!(env.fake.trash_messages(EMAIL).len() as u32, plan.count);
    for r in env.fake.move_records() {
        assert!(r.at > 0 && r.destination_is_trash && r.selected_is_all && r.set_canonical);
        assert!(r.uids.len() <= 50);
    }
    env.fake.assert_trash_moves_only(
        &whosmailing_fake_imap::TrashAllowed::new(confirmed.clone()).confirmed_at(mark),
    );

    // The database: batch done, items moved, rows gone, only exists_count changed in the mailbox state.
    let st = store(&env);
    assert_eq!(
        st.trash_move_batch_state(plan.batch_id).unwrap(),
        BatchState::Done
    );
    assert!(
        items(&env, plan.batch_id)
            .iter()
            .all(|(_, s)| *s == ItemState::Moved)
    );
    assert_eq!(db_rows(&env), rows_before - u64::from(plan.count));
    let after = st.mailbox_state(0).unwrap();
    assert_eq!(
        after.exists_count,
        Some(state_before.exists_count.unwrap() - plan.count)
    );
    assert_eq!(
        whosmailing_store::MailboxState {
            exists_count: state_before.exists_count,
            ..after
        },
        state_before,
        "highest_modseq, uidnext, max_uid and the scan times are untouched (I40)"
    );
    // The live model lost the same rows, and a reload agrees.
    {
        let m = model.read().unwrap();
        let live = m
            .columns()
            .flags()
            .iter()
            .filter(|&&f| f & whosmailing_model::Flags::TOMBSTONE == 0)
            .count();
        assert_eq!(live as u64, rows_before - u64::from(plan.count));
    }
    assert_eq!(
        reload(&env).len() as u64,
        rows_before - u64::from(plan.count)
    );
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn gone_and_starred_messages_are_skipped_and_the_rest_moves() {
    let env = base(600, 900, 22).await;
    let plan = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, plan.batch_id));
    let (deleted, starred) = (confirmed[0], confirmed[1]);
    let before = snapshot(&env);
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &[
                Mutation::Delete(deleted),
                Mutation::SetFlagged(starred, true),
            ],
        )
        .unwrap();
    let rows_before = db_rows(&env);

    let report = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
        .await
        .expect("the move");
    let s = summary(&report);
    assert_eq!(
        (s.moved, s.gone, s.protected, s.failed),
        (plan.count - 2, 1, 1, 0)
    );
    assert_eq!(
        in_state(&env, plan.batch_id, ItemState::Gone),
        BTreeSet::from([deleted])
    );
    assert_eq!(
        in_state(&env, plan.batch_id, ItemState::Protected),
        BTreeSet::from([starred])
    );
    assert!(!moved_uids(&env).contains(&deleted) && !moved_uids(&env).contains(&starred));
    // The Trash move does not remove what it did not move (D13): both rows stay for the sync.
    assert_eq!(db_rows(&env), rows_before - u64::from(plan.count - 2));
    // The batch is done: nothing is queued, sending or failed.
    assert_eq!(
        store(&env).trash_move_batch_state(plan.batch_id).unwrap(),
        BatchState::Done
    );
    let moved: Vec<u32> = moved_uids(&env).into_iter().collect();
    env.fake
        .assert_trash_moves_only(&whosmailing_fake_imap::TrashAllowed::new(confirmed.clone()));
    env.fake
        .assert_conservation_allowing(&before, &moved, &[deleted]);
    env.fake.assert_no_other_write_allowing(&before, &[starred]);
    env.fake.assert_no_password_login();
    env.fake.shutdown().await;
}

#[tokio::test]
async fn a_sync_after_a_move_stays_consistent_and_finds_what_the_trash_left() {
    let env = base(600, 900, 23).await;
    let plan = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, plan.batch_id));
    let deleted = confirmed[0];
    let before = snapshot(&env);
    // One message vanishes on Gmail before the move: it is `Gone`, and the sync removes its row afterwards.
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::Delete(deleted)])
        .unwrap();
    apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
        .await
        .expect("the move");

    let mut o = opts();
    o.mode = RunMode::SyncOnly;
    let report = scan(&env, o).await.expect("a sync after the trash");
    assert_eq!(report.status.kind, ScanKind::Sync);
    assert!(report.summary.complete);
    assert_eq!(report.status.sync.as_ref().unwrap().removed, 1);
    let model = reload(&env);
    assert_eq!(
        model.len(),
        600 - plan.count,
        "the moved rows and the deleted one are gone"
    );
    let moved: Vec<u32> = moved_uids(&env).into_iter().collect();
    env.fake
        .assert_conservation_allowing(&before, &moved, &[deleted]);
    env.fake
        .assert_trash_moves_only(&whosmailing_fake_imap::TrashAllowed::new(confirmed));
    env.fake.assert_no_password_login();
    env.fake.shutdown().await;
}

#[tokio::test]
async fn the_attachment_rows_of_moved_messages_are_removed() {
    let env = base(500, 800, 24).await;
    let mut o = opts();
    o.mode = RunMode::Attachments;
    o.attach_window_rows = 50;
    scan(&env, o).await.expect("an attachments pass");
    let plan = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, plan.batch_id));
    let rows_of = |env: &Env| -> BTreeSet<u32> {
        let c = Connection::open(&env.db).unwrap();
        let mut st = c.prepare("SELECT uid FROM attachments").unwrap();
        st.query_map([], |r| r.get::<_, u32>(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let planned: BTreeSet<u32> = confirmed.iter().copied().collect();
    let had: BTreeSet<u32> = rows_of(&env).intersection(&planned).copied().collect();
    assert!(
        !had.is_empty(),
        "the planned messages include some with attachments"
    );
    let all_before = rows_of(&env).len();
    let before = snapshot(&env);
    apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
        .await
        .expect("the move");
    let left = rows_of(&env);
    assert!(left.intersection(&planned).next().is_none());
    assert_eq!(left.len(), all_before - had.len());
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_second_apply_of_a_done_batch_is_refused() {
    let env = base(400, 600, 25).await;
    let plan = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, plan.batch_id));
    let before = snapshot(&env);
    apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
        .await
        .unwrap();
    let again = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts()).await;
    match again {
        Err(whosmailing_engine::EngineError::Trash(TrashProblem::AlreadyDone)) => {}
        other => panic!("{other:?}"),
    }
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn the_batches_list_shows_the_counts_and_the_label() {
    let env = base(400, 600, 26).await;
    let plan = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, plan.batch_id));
    let before = snapshot(&env);
    let list = env
        .engine
        .trash_batches(whosmailing_engine::AccountRef::Id(1))
        .await
        .unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(
        (list[0].id, list[0].count, list[0].moved),
        (plan.batch_id, plan.count, 0)
    );
    assert_eq!(list[0].label, plan.label);
    assert!(!plan.label.is_empty());
    apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
        .await
        .unwrap();
    let list = env
        .engine
        .trash_batches(whosmailing_engine::AccountRef::Id(1))
        .await
        .unwrap();
    assert_eq!((list[0].moved, list[0].failed), (plan.count, 0));
    assert_eq!(list[0].state, whosmailing_bridge::TrashBatchState::Done);
    finish(env, &before, &confirmed).await;
}
