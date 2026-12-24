//! The progress of a scan (spec `docs/specs/04-scan.md` section 6.8, decision D16): atomic counters written by the
//! workers and the writer, a sliding window of the message rate sampled by a 1 s ticker, and `status()`, which
//! builds a [`ScanStatus`] from them without taking any lock the writer holds. Numbers and enums only
//! (invariant I12).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use whosmailing_bridge::BackendError;

use whosmailing_bridge::{AttachmentsStatus, ScanKind, SyncStage, SyncStatus};

use super::dto::{ScanPhase, ScanStatus, ScanStopReason};

/// Length of the sliding window of the message rate.
pub const RATE_WINDOW: Duration = Duration::from_secs(10);
/// The most samples the window keeps (a 1 s ticker adds one per second; this bounds a faster caller).
const MAX_SAMPLES: usize = 64;
/// While a scan runs, the percent never reaches 100: the total is `EXISTS`, an estimate.
const MAX_RUNNING_PERCENT: u64 = 99;
/// `u64::MAX` in an atomic means "not set".
const UNSET: u64 = u64::MAX;
/// The relaxed ordering is enough everywhere: each counter is read on its own for a display.
const RELAXED: Ordering = Ordering::Relaxed;

fn phase_to_u8(p: ScanPhase) -> u8 {
    match p {
        ScanPhase::Idle => 0,
        ScanPhase::Connecting => 1,
        ScanPhase::Planning => 2,
        ScanPhase::Scanning => 3,
        ScanPhase::Finishing => 4,
        ScanPhase::Done => 5,
        ScanPhase::Stopped => 6,
        ScanPhase::Failed => 7,
        // The placeholder enum is exhaustive today; the bridge's may grow.
        #[allow(unreachable_patterns)]
        _ => 7,
    }
}

fn phase_from_u8(n: u8) -> ScanPhase {
    match n {
        0 => ScanPhase::Idle,
        1 => ScanPhase::Connecting,
        2 => ScanPhase::Planning,
        3 => ScanPhase::Scanning,
        4 => ScanPhase::Finishing,
        5 => ScanPhase::Done,
        6 => ScanPhase::Stopped,
        _ => ScanPhase::Failed,
    }
}

fn stage_to_u8(s: SyncStage) -> u8 {
    match s {
        SyncStage::NewMessages => 0,
        SyncStage::Changes => 1,
        SyncStage::Deletions => 2,
        // The bridge's enum may grow; an unknown stage reads as the last one.
        #[allow(unreachable_patterns)]
        _ => 2,
    }
}

fn stage_from_u8(n: u8) -> SyncStage {
    match n {
        0 => SyncStage::NewMessages,
        1 => SyncStage::Changes,
        _ => SyncStage::Deletions,
    }
}

fn stop_to_u8(r: Option<ScanStopReason>) -> u8 {
    match r {
        None => 0,
        Some(ScanStopReason::Cancelled) => 1,
        Some(ScanStopReason::DailyBudget) => 2,
        Some(ScanStopReason::Throttled) => 3,
        // See `phase_to_u8`.
        #[allow(unreachable_patterns)]
        Some(_) => 1,
    }
}

fn stop_from_u8(n: u8) -> Option<ScanStopReason> {
    match n {
        1 => Some(ScanStopReason::Cancelled),
        2 => Some(ScanStopReason::DailyBudget),
        3 => Some(ScanStopReason::Throttled),
        _ => None,
    }
}

/// `true` for the phases a scan never leaves.
fn is_terminal(p: ScanPhase) -> bool {
    matches!(p, ScanPhase::Done | ScanPhase::Stopped | ScanPhase::Failed)
}

/// The messages-per-second window: `(time, messages done)` samples of the last [`RATE_WINDOW`].
#[derive(Clone, Debug, Default)]
pub struct RateWindow {
    samples: VecDeque<(Instant, u64)>,
}

impl RateWindow {
    /// An empty window.
    pub fn new() -> RateWindow {
        RateWindow::default()
    }

    /// Records `messages_done` at `now` and drops the samples older than [`RATE_WINDOW`] before it.
    pub fn sample(&mut self, now: Instant, messages_done: u64) {
        self.samples.push_back((now, messages_done));
        while self.samples.len() > MAX_SAMPLES
            || self
                .samples
                .front()
                .is_some_and(|(t, _)| now.saturating_duration_since(*t) > RATE_WINDOW)
        {
            self.samples.pop_front();
        }
    }

    /// The window mean in messages per second: 0 until two samples at different times exist.
    pub fn per_sec(&self) -> u64 {
        let (Some(&(t0, n0)), Some(&(t1, n1))) = (self.samples.front(), self.samples.back()) else {
            return 0;
        };
        let ms = t1.saturating_duration_since(t0).as_millis();
        if ms == 0 {
            return 0;
        }
        let done = u128::from(n1.saturating_sub(n0));
        u64::try_from(done * 1_000 / ms).unwrap_or(u64::MAX)
    }
}

