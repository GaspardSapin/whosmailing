//! Stage 3, deletions (spec 05 section 7.5 and D3, D10, I18): the count gate, the windowed `UID SEARCH`, the
//! totals check that guards every local deletion, the removals and the recovery of what the database lacks.
//!
//! Nothing is deleted or recovered unless every window was read and the number of UIDs Gmail listed agrees
//! with its own `EXISTS` (`totals_agree`); a disagreement fails the run `SyncInconsistent` with nothing of this
//! stage applied.

use crate::scan::{MAX_WINDOW, REMOVAL_BATCH, ScanProblem, WriterMsg};
use crate::sync::conn::{Cmd, SyncConn};
use crate::sync::{
    StageResult, SyncRun, Window, attempt, diff_window, flush, live_count, live_uids, local_window,
    recover, recovery_ranges, search_reserve, search_windows, send, totals_agree,
};
use whosmailing_imap::UidRange;

/// Most messages recovered by one run (spec 05 D17); the rest is read by the next run.
const MAX_RECOVERED: usize = 10_000;

/// Runs the stage. Output: `Done(true)` when the gate said nothing is gone or everything was applied,
/// `Done(false)` when a window or a recovery range was given up or the recovery cap was hit, `Halted` when the
/// run stopped or failed (`SyncInconsistent` included).
pub(super) async fn run(run: &SyncRun, conn: &mut SyncConn) -> StageResult {
    let ctx = &run.ctx;
    let progress = &ctx.run.progress;
    // The gate compares with the model after the tail and the updates are in.
    if !flush(run).await {
        return StageResult::Halted;
    }
    let local = match run.model.read() {
        Ok(model) => live_count(&model, run.mailbox),
        Err(_) => {
            ctx.run.fail(crate::error::EngineError::Internal(
                "the live model lock was poisoned",
            ));
            return StageResult::Halted;
        }
    };
    if local == u64::from(ctx.exists) && !run.verify {
        return StageResult::Done(true);
    }
    progress.set_stage(whosmailing_bridge::SyncStage::Deletions);

    let local_uids = match run.model.read() {
        Ok(model) => live_uids(&model, run.mailbox),
        Err(_) => Err(crate::error::EngineError::Internal(
            "the live model lock was poisoned",
        )),
    };
    let local_uids = match local_uids {
        Ok(uids) => uids,
        Err(error) => {
            ctx.run.fail(error);
            return StageResult::Halted;
        }
    };
    let Ok(windows) = search_windows(ctx.uid_next, run.search_window) else {
        return StageResult::Done(false);
    };
    progress.add_units(windows.len() as u64);

    let mut out: Vec<u32> = Vec::new();
    let mut deleted: Vec<u32> = Vec::new();
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    let mut recovering = 0usize;
    let mut complete = true;
    let mut server_total = 0u64;
    for (lo, hi) in windows {
        let Some(range) = UidRange::new(lo, hi) else {
            progress.add_changes_skipped(1);
            return StageResult::Done(false);
        };
        let mut cmd = Cmd::Search {
            range,
            out: &mut out,
        };
        match attempt(conn, search_reserve(lo, hi), &mut cmd).await {
            Window::Done(_) => {
                let mut missing: Vec<u32> = Vec::new();
                diff_window(
                    local_window(&local_uids, lo, hi),
                    &out,
                    &mut deleted,
                    &mut missing,
                );
                server_total = server_total.saturating_add(out.len() as u64);
                let room = MAX_RECOVERED.saturating_sub(recovering);
                if missing.len() > room {
                    missing.truncate(room);
                    complete = false;
                }
                recovering += missing.len();
                ranges.extend(recovery_ranges(&missing, &out, MAX_WINDOW));
            }
            Window::GaveUp => {
                // One failed window: the list is incomplete, so nothing may be deleted or recovered.
                progress.add_changes_skipped(1);
                return StageResult::Done(false);
            }
            Window::Halted => return StageResult::Halted,
        }
        progress.unit_done();
    }
    if !totals_agree(server_total, ctx.exists) {
        ctx.run.fail(ScanProblem::SyncInconsistent.into());
        return StageResult::Halted;
    }
    // The one hook of step 7: the removals.
    for batch in deleted.chunks(REMOVAL_BATCH) {
        if !send(run, WriterMsg::Removals(batch.to_vec())).await {
            return StageResult::Halted;
        }
    }
    match recover::run(run, conn, &ranges).await {
        StageResult::Done(ok) => StageResult::Done(complete && ok),
        StageResult::Halted => StageResult::Halted,
    }
}
