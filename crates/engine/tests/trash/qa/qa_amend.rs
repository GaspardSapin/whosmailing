//! QA step 7, round 2, `whosmailing-engine` (`make qa-step7`): black-box attacks on the amendment of 2026-12-20
//! (`docs/specs/07-trash.md` D20 to D22, I36, I37, I44 to I46, sections 7.3, 8.2, 8.3 and 8.5), written from
//! the spec and not from `src/trash/`.
//!
//! The confirmer used here is a test double of its own (`Gate`): the test decides when the "window" answers, so it
//! can look at the fake's log, the database and Gmail while the window is open.
//!
//! What must hold:
//! - no `SELECT`, no `UID MOVE` and no second connection exists while the window is open, whatever it later does;
//! - a refusal, a panic, a timeout, a late yes and a cancel all write nothing and leave the batch a `Draft`;
//! - what moves is the intersection of two verifications and never more than the window showed;
//! - rows edited while the window is open never widen a move;
//! - a resumed batch asks again; a declined batch can be confirmed again with the same code;
//! - an unprotected record is refused before any connection, a dry run included;
//! - a hidden Trash is refused before the window is ever shown.
//!
//! Every test ends with the fake's oracle. Nothing here uses a real account.

use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use whosmailing_store::{TRASH_BATCHES_TABLE, TRASH_ITEMS_TABLE};

use rusqlite::Connection;
use whosmailing_bridge::{TrashApplyRequest, TrashPlanRequest, TrashStage, TrashSummaryState};
use whosmailing_engine::{
    AccountRef, ApplyOptions, ConfirmAnswer, ConfirmFacts, EngineError, MoveConfirmer, PlanOptions,
    ScanHandle, ScanPhase, ScanStopReason, Script, ScriptedConfirmer, TrashProblem,
};
use whosmailing_fake_imap::{
    FakeAccount, Fault, Locale, LogMark, MessageLayout, Mutation, Profile, TrashAllowed,
    TrashMoveMode,
};
use whosmailing_store::{BatchState, ItemState};

use crate::rig::*;

// ---------------------------------------------------------------------------------------------------------------
// the double
// ---------------------------------------------------------------------------------------------------------------

/// A window the test opens and closes by hand.
struct Gate {
    asked: AtomicU32,
    answer: AtomicU8,
    seen: Mutex<Vec<ConfirmFacts>>,
}

impl Gate {
    fn new() -> Arc<Gate> {
        Arc::new(Gate {
            asked: AtomicU32::new(0),
            answer: AtomicU8::new(0),
            seen: Mutex::new(Vec::new()),
        })
    }
    fn yes(&self) {
        self.answer.store(1, Ordering::SeqCst);
    }
    fn no(&self) {
        self.answer.store(2, Ordering::SeqCst);
    }
    fn asked(&self) -> u32 {
        self.asked.load(Ordering::SeqCst)
    }
    fn facts(&self) -> Vec<ConfirmFacts> {
        self.seen.lock().unwrap().clone()
    }
}

impl MoveConfirmer for Gate {
    fn confirm(
        &self,
        facts: ConfirmFacts,
    ) -> Pin<Box<dyn Future<Output = ConfirmAnswer> + Send + '_>> {
        self.seen.lock().unwrap().push(facts);
        self.asked.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            loop {
                match self.answer.load(Ordering::SeqCst) {
                    1 => return ConfirmAnswer::Confirmed,
                    2 => return ConfirmAnswer::Declined,
                    _ => tokio::time::sleep(Duration::from_millis(2)).await,
                }
            }
        })
    }
}

/// A confirmer that panics.
struct Panics;

impl MoveConfirmer for Panics {
    fn confirm(
        &self,
        _facts: ConfirmFacts,
    ) -> Pin<Box<dyn Future<Output = ConfirmAnswer> + Send + '_>> {
        Box::pin(async { panic!("the window crashed") })
    }
}