/// The counters of one scan, shared by the start sequence, the workers, the writer and the ticker. Fields are
/// written with `Relaxed` stores (see [`RELAXED`]); `status` reads them one by one, so a snapshot is not an
/// atomic cut but each number is a value that really held.
#[derive(Debug)]
pub struct ScanShared {
    started: Instant,
    account_id: u32,
    daily_limit_bytes: u64,
    phase: AtomicU8,
    stop_reason: AtomicU8,
    /// Milliseconds since `started` when the scan reached a terminal phase, [`UNSET`] while it runs.
    ended_ms: AtomicU64,
    messages_total: AtomicU64,
    messages_done: AtomicU64,
    chunks_total: AtomicU32,
    chunks_done: AtomicU32,
    chunks_failed: AtomicU32,
    bytes_downloaded: AtomicU64,
    bytes_today: AtomicU64,
    skipped: AtomicU64,
    dropped_labels: AtomicU64,
    /// Moves at every writer commit (spec 05 D16): the UI refreshes on it.
    revision: AtomicU64,
    /// `true` for a sync run (spec 05): `status().kind` and `status().sync` follow.
    sync: AtomicBool,
    sync_stage: AtomicU8,
    sync_updated: AtomicU64,
    sync_removed: AtomicU64,
    sync_recovered: AtomicU64,
    sync_skipped: AtomicU64,
    sync_up_to_date: AtomicBool,
    sync_modseq_reset: AtomicBool,
    sync_complete: AtomicBool,
    /// Units of work known so far (tail chunks, changes windows, search windows) and done ones, for the percent
    /// of a sync, and the highest percent shown (it never decreases).
    units_total: AtomicU64,
    units_done: AtomicU64,
    percent_floor: AtomicU8,
    /// `true` for an attachments pass (spec 06): `status().kind` and `status().attachments` follow. Its rows
    /// total and rows done are `messages_total` and `messages_done`, so the rate, the ETA and the percent are
    /// the scan's own.
    attach: AtomicBool,
    attach_rescan: AtomicBool,
    attach_up_to_date: AtomicBool,
    attach_complete: AtomicBool,
    attach_with: AtomicU64,
    attach_parts: AtomicU64,
    attach_unreadable: AtomicU64,
    attach_oversized: AtomicU64,
    attach_split: AtomicU64,
    attach_absent: AtomicU64,
    attach_windows_failed: AtomicU64,
    /// The counters of a Trash move run (spec 07): inactive for every other kind of run.
    trash: crate::trash::TrashCounters,
    connections_active: AtomicU8,
    connections_target: AtomicU8,
    /// Milliseconds since `started` at which a backoff ends, 0 when none runs.
    throttled_until_ms: AtomicU64,
    resumed: AtomicBool,
    restarted: AtomicBool,
    error: Mutex<Option<BackendError>>,
    rate: Mutex<RateWindow>,
}

impl ScanShared {
    /// The counters of a scan of account `account_id` that starts at `started`, in phase `Connecting`.
    pub fn new(account_id: u32, daily_limit_bytes: u64, started: Instant) -> ScanShared {
        ScanShared {
            started,
            account_id,
            daily_limit_bytes,
            phase: AtomicU8::new(phase_to_u8(ScanPhase::Connecting)),
            stop_reason: AtomicU8::new(0),
            ended_ms: AtomicU64::new(UNSET),
            messages_total: AtomicU64::new(UNSET),
            messages_done: AtomicU64::new(0),
            chunks_total: AtomicU32::new(0),
            chunks_done: AtomicU32::new(0),
            chunks_failed: AtomicU32::new(0),
            bytes_downloaded: AtomicU64::new(0),
            bytes_today: AtomicU64::new(0),
            skipped: AtomicU64::new(0),
            dropped_labels: AtomicU64::new(0),
            revision: AtomicU64::new(0),
            sync: AtomicBool::new(false),
            sync_stage: AtomicU8::new(0),
            sync_updated: AtomicU64::new(0),
            sync_removed: AtomicU64::new(0),
            sync_recovered: AtomicU64::new(0),
            sync_skipped: AtomicU64::new(0),
            sync_up_to_date: AtomicBool::new(false),
            sync_modseq_reset: AtomicBool::new(false),
            sync_complete: AtomicBool::new(false),
            units_total: AtomicU64::new(0),
            units_done: AtomicU64::new(0),
            percent_floor: AtomicU8::new(0),
            attach: AtomicBool::new(false),
            attach_rescan: AtomicBool::new(false),
            attach_up_to_date: AtomicBool::new(false),
            attach_complete: AtomicBool::new(false),
            attach_with: AtomicU64::new(0),
            attach_parts: AtomicU64::new(0),
            attach_unreadable: AtomicU64::new(0),
            attach_oversized: AtomicU64::new(0),
            attach_split: AtomicU64::new(0),
            attach_absent: AtomicU64::new(0),
            attach_windows_failed: AtomicU64::new(0),
            trash: crate::trash::TrashCounters::default(),
            connections_active: AtomicU8::new(0),
            connections_target: AtomicU8::new(0),
            throttled_until_ms: AtomicU64::new(0),
            resumed: AtomicBool::new(false),
            restarted: AtomicBool::new(false),
            error: Mutex::new(None),
            rate: Mutex::new(RateWindow::new()),
        }
    }

