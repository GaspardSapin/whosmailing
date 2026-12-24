//! The writer thread of a scan (spec `docs/specs/04-scan.md` section 6.7, decision D6): the one owner of the
//! `Store`. It receives complete chunks from the workers, appends them to the live model under the write lock,
//! persists them (rows and done-mark in one transaction) under the read lock, and writes the final state.
//!
//! A bounded channel in front of it is the backpressure: a slow disk slows the fetching instead of growing memory.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::Instant;

use tokio::sync::{mpsc, oneshot};
use whosmailing_model::{Flags, MessageInput, Model};
use whosmailing_store::{MailboxState, Store};

use super::quota::day_of;
use super::row::ScanRow;
use super::summary::summary_from;
use super::{RunShared, ScanPhase, ScanProblem, ScanStopReason, ScanSummary};
use crate::attachments::{self, AttachBatch};
use crate::error::EngineError;
use crate::sync::{RowUpdate, compaction_due, live_count, tombstone_uids};

/// The name of the writer thread.
const THREAD_NAME: &str = "whosmailing-scan-writer";
/// Most distinct labels one scan puts in the model; a new name beyond it is dropped and counted.
pub(crate) const MAX_LABELS: usize = 10_000;
/// The model heap above which the scan stops as `LimitExceeded` (1.5 GiB).
pub(crate) const MAX_HEAP_BYTES: usize = 1_536 * 1024 * 1024;
/// More rows than `EXISTS` plus this are refused (a server that lies about `EXISTS`).
pub(crate) const ROW_SLACK: u64 = 1_000;
/// The label Gmail gives to the inbox; the model keeps it as `Inbox` whatever the pool holds.
const INBOX_LABEL: &str = "\\Inbox";

/// Updates applied under one write lock (spec 05 section 7.4): a query never waits behind one write lock for
/// longer than a few milliseconds.
const UPDATE_SLICE: usize = 10_000;
/// Keys deleted per message to the writer (the store commits 10,000 keys per transaction).
pub(crate) const REMOVAL_BATCH: usize = 10_000;

/// Which kind of run the writer serves: the end-of-run rules differ (spec 05 section 8.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunKind {
    /// A full scan: the end of a good run sets `last_full_scan_at`, `uidnext` and `exists_count`.
    Scan,
    /// A sync: the end of a good run, and only with a [`WriterMsg::SyncCommit`], writes the base.
    Sync,
    /// The attachments pass (step 6): writes flag bits, `attachments` rows, `imap_usage` and the two `meta`
    /// hints, and never `mailboxes` or `scan_chunks` (invariant I27).
    Attachments,
}

/// Messages Gmail lists that the database lacked, fetched with the header command (spec 05 D17).
pub(crate) struct RecoveredBatch {
    pub rows: Vec<ScanRow>,
    /// Responses the reader skipped.
    pub skipped: u32,
    /// Labels dropped by the reader and by the row builder.
    pub dropped_labels: u32,
}

/// One fetched chunk, complete: nothing partial ever reaches the writer.
pub(crate) struct ChunkBatch {
    pub lo: u32,
    pub hi: u32,
    pub rows: Vec<ScanRow>,
    /// Plaintext bytes downloaded for the chunk.
    pub bytes: u64,
    /// Responses the reader skipped.
    pub skipped: u32,
    /// Labels dropped by the reader and by the row builder.
    pub dropped_labels: u32,
}

/// How the scan ends, as the driver tells the writer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ending {
    /// Every worker found the queue empty.
    Done,
    /// A clean stop.
    Stopped(ScanStopReason),
    /// The scan failed; the state is still written as far as it can be.
    Failed,
}

/// What reaches the writer.
pub(crate) enum WriterMsg {
    /// A complete chunk to append and persist.
    Chunk(ChunkBatch),
    /// A chunk given up after its attempts: state `2`.
    ChunkFailed { lo: u32 },
    /// Bytes downloaded outside a committed chunk (a failed or abandoned attempt, a connection set-up).
    Usage { bytes: u64 },
    /// A changes window: flag and label updates of rows that exist (spec 05 section 7.4).
    Updates(Vec<RowUpdate>),
    /// UIDs Gmail no longer lists: tombstone, then delete (spec 05 section 7.5, the one hook of step 7).
    Removals(Vec<u32>),
    /// Rows Gmail lists and the database lacked.
    Recovered(RecoveredBatch),
    /// Every stage of the sync ended well: write the base `highest_modseq` at the end (I19).
    SyncCommit { highest_modseq: u64 },
    /// A complete window of an attachments pass: record it in the model and persist it (invariant I29).
    Attachments(AttachBatch),
    /// How an attachments pass ended: `complete` when every window ended well. Written at the end as the
    /// `attachments.rev` bump and, when complete, the `attachments.done_at` time (spec 06 section 8.5).
    AttachCommit { complete: bool },
    /// Answered once every message sent before it is applied.
    Flush(oneshot::Sender<()>),
    /// The end: write the final state.
    Finish(Ending),
}

