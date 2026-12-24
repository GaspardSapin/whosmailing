//! `Engine::trash_apply`: the run of spec 07 section 8.3, in the scan slot (`ScanKind::Trash`, D11).
//!
//! The start sequence takes `<db>.lock` (never waits), opens the database, **reads the batch's items once**
//! (`RunItems`, D21, I45: digest, verification and move all use that one list, so a row inserted into
//! `trash_move_items` later is never verified or moved), decides (`decide_apply`, pure), loads or reuses the live
//! model and opens the **read-only** connection: every refusal that does not need the user's mail happens here,
//! before any write-capable connection exists (invariant I37). The driver task then verifies the list against Gmail
//! (S1), and, with a confirm code, asks the [`MoveConfirmer`] (D20, I44), verifies again (S2) because the window
//! may have been open for minutes, checks the database digest against the in-memory one, and only then confirms the
//! batch, journals and moves **S1 and S2** slice by slice, observes each outcome on the read connection (D8) and
//! removes the moved rows locally (D12).
//!
//! No lock on the live model is held while the confirmer is pending, so the treemap keeps answering.
//!
//! Cancel is honoured between slices; a `UID MOVE` in flight completes and is observed before the run stops.
//! A `Declined` answer, a timeout, a panic of the confirmer or a cancel while it is pending write nothing and leave
//! the batch as it was. Whatever stops a move, the next `apply` with the same code resumes it: `Sending` items are
//! observed first, then everything still open is verified again.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use std::sync::RwLock;
use whosmailing_bridge::{
    TrashApplyRequest, TrashOutcome, TrashRuleRecord, TrashSample, TrashStage, TrashSummary,
    TrashSummaryState, TrashVerifyReport,
};
use whosmailing_imap::ImapError;
use whosmailing_model::Model;
use whosmailing_store::{
    BatchState, DbLock, DigestRecord, ItemState, Store, StoreError, TrashMoveCounts, TrashMoveItem,
    confirm_code, digest_batch, digest_from_hex,
};

use super::api::{digest_record, wire_sample};
use super::confirm::{Asked, MoveConfirmer, Whose, ask, facts};
use super::conn::{Link, Stop, is_transient};
use super::decide::{ApplyDecideInput, ApplyDecision, BatchFacts, MoveFrom, decide_apply};
use super::mover::Mover;
use super::observe::{observe, settle};
use super::problem::TrashProblem;
use super::remove::{SharedStore, lock, poisoned, record_moved};
use super::verify::{Verification, verify_items};
use super::{ApplyOptions, SAMPLE_ROWS};
use crate::Shared;
use crate::accounts::AccountRef;
use crate::error::EngineError;
use crate::live_model::Fingerprint;
use crate::scan::{
    DEFAULT_DAILY_LIMIT_BYTES, ModelSource, RunShared, ScanHandle, ScanPhase, ScanReport,
    ScanShared, ScanSummary, day_of, find_mailbox, lock_error, summary_of,
};

/// What the start sequence hands to the driver.
struct Staged {
    lock: DbLock,
    store: Store,
    model: ModelSource,
    decision: ApplyDecision,
    batch: i64,
    state: BatchState,
    mailbox: u16,
    record: TrashRuleRecord,
    /// The digest of `items` and `record`, computed in memory (D21).
    digest: [u8; 32],
    /// The batch's items, read once: the only list this run ever uses (D21, I45).
    items: Vec<(TrashMoveItem, ItemState)>,
    counts: TrashMoveCounts,
}

/// Starts the run (spec 07 section 8.3 step 1) and returns its handle once the read connection is open.
///
/// Errors: `Trash(..)` (`BatchNotFound`, `DemoDatabase`, `Busy`, `AlreadyDone`, `PlanExpired`,
/// `FullScanNeeded`, `NoCompleteScan`, `PlanChanged`, `UnprotectedPlan`, `ConfirmMismatch`, `MoveUnsupported`,
/// `AllMailHidden`, `TrashHidden`, `UidValidityChanged`), `DatabaseBusy`, `AccountNotFound`, `InvalidEmail`,
/// `Auth(..)`, `Imap(..)`, `Store(..)`.
pub(crate) async fn start(
    shared: &Arc<Shared>,
    account: AccountRef,
    req: TrashApplyRequest,
    opts: ApplyOptions,
    confirmer: Arc<dyn MoveConfirmer>,
) -> Result<ScanHandle, EngineError> {
    let resolved = shared.resolve_account(account).await?;
    let progress = Arc::new(ScanShared::new(
        resolved.id,
        DEFAULT_DAILY_LIMIT_BYTES,
        Instant::now(),
    ));
    let run = Arc::new(RunShared::new(resolved.id, Arc::clone(&progress)));
    shared.scans.begin(&run)?;
    progress.trash().begin(req.batch_id, req.is_dry_run(), 0);
    // A caller that drops this future must not leave the slot "running" for ever.
    let mut abandoned = Abandoned(Some(Arc::clone(&progress)));
    let outcome = sequence(shared, &resolved, req, opts, &run, confirmer).await;
    abandoned.0 = None;
    match outcome {
        Ok(handle) => Ok(handle),
        Err(error) => {
            progress.fail(error.to_backend_error(), Instant::now());
            Err(error)
        }
    }
}

