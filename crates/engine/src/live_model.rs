//! `LiveModelCache`: the live model of the last run, kept for the next one (spec 05 D14 and section 7.9).
//!
//! The model is `Arc<RwLock<Model>>`: the shell's `LiveSession` holds the same `Arc`, so reusing it means no
//! second copy ever exists and no reload (0.3 s at 1M rows). It is a cache over an external truth, the database:
//! it is reused only when the database [`Fingerprint`] is exactly what it was after the last run's final write.
//! The fingerprint covers the account count, every mailbox state and every mailbox's chunk summary, not the row
//! content (spec 05 section 17 item 11: the database is single-writer by `<db>.lock`). Since step 6 it also
//! covers every mailbox's `attachments.rev` hint (spec 06 D14): a pass by another process moves neither a mailbox
//! state nor a chunk summary, but it bumps that counter.
//!
//! This file is the pure part: the fingerprint and the cache rule. It reads the store only through
//! [`Fingerprint::read`].

use std::sync::{Arc, Mutex, PoisonError, RwLock};

use whosmailing_model::Model;
use whosmailing_store::{ChunkSummary, MailboxRow, Store, StoreError};

/// What the database said about the scan state at one instant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Fingerprint {
    /// Number of accounts.
    accounts: usize,
    /// Every mailbox (identity and state), in id order, with its chunk summary and its `attachments.rev`.
    mailboxes: Vec<(MailboxRow, ChunkSummary, u64)>,
}

impl Fingerprint {
    #[cfg(test)]
    /// Builds a fingerprint from what the store returned (kept apart from [`Fingerprint::read`] so that the
    /// comparison is testable without a database). Every `attachments.rev` is 0; see
    /// [`Fingerprint::with_attachments_rev`].
    pub(crate) fn from_parts(
        accounts: usize,
        mailboxes: Vec<(MailboxRow, ChunkSummary)>,
    ) -> Fingerprint {
        Fingerprint {
            accounts,
            mailboxes: mailboxes.into_iter().map(|(m, c)| (m, c, 0)).collect(),
        }
    }

    #[cfg(test)]
    /// The same fingerprint with the `attachments.rev` of mailbox `id` set to `rev` (no effect when there is no
    /// such mailbox).
    pub(crate) fn with_attachments_rev(mut self, id: u16, rev: u64) -> Fingerprint {
        for (mailbox, _, r) in &mut self.mailboxes {
            if mailbox.id == id {
                *r = rev;
            }
        }
        self
    }

    /// Reads the fingerprint of `store`: the accounts, `list_mailboxes`, `chunk_summary` and `attachments_rev`
    /// of each mailbox.
    ///
    /// Errors: whatever those reads return (`Corrupt`, `Timeout`, `Sqlite`, ...).
    pub(crate) fn read(store: &Store) -> Result<Fingerprint, StoreError> {
        let accounts = store.list_accounts()?.len();
        let mut mailboxes = Vec::new();
        for mailbox in store.list_mailboxes()? {
            let chunks = store.chunk_summary(mailbox.id)?;
            let attachments_rev = store.attachments_rev(mailbox.id)?;
            mailboxes.push((mailbox, chunks, attachments_rev));
        }
        Ok(Fingerprint {
            accounts,
            mailboxes,
        })
    }
}

/// A model and the fingerprint of the database it equals.
type Cached = (Arc<RwLock<Model>>, Fingerprint);

/// The cache: at most one model, the one the last run left.
#[derive(Default)]
pub(crate) struct LiveModelCache {
    slot: Mutex<Option<Cached>>,
}

impl LiveModelCache {
    /// Remembers `model` as equal to the database whose fingerprint is `fingerprint`, read **after** the run's
    /// final write. Call it only for a run that ended `done` or `stopped` with no failure: a failed run leaves
    /// the model possibly ahead of the database, so it must [`clear`](LiveModelCache::clear) instead.
    pub(crate) fn store(&self, model: Arc<RwLock<Model>>, fingerprint: Fingerprint) {
        *self.slot.lock().unwrap_or_else(PoisonError::into_inner) = Some((model, fingerprint));
    }

    /// The cached model when `now` is exactly the fingerprint it was stored with (a clone of the `Arc`: the
    /// holder of the old reference keeps seeing the same model). Otherwise the cache is emptied and `None`
    /// is returned: the caller reloads from the database.
    pub(crate) fn reuse(&self, now: &Fingerprint) -> Option<Arc<RwLock<Model>>> {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        match slot.as_ref() {
            Some((model, then)) if then == now => Some(Arc::clone(model)),
            _ => {
                *slot = None;
                None
            }
        }
    }

    /// Drops the reference (a failed run, a logout of the account, a database replaced).
    pub(crate) fn clear(&self) {
        *self.slot.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// `true` while a model is cached.
    pub(crate) fn is_cached(&self) -> bool {
        self.slot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }
}

#[cfg(test)]
mod tests {
    use whosmailing_store::MailboxState;

    use super::*;

    fn mailbox(id: u16, modseq: u64) -> (MailboxRow, ChunkSummary) {
        (
            MailboxRow {
                id,
                account_id: 1,
                name: "[Gmail]/All Mail".to_owned(),
                state: MailboxState {
                    uidvalidity: 7,
                    highest_modseq: Some(modseq),
                    ..MailboxState::default()
                },
            },
            ChunkSummary {
                done: 3,
                rows_done: 30,
                max_uid_hi: Some(30),
                ..ChunkSummary::default()
            },
        )
    }

