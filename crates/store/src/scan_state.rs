//! Accounts, mailboxes and scan chunks (resume state).

use rusqlite::{OptionalExtension, TransactionBehavior};

use crate::{Store, StoreError, db, harden};

/// Most accounts a database may hold (step 3, spec 03 section 7). `ensure_account` refuses the next one and
/// `list_accounts` treats a file with more as damaged.
pub const MAX_ACCOUNTS: usize = 64;

/// One row of `accounts` (identity only: the quota columns are read elsewhere).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountRow {
    /// `accounts.id`.
    pub id: u32,
    /// `accounts.email`, as stored (lowercase for accounts written by the engine).
    pub email: String,
    /// Unix seconds of the creation.
    pub created_at: i64,
}

/// Synchronisation state of one mailbox (`mailboxes` row minus its identity).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MailboxState {
    /// IMAP `UIDVALIDITY`.
    pub uidvalidity: u32,
    /// IMAP `UIDNEXT` at the last scan/sync.
    pub uidnext: Option<u32>,
    /// CONDSTORE `HIGHESTMODSEQ` at the last sync.
    pub highest_modseq: Option<u64>,
    /// Highest UID persisted.
    pub max_uid: u32,
    /// IMAP `EXISTS` at the last scan/sync.
    pub exists_count: Option<u32>,
    /// Unix seconds of the last complete scan.
    pub last_full_scan_at: Option<i64>,
    /// Unix seconds of the last sync.
    pub last_sync_at: Option<i64>,
    /// RFC 6154 special-use attribute (`\All`, `\Sent`, ...).
    pub special_use: Option<String>,
}

fn out_of_range(what: &str, n: i64) -> StoreError {
    StoreError::Corrupt(format!("{what}: value {n} out of range"))
}

fn to_u32(what: &str, n: i64) -> Result<u32, StoreError> {
    u32::try_from(n).map_err(|_| out_of_range(what, n))
}

fn opt_u32(what: &str, n: Option<i64>) -> Result<Option<u32>, StoreError> {
    n.map(|n| to_u32(what, n)).transpose()
}

/// The columns of a `mailboxes` row that make a [`MailboxState`], as SQLite returns them.
type RawState = (
    i64,
    Option<i64>,
    Option<i64>,
    i64,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<String>,
);

/// Reads the eight state columns of `r` starting at column `first`.
fn raw_state(r: &rusqlite::Row<'_>, first: usize) -> rusqlite::Result<RawState> {
    Ok((
        r.get(first)?,
        r.get(first + 1)?,
        r.get(first + 2)?,
        r.get(first + 3)?,
        r.get(first + 4)?,
        r.get(first + 5)?,
        r.get(first + 6)?,
        r.get(first + 7)?,
    ))
}

/// Validates the ranges of a raw state row.
fn state_from_raw(raw: RawState) -> Result<MailboxState, StoreError> {
    let (uv, next, modseq, max_uid, exists, full, sync, special) = raw;
    Ok(MailboxState {
        uidvalidity: to_u32("mailboxes.uidvalidity", uv)?,
        uidnext: opt_u32("mailboxes.uidnext", next)?,
        highest_modseq: modseq.map(|m| m as u64), // u64 bit-cast
        max_uid: to_u32("mailboxes.max_uid", max_uid)?,
        exists_count: opt_u32("mailboxes.exists_count", exists)?,
        last_full_scan_at: full,
        last_sync_at: sync,
        special_use: special,
    })
}

impl Store {
    /// Returns the id of account `email`, creating it if needed.
    ///
    /// # Errors
    /// `InvalidInput` (`email` longer than the SQLite length limit, 1 MiB less
    /// 8 KiB; a new account when [`MAX_ACCOUNTS`] already exist); `Sqlite`; `Corrupt` when the id does
    /// not fit `u32`.
    pub fn ensure_account(&mut self, email: &str) -> Result<u32, StoreError> {
        harden::check_free_text("account email", email)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let known: Option<i64> = tx
            .prepare_cached("SELECT id FROM accounts WHERE email = ?1")?
            .query_row([email], |r| r.get(0))
            .optional()?;
        let id = match known {
            Some(id) => id,
            None => {
                let count: i64 = tx.query_row("SELECT count(*) FROM accounts", [], |r| r.get(0))?;
                if usize::try_from(count).is_ok_and(|n| n >= MAX_ACCOUNTS) {
                    return Err(StoreError::InvalidInput(format!(
                        "the database already holds {MAX_ACCOUNTS} accounts"
                    )));
                }
                tx.prepare_cached("INSERT INTO accounts (email, created_at) VALUES (?1, ?2)")?
                    .execute((email, db::now_secs()))?;
                tx.last_insert_rowid()
            }
        };
        tx.commit()?;
        to_u32("accounts.id", id)
    }

