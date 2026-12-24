//! The Trash move run of step 7 (spec `docs/specs/07-trash.md` section 8): freeze a selection into a batch, verify
//! it read-only against Gmail, and move the verified mail to Gmail Trash.
//!
//! The pure parts are [`decide`] (the refusal tables of 8.2), [`plan`] (`freeze`, 8.4), [`verify`] (`classify`) and
//! [`problem`] (`TrashProblem`), with the two option structs of 8.1. The rest holds the three `Engine` methods
//! (`trash_plan`, `trash_batches`, `trash_apply`), `mover.rs` (the only caller of `TrashMoveSession` and
//! `MoveAuthorization::new`), `observe.rs`, `remove.rs` and `progress.rs`.

mod api;
mod confirm;
mod conn;
mod decide;
mod mover;
mod observe;
mod plan;
mod problem;
mod progress;
mod remove;
mod run;
mod verify;

pub use confirm::{CliConfirm, ConfirmAnswer, ConfirmFacts, ConfirmSample, LeftOut, MoveConfirmer};
#[cfg(feature = "fake-endpoints")]
pub use confirm::{Script, ScriptedConfirmer};
pub use observe::ObservePolicy;
pub use problem::TrashProblem;
pub(crate) use progress::TrashCounters;

use std::sync::Arc;
use std::time::Duration;

use whosmailing_bridge::TrashApplyRequest;

use crate::Engine;
use crate::accounts::AccountRef;
use crate::error::EngineError;
use crate::scan::{ScanHandle, ScanTimeouts, ThrottlePolicy, system_unix_secs};

/// Most messages in one batch (spec 07 D7): a larger selection is refused with its count and the user narrows
/// it. The store enforces the same number (`whosmailing_store::MAX_TRASH_MOVE_ITEMS`), and so does the guard.
pub const MAX_BATCH_MESSAGES: u32 = 100_000;
/// Seconds in a day.
pub(crate) const SECS_PER_DAY: i64 = 86_400;
/// Messages shown in the confirmation sample (the ten largest, spec 07 section 8.4).
pub(crate) const SAMPLE_ROWS: usize = 10;
/// UIDs per `UID MOVE` and per verification fetch (spec 07 D7); the default of [`ApplyOptions::move_chunk`].
pub const DEFAULT_MOVE_CHUNK: u32 = 500;
/// How long a run waits for the confirmation window (spec 07 D20).
pub const DEFAULT_CONFIRM_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Reconnects allowed in one run (spec 07 D7); the default of [`ApplyOptions::connections_reconnects`].
pub const DEFAULT_RECONNECTS: u8 = 3;

/// Options of `Engine::trash_plan` (spec 07 section 8.1).
#[derive(Clone, Copy, Debug)]
pub struct PlanOptions {
    /// Keep starred mail in the plan (D10). The CLI only; the UI and the DTOs have no way to set it. Default false.
    pub include_starred: bool,
    /// Most messages in the plan, at most 100,000 (D7).
    pub max_messages: u32,
    /// The clock, in Unix seconds (a function pointer so that tests can fix it).
    pub now: fn() -> i64,
}

/// Options of `Engine::trash_apply` (spec 07 section 8.1).
#[derive(Clone, Copy, Debug)]
pub struct ApplyOptions {
    /// Reconnects allowed in one run (3, D7).
    pub connections_reconnects: u8,
    /// Backoff of a throttled move (the step-4 object).
    pub throttle: ThrottlePolicy,
    /// UIDs per `UID MOVE`, 1 to 500 (a test knob; the default is 500).
    pub move_chunk: u32,
    /// The time budgets of the run (the step-4 object).
    pub timeouts: ScanTimeouts,
    /// The clock, in Unix seconds.
    pub unix_clock: fn() -> i64,
    /// CLI only (D10): lets a record with `protectStarred` false be applied. `Default` is false; the shell never
    /// sets it. A record with `protectDrafts` false is never applied.
    pub allow_unprotected_starred: bool,
    /// How long the run waits for the confirmer (D20): 10 minutes; a test knob.
    pub confirm_timeout: Duration,
    /// The waits between the observation rounds of a slice (spec 07 section 5.4): 1, 3 and 6 s; a test knob.
    pub observe: ObservePolicy,
}

