//! The scan: `Engine::start_scan` and its handle (spec `docs/specs/04-scan.md` section 6).
//!
//! `start.rs` runs the start sequence (section 6.2) and spawns the writer thread, the workers and the driver;
//! `worker.rs` is one connection, `writer.rs` the one thread that owns the `Store`. `plan`, `queue`, `throttle`,
//! `quota`, `row` and `progress` are the pure parts.

mod dto;
mod plan;
mod problem;
mod progress;
mod queue;
mod quota;
mod row;
mod start;
mod summary;
mod throttle;
mod worker;
mod writer;

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use whosmailing_model::Model;

use crate::Engine;
use crate::accounts::AccountRef;
use crate::error::EngineError;

pub use dto::{ScanPhase, ScanReport, ScanStatus, ScanStopReason, ScanSummary};
pub(crate) use plan::{
    MAX_WINDOW, PlanError, SplitMix64, range_to_plan, shuffle, uidnext_regressed, windows,
};
pub use problem::ScanProblem;
pub(crate) use progress::ScanShared;
pub(crate) use queue::Chunk;
pub(crate) use quota::Reserve;
pub(crate) use quota::day_of;
pub(crate) use row::{ScanRow, build_row, derive_flags};
pub(crate) use start::{ModelSource, PlanInput, Prepared, RunPlan, find_mailbox, lock_error};
pub(crate) use summary::summary_of;
pub(crate) use throttle::{Backoff, ThrottleDecision};
pub(crate) use worker::{
    LOGOUT_BUDGET, MAX_CONSECUTIVE_FAILURES, MAX_RECONNECT_FACTOR, POLL, Step, Worker, WorkerCtx,
    WorkerExit, is_fatal, roll_day, sleep_or,
};
pub(crate) use writer::{MAX_HEAP_BYTES, REMOVAL_BATCH, RecoveredBatch, WriterMsg};

/// Fewest and most connections of one scan.
pub const MIN_CONNECTIONS: u8 = 1;
/// See [`MIN_CONNECTIONS`]. Gmail allows 15 per account; the user's mail clients need some.
pub const MAX_CONNECTIONS: u8 = 10;
/// Default number of connections.
pub const DEFAULT_CONNECTIONS: u8 = 6;
/// Fewest messages per chunk (tests use 50).
pub const MIN_CHUNK_MESSAGES: u32 = 50;
/// Most messages per chunk.
pub const MAX_CHUNK_MESSAGES: u32 = 10_000;
/// Default target messages per chunk: small enough that progress moves within a second or two per connection on a
/// real Gmail (where a chunk of several thousand messages took many seconds) and that the daily-budget reservation stays fine.
pub const DEFAULT_CHUNK_MESSAGES: u32 = 1_000;
/// Fewest rows per window of the attachments pass (spec 06 section 8.1; tests use 50).
pub const MIN_ATTACH_WINDOW_ROWS: u32 = 50;
/// Most rows per window of the attachments pass.
pub const MAX_ATTACH_WINDOW_ROWS: u32 = 5_000;
/// Default rows per window of the attachments pass (spec 06 D11).
pub const DEFAULT_ATTACH_WINDOW_ROWS: u32 = 1_000;
/// Gmail's daily download budget in bytes; the scan stops at 90 % of the configured limit.
pub const DEFAULT_DAILY_LIMIT_BYTES: u64 = 2_500_000_000;

/// The time budgets of a scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanTimeouts {
    /// Idle time without a byte before a read fails (default 60 s).
    pub idle: Duration,
    /// Whole `UID FETCH` command (default 300 s).
    pub fetch_total: Duration,
    /// A connection older than this is closed between two chunks and reopened (default 45 minutes).
    pub connection_max_age: Duration,
    /// First wait before reconnecting after a lost connection; it doubles up to 16 times this value, with up to
    /// 50 % jitter (default 1 s; tests use milliseconds).
    pub reconnect_base: Duration,
}

impl Default for ScanTimeouts {
    fn default() -> Self {
        ScanTimeouts {
            idle: Duration::from_secs(60),
            fetch_total: Duration::from_secs(300),
            connection_max_age: Duration::from_secs(45 * 60),
            reconnect_base: Duration::from_secs(1),
        }
    }
}

/// The backoff of a throttled scan (spec 04 section 6.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThrottlePolicy {
    /// First wait; the n-th wait is `min(cap, base * 2^(n-1))` times a jitter in `0.5..=1.0` (default 5 s).
    pub base: Duration,
    /// Longest wait (default 300 s).
    pub cap: Duration,
    /// Throttles in a row, with no chunk completed in between, that stop the scan cleanly (default 8).
    pub give_up_after: u32,
}