    /// Every account, ordered by id.
    ///
    /// Runs under the time budget (F6). Ids must be strictly increasing (a repeat means a damaged b-tree
    /// replaying cells) and there are at most [`MAX_ACCOUNTS`] rows.
    ///
    /// # Errors
    /// `Corrupt` (out-of-range id, repeated or out-of-order id, more than [`MAX_ACCOUNTS`] rows), `Io`
    /// (`OutOfMemory`), `Sqlite`, `Timeout` when the time budget expires.
    pub fn list_accounts(&self) -> Result<Vec<AccountRow>, StoreError> {
        let (_armed, _) = self.read_guard("the account list")?;
        self.list_accounts_inner().map_err(harden::hostile)
    }

    fn list_accounts_inner(&self) -> Result<Vec<AccountRow>, StoreError> {
        let mut st = self
            .conn
            .prepare_cached("SELECT id, email, created_at FROM accounts ORDER BY id")?;
        let mut rows = st.query([])?;
        let mut out: Vec<AccountRow> = Vec::new();
        while let Some(r) = rows.next()? {
            let id = to_u32("accounts.id", r.get(0)?)?;
            if out.last().is_some_and(|prev| id <= prev.id) {
                return Err(StoreError::Corrupt(format!(
                    "accounts: id {id} is repeated or out of order (damaged b-tree)"
                )));
            }
            let row = AccountRow {
                id,
                email: r.get(1)?,
                created_at: r.get(2)?,
            };
            harden::push_bounded(&mut out, row, MAX_ACCOUNTS as u64, "accounts")?;
        }
        Ok(out)
    }

    /// The id of the account with address `email`, if any (exact match, case-sensitive).
    ///
    /// Runs under the time budget (F6).
    ///
    /// # Errors
    /// `Corrupt` (out-of-range id), `Sqlite`, `Timeout` when the time budget expires.
    pub fn account_by_email(&self, email: &str) -> Result<Option<u32>, StoreError> {
        let (_armed, _) = self.read_guard("the account lookup")?;
        let id: Option<i64> = self
            .conn
            .prepare_cached("SELECT id FROM accounts WHERE email = ?1")
            .and_then(|mut st| st.query_row([email], |r| r.get(0)).optional())
            .map_err(harden::map_hostile)?;
        id.map(|id| to_u32("accounts.id", id))
            .transpose()
            .map_err(harden::hostile)
    }

    /// The address of account `id`.
    ///
    /// Runs under the time budget (F6).
    ///
    /// # Errors
    /// `NotFound` (unknown account), `Corrupt` (unreadable value), `Sqlite`, `Timeout` when the time budget
    /// expires.
    pub fn account_email(&self, id: u32) -> Result<String, StoreError> {
        let (_armed, _) = self.read_guard("the account lookup")?;
        let email: Option<String> = self
            .conn
            .prepare_cached("SELECT email FROM accounts WHERE id = ?1")
            .and_then(|mut st| st.query_row([id], |r| r.get(0)).optional())
            .map_err(harden::map_hostile)?;
        email.ok_or_else(|| StoreError::NotFound(format!("account {id}")))
    }

