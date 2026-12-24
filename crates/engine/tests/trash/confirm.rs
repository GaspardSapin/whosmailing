//! The confirmation seam (spec 07 section 8.5, D20, I44) and the regressions of security pass 23: S7-1 (one list
//! per run), S7-8 (drafts), the star added while the window is open, and what holds while it is open.

use std::sync::Arc;
use std::time::Duration;
use whosmailing_store::TRASH_ITEMS_TABLE;

use rusqlite::Connection;
use whosmailing_bridge::{TrashStage, TrashSummaryState};
use whosmailing_engine::{
    ConfirmAnswer, EngineError, ScanPhase, Script, ScriptedConfirmer, TrashProblem,
};
use whosmailing_fake_imap::{Fault, Mutation, TrashMoveMode};
use whosmailing_store::{BatchState, ItemState};

use crate::rig::*;

/// A real UID of All Mail that the batch does not hold, with its true `X-GM-MSGID`: what a forged row would name.
fn stranger(env: &Env, batch: i64) -> (u32, u64) {
    let held = uids_of(&items(env, batch));
    let model = reload(env);
    let cols = model.columns();
    cols.uid()
        .iter()
        .zip(cols.gm_msgid())
        .find(|(u, g)| **g != 0 && !held.contains(u))
        .map(|(u, g)| (*u, *g))
        .expect("a message outside the batch")
}

fn insert_item(env: &Env, batch: i64, uid: u32, gm: u64) {
    Connection::open(&env.db)
        .unwrap()
        .execute(
            &format!("INSERT INTO {TRASH_ITEMS_TABLE} (batch_id, mailbox_id, uid, gm_msgid, size, state) \
             VALUES (?1, 0, ?2, ?3, 1, 0)"),
            (batch, uid, i64::from_ne_bytes(gm.to_ne_bytes())),
        )
        .unwrap();
}

/// What a declined, timed-out, panicked or cancelled window leaves: nothing written, the batch as it was.
async fn assert_untouched(env: &Env, batch: i64, state: BatchState) {
    assert_eq!(store(env).trash_move_batch_state(batch).unwrap(), state);
    assert!(moved_uids(env).is_empty());
    assert!(
        env.fake.select_records().is_empty(),
        "no SELECT: no write connection"
    );
    assert!(env.fake.move_records().is_empty());
}

async fn declined_run(
    env: &Env,
    c: Arc<ScriptedConfirmer>,
    opts: whosmailing_engine::ApplyOptions,
) {
    let p = plan_ok(env).await;
    let h = start_with(env, p.batch_id, Some(&p.confirm_code), opts, c)
        .await
        .expect("start");
    let report = h.wait().await.expect("a decline is a clean stop");
    assert_eq!(report.status.phase, ScanPhase::Stopped);
    assert_eq!(
        report.status.stop_reason,
        Some(whosmailing_engine::ScanStopReason::Cancelled)
    );
    let s = summary(&report);
    assert_eq!((s.state, s.moved), (TrashSummaryState::Declined, 0));
    assert_untouched(env, p.batch_id, BatchState::Draft).await;
    assert!(
        items(env, p.batch_id)
            .iter()
            .all(|(_, st)| *st == ItemState::Queued)
    );
}