/// Everything the writer needs, moved into its thread.
pub(crate) struct WriterInit {
    pub store: Store,
    pub model: Arc<RwLock<Model>>,
    pub mailbox: u16,
    pub account: u32,
    /// The mailbox state as the start sequence left it.
    pub state: MailboxState,
    /// Scan or sync.
    pub kind: RunKind,
    /// The `UIDNEXT` of the control `EXAMINE` (`T0`), written at the end of a run that ended well.
    pub uid_next: u32,
    /// Most rows this run may append (`EXISTS + ROW_SLACK`).
    pub row_cap: u64,
    pub run: Arc<RunShared>,
    pub clock: fn() -> i64,
    /// Rows appended by this run, shared with the status of the tests.
    pub appended: Arc<AtomicU64>,
}

/// What the writer thread returns.
pub(crate) struct WriterEnd {
    /// The summary of the scan after the final state was written; `None` when that failed.
    pub summary: Option<ScanSummary>,
    /// A sync's base was advanced by the final write (spec 05 I19).
    pub committed: bool,
    /// An attachments pass found the database's unscanned rows different from what the run left unscanned on
    /// purpose: the live model is stale and must not be cached (S6-6).
    pub model_stale: bool,
}

struct Writer {
    store: Store,
    model: Arc<RwLock<Model>>,
    mailbox: u16,
    account: u32,
    state: MailboxState,
    kind: RunKind,
    uid_next: u32,
    row_cap: u64,
    run: Arc<RunShared>,
    clock: fn() -> i64,
    appended: Arc<AtomicU64>,
    /// Highest UID persisted by this run.
    max_uid: u32,
    /// A failure happened: chunks are discarded, bytes are still counted.
    failed: bool,
    /// The base the driver asked to commit (a sync whose stages all ended well).
    commit: Option<u64>,
    /// The final write advanced the base (a sync), or recorded the completion time (an attachments pass).
    committed: bool,
    /// An attachments window was applied by this run: the pass moves `attachments.rev` at its end.
    wrote_attachments: bool,
    /// Expected rows Gmail did not answer, summed over this run's windows (spec 06 D10): the only rows an
    /// attachments pass may leave unscanned.
    absent_rows: u64,
    /// The end-of-run check of an attachments pass found the model stale (S6-6).
    model_stale: bool,
    /// What the driver said about the end of an attachments pass.
    attach_commit: Option<bool>,
    /// A row of the batch may already exist: the model held rows of this mailbox when the run started, or
    /// recovered rows were added. A fresh scan never overlaps itself (its chunks are disjoint), so it skips the
    /// check. A UID that has a live row is never appended twice (spec 05 I18, security finding S5-1).
    may_overlap: bool,
}

/// Starts the writer thread.
///
/// Errors: the OS could not start a thread (`Io`).
pub(crate) fn spawn(
    init: WriterInit,
    rx: mpsc::Receiver<WriterMsg>,
) -> std::io::Result<JoinHandle<WriterEnd>> {
    std::thread::Builder::new()
        .name(THREAD_NAME.to_owned())
        .spawn(move || run(init, rx))
}

