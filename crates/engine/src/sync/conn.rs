//! The sync connection (spec 05 section 7.4 step 1 and D11): one `EXAMINE`d connection that runs the commands
//! of the changes and deletions stages and the header fetch of the recovery, one window at a time.
//!
//! It shares the step-4 objects: the `Throttle`, the `DailyBudget`, the timeouts, the writer's channel. It
//! reserves bytes before a command, credits the real ones after it, waits out a throttle, reconnects after a
//! failure (1, 2, 4, 8, 16 s of the configured base) and is recycled after 45 minutes. A command is retried by
//! the caller up to three times; this file only says whether one attempt worked.

use std::ops::ControlFlow;
use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use whosmailing_imap::{ImapError, ReadOnlySession, UidRange};

use crate::credentials::Refusal;
use crate::error::EngineError;
use crate::scan::{
    LOGOUT_BUDGET, MAX_CONSECUTIVE_FAILURES, MAX_RECONNECT_FACTOR, POLL, Reserve, ScanProblem,
    ScanRow, ScanStopReason, SplitMix64, ThrottleDecision, WorkerCtx, WriterMsg, build_row,
    is_fatal, roll_day, sleep_or,
};
use crate::sync::RowUpdate;

/// Most heap bytes the updates of one changes window may hold (64 MiB): a response may carry 64 labels of 256
/// bytes, so the count of responses alone does not bound memory. A window above it fails its attempt and is
/// read again, then given up (the base does not advance).
pub(crate) const MAX_UPDATE_BYTES: usize = 64 * 1024 * 1024;

/// What the reader reported for one command.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stats {
    /// Responses (or UIDs) accepted.
    pub accepted: u32,
    /// Responses the reader skipped.
    pub skipped: u32,
    /// Labels dropped by the reader.
    pub dropped_labels: u32,
    /// Plaintext bytes the command received (set by [`SyncConn::run`]).
    pub bytes: u64,
}

/// One command of a stage and where its answer goes. `out` is cleared at the start of every attempt.
pub(crate) enum Cmd<'a> {
    /// `UID FETCH range (UID FLAGS X-GM-LABELS) (CHANGEDSINCE since)`; at most `cap` responses are kept, more
    /// than that fails the attempt (spec 05 I22).
    Changes {
        range: UidRange,
        since: u64,
        out: &'a mut Vec<RowUpdate>,
        cap: usize,
    },
    /// `UID SEARCH UID range`.
    Search {
        range: UidRange,
        out: &'a mut Vec<u32>,
    },
    /// The step-4 header fetch of a range (recovery).
    Headers {
        range: UidRange,
        out: &'a mut Vec<ScanRow>,
    },
}

/// How one command ended, after the policies were applied.
#[derive(Debug)]
pub(crate) enum Outcome {
    /// The command worked.
    Done(Stats),
    /// The attempt failed (the connection was re-established or will be); the caller may try again.
    Failed,
    /// The run was stopped or failed: nothing more is sent. The reason is in `RunShared`.
    Halted,
}

struct Live {
    session: ReadOnlySession,
    opened: Instant,
}

/// The one connection of the changes and deletions stages.
pub(crate) struct SyncConn {
    ctx: Arc<WorkerCtx>,
    live: Option<Live>,
    /// Consecutive transport failures, `MAX_CONSECUTIVE_FAILURES` of them fail the run.
    failures: u32,
    rng: SplitMix64,
}

/// What to do after a failure.
enum Next {
    Retry,
    Stop,
}

impl SyncConn {
    /// A connection that is opened at the first command.
    pub(crate) fn new(ctx: Arc<WorkerCtx>) -> SyncConn {
        let seed = ctx.seed ^ 0x5EED_5EED_5EED_5EED;
        SyncConn {
            ctx,
            live: None,
            failures: 0,
            rng: SplitMix64::new(seed),
        }
    }

    fn halted(&self) -> bool {
        self.ctx.run.halt.is_cancelled()
    }

    /// Sleeps `d` or until the run is halted; `true` when it was halted.
    async fn pause(&self, d: Duration) -> bool {
        sleep_or(&self.ctx.run.halt, d).await
    }

    fn publish(&self) {
        let c = &self.ctx;
        c.run
            .progress
            .set_connections(c.active.load(Ordering::Relaxed), c.throttle.target());
    }

    fn release(&self, reserve: u64) {
        self.ctx
            .budget
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .release(reserve);
    }

