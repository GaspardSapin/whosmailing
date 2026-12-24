//! QA of the observation fix (spec 07 D8, D15, D19, D20, sections 5.4, 8.3 and 16, amendment of 2026-12-22), written
//! from the spec and not from `src/trash/`. Filter: `qa_obs::`.
//!
//! What must hold, whatever the server's view does:
//! - one `UID MOVE` per UID **in a run** (never a second one because the view is late);
//! - no `UID MOVE` before a verification and the confirmation (the fake's oracle `assert_trash_moves_only`);
//! - conservation: every message is in exactly one of All Mail and Trash, and no local row is removed for a message that
//!   Gmail still shows in All Mail (checked against the fake's real mailbox, not against a view);
//! - the 0.9.0 case: a batch with every item `Failed` although Gmail moved it (the 0.9.0 outcome), then a rerun,
//!   a sync and a rerun, and a dry run.
//!
//! Time is scaled: the observation waits are 100, 300 and 600 ms instead of 1, 3 and 6 s (cumulative 1 s instead of 10 s),
//! so a `ViewDelay` of 50, 300 and 900 ms stands for 0.5, 3 and 9 s and 5,000 ms for "15 s".

use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use whosmailing_bridge::TrashSummaryState;
use whosmailing_engine::{
    ApplyOptions, ConfirmAnswer, ConfirmFacts, MoveConfirmer, ObservePolicy, RunMode, ScanPhase,
    ScanStopReason,
};
use whosmailing_fake_imap::{Fault, Mutation};
use whosmailing_store::{BatchState, ItemState};

use crate::rig::*;

/// The waits of the scaled policy, in milliseconds.
const WAITS: [u64; 3] = [100, 300, 600];

fn scaled() -> ObservePolicy {
    ObservePolicy {
        waits: WAITS.map(Duration::from_millis),
    }
}

fn opts_scaled(chunk: u32) -> ApplyOptions {
    let mut o = apply_opts();
    o.move_chunk = chunk;
    o.observe = scaled();
    o
}

/// Every UID named in a `UID MOVE`, with repeats.
fn named(env: &Env) -> Vec<u32> {
    env.fake
        .move_records()
        .into_iter()
        .flat_map(|r| r.uids)
        .collect()
}

fn assert_each_uid_named_once(env: &Env, what: &str) {
    let all = named(env);
    let set: BTreeSet<u32> = all.iter().copied().collect();
    assert_eq!(
        all.len(),
        set.len(),
        "{what}: a UID was named in two MOVEs: {all:?}"
    );
}

/// The rows of the live database that Gmail still shows in All Mail must all still be there: a local row is removed only
/// for a message that left All Mail (checked on the fake's real mailbox).
fn assert_no_row_removed_for_a_message_still_in_all_mail(env: &Env, confirmed: &[u32]) {
    let in_trash: BTreeSet<u32> = moved_uids(env);
    let still_there: Vec<u32> = confirmed
        .iter()
        .copied()
        .filter(|u| !in_trash.contains(u))
        .collect();
    let rows = local_uids(env);
    for uid in still_there {
        assert!(
            rows.contains(&uid),
            "the row of UID {uid} (still in All Mail) was removed locally"
        );
    }
}

fn local_uids(env: &Env) -> BTreeSet<u32> {
    let db = rusqlite::Connection::open(&env.db).expect("open");
    let mut stmt = db.prepare("SELECT uid FROM messages").expect("prepare");
    stmt.query_map([], |r| r.get::<_, u32>(0))
        .expect("query")
        .map(|r| r.expect("row"))
        .collect()
}

async fn sync(env: &Env) -> u64 {
    let mut o = opts();
    o.mode = RunMode::SyncOnly;
    let report = scan(env, o).await.expect("the sync");
    report.status.sync.as_ref().map_or(0, |s| s.removed)
}

/// Runs the move once under a view fault and waits for the end.
async fn run(env: &Env, batch: i64, code: &str, o: ApplyOptions) -> whosmailing_engine::ScanReport {
    apply(env, batch, Some(code), o).await.expect("a clean end")
}