    fn model() -> Arc<RwLock<Model>> {
        Arc::new(RwLock::new(Model::new()))
    }

    #[test]
    fn an_equal_fingerprint_reuses_the_same_arc() {
        let cache = LiveModelCache::default();
        let m = model();
        let fp = Fingerprint::from_parts(1, vec![mailbox(0, 5)]);
        assert!(cache.reuse(&fp).is_none(), "nothing cached yet");
        cache.store(Arc::clone(&m), fp.clone());
        let again = cache.reuse(&fp).expect("equal fingerprint");
        assert!(Arc::ptr_eq(&m, &again), "the very same model, not a copy");
        // Reuse keeps it cached for the run after.
        assert!(cache.is_cached());
        assert!(Arc::ptr_eq(&m, &cache.reuse(&fp).expect("still cached")));
    }

    #[test]
    fn any_difference_drops_the_reference() {
        let base = Fingerprint::from_parts(1, vec![mailbox(0, 5)]);
        let other_state = Fingerprint::from_parts(1, vec![mailbox(0, 6)]);
        let other_accounts = Fingerprint::from_parts(2, vec![mailbox(0, 5)]);
        let mut chunked = mailbox(0, 5);
        chunked.1.done += 1;
        let other_chunks = Fingerprint::from_parts(1, vec![chunked]);
        let more_mailboxes = Fingerprint::from_parts(1, vec![mailbox(0, 5), mailbox(1, 5)]);
        let other_pass = base.clone().with_attachments_rev(0, 1);
        for changed in [
            other_state,
            other_accounts,
            other_chunks,
            more_mailboxes,
            other_pass,
        ] {
            let cache = LiveModelCache::default();
            cache.store(model(), base.clone());
            assert!(cache.reuse(&changed).is_none());
            assert!(!cache.is_cached(), "a mismatch empties the cache");
            assert!(cache.reuse(&base).is_none(), "and it does not come back");
        }
    }

    #[test]
    fn clear_forgets_the_model() {
        let cache = LiveModelCache::default();
        let fp = Fingerprint::from_parts(1, vec![mailbox(0, 5)]);
        cache.store(model(), fp.clone());
        cache.clear();
        assert!(!cache.is_cached());
        assert!(cache.reuse(&fp).is_none());
    }

    #[test]
    fn a_new_store_replaces_the_old_model() {
        let cache = LiveModelCache::default();
        let (a, b) = (model(), model());
        let fp = Fingerprint::from_parts(1, vec![mailbox(0, 5)]);
        cache.store(Arc::clone(&a), fp.clone());
        cache.store(Arc::clone(&b), fp.clone());
        assert!(Arc::ptr_eq(&b, &cache.reuse(&fp).expect("cached")));
    }

    #[test]
    fn the_fingerprint_follows_the_database() {
        let mut store = Store::open_in_memory().unwrap();
        let empty = Fingerprint::read(&store).unwrap();
        assert_eq!(
            empty,
            Fingerprint::read(&store).unwrap(),
            "reading changes nothing"
        );
        let account = store.ensure_account("a@gmail.com").unwrap();
        let with_account = Fingerprint::read(&store).unwrap();
        assert_ne!(empty, with_account);
        let mb = store
            .ensure_mailbox(account, "[Gmail]/All Mail", 7)
            .unwrap();
        let with_mailbox = Fingerprint::read(&store).unwrap();
        assert_ne!(with_account, with_mailbox);
        store.plan_chunks(mb, 7, &[(1, 10)]).unwrap();
        let planned = Fingerprint::read(&store).unwrap();
        assert_ne!(with_mailbox, planned, "a chunk summary moves it");
        let mut state = store.mailbox_state(mb).unwrap();
        state.last_sync_at = Some(5);
        store.set_mailbox_state(mb, &state).unwrap();
        let synced = Fingerprint::read(&store).unwrap();
        assert_ne!(planned, synced, "a mailbox state moves it");
        // Another writer that touched nothing the fingerprint covers is invisible, by design (section 17 item 11).
        store.set_meta("unrelated", "1").unwrap();
        assert_eq!(synced, Fingerprint::read(&store).unwrap());
        // A pass by another process bumps `attachments.rev`: that one is covered (spec 06 D14).
        store.bump_attachments_rev(mb).unwrap();
        let passed = Fingerprint::read(&store).unwrap();
        assert_ne!(synced, passed, "an attachments pass moves it");
        // The completion time of a pass is not part of it (the rev always moves with it).
        store.set_attachments_done_at(mb, 9).unwrap();
        assert_eq!(passed, Fingerprint::read(&store).unwrap());
    }

    #[test]
    fn an_equal_attachments_rev_reuses_and_a_different_one_drops() {
        let cache = LiveModelCache::default();
        let m = model();
        let fp = Fingerprint::from_parts(1, vec![mailbox(0, 5)]).with_attachments_rev(0, 3);
        cache.store(Arc::clone(&m), fp.clone());
        assert!(Arc::ptr_eq(&m, &cache.reuse(&fp).expect("same rev")));
        let later = fp.clone().with_attachments_rev(0, 4);
        assert!(cache.reuse(&later).is_none());
        assert!(!cache.is_cached());
    }
}
