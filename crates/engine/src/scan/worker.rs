//! One scan connection (spec `docs/specs/04-scan.md` sections 6.4 to 6.6): connect, `EXAMINE`, then pop a chunk,
//! `UID FETCH` it, build the rows and hand the complete chunk to the writer; reconnect after a failure, recycle
//! the connection when it is old, park while the AIMD gate is below this worker, wait for a throttle backoff.
//!
//! A worker never panics and never leaves a chunk behind: every popped chunk is completed, requeued or given up.

use std::ops::ControlFlow;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio::sync::mpsc::Permit;
use tokio_util::sync::CancellationToken;
use whosmailing_auth::{AccountEmail, AuthError};
use whosmailing_imap::{FetchSummary, ImapError, MailboxInfo, ReadOnlySession, UidRange};

use super::ScanTimeouts;
use super::plan::{SplitMix64, expected_messages};
use super::queue::{Chunk, Requeued, WorkQueue};
use super::quota::{DailyBudget, Reserve, day_of};
use super::row::{ScanRow, build_row};
use super::throttle::{Throttle, ThrottleDecision};
use super::writer::{ChunkBatch, WriterMsg};
use super::{RunShared, ScanProblem, ScanStopReason};
use crate::Shared;
use crate::attachments::AttachWork;
use crate::credentials::Refusal;
use crate::error::EngineError;

/// Consecutive failed (re)connections after which a worker retires.
pub(crate) const MAX_CONSECUTIVE_FAILURES: u32 = 5;
/// The reconnect wait stops doubling at this many times the base.
pub(crate) const MAX_RECONNECT_FACTOR: u32 = 16;
/// How often a parked or idle worker looks again.
pub(crate) const POLL: Duration = Duration::from_millis(50);
/// How long a clean logout may take before the socket is simply dropped.
pub(crate) const LOGOUT_BUDGET: Duration = Duration::from_secs(5);

/// What the workers share: the mailbox, the queue, the throttle, the budget, the writer's channel.
pub(crate) struct WorkerCtx {
    pub shared: Arc<Shared>,
    pub run: Arc<RunShared>,
    pub email: AccountEmail,
    pub account: u32,
    pub mailbox: MailboxInfo,
    pub uid_validity: u32,
    pub exists: u32,
    pub uid_next: u32,
    pub queue: Arc<WorkQueue>,
    pub throttle: Arc<Throttle>,
    pub budget: Arc<Mutex<DailyBudget>>,
    pub tx: mpsc::Sender<WriterMsg>,
    pub timeouts: ScanTimeouts,
    /// The connection options of the scan (its idle budget applied).
    pub imap: whosmailing_imap::ConnectOptions,
    pub clock: fn() -> i64,
    pub seed: u64,
    /// Workers holding a connection now.
    pub active: AtomicU8,
    /// Workers that gave up: the gate counts from the first one still alive.
    pub retired: AtomicU8,
    /// The worklist of an attachments pass (spec 06): when set, a popped window is fetched with
    /// `UID FETCH ... (UID BODYSTRUCTURE)` by `attachments/worker.rs` instead of the header fetch, and a window
    /// given up is counted, not written as a `scan_chunks` state (invariant I27).
    pub attach: Option<Arc<AttachWork>>,
}

/// How a worker ended.
pub(crate) enum WorkerExit {
    /// The queue is drained.
    Done,
    /// The scan was stopped (cancel, budget, throttling, a failure elsewhere).
    Halted,
    /// Too many consecutive failures: the worker gave up (its error went to `RunShared::retire`).
    Retired,
}

/// What to do after one chunk.
pub(crate) enum Step {
    Continue,
    Exit(WorkerExit),
}

pub(crate) struct Live {
    pub(crate) session: ReadOnlySession,
    pub(crate) opened: Instant,
}

/// One connection's loop state. The attachments pass (`attachments/worker.rs`) adds the structure fetch to it.
pub(crate) struct Worker {
    pub(crate) ctx: Arc<WorkerCtx>,
    index: u8,
    pub(crate) live: Option<Live>,
    pub(crate) failures: u32,
    rng: SplitMix64,
}

