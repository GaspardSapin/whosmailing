//! The incremental part of a run (spec `docs/specs/05-sync.md` section 7): which kind of run, then the stages.
//!
//! Pure parts: `decide` (the run-kind table), `windows`, `diff` (the deletion arithmetic and the totals check)
//! and `update` (`RowUpdate`, `merge_flags`). Stages: `conn` (the one sync connection), `changes`, `deletions`,
//! `recover`. The new-mail stage is the step-4 pipeline (`scan/worker.rs`); [`run_stages`] runs the two others
//! once the workers are done.

mod changes;
mod conn;
mod decide;
mod deletions;
mod diff;
mod recover;
mod update;
mod windows;

use std::sync::{Arc, RwLock};

use whosmailing_bridge::SyncStage;
use whosmailing_model::Model;

use crate::error::EngineError;
use crate::scan::{WorkerCtx, WriterMsg};

pub(crate) use conn::{Cmd, Outcome, Stats, SyncConn};
pub(crate) use decide::{DecideInput, Decision, Since, SyncPlan, decide};
pub(crate) use diff::{
    compaction_due, diff_window, live_count, live_uids, local_window, tombstone_uids, totals_agree,
};
pub(crate) use update::RowUpdate;
pub(crate) use windows::{
    changes_reserve, changes_windows, recovery_ranges, recovery_reserve, search_reserve,
    search_windows,
};

/// Attempts at one window before it is given up (spec 05 section 7.4 step 3). A throttled answer is not an
/// attempt.
const WINDOW_ATTEMPTS: u32 = 3;

/// Everything the stages of one sync need.
pub(crate) struct SyncRun {
    /// The worker context of the run: connection options, throttle, budget, writer channel, counters of `T0`.
    pub ctx: Arc<WorkerCtx>,
    /// The live model, read for the local UIDs.
    pub model: Arc<RwLock<Model>>,
    /// The mailbox id (`src`) of All Mail.
    pub mailbox: u16,
    /// The decision.
    pub plan: SyncPlan,
    /// `HIGHESTMODSEQ` of the control `EXAMINE`: what the commit writes.
    pub highest: u64,
    /// `--verify`: search even when the counts agree.
    pub verify: bool,
    /// UIDs per changes window.
    pub changes_window: u32,
    /// UIDs per search window.
    pub search_window: u32,
    /// Live rows of the mailbox when the run started (the cap on change responses).
    pub local_rows: u64,
}

/// How a stage ended.
pub(crate) enum StageResult {
    /// The stage ran to its end; `true` when nothing was given up.
    Done(bool),
    /// The run was stopped or failed: nothing more is sent. The reason is in `RunShared`.
    Halted,
}

/// How [`run_stages`] ended.
pub(crate) enum StagesEnd {
    /// Both stages ran; `complete` is `true` when nothing was given up.
    Finished { complete: bool },
    /// The run was stopped or failed.
    Halted,
}

/// How one windowed command ended after its attempts.
pub(crate) enum Window {
    /// The answer is in the caller's vector.
    Done(Stats),
    /// Three attempts failed: the window is given up.
    GaveUp,
    /// The run was stopped or failed.
    Halted,
}

/// Runs `cmd` up to [`WINDOW_ATTEMPTS`] times.
pub(crate) async fn attempt(conn: &mut SyncConn, reserve: u64, cmd: &mut Cmd<'_>) -> Window {
    for _ in 0..WINDOW_ATTEMPTS {
        match conn.run(reserve, cmd).await {
            Outcome::Done(stats) => return Window::Done(stats),
            Outcome::Failed => {}
            Outcome::Halted => return Window::Halted,
        }
    }
    Window::GaveUp
}

/// Sends a message to the writer. `false` (and the run failed) when the writer is gone.
pub(crate) async fn send(run: &SyncRun, msg: WriterMsg) -> bool {
    if run.ctx.tx.send(msg).await.is_ok() {
        return true;
    }
    run.ctx.run.fail(EngineError::Internal(
        "the writer stopped before the sync ended",
    ));
    false
}

/// Waits until the writer has applied everything sent before. `false` when the run was halted meanwhile.
///
/// The changes stage waits after each window, so that at most one batch of updates is queued or being built
/// (the bytes a hostile server can make the engine hold stay bounded: spec 05 I22, security finding S5-2).
pub(crate) async fn flush(run: &SyncRun) -> bool {
    let (reply, wait) = tokio::sync::oneshot::channel();
    if !send(run, WriterMsg::Flush(reply)).await {
        return false;
    }
    wait.await.is_ok() && !run.ctx.run.halt.is_cancelled()
}

/// Stages 2 and 3 of a sync, on one connection (spec 05 D11), after the tail was fetched.
///
/// The changes are read unless the server's base equals the stored one (nothing changed); the deletions stage
/// decides by its own gate. Output: [`StagesEnd`].
pub(crate) async fn run_stages(run: &SyncRun) -> StagesEnd {
    let mut conn = SyncConn::new(Arc::clone(&run.ctx));
    let progress = &run.ctx.run.progress;
    let mut complete = true;
    let unchanged = run.plan.since == Since::Base(run.highest);
    if !unchanged && run.plan.known_hi > 0 {
        progress.set_stage(SyncStage::Changes);
        match changes::run(run, &mut conn).await {
            StageResult::Done(ok) => complete &= ok,
            StageResult::Halted => {
                conn.close(false).await;
                return StagesEnd::Halted;
            }
        }
    }
    match deletions::run(run, &mut conn).await {
        StageResult::Done(ok) => complete &= ok,
        StageResult::Halted => {
            conn.close(false).await;
            return StagesEnd::Halted;
        }
    }
    conn.close(true).await;
    StagesEnd::Finished { complete }
}
