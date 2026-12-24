//! The start sequence and the driver of a scan (spec `docs/specs/04-scan.md` sections 6.2 and 6.6): resolve the
//! account, take `<db>.lock`, look at the mailbox once, plan, load the model, then spawn the writer thread, the
//! workers and the driver task that decides how the scan ends.

use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio::task::JoinSet;
use whosmailing_bridge::SyncStage;
use whosmailing_imap::{ConnectOptions, MailboxInfo, MailboxStatus, SpecialUse};
use whosmailing_model::Model;
use whosmailing_store::{DbLock, LockError, MailboxState, Store, StoreError};

use super::plan::{self, MAX_CHUNKS, PlanError};
use super::queue::{Chunk, WorkQueue};
use super::quota::{DailyBudget, day_of};
use super::summary::{ALL_MAIL_NAME, ALL_MAIL_ROLE};
use super::throttle::Throttle;
use super::worker::{self, WorkerCtx, WorkerExit};
use super::writer::{self, Ending, ROW_SLACK, RunKind, WriterInit, WriterMsg};
use super::{
    RunMode, RunShared, ScanHandle, ScanOptions, ScanPhase, ScanProblem, ScanReport, ScanShared,
};
use crate::Shared;
use crate::accounts::{AccountRef, Resolved};
use crate::attachments::{self, ATTACH_BYTES_PER_MESSAGE, AttachPrep};
use crate::error::EngineError;
use crate::live_model::{Fingerprint, LiveModelCache};
use crate::sync::{
    DecideInput, Decision, Since, StagesEnd, SyncPlan, SyncRun, decide, live_count, run_stages,
};

/// `EXISTS` above this is refused (`mailboxTooLarge`).
pub(crate) const MAX_EXISTS: u32 = 10_000_000;
/// The capability Gmail advertises for its labels and message ids; the scan needs it.
const GMAIL_EXTENSIONS: &str = "X-GM-EXT-1";
/// How often the ticker samples the progress.
const TICK: Duration = Duration::from_secs(1);

/// What the control connection saw.
struct Observed {
    mailbox: MailboxInfo,
    status: MailboxStatus,
}

/// What the planning step needs besides the store.
#[derive(Clone, Copy)]
pub(crate) struct PlanInput {
    pub(crate) account: u32,
    pub(crate) status: MailboxStatus,
    pub(crate) chunk_messages: u32,
    pub(crate) restart: bool,
    pub(crate) mode: RunMode,
    pub(crate) verify: bool,
    pub(crate) seed: u64,
    pub(crate) day: u32,
    /// Plaintext bytes of the control connection, counted into today's usage.
    pub(crate) control_bytes: u64,
    /// `--rescan` (attachments pass only).
    pub(crate) rescan: bool,
    /// Rows per window of the attachments pass.
    pub(crate) attach_window_rows: u32,
    /// UIDs per window of the attachments pass.
    pub(crate) attach_window_uids: u32,
}

/// The kind of run the decision chose, with its plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunPlan {
    /// A full scan (step 4).
    Scan,
    /// A sync with a plan.
    Sync(SyncPlan),
    /// A sync with nothing to do.
    UpToDate(SyncPlan),
    /// The attachments pass over the rows without `ATTACH_SCANNED` (step 6).
    Attachments,
    /// The attachments pass with nothing left to do.
    AttachUpToDate,
}

/// The live model at the start of a run: loaded from the database, or the one the last run left (spec 05 D14).
pub(crate) enum ModelSource {
    Loaded(Box<Model>),
    Reused(Arc<RwLock<Model>>),
}

impl ModelSource {
    /// Runs `f` on the model (a read lock for a reused one).
    ///
    /// Errors: `Internal` when the lock was poisoned.
    pub(crate) fn read<R>(&self, f: impl FnOnce(&Model) -> R) -> Result<R, EngineError> {
        match self {
            ModelSource::Loaded(model) => Ok(f(model)),
            ModelSource::Reused(shared) => shared
                .read()
                .map(|model| f(&model))
                .map_err(|_| EngineError::Internal("the live model lock was poisoned")),
        }
    }

    /// Runs `f` on the model under the write lock for a reused one.
    ///
    /// Errors: `Internal` when the lock was poisoned.
    pub(crate) fn write<R>(&mut self, f: impl FnOnce(&mut Model) -> R) -> Result<R, EngineError> {
        match self {
            ModelSource::Loaded(model) => Ok(f(model)),
            ModelSource::Reused(shared) => shared
                .write()
                .map(|mut model| f(&mut model))
                .map_err(|_| EngineError::Internal("the live model lock was poisoned")),
        }
    }

    fn live_rows(&self, mailbox: u16) -> u64 {
        match self {
            ModelSource::Loaded(model) => live_count(model, mailbox),
            ModelSource::Reused(shared) => {
                shared.read().map_or(0, |model| live_count(&model, mailbox))
            }
        }
    }

