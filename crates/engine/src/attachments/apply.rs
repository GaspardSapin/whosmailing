//! What the writer thread does with one finished window (spec 06 section 8.5, invariants I27 and I29): find
//! each answered row through the UID index (a row is never inserted), record its summary in the live model
//! under a short write lock, then persist the touched rows in one transaction, flags and `attachments` rows
//! together, under the read lock.
//!
//! The only flag bits that change are `ATTACH_SCANNED` and `HAS_ATTACHMENT`, through `Model::try_set_attachments`.

use std::sync::{PoisonError, RwLock};

use whosmailing_model::{AttachSummary, Flags, Model};
use whosmailing_store::{Store, StoreError};

use super::policy::clamp_to_size;
use super::{AttachBatch, RowResult};
use crate::error::EngineError;

/// The model heap above which the pass stops as `LimitExceeded` (1.5 GiB, the scan's cap).
const MAX_HEAP_BYTES: usize = crate::scan::MAX_HEAP_BYTES;

/// What one window changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Applied {
    /// Rows found and recorded (readable or not).
    pub rows: u64,
    /// Of those, rows in which at least one attachment was found.
    pub with_attachments: u64,
    /// Attachment parts found.
    pub parts: u64,
    /// Rows recorded as scanned and empty because their structure could not be read.
    pub unreadable: u64,
    /// Of those, rows over the framer's caps even alone.
    pub oversized: u64,
    /// Answered UIDs that have no live row (never inserted, spec 06 I27): left unscanned.
    pub unknown: u64,
}

fn poisoned<T>(_: PoisonError<T>) -> EngineError {
    EngineError::Internal("the live model lock was poisoned")
}

fn out_of_memory() -> EngineError {
    EngineError::Store(StoreError::Io(std::io::Error::from(
        std::io::ErrorKind::OutOfMemory,
    )))
}

/// Records the rows of `batch` in `model` and persists them in `store`.
///
/// Inputs: the open store, the live model, the mailbox id (the model's `src`) and the finished window. The UID
/// index of the model is built once, on the first call. Output: what changed. Each summary is clamped to the
/// row's `RFC822.SIZE` here (invariant I30), where the row is known.
///
/// Errors: `Scan(LimitExceeded)` (the model heap is above its cap), `Store(Io(OutOfMemory))` (the attachment
/// table cannot grow), `Store(..)` from the transaction (the model then holds the window and the database does
/// not: the run fails and the next one repeats the idempotent window), `Internal` (a poisoned lock).
pub(crate) fn apply(
    store: &mut Store,
    model: &RwLock<Model>,
    mailbox: u16,
    batch: &AttachBatch,
) -> Result<Applied, EngineError> {
    if !model.read().map_err(poisoned)?.has_uid_index() {
        model.write().map_err(poisoned)?.build_uid_index();
    }
    let mut applied = Applied::default();
    let mut touched: Vec<u32> = Vec::new();
    touched
        .try_reserve_exact(batch.rows.len())
        .map_err(|_| out_of_memory())?;
    {
        let mut m = model.write().map_err(poisoned)?;
        if m.heap_bytes() > MAX_HEAP_BYTES {
            return Err(crate::scan::ScanProblem::LimitExceeded.into());
        }
        for &(uid, result) in &batch.rows {
            let Some(row) = m.find_row(mailbox, uid) else {
                applied.unknown += 1;
                continue;
            };
            let Some(flags) = m.columns().flags_of(row) else {
                applied.unknown += 1;
                continue;
            };
            if flags.contains(Flags::TOMBSTONE) {
                applied.unknown += 1;
                continue;
            }
            let size = m.columns().size().get(row as usize).copied().unwrap_or(0);
            let summary = match result {
                RowResult::Summary(s) => clamp_to_size(s, size),
                RowResult::Unreadable { oversized } => {
                    applied.unreadable += 1;
                    applied.oversized += u64::from(oversized);
                    AttachSummary::default()
                }
            };
            if !summary.is_empty() {
                applied.with_attachments += 1;
                applied.parts += u64::from(summary.total_count());
            }
            m.try_set_attachments(row, summary)
                .map_err(|_| out_of_memory())?;
            touched.push(row);
            applied.rows += 1;
        }
    }
    if !touched.is_empty() {
        let m = model.read().map_err(poisoned)?;
        store.persist_updates(&m, &touched)?;
    }
    Ok(applied)
}

#[cfg(test)]
mod tests {
    use whosmailing_model::{AttachKind, MessageInput, PartyInput};

    use super::*;

    const MAILBOX: u16 = 0;

    fn pdf(bytes: u32) -> AttachSummary {
        let mut s = AttachSummary::default();
        s.add(AttachKind::Pdf, bytes);
        s
    }

