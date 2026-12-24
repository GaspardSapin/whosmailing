//! A Trash move move on an app-password account (spec 09 I66, I76): the password is refused in the middle of a
//! run, the journal stays coherent and the same request finishes the job once a working password is saved.
//! The fake's own oracles (`assert_trash_moves_only`, `assert_conservation`) end every test.

use whosmailing_auth::AppPassword;
use whosmailing_engine::ScanPhase;
use whosmailing_fake_imap::{FAKE_APP_PASSWORD, Fault};
use whosmailing_store::{BatchState, ItemState};

use crate::rig::*;

/// A signed-in (app password, no OAuth client) rig whose first scan is complete.
async fn base_password(exists: u32, uid_next: u32, seed: u64) -> Env {
    let cfg = config(
        exists,
        uid_next,
        seed,
        whosmailing_fake_imap::TrashMoveMode::On,
    )
    .app_passwords(true);
    let env = env_with(cfg, |c| c.client = None).await;
    sign_in(&env).await;
    let report = scan(&env, opts()).await.expect("the first scan");
    assert!(report.summary.complete);
    env
}

async fn sign_in(env: &Env) {
    let password = AppPassword::parse(FAKE_APP_PASSWORD).expect("the fake's password");
    env.engine
        .start_app_password_login(EMAIL, password, no_browser())
        .await
        .expect("start")
        .wait()
        .await
        .expect("login");
}

#[tokio::test]
async fn a_move_on_an_app_password_account_works_and_asks_for_no_token() {
    let env = base_password(600, 900, 21).await;
    let plan = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, plan.batch_id));
    let before = snapshot(&env);
    let report = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
        .await
        .expect("the move");
    assert_eq!(summary(&report).moved, plan.count);
    assert_eq!(posts(&env.fake, "/token"), 0);
    env.fake.assert_secret_not_logged(FAKE_APP_PASSWORD);
    env.fake.assert_plain_only_after_capability();
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_password_refused_in_the_middle_of_a_move_stops_it_and_the_rerun_finishes() {
    let env = base_password(1200, 1600, 61).await;
    let plan = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, plan.batch_id));
    let before = snapshot(&env);
    // The read connection and the write connection authenticate; every later authentication is refused, which
    // is the observation of the first slice.
    env.fake.set_faults(vec![Fault::AppPasswordRevokedAfter(2)]);
    let attempts_before = env.fake.auth_attempts();
    let result = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts()).await;
    assert_eq!(code(&result), "appPasswordRejected");
    assert_eq!(env.engine.scan_status().phase, ScanPhase::Failed);
    // One refusal, one attempt: the gate closed and nothing was sent after it.
    let after_refusal = env.fake.auth_attempts();
    assert!(
        after_refusal - attempts_before <= 4,
        "{}",
        after_refusal - attempts_before
    );
    // The journal holds what was sent and not observed, never a state that claims more.
    let sending = in_state(&env, plan.batch_id, ItemState::Sending).len();
    assert!(
        sending > 0,
        "the slice that was sent and not observed stays Sending"
    );
    let moved = in_state(&env, plan.batch_id, ItemState::Moved).len();
    let queued = in_state(&env, plan.batch_id, ItemState::Queued).len();
    let failed = in_state(&env, plan.batch_id, ItemState::Failed).len();
    assert_eq!(
        moved + sending + queued + failed,
        confirmed.len(),
        "no item is lost from the journal"
    );
    // Nothing more is tried while the gate is closed.
    let again = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts()).await;
    assert_eq!(code(&again), "appPasswordRejected");
    assert_eq!(env.fake.auth_attempts(), after_refusal);

    // A working password is saved: the rerun observes the slice first, then finishes.
    env.fake.set_faults(Vec::new());
    sign_in(&env).await;
    let report = apply(&env, plan.batch_id, Some(&plan.confirm_code), apply_opts())
        .await
        .expect("the rerun");
    let s = summary(&report);
    assert_eq!(s.moved, plan.count);
    assert_eq!(
        store(&env).trash_move_batch_state(plan.batch_id).unwrap(),
        BatchState::Done
    );
    finish(env, &before, &confirmed).await;
}