    /// Returns the id (`src`) of mailbox `name` of `account_id`, creating it with
    /// `uidvalidity` if needed. New ids are allocated from 0 upward, so the first
    /// mailbox of a fresh database is `0` (the demo `src`). An existing mailbox
    /// keeps its stored `uidvalidity`: compare with [`Store::mailbox_state`] and
    /// call [`Store::reset_mailbox`] when it changed.
    ///
    /// # Errors
    /// `NotFound` (unknown account), `InvalidInput` (65,536 mailboxes already
    /// exist; `name` longer than the SQLite length limit, 1 MiB less 8 KiB),
    /// `Sqlite`.
    pub fn ensure_mailbox(
        &mut self,
        account_id: u32,
        name: &str,
        uidvalidity: u32,
    ) -> Result<u16, StoreError> {
        harden::check_free_text("mailbox name", name)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: Option<i64> = tx
            .prepare_cached("SELECT id FROM mailboxes WHERE account_id = ?1 AND name = ?2")?
            .query_row((account_id, name), |r| r.get(0))
            .optional()?;
        let id = match existing {
            Some(id) => id,
            None => {
                let known: Option<i64> = tx
                    .prepare_cached("SELECT id FROM accounts WHERE id = ?1")?
                    .query_row([account_id], |r| r.get(0))
                    .optional()?;
                if known.is_none() {
                    return Err(StoreError::NotFound(format!("account {account_id}")));
                }
                let next: i64 =
                    tx.query_row("SELECT coalesce(max(id) + 1, 0) FROM mailboxes", [], |r| {
                        r.get(0)
                    })?;
                if next > i64::from(u16::MAX) {
                    return Err(StoreError::InvalidInput(
                        "no free mailbox id (65,536 mailboxes)".into(),
                    ));
                }
                tx.prepare_cached(
                    "INSERT INTO mailboxes (id, account_id, name, uidvalidity) \
                     VALUES (?1, ?2, ?3, ?4)",
                )?
                .execute((next, account_id, name, uidvalidity))?;
                next
            }
        };
        tx.commit()?;
        u16::try_from(id).map_err(|_| out_of_range("mailboxes.id", id))
    }

    /// Reads the sync state of `mailbox`.
    ///
    /// Runs under the time budget (F6).
    ///
    /// # Errors
    /// `NotFound` (unknown mailbox), `Corrupt` (out-of-range value), `Sqlite`,
    /// `Timeout` when the time budget expires.
    pub fn mailbox_state(&self, mailbox: u16) -> Result<MailboxState, StoreError> {
        let (_armed, _) = self.read_guard("the mailbox state")?;
        self.mailbox_state_inner(mailbox).map_err(harden::hostile)
    }

    fn mailbox_state_inner(&self, mailbox: u16) -> Result<MailboxState, StoreError> {
        let raw: Option<RawState> = self
            .conn
            .prepare_cached(
                "SELECT uidvalidity, uidnext, highest_modseq, max_uid, exists_count, \
                    last_full_scan_at, last_sync_at, special_use FROM mailboxes WHERE id = ?1",
            )?
            .query_row([mailbox], |r| raw_state(r, 0))
            .optional()?;
        let Some(raw) = raw else {
            return Err(StoreError::NotFound(format!("mailbox {mailbox}")));
        };
        state_from_raw(raw)
    }

    /// Overwrites the sync state of `mailbox`.
    ///
    /// # Errors
    /// `NotFound` (unknown mailbox), `InvalidInput` (`special_use` longer than 4,096 bytes), `Sqlite`.
    pub fn set_mailbox_state(&mut self, mailbox: u16, st: &MailboxState) -> Result<(), StoreError> {
        if let Some(special) = st.special_use.as_deref() {
            harden::check_max_len(
                "special-use attribute",
                special,
                harden::MAX_SPECIAL_USE_BYTES,
            )?;
        }
        let n = self
            .conn
            .prepare_cached(
                "UPDATE mailboxes SET uidvalidity = ?1, uidnext = ?2, highest_modseq = ?3, \
                 max_uid = ?4, exists_count = ?5, last_full_scan_at = ?6, last_sync_at = ?7, \
                 special_use = ?8 WHERE id = ?9",
            )?
            .execute((
                st.uidvalidity,
                st.uidnext,
                st.highest_modseq.map(|m| m as i64),
                st.max_uid,
                st.exists_count,
                st.last_full_scan_at,
                st.last_sync_at,
                st.special_use.as_deref(),
                mailbox,
            ))?;
        if n == 0 {
            return Err(StoreError::NotFound(format!("mailbox {mailbox}")));
        }
        Ok(())
    }

