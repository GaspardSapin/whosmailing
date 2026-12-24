//! The verification stage: a message that is not the planned one stops the run before anything is written.

use whosmailing_engine::{EngineError, TrashProblem};
use whosmailing_fake_imap::{Fault, IdsPoison};
use whosmailing_store::{BatchState, ItemState};

use crate::rig::*;

#[tokio::test]
async fn a_mismatching_message_id_aborts_before_any_write() {
    let env = base(500, 800, 31).await;
    let plan = plan_ok(&env).await;
    env.fake
        .set_faults(vec![Fault::IdsPoison(IdsPoison::WrongMsgId)]);
    let result = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts()).await;
    match &result {
        Err(e @ EngineError::Trash(TrashProblem::VerifyMismatch)) => {
            assert_eq!(e.code(), "imapProtocol");
        }
        other => panic!("{other:?}"),
    }
    // The run failed in the verification: no SELECT, no MOVE, the Draft is still a Draft, nothing was classified.
    assert_eq!(
        store(&env).trash_move_batch_state(plan.batch_id).unwrap(),
        BatchState::Draft
    );
    assert!(
        items(&env, plan.batch_id)
            .iter()
            .all(|(_, s)| *s == ItemState::Queued)
    );
    let status = env.engine.scan_status();
    assert_eq!(status.phase, whosmailing_engine::ScanPhase::Failed);
    assert_eq!(
        status.error.as_ref().map(|e| e.code.as_str()),
        Some("imapProtocol")
    );
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_garbled_answer_is_never_read_as_a_verified_message() {
    let env = base(300, 500, 32).await;
    for poison in [IdsPoison::NoMsgId, IdsPoison::Garbage, IdsPoison::HugeMsgId] {
        let plan = plan_ok(&env).await;
        env.fake.set_faults(vec![Fault::IdsPoison(poison)]);
        // A response that cannot be read is skipped, so its item reads as absent; a protocol error is an
        // error. Either way nothing is verified.
        if let Ok(report) = apply(&env, plan.batch_id, None, apply_opts()).await {
            assert_eq!(verify_report(&report).verified, 0, "{poison:?}");
        }
        env.fake.set_faults(Vec::new());
    }
    finish_read_only(env).await;
}
