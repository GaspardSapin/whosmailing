//! The observation of a move needs a fresh view (spec 07 D8, D15, D20, section 5.4, amendment of 2026-12-22).
//!
//! A real move showed that messages moved to Gmail's Trash could all be recorded `Failed`: the read
//! connection had `EXAMINE`d before the move and Gmail kept answering "present". The fake now keeps one view per
//! session (the default is refreshed by `NOOP`), with two faults for the doubts that remain: `ViewNewConnectionOnly`
//! and `ViewDelay`. Every test here ends with the fake's oracle: no write but `SELECT` of `\All` and `UID MOVE`
//! inside the confirmed list.

use std::collections::BTreeSet;
use std::time::Duration;

use rusqlite::Connection;
use whosmailing_bridge::{TrashStage, TrashSummaryState};
use whosmailing_engine::{ObservePolicy, ScanPhase, ScanStopReason};
use whosmailing_fake_imap::{Fault, Mutation};
use whosmailing_store::{BatchState, ItemState};

use crate::rig::*;

/// Every UID named in a `UID MOVE`, with repeats.
fn named(env: &Env) -> Vec<u32> {
    env.fake
        .move_records()
        .into_iter()
        .flat_map(|r| r.uids)
        .collect()
}

fn no_repeat(uids: &[u32]) -> bool {
    uids.len() == uids.iter().collect::<BTreeSet<_>>().len()
}

fn slices(count: u32) -> usize {
    count.div_ceil(SLICE) as usize
}

fn examine_connections(env: &Env) -> Vec<u32> {
    env.fake
        .commands_with_verb("EXAMINE")
        .into_iter()
        .map(|c| c.conn)
        .collect()
}