    /// Plans scan chunks `(uid_lo, uid_hi)` (inclusive) for `mailbox` as pending.
    /// Already-planned chunks (same `uid_lo`) are kept as they are, so planning
    /// again after a restart is harmless.
    ///
    /// # Errors
    /// `InvalidInput` when `uid_lo > uid_hi`, or when chunks planned under another
    /// `uidvalidity` exist (call [`Store::reset_mailbox`] first); `Sqlite`.
    pub fn plan_chunks(
        &mut self,
        mailbox: u16,
        uidvalidity: u32,
        ranges: &[(u32, u32)],
    ) -> Result<(), StoreError> {
        if let Some(&(lo, hi)) = ranges.iter().find(|(lo, hi)| lo > hi) {
            return Err(StoreError::InvalidInput(format!(
                "chunk {lo}..={hi} is reversed"
            )));
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let stale: Option<i64> = tx
            .prepare_cached(
                "SELECT uidvalidity FROM scan_chunks WHERE mailbox_id = ?1 AND uidvalidity <> ?2 \
                 LIMIT 1",
            )?
            .query_row((mailbox, uidvalidity), |r| r.get(0))
            .optional()?;
        if let Some(old) = stale {
            return Err(StoreError::InvalidInput(format!(
                "mailbox {mailbox} has chunks planned under uidvalidity {old}; reset it first"
            )));
        }
        {
            let now = db::now_secs();
            let mut st = tx.prepare_cached(
                "INSERT INTO scan_chunks (mailbox_id, uidvalidity, uid_lo, uid_hi, state, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, 0, ?5) ON CONFLICT (mailbox_id, uid_lo) DO NOTHING",
            )?;
            for &(lo, hi) in ranges {
                st.execute((mailbox, uidvalidity, lo, hi, now))?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Pending chunks of `mailbox` as `(uid_lo, uid_hi)`, ordered by `uid_lo`.
    ///
    /// Runs under the time budget (F6). `uid_lo` must be strictly increasing (a
    /// repeat means a damaged b-tree replaying cells) and there are at most
    /// `database bytes / 10` rows.
    ///
    /// # Errors
    /// `Corrupt` (out-of-range UID, a window that is not `1 <= uid_lo <= uid_hi` and at most
    /// [`MAX_CHUNK_UIDS`] wide, repeated or out-of-order `uid_lo`, more rows
    /// than the file can hold), `Io` (`OutOfMemory`), `Sqlite`, `Timeout` when the
    /// time budget expires.
    pub fn pending_chunks(&self, mailbox: u16) -> Result<Vec<(u32, u32)>, StoreError> {
        let (_armed, bytes) = self.read_guard("the pending scan chunks")?;
        self.pending_chunks_inner(mailbox, harden::max_rows(bytes))
            .map_err(harden::hostile)
    }

    fn pending_chunks_inner(
        &self,
        mailbox: u16,
        max_rows: u64,
    ) -> Result<Vec<(u32, u32)>, StoreError> {
        let mut st = self.conn.prepare_cached(
            "SELECT uid_lo, uid_hi FROM scan_chunks WHERE mailbox_id = ?1 AND state = 0 \
                ORDER BY uid_lo",
        )?;
        let mut rows = st.query([mailbox])?;
        let mut out: Vec<(u32, u32)> = Vec::new();
        while let Some(r) = rows.next()? {
            let lo = to_u32("scan_chunks.uid_lo", r.get(0)?)?;
            let hi = to_u32("scan_chunks.uid_hi", r.get(1)?)?;
            if out.last().is_some_and(|&(prev, _)| lo <= prev) {
                return Err(StoreError::Corrupt(format!(
                    "scan_chunks: uid_lo {lo} of mailbox {mailbox} is repeated or out of order (damaged b-tree)"
                )));
            }
            check_chunk(mailbox, lo, hi)?;
            harden::push_bounded(&mut out, (lo, hi), max_rows, "scan_chunks")?;
        }
        Ok(out)
    }

    /// Forgets everything persisted for `mailbox` after a `UIDVALIDITY` change:
    /// its messages, attachment summaries and scan chunks are deleted and its
    /// sync state is cleared (`max_uid = 0`, other fields `NULL`; `uidvalidity`
    /// and `special_use` are kept — set the new value with
    /// [`Store::set_mailbox_state`]). Dictionaries and trash move history are kept.
    /// The caller must also drop these rows from its in-memory model.
    ///
    /// # Errors
    /// `NotFound` (unknown mailbox), `Sqlite`.
    pub fn reset_mailbox(&mut self, mailbox: u16) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let n = tx
            .prepare_cached(
                "UPDATE mailboxes SET uidnext = NULL, highest_modseq = NULL, max_uid = 0, \
                 exists_count = NULL, last_full_scan_at = NULL, last_sync_at = NULL WHERE id = ?1",
            )?
            .execute([mailbox])?;
        if n == 0 {
            return Err(StoreError::NotFound(format!("mailbox {mailbox}")));
        }
        tx.prepare_cached("DELETE FROM messages WHERE mailbox_id = ?1")?
            .execute([mailbox])?;
        tx.prepare_cached("DELETE FROM attachments WHERE mailbox_id = ?1")?
            .execute([mailbox])?;
        tx.prepare_cached("DELETE FROM scan_chunks WHERE mailbox_id = ?1")?
            .execute([mailbox])?;
        tx.commit()?;
        Ok(())
    }
}

/// One row of `mailboxes` with its identity (step 4, spec 04 section 7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailboxRow {
    /// `mailboxes.id`.
    pub id: u16,
    /// `mailboxes.account_id`.
    pub account_id: u32,
    /// `mailboxes.name` (the scanned mailbox is the constant `[Gmail]/All Mail`, spec 04 D13).
    pub name: String,
    /// The synchronisation state of the mailbox.
    pub state: MailboxState,
}

/// What the `scan_chunks` rows of one mailbox say about a scan (step 4, spec 04 section 7).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChunkSummary {
    /// Chunks in state `0` (planned, not fetched).
    pub pending: u32,
    /// Chunks in state `1` (fetched and persisted).
    pub done: u32,
    /// Chunks in state `2` (failed, retried on the next run; a convention, no schema change).
    pub failed: u32,
    /// Messages persisted by the done chunks.
    pub rows_done: u64,
    /// Bytes downloaded for the done chunks.
    pub bytes_done: u64,
    /// The highest `uid_hi` of any chunk, whatever its state; `None` when nothing is planned.
    pub max_uid_hi: Option<u32>,
}

/// The value of `scan_chunks.state` for a chunk that is planned and not fetched.
const CHUNK_PENDING: i64 = 0;
/// The value of `scan_chunks.state` for a chunk that is fetched and persisted.
const CHUNK_DONE: i64 = 1;
/// The value of `scan_chunks.state` for a chunk that failed (a convention, spec 04 A4: no `CHECK`, no migration).
const CHUNK_FAILED: i64 = 2;
/// Most mailboxes a database can hold (`mailboxes.id` is a `u16`).
const MAX_MAILBOXES: u64 = 65_536;

/// Widest UID window one chunk may span (the IMAP layer refuses wider `UID FETCH` ranges; the engine's windows are
/// at most 10,000). A stored chunk wider than this, reversed or starting at UID 0 is damage, not a plan.
pub const MAX_CHUNK_UIDS: u32 = 100_000;

/// Refuses a stored chunk that is not `1 <= lo <= hi` and at most [`MAX_CHUNK_UIDS`] wide: such a row can only come
/// from a damaged or forged file, and its arithmetic would otherwise reach the planner and the daily budget.
fn check_chunk(mailbox: u16, lo: u32, hi: u32) -> Result<(), StoreError> {
    if lo >= 1 && lo <= hi && hi - lo < MAX_CHUNK_UIDS {
        return Ok(());
    }
    Err(StoreError::Corrupt(format!(
        "scan_chunks: chunk {lo}..={hi} of mailbox {mailbox} is not a window of 1 to {MAX_CHUNK_UIDS} UIDs"
    )))
}

/// Reads a non-negative counter column, `Corrupt` when it is negative.
fn to_u64(what: &str, n: i64) -> Result<u64, StoreError> {
    u64::try_from(n).map_err(|_| out_of_range(what, n))
}

impl Store {
    /// Every mailbox of the database, ids strictly increasing, at most 65,536 rows (spec 04 section 7).
    ///
    /// Runs under the time budget (F6).
    ///
    /// # Errors
    /// `Corrupt` (a value out of range, ids repeated or out of order, more rows than the file can hold), `Io`
    /// (`OutOfMemory`), `Sqlite`, `Timeout` when the time budget expires.
    pub fn list_mailboxes(&self) -> Result<Vec<MailboxRow>, StoreError> {
        let (_armed, bytes) = self.read_guard("the mailbox list")?;
        self.list_mailboxes_inner(harden::max_rows(bytes).min(MAX_MAILBOXES))
            .map_err(harden::hostile)
    }

