//! Stage 2, changes (spec 05 section 7.4): `CHANGEDSINCE` over windows of 100,000 UIDs on the sync connection,
//! each answer sent to the writer as one batch of `RowUpdate`s. A window that fails three times is given up:
//! the run then ends `done` with `complete: false` and the base does not advance.

use crate::scan::WriterMsg;
use crate::sync::conn::{Cmd, SyncConn};
use crate::sync::{
    StageResult, SyncRun, Window, attempt, changes_reserve, changes_windows, flush, send,
};
use whosmailing_imap::UidRange;

/// Most change responses of a run beyond `4 x` the local rows (spec 05 I22).
const RESPONSE_SLACK: u64 = 10_000;
/// A response per local row, four times over, bounds what a hostile server may make the engine hold.
const RESPONSES_PER_ROW: u64 = 4;

/// Runs the stage. Output: `Done(true)` when every window was read, `Done(false)` when one was given up or the
/// response cap was hit, `Halted` when the run stopped or failed.
pub(super) async fn run(run: &SyncRun, conn: &mut SyncConn) -> StageResult {
    let progress = &run.ctx.run.progress;
    let Ok(windows) = changes_windows(run.plan.known_hi, run.changes_window) else {
        return StageResult::Done(false);
    };
    progress.add_units(windows.len() as u64);
    let since = run.plan.since.changedsince();
    let cap = usize::try_from(
        run.local_rows
            .saturating_mul(RESPONSES_PER_ROW)
            .saturating_add(RESPONSE_SLACK),
    )
    .unwrap_or(usize::MAX);
    let mut complete = true;
    let mut responses = 0usize;
    let mut mean: Option<u64> = None;
    let mut updates = Vec::new();
    for (lo, hi) in windows {
        let Some(range) = UidRange::new(lo, hi) else {
            complete = false;
            progress.unit_done();
            continue;
        };
        let reserve = changes_reserve(mean);
        let mut cmd = Cmd::Changes {
            range,
            since,
            out: &mut updates,
            cap: cap.saturating_sub(responses),
        };
        match attempt(conn, reserve, &mut cmd).await {
            Window::Done(stats) => {
                mean = Some(mean.map_or(stats.bytes, |m| (m + stats.bytes) / 2));
                progress.add_dropped_labels(u64::from(stats.dropped_labels));
                if stats.skipped > 0 {
                    // A response the reader could not use may have been a change: it is read again next run,
                    // so the base must not advance.
                    complete = false;
                    progress.add_changes_skipped(u64::from(stats.skipped));
                }
                responses = responses.saturating_add(updates.len());
                if !updates.is_empty()
                    && !send(run, WriterMsg::Updates(std::mem::take(&mut updates))).await
                {
                    return StageResult::Halted;
                }
                // One window at a time in memory: the writer applies this batch before the next is read.
                if !flush(run).await {
                    return StageResult::Halted;
                }
            }
            Window::GaveUp => {
                complete = false;
                progress.add_changes_skipped(1);
            }
            Window::Halted => return StageResult::Halted,
        }
        progress.unit_done();
    }
    StageResult::Done(complete)
}
