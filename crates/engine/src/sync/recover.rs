//! Stage 3b, recovery (spec 05 section 7.5 step 6 and D17): the messages Gmail lists and the database lacks are
//! fetched with the step-4 header command, ranges of consecutive listed UIDs at a time, and handed to the
//! writer as `Recovered` batches (appended and persisted, no chunk mark).

use whosmailing_imap::UidRange;

use crate::scan::{RecoveredBatch, WriterMsg};
use crate::sync::conn::{Cmd, SyncConn};
use crate::sync::{StageResult, SyncRun, Window, attempt, recovery_reserve, send};

/// Fetches `ranges` (inclusive UID pairs, each at most 10,000 UIDs wide). Output: `Done(true)` when every range
/// was read, `Done(false)` when one was given up, `Halted` when the run stopped or failed.
pub(super) async fn run(run: &SyncRun, conn: &mut SyncConn, ranges: &[(u32, u32)]) -> StageResult {
    let progress = &run.ctx.run.progress;
    let mut complete = true;
    let mut rows = Vec::new();
    for &(lo, hi) in ranges {
        let Some(range) = UidRange::new(lo, hi) else {
            complete = false;
            continue;
        };
        let reserve = recovery_reserve(u64::from(hi - lo) + 1);
        let mut cmd = Cmd::Headers {
            range,
            out: &mut rows,
        };
        match attempt(conn, reserve, &mut cmd).await {
            Window::Done(stats) => {
                let row_labels: u32 = rows.iter().map(|r| r.dropped_labels).sum();
                let batch = RecoveredBatch {
                    rows: std::mem::take(&mut rows),
                    skipped: stats.skipped,
                    dropped_labels: stats.dropped_labels.saturating_add(row_labels),
                };
                if !send(run, WriterMsg::Recovered(batch)).await {
                    return StageResult::Halted;
                }
            }
            Window::GaveUp => {
                complete = false;
                progress.add_changes_skipped(1);
            }
            Window::Halted => return StageResult::Halted,
        }
    }
    StageResult::Done(complete)
}