/// Marks the run failed when the future of [`start`] is dropped before it ends.
struct Abandoned(Option<Arc<ScanShared>>);

impl Drop for Abandoned {
    fn drop(&mut self) {
        if let Some(progress) = self.0.take() {
            progress.fail(
                whosmailing_bridge::BackendError::new(
                    "internal",
                    "the trash move start was abandoned",
                ),
                Instant::now(),
            );
        }
    }
}

async fn sequence(
    shared: &Arc<Shared>,
    resolved: &crate::accounts::Resolved,
    req: TrashApplyRequest,
    opts: ApplyOptions,
    run: &Arc<RunShared>,
    confirmer: Arc<dyn MoveConfirmer>,
) -> Result<ScanHandle, EngineError> {
    let progress = &run.progress;
    if req.account_id != resolved.id {
        return Err(TrashProblem::BatchNotFound.into());
    }
    progress.set_phase(ScanPhase::Planning, Instant::now());
    let (owner, account, now) = (Arc::clone(shared), resolved.id, (opts.unix_clock)());
    let dry_run = req.is_dry_run();
    let allow_unprotected = opts.allow_unprotected_starred;
    let staged =
        crate::blocking(move || stage(&owner, account, &req, now, allow_unprotected)).await?;
    let Staged {
        lock,
        store,
        model,
        decision,
        batch,
        state,
        mailbox,
        record,
        digest,
        items,
        counts,
    } = staged;
    let (move_from, dry) = match decision {
        ApplyDecision::DryRun => (None, true),
        ApplyDecision::Move { from } => (Some(from), false),
        ApplyDecision::Refuse(problem) => return Err(problem.into()),
    };
    debug_assert_eq!(dry, dry_run);
    let items_total = counts.planned();
    progress.trash().begin(batch, dry, items_total);
    progress.trash().set_moved(counts.moved.count);

    // The read-only connection: capability, roles, `EXAMINE`, `UIDVALIDITY`. Still nothing written.
    let imap = shared.scan_imap_options(opts.timeouts.idle);
    let link = Link::open(
        shared,
        resolved.email.clone(),
        imap,
        record.uidvalidity,
        Arc::clone(run),
        opts.throttle,
        opts.connections_reconnects,
        opts.timeouts.reconnect_base,
    )
    .await?;
    progress.set_phase(ScanPhase::Scanning, Instant::now());

    let model = model.into_shared();
    let driver = Driver {
        shared: Arc::clone(shared),
        run: Arc::clone(run),
        link,
        mover: None,
        store: Arc::new(Mutex::new(store)),
        lock,
        model: Arc::clone(&model),
        email: resolved.email.clone(),
        imap,
        opts,
        confirmer,
        account,
        batch,
        mailbox,
        drec: digest_record(&record),
        record,
        digest,
        dry_run: dry,
        move_from,
        state,
        items,
        counts,
        confirmed: false,
        last_moved_at: None,
    };
    let join = tokio::spawn(driver.run());
    Ok(ScanHandle::new(Arc::clone(run), model, join))
}

