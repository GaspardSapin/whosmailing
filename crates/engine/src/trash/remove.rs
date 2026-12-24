//! Local removal of what a move was observed to have taken out of All Mail (spec 07 D12, D13, I40, section 8.3
//! step 4).
//!
//! One slice at a time (at most 500 rows under one write lock hold): `Store::trash_move_apply_moved` (one
//! transaction: the items become `Moved`, their `messages` and `attachments` rows go, `exists_count` is lowered,
//! nothing else changes, so the sync base stays untouched), then the live model tombstones the rows, compacts
//! under the step-5 rule and the revision moves so that the UI reloads. The database is written first: a crash
//! between the two leaves a model that is rebuilt from the database at the next start.

use std::sync::{Arc, Mutex, PoisonError, RwLock};

use whosmailing_model::Model;
use whosmailing_store::Store;

use crate::error::EngineError;
use crate::scan::ScanShared;
use crate::sync::{compaction_due, tombstone_uids};

/// The one store of the run, shared by the blocking closures that write it (one at a time).
pub(crate) type SharedStore = Arc<Mutex<Store>>;

/// Locks the store of the run.
pub(crate) fn lock(store: &SharedStore) -> std::sync::MutexGuard<'_, Store> {
    store.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The error of a poisoned model lock (a writer panicked).
pub(crate) fn poisoned<T>(_: PoisonError<T>) -> EngineError {
    EngineError::Internal("the live model lock was poisoned")
}

/// Records the slice `uids` (ascending, UIDs of `mailbox`) as moved and removes it locally.
///
/// Inputs: the store, the live model, the batch, the mailbox id and the UIDs observed absent from All Mail.
/// Output: the number of `messages` rows deleted. Blocking: call it through `crate::blocking`.
///
/// Errors: `Store(..)`, `Internal` (a poisoned model lock).
pub(crate) fn record_moved(
    store: &SharedStore,
    model: &Arc<RwLock<Model>>,
    progress: &ScanShared,
    batch: i64,
    mailbox: u16,
    uids: &[u32],
) -> Result<u32, EngineError> {
    if uids.is_empty() {
        return Ok(0);
    }
    let keys: Vec<(u16, u32)> = uids.iter().map(|&u| (mailbox, u)).collect();
    let deleted = lock(store).trash_move_apply_moved(batch, &keys)?;
    let indexed = model.read().map_err(poisoned)?.has_uid_index();
    if !indexed {
        model.write().map_err(poisoned)?.build_uid_index();
    }
    {
        let mut m = model.write().map_err(poisoned)?;
        tombstone_uids(&mut m, mailbox, uids);
        if compaction_due(m.tombstones(), m.len()) {
            m.compact();
        }
    }
    progress.bump_revision();
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use whosmailing_model::{Flags, MessageInput, PartyInput};
    use whosmailing_store::{BatchState, TrashMoveItem};

    #[test]
    fn a_recorded_slice_leaves_the_database_and_the_model_together() {
        let mut store = Store::open_in_memory().unwrap();
        let acc = store.ensure_account("a@x.example").unwrap();
        let mb = store.ensure_mailbox(acc, "All", 7).unwrap();
        let mut model = Model::new();
        let mut items = Vec::new();
        for uid in 1..=40u32 {
            model.append(&[MessageInput {
                src: mb,
                uid,
                gm_msgid: u64::from(uid),
                size: 10,
                day: 5,
                flags: Flags(0),
                labels: &[],
                party: Some(PartyInput {
                    addr: "p@x.example",
                    name: "",
                    host: "x.example",
                    domain: "x.example",
                }),
            }]);
            items.push(TrashMoveItem {
                mailbox: mb,
                uid,
                gm_msgid: u64::from(uid),
                size: 10,
            });
        }
        store.save_model(&model).unwrap();
        let batch = store.create_trash_plan(acc, "{}", &items).unwrap();
        store
            .set_trash_move_batch_state(batch, BatchState::Running)
            .unwrap();
        let store: SharedStore = Arc::new(Mutex::new(store));
        let model = Arc::new(RwLock::new(model));
        let progress = ScanShared::new(acc, 1, Instant::now());
        let moved: Vec<u32> = (1..=10).collect();
        let deleted = record_moved(&store, &model, &progress, batch, mb, &moved).unwrap();
        assert_eq!(deleted, 10);
        let m = model.read().unwrap();
        assert_eq!(crate::sync::live_count(&m, mb), 30);
        assert_eq!(lock(&store).message_count().unwrap(), 30);
        assert_eq!(
            lock(&store).trash_move_counts(batch).unwrap().moved.count,
            10
        );
        // Replaying the same slice changes nothing and still succeeds.
        drop(m);
        assert_eq!(
            record_moved(&store, &model, &progress, batch, mb, &moved).unwrap(),
            0
        );
        assert_eq!(crate::sync::live_count(&model.read().unwrap(), mb), 30);
    }
}
