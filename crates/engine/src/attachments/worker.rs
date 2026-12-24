//! The structure fetch of one connection (spec 06 section 8.3), the only caller of
//! `ReadOnlySession::uid_fetch_structure` (invariant I31).
//!
//! The connection loop is the scan's (`scan/worker.rs`: connect with a fresh token, `EXAMINE`, recycle, AIMD,
//! throttle, reconnect, budget); this file adds what is specific to a window of the pass: building a
//! `RowResult` per answered row, handing a complete window to the writer, and the bisection of a window whose
//! response exceeded the framer's caps (D21).

use std::ops::ControlFlow;
use std::sync::PoisonError;

use tokio::sync::mpsc::Permit;
use whosmailing_imap::{ImapError, Structure, UidRange};

use super::policy::summarize;
use super::{AttachBatch, AttachWork, MAX_OVERSIZED_ROWS, MAX_WINDOW_SPLITS, RowResult};
use crate::error::EngineError;
use crate::scan::{Chunk, Step, Worker, WriterMsg};

/// The row the pass records for one answered structure: a summary (not yet clamped to the row's size, the
/// writer does it where it knows the row) or, for a structure the parser could not read, an unreadable row.
fn result_of(structure: Structure<'_>) -> RowResult {
    match structure {
        Structure::Parsed(parts) => RowResult::Summary(summarize(parts, u32::MAX)),
        _ => RowResult::Unreadable { oversized: false },
    }
}

impl Worker {
    /// Fetches the structures of `chunk`; `slot` is the writer's room for its batch.
    pub(crate) async fn fetch_structure(
        &mut self,
        chunk: Chunk,
        range: UidRange,
        estimate: u64,
        slot: Permit<'_, WriterMsg>,
        work: &AttachWork,
    ) -> Step {
        let ctx = self.ctx();
        let expected = work.expected(chunk);
        let mut rows: Vec<(u32, RowResult)> = Vec::new();
        if rows.try_reserve_exact(expected.len()).is_err() {
            drop(slot);
            self.give_back(chunk, estimate);
            ctx.run
                .fail(EngineError::Store(whosmailing_store::StoreError::Io(
                    std::io::Error::from(std::io::ErrorKind::OutOfMemory),
                )));
            return Step::Exit(crate::scan::WorkerExit::Halted);
        }
        let Some(live) = self.live.as_mut() else {
            drop(slot);
            self.give_back(chunk, estimate);
            return Step::Continue;
        };
        let before = live.session.bytes_received();
        let outcome = tokio::select! {
            biased;
            () = ctx.run.halt.cancelled() => None,
            r = tokio::time::timeout(ctx.timeouts.fetch_total, live.session.uid_fetch_structure(range, |m| {
                // The reader already refuses UIDs outside the range and out of order; a UID the worklist does
                // not hold (a row that is already scanned, a gap) is not ours to record.
                if expected.binary_search(&m.uid).is_ok() {
                    rows.push((m.uid, result_of(m.structure)));
                }
                ControlFlow::Continue(())
            })) => Some(r.unwrap_or(Err(ImapError::Timeout { op: "command" }))),
        };
        let bytes = live.session.bytes_received().saturating_sub(before);
        match outcome {
            Some(Ok(_)) => {
                self.complete_structure(chunk, estimate, rows, expected.len(), bytes, slot, work)
                    .await
            }
            other => {
                drop(slot);
                self.fetch_failed(chunk, estimate, bytes, other).await
            }
        }
    }

    /// The window was fetched: hand it to the writer through its reserved `slot`, then count it as completed.
    #[allow(clippy::too_many_arguments)]
    async fn complete_structure(
        &mut self,
        chunk: Chunk,
        estimate: u64,
        rows: Vec<(u32, RowResult)>,
        expected: usize,
        bytes: u64,
        slot: Permit<'_, WriterMsg>,
        work: &AttachWork,
    ) -> Step {
        let ctx = self.ctx();
        {
            let mut budget = ctx.budget.lock().unwrap_or_else(PoisonError::into_inner);
            budget.release(estimate);
            budget.credit(bytes);
            budget.observe_chunk(rows.len() as u64, bytes);
        }
        let absent = u32::try_from(expected.saturating_sub(rows.len())).unwrap_or(u32::MAX);
        let batch = AttachBatch {
            lo: chunk.lo,
            hi: chunk.hi,
            rows,
            bytes,
            absent,
        };
        slot.send(WriterMsg::Attachments(batch));
        work.clear_split(chunk.lo);
        ctx.queue.complete(chunk);
        ctx.throttle.on_chunk_completed();
        self.failures = 0;
        Step::Continue
    }

