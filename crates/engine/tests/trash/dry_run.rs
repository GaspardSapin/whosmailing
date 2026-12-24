//! The dry run (spec 07 D6, I37): the verification only, nothing written anywhere.

use whosmailing_bridge::{ScanKind, TrashStage};
use whosmailing_engine::ScanPhase;
use whosmailing_store::{BatchState, ItemState};

use crate::rig::*;

#[tokio::test]
async fn a_dry_run_verifies_and_writes_nothing() {
    let env = base(600, 900, 11).await;
    let plan = plan_ok(&env).await;
    let before_db = (db_rows(&env), store(&env).mailbox_state(0).unwrap());
    let stored_before = (
        store(&env).trash_move_rule_json(plan.batch_id).unwrap(),
        items(&env, plan.batch_id),
    );

    let report = apply(&env, plan.batch_id, None, apply_opts())
        .await
        .expect("a dry run");
    assert_eq!(report.status.kind, ScanKind::Trash);
    assert_eq!(report.status.phase, ScanPhase::Done);
    let run = report.status.trash.clone().expect("run status");
    assert!(run.dry_run);
    assert_eq!(run.batch_id, plan.batch_id);
    assert_eq!(run.stage, TrashStage::Verifying);
    assert_eq!((run.moved, run.moves_sent), (0, 0));

    let v = verify_report(&report);
    assert_eq!(
        v.verified, plan.count,
        "nothing changed on Gmail since the plan"
    );
    assert_eq!(v.verified_bytes, plan.bytes);
    assert_eq!((v.gone, v.protected, v.checked), (0, 0, plan.count));
    assert_eq!(v.confirm_code, plan.confirm_code);
    assert!(!v.sample.is_empty() && v.sample.len() <= 10);
    assert!(v.sample.windows(2).all(|w| w[0].size >= w[1].size));
    assert_eq!(run.outcome.as_ref(), report.summary.trash.as_ref());

    // The Draft stays a Draft, every item stays queued, the database is as it was.
    let s = store(&env);
    assert_eq!(
        s.trash_move_batch_state(plan.batch_id).unwrap(),
        BatchState::Draft
    );
    assert_eq!(
        (
            s.trash_move_rule_json(plan.batch_id).unwrap(),
            items(&env, plan.batch_id)
        ),
        stored_before,
        "the record and the list are as the plan left them"
    );
    assert!(
        items(&env, plan.batch_id)
            .iter()
            .all(|(_, st)| *st == ItemState::Queued)
    );
    assert_eq!((db_rows(&env), s.mailbox_state(0).unwrap()), before_db);
    // Gmail saw reads only: no SELECT, no MOVE.
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_dry_run_can_be_repeated_and_still_confirms() {
    let env = base(400, 600, 12).await;
    let plan = plan_ok(&env).await;
    for _ in 0..2 {
        let report = apply(&env, plan.batch_id, None, apply_opts())
            .await
            .unwrap();
        assert_eq!(verify_report(&report).confirm_code, plan.confirm_code);
    }
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_dry_run_sees_what_gmail_changed_since_the_plan() {
    let env = base(500, 800, 13).await;
    let plan = plan_ok(&env).await;
    let uids = uids_of(&items(&env, plan.batch_id));
    let (gone, starred) = (uids[0], uids[1]);
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &[
                whosmailing_fake_imap::Mutation::Delete(gone),
                whosmailing_fake_imap::Mutation::SetFlagged(starred, true),
            ],
        )
        .unwrap();
    let report = apply(&env, plan.batch_id, None, apply_opts())
        .await
        .unwrap();
    let v = verify_report(&report);
    assert_eq!((v.gone, v.protected, v.verified), (1, 1, plan.count - 2));
    // The dry run recorded none of it.
    assert!(in_state(&env, plan.batch_id, ItemState::Gone).is_empty());
    finish_read_only(env).await;
}