fn run(init: WriterInit, mut rx: mpsc::Receiver<WriterMsg>) -> WriterEnd {
    let mut w = Writer {
        store: init.store,
        model: init.model,
        mailbox: init.mailbox,
        account: init.account,
        state: init.state,
        kind: init.kind,
        uid_next: init.uid_next,
        row_cap: init.row_cap,
        run: init.run,
        clock: init.clock,
        appended: init.appended,
        max_uid: 0,
        failed: false,
        commit: None,
        committed: false,
        wrote_attachments: false,
        absent_rows: 0,
        model_stale: false,
        attach_commit: None,
        may_overlap: false,
    };
    w.may_overlap = w
        .model
        .read()
        .map_or(true, |m| live_count(&m, w.mailbox) > 0);
    let mut ending = Ending::Failed;
    while let Some(msg) = rx.blocking_recv() {
        match msg {
            WriterMsg::Chunk(batch) => {
                if !w.failed
                    && let Err(error) = w.chunk(batch)
                {
                    w.fail(error);
                }
            }
            WriterMsg::ChunkFailed { lo } => {
                if let Err(error) = w.store.mark_chunk_failed(w.mailbox, lo) {
                    w.fail(error.into());
                } else {
                    w.run.progress.chunk_failed();
                }
            }
            WriterMsg::Usage { bytes } => {
                w.usage(bytes);
                w.run.progress.add_bytes(bytes);
            }
            WriterMsg::Updates(updates) => {
                if !w.failed
                    && let Err(error) = w.updates(updates)
                {
                    w.fail(error);
                }
            }
            WriterMsg::Removals(uids) => {
                if !w.failed
                    && let Err(error) = w.removals(&uids)
                {
                    w.fail(error);
                }
            }
            WriterMsg::Recovered(batch) => {
                if !w.failed
                    && let Err(error) = w.recovered(batch)
                {
                    w.fail(error);
                }
            }
            WriterMsg::SyncCommit { highest_modseq } => w.commit = Some(highest_modseq),
            WriterMsg::Attachments(batch) => {
                if !w.failed
                    && let Err(error) = w.attachments(&batch)
                {
                    w.fail(error);
                }
            }
            WriterMsg::AttachCommit { complete } => w.attach_commit = Some(complete),
            WriterMsg::Flush(reply) => {
                // The asker may have given up; nothing to do then.
                let _ = reply.send(());
            }
            WriterMsg::Finish(e) => {
                ending = e;
                break;
            }
        }
    }
    let ending = if w.failed { Ending::Failed } else { ending };
    let summary = w.finish(ending);
    WriterEnd {
        summary,
        committed: w.committed,
        model_stale: w.model_stale,
    }
}

impl Writer {
    /// Records `error` as the failure of the scan and stops accepting chunks.
    fn fail(&mut self, error: EngineError) {
        self.failed = true;
        self.run.fail(error);
    }

    /// Adds `bytes` to the daily counter of today.
    fn usage(&mut self, bytes: u64) {
        if bytes == 0 {
            return;
        }
        let day = day_of((self.clock)());
        if let Err(error) = self.store.add_imap_bytes(self.account, day, bytes) {
            self.fail(error.into());
        }
    }

    /// The rows of `rows` whose UID has no live row yet (a tombstoned row does not count). The UID index is
    /// built once: a linear lookup per row would be quadratic.
    fn without_live(&mut self, rows: &[ScanRow]) -> Result<Vec<ScanRow>, EngineError> {
        let indexed = self.model.read().map_err(poisoned)?.has_uid_index();
        if !indexed {
            self.model.write().map_err(poisoned)?.build_uid_index();
        }
        let model = self.model.read().map_err(poisoned)?;
        let mut seen: HashSet<u32> = HashSet::new();
        Ok(rows
            .iter()
            .filter(|r| {
                let live = model.find_row(self.mailbox, r.uid).is_some_and(|row| {
                    model
                        .columns()
                        .flags_of(row)
                        .is_some_and(|f| !f.contains(Flags::TOMBSTONE))
                });
                !live && seen.insert(r.uid)
            })
            .cloned()
            .collect())
    }

