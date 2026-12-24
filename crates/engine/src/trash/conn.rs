//! `Link`: the read-only connection of a Trash move run (spec 07 section 8.3, I37) with the run's retry rules.
//!
//! One `EXAMINE`d connection on `\All` carries the verification and every observation; it never writes. `Link`
//! also owns the policies the two connections of the run share: the throttle backoff (the step-4 schedule), the
//! reconnect budget (at most three per run, with a doubling pause) and the cancel token. The calls that name
//! `uid_fetch_ids` live in `verify.rs` and `observe.rs` only (`make check-net`, check 7).

use std::sync::Arc;
use std::time::{Duration, Instant};

use whosmailing_auth::AccountEmail;
use whosmailing_imap::{ConnectOptions, ImapError, ReadOnlySession, SpecialUse};

use super::problem::TrashProblem;
use crate::Shared;
use crate::error::EngineError;
use crate::scan::{
    Backoff, LOGOUT_BUDGET, MAX_RECONNECT_FACTOR, RunShared, ScanStopReason, ThrottleDecision,
    ThrottlePolicy, sleep_or,
};

/// The capability the Trash move needs before it may open a write connection.
const MOVE_CAPABILITY: &str = "MOVE";

/// Why a stage of the run ended early.
#[derive(Debug)]
pub(crate) enum Stop {
    /// The user cancelled: a clean stop, progress saved.
    Cancelled,
    /// Eight throttle rounds in a row: a clean stop, progress saved.
    Throttled,
    /// The confirmation window answered no, failed, timed out or was cancelled: nothing was written.
    Declined,
    /// A failure: the run fails with this error.
    Failed(EngineError),
}

impl Stop {
    /// The clean-stop reason, `None` for a failure.
    pub(crate) fn reason(&self) -> Option<ScanStopReason> {
        match self {
            Stop::Cancelled => Some(ScanStopReason::Cancelled),
            Stop::Throttled => Some(ScanStopReason::Throttled),
            // A declined window is an ordinary cancelled stop on the wire (spec 07 section 9).
            Stop::Declined => Some(ScanStopReason::Cancelled),
            Stop::Failed(_) => None,
        }
    }
}

impl From<EngineError> for Stop {
    fn from(e: EngineError) -> Self {
        Stop::Failed(e)
    }
}

impl From<ImapError> for Stop {
    fn from(e: ImapError) -> Self {
        Stop::Failed(e.into())
    }
}

impl From<TrashProblem> for Stop {
    fn from(e: TrashProblem) -> Self {
        Stop::Failed(e.into())
    }
}

/// `true` for the failures a new connection may cure: the transport broke or the server hung up.
pub(crate) fn is_transient(error: &ImapError) -> bool {
    matches!(
        error,
        ImapError::Network(_) | ImapError::Timeout { .. } | ImapError::ServerBye
    )
}

/// The read connection and the retry state of the run.
pub(crate) struct Link {
    shared: Arc<Shared>,
    email: AccountEmail,
    options: ConnectOptions,
    /// The `UIDVALIDITY` the plan recorded.
    uidvalidity: u32,
    session: Option<ReadOnlySession>,
    run: Arc<RunShared>,
    backoff: Backoff,
    reconnects: u32,
    max_reconnects: u32,
    reconnect_base: Duration,
    /// Plaintext bytes of the sessions already closed.
    bytes: u64,
}