    fn ms_since_start(&self, now: Instant) -> u64 {
        u64::try_from(now.saturating_duration_since(self.started).as_millis()).unwrap_or(u64::MAX)
    }

    /// The current phase.
    pub fn phase(&self) -> ScanPhase {
        phase_from_u8(self.phase.load(RELAXED))
    }

    /// `true` until the scan reaches `Done`, `Stopped` or `Failed`.
    pub fn is_running(&self) -> bool {
        !is_terminal(self.phase())
    }

    /// Moves to `phase`. A terminal phase is never left: the call is ignored once the scan is `Done`,
    /// `Stopped` or `Failed` (the elapsed time froze at that instant).
    pub fn set_phase(&self, phase: ScanPhase, now: Instant) {
        if is_terminal(self.phase()) {
            return;
        }
        if is_terminal(phase) {
            self.ended_ms.store(self.ms_since_start(now), RELAXED);
        }
        self.phase.store(phase_to_u8(phase), RELAXED);
    }

    /// Ends the scan as `Stopped` for `reason` (a clean stop, not an error).
    pub fn stop(&self, reason: ScanStopReason, now: Instant) {
        if is_terminal(self.phase()) {
            return;
        }
        self.stop_reason.store(stop_to_u8(Some(reason)), RELAXED);
        self.set_phase(ScanPhase::Stopped, now);
    }

    /// Ends the scan as `Failed` with `error` (the wire error the UI shows).
    pub fn fail(&self, error: BackendError, now: Instant) {
        if is_terminal(self.phase()) {
            return;
        }
        *self.error.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
        self.set_phase(ScanPhase::Failed, now);
    }

    /// `EXISTS` at `EXAMINE`.
    pub fn set_messages_total(&self, n: u64) {
        self.messages_total.store(n, RELAXED);
    }

    /// The start sequence's numbers: chunks planned (resumed ones included), rows already persisted by done
    /// chunks, chunks already done, today's bytes so far, whether the run continues a stored scan and whether a
    /// `UIDVALIDITY` change discarded the old one.
    pub fn set_initial(
        &self,
        chunks_total: u32,
        chunks_done: u32,
        messages_done: u64,
        bytes_today: u64,
        resumed: bool,
        restarted: bool,
    ) {
        self.chunks_total.store(chunks_total, RELAXED);
        self.chunks_done.store(chunks_done, RELAXED);
        self.messages_done.store(messages_done, RELAXED);
        self.bytes_today.store(bytes_today, RELAXED);
        self.resumed.store(resumed, RELAXED);
        self.restarted.store(restarted, RELAXED);
    }

    /// A chunk was committed with `rows` rows, `bytes` downloaded and `skipped` responses dropped.
    pub fn chunk_committed(&self, rows: u64, bytes: u64, skipped: u64, dropped_labels: u64) {
        self.messages_done.fetch_add(rows, RELAXED);
        self.chunks_done.fetch_add(1, RELAXED);
        self.skipped.fetch_add(skipped, RELAXED);
        self.dropped_labels.fetch_add(dropped_labels, RELAXED);
        self.add_bytes(bytes);
        self.units_done.fetch_add(1, RELAXED);
        self.bump_revision();
    }

    /// This run is a sync (spec 05): `tail_chunks` chunks of new mail are planned, `up_to_date` when there is
    /// nothing to do and `modseq_reset` when the base is unusable. The stage starts at `stage`.
    pub fn begin_sync(
        &self,
        tail_chunks: u32,
        resumed: bool,
        up_to_date: bool,
        modseq_reset: bool,
        stage: SyncStage,
    ) {
        self.sync.store(true, RELAXED);
        self.chunks_total.store(tail_chunks, RELAXED);
        self.chunks_done.store(0, RELAXED);
        self.messages_done.store(0, RELAXED);
        self.resumed.store(resumed, RELAXED);
        self.units_total.store(u64::from(tail_chunks), RELAXED);
        self.sync_up_to_date.store(up_to_date, RELAXED);
        self.sync_modseq_reset.store(modseq_reset, RELAXED);
        self.set_stage(stage);
    }

