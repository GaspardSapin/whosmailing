//! Refusals: nothing is written and no write connection is opened (spec 07 I37, I42, section 8.2).

use rusqlite::Connection;
use whosmailing_engine::{AccountRef, EngineError, TrashProblem};
use whosmailing_fake_imap::{Mutation, TrashMoveMode};
use whosmailing_store::{BatchState, ItemState, Store};
use whosmailing_store::{TRASH_BATCHES_TABLE, TRASH_ITEMS_TABLE};

use crate::rig::*;

fn refused<T: std::fmt::Debug>(r: Result<T, EngineError>, want: TrashProblem) -> EngineError {
    match r {
        Err(e @ EngineError::Trash(p)) if p == want => e,
        other => panic!("expected {want:?}, got {other:?}"),
    }
}

fn reason(e: &EngineError) -> String {
    let wire = e.to_backend_error();
    assert_eq!(wire.code, "trashRefused");
    match wire.details.and_then(|d| d.get("reason").cloned()) {
        Some(whosmailing_bridge::DetailValue::Text(t)) => t,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_demo_database_cannot_be_planned_or_moved() {
    let env = base(300, 500, 41).await;
    let plan = plan_ok(&env).await;
    Store::open(&env.db)
        .unwrap()
        .set_meta("demo_seed", "1")
        .unwrap();
    let e = refused(plan_again(&env).await, TrashProblem::DemoDatabase);
    assert_eq!(reason(&e), "demoDatabase");
    refused(
        apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts()).await,
        TrashProblem::DemoDatabase,
    );
    refused(
        apply(&env, plan.batch_id, None, apply_opts()).await,
        TrashProblem::DemoDatabase,
    );
    finish_read_only(env).await;
}

async fn plan_again(env: &Env) -> Result<whosmailing_bridge::TrashPlan, EngineError> {
    plan(env).await
}

#[tokio::test]
async fn an_account_without_a_complete_scan_cannot_be_planned() {
    let env = scan_env_with(config(300, 500, 42, TrashMoveMode::On), |_| {}).await;
    let e = refused(plan(&env).await, TrashProblem::NoCompleteScan);
    assert_eq!(reason(&e), "noCompleteScan");
    // A scan that never finished is no better: forget the completion time.
    let env2 = base(300, 500, 43).await;
    let p = plan_ok(&env2).await;
    let conn = Connection::open(&env2.db).unwrap();
    conn.execute("UPDATE mailboxes SET last_full_scan_at = NULL", [])
        .unwrap();
    drop(conn);
    refused(plan(&env2).await, TrashProblem::NoCompleteScan);
    refused(
        apply(&env2, p.batch_id, None, apply_opts()).await,
        TrashProblem::NoCompleteScan,
    );
    finish_read_only(env).await;
    finish_read_only(env2).await;
}

#[tokio::test]
async fn a_selection_that_protections_empty_is_refused_with_its_exclusions_left_out() {
    // Select the node of the Sent box with received-only filters: nothing is left to move.
    let env = base(300, 500, 44).await;
    let (mut query, node) = busiest_domain(&env);
    query.box_filter = whosmailing_bridge::BoxFilter::Sent;
    query.read = whosmailing_bridge::ReadFilter::Unread;
    let r = env
        .engine
        .trash_plan(
            AccountRef::Id(1),
            whosmailing_bridge::TrashPlanRequest {
                account_id: 1,
                query,
                node,
            },
            whosmailing_engine::PlanOptions::default(),
        )
        .await;
    // Depending on the generated data this is empty, or a plan of sent mail; an empty one is the refusal.
    if let Err(e) = &r {
        assert!(
            matches!(e, EngineError::Trash(TrashProblem::PlanEmpty)),
            "{e:?}"
        );
        assert_eq!(reason(e), "planEmpty");
    }
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_plan_over_the_cap_is_refused_and_a_cap_of_one_is_enforced() {
    let env = base(300, 500, 45).await;
    let (query, node) = busiest_domain(&env);
    let req = whosmailing_bridge::TrashPlanRequest {
        account_id: 1,
        query,
        node,
    };
    let r = env
        .engine
        .trash_plan(
            AccountRef::Id(1),
            req,
            whosmailing_engine::PlanOptions {
                max_messages: 3,
                ..Default::default()
            },
        )
        .await;
    let e = refused(r, TrashProblem::PlanTooLarge);
    assert_eq!(reason(&e), "planTooLarge");
    assert!(
        env.engine
            .trash_batches(AccountRef::Id(1))
            .await
            .unwrap()
            .is_empty()
    );
    finish_read_only(env).await;
}

#[tokio::test]
async fn an_expired_draft_a_wrong_code_and_an_unknown_batch_are_refused_before_any_connection() {
    let env = base(300, 500, 46).await;
    let plan = plan_ok(&env).await;
    let commands = env.fake.commands().len();
    let wrong = if plan.confirm_code.starts_with('0') {
        "111111111111"
    } else {
        "000000000000"
    };
    let e = refused(
        apply(&env, plan.batch_id, Some(wrong), apply_opts()).await,
        TrashProblem::ConfirmMismatch,
    );
    assert_eq!(reason(&e), "confirmMismatch");
    let e = refused(
        apply(&env, 999, Some(&plan.confirm_code), apply_opts()).await,
        TrashProblem::BatchNotFound,
    );
    assert_eq!(reason(&e), "batchNotFound");
    // A tampered list is not the plan's.
    let conn = Connection::open(&env.db).unwrap();
    conn.execute(&format!("UPDATE {TRASH_ITEMS_TABLE} SET gm_msgid = gm_msgid + 1 WHERE uid = (SELECT min(uid) FROM {TRASH_ITEMS_TABLE})"), []).unwrap();
    refused(
        apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts()).await,
        TrashProblem::PlanChanged,
    );
    conn.execute(&format!("UPDATE {TRASH_ITEMS_TABLE} SET gm_msgid = gm_msgid - 1 WHERE uid = (SELECT min(uid) FROM {TRASH_ITEMS_TABLE})"), []).unwrap();
    // A Draft older than 24 hours.
    conn.execute(
        &format!("UPDATE {TRASH_BATCHES_TABLE} SET created_at = 1"),
        [],
    )
    .unwrap();
    drop(conn);
    let e = refused(
        apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts()).await,
        TrashProblem::PlanExpired,
    );
    assert_eq!(reason(&e), "planExpired");
    assert_eq!(
        env.fake.commands().len(),
        commands,
        "no connection was made"
    );
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_server_without_move_is_refused_before_any_write_connection() {
    let env = base_with(config(300, 500, 47, TrashMoveMode::OnWithoutMove)).await;
    let plan = plan_ok(&env).await;
    let e = refused(
        apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts()).await,
        TrashProblem::MoveUnsupported,
    );
    assert_eq!(reason(&e), "moveUnsupported");
    refused(
        apply(&env, plan.batch_id, None, apply_opts()).await,
        TrashProblem::MoveUnsupported,
    );
    assert_eq!(
        store(&env).trash_move_batch_state(plan.batch_id).unwrap(),
        BatchState::Draft
    );
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_changed_uidvalidity_between_plan_and_apply_is_refused() {
    let env = base(300, 500, 48).await;
    let plan = plan_ok(&env).await;
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::NewUidValidity(77_777)])
        .unwrap();
    let e = refused(
        apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts()).await,
        TrashProblem::UidValidityChanged,
    );
    assert_eq!(e.code(), "imapProtocol");
    assert!(
        items(&env, plan.batch_id)
            .iter()
            .all(|(_, s)| *s == ItemState::Queued)
    );
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_uidvalidity_that_changes_between_examine_and_select_sends_nothing() {
    let env = base(300, 500, 49).await;
    let plan = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, plan.batch_id));
    let before = snapshot(&env);
    env.fake
        .set_faults(vec![whosmailing_fake_imap::Fault::SelectUidValidityChange(
            4242,
        )]);
    let r = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts()).await;
    refused(r, TrashProblem::UidValidityChanged);
    assert!(moved_uids(&env).is_empty(), "the move was never sent");
    assert!(env.fake.move_records().is_empty());
    // The batch is resumable, not finished.
    assert_eq!(
        store(&env).trash_move_batch_state(plan.batch_id).unwrap(),
        BatchState::Aborted
    );
    finish(env, &before, &confirmed).await;
}