    fn list_mailboxes_inner(&self, max_rows: u64) -> Result<Vec<MailboxRow>, StoreError> {
        let mut st = self.conn.prepare_cached(
            "SELECT id, account_id, name, uidvalidity, uidnext, highest_modseq, max_uid, exists_count, \
             last_full_scan_at, last_sync_at, special_use FROM mailboxes ORDER BY id",
        )?;
        let mut rows = st.query([])?;
        let mut out: Vec<MailboxRow> = Vec::new();
        while let Some(r) = rows.next()? {
            let id_raw: i64 = r.get(0)?;
            let id = u16::try_from(id_raw).map_err(|_| out_of_range("mailboxes.id", id_raw))?;
            if out.last().is_some_and(|prev| id <= prev.id) {
                return Err(StoreError::Corrupt(format!(
                    "mailboxes: id {id} is repeated or out of order (damaged b-tree)"
                )));
            }
            let row = MailboxRow {
                id,
                account_id: to_u32("mailboxes.account_id", r.get(1)?)?,
                name: r.get(2)?,
                state: state_from_raw(raw_state(r, 3)?)?,
            };
            harden::push_bounded(&mut out, row, max_rows, "mailboxes")?;
        }
        Ok(out)
    }

    /// Counts and bounds of the scan chunks of `mailbox`, read by iterating the rows (no `count(*)`).
    ///
    /// Runs under the time budget (F6). `uid_lo` must be strictly increasing and every `state` must be 0, 1 or 2.
    ///
    /// # Errors
    /// `NotFound` (unknown mailbox), `Corrupt` (a value or a state out of range, a window that is not
    /// `1 <= uid_lo <= uid_hi` and at most [`MAX_CHUNK_UIDS`] wide, repeated or out-of-order `uid_lo`, more rows than the file can hold, a counter that overflows), `Io` (`OutOfMemory`), `Sqlite`,
    /// `Timeout` when the time budget expires.
    pub fn chunk_summary(&self, mailbox: u16) -> Result<ChunkSummary, StoreError> {
        let (_armed, bytes) = self.read_guard("the scan chunk summary")?;
        self.chunk_summary_inner(mailbox, harden::max_rows(bytes))
            .map_err(harden::hostile)
    }