impl Default for ThrottlePolicy {
    fn default() -> Self {
        ThrottlePolicy {
            base: Duration::from_secs(5),
            cap: Duration::from_secs(300),
            give_up_after: 8,
        }
    }
}

/// Which kind of run `Engine::start_scan` may start (spec 05 D1 and section 7.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RunMode {
    /// The kind comes from the stored state: a scan, or a sync when a complete scan exists (`whosmailing scan`, the UI).
    #[default]
    Auto,
    /// Only a sync: refuse (`scanRefused`) instead of ever starting a full download (`whosmailing sync`).
    SyncOnly,
    /// The attachments pass (`whosmailing attachments`, the account card button): one `BODYSTRUCTURE` window per
    /// fetch over the rows without `ATTACH_SCANNED`, never a download of headers (spec 06 D4). Refused when no
    /// complete scan exists.
    Attachments,
}

/// The options of one scan. [`ScanOptions::default`] is what the CLI and the shell use.
#[derive(Clone, Debug)]
pub struct ScanOptions {
    /// Connections, `1..=10` (default 6).
    pub connections: u8,
    /// Discard the stored scan of the mailbox and start from zero (default `false`).
    pub restart: bool,
    /// Target messages per chunk, `50..=10_000` (default 1,000).
    pub chunk_messages: u32,
    /// Daily download limit in bytes (default 2,500,000,000); the scan stops at 90 % of it.
    pub daily_limit_bytes: u64,
    /// Shuffle seed; `None` = random per run.
    pub seed: Option<u64>,
    /// Time budgets.
    pub timeouts: ScanTimeouts,
    /// Backoff on `THROTTLED`.
    pub throttle: ThrottlePolicy,
    /// The clock of the daily budget: Unix seconds, UTC. The system clock by default; a test injects its own to
    /// cross a day boundary.
    pub unix_clock: fn() -> i64,
    /// Which kind of run may start (default [`RunMode::Auto`]).
    pub mode: RunMode,
    /// Read the full list of UIDs from the server even when the counts agree (`--verify`, default `false`).
    pub verify: bool,
    /// UIDs per `CHANGEDSINCE` window of a sync (default and maximum 100,000). A test knob: small windows
    /// exercise the window loop on small mailboxes.
    pub changes_window: u32,
    /// UIDs per `UID SEARCH` window of a sync (default and maximum 20,000). A test knob, as above.
    pub search_window: u32,
    /// Clear the attachment data of the mailbox first, then run the pass (`--rescan`, spec 06 D15, default
    /// `false`). Only meaningful with [`RunMode::Attachments`].
    pub rescan_attachments: bool,
    /// Rows per window of the attachments pass, `50..=5,000` (default 1,000).
    pub attach_window_rows: u32,
    /// UIDs per window of the attachments pass (default and maximum 20,000). A test knob, as `changes_window`.
    pub attach_window_uids: u32,
}

/// The system clock in Unix seconds (the default [`ScanOptions::unix_clock`]).
pub fn system_unix_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

impl Default for ScanOptions {
    fn default() -> Self {
        ScanOptions {
            connections: DEFAULT_CONNECTIONS,
            restart: false,
            chunk_messages: DEFAULT_CHUNK_MESSAGES,
            daily_limit_bytes: DEFAULT_DAILY_LIMIT_BYTES,
            seed: None,
            timeouts: ScanTimeouts::default(),
            throttle: ThrottlePolicy::default(),
            unix_clock: system_unix_secs,
            mode: RunMode::Auto,
            verify: false,
            changes_window: whosmailing_imap::CHANGES_WINDOW_UIDS,
            search_window: whosmailing_imap::SEARCH_WINDOW_UIDS,
            rescan_attachments: false,
            attach_window_rows: DEFAULT_ATTACH_WINDOW_ROWS,
            attach_window_uids: whosmailing_imap::STRUCTURE_WINDOW_UIDS,
        }
    }
}

impl ScanOptions {
    /// The options with every bound enforced: connections `1..=10`, chunk size `50..=10,000`.
    pub(crate) fn clamped(mut self) -> ScanOptions {
        self.connections = self.connections.clamp(MIN_CONNECTIONS, MAX_CONNECTIONS);
        self.chunk_messages = self
            .chunk_messages
            .clamp(MIN_CHUNK_MESSAGES, MAX_CHUNK_MESSAGES);
        self.changes_window = self
            .changes_window
            .clamp(1, whosmailing_imap::CHANGES_WINDOW_UIDS);
        self.search_window = self
            .search_window
            .clamp(1, whosmailing_imap::SEARCH_WINDOW_UIDS);
        self.attach_window_rows = self
            .attach_window_rows
            .clamp(MIN_ATTACH_WINDOW_ROWS, MAX_ATTACH_WINDOW_ROWS);
        self.attach_window_uids = self
            .attach_window_uids
            .clamp(1, whosmailing_imap::STRUCTURE_WINDOW_UIDS);
        self
    }
}