    /// Counts `bytes` into today's budget and the usage counter (the writer adds them to the database).
    async fn credit(&self, bytes: u64) {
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

    fn drop_live(&mut self) {
        if self.live.take().is_some() {
            self.ctx.active.fetch_sub(1, Ordering::Relaxed);
            self.publish();
        }
    }

    /// Closes the connection: `LOGOUT` after a normal end, a plain drop otherwise.
    pub(crate) async fn close(&mut self, graceful: bool) {
        let Some(live) = self.live.take() else {
            return;
        };
        self.ctx.active.fetch_sub(1, Ordering::Relaxed);
        self.publish();
        if graceful {
            let _ = tokio::time::timeout(LOGOUT_BUDGET, live.session.logout()).await;
        }
    }

    /// Opens the connection: token, `EXAMINE`, `UIDVALIDITY` check (a mismatch fails the run).
    async fn connect(&mut self) -> Result<(), EngineError> {
        let ctx = Arc::clone(&self.ctx);
        let mut session = ctx.shared.connect_imap_with(&ctx.email, ctx.imap).await?;
        let status = session.examine(&ctx.mailbox).await?;
        if status.uid_validity != ctx.uid_validity {
            return Err(ScanProblem::UidValidityChanged.into());
        }
        self.credit(session.bytes_received()).await;
        self.live = Some(Live {
            session,
            opened: Instant::now(),
        });
        self.ctx.active.fetch_add(1, Ordering::Relaxed);
        self.publish();
        Ok(())
    }

    /// A failure: fatal ones fail the run; a transport failure counts towards retiring (five in a row fail
    /// the run: there is no other connection to fall back on); then wait and let the caller go on.
    async fn after_failure(&mut self, error: EngineError, transport: bool) -> Next {
        let ctx = Arc::clone(&self.ctx);
        if is_fatal(&error) || matches!(error, EngineError::Scan(ScanProblem::UidValidityChanged)) {
            ctx.run.fail(error);
            return Next::Stop;
        }
        if matches!(error, EngineError::Imap(ImapError::ServerBye)) {
            ctx.throttle.on_too_many_connections();
        }
        if transport {
            self.failures += 1;
            if self.failures >= MAX_CONSECUTIVE_FAILURES {
                ctx.run.fail(error);
                return Next::Stop;
            }
        }
        let factor = (1u32 << self.failures.saturating_sub(1).min(8)).min(MAX_RECONNECT_FACTOR);
        let wait = ctx.timeouts.reconnect_base.saturating_mul(factor);
        let jitter = self.rng.next_u64() % 501;
        let wait = wait + wait.mul_f64(jitter as f64 / 1_000.0);
        if self.pause(wait).await {
            Next::Stop
        } else {
            Next::Retry
        }
    }

    /// Waits for the throttle and the budget, reserves `reserve` bytes and makes sure a connection is open.
    /// `None` when the run was halted (stopped or failed).
    async fn begin(&mut self, reserve: u64) -> Option<()> {
        let ctx = Arc::clone(&self.ctx);
        loop {
            if self.halted() {
                return None;
            }
            roll_day(&ctx).await;
            if self.halted() {
                return None;
            }
            if let Some(wait) = ctx.throttle.remaining(Instant::now()) {
                if self.pause(wait).await {
                    return None;
                }
                continue;
            }
            let granted = ctx
                .budget
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .reserve(reserve);
            match granted {
                Reserve::Granted => {}
                Reserve::Wait => {
                    if self.pause(POLL).await {
                        return None;
                    }
                    continue;
                }
                Reserve::Exhausted => {
                    ctx.run.stop(ScanStopReason::DailyBudget);
                    return None;
                }
            }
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
                        self.release(reserve);
                        return None;
                    }
                    Some(Err(error)) => {
                        self.release(reserve);
                        match self.after_failure(error, true).await {
                            Next::Retry => continue,
                            Next::Stop => return None,
                        }
                    }
                    Some(Ok(())) => {}
                }
            }
            return Some(());
        }
    }

    /// Runs `cmd` once the throttle, the budget and the connection allow it. A throttled answer waits and
    /// sends the same command again (it never counts as a failure; eight rounds in a row stop the run). Any
    /// other error is [`Outcome::Failed`] after the reconnect policy ran.
    pub(crate) async fn run(&mut self, reserve: u64, cmd: &mut Cmd<'_>) -> Outcome {
        let ctx = Arc::clone(&self.ctx);
        loop {
            if self.begin(reserve).await.is_none() {
                return Outcome::Halted;
            }
            let Some(live) = self.live.as_mut() else {
                self.release(reserve);
                continue;
            };
            let before = live.session.bytes_received();
            let result = tokio::select! {
                biased;
                () = ctx.run.halt.cancelled() => None,
                // The whole command is bounded too, as for a chunk (spec 04 section 5.3).
                r = tokio::time::timeout(ctx.timeouts.fetch_total, execute(&mut live.session, cmd)) => {
                    Some(r.unwrap_or(Err(ImapError::Timeout { op: "command" })))
                }
            };
            let bytes = live.session.bytes_received().saturating_sub(before);
            self.release(reserve);
            self.credit(bytes).await;
            match result {
                None => {
                    self.drop_live();
                    return Outcome::Halted;
                }
                Some(Ok(stats)) => {
                    self.failures = 0;
                    ctx.throttle.on_chunk_completed();
                    return Outcome::Done(Stats { bytes, ..stats });
                }
                Some(Err(ImapError::Throttled)) => {
                    let now = Instant::now();
                    match ctx.throttle.on_throttled(now) {
                        ThrottleDecision::Wait(wait) => {
                            ctx.run.progress.set_backoff(wait, now);
                            self.publish();
                            if self.pause(wait).await {
                                return Outcome::Halted;
                            }
                        }
                        ThrottleDecision::GiveUp => {
                            ctx.run.stop(ScanStopReason::Throttled);
                            return Outcome::Halted;
                        }
                    }
                }
                Some(Err(error)) => {
                    let transport = matches!(
                        error,
                        ImapError::Network(_) | ImapError::Timeout { .. } | ImapError::ServerBye
                    );
                    let mut error = EngineError::from(error);
                    if matches!(error, EngineError::Imap(ImapError::AuthRejected)) {
                        // The credentials are no longer valid. The seam decides: OAuth forgets the token, the
                        // next connection gets a fresh one; an app password ends the run (I66).
                        self.drop_live();
                        if ctx.shared.refused(&ctx.email).await == Refusal::Stop {
                            error = EngineError::AppPasswordRejected;
                        }
                    } else if !matches!(&error, EngineError::Imap(e) if is_refusal(e)) {
                        self.drop_live();
                    }
                    return match self.after_failure(error, transport).await {
                        Next::Retry => Outcome::Failed,
                        Next::Stop => Outcome::Halted,
                    };
                }
            }
        }
    }
}