/// One line about a run: its summary or its error.
fn brief(r: &Result<whosmailing_engine::ScanReport, whosmailing_engine::EngineError>) -> String {
    match r {
        Ok(report) => format!("{:?}", summary(report)),
        Err(e) => format!("error {e:?}"),
    }
}

/// Reruns the same command until the batch is `Done` (at most `max` times); a `Done` batch is not run again.
async fn converge(env: &Env, p: &whosmailing_bridge::TrashPlan, what: &str) {
    for _ in 0..4 {
        if store(env).trash_move_batch_state(p.batch_id).unwrap() == BatchState::Done {
            return;
        }
        match apply(env, p.batch_id, Some(&p.confirm_code), opts_scaled(SLICE)).await {
            Ok(report) => {
                let s = summary(&report);
                assert!(s.gone == 0 && s.protected == 0, "{what}: {s:?}");
            }
            Err(e) => panic!("{what}: a rerun on a clean server failed: {e:?}"),
        }
        assert_each_uid_named_once(env, what);
    }
    assert_eq!(
        store(env).trash_move_batch_state(p.batch_id).unwrap(),
        BatchState::Done,
        "{what}: no convergence"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// 2. view faults
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_delay_of_any_size_inside_the_window_is_seen_and_never_costs_a_second_move() {
    // 0 = the default view; 50 ms ~ 0.5 s (round 2); 300 ms ~ 3 s (round 3); 900 ms ~ 9 s (round 4, the last).
    for (i, delay) in [0u64, 50, 300, 900].into_iter().enumerate() {
        let env = base(900, 1200, 200 + i as u64).await;
        let p = plan_ok(&env).await;
        let confirmed = uids_of(&items(&env, p.batch_id));
        let before = snapshot(&env);
        if delay > 0 {
            env.fake.set_faults(vec![Fault::ViewDelay(delay)]);
        }
        let report = run(&env, p.batch_id, &p.confirm_code, opts_scaled(SLICE)).await;
        let s = summary(&report);
        assert_eq!(
            (s.moved, s.failed, s.gone, s.protected),
            (p.count, 0, 0, 0),
            "delay {delay}: {s:?}"
        );
        assert_eq!(s.state, TrashSummaryState::Done, "delay {delay}");
        assert_each_uid_named_once(&env, &format!("delay {delay}"));
        assert_eq!(db_rows(&env), 900 - u64::from(p.count), "delay {delay}");
        env.fake.set_faults(Vec::new());
        finish(env, &before, &confirmed).await;
    }
}

#[tokio::test]
async fn a_delay_past_the_last_round_fails_one_slice_stops_the_run_and_the_rerun_finishes_the_rest()
{
    for (i, delay) in [5_000u64, 60_000].into_iter().enumerate() {
        let env = base(900, 1200, 210 + i as u64).await;
        let p = plan_ok(&env).await;
        let confirmed = uids_of(&items(&env, p.batch_id));
        let before = snapshot(&env);
        env.fake.set_faults(vec![Fault::ViewDelay(delay)]);
        let report = run(&env, p.batch_id, &p.confirm_code, opts_scaled(SLICE)).await;
        let s = summary(&report);
        assert_eq!((s.moved, s.failed), (0, SLICE), "delay {delay}: {s:?}");
        assert_eq!(s.state, TrashSummaryState::Aborted);
        assert_eq!(report.status.phase, ScanPhase::Done);
        // "several slices": the first slice was sent, the others never were.
        assert_eq!(
            env.fake.move_records().len(),
            1,
            "the run stops after the slice still shown"
        );
        assert_eq!(
            in_state(&env, p.batch_id, ItemState::Queued).len() as u32,
            p.count - SLICE,
            "the later slices stay queued, not sending"
        );
        assert_eq!(in_state(&env, p.batch_id, ItemState::Sending).len(), 0);
        assert_eq!(
            db_rows(&env),
            900,
            "nothing was observed moved: no local row is removed"
        );
        // The view catches up; the rerun finishes the rest.
        env.fake.set_faults(Vec::new());
        let report = run(&env, p.batch_id, &p.confirm_code, opts_scaled(SLICE)).await;
        let s = summary(&report);
        assert_eq!(
            (s.moved, s.failed, s.gone),
            (p.count, 0, 0),
            "rerun after {delay}: {s:?}"
        );
        assert_eq!(s.state, TrashSummaryState::Done);
        assert_each_uid_named_once(&env, &format!("rerun after {delay}"));
        assert_eq!(db_rows(&env), 900 - u64::from(p.count));
        finish(env, &before, &confirmed).await;
    }
}

#[tokio::test]
async fn a_rerun_while_the_view_is_still_stale_does_not_lose_or_duplicate_anything() {
    // The user reruns at once: the delay has not elapsed, so the first observation of the rerun still sees the slice.
    let env = base(900, 1200, 220).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    env.fake.set_faults(vec![Fault::ViewDelay(2_500)]);
    let first = run(&env, p.batch_id, &p.confirm_code, opts_scaled(SLICE)).await;
    assert_eq!(summary(&first).failed, SLICE);
    // At once again, still stale.
    let again = run(&env, p.batch_id, &p.confirm_code, opts_scaled(SLICE)).await;
    let s = summary(&again);
    assert!(
        s.moved + s.failed + s.gone + s.protected <= p.count,
        "{s:?}"
    );
    env.fake.set_faults(Vec::new());
    // Until it converges: the view is current now.
    let end = run(&env, p.batch_id, &p.confirm_code, opts_scaled(SLICE)).await;
    let s = summary(&end);
    assert_eq!((s.failed, s.gone), (0, 0), "{s:?}");
    assert_eq!(s.state, TrashSummaryState::Done);
    assert_eq!(moved_uids(&env).len() as u32, p.count);
    assert_eq!(db_rows(&env), 900 - u64::from(p.count));
    assert_no_row_removed_for_a_message_still_in_all_mail(&env, &confirmed);
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_half_visible_slice_moves_the_half_that_left_and_requeues_the_half_that_did_not() {
    // MovePartial(5): Gmail moves five of the slice and answers OK for all; ViewDelay hides the five for a while.
    let env = base(900, 1200, 230).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    env.fake
        .set_faults(vec![Fault::MovePartial(5), Fault::ViewDelay(300)]);
    let report = run(&env, p.batch_id, &p.confirm_code, opts_scaled(500)).await;
    let s = summary(&report);
    assert_eq!((s.moved, s.failed), (5, p.count - 5), "{s:?}");
    assert_eq!(s.state, TrashSummaryState::Aborted);
    assert_eq!(
        db_rows(&env),
        900 - 5,
        "only the five that left lose their row"
    );
    let first = moved_uids(&env);
    assert_eq!(first.len(), 5);
    env.fake.set_faults(Vec::new());
    let report = run(&env, p.batch_id, &p.confirm_code, opts_scaled(500)).await;
    let s = summary(&report);
    assert_eq!((s.moved, s.failed), (p.count, 0), "{s:?}");
    let second: Vec<u32> = named(&env)[named(&env).len() - (p.count as usize - 5)..].to_vec();
    assert!(
        second.iter().all(|u| !first.contains(u)),
        "the five that left were named again"
    );
    assert_eq!(db_rows(&env), 900 - u64::from(p.count));
    finish(env, &before, &confirmed).await;
}

/// A confirmer the test opens by hand.
struct Gate {
    asked: AtomicU32,
    yes: AtomicBool,
}

impl Gate {
    fn new() -> Arc<Gate> {
        Arc::new(Gate {
            asked: AtomicU32::new(0),
            yes: AtomicBool::new(false),
        })
    }
}

impl MoveConfirmer for Gate {
    fn confirm(
        &self,
        _facts: ConfirmFacts,
    ) -> Pin<Box<dyn Future<Output = ConfirmAnswer> + Send + '_>> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            loop {
                if self.yes.load(Ordering::SeqCst) {
                    return ConfirmAnswer::Confirmed;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
    }
}

#[tokio::test]
async fn a_star_a_draft_and_a_deletion_made_while_the_window_is_open_are_seen_even_with_a_stale_idle_view()
 {
    for fault in [Fault::ViewNewConnectionOnly, Fault::ViewDelay(300)] {
        let env = base(900, 1200, 240).await;
        let p = plan_ok(&env).await;
        let all = uids_of(&items(&env, p.batch_id));
        assert!(all.len() >= 6);
        let (star, draft, gone) = (all[1], all[all.len() / 2], all[all.len() - 2]);
        let before = snapshot(&env);
        env.fake.set_faults(vec![fault.clone()]);
        let gate = Gate::new();
        let h = start_with(
            &env,
            p.batch_id,
            Some(&p.confirm_code),
            opts_scaled(SLICE),
            gate.clone(),
        )
        .await
        .expect("start");
        for _ in 0..2000 {
            if gate.asked.load(Ordering::SeqCst) > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(gate.asked.load(Ordering::SeqCst), 1, "the window opened");
        assert!(
            env.fake.move_records().is_empty(),
            "nothing moves while the window is open"
        );
        env.fake
            .mutate(
                EMAIL,
                FAKE_ALL_MAIL,
                &[
                    Mutation::SetFlagged(star, true),
                    Mutation::SetDraft(draft, true),
                    Mutation::Delete(gone),
                ],
            )
            .expect("mutate");
        gate.yes.store(true, Ordering::SeqCst);
        let report = h.wait().await.expect("end");
        let s = summary(&report);
        let tag = format!("{fault:?}");
        assert_eq!((s.protected, s.gone), (2, 1), "{tag}: {s:?}");
        assert_eq!(s.moved, p.count - 3, "{tag}: {s:?}");
        let moved = moved_uids(&env);
        for uid in [star, draft, gone] {
            assert!(
                !moved.contains(&uid),
                "{tag}: {uid} moved although it changed"
            );
        }
        assert_each_uid_named_once(&env, &tag);
        // The starred and the drafted message are still in All Mail and still have their rows.
        let rows = local_uids(&env);
        assert!(
            rows.contains(&star) && rows.contains(&draft),
            "{tag}: a protected row was removed"
        );
        env.fake.set_faults(Vec::new());
        let allowed: Vec<u32> = moved.into_iter().collect();
        env.fake
            .assert_trash_moves_only(&whosmailing_fake_imap::TrashAllowed::new(allowed.clone()));
        env.fake
            .assert_conservation_allowing(&before, &allowed, &[gone]);
        env.fake
            .assert_no_other_write_allowing(&before, &[star, draft, gone]);
        env.fake.assert_no_password_login();
        env.fake.shutdown().await;
    }
}

#[tokio::test]
async fn a_star_added_after_the_move_was_sent_changes_nothing_that_already_left() {
    // The message is starred right after the first verification (ExternalStarAfterVerify): S2 protects it. A message that
    // was verified twice and moved is never "un-moved" by a later star: the star lands on the copy in All Mail only if it
    // is still there.
    let env = base(900, 1200, 241).await;
    let p = plan_ok(&env).await;
    let all = uids_of(&items(&env, p.batch_id));
    let starred = all[all.len() / 3];
    let before = snapshot(&env);
    env.fake.set_faults(vec![
        Fault::ExternalStarAfterVerify(starred),
        Fault::ViewNewConnectionOnly,
    ]);
    let report = run(&env, p.batch_id, &p.confirm_code, opts_scaled(SLICE)).await;
    let s = summary(&report);
    assert_eq!(
        (s.moved, s.protected, s.failed),
        (p.count - 1, 1, 0),
        "{s:?}"
    );
    assert!(!moved_uids(&env).contains(&starred));
    assert!(local_uids(&env).contains(&starred));
    env.fake.set_faults(Vec::new());
    let moved: Vec<u32> = moved_uids(&env).into_iter().collect();
    finish_touching(env, &before, &moved, &[starred]).await;
}

// ---------------------------------------------------------------------------------------------------------------
// 2. cancel in each round, drops, throttling
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_cancel_in_each_wait_of_the_observation_stops_promptly_and_the_rerun_finishes_with_one_move_per_uid()
 {
    // Waits of 1 s, 1 s and 20 s; the cancel comes 300, 1,500 and 2,700 ms after the MOVE: in the first, second and
    // third wait (on a loaded machine a cancel may land one wait later, which proves the same thing). The bound is
    // a fraction of the 20 s wait: an observation that waited for the remaining waits, or opened the next
    // connection (a view that answers after 60 s), would take 18 s or more, far over it, whatever the load.
    for (i, after_ms) in [300u64, 1500, 2700].into_iter().enumerate() {
        let env = base(900, 1200, 250 + i as u64).await;
        let p = plan_ok(&env).await;
        let confirmed = uids_of(&items(&env, p.batch_id));
        let before = snapshot(&env);
        env.fake.set_faults(vec![Fault::ViewDelay(60_000)]);
        let mut o = opts_scaled(SLICE);
        o.observe = ObservePolicy {
            waits: [
                Duration::from_millis(1000),
                Duration::from_millis(1000),
                Duration::from_millis(20_000),
            ],
        };
        let h = start(&env, p.batch_id, Some(&p.confirm_code), o)
            .await
            .expect("start");
        for _ in 0..4000 {
            if !env.fake.move_records().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(env.fake.move_records().len(), 1);
        tokio::time::sleep(Duration::from_millis(after_ms)).await;
        let t = std::time::Instant::now();
        h.cancel();
        let report = tokio::time::timeout(Duration::from_secs(60), h.wait())
            .await
            .expect("the cancel ends the wait promptly")
            .expect("a clean stop");
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "the cancel waited for a wait or a connection: {:?}",
            t.elapsed()
        );
        assert_eq!(
            report.status.phase,
            ScanPhase::Stopped,
            "cancel at {after_ms}"
        );
        assert_eq!(report.status.stop_reason, Some(ScanStopReason::Cancelled));
        assert_eq!(
            env.fake.move_records().len(),
            1,
            "no second MOVE after a cancel"
        );
        assert_eq!(
            in_state(&env, p.batch_id, ItemState::Sending).len() as u32,
            SLICE
        );
        assert_eq!(
            store(&env).trash_move_batch_state(p.batch_id).unwrap(),
            BatchState::Aborted
        );
        env.fake.set_faults(Vec::new());
        let report = run(&env, p.batch_id, &p.confirm_code, opts_scaled(SLICE)).await;
        let s = summary(&report);
        assert_eq!(
            (s.moved, s.failed),
            (p.count, 0),
            "cancel at {after_ms}: {s:?}"
        );
        assert_each_uid_named_once(&env, &format!("cancel at {after_ms}"));
        finish(env, &before, &confirmed).await;
    }
}

#[tokio::test]
async fn a_bye_on_a_renewal_connection_never_repeats_a_move_and_the_rerun_converges() {
    for (i, bye_after_ms) in [30u64, 150, 450].into_iter().enumerate() {
        let env = base(900, 1200, 260 + i as u64).await;
        let p = plan_ok(&env).await;
        let confirmed = uids_of(&items(&env, p.batch_id));
        let before = snapshot(&env);
        env.fake.set_faults(vec![Fault::ViewDelay(700)]);
        let h = start(&env, p.batch_id, Some(&p.confirm_code), opts_scaled(500))
            .await
            .expect("start");
        for _ in 0..1000 {
            if !env.fake.move_records().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(bye_after_ms)).await;
        // The next command of whatever connection is answered with BYE: a renewal connection's EXAMINE or fetch.
        env.fake.set_faults(vec![Fault::ViewDelay(700), Fault::Bye]);
        let first = tokio::time::timeout(Duration::from_secs(20), h.wait())
            .await
            .expect("the run ends");
        assert_each_uid_named_once(&env, &format!("bye at {bye_after_ms}"));
        env.fake.set_faults(Vec::new());
        // Whatever the first run ended with (a clean stop or an error), the rerun converges.
        eprintln!("Bye at {bye_after_ms}: first run {}", brief(&first));
        tokio::time::sleep(Duration::from_millis(800)).await;
        converge(&env, &p, &format!("bye at {bye_after_ms}")).await;
        assert_eq!(moved_uids(&env).len() as u32, p.count);
        assert_eq!(db_rows(&env), 900 - u64::from(p.count));
        assert_no_row_removed_for_a_message_still_in_all_mail(&env, &confirmed);
        finish(env, &before, &confirmed).await;
    }
}

#[tokio::test]
async fn a_dropped_connection_at_any_command_number_never_names_a_uid_twice_in_one_run_and_the_reruns_converge()
 {
    for n in 3u32..=16 {
        let env = base(600, 900, 270 + u64::from(n)).await;
        let p = plan_ok(&env).await;
        let confirmed = uids_of(&items(&env, p.batch_id));
        let before = snapshot(&env);
        env.fake
            .set_faults(vec![Fault::DropAfter(n), Fault::ViewNewConnectionOnly]);
        let mut o = opts_scaled(SLICE);
        o.connections_reconnects = 3;
        let first = tokio::time::timeout(
            Duration::from_secs(60),
            apply(&env, p.batch_id, Some(&p.confirm_code), o),
        )
        .await
        .unwrap_or_else(|_| panic!("DropAfter({n}): the run hangs"));
        assert_each_uid_named_once(&env, &format!("DropAfter({n}) first run"));
        eprintln!("DropAfter({n}): first run {}", brief(&first));
        env.fake.set_faults(Vec::new());
        converge(&env, &p, &format!("DropAfter({n})")).await;
        assert_eq!(moved_uids(&env).len() as u32, p.count, "DropAfter({n})");
        assert_eq!(db_rows(&env), 600 - u64::from(p.count), "DropAfter({n})");
        finish(env, &before, &confirmed).await;
    }
}

#[tokio::test]
async fn throttled_answers_during_the_observation_never_repeat_a_move() {
    for after in [2u32, 3, 4, 6] {
        let env = base(900, 1200, 280 + u64::from(after)).await;
        let p = plan_ok(&env).await;
        let confirmed = uids_of(&items(&env, p.batch_id));
        let before = snapshot(&env);
        // The fetches counted from now: two verifications (S1, S2) first, then the observation rounds.
        env.fake.set_faults(vec![
            Fault::Throttled {
                after_fetches: after,
                count: 3,
            },
            Fault::ViewNewConnectionOnly,
        ]);
        let first = tokio::time::timeout(
            Duration::from_secs(60),
            apply(&env, p.batch_id, Some(&p.confirm_code), opts_scaled(SLICE)),
        )
        .await
        .unwrap_or_else(|_| panic!("Throttled after {after}: the run hangs"));
        assert_each_uid_named_once(&env, &format!("throttled after {after}"));
        eprintln!("Throttled after {after}: first run {}", brief(&first));
        if let Ok(report) = &first {
            let s = summary(report);
            assert!(s.moved + s.failed <= p.count, "{s:?}");
        }
        env.fake.set_faults(Vec::new());
        converge(&env, &p, &format!("throttled after {after}")).await;
        assert_eq!(moved_uids(&env).len() as u32, p.count);
        finish(env, &before, &confirmed).await;
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 1. the 0.9.0 case
// ---------------------------------------------------------------------------------------------------------------

/// The 0.9.0 outcome on this build: one slice sent, every item `Failed`, the batch `Aborted`, the rows still local, and
/// all of it in the Trash.
async fn the_0_9_0_outcome(
    env: &Env,
) -> (
    whosmailing_bridge::TrashPlan,
    Vec<u32>,
    whosmailing_fake_imap::Snapshot,
) {
    let p = plan_ok(env).await;
    let confirmed = uids_of(&items(env, p.batch_id));
    let before = snapshot(env);
    env.fake.set_faults(vec![Fault::ViewDelay(60_000)]);
    let report = run(env, p.batch_id, &p.confirm_code, opts_scaled(500)).await;
    let s = summary(&report);
    assert_eq!((s.moved, s.failed), (0, p.count), "{s:?}");
    assert_eq!(s.state, TrashSummaryState::Aborted);
    assert_eq!(
        in_state(env, p.batch_id, ItemState::Failed).len() as u32,
        p.count
    );
    assert_eq!(
        env.fake.trash_messages(EMAIL).len() as u32,
        p.count,
        "Gmail did move them all"
    );
    env.fake.set_faults(Vec::new());
    (p, confirmed, before)
}

#[tokio::test]
async fn story_a_rerun_directly_moves_every_failed_item_without_sending_anything() {
    let env = base(900, 1200, 300).await;
    let (p, confirmed, before) = the_0_9_0_outcome(&env).await;
    let (moves, selects) = (
        env.fake.move_records().len(),
        env.fake.select_records().len(),
    );
    let report = run(&env, p.batch_id, &p.confirm_code, opts_scaled(500)).await;
    let s = summary(&report);
    assert_eq!(
        (s.moved, s.failed, s.gone, s.protected),
        (p.count, 0, 0, 0),
        "{s:?}"
    );
    assert_eq!(s.state, TrashSummaryState::Done);
    assert_eq!(env.fake.move_records().len(), moves, "no MOVE in the rerun");
    assert_eq!(
        env.fake.select_records().len(),
        selects,
        "no SELECT in the rerun"
    );
    assert_eq!(db_rows(&env), 900 - u64::from(p.count));
    assert_eq!(
        sync(&env).await,
        0,
        "the database already agrees with Gmail"
    );
    assert_eq!(
        store(&env).trash_move_batch_state(p.batch_id).unwrap(),
        BatchState::Done
    );
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn story_b_a_sync_first_then_a_rerun_counts_them_moved_not_gone() {
    let env = base(900, 1200, 301).await;
    let (p, confirmed, before) = the_0_9_0_outcome(&env).await;
    assert_eq!(
        sync(&env).await,
        u64::from(p.count),
        "the sync sees them leave All Mail"
    );
    assert_eq!(db_rows(&env), 900 - u64::from(p.count));
    // The batch is still Aborted with Failed items whose rows are gone.
    assert_eq!(
        in_state(&env, p.batch_id, ItemState::Failed).len() as u32,
        p.count
    );
    let report = run(&env, p.batch_id, &p.confirm_code, opts_scaled(500)).await;
    let s = summary(&report);
    assert_eq!(
        (s.moved, s.failed, s.gone, s.protected),
        (p.count, 0, 0, 0),
        "{s:?}"
    );
    assert_eq!(s.state, TrashSummaryState::Done);
    assert_eq!(
        db_rows(&env),
        900 - u64::from(p.count),
        "no row removed twice, none re-added"
    );
    assert_eq!(sync(&env).await, 0);
    // The batch list and the account counts agree.
    let c = counts(&env, p.batch_id);
    assert_eq!(c.moved.count, p.count);
    assert_eq!(c.failed.count, 0);
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn story_c_the_dry_run_of_that_batch_reports_nothing_to_verify_and_nothing_gone() {
    // What the UI gets when the user resumes the batch from the list: a dry run first.
    let env = base(900, 1200, 302).await;
    let (p, confirmed, before) = the_0_9_0_outcome(&env).await;
    let report = apply(&env, p.batch_id, None, opts_scaled(500))
        .await
        .expect("dry run");
    let v = verify_report(&report);
    assert_eq!((v.verified, v.gone, v.protected), (0, 0, 0), "{v:?}");
    // The dry run writes nothing: the items are still Failed, the batch Aborted, the rows local.
    assert_eq!(
        in_state(&env, p.batch_id, ItemState::Failed).len() as u32,
        p.count
    );
    assert_eq!(db_rows(&env), 900);
    // The run status of the dry run (what the page shows) says how many items the batch still holds.
    let run_status = report.status.trash.as_ref().expect("a trash status");
    eprintln!("dry run status of the 0.9.0 batch: {run_status:?}");
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_dry_run_on_a_failed_batch_is_repeatable_and_writes_nothing() {
    let env = base(900, 1200, 303).await;
    let (p, _confirmed, _before) = the_0_9_0_outcome(&env).await;
    let moves = env.fake.move_records().len();
    for _ in 0..3 {
        let report = apply(&env, p.batch_id, None, opts_scaled(500))
            .await
            .expect("dry run");
        let v = verify_report(&report);
        assert_eq!((v.verified, v.gone), (0, 0));
        assert_eq!(env.fake.move_records().len(), moves);
        assert_eq!(db_rows(&env), 900);
    }
    assert!(env.fake.select_records().len() <= 1);
    env.fake.shutdown().await;
}

// ---------------------------------------------------------------------------------------------------------------
// 2. after the fix of QA-OBS-1: the update of a batch whose `Failed` items are NOT where the page assumes
// ---------------------------------------------------------------------------------------------------------------

/// Every item of the batch `Failed`, the batch `Aborted`, and the messages still in All Mail: a move that Gmail refused
/// (or a message restored from the Trash before the user came back).
fn fail_every_item_in_place(env: &Env, batch: i64) -> Vec<u32> {
    let mut st = whosmailing_store::Store::open_existing(&env.db).expect("open");
    let keys: Vec<(u16, u32)> = st
        .trash_move_items(batch)
        .expect("items")
        .iter()
        .map(|(i, _)| (i.mailbox, i.uid))
        .collect();
    st.set_trash_move_batch_state(batch, BatchState::Confirmed)
        .expect("confirmed");
    st.set_trash_move_batch_state(batch, BatchState::Running)
        .expect("running");
    st.trash_move_set_classes(batch, &keys, ItemState::Failed)
        .expect("failed");
    st.set_trash_move_batch_state(batch, BatchState::Aborted)
        .expect("aborted");
    keys.iter().map(|k| k.1).collect()
}

#[tokio::test]
async fn failed_items_still_in_all_mail_are_verified_and_asked_for_by_the_update_run_never_moved_silently()
 {
    let env = base(900, 1200, 320).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    fail_every_item_in_place(&env, p.batch_id);

    // The dry run of the page (since 3beb081) tells these items from the 0.9.0 ones: Gmail still shows them, so they
    // are checked and verified, not "sent earlier".
    let report = apply(&env, p.batch_id, None, opts_scaled(500))
        .await
        .expect("dry run");
    let v = verify_report(&report);
    assert_eq!(
        (v.checked, v.verified, v.gone, v.protected),
        (p.count, p.count, 0, 0),
        "{v:?}"
    );
    assert!(env.fake.move_records().is_empty());

    // The "update" the page then offers: a real run with the confirm code. The messages are still in All Mail, so the
    // run must verify them and ask the confirmer; nothing may move before the answer.
    let gate = Gate::new();
    let h = start_with(
        &env,
        p.batch_id,
        Some(&p.confirm_code),
        opts_scaled(SLICE),
        gate.clone(),
    )
    .await
    .expect("start");
    for _ in 0..2000 {
        if gate.asked.load(Ordering::SeqCst) > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(
        gate.asked.load(Ordering::SeqCst),
        1,
        "the confirmer is asked: these messages are still in All Mail"
    );
    assert!(
        env.fake.move_records().is_empty(),
        "no UID MOVE before the answer"
    );
    gate.yes.store(true, Ordering::SeqCst);
    let report = h.wait().await.expect("end");
    let s = summary(&report);
    assert_eq!((s.moved, s.failed), (p.count, 0), "{s:?}");
    assert_each_uid_named_once(&env, "update run");
    env.fake.set_faults(Vec::new());
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_declined_update_of_failed_items_still_in_all_mail_moves_nothing_and_keeps_every_row() {
    let env = base(900, 1200, 321).await;
    let p = plan_ok(&env).await;
    fail_every_item_in_place(&env, p.batch_id);
    let h = start_with(
        &env,
        p.batch_id,
        Some(&p.confirm_code),
        opts_scaled(SLICE),
        Arc::new(DecliningGate),
    )
    .await
    .expect("start");
    let _ = h.wait().await;
    assert!(env.fake.move_records().is_empty(), "declined: no MOVE");
    assert_eq!(db_rows(&env), 900, "declined: no row removed");
    assert!(env.fake.trash_messages(EMAIL).is_empty());
    env.fake.shutdown().await;
}

struct DecliningGate;

impl MoveConfirmer for DecliningGate {
    fn confirm(
        &self,
        _facts: ConfirmFacts,
    ) -> Pin<Box<dyn Future<Output = ConfirmAnswer> + Send + '_>> {
        Box::pin(async { ConfirmAnswer::Declined })
    }
}