    /// A window's response was over the framer's caps (spec 06 D21). The connection is already dropped; the next
    /// window reconnects at once (no backoff, not a failure of the connection).
    ///
    /// - After [`MAX_OVERSIZED_ROWS`] oversized rows or [`MAX_WINDOW_SPLITS`] bisection steps in this run it is
    ///   an ordinary failure (four attempts, then
    ///   the window is given up).
    /// - A window of one expected row is recorded oversized (scanned, empty) only when its range is exactly that
    ///   UID: the request that failed was then `UID FETCH uid:uid`, so the failure is that row's own. A wider
    ///   range (an already-scanned UID inside it may be the one that is too large) is first narrowed to
    ///   `uid:uid` and fetched again (S6-1).
    /// - A window of `n > 1` rows is split after its median expected UID, and each half's range is cut to its
    ///   own first and last expected UID, so no half covers a UID the worklist does not hold at its edges. Both
    ///   halves go to the front of the queue with fresh attempts.
    ///
    /// Worst case for one oversized row in a window of `W` rows: `ceil(log2 W)` splits, each costing two
    /// requests, plus the first request and at most one narrowing request: `2 + 2 * ceil(log2 W)`. The cap of
    /// [`MAX_OVERSIZED_ROWS`] rows per run is unchanged.
    pub(crate) async fn too_large(&mut self, chunk: Chunk) -> Step {
        let ctx = self.ctx();
        let Some(work) = ctx.attach.clone() else {
            return Step::Continue;
        };
        if work.oversized_rows() >= MAX_OVERSIZED_ROWS || work.splits_made() >= MAX_WINDOW_SPLITS {
            return self
                .chunk_failed(chunk, EngineError::Imap(ImapError::TooLarge("response")))
                .await;
        }
        let expected = work.expected(chunk);
        let n = expected.len();
        if n == 1 {
            let Some(&uid) = expected.first() else {
                return Step::Continue;
            };
            if chunk.lo != uid || chunk.hi != uid {
                let alone = Chunk { lo: uid, hi: uid };
                work.add_split();
                work.mark_split(alone.lo);
                ctx.queue.narrow(chunk, alone);
                return Step::Continue;
            }
        }
        if n <= 1 {
            let rows = expected
                .iter()
                .map(|&uid| (uid, RowResult::Unreadable { oversized: true }))
                .collect();
            if n == 1 {
                work.add_oversized();
            }
            let batch = AttachBatch {
                lo: chunk.lo,
                hi: chunk.hi,
                rows,
                bytes: 0,
                absent: 0,
            };
            // The failed attempt's bytes were counted by the caller (`send_usage`); the window's own are 0.
            if ctx.tx.send(WriterMsg::Attachments(batch)).await.is_err() {
                ctx.run.fail(EngineError::Internal(
                    "the writer stopped before the scan ended",
                ));
                return Step::Exit(crate::scan::WorkerExit::Halted);
            }
            work.clear_split(chunk.lo);
            ctx.queue.complete(chunk);
            ctx.throttle.on_chunk_completed();
            return Step::Continue;
        }
        let cut = (n - 1) / 2;
        let (Some(&first_lo), Some(&mid), Some(&second_lo), Some(&last)) = (
            expected.first(),
            expected.get(cut),
            expected.get(cut + 1),
            expected.last(),
        ) else {
            return Step::Continue;
        };
        let first = Chunk {
            lo: first_lo,
            hi: mid,
        };
        let second = Chunk {
            lo: second_lo,
            hi: last,
        };
        work.add_split();
        work.mark_split(first.lo);
        work.mark_split(second.lo);
        ctx.queue.split(chunk, first, second);
        ctx.run.progress.attach_window_split();
        Step::Continue
    }
}