/// `true` for the answers after which the session is still usable (a refused command).
fn is_refusal(error: &ImapError) -> bool {
    matches!(
        error,
        ImapError::Protocol("FETCH refused" | "SEARCH refused" | "bad modseq" | "SEARCH window")
    )
}

/// Takes one changed message into `out` unless the window is full: `Break` when it already holds `cap` updates or
/// `held` (the heap of the kept updates, capacities included, S5-3) is over [`MAX_UPDATE_BYTES`].
fn admit_change(
    out: &mut Vec<RowUpdate>,
    held: &mut usize,
    cap: usize,
    m: &whosmailing_imap::ChangedMessage<'_>,
) -> ControlFlow<()> {
    if out.len() >= cap || *held > MAX_UPDATE_BYTES {
        return ControlFlow::Break(());
    }
    if let Some(update) = RowUpdate::from_changed(m) {
        *held = held.saturating_add(update.heap_bytes());
        out.push(update);
    }
    ControlFlow::Continue(())
}

/// Sends one command and collects its answer into the caller's vector.
async fn execute(session: &mut ReadOnlySession, cmd: &mut Cmd<'_>) -> Result<Stats, ImapError> {
    match cmd {
        Cmd::Changes {
            range,
            since,
            out,
            cap,
        } => {
            out.clear();
            let cap = *cap;
            let mut capped = false;
            let mut held = 0usize;
            let summary = session
                .uid_fetch_changes(*range, *since, |m| {
                    let flow = admit_change(out, &mut held, cap, &m);
                    capped |= flow.is_break();
                    flow
                })
                .await?;
            if capped {
                return Err(ImapError::Protocol("too many change responses"));
            }
            Ok(Stats {
                accepted: summary.accepted,
                skipped: summary.skipped,
                dropped_labels: summary.dropped_labels,
                bytes: 0,
            })
        }
        Cmd::Search { range, out } => {
            let summary = session.uid_search_range(*range, out).await?;
            Ok(Stats {
                accepted: summary.uids,
                ..Stats::default()
            })
        }
        Cmd::Headers { range, out } => {
            out.clear();
            let max_rows = usize::try_from(range.hi() - range.lo() + 1).unwrap_or(usize::MAX);
            let mut capped = false;
            let summary = session
                .uid_fetch_headers(*range, |m| {
                    if out.len() >= max_rows {
                        capped = true;
                        return ControlFlow::Break(());
                    }
                    out.push(build_row(&m));
                    ControlFlow::Continue(())
                })
                .await?;
            if capped {
                return Err(ImapError::Protocol("FETCH cut short"));
            }
            Ok(Stats {
                accepted: summary.accepted,
                skipped: summary.skipped,
                dropped_labels: summary.dropped_labels,
                bytes: 0,
            })
        }
    }
}

