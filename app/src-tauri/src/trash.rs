//! Tauri-agnostic bodies of the three `trash_*` commands (spec `docs/specs/07-trash.md` section 11.1).
//!
//! The commands in `commands.rs` are thin `async` wrappers; everything they do is here, over the
//! [`TrashEngine`] trait, so the Rust tests drive it with an in-process fake engine (no webview, no network,
//! no keyring, never a fake endpoint: the shell has no `fake-endpoints` feature) and the running app drives it with
//! the real [`Engine`].
//!
//! # What the webview gets and never gets (invariants I9, I37)
//! It sends an account id and a [`Query`](whosmailing_bridge::Query) with a [`PathStep`](whosmailing_bridge::PathStep)
//! (a plan), a batch id and a confirm code (an apply). It never sends, and the requests have no field for, a path,
//! a mailbox name, a UID, a limit or `includeStarred`; unknown fields are rejected when the request is decoded. The
//! engine is called with [`PlanOptions::default`] (starred mail protected, 100,000 messages at most) and
//! [`ApplyOptions::default`], whatever the page says.
//!
//! # Progress and stop
//! A run started by [`apply`] lives in the same slot as a scan ([`ScanSlot`]): the UI polls `scan_status` every
//! 500 ms and stops it with `scan_cancel`; `trash_apply` returns the status once the start sequence is done.
//! There is no `trash_status` and no `trash_cancel`.

use std::future::Future;
use std::sync::Arc;

use whosmailing_bridge::{
    BackendError, ScanStatus, TrashApplyRequest, TrashBatchView, TrashPlan, TrashPlanRequest,
    TrashRefusal,
};
use whosmailing_engine::{
    AccountRef, ApplyOptions, Engine, EngineError, MoveConfirmer, PlanOptions,
};

use crate::accounts::{AccountsEngine, AccountsState, to_wire};
use crate::confirm::native_confirm_supported;
use crate::scan::{ScanControl, ScanEngine, ScanSlot};

/// The part of the engine the Trash move commands use, on top of [`ScanEngine`] (same run handle, same slot).
/// [`Engine`] implements it; the tests implement it with a fake.
pub trait TrashEngine: ScanEngine {
    /// Freezes the selection into a draft batch. Local: never opens a connection.
    fn trash_plan(
        &self,
        account: AccountRef,
        request: TrashPlanRequest,
    ) -> impl Future<Output = Result<TrashPlan, EngineError>> + Send;

    /// The account's batches, newest first. Local, read-only.
    fn trash_batches(
        &self,
        account: AccountRef,
    ) -> impl Future<Output = Result<Vec<TrashBatchView>, EngineError>> + Send;

    /// Starts the run (a dry run when the request has no code) in the scan slot and returns its handle. The
    /// `confirmer` is asked once, after the verification of a real run (I44).
    fn trash_apply(
        &self,
        account: AccountRef,
        request: TrashApplyRequest,
        confirmer: Arc<dyn MoveConfirmer>,
    ) -> impl Future<Output = Result<Self::Scan, EngineError>> + Send;
}

impl TrashEngine for Engine {
    async fn trash_plan(
        &self,
        account: AccountRef,
        request: TrashPlanRequest,
    ) -> Result<TrashPlan, EngineError> {
        Engine::trash_plan(self, account, request, PlanOptions::default()).await
    }

    async fn trash_batches(&self, account: AccountRef) -> Result<Vec<TrashBatchView>, EngineError> {
        Engine::trash_batches(self, account).await
    }

    async fn trash_apply(
        &self,
        account: AccountRef,
        request: TrashApplyRequest,
        confirmer: Arc<dyn MoveConfirmer>,
    ) -> Result<Self::Scan, EngineError> {
        // `ApplyOptions::default()`: `allow_unprotected_starred` is false, so a batch whose plan does not protect
        // starred mail or drafts is refused with `unprotectedPlan`, a dry run included (spec 07 D10, S7-2).
        Engine::trash_apply(self, account, request, ApplyOptions::default(), confirmer).await
    }
}

/// `trash_plan`: freezes the node of the view into a draft batch and returns the plan (count, size, period,
/// what the protections left out, a sample, the confirm code, the expiry). Nothing is sent to Gmail.
///
/// # Errors
/// `scanBusy` (a run is active), `trashRefused` (`details.reason`: `demoDatabase`, `noCompleteScan`,
/// `fullScanNeeded`, `planEmpty`, `planTooLarge`), `accountNotFound`, the store codes.
pub async fn plan<E: AccountsEngine + TrashEngine>(
    accounts: &AccountsState<E>,
    request: TrashPlanRequest,
) -> Result<TrashPlan, BackendError> {
    let engine = accounts.engine()?;
    engine
        .trash_plan(AccountRef::Id(request.account_id), request)
        .await
        .map_err(|e| to_wire(&e))
}