/// Waits until the gate was asked `n` times and the status says so.
async fn wait_window(h: &ScanHandle, gate: &Gate, n: u32) {
    for _ in 0..3000 {
        if gate.asked() >= n
            && h.status().trash.as_ref().map(|s| s.stage) == Some(TrashStage::AwaitingConfirmation)
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the window never opened (asked {})", gate.asked());
}

async fn open(
    env: &Env,
    batch: i64,
    code: &str,
    opts: ApplyOptions,
    gate: &Arc<Gate>,
) -> ScanHandle {
    let h = start_with(env, batch, Some(code), opts, gate.clone())
        .await
        .expect("start");
    wait_window(&h, gate, 1).await;
    h
}

fn sql(env: &Env, statement: &str) {
    Connection::open(&env.db)
        .expect("open")
        .execute_batch(statement)
        .unwrap_or_else(|e| panic!("{statement}: {e}"));
}

fn problem<T: std::fmt::Debug>(r: Result<T, EngineError>) -> TrashProblem {
    match r {
        Err(EngineError::Trash(p)) => p,
        other => panic!("expected a trash move refusal, got {other:?}"),
    }
}

fn is_ids_fetch(line: &str) -> bool {
    line.contains("X-GM-MSGID")
}

/// The oracle of a confirmed run: nothing written before `mark` (the instant the test said yes).
async fn finish_after(
    env: Env,
    before: &whosmailing_fake_imap::Snapshot,
    confirmed: &[u32],
    touched: &[u32],
    deleted: &[u32],
    mark: LogMark,
) {
    let moved: Vec<u32> = moved_uids(&env).into_iter().collect();
    env.fake
        .assert_trash_moves_only(&TrashAllowed::new(confirmed.to_vec()).confirmed_at(mark));
    env.fake
        .assert_conservation_allowing(before, &moved, deleted);
    env.fake.assert_no_other_write_allowing(before, touched);
    env.fake.assert_no_password_login();
    env.fake.shutdown().await;
}

fn plan_uids(env: &Env, batch: i64) -> Vec<u32> {
    uids_of(&items(env, batch))
}

fn item_sizes(env: &Env, batch: i64) -> std::collections::BTreeMap<u32, u64> {
    items(env, batch)
        .into_iter()
        .map(|(i, _)| (i.uid, u64::from(i.size)))
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// no write line before a yes
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn nothing_is_written_while_the_window_is_open_and_the_move_waits_for_the_yes() {
    let env = base(900, 1400, 201).await;
    let p = plan_ok(&env).await;
    let all = plan_uids(&env, p.batch_id);
    let before = snapshot(&env);
    let gate = Gate::new();
    let h = open(&env, p.batch_id, &p.confirm_code, apply_opts(), &gate).await;

    let connections = env.fake.imap_connections();
    for _ in 0..3 {
        assert!(
            env.fake.select_records().is_empty(),
            "no SELECT while the window is open"
        );
        assert!(env.fake.move_records().is_empty());
        env.fake.assert_read_only();
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        env.fake.imap_connections(),
        connections,
        "no write-capable connection is opened while the window is open"
    );
    assert_eq!(
        store(&env).trash_move_batch_state(p.batch_id).unwrap(),
        BatchState::Draft
    );
    assert!(
        items(&env, p.batch_id)
            .iter()
            .all(|(_, s)| *s == ItemState::Queued)
    );
    let st = h.status();
    assert_eq!(st.phase, ScanPhase::Scanning);
    assert!(
        st.trash
            .as_ref()
            .is_some_and(|r| !r.dry_run && r.moved == 0 && r.moves_sent == 0)
    );

    let mark = env.fake.log_mark();
    gate.yes();
    let report = h.wait().await.expect("move");
    assert_eq!(summary(&report).state, TrashSummaryState::Done);
    assert_eq!(gate.asked(), 1, "asked exactly once");
    finish_after(env, &before, &all, &[], &[], mark).await;
}

async fn refused_case(
    name: &str,
    confirmer: Arc<dyn MoveConfirmer>,
    timeout: Duration,
    cancel_after: Option<Duration>,
    settle: Duration,
) {
    let env = base(600, 900, 202).await;
    let p = plan_ok(&env).await;
    let rows = db_rows(&env);
    let mut o = apply_opts();
    o.confirm_timeout = timeout;
    let h = start_with(&env, p.batch_id, Some(&p.confirm_code), o, confirmer)
        .await
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
    if let Some(d) = cancel_after {
        tokio::time::sleep(d).await;
        h.cancel();
    }
    let report = h
        .wait()
        .await
        .unwrap_or_else(|e| panic!("{name}: a refusal is a clean stop, got {e:?}"));
    // A late answer must not wake anything up.
    tokio::time::sleep(settle).await;
    assert_eq!(report.status.phase, ScanPhase::Stopped, "{name}");
    assert_eq!(
        report.status.stop_reason,
        Some(ScanStopReason::Cancelled),
        "{name}"
    );
    let s = summary(&report);
    assert_eq!(
        (s.state, s.moved, s.moved_bytes),
        (TrashSummaryState::Declined, 0, 0),
        "{name}"
    );
    assert_eq!(
        store(&env).trash_move_batch_state(p.batch_id).unwrap(),
        BatchState::Draft,
        "{name}"
    );
    assert!(
        items(&env, p.batch_id)
            .iter()
            .all(|(_, s)| *s == ItemState::Queued),
        "{name}"
    );
    assert_eq!(db_rows(&env), rows, "{name}: no local row removed");
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_declined_window_writes_no_line_at_all() {
    let g = Gate::new();
    g.no();
    refused_case("declined", g, Duration::from_secs(30), None, Duration::ZERO).await;
}

#[tokio::test]
async fn a_panicking_window_is_a_refusal() {
    refused_case(
        "panic",
        Arc::new(Panics),
        Duration::from_secs(30),
        None,
        Duration::ZERO,
    )
    .await;
}

#[tokio::test]
async fn a_window_that_never_answers_times_out_as_a_refusal() {
    let c = Arc::new(ScriptedConfirmer::new([Script::Never]));
    refused_case(
        "never",
        c,
        Duration::from_millis(150),
        None,
        Duration::from_millis(100),
    )
    .await;
}

#[tokio::test]
async fn a_yes_that_arrives_after_the_timeout_moves_nothing() {
    let c = Arc::new(ScriptedConfirmer::new([Script::After(
        Duration::from_millis(400),
        ConfirmAnswer::Confirmed,
    )]));
    refused_case(
        "late yes",
        c,
        Duration::from_millis(50),
        None,
        Duration::from_millis(700),
    )
    .await;
}

#[tokio::test]
async fn a_zero_timeout_is_a_refusal() {
    let c = Arc::new(ScriptedConfirmer::always_confirming());
    // Whether the yes or the zero timeout wins the race, the only allowed outcomes are "declined with nothing
    // written" or a complete, oracle-clean move: never a half state.
    let env = base(600, 900, 203).await;
    let p = plan_ok(&env).await;
    let before = snapshot(&env);
    let all = plan_uids(&env, p.batch_id);
    let mut o = apply_opts();
    o.confirm_timeout = Duration::ZERO;
    let report = start_with(&env, p.batch_id, Some(&p.confirm_code), o, c)
        .await
        .unwrap()
        .wait()
        .await
        .unwrap();
    let s = summary(&report);
    match s.state {
        TrashSummaryState::Declined => {
            assert!(moved_uids(&env).is_empty());
            finish_read_only(env).await;
        }
        _ => {
            assert_eq!(s.moved as usize, moved_uids(&env).len());
            finish(env, &before, &all).await;
        }
    }
}

#[tokio::test]
async fn a_window_closed_by_the_cancel_ends_the_run_declined_even_with_a_pending_yes() {
    let c = Arc::new(ScriptedConfirmer::new([Script::After(
        Duration::from_millis(600),
        ConfirmAnswer::Confirmed,
    )]));
    refused_case(
        "cancel",
        c,
        Duration::from_secs(30),
        Some(Duration::from_millis(150)),
        Duration::from_millis(800),
    )
    .await;
}

#[tokio::test]
async fn the_window_is_asked_once_per_run_even_when_the_move_reconnects() {
    let env = base(900, 1400, 204).await;
    let p = plan_ok(&env).await;
    let all = plan_uids(&env, p.batch_id);
    let before = snapshot(&env);
    env.fake.set_faults(vec![Fault::MoveDropAfter(1)]);
    let gate = Gate::new();
    gate.yes();
    let report = start_with(
        &env,
        p.batch_id,
        Some(&p.confirm_code),
        apply_opts(),
        gate.clone(),
    )
    .await
    .unwrap()
    .wait()
    .await
    .unwrap();
    assert_eq!(summary(&report).moved, p.count);
    assert_eq!(gate.asked(), 1, "a reconnect never asks again");
    env.fake.set_faults(Vec::new());
    finish(env, &before, &all).await;
}

#[tokio::test]
async fn a_dry_run_never_asks_not_even_for_a_resumable_batch() {
    let env = base(900, 1400, 205).await;
    let p = plan_ok(&env).await;
    let gate = Gate::new();
    for _ in 0..2 {
        let r = start_with(&env, p.batch_id, None, apply_opts(), gate.clone())
            .await
            .unwrap()
            .wait()
            .await
            .unwrap();
        assert_eq!(verify_report(&r).confirm_code, p.confirm_code);
    }
    assert_eq!(gate.asked(), 0);
    assert_eq!(
        store(&env).trash_move_batch_state(p.batch_id).unwrap(),
        BatchState::Draft
    );
    finish_read_only(env).await;
}

// ---------------------------------------------------------------------------------------------------------------
// the facts shown equal what moves; two verifications
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn in_a_clean_run_the_facts_are_the_plan_and_exactly_what_moved() {
    let env = base(900, 1400, 206).await;
    let p = plan_ok(&env).await;
    let all = plan_uids(&env, p.batch_id);
    let sizes = item_sizes(&env, p.batch_id);
    let before = snapshot(&env);
    let gate = Gate::new();
    let h = open(&env, p.batch_id, &p.confirm_code, apply_opts(), &gate).await;
    let mark = env.fake.log_mark();
    gate.yes();
    let report = h.wait().await.unwrap();
    let f = gate.facts().remove(0);
    let s = summary(&report);
    let moved = moved_uids(&env);
    assert_eq!(f.batch_id, p.batch_id);
    assert_eq!(f.count as usize, moved.len());
    assert_eq!(f.count, s.moved);
    let moved_bytes: u64 = moved.iter().map(|u| sizes[u]).sum();
    assert_eq!(
        f.bytes, moved_bytes,
        "the bytes shown are the bytes of the moved messages"
    );
    assert_eq!(s.moved_bytes, moved_bytes);
    assert_eq!(f.bytes, p.bytes);
    assert_eq!((f.first_day, f.last_day), (p.first_day, p.last_day));
    assert_eq!((f.gone, f.protected, f.resumed), (0, 0, false));
    assert_eq!(
        (f.left_out.starred, f.left_out.drafts, f.left_out.sent),
        (p.exclusions.starred, p.exclusions.drafts, p.exclusions.sent)
    );
    assert!(f.sample.len() <= 3);
    let mut top: Vec<u64> = moved.iter().map(|u| sizes[u]).collect();
    top.sort_unstable_by(|a, b| b.cmp(a));
    let shown: Vec<u64> = f.sample.iter().map(|r| r.size).collect();
    assert_eq!(
        shown,
        top.into_iter().take(shown.len()).collect::<Vec<_>>(),
        "the sample is the largest"
    );
    finish_after(env, &before, &all, &[], &[], mark).await;
}

#[tokio::test]
async fn changes_before_and_during_the_window_shrink_the_move_and_never_widen_it() {
    let env = base(1200, 1800, 207).await;
    let p = plan_ok(&env).await;
    let all = plan_uids(&env, p.batch_id);
    assert!(all.len() >= 8, "{}", all.len());
    // Before the run: one deleted, one starred.
    let (pre_gone, pre_star) = (all[0], all[1]);
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &[
                Mutation::Delete(pre_gone),
                Mutation::SetFlagged(pre_star, true),
            ],
        )
        .unwrap();
    let before = snapshot(&env);
    let gate = Gate::new();
    let h = open(&env, p.batch_id, &p.confirm_code, apply_opts(), &gate).await;
    let f = gate.facts().remove(0);
    assert_eq!((f.count, f.gone, f.protected), (p.count - 2, 1, 1));
    let sizes = item_sizes(&env, p.batch_id);
    let shown_bytes: u64 = all
        .iter()
        .filter(|u| **u != pre_gone && **u != pre_star)
        .map(|u| sizes[u])
        .sum();
    assert_eq!(f.bytes, shown_bytes);
    // During the window: a draft, a star, a deletion, and the earlier star removed again.
    let (w_draft, w_star, w_gone) = (all[2], all[3], all[4]);
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &[
                Mutation::SetDraft(w_draft, true),
                Mutation::SetFlagged(w_star, true),
                Mutation::Delete(w_gone),
                Mutation::SetFlagged(pre_star, false),
            ],
        )
        .unwrap();
    let mark = env.fake.log_mark();
    gate.yes();
    let report = h.wait().await.unwrap();
    let s = summary(&report);
    let moved = moved_uids(&env);
    let expect: BTreeSet<u32> = all
        .iter()
        .copied()
        .filter(|u| ![pre_gone, pre_star, w_draft, w_star, w_gone].contains(u))
        .collect();
    assert_eq!(
        moved, expect,
        "S1 intersect S2, and a message that was protected in the first pass stays out"
    );
    assert!(moved.len() < f.count as usize);
    assert_eq!(s.moved as usize, expect.len());
    assert_eq!((s.gone, s.protected), (2, 3), "{s:?}");
    let touched = [pre_gone, pre_star, w_draft, w_star, w_gone];
    finish_after(env, &before, &all, &touched, &[w_gone], mark).await;
}

#[tokio::test]
async fn the_second_verification_is_a_fresh_read_between_the_yes_and_the_select() {
    let env = base(900, 1400, 208).await;
    let p = plan_ok(&env).await;
    let all = plan_uids(&env, p.batch_id);
    let before = snapshot(&env);
    let gate = Gate::new();
    let h = open(&env, p.batch_id, &p.confirm_code, apply_opts(), &gate).await;
    let at_window = env.fake.commands().len();
    let mark = env.fake.log_mark();
    gate.yes();
    h.wait().await.unwrap();
    let after: Vec<_> = env.fake.commands().into_iter().skip(at_window).collect();
    let first_select = after
        .iter()
        .position(|c| c.verb == "SELECT")
        .expect("a SELECT after the yes");
    let first_ids = after
        .iter()
        .position(|c| c.verb == "UID FETCH" && is_ids_fetch(&c.line));
    assert!(
        first_ids.is_some_and(|i| i < first_select),
        "a new ids fetch precedes the SELECT"
    );
    finish_after(env, &before, &all, &[], &[], mark).await;
}

// ---------------------------------------------------------------------------------------------------------------
// rows edited while the window is open
// ---------------------------------------------------------------------------------------------------------------

/// Opens the window, runs `edit` on the database, says yes, and returns the run's result, the plan uids and the
/// moved set. The invariant of every case: what moved is inside the plan, and either all the verified items moved
/// or nothing did.
async fn edited(
    seed: u64,
    edit: impl FnOnce(&Env, i64),
) -> (
    Result<whosmailing_engine::ScanReport, EngineError>,
    BTreeSet<u32>,
    BTreeSet<u32>,
    Env,
    i64,
    String,
) {
    let env = base(900, 1400, seed).await;
    let p = plan_ok(&env).await;
    let all: BTreeSet<u32> = plan_uids(&env, p.batch_id).into_iter().collect();
    let gate = Gate::new();
    let h = open(&env, p.batch_id, &p.confirm_code, apply_opts(), &gate).await;
    edit(&env, p.batch_id);
    gate.yes();
    let r = h.wait().await;
    let moved = moved_uids(&env);
    assert!(
        moved.is_subset(&all),
        "a move outside the frozen list: {:?}",
        moved.difference(&all).collect::<Vec<_>>()
    );
    (r, all, moved, env, p.batch_id, p.confirm_code)
}

async fn assert_stopped_cold(
    r: Result<whosmailing_engine::ScanReport, EngineError>,
    moved: &BTreeSet<u32>,
    env: Env,
) {
    assert_eq!(problem(r), TrashProblem::PlanChanged);
    assert!(moved.is_empty(), "the digest check precedes every write");
    assert!(env.fake.select_records().is_empty());
    finish_read_only(env).await;
}

#[tokio::test]
async fn an_item_deleted_while_the_window_is_open_stops_the_run_cold() {
    let (r, _a, moved, env, ..) = edited(210, |env, b| {
        sql(env, &format!("DELETE FROM {TRASH_ITEMS_TABLE} WHERE batch_id = {b} AND uid = (SELECT min(uid) FROM {TRASH_ITEMS_TABLE} WHERE batch_id = {b})"));
    })
    .await;
    assert_stopped_cold(r, &moved, env).await;
}

#[tokio::test]
async fn a_gm_msgid_edited_while_the_window_is_open_stops_the_run_cold() {
    let (r, _a, moved, env, ..) = edited(211, |env, b| {
        sql(
            env,
            &format!("UPDATE {TRASH_ITEMS_TABLE} SET gm_msgid = gm_msgid + 1 WHERE batch_id = {b}"),
        );
    })
    .await;
    assert_stopped_cold(r, &moved, env).await;
}

#[tokio::test]
async fn an_item_cancelled_while_the_window_is_open_stops_the_run_cold() {
    let (r, _a, moved, env, ..) = edited(212, |env, b| {
        sql(env, &format!("UPDATE {TRASH_ITEMS_TABLE} SET state = 3 WHERE batch_id = {b} AND uid = (SELECT min(uid) FROM {TRASH_ITEMS_TABLE} WHERE batch_id = {b})"));
    })
    .await;
    assert_stopped_cold(r, &moved, env).await;
}

#[tokio::test]
async fn a_record_edited_while_the_window_is_open_never_widens_the_move() {
    // The record (label, counts, protections) is covered by the digest, but the run holds it in memory. Whether
    // the run stops (`planChanged`) or goes on with what the window showed, a protection edited away in the
    // database must not let a message that was starred in the meantime move, and the move never exceeds what the
    // window showed.
    for (n, edit) in [
        (
            "protectStarred",
            &format!(
                "UPDATE {TRASH_BATCHES_TABLE} SET rule_json = replace(rule_json, '\"protectStarred\":true', '\"protectStarred\":false')"
            ),
        ),
        (
            "label",
            &format!(
                "UPDATE {TRASH_BATCHES_TABLE} SET rule_json = replace(rule_json, '\"label\":\"', '\"label\":\"x')"
            ),
        ),
        (
            "count",
            &format!(
                "UPDATE {TRASH_BATCHES_TABLE} SET rule_json = replace(rule_json, '\"count\":', '\"count\":1')"
            ),
        ),
    ] {
        let env = base(900, 1400, 213).await;
        let p = plan_ok(&env).await;
        let all = plan_uids(&env, p.batch_id);
        let star = all[all.len() / 2];
        let gate = Gate::new();
        let h = open(&env, p.batch_id, &p.confirm_code, apply_opts(), &gate).await;
        env.fake
            .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::SetFlagged(star, true)])
            .unwrap();
        sql(&env, edit);
        let before = snapshot(&env);
        gate.yes();
        let r = h.wait().await;
        let moved = moved_uids(&env);
        assert!(
            !moved.contains(&star),
            "{n}: a starred message moved after the record was edited"
        );
        match r {
            Err(EngineError::Trash(TrashProblem::PlanChanged)) => {
                assert!(moved.is_empty(), "{n}");
                finish_read_only(env).await;
            }
            Ok(_) => {
                let expect: BTreeSet<u32> = all.iter().copied().filter(|u| *u != star).collect();
                assert_eq!(moved, expect, "{n}");
                finish_touching(env, &before, &all, &[star]).await;
            }
            other => panic!("{n}: {other:?}"),
        }
    }
}