#[cfg(test)]
mod cap_tests {
    use std::borrow::Cow;

    use whosmailing_imap::{ChangedMessage, FetchFlags};

    use super::*;

    fn labels(n: usize, each: &str) -> Vec<Cow<'static, str>> {
        (0..n).map(|_| Cow::Owned(each.to_owned())).collect()
    }

    fn change(uid: u32, labels: &[Cow<'_, str>]) -> RowUpdate {
        RowUpdate::from_changed(&ChangedMessage {
            uid,
            flags: Some(FetchFlags::empty()),
            labels: Some(labels),
            modseq: Some(1),
        })
        .expect("an update")
    }

    /// S5-3: 64 `\Starred` labels keep no label, and the update must not keep the room for them either.
    #[test]
    fn dropped_system_labels_leave_no_reserved_room() {
        let l = labels(64, "\\Starred");
        let u = change(1, &l);
        assert_eq!(u.labels.as_ref().map(Vec::len), Some(0));
        assert_eq!(u.labels.as_ref().map(Vec::capacity), Some(0));
        assert!(u.heap_bytes() < std::mem::size_of::<RowUpdate>() + 64);
    }

    /// The cap counts capacity: an update whose vector still has room reserved is charged for it.
    #[test]
    fn heap_bytes_counts_capacity_not_length() {
        let l = labels(1, "work");
        let mut u = change(1, &l);
        let tight = u.heap_bytes();
        if let Some(v) = u.labels.as_mut() {
            v.reserve_exact(63);
        }
        assert!(u.heap_bytes() >= tight + 63 * std::mem::size_of::<String>());
    }

    /// The cap of one window: honest-looking big responses stop the window near 64 MiB, never far past it.
    #[test]
    fn the_window_stops_at_the_byte_cap() {
        let l = labels(64, &"x".repeat(256));
        let (mut out, mut held) = (Vec::new(), 0usize);
        let mut stopped_at = None;
        for uid in 1..=201_000u32 {
            if admit_change(
                &mut out,
                &mut held,
                201_000,
                &ChangedMessage {
                    uid,
                    flags: None,
                    labels: Some(&l),
                    modseq: None,
                },
            )
            .is_break()
            {
                stopped_at = Some(uid);
                break;
            }
        }
        assert!(stopped_at.is_some(), "the cap was never reached");
        assert!(held > MAX_UPDATE_BYTES && held <= MAX_UPDATE_BYTES + 64 * 1024);
        assert!(out.len() < 10_000);
    }

    /// The count cap, and that system labels no longer let 201,000 responses slip past the memory cap unseen.
    #[test]
    fn many_starred_responses_are_counted_at_their_real_size() {
        let l = labels(64, "\\Starred");
        let (mut out, mut held) = (Vec::new(), 0usize);
        for uid in 1..=201_000u32 {
            let flow = admit_change(
                &mut out,
                &mut held,
                201_000,
                &ChangedMessage {
                    uid,
                    flags: Some(FetchFlags::empty()),
                    labels: Some(&l),
                    modseq: Some(1),
                },
            );
            assert!(flow.is_continue());
        }
        let real = out.iter().map(RowUpdate::heap_bytes).sum::<usize>();
        assert_eq!(held, real);
        assert!(held < 64 * 1024 * 1024, "{held}");
        // Before the fix each held 64 * 24 bytes of unseen capacity: 310 MiB for 9 MiB counted.
        assert!(
            out.iter()
                .all(|u| u.labels.as_ref().is_some_and(|v| v.capacity() == 0))
        );
    }
}