    /// Appends rows to the live model under the caps of the run (rows, heap, `u32` row ids) and the label cap.
    ///
    /// Output: the new row range and the labels dropped by the cap. Errors: `Scan(LimitExceeded)`, `Internal`
    /// (a poisoned lock).
    fn append_rows(&mut self, rows: &[ScanRow]) -> Result<(Range<u32>, u64), EngineError> {
        let fresh: Cow<'_, [ScanRow]> = if self.may_overlap {
            Cow::Owned(self.without_live(rows)?)
        } else {
            Cow::Borrowed(rows)
        };
        let rows = &*fresh;
        let count = rows.len() as u64;
        let appended = self.appended.load(Ordering::Relaxed);
        if appended.saturating_add(count) > self.row_cap {
            return Err(ScanProblem::LimitExceeded.into());
        }
        // Pass 1 (read lock): the caps, and the labels each row may keep.
        let (labels, over_cap) = {
            let model = self.model.read().map_err(poisoned)?;
            if model.heap_bytes() > MAX_HEAP_BYTES
                || u64::from(model.len()).saturating_add(count) > u64::from(u32::MAX)
            {
                return Err(ScanProblem::LimitExceeded.into());
            }
            allowed_labels(rows, &model)
        };
        let inputs: Vec<MessageInput<'_>> = rows
            .iter()
            .zip(&labels)
            .map(|(row, labels)| row.input(self.mailbox, labels))
            .collect();
        // Pass 2 (write lock): the in-memory append, about 10 ms per 5,000 rows.
        let range = {
            let mut model = self.model.write().map_err(poisoned)?;
            model.append(&inputs)
        };
        self.appended.fetch_add(count, Ordering::Relaxed);
        Ok((range, over_cap))
    }

    /// Appends one chunk to the live model and persists it.
    ///
    /// Errors: `Scan(LimitExceeded)` (more rows than `EXISTS` plus the slack, a heap above 1.5 GiB, a model
    /// that would pass `u32::MAX` rows), `Store(..)`, `Internal` (a poisoned lock).
    fn chunk(&mut self, batch: ChunkBatch) -> Result<(), EngineError> {
        if batch
            .rows
            .iter()
            .any(|r| r.uid < batch.lo || r.uid > batch.hi)
        {
            // The reader refuses UIDs outside the range it asked for: this cannot happen, and must not be stored.
            return Err(ScanProblem::LimitExceeded.into());
        }
        let (range, over_cap) = self.append_rows(&batch.rows)?;
        // Pass 3 (read lock, queries keep running): rows, dictionaries and the done-mark in one transaction.
        {
            let model = self.model.read().map_err(poisoned)?;
            self.store
                .persist_chunk(&model, range.clone(), self.mailbox, batch.lo, batch.bytes)?;
        }
        if let Some(top) = batch.rows.iter().map(|r| r.uid).max() {
            self.max_uid = self.max_uid.max(top);
        }
        self.usage(batch.bytes);
        self.run.progress.chunk_committed(
            u64::from(range.end - range.start),
            batch.bytes,
            u64::from(batch.skipped),
            u64::from(batch.dropped_labels) + over_cap,
        );
        Ok(())
    }

    /// Applies one window of the attachments pass (spec 06 section 8.5, `attachments/apply.rs`): the model under
    /// a short write lock, then the rows and their `attachments` entries in one transaction.
    ///
    /// Errors: `Scan(LimitExceeded)` (a row outside the window's range, a heap above 1.5 GiB), `Store(..)`,
    /// `Internal` (a poisoned lock).
    fn attachments(&mut self, batch: &AttachBatch) -> Result<(), EngineError> {
        if batch
            .rows
            .iter()
            .any(|&(uid, _)| uid < batch.lo || uid > batch.hi)
        {
            // The reader refuses UIDs outside the range it asked for: this cannot happen, and must not be stored.
            return Err(ScanProblem::LimitExceeded.into());
        }
        let applied = attachments::apply(&mut self.store, &self.model, self.mailbox, batch)?;
        self.wrote_attachments = true;
        self.absent_rows = self.absent_rows.saturating_add(u64::from(batch.absent));
        self.usage(batch.bytes);
        self.run.progress.attach_applied(
            applied.rows,
            applied.with_attachments,
            applied.parts,
            applied.unreadable,
            applied.oversized,
            u64::from(batch.absent).saturating_add(applied.unknown),
            batch.bytes,
        );
        Ok(())
    }

    /// Applies one changes window (spec 05 section 7.4): finds the rows (never inserts, I18), merges the
    /// server bits and the label set in slices under short write locks, then persists the rows that really
    /// changed. A response that changes nothing writes nothing.
    ///
    /// Errors: `Store(..)`, `Internal` (a poisoned lock).
    fn updates(&mut self, updates: Vec<RowUpdate>) -> Result<(), EngineError> {
        let updates = fold_repeats(updates);
        let indexed = self.model.read().map_err(poisoned)?.has_uid_index();
        if !indexed {
            self.model.write().map_err(poisoned)?.build_uid_index();
        }
        for slice in updates.chunks(UPDATE_SLICE) {
            // Pass 1 (read lock): which rows change, and how.
            let plan = {
                let model = self.model.read().map_err(poisoned)?;
                plan_updates(&model, self.mailbox, slice)
            };
            // Pass 2 (write lock): the in-memory change.
            {
                let mut model = self.model.write().map_err(poisoned)?;
                for todo in &plan.todo {
                    if todo.set != 0 || todo.clear != 0 {
                        // The rows were found a moment ago and only this thread writes: an error cannot happen.
                        let _ = model.set_flags(todo.row, todo.set, todo.clear);
                    }
                    if let Some(labels) = &todo.labels {
                        let names: Vec<&str> = labels.iter().map(String::as_str).collect();
                        let _ = model.set_label_set(todo.row, &names);
                    }
                }
            }
            // Pass 3 (read lock): the rows, in transactions of 10,000.
            if !plan.todo.is_empty() {
                let rows: Vec<u32> = plan.todo.iter().map(|t| t.row).collect();
                let model = self.model.read().map_err(poisoned)?;
                self.store.persist_updates(&model, &rows)?;
            }
            let progress = &self.run.progress;
            progress.add_updated(plan.todo.len() as u64);
            progress.add_changes_skipped(plan.sent_mismatches);
            progress.add_dropped_labels(plan.dropped_labels);
            progress.bump_revision();
        }
        Ok(())
    }

    /// Removes the rows of `uids` (spec 05 section 7.5 step 5, the one function step 7 will hook): tombstone in
    /// the model, then delete the keys from the database. Touches `messages` and `attachments` only (I20).
    ///
    /// Errors: `Store(..)`, `Internal` (a poisoned lock).
    fn removals(&mut self, uids: &[u32]) -> Result<(), EngineError> {
        let indexed = self.model.read().map_err(poisoned)?.has_uid_index();
        if !indexed {
            self.model.write().map_err(poisoned)?.build_uid_index();
        }
        let keys = {
            let mut model = self.model.write().map_err(poisoned)?;
            tombstone_uids(&mut model, self.mailbox, uids)
        };
        self.store.delete_messages(&keys)?;
        self.run.progress.add_removed(keys.len() as u64);
        self.run.progress.bump_revision();
        Ok(())
    }

    /// Adds back the messages Gmail lists and the database lacked: appended and persisted without a chunk mark.
    /// A UID that has a live row by now is not added twice.
    ///
    /// Errors: as [`Writer::chunk`].
    fn recovered(&mut self, batch: RecoveredBatch) -> Result<(), EngineError> {
        let (range, over_cap) = self.append_rows(&batch.rows)?;
        self.may_overlap = true;
        {
            let model = self.model.read().map_err(poisoned)?;
            self.store.persist_rows(&model, range.clone())?;
        }
        self.max_uid = self
            .max_uid
            .max(batch.rows.iter().map(|r| r.uid).max().unwrap_or(0));
        let progress = &self.run.progress;
        progress.add_recovered(u64::from(range.end - range.start));
        progress.add_skipped(u64::from(batch.skipped));
        progress.add_dropped_labels(u64::from(batch.dropped_labels) + over_cap);
        progress.bump_revision();
        Ok(())
    }

    /// Writes the final state of the mailbox, builds the UID index of a complete scan and checkpoints the WAL.
    fn finish(&mut self, ending: Ending) -> Option<ScanSummary> {
        self.run
            .progress
            .set_phase(ScanPhase::Finishing, Instant::now());
        match self.finish_inner(ending) {
            Ok(summary) => Some(summary),
            Err(error) => {
                // A failed scan already carries its first error; the bookkeeping failure is only worth
                // reporting when nothing else went wrong.
                self.run.fail(error);
                None
            }
        }
    }

    fn finish_inner(&mut self, ending: Ending) -> Result<ScanSummary, EngineError> {
        let chunks = self.store.chunk_summary(self.mailbox)?;
        if self.kind == RunKind::Attachments {
            return self.finish_attachments(ending, &chunks);
        }
        let mut state = self.state.clone();
        state.max_uid = state.max_uid.max(self.max_uid);
        let good = ending == Ending::Done && chunks.pending == 0 && chunks.failed == 0;
        match self.kind {
            RunKind::Scan if good => {
                state.last_full_scan_at = Some((self.clock)());
                // The run ended well: `uidnext` and `exists_count` are written now, not at its start (spec 05
                // D4, I19). `exists_count` is what the database holds for the mailbox, deleted rows excluded.
                let live = live_count(&*self.model.read().map_err(poisoned)?, self.mailbox);
                state.uidnext = Some(self.uid_next);
                state.exists_count = Some(u32::try_from(live).unwrap_or(u32::MAX));
                self.model.write().map_err(poisoned)?.build_uid_index();
            }
            // `finish_attachments` returned above: an attachments pass never writes the mailbox state (I27).
            RunKind::Scan | RunKind::Attachments => {}
            RunKind::Sync => {
                if ending == Ending::Done {
                    self.compact_if_due()?;
                }
                // The one statement that moves the sync base (I19): only for a run whose every stage ended
                // well, after every row write of the run is committed. `last_full_scan_at` is never touched.
                if let (true, Some(highest)) = (good, self.commit) {
                    let live = live_count(&*self.model.read().map_err(poisoned)?, self.mailbox);
                    state.highest_modseq = Some(highest);
                    state.uidnext = Some(self.uid_next);
                    state.exists_count = Some(u32::try_from(live).unwrap_or(u32::MAX));
                    state.last_sync_at = Some((self.clock)());
                    self.committed = true;
                }
            }
        }
        self.store.set_mailbox_state(self.mailbox, &state)?;
        self.store.checkpoint()?;
        self.state = state;
        let done_at = self.store.attachments_done_at(self.mailbox)?;
        Ok(summary_from(&chunks, &self.state, done_at))
    }

    /// The end of an attachments pass (spec 06 section 8.5): the two `meta` hints and the checkpoint. It never
    /// calls `set_mailbox_state` (invariant I27): the scan state and the sync base stay as they were.
    fn finish_attachments(
        &mut self,
        ending: Ending,
        chunks: &whosmailing_store::ChunkSummary,
    ) -> Result<ScanSummary, EngineError> {
        // `rev` moves when this run wrote a window or the driver committed (an up-to-date pass), so another
        // process's model cache is dropped (spec 06 D14). A failed run may have written windows too.
        if self.wrote_attachments || self.attach_commit.is_some() {
            self.store.bump_attachments_rev(self.mailbox)?;
        }
        // The flags in the database are the truth (S6-3, S6-6): at the end of a run that says it is complete, the
        // database's unscanned live rows must be exactly the rows the server did not answer (spec 06 D10). Any
        // other count means the model this run worked from was stale (another writer's change that moved no
        // fingerprint): no completion time, not complete, and the model is not cached again.
        if self.attach_commit == Some(true) && ending == Ending::Done {
            if self.store.unscanned_live_rows(self.mailbox)? == self.absent_rows {
                self.store
                    .set_attachments_done_at(self.mailbox, (self.clock)())?;
                self.committed = true;
            } else {
                self.model_stale = true;
            }
        }
        self.store.checkpoint()?;
        let done_at = self.store.attachments_done_at(self.mailbox)?;
        Ok(summary_from(chunks, &self.state, done_at))
    }

    /// Compacts the live model when more than 5 % of its rows are tombstones (spec 05 D7). The generation
    /// changes, so the UI retries once; nothing is persisted (tombstones never are).
    fn compact_if_due(&mut self) -> Result<(), EngineError> {
        let due = {
            let model = self.model.read().map_err(poisoned)?;
            compaction_due(model.tombstones(), model.len())
        };
        if due {
            self.model.write().map_err(poisoned)?.compact();
            self.run.progress.bump_revision();
        }
        Ok(())
    }
}