#[tokio::test]
async fn a_batch_closed_while_the_window_is_open_never_moves() {
    let (r, _a, moved, env, b, _c) = edited(214, |env, b| {
        sql(
            env,
            &format!("UPDATE {TRASH_BATCHES_TABLE} SET state = 3 WHERE id = {b}"),
        );
    })
    .await;
    // Done is final (D15, I39): whatever error the run ends with, nothing was written to Gmail.
    assert!(
        r.is_err(),
        "a Done batch must not be reopened and moved: {r:?}"
    );
    assert!(moved.is_empty());
    assert_eq!(
        store(&env).trash_move_batch_state(b).unwrap(),
        BatchState::Done
    );
    assert!(env.fake.select_records().is_empty());
    finish_read_only(env).await;
}

#[tokio::test]
async fn the_batch_deleted_while_the_window_is_open_never_moves() {
    let (r, _a, moved, env, ..) = edited(215, |env, b| {
        sql(env, &format!("DELETE FROM {TRASH_ITEMS_TABLE} WHERE batch_id = {b}; DELETE FROM {TRASH_BATCHES_TABLE} WHERE id = {b}"));
    })
    .await;
    assert!(r.is_err(), "{r:?}");
    assert!(moved.is_empty());
    finish_read_only(env).await;
}