/// [`plan`] for a given platform (spec 08 D5): the plan of the engine with `nativeConfirm` set from
/// [`native_confirm_supported`]. The engine says `true` (it has no window); the shell overwrites it on a platform where
/// the native window was never seen, so the dialog can say the move is unavailable here. The plan itself is local and
/// works everywhere. The commands call this with [`CURRENT_PLATFORM`]; the tests pass any name.
///
/// # Errors
/// As [`plan`].
pub async fn plan_on<E: AccountsEngine + TrashEngine>(
    platform: &str,
    accounts: &AccountsState<E>,
    request: TrashPlanRequest,
) -> Result<TrashPlan, BackendError> {
    let mut plan = plan(accounts, request).await?;
    plan.native_confirm = native_confirm_supported(platform);
    Ok(plan)
}

/// [`apply`] for a given platform (spec 08 D5): a request **with** a confirm code on a platform where the native window
/// was never seen is refused with `trashRefused` / `unsupportedPlatform` before the engine is even built, so no
/// confirmer is asked, no connection exists and nothing is read. A dry run (no code) is read-only and works everywhere.
/// A malformed request is still `badRequest` first. The commands call this with [`CURRENT_PLATFORM`].
///
/// # Errors
/// As [`apply`], plus `trashRefused` (`unsupportedPlatform`).
pub async fn apply_on<E: AccountsEngine + TrashEngine>(
    platform: &str,
    accounts: &AccountsState<E>,
    slot: &ScanSlot<E::Scan>,
    request: TrashApplyRequest,
    confirmer: Arc<dyn MoveConfirmer>,
) -> Result<ScanStatus, BackendError> {
    request.validate()?;
    if request.confirm_code.is_some() && !native_confirm_supported(platform) {
        return Err(TrashRefusal::UnsupportedPlatform.to_error());
    }
    apply(accounts, slot, request, confirmer).await
}

/// `trash_batches`: the batches of the account, newest first. Local, read-only.
///
/// # Errors
/// `accountNotFound`, the store codes.
pub async fn batches<E: AccountsEngine + TrashEngine>(
    accounts: &AccountsState<E>,
    account_id: u32,
) -> Result<Vec<TrashBatchView>, BackendError> {
    let engine = accounts.engine()?;
    engine
        .trash_batches(AccountRef::Id(account_id))
        .await
        .map_err(|e| to_wire(&e))
}

/// [`batches`] for a given platform (spec 08 D5): every row carries `nativeConfirm` from [`native_confirm_supported`],
/// like the plan, so a batch resumed from the list is gated the same way. The engine says `true` (it has no window);
/// the shell overwrites it. The command calls this with [`CURRENT_PLATFORM`]; the tests pass any name.
///
/// # Errors
/// As [`batches`].
pub async fn batches_on<E: AccountsEngine + TrashEngine>(
    platform: &str,
    accounts: &AccountsState<E>,
    account_id: u32,
) -> Result<Vec<TrashBatchView>, BackendError> {
    let supported = native_confirm_supported(platform);
    let mut list = batches(accounts, account_id).await?;
    for batch in &mut list {
        batch.native_confirm = supported;
    }
    Ok(list)
}

/// `trash_apply`: starts the run of one batch and returns the snapshot (`kind: trash`), which is at
/// `connecting`, `planning` or `scanning` once the start sequence is done. A request without a code is a dry run:
/// read-only verification, nothing written. The handle is kept in `slot` for `scan_status` and `scan_cancel`.
///
/// The shape of the request ([`TrashApplyRequest::validate`]: a positive batch id and a code of twelve
/// lower-case hex characters, or none) is checked **before** the engine is even built.
///
/// `confirmer` is required (I44): the production caller passes the one [`NativeConfirmer`](crate::confirm::NativeConfirmer)
/// of the process, so every real move waits for the native window and a second request cannot open a second one.
///
/// # Errors
/// `badRequest` (a malformed request), `scanBusy`, `busy` (another run holds `<db>.lock`), `trashRefused`
/// (`demoDatabase`, `noCompleteScan`, `fullScanNeeded`, `planExpired`, `unprotectedPlan`, `planChanged`, `confirmMismatch`,
/// `batchNotFound`, `alreadyDone`, `allMailHidden`, `trashHidden`, `moveUnsupported`), `imapProtocol`
/// (`uidValidityChanged`, `verifyMismatch`, `moveRefused`), `accountNotFound`, the authentication, network and store
/// codes.
pub async fn apply<E: AccountsEngine + TrashEngine>(
    accounts: &AccountsState<E>,
    slot: &ScanSlot<E::Scan>,
    request: TrashApplyRequest,
    confirmer: Arc<dyn MoveConfirmer>,
) -> Result<ScanStatus, BackendError> {
    request.validate()?;
    let engine = accounts.engine()?;
    let handle = engine
        .trash_apply(AccountRef::Id(request.account_id), request, confirmer)
        .await
        .map_err(|e| to_wire(&e))?;
    let handle = Arc::new(handle);
    slot.set(Arc::clone(&handle));
    Ok(handle.status())
}