/// What the workers, the writer and the driver of one scan share: the progress, the two cancellation tokens
/// and the first stop reason or failure (spec 04 sections 6.6 and 6.8).
pub(crate) struct RunShared {
    pub(crate) account_id: u32,
    pub(crate) progress: Arc<ScanShared>,
    /// Fired by the user (`cancel_scan`, `ScanHandle::cancel`).
    pub(crate) cancel: CancellationToken,
    /// Fired by the user or by the scan itself (budget, throttling, a failure): every worker stops at once.
    pub(crate) halt: CancellationToken,
    stop_reason: AtomicU8,
    fatal: Mutex<Option<EngineError>>,
    retired: Mutex<Option<EngineError>>,
}

impl RunShared {
    pub(crate) fn new(account_id: u32, progress: Arc<ScanShared>) -> RunShared {
        let cancel = CancellationToken::new();
        let halt = cancel.child_token();
        RunShared {
            account_id,
            progress,
            cancel,
            halt,
            stop_reason: AtomicU8::new(0),
            fatal: Mutex::new(None),
            retired: Mutex::new(None),
        }
    }

    /// Stops the scan cleanly for `reason` (the first reason wins).
    pub(crate) fn stop(&self, reason: ScanStopReason) {
        let code = match reason {
            ScanStopReason::Cancelled => 1,
            ScanStopReason::DailyBudget => 2,
            ScanStopReason::Throttled => 3,
        };
        let _ = self
            .stop_reason
            .compare_exchange(0, code, Ordering::SeqCst, Ordering::SeqCst);
        self.halt.cancel();
    }

    /// The reason of a clean stop: a user cancel, else the first internal reason.
    pub(crate) fn stop_reason(&self) -> Option<ScanStopReason> {
        if self.cancel.is_cancelled() {
            return Some(ScanStopReason::Cancelled);
        }
        match self.stop_reason.load(Ordering::SeqCst) {
            1 => Some(ScanStopReason::Cancelled),
            2 => Some(ScanStopReason::DailyBudget),
            3 => Some(ScanStopReason::Throttled),
            _ => None,
        }
    }

    /// Records the failure that ends the scan (the first one wins) and stops every worker.
    pub(crate) fn fail(&self, error: EngineError) {
        let mut slot = self.fatal.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.is_none() {
            *slot = Some(error);
        }
        drop(slot);
        self.halt.cancel();
    }