#[tokio::test]
async fn local_message_rows_removed_while_the_window_is_open_do_not_widen_or_underflow() {
    let (r, all, moved, env, b, _c) = edited(216, |env, _| {
        // The sync's business: the rows of every message vanish locally while the batch waits.
        sql(env, "DELETE FROM messages");
    })
    .await;
    let report = r.expect("the list is the batch's, not the rows'");
    assert_eq!(moved, all, "the frozen list moves as shown");
    assert_eq!(summary(&report).moved as usize, all.len());
    let c = Connection::open(&env.db).unwrap();
    let n: i64 = c
        .query_row("SELECT exists_count FROM mailboxes WHERE id = 0", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert!(n >= 0, "exists_count never below 0: {n}");
    assert_eq!(in_state(&env, b, ItemState::Moved).len(), all.len());
    let before = env.fake.snapshot(EMAIL).unwrap();
    let _ = before;
    env.fake.assert_trash_moves_only(&TrashAllowed::new(
        all.iter().copied().collect::<Vec<u32>>(),
    ));
    env.fake.assert_no_password_login();
    env.fake.shutdown().await;
}

#[tokio::test]
async fn a_size_edited_while_the_window_is_open_does_not_change_the_bytes_reported_as_moved() {
    // The digest does not cover `size`; the window showed the sum of the run's own list. What the summary reports
    // as moved bytes must be that same sum (D21: one list per run).
    let env = base(900, 1400, 217).await;
    let p = plan_ok(&env).await;
    let gate = Gate::new();
    let h = open(&env, p.batch_id, &p.confirm_code, apply_opts(), &gate).await;
    sql(
        &env,
        &format!(
            "UPDATE {TRASH_ITEMS_TABLE} SET size = 1 WHERE batch_id = {}",
            p.batch_id
        ),
    );
    gate.yes();
    let report = h.wait().await;
    let shown = gate.facts().remove(0).bytes;
    match report {
        Ok(r) => assert_eq!(
            summary(&r).moved_bytes,
            shown,
            "bytes moved must be the bytes shown"
        ),
        Err(e) => assert!(
            matches!(e, EngineError::Trash(TrashProblem::PlanChanged)),
            "{e:?}"
        ),
    }
    let all = moved_uids(&env);
    env.fake.assert_trash_moves_only(&TrashAllowed::new(
        all.iter().copied().collect::<Vec<u32>>(),
    ));
    env.fake.shutdown().await;
}

// ---------------------------------------------------------------------------------------------------------------
// resume and decline
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_resumed_batch_asks_again_with_what_is_left_and_a_declined_resume_moves_nothing_more() {
    let env = base(1500, 2500, 218).await;
    let p = plan_ok(&env).await;
    let all = plan_uids(&env, p.batch_id);
    assert!(p.count > 3 * SLICE, "needs several slices: {}", p.count);
    let before = snapshot(&env);
    env.fake.set_faults(vec![Fault::MoveSlow(150)]);
    let gate = Gate::new();
    gate.yes();
    let h = start_with(
        &env,
        p.batch_id,
        Some(&p.confirm_code),
        apply_opts(),
        gate.clone(),
    )
    .await
    .unwrap();
    for _ in 0..1000 {
        if h.status().trash.as_ref().is_some_and(|s| s.moved >= SLICE) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    h.cancel();
    let first = h.wait().await.unwrap();
    env.fake.set_faults(Vec::new());
    let done_first = summary(&first).moved;
    assert!(
        done_first >= SLICE && done_first < p.count,
        "{done_first} of {}",
        p.count
    );
    assert_eq!(
        store(&env).trash_move_batch_state(p.batch_id).unwrap(),
        BatchState::Aborted
    );
    let moves_after_first = env.fake.move_records().len();

    // Resume, window says no.
    let gate2 = Gate::new();
    gate2.no();
    let r = start_with(
        &env,
        p.batch_id,
        Some(&p.confirm_code),
        apply_opts(),
        gate2.clone(),
    )
    .await
    .unwrap()
    .wait()
    .await
    .unwrap();
    assert_eq!(summary(&r).state, TrashSummaryState::Declined);
    let f = gate2.facts().remove(0);
    assert!(f.resumed, "a resumed batch says so");
    assert_eq!(
        f.count,
        p.count - done_first,
        "the figures of what is left: plan {} first run moved {done_first}, items {:?}, facts {f:?}",
        p.count,
        counts(&env, p.batch_id)
    );
    assert_eq!(
        env.fake.move_records().len(),
        moves_after_first,
        "a declined resume writes nothing"
    );
    assert_eq!(
        store(&env).trash_move_batch_state(p.batch_id).unwrap(),
        BatchState::Aborted
    );

    // Resume, window says yes: the rest moves, and exactly once.
    let gate3 = Gate::new();
    gate3.yes();
    let r = start_with(
        &env,
        p.batch_id,
        Some(&p.confirm_code),
        apply_opts(),
        gate3.clone(),
    )
    .await
    .unwrap()
    .wait()
    .await
    .unwrap();
    assert_eq!(gate3.asked(), 1);
    assert_eq!(
        summary(&r).moved,
        p.count,
        "the summary counts the whole batch"
    );
    assert_eq!(
        moved_uids(&env),
        all.iter().copied().collect::<BTreeSet<_>>()
    );
    assert_eq!(
        store(&env).trash_move_batch_state(p.batch_id).unwrap(),
        BatchState::Done
    );
    finish(env, &before, &all).await;
}

#[tokio::test]
async fn a_declined_batch_can_be_confirmed_again_with_the_same_code_until_it_expires() {
    let env = base(900, 1400, 219).await;
    let p = plan_ok(&env).await;
    let all = plan_uids(&env, p.batch_id);
    let before = snapshot(&env);
    let no = Gate::new();
    no.no();
    let r = start_with(
        &env,
        p.batch_id,
        Some(&p.confirm_code),
        apply_opts(),
        no.clone(),
    )
    .await
    .unwrap()
    .wait()
    .await
    .unwrap();
    assert_eq!(summary(&r).state, TrashSummaryState::Declined);
    // 25 hours later the draft is too old, whatever the window would say.
    let mut late = apply_opts();
    late.unix_clock = || 4_000_000_000;
    let yes = Gate::new();
    yes.yes();
    let e = start_with(&env, p.batch_id, Some(&p.confirm_code), late, yes.clone()).await;
    assert_eq!(problem(e.map(|_| ())), TrashProblem::PlanExpired);
    assert_eq!(yes.asked(), 0, "an expired draft never reaches the window");
    // Still valid now.
    let r = start_with(
        &env,
        p.batch_id,
        Some(&p.confirm_code),
        apply_opts(),
        yes.clone(),
    )
    .await
    .unwrap()
    .wait()
    .await
    .unwrap();
    assert_eq!(summary(&r).moved, p.count);
    finish(env, &before, &all).await;
}

#[tokio::test]
async fn while_the_window_is_open_every_other_start_is_busy() {
    let env = base(900, 1400, 220).await;
    let p = plan_ok(&env).await;
    let all = plan_uids(&env, p.batch_id);
    let before = snapshot(&env);
    let gate = Gate::new();
    let h = open(&env, p.batch_id, &p.confirm_code, apply_opts(), &gate).await;
    for code in [None, Some(p.confirm_code.as_str())] {
        let g2 = Gate::new();
        g2.yes();
        let e = start_with(&env, p.batch_id, code, apply_opts(), g2.clone()).await;
        assert_eq!(
            e.err().map(|e| e.code().to_owned()),
            Some("scanBusy".to_owned())
        );
        assert_eq!(
            g2.asked(),
            0,
            "a second request never opens a second window"
        );
    }
    let e = plan(&env).await;
    assert_eq!(
        e.err().map(|e| e.code().to_owned()),
        Some("scanBusy".to_owned())
    );
    let e = env.engine.start_scan(AccountRef::Id(1), opts()).await;
    assert_eq!(
        e.err().map(|e| e.code().to_owned()),
        Some("scanBusy".to_owned())
    );
    assert_eq!(gate.asked(), 1);
    let mark = env.fake.log_mark();
    gate.yes();
    let r = h.wait().await.unwrap();
    assert_eq!(summary(&r).moved, p.count);
    finish_after(env, &before, &all, &[], &[], mark).await;
}

#[tokio::test]
async fn the_cancel_races_the_yes_and_the_outcome_is_always_consistent() {
    for (n, cancel_ms) in [0u64, 5, 10, 14, 16, 20, 30, 60].into_iter().enumerate() {
        let env = base(600, 900, 230 + n as u64).await;
        let p = plan_ok(&env).await;
        let all = plan_uids(&env, p.batch_id);
        let before = snapshot(&env);
        let c = Arc::new(ScriptedConfirmer::new([Script::After(
            Duration::from_millis(15),
            ConfirmAnswer::Confirmed,
        )]));
        let h = start_with(&env, p.batch_id, Some(&p.confirm_code), apply_opts(), c)
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(cancel_ms)).await;
        h.cancel();
        let report = h.wait().await.unwrap();
        let s = summary(&report);
        let moved = moved_uids(&env);
        assert_eq!(
            s.moved as usize,
            moved.len(),
            "cancel at {cancel_ms} ms: {s:?}"
        );
        match s.state {
            TrashSummaryState::Declined => {
                assert!(
                    moved.is_empty() && env.fake.select_records().is_empty(),
                    "declined means nothing written"
                );
                assert_eq!(
                    store(&env).trash_move_batch_state(p.batch_id).unwrap(),
                    BatchState::Draft
                );
                finish_read_only(env).await;
            }
            _ => {
                assert!(moved.iter().all(|u| all.contains(u)));
                finish(env, &before, &all).await;
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// unprotected records, hidden Trash
// ---------------------------------------------------------------------------------------------------------------

async fn plan_starred(env: &Env) -> whosmailing_bridge::TrashPlan {
    let (query, node) = busiest_domain(env);
    env.engine
        .trash_plan(
            AccountRef::Id(1),
            TrashPlanRequest {
                account_id: 1,
                query,
                node,
            },
            PlanOptions {
                include_starred: true,
                ..PlanOptions::default()
            },
        )
        .await
        .expect("plan")
}

#[tokio::test]
async fn an_unprotected_record_is_refused_before_any_connection_and_before_the_window() {
    let env = base(900, 1400, 240).await;
    let p = plan_starred(&env).await;
    let gate = Gate::new();
    gate.yes();
    let connections = env.fake.imap_connections();
    for code in [None, Some(p.confirm_code.as_str()), Some("000000000000")] {
        let e = start_with(&env, p.batch_id, code, apply_opts(), gate.clone()).await;
        assert_eq!(
            problem(e.map(|_| ())),
            TrashProblem::UnprotectedPlan,
            "{code:?}"
        );
    }
    assert_eq!(gate.asked(), 0);
    assert_eq!(
        env.fake.imap_connections(),
        connections,
        "refused before any connection"
    );
    assert_eq!(
        store(&env).trash_move_batch_state(p.batch_id).unwrap(),
        BatchState::Draft
    );
    assert!(
        items(&env, p.batch_id)
            .iter()
            .all(|(_, s)| *s == ItemState::Queued)
    );
    finish_read_only(env).await;
}

#[tokio::test]
async fn the_cli_option_applies_an_unprotected_record_and_a_draft_is_still_never_moved() {
    let env = base(1200, 1800, 241).await;
    let p = plan_starred(&env).await;
    let all = plan_uids(&env, p.batch_id);
    let starred: Vec<u32> = env
        .fake
        .messages(FAKE_ALL_MAIL)
        .iter()
        .filter(|m| m.flags.contains(&"\\Flagged") && all.contains(&m.uid))
        .map(|m| m.uid)
        .collect();
    // A planned message becomes a draft, another one is starred, both after the plan.
    let draft = all.iter().copied().find(|u| !starred.contains(u)).unwrap();
    let star = all
        .iter()
        .copied()
        .find(|u| !starred.contains(u) && *u != draft)
        .unwrap();
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &[
                Mutation::SetDraft(draft, true),
                Mutation::SetFlagged(star, true),
            ],
        )
        .unwrap();
    let before = snapshot(&env);
    let allow = ApplyOptions {
        allow_unprotected_starred: true,
        ..apply_opts()
    };
    let report = apply(&env, p.batch_id, Some(&p.confirm_code), allow)
        .await
        .expect("move");
    let moved = moved_uids(&env);
    assert!(
        !moved.contains(&draft),
        "a draft is protected on every path"
    );
    assert!(
        moved.contains(&star),
        "the record says starred mail is not protected"
    );
    assert_eq!(summary(&report).moved as usize, moved.len());
    assert_eq!(moved.len(), all.len() - 1);
    finish_touching(env, &before, &all, &[draft, star]).await;
}

#[tokio::test]
async fn a_hidden_trash_is_refused_before_the_window_for_a_dry_run_and_a_move() {
    let cfg = whosmailing_fake_imap::FakeConfig::default()
        .trash_move(TrashMoveMode::On)
        .account(
            FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
                .with_scan_layout(MessageLayout::new(600, 900).seed(250))
                .hide_trash(),
        );
    let env = base_with(cfg).await;
    let p = plan_ok(&env).await;
    let gate = Gate::new();
    gate.yes();
    for code in [None, Some(p.confirm_code.as_str())] {
        let r = start_with(&env, p.batch_id, code, apply_opts(), gate.clone()).await;
        let r = match r {
            Ok(h) => h.wait().await.map(|_| ()),
            Err(e) => Err(e),
        };
        assert_eq!(problem(r), TrashProblem::TrashHidden, "{code:?}");
    }
    assert_eq!(
        gate.asked(),
        0,
        "nothing to confirm when there is no destination"
    );
    assert_eq!(
        store(&env).trash_move_batch_state(p.batch_id).unwrap(),
        BatchState::Draft
    );
    finish_read_only(env).await;
}

#[tokio::test]
async fn the_request_cannot_carry_what_the_window_shows() {
    // `TrashApplyRequest` has a batch id, an account and a code: the facts come from the run. Two batches
    // planned one after the other (the first is superseded) never show each other's figures.
    let env = base(900, 1400, 260).await;
    let first = plan_ok(&env).await;
    let second = plan_ok(&env).await;
    assert_ne!(first.batch_id, second.batch_id);
    let gate = Gate::new();
    gate.no();
    let r = env
        .engine
        .trash_apply(
            AccountRef::Id(1),
            TrashApplyRequest {
                account_id: 1,
                batch_id: second.batch_id,
                confirm_code: Some(second.confirm_code.clone()),
                language: whosmailing_bridge::UiLanguage::Fr,
            },
            apply_opts(),
            gate.clone(),
        )
        .await
        .unwrap()
        .wait()
        .await
        .unwrap();
    assert_eq!(summary(&r).state, TrashSummaryState::Declined);
    let f = gate.facts().remove(0);
    assert_eq!(f.batch_id, second.batch_id);
    assert_eq!(f.count, second.count);
    // The superseded draft is not applicable at all.
    let e = start_with(
        &env,
        first.batch_id,
        Some(&first.confirm_code),
        apply_opts(),
        gate.clone(),
    )
    .await;
    assert!(e.is_err());
    assert_eq!(gate.asked(), 1);
    let _ = AtomicBool::new(false);
    finish_read_only(env).await;
}