    /// The sync enters `stage`.
    pub fn set_stage(&self, stage: SyncStage) {
        self.sync_stage.store(stage_to_u8(stage), RELAXED);
    }

    /// `n` more units of work (windows) are known.
    pub fn add_units(&self, n: u64) {
        self.units_total.fetch_add(n, RELAXED);
    }

    /// One unit of work (a window) is finished.
    pub fn unit_done(&self) {
        self.units_done.fetch_add(1, RELAXED);
    }

    /// `n` rows had their read state or labels changed.
    pub fn add_updated(&self, n: u64) {
        self.sync_updated.fetch_add(n, RELAXED);
    }

    /// `n` rows were removed.
    pub fn add_removed(&self, n: u64) {
        self.sync_removed.fetch_add(n, RELAXED);
    }

    /// `n` rows were recovered.
    pub fn add_recovered(&self, n: u64) {
        self.sync_recovered.fetch_add(n, RELAXED);
    }

    /// `n` responses, windows or labels were given up or not applied.
    pub fn add_changes_skipped(&self, n: u64) {
        self.sync_skipped.fetch_add(n, RELAXED);
    }

    /// `n` labels were dropped (cap, or an unusable name).
    pub fn add_dropped_labels(&self, n: u64) {
        self.dropped_labels.fetch_add(n, RELAXED);
    }

    /// Responses the reader skipped, outside a chunk (recovery fetches).
    pub fn add_skipped(&self, n: u64) {
        self.skipped.fetch_add(n, RELAXED);
    }

    /// This run is an attachments pass (spec 06 D16): `rows` rows are to be asked about in `windows` windows,
    /// `up_to_date` when nothing is left and `rescan` after a reset of the attachment data. The total is exact.
    pub fn begin_attachments(&self, rows: u64, windows: u32, rescan: bool, up_to_date: bool) {
        self.attach.store(true, RELAXED);
        self.messages_total.store(rows, RELAXED);
        self.messages_done.store(0, RELAXED);
        self.chunks_total.store(windows, RELAXED);
        self.chunks_done.store(0, RELAXED);
        self.attach_rescan.store(rescan, RELAXED);
        self.attach_up_to_date.store(up_to_date, RELAXED);
    }

    /// The writer applied one window of an attachments pass: `rows` rows answered (readable or not),
    /// `with_attachments` of them holding an attachment, `parts` attachments, `unreadable` rows recorded empty
    /// (`oversized` of them over the framer caps), `absent` rows Gmail did not answer, `bytes` downloaded.
    #[allow(clippy::too_many_arguments)]
    pub fn attach_applied(
        &self,
        rows: u64,
        with_attachments: u64,
        parts: u64,
        unreadable: u64,
        oversized: u64,
        absent: u64,
        bytes: u64,
    ) {
        self.messages_done.fetch_add(rows, RELAXED);
        self.chunks_done.fetch_add(1, RELAXED);
        self.attach_with.fetch_add(with_attachments, RELAXED);
        self.attach_parts.fetch_add(parts, RELAXED);
        self.attach_unreadable.fetch_add(unreadable, RELAXED);
        self.attach_oversized.fetch_add(oversized, RELAXED);
        self.attach_absent.fetch_add(absent, RELAXED);
        self.add_bytes(bytes);
        self.bump_revision();
    }

    /// A window was bisected after a too-large response: it is now two windows.
    pub fn attach_window_split(&self) {
        self.attach_split.fetch_add(1, RELAXED);
        self.chunks_total.fetch_add(1, RELAXED);
    }

    /// An attachments window was given up (not persisted: the next run plans it again from the flags).
    pub fn attach_window_failed(&self) {
        self.attach_windows_failed.fetch_add(1, RELAXED);
        self.chunks_failed.fetch_add(1, RELAXED);
    }

    /// The completion check of the pass failed (the local data does not match): it was not up to date after all.
    pub fn clear_attach_up_to_date(&self) {
        self.attach_up_to_date.store(false, RELAXED);
    }

    /// The pass ended with every window done (false while running and after a failed window or a stop).
    pub fn set_attach_complete(&self, complete: bool) {
        self.attach_complete.store(complete, RELAXED);
    }

    /// The sync ended well and its base advanced.
    pub fn set_sync_complete(&self, complete: bool) {
        self.sync_complete.store(complete, RELAXED);
    }

    /// A writer commit happened (a chunk, and with step 5 updates, removals, recovery or compaction).
    pub fn bump_revision(&self) {
        self.revision.fetch_add(1, RELAXED);
    }

