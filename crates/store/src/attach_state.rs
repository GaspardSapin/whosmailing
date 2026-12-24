//! State of the attachments pass (spec 06 section 9): the reset of a mailbox's attachment data (`--rescan`),
//! the two `meta` hints `attachments.rev.<mailbox>` and `attachments.done_at.<mailbox>`, and the row counts that
//! `whosmailing attachments status` prints.
//!
//! No schema change and no DDL: every statement is DML on the existing `messages`, `attachments` and `meta`
//! tables. The flags are the truth ("is this row scanned"); the two `meta` values are hints, so a hostile or
//! missing value reads as `0` or `None`, never as an error.

use rusqlite::TransactionBehavior;
use rusqlite::types::Value;
use whosmailing_model::Flags;

use crate::{Store, StoreError, harden};

/// Prefix of the `meta` key that counts the passes that wrote to a mailbox (`attachments.rev.<mailbox>`).
const REV_KEY_PREFIX: &str = "attachments.rev.";
/// Prefix of the `meta` key holding the Unix time of the last complete pass (`attachments.done_at.<mailbox>`).
const DONE_AT_KEY_PREFIX: &str = "attachments.done_at.";
/// The two flag bits a pass owns (`HAS_ATTACHMENT`, `ATTACH_SCANNED`); `--rescan` clears exactly these.
const ATTACH_BITS: u16 = Flags::HAS_ATTACHMENT | Flags::ATTACH_SCANNED;

/// What the rows of one mailbox say about the attachments pass (read from the database, no model needed).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AttachRowCounts {
    /// Rows of the mailbox in `messages`.
    pub rows: u64,
    /// Rows with `ATTACH_SCANNED`.
    pub scanned: u64,
    /// Rows with `HAS_ATTACHMENT`.
    pub with_attachments: u64,
}

/// The `meta` key `<prefix><mailbox>`.
fn key(prefix: &str, mailbox: u16) -> String {
    format!("{prefix}{mailbox}")
}