    /// Reserves room for `rows` more rows; an out-of-memory is `Io(OutOfMemory)`.
    fn reserve(&mut self, rows: u64) -> Result<(), EngineError> {
        let rows = usize::try_from(rows).unwrap_or(usize::MAX);
        let outcome = match self {
            ModelSource::Loaded(model) => model.try_reserve_exact(rows),
            ModelSource::Reused(shared) => shared
                .write()
                .map_err(|_| EngineError::Internal("the live model lock was poisoned"))?
                .try_reserve_exact(rows),
        };
        outcome.map_err(|_| {
            EngineError::Store(StoreError::Io(std::io::Error::from(
                std::io::ErrorKind::OutOfMemory,
            )))
        })
    }

    pub(crate) fn into_shared(self) -> Arc<RwLock<Model>> {
        match self {
            ModelSource::Loaded(model) => Arc::new(RwLock::new(*model)),
            ModelSource::Reused(shared) => shared,
        }
    }
}

/// What the planning step hands to the rest of the start sequence.
pub(crate) struct Prepared {
    pub(crate) store: Store,
    pub(crate) model: ModelSource,
    pub(crate) mailbox: u16,
    pub(crate) state: MailboxState,
    pub(crate) plan: RunPlan,
    pub(crate) chunks: Vec<Chunk>,
    pub(crate) chunks_total: u32,
    pub(crate) chunks_done: u32,
    pub(crate) rows_done: u64,
    pub(crate) bytes_today: u64,
    pub(crate) resumed: bool,
    pub(crate) restarted: bool,
    /// Live rows of the mailbox when the run started.
    pub(crate) local_rows: u64,
    /// The worklist of an attachments pass; `None` for a scan or a sync.
    pub(crate) attach: Option<AttachPrep>,
}

/// Starts a scan (spec 04 section 6.2). On failure the scan slot keeps a `Failed` status.
pub(crate) async fn start(
    shared: &Arc<Shared>,
    account: AccountRef,
    opts: ScanOptions,
) -> Result<ScanHandle, EngineError> {
    let resolved = shared.resolve_account(account).await?;
    let progress = Arc::new(ScanShared::new(
        resolved.id,
        opts.daily_limit_bytes,
        Instant::now(),
    ));
    let run = Arc::new(RunShared::new(resolved.id, Arc::clone(&progress)));
    shared.scans.begin(&run)?;
    // A caller that drops this future (the CLI's first Ctrl-C) must not leave the slot "running" for ever.
    let mut abandoned = Abandoned(Some(Arc::clone(&progress)));
    let outcome = sequence(shared, &resolved, opts, &run).await;
    abandoned.0 = None;
    match outcome {
        Ok(handle) => Ok(handle),
        Err(error) => {
            progress.fail(error.to_backend_error(), Instant::now());
            Err(error)
        }
    }
}

/// Marks the scan failed when the future of [`start`] is dropped before it ends. The database work that was
/// already handed to a blocking thread keeps running and keeps `<db>.lock` until it is done (invariant I13).
struct Abandoned(Option<Arc<ScanShared>>);

impl Drop for Abandoned {
    fn drop(&mut self) {
        if let Some(progress) = self.0.take() {
            progress.fail(
                whosmailing_bridge::BackendError::new("internal", "the scan start was abandoned"),
                Instant::now(),
            );
        }
    }
}

/// The lock and the open database of a start sequence, always moved together into the blocking closures: the
/// lock is released only when the closure that still uses the store is finished.
struct Held {
    lock: DbLock,
    store: Store,
}

/// Maps the failure of the lock to the engine's.
pub(crate) fn lock_error(error: LockError) -> EngineError {
    match error {
        LockError::Busy => EngineError::DatabaseBusy,
        LockError::LinkRefused => EngineError::Store(StoreError::InvalidInput(
            "the lock file is a link or not a regular file".into(),
        )),
        LockError::InvalidPath(why) => EngineError::Store(StoreError::InvalidInput(why.into())),
        LockError::Io(e) => EngineError::Store(StoreError::Io(e)),
        _ => EngineError::Store(StoreError::InvalidInput(
            "the lock file cannot be used".into(),
        )),
    }
}