    /// A chunk was given up (state failed in the database).
    pub fn chunk_failed(&self) {
        self.chunks_failed.fetch_add(1, RELAXED);
        self.units_done.fetch_add(1, RELAXED);
    }

    /// `bytes` were downloaded (success or failure of an attempt).
    pub fn add_bytes(&self, bytes: u64) {
        self.bytes_downloaded.fetch_add(bytes, RELAXED);
        self.bytes_today.fetch_add(bytes, RELAXED);
    }

    /// The UTC day changed: today's bytes are the stored bytes of the new day.
    pub fn set_bytes_today(&self, bytes: u64) {
        self.bytes_today.store(bytes, RELAXED);
    }

    /// Connections fetching now, and connections allowed now.
    pub fn set_connections(&self, active: u8, target: u8) {
        self.connections_active.store(active, RELAXED);
        self.connections_target.store(target, RELAXED);
    }

    /// A backoff of `wait` started at `now`; `Duration::ZERO` clears it.
    pub fn set_backoff(&self, wait: Duration, now: Instant) {
        let until = if wait.is_zero() {
            0
        } else {
            self.ms_since_start(now)
                .saturating_add(u64::try_from(wait.as_millis()).unwrap_or(u64::MAX))
        };
        self.throttled_until_ms.store(until, RELAXED);
    }

    /// Rows committed so far (resumed rows included).
    pub fn messages_done(&self) -> u64 {
        self.messages_done.load(RELAXED)
    }

    /// Bytes downloaded by this run.
    #[cfg(test)]
    pub fn bytes_downloaded(&self) -> u64 {
        self.bytes_downloaded.load(RELAXED)
    }

    /// The counters of a Trash move run (spec 07 section 8.3).
    pub fn trash(&self) -> &crate::trash::TrashCounters {
        &self.trash
    }

    /// Sets the rows total and done of a run that is neither a scan nor a sync (the Trash move's percent).
    pub fn set_progress(&self, total: u64, done: u64) {
        self.messages_total.store(total, RELAXED);
        self.messages_done.store(done, RELAXED);
    }

    /// The 1 s ticker's call: samples the messages done into the rate window.
    pub fn tick(&self, now: Instant) {
        let done = self.messages_done();
        self.rate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .sample(now, done);
    }

    /// A snapshot of the progress at `now`. Cheap; takes only the two small locks of the rate window and the
    /// error, never the writer's.
    pub fn status(&self, now: Instant) -> ScanStatus {
        let phase = self.phase();
        let elapsed_ms = match self.ended_ms.load(RELAXED) {
            UNSET => self.ms_since_start(now),
            ended => ended,
        };
        let done = self.messages_done();
        let total = match self.messages_total.load(RELAXED) {
            UNSET => None,
            n => Some(n),
        };
        let rate = if phase == ScanPhase::Scanning {
            self.rate
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .per_sec()
        } else {
            0
        };
        let sync = self.sync.load(RELAXED);
        let attach = self.attach.load(RELAXED);
        let throttled_until = self.throttled_until_ms.load(RELAXED);
        let now_ms = self.ms_since_start(now);
        let throttled_for_secs = (!is_terminal(phase) && throttled_until > now_ms)
            .then(|| (throttled_until - now_ms).div_ceil(1_000));
        ScanStatus {
            phase,
            kind: if self.trash.is_active() {
                ScanKind::Trash
            } else if attach {
                ScanKind::Attachments
            } else if sync {
                ScanKind::Sync
            } else {
                ScanKind::Scan
            },
            account_id: Some(self.account_id),
            elapsed_secs: elapsed_ms / 1_000,
            messages_total: total,
            messages_done: done,
            percent: self.percent_of(phase, done, total),
            chunks_total: self.chunks_total.load(RELAXED),
            chunks_done: self.chunks_done.load(RELAXED),
            chunks_failed: self.chunks_failed.load(RELAXED),
            bytes_downloaded: self.bytes_downloaded.load(RELAXED),
            bytes_today: self.bytes_today.load(RELAXED),
            daily_limit_bytes: self.daily_limit_bytes,
            messages_per_sec: rate,
            eta_secs: eta_secs(total, done, rate),
            connections_active: self.connections_active.load(RELAXED),
            connections_target: self.connections_target.load(RELAXED),
            throttled_for_secs,
            resumed: self.resumed.load(RELAXED),
            restarted: self.restarted.load(RELAXED),
            skipped_messages: self.skipped.load(RELAXED),
            dropped_labels: self.dropped_labels.load(RELAXED),
            stop_reason: stop_from_u8(self.stop_reason.load(RELAXED)),
            error: if phase == ScanPhase::Failed {
                self.error
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone()
            } else {
                None
            },
            revision: self.revision.load(RELAXED),
            sync: sync.then(|| SyncStatus {
                stage: stage_from_u8(self.sync_stage.load(RELAXED)),
                new_messages: done,
                updated: self.sync_updated.load(RELAXED),
                removed: self.sync_removed.load(RELAXED),
                recovered: self.sync_recovered.load(RELAXED),
                changes_skipped: self.sync_skipped.load(RELAXED),
                up_to_date: self.sync_up_to_date.load(RELAXED),
                modseq_reset: self.sync_modseq_reset.load(RELAXED),
                complete: self.sync_complete.load(RELAXED),
            }),
            attachments: attach.then(|| AttachmentsStatus {
                rows_total: total.unwrap_or(0),
                rows_done: done,
                with_attachments: self.attach_with.load(RELAXED),
                parts: self.attach_parts.load(RELAXED),
                unreadable: self.attach_unreadable.load(RELAXED),
                oversized: self.attach_oversized.load(RELAXED),
                windows_split: self.attach_split.load(RELAXED),
                absent: self.attach_absent.load(RELAXED),
                windows_failed: self.attach_windows_failed.load(RELAXED),
                up_to_date: self.attach_up_to_date.load(RELAXED),
                complete: self.attach_complete.load(RELAXED),
                rescan: self.attach_rescan.load(RELAXED),
            }),
            trash: self.trash.status(),
        }
    }