/// The blocking part of the start sequence: the lock, the database, the one read of the items, the decision, the
/// model.
fn stage(
    shared: &Arc<Shared>,
    account: u32,
    req: &TrashApplyRequest,
    now: i64,
    allow_unprotected_starred: bool,
) -> Result<Staged, EngineError> {
    let path = shared.config.db_path.clone();
    let lock = DbLock::acquire(&path).map_err(lock_error)?;
    let store = match Store::open_existing(&path) {
        Ok(store) => store,
        Err(StoreError::NotFound(_)) => return Err(EngineError::AccountNotFound),
        Err(e) => return Err(e.into()),
    };
    let demo = store.meta("demo_seed")?.is_some();
    let batch = req.batch_id;
    let mailbox_id = find_mailbox(&store, account)?;
    let mailbox_state = mailbox_id.map(|id| store.mailbox_state(id)).transpose()?;
    let stored = match store.trash_move_rule_json(batch) {
        Ok(row) => Some(row),
        Err(StoreError::NotFound(_)) => None,
        Err(e) => return Err(e.into()),
    };
    let mine = stored.as_ref().is_some_and(|(owner, ..)| *owner == account);
    let record = stored
        .as_ref()
        .and_then(|(.., json)| TrashRuleRecord::from_json(json).ok());
    // The one read of the items (D21): digest, verification and move all use this vector.
    let items = if mine {
        store.trash_move_items(batch)?
    } else {
        Vec::new()
    };
    // A forged item that names another mailbox, or a record that does: the list is not the plan's.
    let consistent = mailbox_id.is_some()
        && items.iter().all(|(i, _)| Some(i.mailbox) == mailbox_id)
        && record
            .as_ref()
            .is_some_and(|r| Some(r.mailbox) == mailbox_id);
    let recomputed = match record.as_ref().filter(|_| mine) {
        Some(record) => digest_of(record, &items),
        None => [0; 32],
    };
    let facts = stored
        .as_ref()
        .map(|(owner, state, created_at, _)| BatchFacts {
            account_id: *owner,
            state: *state,
            created_at: *created_at,
            plan_uidvalidity: record.as_ref().map_or_else(
                || mailbox_state.as_ref().map_or(0, |m| m.uidvalidity),
                |r| r.uidvalidity,
            ),
            recorded_digest: record
                .as_ref()
                .filter(|_| consistent)
                .and_then(|r| digest_from_hex(&r.digest)),
            legacy_record: record.as_ref().is_some_and(|r| !r.is_current()),
            protect_starred: record.as_ref().is_none_or(|r| r.protect_starred),
            protect_drafts: record.as_ref().is_none_or(|r| r.protect_drafts),
        });
    let decision = decide_apply(&ApplyDecideInput {
        batch: facts,
        account_id: account,
        demo,
        run_active: false,
        lock_held: false,
        now,
        mailbox: mailbox_state.as_ref(),
        recomputed_digest: recomputed,
        code: req.confirm_code.as_deref(),
        allow_unprotected_starred,
    });
    if let ApplyDecision::Refuse(problem) = decision {
        return Err(problem.into());
    }
    // `decide_apply` only lets a readable record, a known mailbox and a batch of this account through.
    let (Some(record), Some(facts), Some(mailbox)) = (record, facts, mailbox_id) else {
        return Err(TrashProblem::PlanChanged.into());
    };
    let counts = store.trash_move_counts(batch)?;
    let model = match shared
        .live_models
        .is_cached()
        .then(|| Fingerprint::read(&store))
        .transpose()?
        .and_then(|fingerprint| shared.live_models.reuse(&fingerprint))
    {
        Some(model) => ModelSource::Reused(model),
        None => ModelSource::Loaded(Box::new(store.load_model()?)),
    };
    Ok(Staged {
        lock,
        store,
        model,
        decision,
        batch,
        state: facts.state,
        mailbox,
        record,
        digest: recomputed,
        items,
        counts,
    })
}

/// The digest of the run's own list under `record` (spec 07 section 7.3): the items that are not `Cancelled`, in
/// the order they were read (ascending by `(mailbox, uid)`).
fn digest_of(record: &TrashRuleRecord, items: &[(TrashMoveItem, ItemState)]) -> [u8; 32] {
    let open: Vec<TrashMoveItem> = items
        .iter()
        .filter(|(_, state)| *state != ItemState::Cancelled)
        .map(|(item, _)| *item)
        .collect();
    digest_batch(&digest_record(record), &open)
}

/// How a slice of a move ended, once observed.
struct Slice {
    /// The move itself failed in a way that stops the run after the observation.
    error: Option<Stop>,
    /// UIDs Gmail still showed after the last observation round (recorded `Failed`).
    still_shown: u32,
}

/// The task that runs the stages and decides how the run ends.
struct Driver {
    shared: Arc<Shared>,
    run: Arc<RunShared>,
    link: Link,
    mover: Option<Mover>,
    store: SharedStore,
    lock: DbLock,
    model: Arc<RwLock<Model>>,
    email: whosmailing_auth::AccountEmail,
    imap: whosmailing_imap::ConnectOptions,
    opts: ApplyOptions,
    confirmer: Arc<dyn MoveConfirmer>,
    account: u32,
    batch: i64,
    mailbox: u16,
    /// The digest-bound record, as stored.
    record: TrashRuleRecord,
    /// The record's digest inputs, kept to recompute the database digest before the confirmation is committed.
    drec: DigestRecord,
    /// The in-memory digest of the run's list (D21).
    digest: [u8; 32],
    dry_run: bool,
    move_from: Option<MoveFrom>,
    state: BatchState,
    /// The run's one list (D21, I45): read once at the start, never read again.
    items: Vec<(TrashMoveItem, ItemState)>,
    counts: TrashMoveCounts,
    /// The batch left `Draft` (it is `Confirmed` or `Running` in the database).
    confirmed: bool,
    /// Unix time of the last slice observed moved.
    last_moved_at: Option<i64>,
}