async fn sequence(
    shared: &Arc<Shared>,
    resolved: &Resolved,
    opts: ScanOptions,
    run: &Arc<RunShared>,
) -> Result<ScanHandle, EngineError> {
    let progress = &run.progress;
    // 2. The lock, then the database (never created by a scan), then the demo refusal.
    let path = shared.config.db_path.clone();
    let held = crate::blocking(move || {
        let lock = DbLock::acquire(&path).map_err(lock_error)?;
        let store = match Store::open_existing(&path) {
            Ok(store) => store,
            Err(StoreError::NotFound(_)) => return Err(EngineError::AccountNotFound),
            Err(e) => return Err(e.into()),
        };
        if store.meta("demo_seed")?.is_some() {
            return Err(ScanProblem::DemoDatabase.into());
        }
        Ok(Held { lock, store })
    })
    .await?;

    // 3. One look at the mailbox on a control connection. Its bytes are counted whatever the outcome (I15).
    let imap = shared.scan_imap_options(opts.timeouts.idle);
    let day = day_of((opts.unix_clock)());
    let account = resolved.id;
    let (observation, control_bytes) = observe(shared, resolved, imap).await;
    let observed = match observation {
        Ok(o) if o.status.exists <= MAX_EXISTS => o,
        refused => {
            let error = match refused {
                Err(e) => e,
                Ok(_) => ScanProblem::MailboxTooLarge.into(),
            };
            // The refusal is the answer; a failure to record the bytes cannot improve on it.
            let _ = crate::blocking(move || {
                let Held { lock, mut store } = held;
                let credited = store.add_imap_bytes(account, day, control_bytes);
                drop(store);
                drop(lock);
                Ok(credited?)
            })
            .await;
            return Err(error);
        }
    };
    let status = observed.status;
    progress.set_phase(ScanPhase::Planning, Instant::now());

    // 4 to 8. Decide, plan, reset, requeue, load or reuse the model. The lock travels into the closure and
    // comes back with its result: if the caller drops this future now, the detached closure still holds
    // `<db>.lock` until the last write is done (I13).
    let seed = opts.seed.unwrap_or_else(plan::random_seed);
    let (chunk_messages, restart, mode, verify) =
        (opts.chunk_messages, opts.restart, opts.mode, opts.verify);
    let (rescan, attach_window_rows, attach_window_uids) = (
        opts.rescan_attachments && mode == RunMode::Attachments,
        opts.attach_window_rows,
        opts.attach_window_uids,
    );
    let cache_owner = Arc::clone(shared);
    let (prepared, lock) = crate::blocking(move || {
        let Held { lock, store } = held;
        let plan = PlanInput {
            account,
            status,
            chunk_messages,
            restart,
            mode,
            verify,
            seed,
            day,
            control_bytes,
            rescan,
            attach_window_rows,
            attach_window_uids,
        };
        let prepared = if mode == RunMode::Attachments {
            attachments::prepare(&cache_owner.live_models, store, &plan)?
        } else {
            prepare(&cache_owner.live_models, store, &plan)?
        };
        Ok((prepared, lock))
    })
    .await?;
    let Prepared {
        store,
        model,
        mailbox,
        state,
        plan: run_plan,
        chunks,
        chunks_total,
        chunks_done,
        rows_done,
        bytes_today,
        resumed,
        restarted,
        local_rows,
        attach,
    } = prepared;
    let kind = match run_plan {
        RunPlan::Scan => RunKind::Scan,
        RunPlan::Sync(_) | RunPlan::UpToDate(_) => RunKind::Sync,
        RunPlan::Attachments | RunPlan::AttachUpToDate => RunKind::Attachments,
    };
    match run_plan {
        RunPlan::Scan => {
            progress.set_messages_total(u64::from(status.exists));
            progress.set_initial(
                chunks_total,
                chunks_done,
                rows_done,
                bytes_today,
                resumed,
                restarted,
            );
        }
        RunPlan::Sync(p) | RunPlan::UpToDate(p) => {
            progress.set_initial(chunks_total, 0, 0, bytes_today, resumed, restarted);
            let stage = if chunks.is_empty() {
                SyncStage::Changes
            } else {
                SyncStage::NewMessages
            };
            progress.begin_sync(
                chunks_total,
                resumed,
                matches!(run_plan, RunPlan::UpToDate(_)),
                p.since == Since::Reset,
                stage,
            );
        }
        RunPlan::Attachments | RunPlan::AttachUpToDate => {
            progress.set_initial(chunks_total, 0, 0, bytes_today, false, false);
            let (rows, rescan) = attach.as_ref().map_or((0, false), |a| (a.rows, a.rescan));
            progress.begin_attachments(
                rows,
                chunks_total,
                rescan,
                run_plan == RunPlan::AttachUpToDate,
            );
        }
    }
    progress.add_bytes(control_bytes);

    // 9. The writer, the workers, the ticker and the driver.
    let model = model.into_shared();
    let workers = usize::from(opts.connections).min(chunks.len());
    let (tx, rx) = mpsc::channel::<WriterMsg>(2 * usize::from(opts.connections));
    let appended = Arc::new(AtomicU64::new(0));
    let writer = writer::spawn(
        WriterInit {
            store,
            model: Arc::clone(&model),
            mailbox,
            account,
            state,
            kind,
            uid_next: status.uid_next,
            row_cap: u64::from(status.exists).saturating_add(ROW_SLACK),
            run: Arc::clone(run),
            clock: opts.unix_clock,
            appended,
        },
        rx,
    )
    .map_err(|e| EngineError::Store(StoreError::Io(e)))?;
    let queue = Arc::new(WorkQueue::new(chunks));
    let throttle = Arc::new(Throttle::new(opts.throttle, opts.connections, seed));
    let mut daily = DailyBudget::new(
        opts.daily_limit_bytes,
        day,
        bytes_today.saturating_add(control_bytes),
    );
    if kind == RunKind::Attachments {
        daily = daily.with_default_bytes_per_message(ATTACH_BYTES_PER_MESSAGE);
    }
    let budget = Arc::new(Mutex::new(daily));
    let ctx = Arc::new(WorkerCtx {
        shared: Arc::clone(shared),
        run: Arc::clone(run),
        email: resolved.email.clone(),
        account,
        mailbox: observed.mailbox,
        uid_validity: status.uid_validity,
        exists: status.exists,
        uid_next: status.uid_next,
        queue: Arc::clone(&queue),
        throttle: Arc::clone(&throttle),
        budget,
        tx: tx.clone(),
        timeouts: opts.timeouts,
        imap,
        clock: opts.unix_clock,
        seed,
        active: AtomicU8::new(0),
        retired: AtomicU8::new(0),
        attach: attach.as_ref().map(|a| Arc::clone(&a.work)),
    });
    progress.set_connections(0, throttle.target());
    progress.set_phase(ScanPhase::Scanning, Instant::now());
    let sync = match run_plan {
        RunPlan::Scan | RunPlan::Attachments | RunPlan::AttachUpToDate => None,
        RunPlan::Sync(p) | RunPlan::UpToDate(p) => Some(SyncRun {
            ctx: Arc::clone(&ctx),
            model: Arc::clone(&model),
            mailbox,
            plan: p,
            highest: status.highest_modseq.unwrap_or(0),
            verify,
            changes_window: opts.changes_window,
            search_window: opts.search_window,
            local_rows,
        }),
    };
    let driver = Driver {
        run: Arc::clone(run),
        ctx,
        workers,
        tx,
        writer,
        queue,
        lock,
        model: Arc::clone(&model),
        sync,
        attach: kind == RunKind::Attachments,
    };
    let join = tokio::spawn(driver.run());
    Ok(ScanHandle::new(Arc::clone(run), model, join))
}