    /// The percent: a scan's is `done / EXISTS`; a sync's is `min(99, 100 x units done / units known)` while it
    /// runs, never decreasing, 100 when done (spec 05 section 9).
    fn percent_of(&self, phase: ScanPhase, done: u64, total: Option<u64>) -> u8 {
        if !self.sync.load(RELAXED) {
            return percent(phase, done, total);
        }
        if phase == ScanPhase::Done {
            return 100;
        }
        let known = self.units_total.load(RELAXED);
        let finished = self.units_done.load(RELAXED).min(known);
        let p = if known == 0 {
            0
        } else {
            u8::try_from(
                (u128::from(finished) * 100 / u128::from(known))
                    .min(u128::from(MAX_RUNNING_PERCENT)),
            )
            .unwrap_or(99)
        };
        let before = self.percent_floor.fetch_max(p, RELAXED);
        before.max(p)
    }
}

/// `min(99, 100 * done / total)` while running, 100 when done; 0 without a total. The total is `EXISTS`, an
/// estimate, and new mail does not count, so a running scan never shows 100 %. A stopped or failed scan shows
/// the saved progress.
fn percent(phase: ScanPhase, done: u64, total: Option<u64>) -> u8 {
    if phase == ScanPhase::Done {
        return 100;
    }
    let Some(total) = total.filter(|&t| t > 0) else {
        return 0;
    };
    let p = u128::from(done) * 100 / u128::from(total);
    u8::try_from(p.min(u128::from(MAX_RUNNING_PERCENT))).unwrap_or(99)
}