impl Driver {
    /// Runs `f` on the store on a blocking thread.
    async fn db<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Store) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, EngineError> {
        let store = Arc::clone(&self.store);
        crate::blocking(move || f(&mut lock(&store)).map_err(EngineError::from)).await
    }

    fn counters(&self) -> &super::progress::TrashCounters {
        self.run.progress.trash()
    }

    async fn run(mut self) -> Result<ScanReport, EngineError> {
        let ticker_done = tokio_util::sync::CancellationToken::new();
        let ticker = {
            let (progress, done) = (Arc::clone(&self.run.progress), ticker_done.clone());
            tokio::spawn(async move {
                while !crate::scan::sleep_or(&done, std::time::Duration::from_secs(1)).await {
                    progress.tick(Instant::now());
                }
            })
        };
        let result = self.body().await;
        ticker_done.cancel();
        let _ = ticker.await;
        self.finish(result).await
    }

    /// The stages (spec 07 section 8.3): observe what a lost move left `Sending`, verify (S1), then for a real run
    /// ask, verify again (S2), commit the confirmation and move.
    async fn body(&mut self) -> Result<(), Stop> {
        let resumed = !self.dry_run && self.state != BatchState::Draft;
        if resumed {
            self.observe_sent().await?;
        }
        let candidates = self.candidates();
        let total = candidates.len() as u64;
        self.counters().set_stage(TrashStage::Verifying);
        self.run.progress.set_progress(total, 0);
        let (progress, base) = (
            Arc::clone(&self.run.progress),
            (self.counts.gone.count, self.counts.protected.count),
        );
        let protect_starred = self.record.protect_starred;
        let first = verify_items(
            &mut self.link,
            &candidates,
            protect_starred,
            |v: &Verification, done| {
                let (ok, gone, prot) = (
                    u32::try_from(v.verified.len()).unwrap_or(u32::MAX),
                    u32::try_from(v.gone.len()).unwrap_or(u32::MAX),
                    u32::try_from(v.protected.len()).unwrap_or(u32::MAX),
                );
                progress.trash().set_verdicts(
                    ok,
                    base.0.saturating_add(gone),
                    base.1.saturating_add(prot),
                );
                progress.set_progress(total, done as u64);
            },
        )
        .await?;
        if self.dry_run {
            // A dry run writes nothing, so it does not read a `Sending` or `Failed` item as moved: one that is
            // absent is neither reported nor counted as gone (a real run would record it as moved first).
            let mut first = first;
            let sent = self.sent_keys();
            first.gone.retain(|key| !sent.contains(key));
            let report = self.verify_report(&first).await?;
            self.counters().set_outcome(TrashOutcome::Verify(report));
            return Ok(());
        }
        if first.verified.is_empty() {
            // Nothing is left to move: no question to ask. The classes are recorded and the batch ends.
            self.commit(&first, &Verification::default(), resumed)
                .await?;
            return Ok(());
        }

        // Ask (D20, I44). No write-capable connection exists yet, nothing is written, and no lock on the live
        // model is held while the window is open.
        self.link.check_cancel()?;
        self.counters().set_stage(TrashStage::AwaitingConfirmation);
        let sent = {
            let (model, mailbox, items) = (
                Arc::clone(&self.model),
                self.mailbox,
                first.verified.clone(),
            );
            crate::blocking(move || sent_among(&model, mailbox, &items)).await?
        };
        let shown = facts(
            self.batch,
            Whose {
                account: self.email.as_str(),
                sent,
            },
            &first.verified,
            &self.record,
            u32::try_from(first.gone.len()).unwrap_or(u32::MAX),
            u32::try_from(first.protected.len()).unwrap_or(u32::MAX),
            resumed,
        );
        match ask(
            &self.confirmer,
            shown,
            self.opts.confirm_timeout,
            &self.run.cancel,
        )
        .await
        {
            Asked::Confirmed => {}
            Asked::Declined | Asked::Cancelled => return Err(Stop::Declined),
        }

        // The read connection sat behind the window and a session sees only what it was told: a star, a draft or a
        // deletion made while the window was open would be missed. S2 therefore always runs on a new connection (a
        // planned renewal, not a reconnect: D20, I38) (amended 2026-12-22).
        self.counters().set_stage(TrashStage::Verifying);
        self.link.renew_planned().await?;
        let second =
            verify_items(&mut self.link, &first.verified, protect_starred, |_, _| {}).await?;
        self.counters().set_verdicts(
            u32::try_from(second.verified.len()).unwrap_or(u32::MAX),
            base.0.saturating_add(
                u32::try_from(first.gone.len() + second.gone.len()).unwrap_or(u32::MAX),
            ),
            base.1.saturating_add(
                u32::try_from(first.protected.len() + second.protected.len()).unwrap_or(u32::MAX),
            ),
        );
        self.commit(&first, &second, resumed).await?;
        if second.verified.is_empty() {
            return Ok(());
        }
        // What moves is S1 intersected with S2: `second` only holds items of `first`, and only the ones still fine.
        self.moves(&second.verified).await
    }

    /// The items the verification covers: open ones of the run's own list (D21), ascending by UID.
    fn candidates(&self) -> Vec<TrashMoveItem> {
        self.items
            .iter()
            .filter(|(_, st)| {
                matches!(
                    st,
                    ItemState::Queued | ItemState::Failed | ItemState::Sending
                )
            })
            .map(|(item, _)| *item)
            .collect()
    }

    /// The `(mailbox, uid)` of the items an earlier run sent (`Sending` or `Failed`).
    fn sent_keys(&self) -> std::collections::HashSet<(u16, u32)> {
        self.items
            .iter()
            .filter(|(_, st)| matches!(st, ItemState::Sending | ItemState::Failed))
            .map(|(i, _)| (i.mailbox, i.uid))
            .collect()
    }

    /// Sets the in-memory state of `uids` (the run's list is sorted by UID within its one mailbox).
    fn mark(&mut self, uids: &[u32], to: ItemState) {
        for &uid in uids {
            if let Ok(at) = self.items.binary_search_by_key(&uid, |(i, _)| i.uid)
                && let Some(entry) = self.items.get_mut(at)
            {
                entry.1 = to;
            }
        }
    }

    /// Reads back the items we sent a `MOVE` for in an earlier run, `Sending` (a lost answer) and `Failed` ("Gmail
    /// still showed it" at the time, which is not "it did not move": D8, D15, first real use of 2026-12-22): absent
    /// from All Mail means moved (recorded and removed locally, even when a sync already deleted the rows), present
    /// means open again. This is the run's own fresh connection, so one fetch is a fresh view. A fact about Gmail,
    /// not a decision to move anything, so it happens before the question and a `Declined` does not undo it. Items
    /// still present go back to `Queued` in the database only when the confirmation is committed
    /// (`trash_move_requeue`), after this pass.
    async fn observe_sent(&mut self) -> Result<(), Stop> {
        let sent: Vec<u32> = self
            .items
            .iter()
            .filter(|(_, st)| matches!(st, ItemState::Sending | ItemState::Failed))
            .map(|(i, _)| i.uid)
            .collect();
        if sent.is_empty() {
            return Ok(());
        }
        self.counters().set_stage(TrashStage::Observing);
        let seen = observe(&mut self.link, &sent).await?;
        self.record_moved(&seen.absent).await?;
        self.mark(&seen.present, ItemState::Queued);
        Ok(())
    }

    /// Commits the confirmation (spec 07 section 8.3 step 3): the database digest must still be the in-memory one
    /// (D21: otherwise `PlanChanged`, nothing written), then the batch becomes `Confirmed` and `Running`, an
    /// interrupted batch is queued again, and what the verifications found is persisted.
    async fn commit(
        &mut self,
        first: &Verification,
        second: &Verification,
        resumed: bool,
    ) -> Result<(), Stop> {
        let (batch, draft) = (self.batch, self.move_from == Some(MoveFrom::Draft));
        let (record, expected) = (self.drec.clone(), self.digest);
        let gone: Vec<(u16, u32)> = first.gone.iter().chain(&second.gone).copied().collect();
        let protected: Vec<(u16, u32)> = first
            .protected
            .iter()
            .chain(&second.protected)
            .copied()
            .collect();
        let committed = self
            .db(move |s| {
                if s.trash_move_digest(batch, &record)? != expected {
                    return Ok(false);
                }
                if draft {
                    s.set_trash_move_batch_state(batch, BatchState::Confirmed)?;
                }
                s.set_trash_move_batch_state(batch, BatchState::Running)?;
                if resumed {
                    s.trash_move_requeue(batch)?;
                }
                s.trash_move_set_classes(batch, &gone, ItemState::Gone)?;
                s.trash_move_set_classes(batch, &protected, ItemState::Protected)?;
                Ok(true)
            })
            .await?;
        if !committed {
            return Err(TrashProblem::PlanChanged.into());
        }
        self.confirmed = true;
        Ok(())
    }

    /// The write loop (spec 07 section 8.3 step 3): journal, `UID MOVE`, observe, remove, one slice at a time.
    async fn moves(&mut self, verified: &[TrashMoveItem]) -> Result<(), Stop> {
        let uids: Vec<u32> = verified.iter().map(|i| i.uid).collect();
        let total = uids.len();
        self.mover = Some(Mover::new(
            &self.shared,
            self.email.clone(),
            self.imap,
            self.record.uidvalidity,
            uids,
        )?);
        self.run.progress.set_progress(
            total as u64,
            u64::from(
                self.counters()
                    .moved()
                    .saturating_sub(self.counts.moved.count),
            ),
        );
        let chunk =
            usize::try_from(self.opts.move_chunk.clamp(1, super::DEFAULT_MOVE_CHUNK)).unwrap_or(1);
        let mut start = 0usize;
        while start < total {
            self.link.check_cancel()?;
            let end = start.saturating_add(chunk).min(total);
            let slice: Vec<u32> = self
                .mover
                .as_ref()
                .and_then(|m| m.uids().get(start..end))
                .map(<[u32]>::to_vec)
                .ok_or(Stop::Failed(EngineError::Internal(
                    "a move slice is out of range",
                )))?;
            let (batch, mailbox) = (self.batch, self.mailbox);
            let keys: Vec<(u16, u32)> = slice.iter().map(|&u| (mailbox, u)).collect();
            // The journal is written before the line is sent (invariant I39).
            self.db(move |s| s.trash_move_mark_sending(batch, &keys))
                .await?;
            let outcome = self.move_slice(start..end, &slice).await?;
            self.run.progress.set_progress(
                total as u64,
                u64::from(
                    self.counters()
                        .moved()
                        .saturating_sub(self.counts.moved.count),
                ),
            );
            if let Some(stop) = outcome.error {
                return Err(stop);
            }
            if outcome.still_shown > 0 {
                // No further slice on an unexplained observation: the run ends `Done` with `failed > 0` and the
                // rerun observes first (D8, D15).
                return Ok(());
            }
            start = end;
        }
        Ok(())
    }

    /// Sends one slice and observes it, whatever the answer was.
    async fn move_slice(
        &mut self,
        range: std::ops::Range<usize>,
        slice: &[u32],
    ) -> Result<Slice, Stop> {
        self.counters().set_stage(TrashStage::Moving);
        let mut error: Option<Stop> = None;
        loop {
            let Some(mover) = self.mover.as_mut() else {
                return Err(Stop::Failed(EngineError::Internal("the mover is missing")));
            };
            match mover.send(range.clone()).await {
                Ok(_) => {
                    self.counters().move_sent();
                    self.link.completed();
                    break;
                }
                Err(EngineError::Imap(ImapError::Throttled)) => self.link.throttled().await?,
                Err(EngineError::Imap(ImapError::MoveRefused)) => {
                    self.counters().move_sent();
                    error = Some(TrashProblem::MoveRefused.into());
                    break;
                }
                Err(EngineError::Imap(e)) if is_transient(&e) => {
                    // The connection broke: the command may or may not have been applied. Both connections are
                    // made again and the slice is observed (D8).
                    self.counters().move_sent();
                    self.link.spend_reconnect(e).await?;
                    self.link.renew().await?;
                    break;
                }
                Err(EngineError::Imap(e)) => {
                    // Not a transport failure: observe what happened, then stop. Never a second write.
                    self.counters().move_sent();
                    error = Some(Stop::Failed(e.into()));
                    break;
                }
                // The arming or the authentication failed: nothing was sent, the slice stays `Sending` and the
                // next run observes it.
                Err(other) => return Err(Stop::Failed(other)),
            }
        }
        self.counters().set_stage(TrashStage::Observing);
        // A fresh view (spec 07 section 5.4): `NOOP`, then new connections after a wait. A UID absent in any round
        // is moved; one still shown after the last round is `Failed`, and no second `MOVE` is ever sent for it.
        let policy = self.opts.observe;
        let seen = settle(&mut self.link, slice, &policy).await;
        self.record_moved(&seen.absent).await?;
        if let Some(stop) = seen.stop {
            // Cancelled or failed mid-observation: what was not seen stays `Sending` in the journal and the rerun
            // observes it first.
            return Err(stop);
        }
        let still_shown = u32::try_from(seen.present.len()).unwrap_or(u32::MAX);
        if !seen.present.is_empty() {
            let (batch, mailbox) = (self.batch, self.mailbox);
            let keys: Vec<(u16, u32)> = seen.present.iter().map(|&u| (mailbox, u)).collect();
            self.db(move |s| s.trash_move_set_classes(batch, &keys, ItemState::Failed))
                .await?;
            self.mark(&seen.present, ItemState::Failed);
            self.counters().add_failed(still_shown);
        }
        self.counters().set_stage(TrashStage::Moving);
        Ok(Slice { error, still_shown })
    }

    /// Records `uids` as moved (database, then model).
    async fn record_moved(&mut self, uids: &[u32]) -> Result<(), Stop> {
        if uids.is_empty() {
            return Ok(());
        }
        let (store, model, run) = (
            Arc::clone(&self.store),
            Arc::clone(&self.model),
            Arc::clone(&self.run),
        );
        let (batch, mailbox, uids) = (self.batch, self.mailbox, uids.to_vec());
        let uids_moved = uids.clone();
        let n = uids.len();
        crate::blocking(move || {
            record_moved(&store, &model, &run.progress, batch, mailbox, &uids).map(|_| ())
        })
        .await?;
        self.counters()
            .add_moved(u32::try_from(n).unwrap_or(u32::MAX));
        // The run's own list is the record of what moved (D21, I45): the summary reports its sizes, not a later
        // read of the database.
        self.mark(&uids_moved, ItemState::Moved);
        self.last_moved_at = Some((self.opts.unix_clock)());
        Ok(())
    }

    /// The report of a dry run: what would move, its size and the ten largest messages.
    async fn verify_report(&self, v: &Verification) -> Result<TrashVerifyReport, Stop> {
        let mailbox = self.mailbox;
        let mut ranked: Vec<TrashMoveItem> = v.verified.clone();
        ranked.sort_unstable_by(|a, b| b.size.cmp(&a.size).then(a.uid.cmp(&b.uid)));
        ranked.truncate(SAMPLE_ROWS);
        let model = Arc::clone(&self.model);
        let sample = crate::blocking(move || sample_of(&model, mailbox, &ranked)).await?;
        let verified_bytes = v.verified.iter().map(|i| u64::from(i.size)).sum();
        Ok(TrashVerifyReport {
            checked: u32::try_from(v.verified.len() + v.gone.len() + v.protected.len())
                .unwrap_or(u32::MAX),
            verified: u32::try_from(v.verified.len()).unwrap_or(u32::MAX),
            verified_bytes,
            gone: u32::try_from(v.gone.len()).unwrap_or(u32::MAX),
            protected: u32::try_from(v.protected.len()).unwrap_or(u32::MAX),
            sample,
            confirm_code: confirm_code(&self.digest),
        })
    }

    /// Ends the run: batch state, outcome, connections, the cache, the report.
    async fn finish(mut self, result: Result<(), Stop>) -> Result<ScanReport, EngineError> {
        let now = Instant::now();
        let (batch, account) = (self.batch, self.account);
        let progress = Arc::clone(&self.run.progress);
        let failure = match &result {
            Err(Stop::Failed(e)) => Some(e.to_backend_error()),
            _ => None,
        };
        // The batch: `Done` only when nothing is queued, sending or failed and nothing stopped the run.
        let mut summary_state = if matches!(result, Err(Stop::Declined)) {
            TrashSummaryState::Declined
        } else {
            TrashSummaryState::Aborted
        };
        if !self.dry_run && self.confirmed {
            let clean = result.is_ok();
            let counts = self.db(move |s| s.trash_move_counts(batch)).await;
            let outstanding = counts.as_ref().map_or(true, |c| {
                c.queued.count > 0 || c.sending.count > 0 || c.failed.count > 0
            });
            let done = clean && !outstanding;
            if done {
                summary_state = TrashSummaryState::Done;
            }
            let target = if done {
                BatchState::Done
            } else {
                BatchState::Aborted
            };
            // Best effort on a failing run: the original error is the one worth reporting.
            let stored = self
                .db(move |s| s.set_trash_move_batch_state(batch, target))
                .await;
            if failure.is_none() {
                stored?;
            }
        }
        if !self.dry_run && failure.is_none() {
            let counts = self.db(move |s| s.trash_move_counts(batch)).await?;
            // The sizes of the run's own list (D21, I45), not of a database read after the window: a size edited
            // meanwhile must not change what is reported as moved.
            let moved_bytes = self
                .items
                .iter()
                .filter(|(_, st)| *st == ItemState::Moved)
                .fold(0u64, |sum, (i, _)| sum.saturating_add(u64::from(i.size)));
            self.counters()
                .set_outcome(TrashOutcome::Summary(TrashSummary {
                    batch_id: batch,
                    state: summary_state,
                    moved: counts.moved.count,
                    moved_bytes,
                    gone: counts.gone.count,
                    protected: counts.protected.count,
                    failed: counts.failed.count,
                    moved_at: self.last_moved_at.filter(|_| counts.moved.count > 0),
                }));
        }
        // Connections: the bytes are counted into today's usage whatever the outcome.
        let mut bytes = self.link.close().await;
        if let Some(mover) = self.mover.as_mut() {
            bytes = bytes.saturating_add(mover.close().await);
        }
        let day = day_of((self.opts.unix_clock)());
        progress.add_bytes(bytes);
        let credited = self
            .db(move |s| s.add_imap_bytes(account, day, bytes))
            .await;
        let checkpointed = self.db(|s| s.checkpoint()).await;

        // The model is offered to the next run only when this one did not fail (spec 05 D14).
        let cache_owner = Arc::clone(&self.shared);
        let model = Arc::clone(&self.model);
        let store = Arc::clone(&self.store);
        let reusable = failure.is_none();
        let summary = crate::blocking(move || {
            let guard = lock(&store);
            if reusable {
                let fingerprint = Fingerprint::read(&guard)?;
                cache_owner.live_models.store(model, fingerprint);
            } else {
                cache_owner.live_models.clear();
            }
            Ok(summary_of(&guard, account)?)
        })
        .await;
        let Driver {
            lock: db_lock,
            store,
            ..
        } = self;
        drop(store);
        drop(db_lock);

        if let Some(error) = failure {
            progress.fail(error, now);
            return match result {
                Err(Stop::Failed(e)) => Err(e),
                _ => Err(EngineError::Internal("the trash move run failed")),
            };
        }
        credited?;
        checkpointed?;
        let mut summary: ScanSummary = summary?.unwrap_or_default();
        summary.trash = progress.trash().status().and_then(|s| s.outcome);
        match &result {
            Err(stop) => match stop.reason() {
                Some(reason) => progress.stop(reason, now),
                None => progress.set_phase(ScanPhase::Done, now),
            },
            Ok(()) => progress.set_phase(ScanPhase::Done, now),
        }
        Ok(ScanReport {
            status: progress.status(now),
            summary,
        })
    }
}