/// The control connection: capability, `LIST`, the two refusals, `EXAMINE`, `LOGOUT`.
///
/// Output: the observation and the plaintext bytes the connection received before `LOGOUT` (0 when it never
/// connected). The answer to `LOGOUT` itself is not counted: the session API reports the connection total only
/// until the call.
async fn observe(
    shared: &Arc<Shared>,
    resolved: &Resolved,
    imap: ConnectOptions,
) -> (Result<Observed, EngineError>, u64) {
    let mut session = match shared.connect_imap_with(&resolved.email, imap).await {
        Ok(session) => session,
        Err(error) => return (Err(error), 0),
    };
    let outcome = async {
        if !session.capabilities().contains(GMAIL_EXTENSIONS) {
            return Err(EngineError::Imap(
                whosmailing_imap::ImapError::MissingCapability(GMAIL_EXTENSIONS),
            ));
        }
        let list = session.list_mailboxes().await?;
        let all = list
            .find_special(SpecialUse::All)
            .filter(|m| m.selectable)
            .ok_or(ScanProblem::AllMailHidden)?
            .clone();
        if list.find_special(SpecialUse::Sent).is_none() {
            return Err(ScanProblem::SentHidden.into());
        }
        let status = session.examine(&all).await?;
        Ok(Observed {
            mailbox: all,
            status,
        })
    }
    .await;
    let bytes = session.bytes_received();
    // The answer to LOGOUT changes nothing: the observation is in hand.
    let _ = session.logout().await;
    (outcome, bytes)
}

/// Looks the mailbox up without creating it.
pub(crate) fn find_mailbox(store: &Store, account: u32) -> Result<Option<u16>, StoreError> {
    Ok(store
        .list_mailboxes()?
        .into_iter()
        .find(|m| m.account_id == account && m.name == ALL_MAIL_NAME)
        .map(|m| m.id))
}