/// One update that survived the checks of the first pass.
struct Todo {
    row: u32,
    set: u16,
    clear: u16,
    /// The labels to set, `None` when they are unchanged or the response had none.
    labels: Option<Vec<String>>,
}

/// What the first pass of [`Writer::updates`] decided for one slice.
struct UpdatePlan {
    todo: Vec<Todo>,
    sent_mismatches: u64,
    dropped_labels: u64,
}

/// Later answers for the same UID overwrite earlier ones, item by item (spec 05 section 6.3). Order of first
/// appearance is kept.
fn fold_repeats(updates: Vec<RowUpdate>) -> Vec<RowUpdate> {
    let mut seen: HashMap<u32, usize> = HashMap::with_capacity(updates.len());
    let mut out: Vec<RowUpdate> = Vec::with_capacity(updates.len());
    for update in updates {
        match seen.get(&update.uid).copied().and_then(|i| out.get_mut(i)) {
            Some(first) => first.overlay(update),
            None => {
                seen.insert(update.uid, out.len());
                out.push(update);
            }
        }
    }
    out
}

/// The label names of `row`, sorted: how the model holds them.
fn row_labels(model: &Model, row: u32) -> Vec<&str> {
    let dict = model.dict();
    let set = model.columns().labels().get(row as usize).copied();
    let mut names: Vec<&str> = set
        .map(|s| dict.label_sets().get(s))
        .unwrap_or(&[])
        .iter()
        .map(|&id| dict.labels().get(id))
        .collect();
    names.sort_unstable();
    names
}