/// `(total - done) / rate` in seconds, rounded up; `None` when the rate is 0, the total is unknown or nothing
/// is left.
fn eta_secs(total: Option<u64>, done: u64, rate: u64) -> Option<u64> {
    if rate == 0 {
        return None;
    }
    let left = total?.checked_sub(done).filter(|&l| l > 0)?;
    Some(left.div_ceil(rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared() -> (ScanShared, Instant) {
        let t0 = Instant::now();
        (ScanShared::new(7, 2_500_000_000, t0), t0)
    }

    #[test]
    fn a_new_scan_is_connecting_with_nothing_known() {
        let (s, t0) = shared();
        let st = s.status(t0);
        assert_eq!(st.phase, ScanPhase::Connecting);
        assert_eq!(st.account_id, Some(7));
        assert_eq!(st.messages_total, None);
        assert_eq!((st.percent, st.messages_done, st.eta_secs), (0, 0, None));
        assert_eq!(st.daily_limit_bytes, 2_500_000_000);
        assert_eq!(st.error, None);
        assert_eq!(st.stop_reason, None);
        assert_eq!(st.throttled_for_secs, None);
    }

    #[test]
    fn the_rate_is_zero_until_two_samples_then_the_window_mean() {
        let (s, t0) = shared();
        s.set_phase(ScanPhase::Scanning, t0);
        s.set_messages_total(10_000);
        s.tick(t0);
        assert_eq!(s.status(t0).messages_per_sec, 0, "one sample");
        s.chunk_committed(1_000, 700_000, 0, 0);
        s.tick(t0 + Duration::from_secs(1));
        let st = s.status(t0 + Duration::from_secs(1));
        assert_eq!(st.messages_per_sec, 1_000);
        assert_eq!(st.eta_secs, Some(9), "9,000 left at 1,000/s");
        s.chunk_committed(3_000, 2_100_000, 0, 0);
        s.tick(t0 + Duration::from_secs(2));
        assert_eq!(
            s.status(t0 + Duration::from_secs(2)).messages_per_sec,
            2_000
        );
    }

    #[test]
    fn the_window_forgets_samples_older_than_ten_seconds() {
        let mut w = RateWindow::new();
        let t0 = Instant::now();
        w.sample(t0, 0);
        w.sample(t0 + Duration::from_secs(5), 5_000);
        assert_eq!(w.per_sec(), 1_000);
        // 20 s later with no progress: the old samples are gone, only the stall remains.
        w.sample(t0 + Duration::from_secs(25), 5_000);
        assert_eq!(w.per_sec(), 0);
        w.sample(t0 + Duration::from_secs(26), 5_500);
        assert_eq!(
            w.per_sec(),
            500,
            "500 messages in the 1 s since the stalled sample at t=25"
        );
    }

    #[test]
    fn the_window_is_bounded_and_survives_backwards_counters() {
        let mut w = RateWindow::new();
        let t0 = Instant::now();
        for i in 0..1_000u64 {
            w.sample(t0 + Duration::from_millis(i), i);
        }
        assert!(w.samples.len() <= MAX_SAMPLES);
        w.sample(t0 + Duration::from_secs(1), 0);
        let _ = w.per_sec();
        let mut same_instant = RateWindow::new();
        same_instant.sample(t0, 1);
        same_instant.sample(t0, 99);
        assert_eq!(same_instant.per_sec(), 0, "no division by a zero interval");
    }

    #[test]
    fn percent_is_capped_at_99_while_running_and_100_when_done() {
        let (s, t0) = shared();
        s.set_phase(ScanPhase::Scanning, t0);
        s.set_messages_total(1_000);
        s.chunk_committed(420, 0, 0, 0);
        assert_eq!(s.status(t0).percent, 42);
        s.chunk_committed(580, 0, 0, 0);
        assert_eq!(s.status(t0).percent, 99);
        s.chunk_committed(5_000, 0, 0, 0);
        assert_eq!(
            s.status(t0).percent,
            99,
            "more rows than EXISTS never shows 100"
        );
        s.set_phase(ScanPhase::Done, t0);
        assert_eq!(s.status(t0).percent, 100);
    }

    #[test]
    fn an_attachments_pass_reports_exact_rows_and_its_own_counters() {
        let (s, t0) = shared();
        assert_eq!(s.status(t0).attachments, None, "a scan has none");
        s.begin_attachments(1_000, 4, true, false);
        s.set_phase(ScanPhase::Scanning, t0);
        s.attach_applied(250, 100, 130, 3, 1, 2, 120_000);
        s.attach_window_split();
        s.attach_window_failed();
        let st = s.status(t0);
        assert_eq!(st.kind, ScanKind::Attachments);
        assert_eq!(st.sync, None);
        assert_eq!((st.messages_total, st.messages_done), (Some(1_000), 250));
        assert_eq!(st.percent, 25);
        assert_eq!(
            (st.chunks_total, st.chunks_done, st.chunks_failed),
            (5, 1, 1)
        );
        assert_eq!(st.bytes_downloaded, 120_000);
        assert_eq!(
            st.attachments,
            Some(AttachmentsStatus {
                rows_total: 1_000,
                rows_done: 250,
                with_attachments: 100,
                parts: 130,
                unreadable: 3,
                oversized: 1,
                windows_split: 1,
                absent: 2,
                windows_failed: 1,
                up_to_date: false,
                complete: false,
                rescan: true,
            })
        );
        s.set_attach_complete(true);
        s.set_phase(ScanPhase::Done, t0);
        let st = s.status(t0);
        assert_eq!(st.percent, 100);
        assert!(st.attachments.is_some_and(|a| a.complete));
    }

    #[test]
    fn percent_without_a_total_or_with_an_empty_mailbox() {
        let (s, t0) = shared();
        s.set_phase(ScanPhase::Scanning, t0);
        assert_eq!(s.status(t0).percent, 0);
        s.set_messages_total(0);
        assert_eq!(s.status(t0).percent, 0);
        s.set_phase(ScanPhase::Done, t0);
        assert_eq!(s.status(t0).percent, 100, "an empty mailbox is done");
    }

    #[test]
    fn a_stopped_scan_shows_the_saved_progress_and_its_reason() {
        let (s, t0) = shared();
        s.set_phase(ScanPhase::Scanning, t0);
        s.set_messages_total(1_000);
        s.chunk_committed(300, 0, 0, 0);
        s.stop(ScanStopReason::DailyBudget, t0 + Duration::from_secs(12));
        let st = s.status(t0 + Duration::from_secs(99));
        assert_eq!(st.phase, ScanPhase::Stopped);
        assert_eq!(st.stop_reason, Some(ScanStopReason::DailyBudget));
        assert_eq!(st.percent, 30);
        assert_eq!(st.elapsed_secs, 12, "the clock stopped with the scan");
        assert_eq!((st.messages_per_sec, st.eta_secs), (0, None));
    }

    #[test]
    fn a_terminal_phase_is_never_left() {
        let (s, t0) = shared();
        s.stop(ScanStopReason::Cancelled, t0);
        s.set_phase(ScanPhase::Scanning, t0);
        s.set_phase(ScanPhase::Done, t0);
        s.stop(ScanStopReason::Throttled, t0);
        s.fail(BackendError::new("internal", "x"), t0);
        let st = s.status(t0);
        assert_eq!(st.phase, ScanPhase::Stopped);
        assert_eq!(st.stop_reason, Some(ScanStopReason::Cancelled));
        assert_eq!(st.error, None);
    }

    #[test]
    fn a_failed_scan_carries_its_error_only_in_the_failed_phase() {
        let (s, t0) = shared();
        s.set_phase(ScanPhase::Scanning, t0);
        assert_eq!(s.status(t0).error, None);
        s.fail(
            BackendError::new("networkUnavailable", "down"),
            t0 + Duration::from_secs(3),
        );
        let st = s.status(t0 + Duration::from_secs(60));
        assert_eq!(st.phase, ScanPhase::Failed);
        assert_eq!(
            st.error.map(|e| e.code),
            Some("networkUnavailable".to_owned())
        );
        assert_eq!(st.elapsed_secs, 3);
    }

    #[test]
    fn the_initial_numbers_of_a_resumed_scan_are_reported() {
        let (s, t0) = shared();
        s.set_initial(40, 25, 125_000, 9_000, true, false);
        s.set_connections(0, 6);
        let st = s.status(t0);
        assert_eq!(
            (st.chunks_total, st.chunks_done, st.messages_done),
            (40, 25, 125_000)
        );
        assert_eq!((st.bytes_today, st.bytes_downloaded), (9_000, 0));
        assert!(st.resumed && !st.restarted);
        assert_eq!((st.connections_active, st.connections_target), (0, 6));
        s.add_bytes(1_000);
        let st = s.status(t0);
        assert_eq!((st.bytes_today, st.bytes_downloaded), (10_000, 1_000));
        s.set_bytes_today(5);
        assert_eq!(s.status(t0).bytes_today, 5);
    }

    #[test]
    fn counters_add_up_and_failed_chunks_are_counted() {
        let (s, t0) = shared();
        s.chunk_committed(100, 70_000, 3, 2);
        s.chunk_committed(50, 35_000, 1, 0);
        s.chunk_failed();
        let st = s.status(t0);
        assert_eq!(
            (st.messages_done, st.chunks_done, st.chunks_failed),
            (150, 2, 1)
        );
        assert_eq!((st.skipped_messages, st.dropped_labels), (4, 2));
        assert_eq!((s.messages_done(), s.bytes_downloaded()), (150, 105_000));
    }

    #[test]
    fn the_backoff_countdown_rounds_up_and_clears() {
        let (s, t0) = shared();
        s.set_phase(ScanPhase::Scanning, t0);
        s.set_backoff(Duration::from_millis(4_500), t0 + Duration::from_secs(10));
        assert_eq!(
            s.status(t0 + Duration::from_secs(10)).throttled_for_secs,
            Some(5)
        );
        assert_eq!(
            s.status(t0 + Duration::from_secs(13)).throttled_for_secs,
            Some(2)
        );
        assert_eq!(
            s.status(t0 + Duration::from_millis(14_500))
                .throttled_for_secs,
            None
        );
        s.set_backoff(Duration::from_secs(30), t0 + Duration::from_secs(20));
        s.set_backoff(Duration::ZERO, t0 + Duration::from_secs(21));
        assert_eq!(
            s.status(t0 + Duration::from_secs(21)).throttled_for_secs,
            None
        );
    }

    #[test]
    fn eta_is_none_without_rate_total_or_remaining_work() {
        assert_eq!(eta_secs(Some(1_000), 0, 0), None);
        assert_eq!(eta_secs(None, 0, 10), None);
        assert_eq!(eta_secs(Some(1_000), 1_000, 10), None);
        assert_eq!(eta_secs(Some(1_000), 2_000, 10), None);
        assert_eq!(eta_secs(Some(1_001), 0, 10), Some(101));
    }

    #[test]
    fn the_snapshot_serializes_no_text_from_anywhere() {
        // The status is numbers and enums: its Debug text holds no free-form field but the error's.
        let (s, t0) = shared();
        let text = format!("{:?}", s.status(t0));
        assert!(!text.contains('/') && !text.contains('@'), "{text}");
    }
}