#[tokio::test]
async fn a_declined_window_writes_nothing_and_the_batch_stays_a_draft() {
    let env = base(600, 900, 71).await;
    let c = Arc::new(ScriptedConfirmer::declining());
    declined_run(&env, Arc::clone(&c), apply_opts()).await;
    assert_eq!(c.calls(), 1);
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_confirmer_that_never_answers_is_declined_by_the_timeout() {
    let env = base(600, 900, 72).await;
    let mut o = apply_opts();
    o.confirm_timeout = Duration::from_millis(150);
    declined_run(&env, Arc::new(ScriptedConfirmer::new([Script::Never])), o).await;
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_panic_in_the_confirmer_is_declined() {
    let env = base(600, 900, 73).await;
    declined_run(
        &env,
        Arc::new(ScriptedConfirmer::new([Script::Panic])),
        apply_opts(),
    )
    .await;
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_cancel_while_the_window_is_open_ends_the_run_declined() {
    let env = base(600, 900, 74).await;
    let p = plan_ok(&env).await;
    let c = Arc::new(ScriptedConfirmer::new([Script::Never]));
    let h = start_with(
        &env,
        p.batch_id,
        Some(&p.confirm_code),
        apply_opts(),
        c.clone(),
    )
    .await
    .expect("start");
    for _ in 0..200 {
        if h.status().trash.as_ref().map(|s| s.stage) == Some(TrashStage::AwaitingConfirmation) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        h.status().trash.map(|s| s.stage),
        Some(TrashStage::AwaitingConfirmation)
    );
    h.cancel();
    let report = h.wait().await.expect("clean stop");
    assert_eq!(summary(&report).state, TrashSummaryState::Declined);
    assert_untouched(&env, p.batch_id, BatchState::Draft).await;
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_dry_run_never_asks() {
    let env = base(400, 600, 75).await;
    let p = plan_ok(&env).await;
    let c = Arc::new(ScriptedConfirmer::new([]));
    let h = start_with(&env, p.batch_id, None, apply_opts(), c.clone())
        .await
        .unwrap();
    h.wait().await.unwrap();
    assert_eq!(c.calls(), 0);
    finish_read_only(env).await;
}

#[tokio::test]
async fn the_window_shows_the_runs_facts_and_a_resumed_batch_asks_again() {
    let env = base(600, 900, 76).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    let first = items(&env, p.batch_id)[0].0.uid;
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::SetFlagged(first, true)])
        .unwrap();
    // First run: yes. Stop it after one slice with a cancel? Simpler: decline, then confirm the same batch.
    let c = Arc::new(ScriptedConfirmer::new([
        Script::Answer(ConfirmAnswer::Declined),
        Script::Answer(ConfirmAnswer::Confirmed),
    ]));
    let r = start_with(
        &env,
        p.batch_id,
        Some(&p.confirm_code),
        apply_opts(),
        c.clone(),
    )
    .await
    .unwrap()
    .wait()
    .await
    .unwrap();
    assert_eq!(summary(&r).state, TrashSummaryState::Declined);
    let r = start_with(
        &env,
        p.batch_id,
        Some(&p.confirm_code),
        apply_opts(),
        c.clone(),
    )
    .await
    .unwrap()
    .wait()
    .await
    .unwrap();
    assert_eq!(summary(&r).moved, p.count - 1);
    let facts = c.facts();
    assert_eq!(facts.len(), 2);
    for f in &facts {
        assert_eq!(f.count, p.count - 1, "S1 of the run, not the plan's count");
        assert_eq!((f.protected, f.gone), (1, 0));
        assert_eq!(f.label, p.label.chars().take(80).collect::<String>());
        assert_eq!(f.batch_id, p.batch_id);
        // S7-9: the account is the store's address, and a received-mail batch holds no sent mail.
        assert_eq!(f.account, EMAIL);
        assert_eq!(f.sent, 0);
    }
    let moved: Vec<u32> = confirmed.iter().copied().filter(|u| *u != first).collect();
    finish_touching(env, &before, &moved, &[first]).await;
}

#[tokio::test]
async fn a_star_added_while_the_window_is_open_is_not_moved() {
    let env = base(600, 900, 77).await;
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
    assert_eq!(in_state(&env, p.batch_id, ItemState::Protected).len(), 1);
    let moved: Vec<u32> = all.iter().copied().filter(|u| *u != starred).collect();
    env.fake.set_faults(Vec::new());
    finish_touching(env, &before, &moved, &[starred]).await;
}

#[tokio::test]
async fn a_planned_message_that_became_a_draft_is_not_moved() {
    let env = base(600, 900, 78).await;
    let p = plan_ok(&env).await;
    let all = uids_of(&items(&env, p.batch_id));
    let draft = all[1];
    let before = snapshot(&env);
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::SetDraft(draft, true)])
        .unwrap();
    let report = apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
        .await
        .expect("move");
    let s = summary(&report);
    assert_eq!((s.moved, s.protected), (p.count - 1, 1));
    assert!(!moved_uids(&env).contains(&draft));
    let moved: Vec<u32> = all.iter().copied().filter(|u| *u != draft).collect();
    finish_touching(env, &before, &moved, &[draft]).await;
}