/// The first pass of [`Writer::updates`], under the read lock: finds each row (an update without a live row is
/// dropped, never inserted, I18), merges the flags, compares the label set, applies the label cap.
fn plan_updates(model: &Model, mailbox: u16, slice: &[RowUpdate]) -> UpdatePlan {
    let (kept, over_cap) =
        allowed_label_lists(slice.iter().filter_map(|u| u.labels.as_deref()), model);
    let mut kept = kept.into_iter();
    let mut plan = UpdatePlan {
        todo: Vec::new(),
        sent_mismatches: 0,
        dropped_labels: over_cap,
    };
    for update in slice {
        plan.dropped_labels += u64::from(update.dropped_labels);
        // `kept` is aligned with the updates that carry labels.
        let new_labels = update.labels.as_ref().and_then(|_| kept.next());
        let Some(row) = model.find_row(mailbox, update.uid) else {
            continue;
        };
        let Some(old) = model.columns().flags_of(row) else {
            continue;
        };
        if old.contains(Flags::TOMBSTONE) {
            continue;
        }
        let merged = update.merge(old.bits());
        if merged.sent_mismatch {
            plan.sent_mismatches += 1;
        }
        let labels = new_labels.and_then(|names| {
            let mut wanted: Vec<&str> = names
                .iter()
                .map(|&n| if n == INBOX_LABEL { "Inbox" } else { n })
                .collect();
            wanted.sort_unstable();
            wanted.dedup();
            (wanted != row_labels(model, row))
                .then(|| names.iter().map(|&n| n.to_owned()).collect())
        });
        let (set, clear) = (merged.flags & !old.bits(), old.bits() & !merged.flags);
        if set != 0 || clear != 0 || labels.is_some() {
            plan.todo.push(Todo {
                row,
                set,
                clear,
                labels,
            });
        }
    }
    plan
}