    /// A store and a model holding `uids` as rows of size `size`, persisted.
    fn rig(uids: &[u32], size: u32) -> (Store, RwLock<Model>) {
        let mut store = Store::open_in_memory().unwrap();
        let account = store.ensure_account("a@gmail.com").unwrap();
        let mailbox = store
            .ensure_mailbox(account, "[Gmail]/All Mail", 7)
            .unwrap();
        assert_eq!(mailbox, MAILBOX);
        let mut model = Model::new();
        let party = PartyInput {
            addr: "a@b.com",
            name: "",
            host: "b.com",
            domain: "b.com",
        };
        let inputs: Vec<MessageInput<'_>> = uids
            .iter()
            .map(|&uid| MessageInput {
                src: MAILBOX,
                uid,
                gm_msgid: u64::from(uid),
                size,
                day: 18_000,
                flags: Flags(0),
                labels: &[],
                party: Some(party),
            })
            .collect();
        let range = model.append(&inputs);
        store.persist_rows(&model, range).unwrap();
        (store, RwLock::new(model))
    }

    fn batch(rows: Vec<(u32, RowResult)>) -> AttachBatch {
        AttachBatch {
            lo: 1,
            hi: 100,
            rows,
            bytes: 10,
            absent: 0,
        }
    }

    #[test]
    fn a_window_sets_the_flags_and_persists_flags_and_rows_together() {
        let (mut store, model) = rig(&[1, 2, 3, 4], 1_000_000);
        let b = batch(vec![
            (1, RowResult::Summary(pdf(500))),
            (2, RowResult::Summary(AttachSummary::default())),
            (3, RowResult::Unreadable { oversized: false }),
            (4, RowResult::Unreadable { oversized: true }),
        ]);
        let a = apply(&mut store, &model, MAILBOX, &b).unwrap();
        assert_eq!(
            a,
            Applied {
                rows: 4,
                with_attachments: 1,
                parts: 1,
                unreadable: 2,
                oversized: 1,
                unknown: 0
            }
        );
        let reloaded = store.load_model().unwrap();
        let live = model.read().unwrap();
        assert_eq!(reloaded.len(), 4);
        for row in 0..4u32 {
            let f = reloaded.columns().flags_of(row).unwrap();
            assert!(f.contains(Flags::ATTACH_SCANNED), "row {row} is scanned");
            assert_eq!(f.contains(Flags::HAS_ATTACHMENT), row == 0);
            assert_eq!(
                live.columns().flags_of(row),
                reloaded.columns().flags_of(row)
            );
        }
        assert_eq!(reloaded.attachments(0), Some(&pdf(500)));
        assert_eq!(reloaded.attachments(1), None);
    }

    #[test]
    fn a_summary_is_clamped_to_the_size_of_the_row() {
        let (mut store, model) = rig(&[1], 1_000);
        let b = batch(vec![(1, RowResult::Summary(pdf(4_000_000_000)))]);
        apply(&mut store, &model, MAILBOX, &b).unwrap();
        let live = model.read().unwrap();
        let total = live.attachments(0).map(AttachSummary::total_bytes);
        assert_eq!(
            total,
            Some(1_000),
            "a lying server cannot exceed RFC822.SIZE"
        );
    }

    #[test]
    fn an_answer_without_a_row_is_counted_never_inserted() {
        let (mut store, model) = rig(&[1], 1_000);
        let b = batch(vec![
            (1, RowResult::Summary(pdf(10))),
            (77, RowResult::Summary(pdf(10))),
        ]);
        let a = apply(&mut store, &model, MAILBOX, &b).unwrap();
        assert_eq!((a.rows, a.unknown), (1, 1));
        assert_eq!(model.read().unwrap().len(), 1);
        assert_eq!(store.load_model().unwrap().len(), 1);
    }

    #[test]
    fn a_tombstoned_row_is_left_alone() {
        let (mut store, model) = rig(&[1, 2], 1_000);
        {
            let mut m = model.write().unwrap();
            m.build_uid_index();
            let row = m.find_row(MAILBOX, 2).unwrap();
            m.tombstone(row).unwrap();
        }
        let b = batch(vec![
            (1, RowResult::Summary(pdf(10))),
            (2, RowResult::Summary(pdf(10))),
        ]);
        let a = apply(&mut store, &model, MAILBOX, &b).unwrap();
        assert_eq!((a.rows, a.unknown), (1, 1));
    }

    #[test]
    fn an_empty_window_writes_nothing() {
        let (mut store, model) = rig(&[1], 1_000);
        let a = apply(&mut store, &model, MAILBOX, &batch(Vec::new())).unwrap();
        assert_eq!(a, Applied::default());
    }
}