#[tokio::test]
async fn with_the_default_view_a_clean_move_costs_one_noop_per_slice_and_no_new_connection() {
    let env = base(1200, 1600, 91).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    let noops_before = env.fake.commands_with_verb("NOOP").len();
    let examines_before = examine_connections(&env).len();
    let report = apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
        .await
        .expect("move");
    let s = summary(&report);
    assert_eq!((s.moved, s.failed, s.gone), (p.count, 0, 0));
    assert_eq!(s.state, TrashSummaryState::Done);
    let noops = env.fake.commands_with_verb("NOOP").len() - noops_before;
    assert!(
        noops >= slices(p.count),
        "{noops} NOOPs for {} slices",
        slices(p.count)
    );
    // The read connection, then the one of the second verification: nothing else connected to read.
    assert_eq!(examine_connections(&env).len() - examines_before, 2);
    assert!(no_repeat(&named(&env)));
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn with_view_new_connection_only_the_move_is_seen_on_a_new_connection() {
    let env = base(1200, 1600, 92).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    env.fake.set_faults(vec![Fault::ViewNewConnectionOnly]);
    let examines_before = examine_connections(&env).len();
    let report = apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
        .await
        .expect("move");
    let s = summary(&report);
    assert_eq!((s.moved, s.failed), (p.count, 0));
    // Each slice needed a round on a new connection: more `EXAMINE`s than the two of a clean run.
    assert!(examine_connections(&env).len() - examines_before >= 2 + slices(p.count));
    assert!(no_repeat(&named(&env)));
    assert_eq!(s.state, TrashSummaryState::Done);
    env.fake.set_faults(Vec::new());
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_move_visible_for_a_while_is_seen_in_a_later_round_and_nothing_fails() {
    let env = base(1200, 1600, 93).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    // Visible for 150 ms; rounds at about 0, 20, 40 and 60 ms are not enough, so give the rounds room.
    env.fake.set_faults(vec![Fault::ViewDelay(150)]);
    let mut o = apply_opts();
    o.observe = ObservePolicy {
        waits: [Duration::from_millis(60); 3],
    };
    let report = apply(&env, p.batch_id, Some(&p.confirm_code), o)
        .await
        .expect("move");
    let s = summary(&report);
    assert_eq!((s.moved, s.failed), (p.count, 0), "{s:?}");
    assert_eq!(s.state, TrashSummaryState::Done);
    assert!(no_repeat(&named(&env)), "never a second MOVE");
    env.fake.set_faults(Vec::new());
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_delay_that_outlasts_the_rounds_fails_the_slice_stops_the_run_and_the_rerun_finishes_it()
{
    let env = base(1200, 1600, 94).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    env.fake.set_faults(vec![Fault::ViewDelay(60_000)]);
    let report = apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
        .await
        .expect("a clean stop");
    let s = summary(&report);
    // One slice was sent and is still shown after the last round: `Failed`, and no other slice was sent.
    assert_eq!((s.moved, s.failed), (0, SLICE), "{s:?}");
    assert_eq!(s.state, TrashSummaryState::Aborted);
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(env.fake.move_records().len(), 1);
    assert_eq!(
        in_state(&env, p.batch_id, ItemState::Failed).len() as u32,
        SLICE
    );
    assert_eq!(
        store(&env).trash_move_batch_state(p.batch_id).unwrap(),
        BatchState::Aborted
    );
    // The rows are still local: nothing was observed moved.
    assert_eq!(db_rows(&env), 1200);

    // The view catches up (a new fake state: the delay ends with the faults). The rerun observes first: the
    // failed slice is `Moved` without a second MOVE, then the rest goes.
    env.fake.set_faults(Vec::new());
    let report = apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
        .await
        .expect("the rerun");
    let s = summary(&report);
    assert_eq!((s.moved, s.failed, s.gone), (p.count, 0, 0), "{s:?}");
    assert_eq!(s.state, TrashSummaryState::Done);
    assert!(no_repeat(&named(&env)), "{:?}", named(&env));
    assert_eq!(db_rows(&env), 1200 - u64::from(p.count));
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_cancel_between_rounds_stops_cleanly_and_keeps_the_journal() {
    let env = base(1200, 1600, 95).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    env.fake.set_faults(vec![Fault::ViewDelay(60_000)]);
    let mut o = apply_opts();
    o.observe = ObservePolicy {
        waits: [Duration::from_secs(30); 3],
    };
    let h = start(&env, p.batch_id, Some(&p.confirm_code), o)
        .await
        .unwrap();
    for _ in 0..400 {
        // Round 1 found them present and the run is now waiting for round 2.
        if h.status().trash.as_ref().map(|s| s.stage) == Some(TrashStage::Observing)
            && !env.fake.move_records().is_empty()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    h.cancel();
    let report = tokio::time::timeout(Duration::from_secs(10), h.wait())
        .await
        .expect("the cancel must end the wait")
        .expect("a clean stop");
    assert_eq!(report.status.phase, ScanPhase::Stopped);
    assert_eq!(report.status.stop_reason, Some(ScanStopReason::Cancelled));
    // The slice is `Sending`: the journal says "sent, outcome unknown".
    assert_eq!(
        in_state(&env, p.batch_id, ItemState::Sending).len() as u32,
        SLICE
    );
    assert_eq!(env.fake.move_records().len(), 1);
    env.fake.set_faults(Vec::new());
    let report = apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
        .await
        .expect("the rerun");
    assert_eq!(summary(&report).moved, p.count);
    assert!(no_repeat(&named(&env)));
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn planned_renewals_do_not_spend_the_reconnect_budget() {
    let env = base(1200, 1600, 96).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    // Every slice needs a round on a new connection, and no reconnection is allowed at all.
    env.fake.set_faults(vec![Fault::ViewNewConnectionOnly]);
    let mut o = apply_opts();
    o.connections_reconnects = 0;
    let report = apply(&env, p.batch_id, Some(&p.confirm_code), o)
        .await
        .expect("move");
    assert_eq!(summary(&report).moved, p.count);
    env.fake.set_faults(Vec::new());
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn the_second_verification_runs_on_a_new_connection_and_sees_a_late_star() {
    let env = base(600, 900, 97).await;
    let p = plan_ok(&env).await;
    let all = uids_of(&items(&env, p.batch_id));
    let starred = all[all.len() / 2];
    let before = snapshot(&env);
    env.fake
        .set_faults(vec![Fault::ExternalStarAfterVerify(starred)]);
    let report = apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
        .await
        .expect("move");
    let s = summary(&report);
    assert_eq!((s.moved, s.protected), (p.count - 1, 1));
    assert!(!moved_uids(&env).contains(&starred));
    let conns = examine_connections(&env);
    assert!(
        conns.windows(2).any(|w| w[0] != w[1]),
        "two EXAMINEs on two connections: {conns:?}"
    );
    // The verification of the second connection came after the first one, and the star was in it.
    let moved: Vec<u32> = all.iter().copied().filter(|u| *u != starred).collect();
    env.fake.set_faults(Vec::new());
    finish_touching(env, &before, &moved, &[starred]).await;
}

/// Runs one slice that stays shown (so every item of the batch ends `Failed` although Gmail moved it).
async fn all_failed_but_in_the_trash(env: &Env, batch: i64, code: &str) {
    env.fake.set_faults(vec![Fault::ViewDelay(60_000)]);
    let mut o = apply_opts();
    o.move_chunk = 500;
    let report = apply(env, batch, Some(code), o).await.expect("stop");
    let s = summary(&report);
    assert_eq!((s.moved, s.state), (0, TrashSummaryState::Aborted));
    assert!(s.failed > 0);
    // Gmail did move them all: they are in Trash.
    assert_eq!(env.fake.trash_messages(EMAIL).len() as u32, s.failed);
    // The delay ends (the view catches up), as it did for the user before the rerun.
    env.fake.set_faults(Vec::new());
}

#[tokio::test]
async fn failed_items_found_absent_on_a_rerun_are_moved_not_gone_and_nothing_is_sent() {
    let env = base(1200, 1600, 98).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    all_failed_but_in_the_trash(&env, p.batch_id, &p.confirm_code).await;
    assert_eq!(
        in_state(&env, p.batch_id, ItemState::Failed).len() as u32,
        p.count
    );
    let (moves, selects) = (
        env.fake.move_records().len(),
        env.fake.select_records().len(),
    );

    // A dry run writes nothing and does not read them as moved nor as gone.
    let report = apply(&env, p.batch_id, None, apply_opts())
        .await
        .expect("dry run");
    assert_eq!(verify_report(&report).gone, 0);
    assert_eq!(
        in_state(&env, p.batch_id, ItemState::Failed).len() as u32,
        p.count
    );

    let report = apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
        .await
        .expect("the rerun");
    let s = summary(&report);
    assert_eq!(
        (s.moved, s.failed, s.gone, s.protected),
        (p.count, 0, 0, 0),
        "{s:?}"
    );
    assert_eq!(s.state, TrashSummaryState::Done);
    assert_eq!(
        store(&env).trash_move_batch_state(p.batch_id).unwrap(),
        BatchState::Done
    );
    assert_eq!(
        db_rows(&env),
        1200 - u64::from(p.count),
        "removed locally (I40)"
    );
    // Reads only: no MOVE and no SELECT in the rerun, and the confirmer was still asked and said yes.
    assert_eq!(env.fake.move_records().len(), moves);
    assert_eq!(env.fake.select_records().len(), selects);
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn failed_items_are_moved_on_a_rerun_even_when_a_sync_already_deleted_their_rows() {
    let env = base(1200, 1600, 99).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    all_failed_but_in_the_trash(&env, p.batch_id, &p.confirm_code).await;
    // A sync saw them leave All Mail and deleted the local rows (the user's database after 0.9.0 and a sync).
    {
        let db = Connection::open(&env.db).unwrap();
        for uid in &confirmed {
            db.execute("DELETE FROM messages WHERE uid = ?1", [uid])
                .unwrap();
        }
    }
    let report = apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
        .await
        .expect("the rerun");
    let s = summary(&report);
    assert_eq!((s.moved, s.failed, s.gone), (p.count, 0, 0), "{s:?}");
    assert_eq!(
        store(&env).trash_move_batch_state(p.batch_id).unwrap(),
        BatchState::Done
    );
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_mixed_batch_moves_the_absent_ones_and_requeues_only_the_ones_still_shown() {
    let env = base(1200, 1600, 100).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    // Gmail moves the first five of the single slice and answers OK as if all had moved.
    env.fake.set_faults(vec![Fault::MovePartial(5)]);
    let mut o = apply_opts();
    o.move_chunk = 500;
    let report = apply(&env, p.batch_id, Some(&p.confirm_code), o)
        .await
        .expect("stop");
    let s = summary(&report);
    assert_eq!((s.moved, s.failed), (5, p.count - 5), "{s:?}");
    let first_pass = named(&env);
    env.fake.set_faults(Vec::new());
    let report = apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
        .await
        .expect("the rerun");
    let s = summary(&report);
    assert_eq!((s.moved, s.failed), (p.count, 0), "{s:?}");
    // The five that moved were never named again; the others were named once more.
    let second_pass: Vec<u32> = named(&env)[first_pass.len()..].to_vec();
    let moved_first: BTreeSet<u32> = env.fake.move_records()[0].moved.iter().copied().collect();
    assert!(second_pass.iter().all(|u| !moved_first.contains(u)));
    assert_eq!(second_pass.len() as u32, p.count - 5);
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_message_deleted_by_someone_else_is_gone_while_failed_ones_found_absent_are_moved() {
    // `Gone` (never sent by us, absent at the verification) stays `Gone`; the `Failed` ones found absent are `Moved`
    // (the tests above). Here: one message deleted by someone else before the run.
    let env = base(1200, 1600, 101).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    let deleted = confirmed[confirmed.len() - 1];
    // The last item is deleted by someone else before the run: it is `Gone`, and the rest moves.
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::Delete(deleted)])
        .unwrap();
    let report = apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
        .await
        .expect("move");
    let s = summary(&report);
    assert_eq!((s.moved, s.gone, s.failed), (p.count - 1, 1, 0), "{s:?}");
    let moved: Vec<u32> = confirmed
        .iter()
        .copied()
        .filter(|u| *u != deleted)
        .collect();
    env.fake
        .assert_trash_moves_only(&whosmailing_fake_imap::TrashAllowed::new(moved.clone()));
    env.fake
        .assert_conservation_allowing(&before, &moved, &[deleted]);
    env.fake.assert_no_password_login();
    env.fake.shutdown().await;
}

#[tokio::test]
async fn a_confirmed_run_that_only_finds_failed_items_absent_asks_nothing_and_opens_no_write_connection()
 {
    let env = base(1200, 1600, 102).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    all_failed_but_in_the_trash(&env, p.batch_id, &p.confirm_code).await;
    let (moves, selects) = (
        env.fake.move_records().len(),
        env.fake.select_records().len(),
    );
    let connections = env.fake.imap_connections();

    // A dry run on it checks nothing: the failed items are neither verified nor gone.
    let dry = apply(&env, p.batch_id, None, apply_opts())
        .await
        .expect("dry run");
    assert_eq!(verify_report(&dry).checked, 0);

    // The confirmed run: the confirmer must never be asked (nothing is left to move), and it must say yes only
    // if it were, so a call would show.
    let confirmer = std::sync::Arc::new(whosmailing_engine::ScriptedConfirmer::confirming());
    let report = start_with(
        &env,
        p.batch_id,
        Some(&p.confirm_code),
        apply_opts(),
        confirmer.clone(),
    )
    .await
    .expect("start")
    .wait()
    .await
    .expect("the rerun");
    let s = summary(&report);
    assert_eq!(
        (s.moved, s.failed, s.gone, s.protected),
        (p.count, 0, 0, 0),
        "{s:?}"
    );
    assert_eq!(s.state, TrashSummaryState::Done);
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(confirmer.calls(), 0, "the window is never asked");
    assert_eq!(env.fake.move_records().len(), moves, "no UID MOVE");
    assert_eq!(
        env.fake.select_records().len(),
        selects,
        "no SELECT: no write connection"
    );
    // The dry run and the confirmed run each opened exactly one read connection (EXAMINE only).
    assert_eq!(env.fake.imap_connections() - connections, 2);
    assert_eq!(
        store(&env).trash_move_batch_state(p.batch_id).unwrap(),
        BatchState::Done
    );
    assert_eq!(db_rows(&env), 1200 - u64::from(p.count));
    finish(env, &before, &confirmed).await;
}