impl Link {
    /// Connects, checks that the server offers `MOVE` and shows `\All` and `\Trash`, `EXAMINE`s `\All` and checks
    /// its `UIDVALIDITY` against the plan's. Nothing is written anywhere (invariant I37).
    ///
    /// Errors: `Trash(MoveUnsupported | AllMailHidden | TrashHidden | UidValidityChanged)`, `Auth(..)`,
    /// `Imap(..)`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn open(
        shared: &Arc<Shared>,
        email: AccountEmail,
        options: ConnectOptions,
        uidvalidity: u32,
        run: Arc<RunShared>,
        policy: ThrottlePolicy,
        max_reconnects: u8,
        reconnect_base: Duration,
    ) -> Result<Link, EngineError> {
        let seed = u64::from(uidvalidity) ^ 0x9E37_79B9_7F4A_7C15;
        let mut link = Link {
            shared: Arc::clone(shared),
            email,
            options,
            uidvalidity,
            session: None,
            run,
            backoff: Backoff::new(policy, seed),
            reconnects: 0,
            max_reconnects: u32::from(max_reconnects),
            reconnect_base,
            bytes: 0,
        };
        link.establish().await?;
        Ok(link)
    }

    /// A new `EXAMINE`d session, checked as in [`Link::open`].
    async fn establish(&mut self) -> Result<(), EngineError> {
        self.drop_session();
        let mut session = self
            .shared
            .connect_imap_with(&self.email, self.options)
            .await?;
        let checked = async {
            if !session.capabilities().contains(MOVE_CAPABILITY) {
                return Err(EngineError::from(TrashProblem::MoveUnsupported));
            }
            let list = session.list_mailboxes().await?;
            let all = list
                .find_special(SpecialUse::All)
                .filter(|m| m.selectable)
                .ok_or(TrashProblem::AllMailHidden)?
                .clone();
            list.find_special(SpecialUse::Trash)
                .filter(|m| m.selectable)
                .ok_or(TrashProblem::TrashHidden)?;
            let status = session.examine(&all).await?;
            if status.uid_validity != self.uidvalidity {
                return Err(TrashProblem::UidValidityChanged.into());
            }
            Ok(())
        }
        .await;
        match checked {
            Ok(()) => {
                self.session = Some(session);
                Ok(())
            }
            Err(e) => {
                self.bytes = self.bytes.saturating_add(session.bytes_received());
                let _ = tokio::time::timeout(LOGOUT_BUDGET, session.logout()).await;
                Err(e)
            }
        }
    }

    /// The live session.
    ///
    /// Errors: `Internal` when there is none (a bug: every path that drops it re-establishes it first).
    pub(crate) fn session(&mut self) -> Result<&mut ReadOnlySession, Stop> {
        self.session
            .as_mut()
            .ok_or(Stop::Failed(EngineError::Internal(
                "the trash move read connection is closed",
            )))
    }

    /// `Cancelled` when the user asked to stop (checked between commands, never inside one).
    pub(crate) fn check_cancel(&self) -> Result<(), Stop> {
        if self.run.cancel.is_cancelled() {
            Err(Stop::Cancelled)
        } else {
            Ok(())
        }
    }

    /// A `THROTTLED` answer: waits out the backoff (stoppable) or, after the give-up threshold, ends the run
    /// cleanly. The caller retries the same command afterwards.
    pub(crate) async fn throttled(&mut self) -> Result<(), Stop> {
        match self.backoff.on_throttle(Instant::now()) {
            ThrottleDecision::GiveUp => Err(Stop::Throttled),
            ThrottleDecision::Wait(wait) => {
                if sleep_or(&self.run.halt, wait).await {
                    Err(Stop::Cancelled)
                } else {
                    Ok(())
                }
            }
        }
    }

    /// Counts `n` downloaded bytes into the run's progress.
    pub(crate) fn progress_bytes(&self, n: u64) {
        self.run.progress.add_bytes(n);
    }

    /// A command worked: the throttle streak ends.
    pub(crate) fn completed(&mut self) {
        self.backoff.on_chunk_completed();
    }

    /// Counts one reconnection (the budget of the whole run, both connections), then waits `base * 2^(n-1)`.
    ///
    /// Errors: `Failed(cause)` once the budget is spent, `Cancelled` when stopped during the wait.
    pub(crate) async fn spend_reconnect(&mut self, cause: ImapError) -> Result<(), Stop> {
        self.reconnects = self.reconnects.saturating_add(1);
        if self.reconnects > self.max_reconnects {
            return Err(cause.into());
        }
        self.run.progress.trash().reconnected();
        let factor = (1u32 << (self.reconnects - 1).min(8)).min(MAX_RECONNECT_FACTOR);
        if sleep_or(&self.run.halt, self.reconnect_base.saturating_mul(factor)).await {
            return Err(Stop::Cancelled);
        }
        Ok(())
    }

    /// The read connection broke: spends a reconnection and opens a new one.
    pub(crate) async fn lost(&mut self, cause: ImapError) -> Result<(), Stop> {
        self.spend_reconnect(cause).await?;
        self.establish().await?;
        Ok(())
    }

    /// `NOOP` on the read connection, so that its view of All Mail is current before an observation (spec 07
    /// section 5.4). A throttled answer is waited out; a lost connection is replaced (within the reconnect budget):
    /// a new session is fresh, so no `NOOP` is repeated.
    ///
    /// Errors: `Stop::Cancelled`, `Stop::Throttled`, `Stop::Failed(..)`.
    pub(crate) async fn refresh_view(&mut self) -> Result<(), Stop> {
        loop {
            let outcome = self.session()?.refresh_view().await;
            match outcome {
                Ok(bytes) => {
                    self.progress_bytes(bytes);
                    self.completed();
                    return Ok(());
                }
                Err(ImapError::Throttled) => self.throttled().await?,
                Err(e) if is_transient(&e) => return self.lost(e).await,
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Waits `wait` (stoppable): `Cancelled` when the user stops the run meanwhile.
    pub(crate) async fn pause(&mut self, wait: Duration) -> Result<(), Stop> {
        if wait.is_zero() {
            return self.check_cancel();
        }
        if sleep_or(&self.run.halt, wait).await {
            Err(Stop::Cancelled)
        } else {
            Ok(())
        }
    }

    /// A planned renewal (spec 07 D8, D20): `LOGOUT` the read connection and open a new one, `EXAMINE`d afresh.
    /// It is not a recovery, so it does not spend the reconnect budget (I38). The new session sees the mailbox as
    /// it is now.
    pub(crate) async fn renew_planned(&mut self) -> Result<(), Stop> {
        if let Some(session) = self.session.take() {
            self.bytes = self.bytes.saturating_add(session.bytes_received());
            let _ = tokio::time::timeout(LOGOUT_BUDGET, session.logout()).await;
        }
        self.establish().await?;
        Ok(())
    }

    /// Replaces the session after the write connection was lost (both are made again, spec 07 section 8.3).
    pub(crate) async fn renew(&mut self) -> Result<(), Stop> {
        self.establish().await?;
        Ok(())
    }

    fn drop_session(&mut self) {
        if let Some(session) = self.session.take() {
            self.bytes = self.bytes.saturating_add(session.bytes_received());
        }
    }

    /// Closes the session and returns the plaintext bytes this connection received in the run.
    pub(crate) async fn close(&mut self) -> u64 {
        if let Some(session) = self.session.take() {
            self.bytes = self.bytes.saturating_add(session.bytes_received());
            let _ = tokio::time::timeout(LOGOUT_BUDGET, session.logout()).await;
        }
        self.bytes
    }
}