/// How many of `items` are sent mail, by the `SENT` flag of the loaded model (spec 07 S7-9). A row the model does not
/// hold counts as sent: the window warns more, never less. `TrashMoveItem` carries no flags, and `SENT` never changes
/// after the scan (a sync counts a mismatch and does not apply it), so the bit of a `(mailbox, uid)` is as fixed as the
/// item itself.
fn sent_among(
    model: &Arc<RwLock<Model>>,
    mailbox: u16,
    items: &[TrashMoveItem],
) -> Result<u32, EngineError> {
    let indexed = model.read().map_err(poisoned)?.has_uid_index();
    if !indexed {
        model.write().map_err(poisoned)?.build_uid_index();
    }
    let m = model.read().map_err(poisoned)?;
    let mut sent = 0u32;
    for item in items {
        let is_sent = m
            .find_row(mailbox, item.uid)
            .and_then(|row| m.columns().flags_of(row))
            .is_none_or(|f| f.is_sent());
        if is_sent {
            sent = sent.saturating_add(1);
        }
    }
    Ok(sent)
}

/// The sample of a dry run: the largest verified messages with their day and party, read from the live model.
/// A row the model does not hold (a stale model) is left out of the sample, never invented.
fn sample_of(
    model: &Arc<RwLock<Model>>,
    mailbox: u16,
    ranked: &[TrashMoveItem],
) -> Result<Vec<TrashSample>, EngineError> {
    let indexed = model.read().map_err(poisoned)?.has_uid_index();
    if !indexed {
        model.write().map_err(poisoned)?.build_uid_index();
    }
    let m = model.read().map_err(poisoned)?;
    let cols = m.columns();
    let mut out = Vec::with_capacity(ranked.len());
    for item in ranked {
        let Some(row) = m.find_row(mailbox, item.uid) else {
            continue;
        };
        let at = usize::try_from(row).unwrap_or(usize::MAX);
        let (Some(&day), Some(&party)) = (cols.day().get(at), cols.sender().get(at)) else {
            continue;
        };
        let Some(address) = m.dict().addresses().try_get(party) else {
            continue;
        };
        out.push(wire_sample(item.size, day, address));
    }
    Ok(out)
}