/// The blocking part of the start sequence (spec 05 section 7.2): the mailbox row, the model (reused or
/// loaded), the decision, then the plan of the kind of run it chose.
///
/// A refusal or a failed decision writes nothing but the bytes of the control connection (invariant I15).
fn prepare(
    cache: &LiveModelCache,
    mut store: Store,
    input: &PlanInput,
) -> Result<Prepared, EngineError> {
    let PlanInput {
        account,
        status,
        chunk_messages,
        restart,
        mode,
        verify,
        seed,
        day,
        control_bytes,
        ..
    } = *input;
    let credit = |store: &mut Store| -> Result<(), EngineError> {
        if control_bytes > 0 {
            store.add_imap_bytes(account, day, control_bytes)?;
        }
        Ok(())
    };
    let mailbox = match find_mailbox(&store, account)? {
        Some(id) => id,
        None if mode == RunMode::SyncOnly => {
            credit(&mut store)?;
            return Err(ScanProblem::NoCompleteScan.into());
        }
        None => store.ensure_mailbox(account, ALL_MAIL_NAME, status.uid_validity)?,
    };
    let mut state = store.mailbox_state(mailbox)?;
    let stored_chunks = store.chunk_summary(mailbox)?;

    // The model first: the decision needs the live rows (spec 05 section 7.2 step 5). The cache is reused only
    // when the database is exactly what the last run left (D14).
    let mut model = match cache
        .is_cached()
        .then(|| Fingerprint::read(&store))
        .transpose()?
        .and_then(|fingerprint| cache.reuse(&fingerprint))
    {
        Some(shared) => ModelSource::Reused(shared),
        None => ModelSource::Loaded(Box::new(store.load_model()?)),
    };
    let local_rows = model.live_rows(mailbox);
    let decision = decide(&DecideInput {
        stored: &state,
        chunks: &stored_chunks,
        server: &status,
        restart,
        mode,
        verify,
        local_rows,
    });
    let decision = match decision {
        Ok(decision) => decision,
        Err(error) => {
            credit(&mut store)?;
            return Err(error);
        }
    };
    let (run_plan, reset) = match decision {
        Decision::Refuse(problem) => {
            credit(&mut store)?;
            return Err(problem.into());
        }
        Decision::Scan { reset } => (RunPlan::Scan, reset),
        Decision::Sync(plan) => (RunPlan::Sync(plan), false),
        Decision::UpToDate(plan) => (RunPlan::UpToDate(plan), false),
    };
    if reset {
        // `--restart`, a changed UIDVALIDITY or a UIDNEXT that went backwards: the stored scan is discarded.
        store.reset_mailbox(mailbox)?;
        state = store.mailbox_state(mailbox)?;
        state.uidvalidity = status.uid_validity;
        cache.clear();
        model = ModelSource::Loaded(Box::new(store.load_model()?));
    }
    store.requeue_failed_chunks(mailbox)?;
    let existing = store.chunk_summary(mailbox)?;
    let had_chunks = existing.pending + existing.done + existing.failed > 0;

    let window = plan::window_for(status.exists, status.uid_next, chunk_messages);
    let tail = match run_plan {
        RunPlan::Scan => plan::range_to_plan(existing.max_uid_hi, status.uid_next),
        RunPlan::Sync(p) | RunPlan::UpToDate(p) => p.tail,
        RunPlan::Attachments | RunPlan::AttachUpToDate => None,
    };
    let planned = match tail {
        Some((first, last)) => plan::windows(first, last, window).map_err(|e| match e {
            PlanError::TooMany | PlanError::BadBounds => ScanProblem::MailboxTooLarge,
        })?,
        None => Vec::new(),
    };
    let known = (existing.pending + existing.done + existing.failed) as usize;
    if known.saturating_add(planned.len()) > MAX_CHUNKS {
        return Err(ScanProblem::MailboxTooLarge.into());
    }
    if !planned.is_empty() {
        store.plan_chunks(mailbox, status.uid_validity, &planned)?;
    }
    let mut pending = store.pending_chunks(mailbox)?;
    plan::shuffle(&mut pending, seed);
    let chunks: Vec<Chunk> = pending
        .into_iter()
        .map(|(lo, hi)| Chunk { lo, hi })
        .collect();

    // The rows still to come: `EXISTS` (plus the slack) less the live rows already in the model. `rows_done`
    // is no use here: after a sync it counts rows that were deleted since (spec 05 section 20 item 2).
    let missing = u64::from(status.exists)
        .saturating_add(ROW_SLACK)
        .saturating_sub(model.live_rows(mailbox))
        .min(u64::from(MAX_EXISTS));
    model.reserve(missing)?;

    // The state at the start of the run (spec 05 D4, I19, section 20 item 1). `uidnext` and `exists_count` are
    // written at the end of a run that ended well, never here. For a scan, `highest_modseq` is the sync base:
    // it is written when a generation starts (a fresh scan, `--restart`, a `UIDVALIDITY` change: no chunk
    // exists after the reset) and never when an interrupted scan resumes, so that the earliest value stays the
    // right one. A sync writes nothing here: its base moves in the one final statement.
    if run_plan == RunPlan::Scan {
        state.special_use = Some(ALL_MAIL_ROLE.to_owned());
        if !had_chunks {
            state.highest_modseq = status.highest_modseq;
        }
        store.set_mailbox_state(mailbox, &state)?;
    }
    let bytes_today = store.imap_bytes(account, day)?;
    // The control connection's bytes are part of today's counter from here on (invariant I15).
    credit(&mut store)?;
    let after = store.chunk_summary(mailbox)?;
    Ok(Prepared {
        store,
        model,
        mailbox,
        state,
        plan: run_plan,
        chunks_total: match run_plan {
            RunPlan::Scan => after.pending + after.done + after.failed,
            RunPlan::Sync(_)
            | RunPlan::UpToDate(_)
            | RunPlan::Attachments
            | RunPlan::AttachUpToDate => u32::try_from(chunks.len()).unwrap_or(u32::MAX),
        },
        chunks,
        chunks_done: after.done,
        rows_done: after.rows_done,
        bytes_today,
        resumed: had_chunks
            && (run_plan == RunPlan::Scan || stored_chunks.pending + stored_chunks.failed > 0),
        restarted: reset && !restart,
        local_rows,
        attach: None,
    })
}