/// Runs worker `index` (0-based) to its end.
pub(crate) async fn run(ctx: Arc<WorkerCtx>, index: u8) -> WorkerExit {
    let seed = ctx.seed ^ (u64::from(index) + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut worker = Worker {
        ctx,
        index,
        live: None,
        failures: 0,
        rng: SplitMix64::new(seed),
    };
    let exit = worker.main_loop().await;
    worker.close(matches!(exit, WorkerExit::Done)).await;
    exit
}

/// `true` for the failures that no retry fixes: the grant is gone, the app password was refused or is gone, or
/// the engine is misconfigured.
pub(crate) fn is_fatal(error: &EngineError) -> bool {
    matches!(
        error,
        EngineError::Auth(AuthError::Revoked | AuthError::NotConfigured(_) | AuthError::Keyring(_))
            | EngineError::AppPasswordRejected
            | EngineError::AccountNotFound
            | EngineError::Internal(_)
    )
}

impl Worker {
    pub(crate) fn ctx(&self) -> Arc<WorkerCtx> {
        Arc::clone(&self.ctx)
    }

    pub(crate) fn halted(&self) -> bool {
        self.ctx.run.halt.is_cancelled()
    }

    /// Sleeps `d`, or until the scan is halted. `true` when it was halted.
    pub(crate) async fn pause(&self, d: Duration) -> bool {
        sleep_or(&self.ctx.run.halt, d).await
    }

    fn publish_connections(&self) {
        let c = &self.ctx;
        c.run
            .progress
            .set_connections(c.active.load(Ordering::Relaxed), c.throttle.target());
    }

    /// Closes the connection: `LOGOUT` after a normal end, a plain drop (the socket closes) otherwise.
    async fn close(&mut self, graceful: bool) {
        let Some(live) = self.live.take() else {
            return;
        };
        self.ctx.active.fetch_sub(1, Ordering::Relaxed);
        self.publish_connections();
        if graceful {
            // The answer to LOGOUT changes nothing: every chunk is already handed over.
            let _ = tokio::time::timeout(LOGOUT_BUDGET, live.session.logout()).await;
        }
    }

    async fn main_loop(&mut self) -> WorkerExit {
        let ctx = self.ctx();
        loop {
            if self.halted() {
                return WorkerExit::Halted;
            }
            let rank = self
                .index
                .saturating_sub(ctx.retired.load(Ordering::Relaxed));
            if !ctx.throttle.allows(rank) {
                if ctx.queue.is_drained() {
                    return WorkerExit::Done;
                }
                if self.pause(POLL).await {
                    return WorkerExit::Halted;
                }
                continue;
            }
            if let Some(wait) = ctx.throttle.remaining(Instant::now()) {
                if self.pause(wait).await {
                    return WorkerExit::Halted;
                }
                continue;
            }
            let Some(chunk) = ctx.queue.pop() else {
                if ctx.queue.is_drained() {
                    return WorkerExit::Done;
                }
                // Other chunks are in flight and may come back.
                if self.pause(POLL).await {
                    return WorkerExit::Halted;
                }
                continue;
            };
            if let Step::Exit(exit) = self.process(chunk).await {
                return exit;
            }
        }
    }

    /// Re-reads the day counter when the UTC day changed during the run (spec 04 section 6.5).
    async fn roll_day_if_needed(&self) {
        roll_day(&self.ctx).await;
    }

    /// Opens a connection: token, `EXAMINE`, `UIDVALIDITY` check.
    async fn connect(&mut self) -> Result<(), EngineError> {
        let ctx = self.ctx();
        let mut session = ctx.shared.connect_imap_with(&ctx.email, ctx.imap).await?;
        let status = session.examine(&ctx.mailbox).await?;
        if status.uid_validity != ctx.uid_validity {
            return Err(ScanProblem::UidValidityChanged.into());
        }
        self.send_usage(session.bytes_received()).await;
        self.live = Some(Live {
            session,
            opened: Instant::now(),
        });
        self.ctx.active.fetch_add(1, Ordering::Relaxed);
        self.publish_connections();
        Ok(())
    }

    pub(crate) async fn send_usage(&self, bytes: u64) {
        if bytes == 0 {
            return;
        }
        self.ctx
            .budget
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .credit(bytes);
        // A closed channel means the writer failed: the failure is already recorded.
        let _ = self.ctx.tx.send(WriterMsg::Usage { bytes }).await;
    }

    /// Releases a reservation and puts the chunk back without counting an attempt.
    pub(crate) fn give_back(&self, chunk: Chunk, estimate: u64) {
        self.ctx
            .budget
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .release(estimate);
        self.ctx.queue.requeue(chunk, false);
    }

    /// The failure of a connection or a chunk: wait, then reconnect, or retire after five in a row.
    pub(crate) async fn after_failure(&mut self, error: EngineError) -> Step {
        let ctx = self.ctx();
        if is_fatal(&error) {
            ctx.run.fail(error);
            return Step::Exit(WorkerExit::Halted);
        }
        if matches!(error, EngineError::Imap(ImapError::ServerBye)) {
            ctx.throttle.on_too_many_connections();
        }
        self.failures += 1;
        if self.failures >= MAX_CONSECUTIVE_FAILURES {
            ctx.run.retire(error);
            ctx.retired.fetch_add(1, Ordering::Relaxed);
            return Step::Exit(WorkerExit::Retired);
        }
        let factor = (1u32 << (self.failures - 1)).min(MAX_RECONNECT_FACTOR);
        let wait = ctx.timeouts.reconnect_base.saturating_mul(factor);
        let jitter = self.rng.next_u64() % 501;
        let wait = wait + wait.mul_f64(jitter as f64 / 1_000.0);
        if self.pause(wait).await {
            return Step::Exit(WorkerExit::Halted);
        }
        Step::Continue
    }

    /// One popped chunk, from the budget check to the hand-over.
    async fn process(&mut self, chunk: Chunk) -> Step {
        let ctx = self.ctx();
        self.roll_day_if_needed().await;
        if self.halted() {
            ctx.queue.requeue(chunk, false);
            return Step::Exit(WorkerExit::Halted);
        }
        // The range first: a reversed or oversized window (a damaged row the store did not catch) never reaches
        // the arithmetic of the budget (spec 04 invariant I11).
        let Some(range) = UidRange::new(chunk.lo, chunk.hi) else {
            self.reject(chunk).await;
            return Step::Continue;
        };
        // The writer's slot is taken before the FETCH, not after it: when the writer is the bottleneck, a worker
        // waits here with nothing in memory instead of holding a complete batch in front of a full channel. Rows
        // waiting for the writer are then at most the channel's `2 × connections` batches, not `3 × connections + 1`
        // (spec 04 section 6.7). The permit is released on every path that does not hand a batch over.
        let slot = tokio::select! {
            biased;
            () = ctx.run.halt.cancelled() => None,
            slot = ctx.tx.reserve() => Some(slot),
        };
        let slot = match slot {
            None => {
                ctx.queue.requeue(chunk, false);
                return Step::Exit(WorkerExit::Halted);
            }
            Some(Err(_)) => {
                ctx.queue.requeue(chunk, false);
                ctx.run.fail(EngineError::Internal(
                    "the writer stopped before the scan ended",
                ));
                return Step::Exit(WorkerExit::Halted);
            }
            Some(Ok(slot)) => slot,
        };
        let window = range.hi() - range.lo() + 1;
        let estimate = match &ctx.attach {
            Some(work) => {
                let rows = u32::try_from(work.expected(chunk).len()).unwrap_or(u32::MAX);
                let budget = ctx.budget.lock().unwrap_or_else(PoisonError::into_inner);
                work.reserve_for(chunk, budget.estimate(rows))
            }
            None => {
                let budget = ctx.budget.lock().unwrap_or_else(PoisonError::into_inner);
                budget.estimate(expected_messages(window, ctx.exists, ctx.uid_next))
            }
        };
        let reserved = ctx
            .budget
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .reserve(estimate);
        match reserved {
            Reserve::Granted => {}
            Reserve::Wait => {
                drop(slot);
                ctx.queue.requeue(chunk, false);
                return if self.pause(POLL).await {
                    Step::Exit(WorkerExit::Halted)
                } else {
                    Step::Continue
                };
            }
            Reserve::Exhausted => {
                drop(slot);
                ctx.queue.requeue(chunk, false);
                ctx.run.stop(ScanStopReason::DailyBudget);
                return Step::Exit(WorkerExit::Halted);
            }
        }

        // A connection older than the limit is recycled between two chunks (decision D10).
        if self
            .live
            .as_ref()
            .is_some_and(|l| l.opened.elapsed() >= ctx.timeouts.connection_max_age)
        {
            self.close(true).await;
        }
        if self.live.is_none() {
            let connected = tokio::select! {
                biased;
                () = ctx.run.halt.cancelled() => None,
                r = self.connect() => Some(r),
            };
            match connected {
                None => {
                    drop(slot);
                    self.give_back(chunk, estimate);
                    return Step::Exit(WorkerExit::Halted);
                }
                Some(Err(error)) => {
                    drop(slot);
                    self.give_back(chunk, estimate);
                    return self.after_failure(error).await;
                }
                Some(Ok(())) => {}
            }
        }
        match ctx.attach.clone() {
            Some(work) => {
                self.fetch_structure(chunk, range, estimate, slot, &work)
                    .await
            }
            None => self.fetch(chunk, range, estimate, slot).await,
        }
    }

    /// Fetches the chunk; `slot` is the writer's room for its batch.
    async fn fetch(
        &mut self,
        chunk: Chunk,
        range: UidRange,
        estimate: u64,
        slot: Permit<'_, WriterMsg>,
    ) -> Step {
        let ctx = self.ctx();
        let max_rows = usize::try_from(range.hi() - range.lo() + 1).unwrap_or(usize::MAX);
        let mut rows: Vec<ScanRow> = Vec::new();
        let Some(live) = self.live.as_mut() else {
            drop(slot);
            self.give_back(chunk, estimate);
            return Step::Continue;
        };
        let before = live.session.bytes_received();
        let outcome = tokio::select! {
            biased;
            () = ctx.run.halt.cancelled() => None,
            // The whole command is bounded too (`ScanTimeouts::fetch_total`, spec 04 section 5.3): a server that
            // keeps trickling bytes under the idle limit cannot hold a connection for ever.
            r = tokio::time::timeout(ctx.timeouts.fetch_total, live.session.uid_fetch_headers(range, |m| {
                if rows.len() >= max_rows {
                    return ControlFlow::Break(());
                }
                rows.push(build_row(&m));
                ControlFlow::Continue(())
            })) => Some(r.unwrap_or(Err(ImapError::Timeout { op: "command" }))),
        };
        let bytes = live.session.bytes_received().saturating_sub(before);

        let outcome = match outcome {
            Some(Ok(summary))
                if rows.len() <= max_rows && summary.accepted as usize == rows.len() =>
            {
                return self
                    .complete(
                        chunk,
                        estimate,
                        rows,
                        bytes,
                        summary.skipped,
                        summary.dropped_labels,
                        slot,
                    )
                    .await;
            }
            other => other,
        };
        // No batch for the writer: its slot goes back before anything else is sent to it.
        drop(slot);
        self.fetch_failed(chunk, estimate, bytes, outcome).await
    }

    /// The end of a fetch that did not produce a complete batch (`None`: the run was halted; `Some(Ok)`: the
    /// callback cut the command short; `Some(Err)`: the command failed). Counts the bytes, releases the
    /// reservation and decides what happens to the chunk.
    pub(crate) async fn fetch_failed(
        &mut self,
        chunk: Chunk,
        estimate: u64,
        bytes: u64,
        outcome: Option<Result<FetchSummary, ImapError>>,
    ) -> Step {
        let ctx = self.ctx();
        match outcome {
            None => {
                // Halted mid-chunk: the connection is dropped at once, the bytes are still counted.
                self.send_usage(bytes).await;
                self.release(estimate);
                ctx.queue.requeue(chunk, false);
                self.drop_live();
                Step::Exit(WorkerExit::Halted)
            }
            Some(Ok(_)) => {
                // A callback that was cut short: the session is broken and the chunk is not complete.
                self.send_usage(bytes).await;
                self.release(estimate);
                self.drop_live();
                self.chunk_failed(
                    chunk,
                    EngineError::Imap(ImapError::Protocol("FETCH cut short")),
                )
                .await
            }
            Some(Err(ImapError::Throttled)) => {
                self.send_usage(bytes).await;
                self.give_back(chunk, estimate);
                let now = Instant::now();
                match ctx.throttle.on_throttled(now) {
                    ThrottleDecision::Wait(wait) => {
                        ctx.run.progress.set_backoff(wait, now);
                        self.publish_connections();
                        if self.pause(wait).await {
                            return Step::Exit(WorkerExit::Halted);
                        }
                        Step::Continue
                    }
                    ThrottleDecision::GiveUp => {
                        ctx.run.stop(ScanStopReason::Throttled);
                        Step::Exit(WorkerExit::Halted)
                    }
                }
            }
            Some(Err(ImapError::AuthRejected)) => {
                // The credentials are no longer valid. The seam decides: OAuth forgets the token and the next
                // connection gets a fresh one; an app password is never tried again, the run ends (I66).
                self.send_usage(bytes).await;
                self.give_back(chunk, estimate);
                self.drop_live();
                let error = match ctx.shared.refused(&ctx.email).await {
                    Refusal::Retry => EngineError::Imap(ImapError::AuthRejected),
                    Refusal::Stop => EngineError::AppPasswordRejected,
                };
                self.after_failure(error).await
            }
            Some(Err(ImapError::TooLarge(_))) if ctx.attach.is_some() => {
                // Spec 06 D21: a response over the framer's caps is not retried as it is; the window is bisected.
                self.send_usage(bytes).await;
                self.release(estimate);
                self.drop_live();
                self.too_large(chunk).await
            }
            Some(Err(error)) => {
                self.send_usage(bytes).await;
                self.release(estimate);
                self.drop_live();
                self.chunk_failed(chunk, error.into()).await
            }
        }
    }

    pub(crate) fn release(&self, estimate: u64) {
        self.ctx
            .budget
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .release(estimate);
    }

    /// Drops the connection without `LOGOUT` (its state is unknown or the scan is halted).
    pub(crate) fn drop_live(&mut self) {
        if self.live.take().is_some() {
            self.ctx.active.fetch_sub(1, Ordering::Relaxed);
            self.publish_connections();
        }
    }

    /// A chunk attempt failed: count it, give the chunk up at the fourth, then reconnect after a wait.
    pub(crate) async fn chunk_failed(&mut self, chunk: Chunk, error: EngineError) -> Step {
        let ctx = self.ctx();
        if ctx.queue.requeue(chunk, true) == Requeued::GivenUp {
            self.gave_up(chunk).await;
        }
        self.after_failure(error).await
    }

    /// A chunk that is not a valid UID window (a bug or a forged row): failed at once, nothing reserved, nothing
    /// downloaded, never retried.
    async fn reject(&self, chunk: Chunk) {
        self.ctx.queue.fail(chunk);
        self.gave_up(chunk).await;
    }

    /// A chunk was given up: a scan writes its `scan_chunks` state `2`; an attachments pass only counts the
    /// window (nothing is persisted for a window until it succeeds, and the next run plans it again from the
    /// flags, spec 06 section 8.3).
    async fn gave_up(&self, chunk: Chunk) {
        if self.ctx.attach.is_some() {
            self.ctx.run.progress.attach_window_failed();
        } else {
            let _ = self
                .ctx
                .tx
                .send(WriterMsg::ChunkFailed { lo: chunk.lo })
                .await;
        }
    }

    /// The chunk was fetched: hand it to the writer through its reserved `slot`, then count it as completed.
    #[allow(clippy::too_many_arguments)]
    async fn complete(
        &mut self,
        chunk: Chunk,
        estimate: u64,
        rows: Vec<ScanRow>,
        bytes: u64,
        skipped: u32,
        dropped_labels: u32,
        slot: Permit<'_, WriterMsg>,
    ) -> Step {
        let ctx = self.ctx();
        {
            let mut budget = ctx.budget.lock().unwrap_or_else(PoisonError::into_inner);
            budget.release(estimate);
            budget.credit(bytes);
            budget.observe_chunk(rows.len() as u64, bytes);
        }
        let row_labels: u32 = rows.iter().map(|r| r.dropped_labels).sum();
        let batch = ChunkBatch {
            lo: chunk.lo,
            hi: chunk.hi,
            rows,
            bytes,
            skipped,
            dropped_labels: dropped_labels.saturating_add(row_labels),
        };
        // The writer reads until `Finish`, which is sent once every worker has ended. If its thread died instead,
        // the batch is lost with it, the next `reserve` fails and the join in `start.rs` fails the scan.
        slot.send(WriterMsg::Chunk(batch));
        ctx.queue.complete(chunk);
        ctx.throttle.on_chunk_completed();
        self.failures = 0;
        self.publish_connections();
        Step::Continue
    }
}

/// Re-reads the day counter of the budget when the UTC day changed during the run (spec 04 section 6.5); a
/// failure to read it fails the run.
pub(crate) async fn roll_day(ctx: &WorkerCtx) {
    let day = day_of((ctx.clock)());
    let stale = ctx
        .budget
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_stale(day);
    if !stale {
        return;
    }
    let path = ctx.shared.config.db_path.clone();
    let account = ctx.account;
    let used = crate::blocking(move || {
        let store = whosmailing_store::Store::open_read_only(&path)?;
        Ok(store.imap_bytes(account, day)?)
    })
    .await;
    match used {
        Ok(used) => {
            ctx.budget
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .roll_day(day, used);
            ctx.run.progress.set_bytes_today(used);
        }
        Err(error) => ctx.run.fail(error),
    }
}

/// Sleeps `d` or until `token` fires. `true` when the token fired.
pub(crate) async fn sleep_or(token: &CancellationToken, d: Duration) -> bool {
    tokio::select! {
        biased;
        () = token.cancelled() => true,
        () = tokio::time::sleep(d) => false,
    }
}