    fn chunk_summary_inner(&self, mailbox: u16, max_rows: u64) -> Result<ChunkSummary, StoreError> {
        let known: Option<i64> = self
            .conn
            .prepare_cached("SELECT id FROM mailboxes WHERE id = ?1")?
            .query_row([mailbox], |r| r.get(0))
            .optional()?;
        if known.is_none() {
            return Err(StoreError::NotFound(format!("mailbox {mailbox}")));
        }
        let mut st = self.conn.prepare_cached(
            "SELECT uid_lo, uid_hi, state, fetched, bytes FROM scan_chunks WHERE mailbox_id = ?1 \
             ORDER BY uid_lo",
        )?;
        let mut rows = st.query([mailbox])?;
        let mut sum = ChunkSummary::default();
        let mut seen: u64 = 0;
        let mut prev_lo: Option<u32> = None;
        let overflow = || StoreError::Corrupt("scan_chunks: a counter overflows".into());
        while let Some(r) = rows.next()? {
            seen += 1;
            if seen > max_rows {
                return Err(StoreError::Corrupt(format!(
                    "scan_chunks: more than {max_rows} rows, which a file of this size cannot hold"
                )));
            }
            let lo = to_u32("scan_chunks.uid_lo", r.get(0)?)?;
            let hi = to_u32("scan_chunks.uid_hi", r.get(1)?)?;
            if prev_lo.is_some_and(|p| lo <= p) {
                return Err(StoreError::Corrupt(format!(
                    "scan_chunks: uid_lo {lo} of mailbox {mailbox} is repeated or out of order (damaged b-tree)"
                )));
            }
            check_chunk(mailbox, lo, hi)?;
            prev_lo = Some(lo);
            sum.max_uid_hi = Some(sum.max_uid_hi.map_or(hi, |m| m.max(hi)));
            let state: i64 = r.get(2)?;
            let fetched = to_u64("scan_chunks.fetched", r.get(3)?)?;
            let chunk_bytes = to_u64("scan_chunks.bytes", r.get(4)?)?;
            match state {
                CHUNK_PENDING => sum.pending = sum.pending.checked_add(1).ok_or_else(overflow)?,
                CHUNK_DONE => {
                    sum.done = sum.done.checked_add(1).ok_or_else(overflow)?;
                    sum.rows_done = sum.rows_done.checked_add(fetched).ok_or_else(overflow)?;
                    sum.bytes_done = sum
                        .bytes_done
                        .checked_add(chunk_bytes)
                        .ok_or_else(overflow)?;
                }
                CHUNK_FAILED => sum.failed = sum.failed.checked_add(1).ok_or_else(overflow)?,
                other => return Err(out_of_range("scan_chunks.state", other)),
            }
        }
        Ok(sum)
    }