impl Store {
    /// Forgets the attachment data of `mailbox` (spec 06 D15, `--rescan`): in ONE transaction clears
    /// `HAS_ATTACHMENT` and `ATTACH_SCANNED` of every row of the mailbox (no other bit changes) and deletes the
    /// mailbox's `attachments` rows, and adds one to the mailbox's `attachments.rev` hint (S6-3: another process's
    /// cached model must not survive a committed reset, even when the run that follows writes no window). A kill
    /// leaves all of it done or none of it. `done_at` is not touched. The caller clears its in-memory model too
    /// (`Model::reset_attachments`), after this call.
    ///
    /// Output: the number of `messages` rows that changed (rows that had at least one of the two bits).
    ///
    /// # Errors
    /// `NotFound` (unknown mailbox), `Corrupt` (the count does not fit `u64`), `Sqlite`.
    pub fn reset_attachments(&mut self, mailbox: u16) -> Result<u64, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let known: Option<i64> = {
            use rusqlite::OptionalExtension;
            tx.prepare_cached("SELECT id FROM mailboxes WHERE id = ?1")?
                .query_row([mailbox], |r| r.get(0))
                .optional()?
        };
        if known.is_none() {
            return Err(StoreError::NotFound(format!("mailbox {mailbox}")));
        }
        let changed = tx
            .prepare_cached(
                "UPDATE messages SET flags = flags & ?1 WHERE mailbox_id = ?2 AND flags & ?3 != 0",
            )?
            .execute((i64::from(!ATTACH_BITS), mailbox, i64::from(ATTACH_BITS)))?;
        tx.prepare_cached("DELETE FROM attachments WHERE mailbox_id = ?1")?
            .execute([mailbox])?;
        // The same transaction as the reset: the fingerprint of another process moves with the flags.
        // A hint: anything but decimal text (a forged BLOB, an integer, NULL) reads as 0, like `hint`.
        let rev: Option<Value> = {
            use rusqlite::OptionalExtension;
            tx.prepare_cached("SELECT value FROM meta WHERE key = ?1")?
                .query_row([key(REV_KEY_PREFIX, mailbox)], |r| r.get(0))
                .optional()?
        };
        let next = match rev {
            Some(Value::Text(v)) => v.parse::<u64>().ok(),
            _ => None,
        }
        .unwrap_or(0)
        .saturating_add(1);
        crate::db::set_meta(&tx, &key(REV_KEY_PREFIX, mailbox), &next.to_string())?;
        tx.commit()?;
        u64::try_from(changed)
            .map_err(|_| StoreError::Corrupt("reset_attachments: count overflows".into()))
    }

    /// The number of attachment passes that wrote to `mailbox` (`meta` `attachments.rev.<mailbox>`): part of
    /// the model-cache fingerprint, so a pass by another process is seen.
    ///
    /// Output: the stored count; `0` when the key is absent or its value is not a decimal `u64` (a hint, never an
    /// error).
    ///
    /// # Errors
    /// `Sqlite`, `Timeout` when the time budget expires.
    pub fn attachments_rev(&self, mailbox: u16) -> Result<u64, StoreError> {
        Ok(self
            .hint(&key(REV_KEY_PREFIX, mailbox))?
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0))
    }

    /// Adds one to `attachments.rev.<mailbox>` (saturating; an absent or hostile value counts as `0`).
    ///
    /// # Errors
    /// `Sqlite`, `Timeout` (reading the old value).
    pub fn bump_attachments_rev(&mut self, mailbox: u16) -> Result<(), StoreError> {
        let next = self.attachments_rev(mailbox)?.saturating_add(1);
        self.set_meta(&key(REV_KEY_PREFIX, mailbox), &next.to_string())
    }

    /// The Unix time at which a pass last left no unscanned live row in `mailbox` (`meta`
    /// `attachments.done_at.<mailbox>`).
    ///
    /// Output: `None` when the key is absent or its value is not a decimal `i64` (a hint, never an error).
    ///
    /// # Errors
    /// `Sqlite`, `Timeout` when the time budget expires.
    pub fn attachments_done_at(&self, mailbox: u16) -> Result<Option<i64>, StoreError> {
        Ok(self
            .hint(&key(DONE_AT_KEY_PREFIX, mailbox))?
            .and_then(|v| v.parse::<i64>().ok()))
    }

    /// Records `at` (Unix seconds) as the time of the last complete pass over `mailbox`.
    ///
    /// # Errors
    /// `Sqlite`.
    pub fn set_attachments_done_at(&mut self, mailbox: u16, at: i64) -> Result<(), StoreError> {
        self.set_meta(&key(DONE_AT_KEY_PREFIX, mailbox), &at.to_string())
    }

    /// Counts the rows of `mailbox`, those with `ATTACH_SCANNED` and those with `HAS_ATTACHMENT`, in one pass
    /// over `messages` (what `whosmailing attachments status` shows without loading the model).
    ///
    /// Runs under the time budget (F6).
    ///
    /// # Errors
    /// `Corrupt` (a count out of range), `Sqlite`, `Timeout` when the time budget expires.
    pub fn attachment_row_counts(&self, mailbox: u16) -> Result<AttachRowCounts, StoreError> {
        let (_armed, _) = self.read_guard("the attachment row counts")?;
        let (rows, scanned, with): (i64, Option<i64>, Option<i64>) = self
            .conn
            .prepare_cached(
                "SELECT count(*), sum(flags & ?2 != 0), sum(flags & ?3 != 0) \
                 FROM messages WHERE mailbox_id = ?1",
            )
            .map_err(StoreError::from)
            .and_then(|mut st| {
                st.query_row(
                    (
                        mailbox,
                        i64::from(Flags::ATTACH_SCANNED),
                        i64::from(Flags::HAS_ATTACHMENT),
                    ),
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(harden::map_hostile)
            })?;
        let to_u64 = |what: &str, n: i64| {
            u64::try_from(n)
                .map_err(|_| StoreError::Corrupt(format!("messages: {what} count {n} is negative")))
        };
        Ok(AttachRowCounts {
            rows: to_u64("row", rows)?,
            scanned: to_u64("scanned", scanned.unwrap_or(0))?,
            with_attachments: to_u64("attachment", with.unwrap_or(0))?,
        })
    }

    /// Live rows of `mailbox` without `ATTACH_SCANNED` (rows without `SPAM`, `TRASH` or `TOMBSTONE`), the
    /// count that decides whether a pass may record itself as complete.
    ///
    /// Runs under the time budget (F6).
    ///
    /// # Errors
    /// `Corrupt` (a negative count), `Sqlite`, `Timeout` when the time budget expires.
    pub fn unscanned_live_rows(&self, mailbox: u16) -> Result<u64, StoreError> {
        let (_armed, _) = self.read_guard("the unscanned live row count")?;
        let n: i64 = self
            .conn
            .prepare_cached(
                "SELECT count(*) FROM messages WHERE mailbox_id = ?1 AND flags & ?2 = 0",
            )
            .map_err(StoreError::from)
            .and_then(|mut st| {
                st.query_row(
                    (mailbox, i64::from(Flags::ATTACH_SCANNED | Flags::EXCLUDED)),
                    |r| r.get(0),
                )
                .map_err(harden::map_hostile)
            })?;
        u64::try_from(n)
            .map_err(|_| StoreError::Corrupt("messages: negative unscanned count".into()))
    }

    /// Reads a `meta` text under the time budget. A value that is not text (a forged integer, blob or NULL)
    /// reads as absent: these keys are hints.
    fn hint(&self, key: &str) -> Result<Option<String>, StoreError> {
        let (_armed, _) = self.read_guard("the attachments hints")?;
        let value: Option<Value> = {
            use rusqlite::OptionalExtension;
            self.conn
                .prepare_cached("SELECT value FROM meta WHERE key = ?1")
                .map_err(StoreError::from)
                .and_then(|mut st| {
                    st.query_row([key], |r| r.get(0))
                        .optional()
                        .map_err(harden::map_hostile)
                })?
        };
        Ok(match value {
            Some(Value::Text(s)) => Some(s),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use whosmailing_model::{AttachKind, AttachSummary, MessageInput, Model, PartyInput};

    use super::*;

    const PARTY: PartyInput<'static> = PartyInput {
        addr: "a@b.com",
        name: "",
        host: "b.com",
        domain: "b.com",
    };

    fn message(src: u16, uid: u32, flags: u16) -> MessageInput<'static> {
        MessageInput {
            src,
            uid,
            gm_msgid: u64::from(uid),
            size: 1_000,
            day: 18_000,
            flags: Flags(flags),
            labels: &[],
            party: Some(PARTY),
        }
    }

    /// A store with two mailboxes of 6 rows each (ids 0 and 1); in each, rows 0 and 1 hold attachments
    /// (`HAS` + `SCANNED`), row 2 is scanned without, rows 3..6 are unscanned. Row 1 of mailbox 0 is also seen.
    fn fixture() -> (Store, Model) {
        let mut store = Store::open_in_memory().unwrap();
        let account = store.ensure_account("a@gmail.com").unwrap();
        let mut model = Model::new();
        for name in ["[Gmail]/All Mail", "Other"] {
            let id = store.ensure_mailbox(account, name, 1).unwrap();
            let msgs: Vec<_> = (0..6u32)
                .map(|i| message(id, 100 + i, if i == 1 { Flags::SEEN } else { 0 }))
                .collect();
            model.append(&msgs);
        }
        let mut pdf = AttachSummary::default();
        pdf.add(AttachKind::Pdf, 10);
        for base in [0u32, 6] {
            model.set_attachments(base, pdf).unwrap();
            model.set_attachments(base + 1, pdf).unwrap();
            model
                .set_attachments(base + 2, AttachSummary::default())
                .unwrap();
        }
        store.save_model(&model).unwrap();
        (store, model)
    }

    fn stored_flags(store: &Store, mailbox: u16) -> Vec<u16> {
        let mut st = store
            .conn
            .prepare("SELECT flags FROM messages WHERE mailbox_id = ?1 ORDER BY uid")
            .unwrap();
        st.query_map([mailbox], |r| r.get::<_, u16>(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn attachment_rows(store: &Store, mailbox: u16) -> i64 {
        store
            .conn
            .query_row(
                "SELECT count(*) FROM attachments WHERE mailbox_id = ?1",
                [mailbox],
                |r| r.get(0),
            )
            .unwrap()
    }

    #[test]
    fn counts_read_the_flags() {
        let (store, _) = fixture();
        let c = store.attachment_row_counts(0).unwrap();
        assert_eq!(
            c,
            AttachRowCounts {
                rows: 6,
                scanned: 3,
                with_attachments: 2
            }
        );
        let empty = store.attachment_row_counts(9).unwrap();
        assert_eq!(
            empty,
            AttachRowCounts::default(),
            "an unknown mailbox has no rows"
        );
    }

    #[test]
    fn a_reset_bumps_the_rev_of_its_mailbox_only_and_a_failed_one_does_not() {
        let (mut store, _) = fixture();
        let (r0, r1) = (
            store.attachments_rev(0).unwrap(),
            store.attachments_rev(1).unwrap(),
        );
        store.reset_attachments(0).unwrap();
        assert_eq!(store.attachments_rev(0).unwrap(), r0 + 1);
        assert_eq!(store.attachments_rev(1).unwrap(), r1);
        // Even a reset that changes no row moves it: the caller cannot know in advance.
        store.reset_attachments(0).unwrap();
        assert_eq!(store.attachments_rev(0).unwrap(), r0 + 2);
        assert!(store.reset_attachments(77).is_err());
        assert_eq!(
            store.attachments_rev(77).unwrap(),
            0,
            "no key for a refusal"
        );
    }

    #[test]
    fn a_hostile_rev_reads_as_zero_in_a_reset_and_the_bump_saturates() {
        let (mut store, _) = fixture();
        let key = "attachments.rev.0";
        let forge = |store: &Store, sql: &str| {
            store.conn.execute(sql, [key]).unwrap();
        };
        // S6-5: a BLOB, a non-decimal text and an out-of-range text all read as 0.
        for sql in [
            "UPDATE meta SET value = x'00ff' WHERE key = ?1",
            "UPDATE meta SET value = 'x' WHERE key = ?1",
            "UPDATE meta SET value = '99999999999999999999999' WHERE key = ?1",
        ] {
            store.set_meta(key, "7").unwrap();
            forge(&store, sql);
            store.reset_attachments(0).unwrap();
            assert_eq!(store.attachments_rev(0).unwrap(), 1, "{sql}");
        }
        // The largest value saturates instead of wrapping.
        store.set_meta(key, &u64::MAX.to_string()).unwrap();
        store.reset_attachments(0).unwrap();
        assert_eq!(store.attachments_rev(0).unwrap(), u64::MAX);
    }

    #[test]
    fn unscanned_live_rows_ignore_scanned_and_excluded_rows() {
        let (mut store, _) = fixture();
        let before = store.unscanned_live_rows(0).unwrap();
        let counts = store.attachment_row_counts(0).unwrap();
        assert!(before <= counts.rows - counts.scanned);
        store.reset_attachments(0).unwrap();
        let after = store.unscanned_live_rows(0).unwrap();
        assert!(after >= before);
        assert_eq!(store.unscanned_live_rows(9).unwrap(), 0);
    }

    #[test]
    fn reset_clears_exactly_the_two_bits_of_one_mailbox() {
        let (mut store, _) = fixture();
        let other_before = stored_flags(&store, 1);
        let changed = store.reset_attachments(0).unwrap();
        assert_eq!(changed, 3, "rows 0, 1 and 2 had a bit");
        assert_eq!(stored_flags(&store, 0), [0, Flags::SEEN, 0, 0, 0, 0]);
        assert_eq!(attachment_rows(&store, 0), 0);
        assert_eq!(
            stored_flags(&store, 1),
            other_before,
            "the other mailbox is untouched"
        );
        assert_eq!(attachment_rows(&store, 1), 2);
        // Idempotent: nothing left to change.
        assert_eq!(store.reset_attachments(0).unwrap(), 0);
        let c = store.attachment_row_counts(0).unwrap();
        assert_eq!((c.rows, c.scanned, c.with_attachments), (6, 0, 0));
    }

    #[test]
    fn reset_matches_the_model_reset_after_a_reload() {
        let (mut store, mut model) = fixture();
        store.reset_attachments(0).unwrap();
        store.reset_attachments(1).unwrap();
        model.reset_attachments();
        let reloaded = store.load_model().unwrap();
        assert_eq!(reloaded.len(), model.len());
        assert_eq!(reloaded.columns().flags(), model.columns().flags());
        assert!(reloaded.attachment_table().is_empty());
    }

    /// S6-7: the loader keeps the database's `ATTACH_SCANNED` bit. A row with `HAS_ATTACHMENT` and an
    /// `attachments` entry but no `ATTACH_SCANNED` (a damaged or edited file) stays unscanned in the model, so
    /// the model and the database agree and the next pass reads it again.
    #[test]
    fn the_loader_keeps_an_unset_scanned_bit() {
        let (store, _) = fixture();
        let before = store.load_model().unwrap();
        let scanned: Vec<bool> = before
            .columns()
            .flags()
            .iter()
            .map(|&f| f & Flags::ATTACH_SCANNED != 0)
            .collect();
        assert!(scanned.iter().any(|&s| s));
        store
            .conn
            .execute(
                "UPDATE messages SET flags = flags & ?1 WHERE flags & ?2 != 0",
                (
                    i64::from(!Flags::ATTACH_SCANNED),
                    i64::from(Flags::HAS_ATTACHMENT),
                ),
            )
            .unwrap();
        let loaded = store.load_model().unwrap();
        for &f in loaded.columns().flags() {
            if f & Flags::HAS_ATTACHMENT != 0 {
                assert_eq!(f & Flags::ATTACH_SCANNED, 0, "the stored bit is kept");
            }
        }
        let in_database: i64 = store
            .conn
            .query_row(
                "SELECT count(*) FROM messages WHERE flags & ?1 = 0",
                [i64::from(Flags::ATTACH_SCANNED)],
                |r| r.get(0),
            )
            .unwrap();
        let in_model = loaded
            .columns()
            .flags()
            .iter()
            .filter(|&&f| f & Flags::ATTACH_SCANNED == 0)
            .count();
        assert_eq!(
            in_model as i64, in_database,
            "the model agrees with the database"
        );
    }

    #[test]
    fn reset_of_an_unknown_mailbox_is_not_found_and_writes_nothing() {
        let (mut store, _) = fixture();
        let before = (stored_flags(&store, 0), attachment_rows(&store, 0));
        assert!(matches!(
            store.reset_attachments(77),
            Err(StoreError::NotFound(_))
        ));
        assert_eq!(
            (stored_flags(&store, 0), attachment_rows(&store, 0)),
            before
        );
    }

    #[test]
    fn a_reset_database_still_opens_and_is_not_corrupt() {
        // The schema check of `Store::open` compares objects: the reset is DML only and must not alter any.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reset.db");
        let mut model = Model::new();
        {
            let mut store = Store::open(&path).unwrap();
            let account = store.ensure_account("a@gmail.com").unwrap();
            let id = store
                .ensure_mailbox(account, "[Gmail]/All Mail", 1)
                .unwrap();
            let msgs: Vec<_> = (0..4u32).map(|i| message(id, 10 + i, 0)).collect();
            model.append(&msgs);
            let mut pdf = AttachSummary::default();
            pdf.add(AttachKind::Pdf, 3);
            model.set_attachments(0, pdf).unwrap();
            store.save_model(&model).unwrap();
            assert_eq!(store.reset_attachments(id).unwrap(), 1);
            store.bump_attachments_rev(id).unwrap();
            store.set_attachments_done_at(id, 5).unwrap();
        }
        let store = Store::open(&path).unwrap();
        let c = store.attachment_row_counts(0).unwrap();
        assert_eq!((c.rows, c.scanned, c.with_attachments), (4, 0, 0));
        assert_eq!(store.attachments_rev(0).unwrap(), 2, "reset, then bump");
        assert_eq!(store.attachments_done_at(0).unwrap(), Some(5));
    }

    #[test]
    fn rev_round_trips_and_bumps() {
        let (mut store, _) = fixture();
        assert_eq!(store.attachments_rev(0).unwrap(), 0);
        store.bump_attachments_rev(0).unwrap();
        store.bump_attachments_rev(0).unwrap();
        assert_eq!(store.attachments_rev(0).unwrap(), 2);
        assert_eq!(store.attachments_rev(1).unwrap(), 0, "one key per mailbox");
        assert_eq!(
            store.meta("attachments.rev.0").unwrap().as_deref(),
            Some("2"),
            "the documented key"
        );
    }

    #[test]
    fn done_at_round_trips_per_mailbox() {
        let (mut store, _) = fixture();
        assert_eq!(store.attachments_done_at(0).unwrap(), None);
        store.set_attachments_done_at(0, 1_797_200_000).unwrap();
        store.set_attachments_done_at(1, -5).unwrap();
        assert_eq!(store.attachments_done_at(0).unwrap(), Some(1_797_200_000));
        assert_eq!(store.attachments_done_at(1).unwrap(), Some(-5));
        store.set_attachments_done_at(0, 1_800_000_000).unwrap();
        assert_eq!(store.attachments_done_at(0).unwrap(), Some(1_800_000_000));
        assert_eq!(
            store.meta("attachments.done_at.0").unwrap().as_deref(),
            Some("1800000000")
        );
    }

    #[test]
    fn hostile_hint_values_read_as_absent() {
        let (mut store, _) = fixture();
        for text in [
            "",
            "abc",
            "-1",
            "1.5",
            " 7",
            "99999999999999999999999",
            "\u{0}",
            "٣",
        ] {
            store.set_meta("attachments.rev.0", text).unwrap();
            store.set_meta("attachments.done_at.0", text).unwrap();
            let rev = store.attachments_rev(0).unwrap();
            assert_eq!(rev, text.parse::<u64>().unwrap_or(0), "{text:?}");
            let done = store.attachments_done_at(0).unwrap();
            assert_eq!(done, text.parse::<i64>().ok(), "{text:?}");
        }
        // A value stored with another SQLite type (forged through DML) is absent, not an error. (An integer
        // would become text through the column affinity, so a blob is the real case.)
        store
            .conn
            .execute(
                "UPDATE meta SET value = x'0102' WHERE key = 'attachments.rev.0'",
                [],
            )
            .unwrap();
        store
            .conn
            .execute(
                "UPDATE meta SET value = x'ff00' WHERE key = 'attachments.done_at.0'",
                [],
            )
            .unwrap();
        assert_eq!(store.attachments_rev(0).unwrap(), 0);
        assert_eq!(store.attachments_done_at(0).unwrap(), None);
        // And a bump over a hostile value starts again from one.
        store.set_meta("attachments.rev.0", "oops").unwrap();
        store.bump_attachments_rev(0).unwrap();
        assert_eq!(store.attachments_rev(0).unwrap(), 1);
        // A saturated value stays saturated.
        store
            .set_meta("attachments.rev.0", &u64::MAX.to_string())
            .unwrap();
        store.bump_attachments_rev(0).unwrap();
        assert_eq!(store.attachments_rev(0).unwrap(), u64::MAX);
    }

    #[test]
    fn a_window_commits_flags_and_rows_together() {
        // The pass's commit unit: `persist_updates` of scanned rows writes flags and attachment rows in one go.
        let (mut store, mut model) = fixture();
        store.reset_attachments(0).unwrap();
        model.reset_attachments();
        let mut img = AttachSummary::default();
        img.add(AttachKind::Image, 7);
        model.try_set_attachments(3, img).unwrap();
        model
            .try_set_attachments(4, AttachSummary::default())
            .unwrap();
        store.persist_updates(&model, &[3, 4]).unwrap();
        let c = store.attachment_row_counts(0).unwrap();
        assert_eq!((c.scanned, c.with_attachments), (2, 1));
        assert_eq!(attachment_rows(&store, 0), 1);
        let reloaded = store.load_model().unwrap();
        assert_eq!(reloaded.attachments(3), Some(&img));
        assert!(reloaded.attachments(4).is_none());
    }
}