#[tokio::test]
async fn the_live_model_keeps_answering_while_the_window_is_open() {
    let env = base(600, 900, 79).await;
    let p = plan_ok(&env).await;
    let c = Arc::new(ScriptedConfirmer::new([Script::Never]));
    let h = start_with(&env, p.batch_id, Some(&p.confirm_code), apply_opts(), c)
        .await
        .unwrap();
    for _ in 0..200 {
        if h.status().trash.as_ref().map(|s| s.stage) == Some(TrashStage::AwaitingConfirmation) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let model = h.model();
    // Both a read and a write lock are free: nothing in the run holds the model while a person decides.
    let n = tokio::time::timeout(
        Duration::from_secs(2),
        tokio::task::spawn_blocking(move || {
            let len = model.read().unwrap().len();
            drop(model.write().unwrap());
            len
        }),
    )
    .await
    .expect("the model must not be locked")
    .unwrap();
    assert!(n > 0);
    h.cancel();
    h.wait().await.unwrap();
    finish_read_only(env).await;
}

#[tokio::test]
async fn rows_inserted_while_the_window_is_open_never_move() {
    let env = base(600, 900, 80).await;
    let p = plan_ok(&env).await;
    let (uid, gm) = stranger(&env, p.batch_id);
    let (db, batch) = (env.db.clone(), p.batch_id);
    let c = Arc::new(ScriptedConfirmer::confirming().on_ask(move |_| {
        Connection::open(&db)
            .unwrap()
            .execute(
                &format!("INSERT INTO {TRASH_ITEMS_TABLE} (batch_id, mailbox_id, uid, gm_msgid, size, state) \
                 VALUES (?1, 0, ?2, ?3, 1, 0)"),
                (batch, uid, i64::from_ne_bytes(gm.to_ne_bytes())),
            )
            .unwrap();
    }));
    let r = start_with(&env, p.batch_id, Some(&p.confirm_code), apply_opts(), c)
        .await
        .unwrap()
        .wait()
        .await;
    assert!(
        matches!(r, Err(EngineError::Trash(TrashProblem::PlanChanged))),
        "{r:?}"
    );
    assert!(!moved_uids(&env).contains(&uid));
    assert!(
        moved_uids(&env).is_empty(),
        "the digest check precedes every write"
    );
    assert_eq!(
        store(&env).trash_move_batch_state(p.batch_id).unwrap(),
        BatchState::Draft
    );
    finish_read_only(env).await;
}

#[tokio::test]
async fn rows_inserted_right_after_the_start_never_move() {
    let env = base(600, 900, 81).await;
    let p = plan_ok(&env).await;
    let (uid, gm) = stranger(&env, p.batch_id);
    let h = start(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
        .await
        .unwrap();
    insert_item(&env, p.batch_id, uid, gm);
    let r = h.wait().await;
    assert!(!moved_uids(&env).contains(&uid), "{r:?}");
    assert!(
        matches!(r, Err(EngineError::Trash(TrashProblem::PlanChanged))),
        "{r:?}"
    );
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_long_window_renews_the_read_connection_before_the_second_verification() {
    let env = base(300, 500, 82).await;
    let p = plan_ok(&env).await;
    let all = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    let mut o = apply_opts();
    o.timeouts.idle = Duration::from_millis(100);
    let c = Arc::new(ScriptedConfirmer::new([Script::After(
        Duration::from_millis(250),
        ConfirmAnswer::Confirmed,
    )]));
    let r = start_with(&env, p.batch_id, Some(&p.confirm_code), o, c)
        .await
        .unwrap()
        .wait()
        .await
        .expect("move");
    assert_eq!(summary(&r).moved, p.count);
    finish(env, &before, &all).await;
}

#[tokio::test]
async fn the_hidden_trash_refuses_with_no_write_line() {
    use whosmailing_fake_imap::{FakeAccount, Locale, MessageLayout, Profile};
    let cfg = whosmailing_fake_imap::FakeConfig::default()
        .trash_move(TrashMoveMode::On)
        .account(
            FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
                .hide_trash()
                .with_scan_layout(MessageLayout::new(400, 600).seed(83)),
        );
    let env = base_with(cfg).await;
    let p = plan_ok(&env).await;
    for code in [None, Some(p.confirm_code.as_str())] {
        let r = apply(&env, p.batch_id, code, apply_opts()).await;
        match r {
            Err(e @ EngineError::Trash(TrashProblem::TrashHidden)) => {
                assert_eq!(e.code(), "trashRefused");
            }
            other => panic!("{other:?}"),
        }
    }
    assert_untouched(&env, p.batch_id, BatchState::Draft).await;
    finish_read_only(env).await;
}

/// The query and node of the domain that holds the most sent mail, planned on the Sent box.
fn sent_domain(env: &Env) -> whosmailing_bridge::TrashPlanRequest {
    let (mut query, _) = busiest_domain(env);
    query.box_filter = whosmailing_bridge::BoxFilter::Sent;
    let model = reload(env);
    let level = model
        .query_level(&whosmailing_model::Query {
            box_filter: whosmailing_model::BoxFilter::Sent,
            group_by: vec![
                whosmailing_model::Axis::Domain,
                whosmailing_model::Axis::Sender,
            ],
            limit: 10,
            ..whosmailing_model::Query::default()
        })
        .expect("a level");
    let key = level.nodes.first().map(|n| n.key).expect("some sent mail");
    whosmailing_bridge::TrashPlanRequest {
        account_id: 1,
        query,
        node: whosmailing_bridge::PathStep {
            axis: whosmailing_bridge::Axis::Domain,
            key,
        },
    }
}

#[tokio::test]
async fn the_window_counts_the_sent_mail_of_the_batch_and_a_received_batch_counts_none() {
    // S7-9: a batch planned on the Sent box says how many of its messages the user sent.
    let env = base(900, 1400, 77).await;
    let p = env
        .engine
        .trash_plan(
            whosmailing_engine::AccountRef::Id(1),
            sent_domain(&env),
            whosmailing_engine::PlanOptions::default(),
        )
        .await
        .expect("a sent plan");
    let c = Arc::new(ScriptedConfirmer::declining());
    let h = start_with(
        &env,
        p.batch_id,
        Some(&p.confirm_code),
        apply_opts(),
        c.clone(),
    )
    .await
    .expect("start");
    h.wait().await.expect("a decline is a clean stop");
    let facts = c.facts();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].count, p.count);
    assert_eq!(
        facts[0].sent, p.count,
        "every message of a Sent-box batch is sent mail"
    );
    assert_eq!(facts[0].account, EMAIL);
    finish_read_only(env).await;
}