impl Engine {
    /// Starts the run of a batch in the scan slot and returns its handle once the read-only connection is open:
    /// a **dry run** (`confirm_code` null: the verification only, nothing written, no write connection) or, with
    /// the batch's confirm code, the move of the verified messages to Gmail's Trash (spec 07 section 8.3). Poll
    /// `scan_status` (`kind: trash`, `trash.outcome` once terminal), stop with `cancel_scan`; rerunning
    /// the same request resumes an interrupted batch.
    ///
    /// Errors: `Trash(..)` (`BatchNotFound`, `DemoDatabase`, `Busy`, `AlreadyDone`, `PlanExpired`,
    /// `FullScanNeeded`, `NoCompleteScan`, `PlanChanged`, `ConfirmMismatch`, `MoveUnsupported`, `AllMailHidden`,
    /// `TrashHidden`, `UidValidityChanged`), `DatabaseBusy`, `AccountNotFound`, `InvalidEmail`, `Auth(..)`,
    /// `Imap(..)`, `Store(..)`; `handle.wait()` adds `Trash(VerifyMismatch | MoveRefused)` and the rest.
    ///
    /// `confirmer` is required (I44): it is asked after the verification of a real run, never for a dry run, and
    /// nothing is written unless it answers `Confirmed` (a `Declined`, a timeout, a panic or a cancel leave the batch
    /// a `Draft` and the run `Stopped` with `TrashSummary.state: declined`).
    pub async fn trash_apply(
        &self,
        account: AccountRef,
        req: TrashApplyRequest,
        opts: ApplyOptions,
        confirmer: Arc<dyn MoveConfirmer>,
    ) -> Result<ScanHandle, EngineError> {
        run::start(&self.shared, account, req, opts, confirmer).await
    }
}

impl Default for PlanOptions {
    /// What the shell uses: starred mail protected, the 100,000 cap, the system clock.
    fn default() -> Self {
        PlanOptions {
            include_starred: false,
            max_messages: MAX_BATCH_MESSAGES,
            now: system_unix_secs,
        }
    }
}

impl Default for ApplyOptions {
    /// What the CLI and the shell use: three reconnects, 500 UIDs per command, the step-4 throttle and timeouts,
    /// the system clock.
    fn default() -> Self {
        ApplyOptions {
            connections_reconnects: DEFAULT_RECONNECTS,
            throttle: ThrottlePolicy::default(),
            move_chunk: DEFAULT_MOVE_CHUNK,
            timeouts: ScanTimeouts::default(),
            unix_clock: system_unix_secs,
            allow_unprotected_starred: false,
            confirm_timeout: DEFAULT_CONFIRM_TIMEOUT,
            observe: ObservePolicy::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_batch_cap_is_the_stores() {
        assert_eq!(MAX_BATCH_MESSAGES, whosmailing_store::MAX_TRASH_MOVE_ITEMS);
        assert_eq!(MAX_BATCH_MESSAGES, 100_000);
    }

    #[test]
    fn defaults_are_the_spec_values() {
        let p = PlanOptions::default();
        assert!(!p.include_starred, "the UI can never include starred mail");
        assert_eq!(p.max_messages, 100_000);
        let a = ApplyOptions::default();
        assert_eq!((a.connections_reconnects, a.move_chunk), (3, 500));
        assert_eq!(a.move_chunk, whosmailing_imap::MAX_SET_UIDS);
        assert!(!a.allow_unprotected_starred);
        assert_eq!(a.confirm_timeout, Duration::from_secs(600));
        assert_eq!(
            a.observe.waits.iter().map(Duration::as_secs).sum::<u64>(),
            10,
            "four rounds, 10 s of waiting in all"
        );
    }
}