fn poisoned<T>(_: PoisonError<T>) -> EngineError {
    EngineError::Internal("the live model lock was poisoned")
}

/// The labels of every row of a batch that fit under [`MAX_LABELS`]: a name the model already holds or that
/// an earlier row of the batch introduced is kept; a new name beyond the cap is dropped. Output: the kept
/// labels per row and the number dropped.
fn allowed_labels<'a>(rows: &'a [ScanRow], model: &Model) -> (Vec<Vec<&'a str>>, u64) {
    allowed_label_lists(rows.iter().map(|r| r.labels.as_slice()), model)
}

/// [`allowed_labels`] over any sequence of label lists (the rows of a chunk, the updates of a window).
fn allowed_label_lists<'a>(
    lists: impl Iterator<Item = &'a [String]>,
    model: &Model,
) -> (Vec<Vec<&'a str>>, u64) {
    let pool = model.dict().labels();
    let known = pool.len() as usize;
    let mut fresh: HashSet<&str> = HashSet::new();
    let mut dropped = 0u64;
    let mut out = Vec::new();
    for list in lists {
        let mut kept: Vec<&str> = Vec::with_capacity(list.len());
        for label in list {
            let name = label.as_str();
            if name == INBOX_LABEL || pool.lookup(name).is_some() || fresh.contains(name) {
                kept.push(name);
            } else if known + fresh.len() < MAX_LABELS {
                fresh.insert(name);
                kept.push(name);
            } else {
                dropped += 1;
            }
        }
        out.push(kept);
    }
    (out, dropped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::row::ScanRow;

    fn row(uid: u32, labels: &[&str]) -> ScanRow {
        ScanRow {
            uid,
            gm_msgid: u64::from(uid),
            size: 1,
            day: 1,
            flags: 0,
            labels: labels.iter().map(|l| (*l).to_owned()).collect(),
            party: None,
            dropped_labels: 0,
        }
    }

    use crate::scan::ScanShared;

    fn fixed_clock() -> i64 {
        1_800_000_000
    }

    /// A writer over an in-memory database with one mailbox and a model of `rows` messages of that mailbox,
    /// the last `dead` of them tombstoned.
    fn writer(rows: u32, dead: u32) -> Writer {
        let mut store = Store::open_in_memory().unwrap();
        let account = store.ensure_account("a@gmail.com").unwrap();
        let mailbox = store
            .ensure_mailbox(account, "[Gmail]/All Mail", 9)
            .unwrap();
        let mut model = Model::new();
        let inputs: Vec<MessageInput<'_>> = (1..=rows)
            .map(|uid| MessageInput {
                src: mailbox,
                uid,
                gm_msgid: u64::from(uid),
                size: 1,
                day: 1,
                flags: Flags(0),
                labels: &[],
                party: None,
            })
            .collect();
        model.append(&inputs);
        for row in rows - dead..rows {
            model.tombstone(row).unwrap();
        }
        let progress = Arc::new(ScanShared::new(account, 1, Instant::now()));
        Writer {
            store,
            model: Arc::new(RwLock::new(model)),
            mailbox,
            account,
            state: MailboxState {
                uidvalidity: 9,
                highest_modseq: Some(500),
                ..MailboxState::default()
            },
            kind: RunKind::Scan,
            uid_next: 1_234,
            row_cap: 10_000,
            run: Arc::new(RunShared::new(account, progress)),
            clock: fixed_clock,
            appended: Arc::new(AtomicU64::new(0)),
            max_uid: 0,
            failed: false,
            commit: None,
            committed: false,
            wrote_attachments: false,
            absent_rows: 0,
            model_stale: false,
            attach_commit: None,
            may_overlap: false,
        }
    }

    #[test]
    fn an_up_to_date_end_never_records_done_over_unscanned_rows_of_the_database() {
        // S6-3: the model of this writer says everything is scanned, the database holds unscanned live rows.
        let mut w = writer(10, 0);
        {
            let model = w.model.read().unwrap();
            w.store.save_model(&model).unwrap();
        }
        assert!(w.store.unscanned_live_rows(w.mailbox).unwrap() > 0);
        w.kind = RunKind::Attachments;
        w.attach_commit = Some(true);
        let summary = w.finish_inner(Ending::Done).unwrap();
        assert_eq!(w.store.attachments_done_at(w.mailbox).unwrap(), None);
        assert_eq!(summary.attachments_done_at, None);
        assert!(!w.committed);
        assert_eq!(w.store.attachments_rev(w.mailbox).unwrap(), 1);
    }

    #[test]
    fn an_attachments_end_writes_the_two_hints_and_never_the_mailbox_state() {
        let mut w = writer(10, 0);
        w.kind = RunKind::Attachments;
        let before = w.store.mailbox_state(w.mailbox).unwrap();
        w.wrote_attachments = true;
        w.attach_commit = Some(true);
        let summary = w.finish_inner(Ending::Done).unwrap();
        assert_eq!(w.store.mailbox_state(w.mailbox).unwrap(), before, "I27");
        assert_eq!(w.store.attachments_rev(w.mailbox).unwrap(), 1);
        assert_eq!(
            w.store.attachments_done_at(w.mailbox).unwrap(),
            Some(fixed_clock())
        );
        assert_eq!(summary.attachments_done_at, Some(fixed_clock()));
        assert!(w.committed);

        // An incomplete or stopped pass moves `rev` but not `done_at`.
        let mut w = writer(10, 0);
        w.kind = RunKind::Attachments;
        w.wrote_attachments = true;
        w.attach_commit = Some(false);
        w.finish_inner(Ending::Done).unwrap();
        assert_eq!(w.store.attachments_rev(w.mailbox).unwrap(), 1);
        assert_eq!(w.store.attachments_done_at(w.mailbox).unwrap(), None);
        assert!(!w.committed);
    }

    #[test]
    fn a_good_end_writes_uidnext_and_the_live_row_count_last() {
        let mut w = writer(10, 3);
        let summary = w.finish_inner(Ending::Done).unwrap();
        let state = w.store.mailbox_state(w.mailbox).unwrap();
        assert_eq!(state.uidnext, Some(1_234), "UIDNEXT of the control EXAMINE");
        assert_eq!(
            state.exists_count,
            Some(7),
            "live rows: the tombstones are not counted"
        );
        assert_eq!(state.last_full_scan_at, Some(fixed_clock()));
        assert_eq!(
            state.highest_modseq,
            Some(500),
            "the base is not the writer's to move in a scan"
        );
        assert!(summary.complete);
        assert_eq!(
            summary.messages, 7,
            "the summary of a complete scan reads exists_count"
        );
    }

    #[test]
    fn a_stop_or_a_failure_leaves_uidnext_and_the_count_alone() {
        for ending in [
            Ending::Stopped(ScanStopReason::Cancelled),
            Ending::Stopped(ScanStopReason::DailyBudget),
            Ending::Failed,
        ] {
            let mut w = writer(10, 0);
            w.finish_inner(ending).unwrap();
            let state = w.store.mailbox_state(w.mailbox).unwrap();
            assert_eq!(
                (state.uidnext, state.exists_count, state.last_full_scan_at),
                (None, None, None),
                "{ending:?}"
            );
        }
    }

    #[test]
    fn a_scan_with_a_pending_chunk_is_not_a_good_end() {
        let mut w = writer(10, 0);
        w.store.plan_chunks(w.mailbox, 9, &[(1, 10)]).unwrap();
        let summary = w.finish_inner(Ending::Done).unwrap();
        let state = w.store.mailbox_state(w.mailbox).unwrap();
        assert_eq!((state.uidnext, state.exists_count), (None, None));
        assert!(!summary.complete);
    }

    #[test]
    fn labels_beyond_the_cap_are_dropped_and_counted() {
        let model = Model::new();
        let names: Vec<String> = (0..MAX_LABELS + 5).map(|i| format!("l{i}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let rows = vec![row(1, &refs), row(2, &["l0", "\\Inbox", "late"])];
        let (kept, dropped) = allowed_labels(&rows, &model);
        // The empty entry 0 of the pool counts towards the cap.
        let room = MAX_LABELS - model.dict().labels().len() as usize;
        assert_eq!(kept[0].len(), room);
        assert_eq!(
            dropped as usize,
            (MAX_LABELS + 5 - room) + 1,
            "the overflow of the first row and the new name of the second"
        );
        assert_eq!(
            kept[1],
            vec!["l0", "\\Inbox"],
            "a known name and the inbox stay"
        );
    }
}