/// The task that runs the workers, then the stages of a sync, decides how the run ends and joins the writer.
struct Driver {
    run: Arc<RunShared>,
    ctx: Arc<WorkerCtx>,
    workers: usize,
    tx: mpsc::Sender<WriterMsg>,
    writer: std::thread::JoinHandle<writer::WriterEnd>,
    queue: Arc<WorkQueue>,
    /// Held until the writer has written its last byte (invariant I13).
    lock: DbLock,
    /// The live model, offered to the next run when this one ended well (spec 05 D14).
    model: Arc<RwLock<Model>>,
    /// The stages of a sync; `None` for a scan.
    sync: Option<SyncRun>,
    /// The run is an attachments pass: the driver tells the writer how it ended (`AttachCommit`).
    attach: bool,
}

impl Driver {
    async fn run(self) -> Result<ScanReport, EngineError> {
        let Driver {
            run,
            ctx,
            workers,
            tx,
            writer,
            queue,
            lock,
            model,
            sync,
            attach,
        } = self;
        let progress = Arc::clone(&run.progress);

        let ticker_done = tokio_util::sync::CancellationToken::new();
        let ticker = {
            let (ctx, done) = (Arc::clone(&ctx), ticker_done.clone());
            tokio::spawn(async move {
                loop {
                    if worker::sleep_or(&done, TICK).await {
                        return;
                    }
                    let now = Instant::now();
                    ctx.run.progress.tick(now);
                    let wait = ctx.throttle.remaining(now).unwrap_or(Duration::ZERO);
                    ctx.run.progress.set_backoff(wait, now);
                    ctx.run
                        .progress
                        .set_connections(ctx.active.load(Ordering::Relaxed), ctx.throttle.target());
                }
            })
        };

        let mut set = JoinSet::new();
        for index in 0..workers {
            let ctx = Arc::clone(&ctx);
            set.spawn(worker::run(ctx, u8::try_from(index).unwrap_or(u8::MAX)));
        }
        while let Some(joined) = set.join_next().await {
            match joined {
                Ok(WorkerExit::Done | WorkerExit::Halted | WorkerExit::Retired) => {}
                Err(_) => run.fail(EngineError::Internal("a scan worker failed")),
            }
        }

        // The stages of a sync follow the tail, when the tail ended without a stop or a failure.
        let mut commit = false;
        if let Some(sync) = &sync
            && !run.has_failed()
            && run.stop_reason().is_none()
            && queue.is_drained()
            && let StagesEnd::Finished { complete } = run_stages(sync).await
        {
            commit = complete && queue.failed_count() == 0;
        }
        ticker_done.cancel();
        let _ = ticker.await;

        // How does it end? A failure, a clean stop, or the queue is empty (done). Workers that all retired with
        // chunks left are a failure with the first error they gave up on.
        let ending = if run.has_failed() {
            Ending::Failed
        } else if let Some(reason) = run.stop_reason() {
            Ending::Stopped(reason)
        } else if !queue.is_drained() {
            match run.take_retired() {
                Some(error) => run.fail(error),
                None => run.fail(EngineError::Internal("the scan ended with chunks left")),
            }
            Ending::Failed
        } else {
            Ending::Done
        };
        if let Some(sync) = &sync
            && commit
            && ending == Ending::Done
        {
            let _ = tx
                .send(WriterMsg::SyncCommit {
                    highest_modseq: sync.highest,
                })
                .await;
        }
        // An attachments pass is complete when every window ended well (absent rows do not count, spec 06 8.5).
        let attach_complete = attach && ending == Ending::Done && queue.failed_count() == 0;
        if attach && ending != Ending::Failed {
            let _ = tx
                .send(WriterMsg::AttachCommit {
                    complete: attach_complete,
                })
                .await;
        }
        let _ = tx.send(WriterMsg::Finish(ending)).await;
        drop(tx);
        let ended = tokio::task::spawn_blocking(move || writer.join()).await;
        let (summary, committed, model_stale) = match ended {
            Ok(Ok(end)) => (end.summary, end.committed, end.model_stale),
            _ => {
                run.fail(EngineError::Internal("the writer thread failed"));
                (None, false, false)
            }
        };

        // The model is offered to the next run only when this one ended well and the database was read after
        // its last write (spec 05 section 7.9); the lock is still held.
        let reusable = !run.has_failed()
            && summary.is_some()
            && !matches!(ending, Ending::Failed)
            && !model_stale;
        if reusable {
            let cache_owner = Arc::clone(&ctx.shared);
            let (path, model) = (ctx.shared.config.db_path.clone(), Arc::clone(&model));
            let _ = crate::blocking(move || {
                let store = Store::open_read_only(&path)?;
                let fingerprint = Fingerprint::read(&store)?;
                cache_owner.live_models.store(model, fingerprint);
                Ok(())
            })
            .await;
        } else {
            ctx.shared.live_models.clear();
        }
        drop(lock);

        let now = Instant::now();
        if let Some(error) = run.take_fatal() {
            progress.fail(error.to_backend_error(), now);
            return Err(error);
        }
        let Some(summary) = summary else {
            let error = EngineError::Internal("the final state was not written");
            progress.fail(error.to_backend_error(), now);
            return Err(error);
        };
        if sync.is_some() {
            progress.set_sync_complete(committed);
        }
        if attach {
            // For this kind the writer's `committed` means "the completion time was written".
            progress.set_attach_complete(committed && attach_complete);
            if model_stale {
                // S6-7: the decision came from data that does not match the database.
                progress.clear_attach_up_to_date();
            }
        }
        match ending {
            Ending::Stopped(reason) => progress.stop(reason, now),
            _ => progress.set_phase(ScanPhase::Done, now),
        }
        progress.set_connections(0, ctx.throttle.target());
        progress.set_backoff(Duration::ZERO, now);
        Ok(ScanReport {
            status: progress.status(now),
            summary,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UV: u32 = 40;

    fn status(uid_next: u32, exists: u32, modseq: Option<u64>) -> MailboxStatus {
        MailboxStatus {
            exists,
            recent: 0,
            uid_validity: UV,
            uid_next,
            highest_modseq: modseq,
            read_only: true,
        }
    }

    fn input(account: u32, status: MailboxStatus, restart: bool) -> PlanInput {
        PlanInput {
            account,
            status,
            chunk_messages: 50,
            restart,
            mode: RunMode::Auto,
            verify: false,
            seed: 1,
            day: 20_000,
            control_bytes: 0,
            rescan: false,
            attach_window_rows: 50,
            attach_window_uids: 20_000,
        }
    }

    fn store_with_account() -> (Store, u32) {
        let mut store = Store::open_in_memory().unwrap();
        let account = store.ensure_account("a@gmail.com").unwrap();
        (store, account)
    }

    /// Marks every pending chunk done with `rows` rows each, as a finished scan leaves them, and sets the
    /// end-of-run state a good scan writes.
    fn finish_scan(store: &mut Store, mailbox: u16, uid_next: u32, exists: u32) {
        for (lo, _) in store.pending_chunks(mailbox).unwrap() {
            // A done mark needs rows; an empty range is a valid (all-sparse) chunk.
            let model = Model::new();
            store.persist_chunk(&model, 0..0, mailbox, lo, 1).unwrap();
        }
        let mut state = store.mailbox_state(mailbox).unwrap();
        state.last_full_scan_at = Some(1_700_000_000);
        state.uidnext = Some(uid_next);
        state.exists_count = Some(exists);
        store.set_mailbox_state(mailbox, &state).unwrap();
    }

    #[test]
    fn a_fresh_scan_writes_the_base_and_none_of_the_end_of_run_columns() {
        let (store, account) = store_with_account();
        let p = prepare(
            &LiveModelCache::default(),
            store,
            &input(account, status(1_001, 900, Some(500)), false),
        )
        .unwrap();
        assert!(!p.resumed && !p.restarted);
        let stored = p.store.mailbox_state(p.mailbox).unwrap();
        assert_eq!(
            stored.highest_modseq,
            Some(500),
            "a new generation writes the base"
        );
        assert_eq!(
            stored.uidnext, None,
            "uidnext is written at the end of a good run"
        );
        assert_eq!(
            stored.exists_count, None,
            "exists_count is written at the end of a good run"
        );
        assert_eq!(stored.last_full_scan_at, None);
        assert_eq!(stored.special_use.as_deref(), Some(ALL_MAIL_ROLE));
    }

    #[test]
    fn a_server_without_a_modseq_leaves_no_base() {
        let (store, account) = store_with_account();
        let p = prepare(
            &LiveModelCache::default(),
            store,
            &input(account, status(11, 10, None), false),
        )
        .unwrap();
        assert_eq!(
            p.store.mailbox_state(p.mailbox).unwrap().highest_modseq,
            None
        );
    }

    #[test]
    fn a_resumed_scan_keeps_the_earliest_base() {
        let (store, account) = store_with_account();
        let first = prepare(
            &LiveModelCache::default(),
            store,
            &input(account, status(101, 100, Some(500)), false),
        )
        .unwrap();
        // The scan was interrupted: its chunks are pending. The next run sees a later modseq.
        let second = prepare(
            &LiveModelCache::default(),
            first.store,
            &input(account, status(111, 110, Some(900)), false),
        )
        .unwrap();
        assert!(second.resumed && !second.restarted);
        let stored = second.store.mailbox_state(second.mailbox).unwrap();
        assert_eq!(
            stored.highest_modseq,
            Some(500),
            "the earliest value stays the right one (D4)"
        );
        assert_eq!((stored.uidnext, stored.exists_count), (None, None));
    }

    #[test]
    fn a_run_after_a_complete_scan_leaves_every_stored_column_alone() {
        let (store, account) = store_with_account();
        let first = prepare(
            &LiveModelCache::default(),
            store,
            &input(account, status(101, 100, Some(500)), false),
        )
        .unwrap();
        let (mut store, mailbox) = (first.store, first.mailbox);
        finish_scan(&mut store, mailbox, 101, 100);
        let before = store.mailbox_state(mailbox).unwrap();
        // New mail and a later modseq: step 4's `scan` plans the tail; it must not move the base.
        let p = prepare(
            &LiveModelCache::default(),
            store,
            &input(account, status(131, 130, Some(900)), false),
        )
        .unwrap();
        assert_eq!(p.chunks.len(), 1, "the tail 101..=130 is one chunk of 50");
        let after = p.store.mailbox_state(mailbox).unwrap();
        assert_eq!(
            after, before,
            "the start of a run writes no sync column (spec 05 section 20 item 1)"
        );
    }

    #[test]
    fn a_changed_uidvalidity_discards_the_stored_scan_and_starts_a_new_generation() {
        let (store, account) = store_with_account();
        let first = prepare(
            &LiveModelCache::default(),
            store,
            &input(account, status(101, 100, Some(500)), false),
        )
        .unwrap();
        let (mut store, mailbox) = (first.store, first.mailbox);
        finish_scan(&mut store, mailbox, 101, 100);
        let other = MailboxStatus {
            uid_validity: UV + 1,
            ..status(101, 100, Some(77))
        };
        let p = prepare(
            &LiveModelCache::default(),
            store,
            &input(account, other, false),
        )
        .unwrap();
        assert!(p.restarted && !p.resumed);
        let stored = p.store.mailbox_state(mailbox).unwrap();
        assert_eq!(stored.uidvalidity, UV + 1);
        assert_eq!(
            stored.highest_modseq,
            Some(77),
            "a new generation takes the new EXAMINE value"
        );
        assert_eq!(
            (
                stored.last_full_scan_at,
                stored.uidnext,
                stored.exists_count
            ),
            (None, None, None)
        );
        assert_eq!(p.chunks_done, 0);
    }

    #[test]
    fn a_uidnext_that_went_backwards_discards_the_stored_scan_too() {
        let (store, account) = store_with_account();
        let first = prepare(
            &LiveModelCache::default(),
            store,
            &input(account, status(101, 100, Some(500)), false),
        )
        .unwrap();
        let (mut store, mailbox) = (first.store, first.mailbox);
        finish_scan(&mut store, mailbox, 101, 100);
        // The same UIDVALIDITY, but UIDNEXT is below the top of the stored chunks: range_to_plan alone would
        // have planned nothing and reported a "complete" scan of a mailbox that is not the stored one.
        let back = status(60, 55, Some(30));
        let p = prepare(
            &LiveModelCache::default(),
            store,
            &input(account, back, false),
        )
        .unwrap();
        assert!(p.restarted, "reported like a UIDVALIDITY change");
        assert_eq!(p.chunks_done, 0);
        assert_eq!(
            p.chunks.iter().map(|c| c.hi).max(),
            Some(59),
            "planned again from UID 1"
        );
        assert_eq!(
            p.store.mailbox_state(mailbox).unwrap().highest_modseq,
            Some(30)
        );
    }

    #[test]
    fn restart_is_a_new_generation_but_not_reported_as_restarted() {
        let (store, account) = store_with_account();
        let first = prepare(
            &LiveModelCache::default(),
            store,
            &input(account, status(101, 100, Some(500)), false),
        )
        .unwrap();
        let p = prepare(
            &LiveModelCache::default(),
            first.store,
            &input(account, status(101, 100, Some(800)), true),
        )
        .unwrap();
        assert!(!p.restarted, "the user asked for it");
        assert!(!p.resumed);
        assert_eq!(
            p.store.mailbox_state(p.mailbox).unwrap().highest_modseq,
            Some(800)
        );
    }
}