    /// Marks the pending chunk that starts at `uid_lo` as failed (state `0` to `2`). Marking a chunk that is
    /// already failed is a no-op, so a retry is harmless.
    ///
    /// # Errors
    /// `NotFound` when no such chunk was planned, `InvalidInput` when the chunk is done (a persisted chunk is
    /// never downgraded), `Corrupt` (unknown state), `Sqlite`.
    pub fn mark_chunk_failed(&mut self, mailbox: u16, uid_lo: u32) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let state: Option<i64> = tx
            .prepare_cached("SELECT state FROM scan_chunks WHERE mailbox_id = ?1 AND uid_lo = ?2")?
            .query_row((mailbox, uid_lo), |r| r.get(0))
            .optional()?;
        match state {
            None => {
                return Err(StoreError::NotFound(format!(
                    "scan chunk (mailbox {mailbox}, uid_lo {uid_lo})"
                )));
            }
            Some(CHUNK_FAILED) => return Ok(()),
            Some(CHUNK_DONE) => {
                return Err(StoreError::InvalidInput(format!(
                    "scan chunk (mailbox {mailbox}, uid_lo {uid_lo}) is done: it is not marked failed"
                )));
            }
            Some(CHUNK_PENDING) => {}
            Some(other) => return Err(out_of_range("scan_chunks.state", other)),
        }
        tx.prepare_cached(
            "UPDATE scan_chunks SET state = ?1, updated_at = ?2 WHERE mailbox_id = ?3 AND uid_lo = ?4",
        )?
        .execute((CHUNK_FAILED, db::now_secs(), mailbox, uid_lo))?;
        tx.commit()?;
        Ok(())
    }

    /// Puts every failed chunk of `mailbox` back to pending (state `2` to `0`) and returns how many.
    ///
    /// # Errors
    /// `NotFound` (unknown mailbox), `Corrupt` (the count does not fit `u32`), `Sqlite`.
    pub fn requeue_failed_chunks(&mut self, mailbox: u16) -> Result<u32, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let known: Option<i64> = tx
            .prepare_cached("SELECT id FROM mailboxes WHERE id = ?1")?
            .query_row([mailbox], |r| r.get(0))
            .optional()?;
        if known.is_none() {
            return Err(StoreError::NotFound(format!("mailbox {mailbox}")));
        }
        let n = tx
            .prepare_cached(
                "UPDATE scan_chunks SET state = ?1, updated_at = ?2 WHERE mailbox_id = ?3 AND state = ?4",
            )?
            .execute((CHUNK_PENDING, db::now_secs(), mailbox, CHUNK_FAILED))?;
        tx.commit()?;
        u32::try_from(n).map_err(|_| StoreError::Corrupt("scan_chunks: counter overflows".into()))
    }
}