    pub(crate) fn take_fatal(&self) -> Option<EngineError> {
        self.fatal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    pub(crate) fn has_failed(&self) -> bool {
        self.fatal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    /// A worker gave up reconnecting: remembers the first of its errors.
    pub(crate) fn retire(&self, error: EngineError) {
        let mut slot = self.retired.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.is_none() {
            *slot = Some(error);
        }
    }

    pub(crate) fn take_retired(&self) -> Option<EngineError> {
        self.retired
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

/// The latest scan of this `Engine`, kept after its end so that its last status stays readable.
#[derive(Default)]
pub(crate) struct ScanSlot {
    current: Mutex<Option<Arc<RunShared>>>,
}

impl ScanSlot {
    /// Installs `run` unless a scan is still running.
    ///
    /// Errors: `Scan(Busy)`.
    pub(crate) fn begin(&self, run: &Arc<RunShared>) -> Result<(), EngineError> {
        let mut slot = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.as_ref().is_some_and(|r| r.progress.is_running()) {
            return Err(ScanProblem::Busy.into());
        }
        *slot = Some(Arc::clone(run));
        Ok(())
    }

    pub(crate) fn current(&self) -> Option<Arc<RunShared>> {
        self.current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// `true` while a scan of account `id` runs.
    pub(crate) fn is_running_for(&self, id: u32) -> bool {
        self.current()
            .is_some_and(|r| r.account_id == id && r.progress.is_running())
    }
}

/// A running scan.
pub struct ScanHandle {
    run: Arc<RunShared>,
    model: Arc<RwLock<Model>>,
    join: JoinHandle<Result<ScanReport, EngineError>>,
}

impl std::fmt::Debug for ScanHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScanHandle")
            .field("account_id", &self.run.account_id)
            .finish_non_exhaustive()
    }
}

impl ScanHandle {
    pub(crate) fn new(
        run: Arc<RunShared>,
        model: Arc<RwLock<Model>>,
        join: JoinHandle<Result<ScanReport, EngineError>>,
    ) -> ScanHandle {
        ScanHandle { run, model, join }
    }

    /// A snapshot of the progress; cheap, never blocks the writer.
    pub fn status(&self) -> ScanStatus {
        self.run.progress.status(Instant::now())
    }

    /// Asks the scan to stop cleanly; idempotent. Batches already queued are persisted first.
    pub fn cancel(&self) {
        self.run.cancel.cancel();
    }

    /// The live model: rows appear as chunks commit. Take the read lock for a query, never keep it.
    pub fn model(&self) -> Arc<RwLock<Model>> {
        Arc::clone(&self.model)
    }

    /// Waits for the end of the scan. `Ok` for `done` AND for a clean stop (`stopped`); `Err` only when the
    /// scan failed.
    ///
    /// Errors: `Scan(UidValidityChanged | LimitExceeded)`, `Imap(..)`, `Auth(..)`, `Store(..)`, `Internal`.
    pub async fn wait(self) -> Result<ScanReport, EngineError> {
        self.join
            .await
            .map_err(|_| EngineError::Internal("the scan task failed"))?
    }
}

impl Engine {
    /// Starts the scan of the `\All` mailbox of `account` and returns when the start sequence (spec 04
    /// section 6.2) has finished: phase `Scanning`, the model loaded and ready.
    ///
    /// Errors: `Scan(Busy | AllMailHidden | SentHidden | DemoDatabase | MailboxTooLarge | NoCompleteScan |
    /// FullScanNeeded)` (the last two for `SyncOnly` and `Attachments`),
    /// `DatabaseBusy` (`<db>.lock` held by another run), `AccountNotFound`, `InvalidEmail`, `Auth(..)`,
    /// `Imap(..)` (`MissingCapability("X-GM-EXT-1")` included), `Store(..)`.
    pub async fn start_scan(
        &self,
        account: AccountRef,
        opts: ScanOptions,
    ) -> Result<ScanHandle, EngineError> {
        start::start(&self.shared, account, opts.clamped()).await
    }

    /// The status of the latest scan of this process; phase `Idle` when none was started. Never blocks.
    pub fn scan_status(&self) -> ScanStatus {
        match self.shared.scans.current() {
            Some(run) => run.progress.status(Instant::now()),
            None => ScanStatus::default(),
        }
    }

    /// Cancels the running scan, if any. Idempotent.
    pub fn cancel_scan(&self) {
        if let Some(run) = self.shared.scans.current() {
            run.cancel.cancel();
        }
    }

    /// What the database says about the scan of `account`: local, no network, no lock. `None` when the
    /// account was never scanned.
    ///
    /// Errors: `AccountNotFound`, `InvalidEmail`, `Store(..)`.
    pub async fn scan_summary(
        &self,
        account: AccountRef,
    ) -> Result<Option<ScanSummary>, EngineError> {
        self.shared.scan_summary(account).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_those_of_the_spec() {
        let o = ScanOptions::default();
        assert_eq!(o.connections, 6);
        assert!(!o.restart);
        assert_eq!(o.chunk_messages, 1_000);
        assert_eq!(o.daily_limit_bytes, 2_500_000_000);
        assert_eq!(o.mode, RunMode::Auto);
        assert!(!o.verify);
        assert!(!o.rescan_attachments);
        assert_eq!(o.attach_window_rows, 1_000);
        assert_eq!(o.attach_window_uids, 20_000);
        assert_eq!(o.seed, None);
        assert_eq!(o.timeouts.idle, Duration::from_secs(60));
        assert_eq!(o.timeouts.fetch_total, Duration::from_secs(300));
        assert_eq!(o.timeouts.connection_max_age, Duration::from_secs(2_700));
        assert_eq!(o.throttle.base, Duration::from_secs(5));
        assert_eq!(o.throttle.cap, Duration::from_secs(300));
        assert_eq!(o.throttle.give_up_after, 8);
        assert!((MIN_CONNECTIONS..=MAX_CONNECTIONS).contains(&o.connections));
        assert!((MIN_CHUNK_MESSAGES..=MAX_CHUNK_MESSAGES).contains(&o.chunk_messages));
        assert!((MIN_ATTACH_WINDOW_ROWS..=MAX_ATTACH_WINDOW_ROWS).contains(&o.attach_window_rows));
    }
}
