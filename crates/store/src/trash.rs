//! Trash move batches and items (messages queued to be moved to Trash), spec 07 section 7.
//!
//! No schema change: `purgatory_batches` and `purgatory_items` are used as they are. Every read goes through
//! `Store::read_guard` and `harden::hostile` and validates what it reads (state codes, ranges, a `rule_json` of
//! at most 64 KiB, strict key order, the `database bytes / 10` row cap): a forged row is `Corrupt`, an exceeded
//! budget is `Timeout`.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

use crate::trash_move_digest::{DigestBuilder, DigestRecord};
use crate::{BATCH_ROWS, Store, StoreError, db, harden};

/// One message queued in a trash move batch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TrashMoveItem {
    /// Mailbox id (`src`).
    pub mailbox: u16,
    /// IMAP UID.
    pub uid: u32,
    /// `X-GM-MSGID` (stable across folders; 0 if unknown).
    pub gm_msgid: u64,
    /// `RFC822.SIZE` in bytes.
    pub size: u32,
}

/// State of a trash move item (`purgatory_items.state`, spec 07 section 7.1).
///
/// Codes 0 to 3 are the step-1 states; 4 to 6 were added by step 7 without a schema change (the column has no
/// `CHECK`). Any other stored value is `Corrupt` when read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ItemState {
    /// Frozen in the plan, not yet verified or not yet sent.
    Queued = 0,
    /// Observed absent from All Mail after our `MOVE` (`moved_at` set).
    Moved = 1,
    /// Sent, and still present when observed (retried by the next `apply`).
    Failed = 2,
    /// Dropped with a superseded or discarded `Draft`.
    Cancelled = 3,
    /// Journal: in a `MOVE` that may have reached the server.
    Sending = 4,
    /// Verification: the UID is absent from All Mail; skipped (the sync owns the local row).
    Gone = 5,
    /// Verification: starred in Gmail since the last sync; skipped.
    Protected = 6,
}

/// State of a trash move batch (`purgatory_batches.state`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum BatchState {
    /// Built, not yet confirmed.
    Draft = 0,
    /// Confirmed by the user (`confirmed_at` set).
    Confirmed = 1,
    /// Moves in progress.
    Running = 2,
    /// All items processed.
    Done = 3,
    /// Stopped before completion.
    Aborted = 4,
}

impl ItemState {
    /// Every state, in code order.
    pub const ALL: [ItemState; 7] = [
        ItemState::Queued,
        ItemState::Moved,
        ItemState::Failed,
        ItemState::Cancelled,
        ItemState::Sending,
        ItemState::Gone,
        ItemState::Protected,
    ];

    /// Decodes a stored state (`None` when unknown: 7 and above, negative).
    pub fn from_code(code: i64) -> Option<Self> {
        Some(match code {
            0 => Self::Queued,
            1 => Self::Moved,
            2 => Self::Failed,
            3 => Self::Cancelled,
            4 => Self::Sending,
            5 => Self::Gone,
            6 => Self::Protected,
            _ => return None,
        })
    }
}

impl BatchState {
    /// Decodes a stored state (`None` when unknown).
    pub fn from_code(code: i64) -> Option<Self> {
        Some(match code {
            0 => Self::Draft,
            1 => Self::Confirmed,
            2 => Self::Running,
            3 => Self::Done,
            4 => Self::Aborted,
            _ => return None,
        })
    }
}

/// Most messages in one batch (spec 07 D7, enforced by the engine, the store and the guard).
pub const MAX_TRASH_MOVE_ITEMS: u32 = 100_000;
/// Longest `rule_json` the store writes or reads back (64 KiB, spec 07 invariant I38).
pub const MAX_RULE_JSON_BYTES: usize = 64 * 1024;
/// Most batches `list_trash_move_batches` returns.
pub const MAX_LISTED_BATCHES: u32 = 50;
/// Seconds a `Draft` stays usable (24 hours, spec 07 D15).
pub const DRAFT_LIFETIME_SECS: i64 = 24 * 60 * 60;

/// Whether a `Draft` created at `created_at` (Unix seconds) is too old to be used at `now`: strictly more than
/// [`DRAFT_LIFETIME_SECS`] have passed. A clock that went backwards (`now < created_at`) is not expired.
pub fn draft_expired(created_at: i64, now: i64) -> bool {
    now.saturating_sub(created_at) > DRAFT_LIFETIME_SECS
}

/// Count and bytes of the items of one state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StateTotal {
    /// Items in the state.
    pub count: u32,
    /// Sum of their `RFC822.SIZE`.
    pub bytes: u64,
}

/// Per-state totals of one batch (`trash_move_counts`): count and bytes of the items in each [`ItemState`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct TrashMoveCounts {
    /// `Queued` items.
    pub queued: StateTotal,
    /// `Moved` items.
    pub moved: StateTotal,
    /// `Failed` items.
    pub failed: StateTotal,
    /// `Cancelled` items.
    pub cancelled: StateTotal,
    /// `Sending` items.
    pub sending: StateTotal,
    /// `Gone` items.
    pub gone: StateTotal,
    /// `Protected` items.
    pub protected: StateTotal,
}

impl TrashMoveCounts {
    /// The totals of one state.
    pub fn get(&self, state: ItemState) -> StateTotal {
        match state {
            ItemState::Queued => self.queued,
            ItemState::Moved => self.moved,
            ItemState::Failed => self.failed,
            ItemState::Cancelled => self.cancelled,
            ItemState::Sending => self.sending,
            ItemState::Gone => self.gone,
            ItemState::Protected => self.protected,
        }
    }

    fn slot(&mut self, state: ItemState) -> &mut StateTotal {
        match state {
            ItemState::Queued => &mut self.queued,
            ItemState::Moved => &mut self.moved,
            ItemState::Failed => &mut self.failed,
            ItemState::Cancelled => &mut self.cancelled,
            ItemState::Sending => &mut self.sending,
            ItemState::Gone => &mut self.gone,
            ItemState::Protected => &mut self.protected,
        }
    }

    /// Items of the batch in any state except `Cancelled`: the list the digest covers.
    pub fn planned(&self) -> u32 {
        ItemState::ALL
            .iter()
            .filter(|s| **s != ItemState::Cancelled)
            .fold(0u32, |n, s| n.saturating_add(self.get(*s).count))
    }
}

/// One row of the batch list (`list_trash_move_batches`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TrashBatchRow {
    /// `purgatory_batches.id`.
    pub id: i64,
    /// The account that owns the batch.
    pub account_id: u32,
    /// The batch state.
    pub state: BatchState,
    /// Unix seconds of the plan.
    pub created_at: i64,
    /// Unix seconds of the confirmation, `None` for a batch never confirmed.
    pub confirmed_at: Option<i64>,
    /// The stored `rule_json` (at most [`MAX_RULE_JSON_BYTES`]; untrusted text, parsed by the bridge).
    pub rule_json: String,
    /// Count and bytes per item state.
    pub counts: TrashMoveCounts,
}

fn corrupt(what: &str, n: i64) -> StoreError {
    StoreError::Corrupt(format!("{what}: value {n} out of range"))
}

/// The columns of a `purgatory_batches` row, `rule_json` only when it is text of at most the bound (`?2`).
const BATCH_COLUMNS: &str = "id, account_id, state, created_at, confirmed_at, \
     CASE WHEN typeof(rule_json) = 'text' AND length(CAST(rule_json AS BLOB)) <= ?2 THEN rule_json END";

/// A `purgatory_batches` row as SQLite returns it.
type RawBatch = (i64, i64, i64, i64, Option<i64>, Option<String>);

fn raw_batch(r: &rusqlite::Row<'_>) -> rusqlite::Result<RawBatch> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
    ))
}

/// A validated batch row.
struct BatchRecord {
    id: i64,
    account_id: u32,
    state: BatchState,
    created_at: i64,
    confirmed_at: Option<i64>,
    rule_json: String,
}

fn check_batch(raw: RawBatch) -> Result<BatchRecord, StoreError> {
    let (id, account, state, created_at, confirmed_at, rule) = raw;
    let rule_json = rule.ok_or_else(|| {
        StoreError::Corrupt(format!(
            "purgatory_batches.rule_json of batch {id} is not text or is longer than {MAX_RULE_JSON_BYTES} bytes"
        ))
    })?;
    if created_at < 0 {
        return Err(corrupt("purgatory_batches.created_at", created_at));
    }
    if let Some(c) = confirmed_at.filter(|c| *c < 0) {
        return Err(corrupt("purgatory_batches.confirmed_at", c));
    }
    Ok(BatchRecord {
        id,
        account_id: u32::try_from(account)
            .map_err(|_| corrupt("purgatory_batches.account_id", account))?,
        state: BatchState::from_code(state)
            .ok_or_else(|| corrupt("purgatory_batches.state", state))?,
        created_at,
        confirmed_at,
        rule_json,
    })
}

/// The batch `batch`, validated; `NotFound` when it does not exist.
fn read_batch(conn: &Connection, batch: i64) -> Result<BatchRecord, StoreError> {
    let sql = format!("SELECT {BATCH_COLUMNS} FROM purgatory_batches WHERE id = ?1");
    let raw = conn
        .prepare_cached(&sql)?
        .query_row((batch, MAX_RULE_JSON_BYTES as i64), raw_batch)
        .optional()?;
    check_batch(raw.ok_or_else(|| StoreError::NotFound(format!("trash move batch {batch}")))?)
}

/// The state of `batch` read through any connection or transaction (`NotFound`, `Corrupt`).
fn batch_state_on(conn: &Connection, batch: i64) -> Result<BatchState, StoreError> {
    let code: Option<i64> = conn
        .prepare_cached("SELECT state FROM purgatory_batches WHERE id = ?1")?
        .query_row([batch], |r| r.get(0))
        .optional()?;
    let code = code.ok_or_else(|| StoreError::NotFound(format!("trash move batch {batch}")))?;
    BatchState::from_code(code).ok_or_else(|| corrupt("purgatory_batches.state", code))
}

/// `InvalidInput` unless the batch is in one of `allowed`: keeps a `Draft` (never confirmed) or a `Done` batch
/// from being moved by a stray call.
fn require_state(
    conn: &Connection,
    batch: i64,
    what: &str,
    allowed: &[BatchState],
) -> Result<BatchState, StoreError> {
    let state = batch_state_on(conn, batch)?;
    if allowed.contains(&state) {
        Ok(state)
    } else {
        Err(StoreError::InvalidInput(format!(
            "trash move batch {batch} is {state:?}: {what} needs one of {allowed:?}"
        )))
    }
}

/// Validates the items of a plan: 1 to [`MAX_TRASH_MOVE_ITEMS`], every UID at least 1, strictly ascending by
/// `(mailbox, uid)` (so a duplicate is refused, never silently stored once).
fn check_plan_items(items: &[TrashMoveItem]) -> Result<(), StoreError> {
    if items.is_empty() {
        return Err(StoreError::InvalidInput(
            "a trash plan needs at least one item".into(),
        ));
    }
    if items.len() > MAX_TRASH_MOVE_ITEMS as usize {
        return Err(StoreError::InvalidInput(format!(
            "a trash plan holds {} items, above the {MAX_TRASH_MOVE_ITEMS} limit",
            items.len()
        )));
    }
    let mut prev: Option<(u16, u32)> = None;
    for it in items {
        if it.uid == 0 {
            return Err(StoreError::InvalidInput(
                "a trash move item has UID 0".into(),
            ));
        }
        let key = (it.mailbox, it.uid);
        if prev.is_some_and(|p| key <= p) {
            return Err(StoreError::InvalidInput(
                "trash move items must be strictly ascending by (mailbox, uid)".into(),
            ));
        }
        prev = Some(key);
    }
    Ok(())
}

/// Items in a state from which a `Draft` can be cancelled (none of the final states).
const CANCELLABLE: &str = "state IN (0, 2, 4)";

impl Store {
    /// Creates the `Draft` of a plan with its items, in ONE transaction (spec 07 section 7.4, D15): the account's
    /// earlier `Draft`s become `Aborted` and their open items `Cancelled`, then the new batch and its items
    /// (all `Queued`) are inserted. A kill leaves the old `Draft` and nothing new, or the new one complete.
    ///
    /// Inputs: the account, the `rule_json` text (bounded, never parsed here), the items **strictly ascending by
    /// `(mailbox, uid)`**, each UID at least 1, between 1 and [`MAX_TRASH_MOVE_ITEMS`] of them. Output: the batch
    /// id.
    ///
    /// # Errors
    /// `InvalidInput` (no item, too many, UID 0, not strictly ascending, `rule_json` over
    /// [`MAX_RULE_JSON_BYTES`]; nothing is written), `NotFound` (unknown account), `Sqlite`.
    pub fn create_trash_plan(
        &mut self,
        account_id: u32,
        rule_json: &str,
        items: &[TrashMoveItem],
    ) -> Result<i64, StoreError> {
        harden::check_max_len("trash move rule", rule_json, MAX_RULE_JSON_BYTES)?;
        check_plan_items(items)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let known: Option<i64> = tx
            .prepare_cached("SELECT id FROM accounts WHERE id = ?1")?
            .query_row([account_id], |r| r.get(0))
            .optional()?;
        if known.is_none() {
            return Err(StoreError::NotFound(format!("account {account_id}")));
        }
        cancel_drafts(&tx, "account_id = ?1", i64::from(account_id))?;
        tx.prepare_cached(
            "INSERT INTO purgatory_batches (account_id, rule_json, created_at, state) \
             VALUES (?1, ?2, ?3, ?4)",
        )?
        .execute((
            account_id,
            rule_json,
            db::now_secs(),
            BatchState::Draft as u8,
        ))?;
        let batch = tx.last_insert_rowid();
        {
            let mut st = tx.prepare_cached(
                "INSERT INTO purgatory_items (batch_id, mailbox_id, uid, gm_msgid, size, state) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for it in items {
                st.execute((
                    batch,
                    it.mailbox,
                    it.uid,
                    it.gm_msgid as i64, // u64 bit-cast
                    it.size,
                    ItemState::Queued as u8,
                ))?;
            }
        }
        tx.commit()?;
        Ok(batch)
    }

    /// Sets the state of `batch`; [`BatchState::Confirmed`] also records `confirmed_at` (now).
    ///
    /// The state machine of spec 07 D15 and I39: `Done` is final (no transition leaves it, not even to `Done`), and
    /// a batch never goes back to `Draft` (only `create_trash_plan` makes one). Every other transition is
    /// accepted, because a crash or a Ctrl-C leaves a batch in any of `Confirmed`, `Running` or `Aborted` and the
    /// rerun resumes it.
    ///
    /// # Errors
    /// `NotFound` (unknown batch), `InvalidInput` (a transition the state machine forbids), `Sqlite`.
    pub fn set_trash_move_batch_state(
        &mut self,
        batch: i64,
        state: BatchState,
    ) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let from = batch_state_on(&tx, batch)?;
        if from == BatchState::Done || (state == BatchState::Draft && from != BatchState::Draft) {
            return Err(StoreError::InvalidInput(format!(
                "trash move batch {batch} cannot go from {from:?} to {state:?}"
            )));
        }
        let confirmed_at = (state == BatchState::Confirmed).then(db::now_secs);
        tx.prepare_cached(
            "UPDATE purgatory_batches SET state = ?1, \
             confirmed_at = coalesce(?2, confirmed_at) WHERE id = ?3",
        )?
        .execute((state as u8, confirmed_at, batch))?;
        tx.commit()?;
        Ok(())
    }

    /// Turns a `Draft` into `Aborted` and its open items into `Cancelled`, in one transaction (what
    /// `whosmailing trash discard` does). Output: the items cancelled.
    ///
    /// # Errors
    /// `NotFound` (unknown batch), `InvalidInput` (the batch is not a `Draft`), `Sqlite`.
    pub fn trash_move_discard_draft(&mut self, batch: i64) -> Result<u32, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_state(&tx, batch, "discarding", &[BatchState::Draft])?;
        let n = cancel_drafts(&tx, "id = ?1", batch)?;
        tx.commit()?;
        Ok(n)
    }

    /// Aborts the `Draft`s of `account_id` created more than [`DRAFT_LIFETIME_SECS`] before `now` (Unix
    /// seconds) and cancels their open items, in one transaction (housekeeping: `apply` refuses an expired
    /// `Draft` by itself, spec 07 D15). Output: the batches aborted.
    ///
    /// # Errors
    /// `Sqlite`.
    pub fn trash_move_expire_drafts(
        &mut self,
        account_id: u32,
        now: i64,
    ) -> Result<u32, StoreError> {
        let cutoff = now.saturating_sub(DRAFT_LIFETIME_SECS);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.prepare_cached(&format!(
            "UPDATE purgatory_items SET state = 3 WHERE {CANCELLABLE} AND batch_id IN \
             (SELECT id FROM purgatory_batches WHERE account_id = ?1 AND state = 0 AND created_at < ?2)"
        ))?
        .execute((account_id, cutoff))?;
        let n = tx
            .prepare_cached(
                "UPDATE purgatory_batches SET state = 4 \
                 WHERE account_id = ?1 AND state = 0 AND created_at < ?2",
            )?
            .execute((account_id, cutoff))?;
        tx.commit()?;
        u32::try_from(n).map_err(|_| StoreError::Corrupt("trash: batch count overflows".into()))
    }

    /// State of `batch`.
    ///
    /// Runs under the time budget (F6).
    ///
    /// # Errors
    /// `NotFound` (unknown batch), `Corrupt` (unknown state code), `Sqlite`,
    /// `Timeout` when the time budget expires.
    pub fn trash_move_batch_state(&self, batch: i64) -> Result<BatchState, StoreError> {
        let (_armed, _) = self.read_guard("the trash move batch state")?;
        batch_state_on(&self.conn, batch).map_err(harden::hostile)
    }

    /// The account, state, creation time and `rule_json` of a batch (spec 07 section 7.4). The text is
    /// returned as stored and is **not parsed** here: the bridge reads it, bounded, and it is never trusted for
    /// what moves.
    ///
    /// Runs under the time budget (F6).
    ///
    /// # Errors
    /// `NotFound` (unknown batch), `Corrupt` (unknown state, negative time, `account_id` out of range,
    /// `rule_json` not text or longer than [`MAX_RULE_JSON_BYTES`]), `Sqlite`, `Timeout` when the time budget
    /// expires.
    pub fn trash_move_rule_json(
        &self,
        batch: i64,
    ) -> Result<(u32, BatchState, i64, String), StoreError> {
        let (_armed, _) = self.read_guard("the trash move batch")?;
        let b = read_batch(&self.conn, batch).map_err(harden::hostile)?;
        Ok((b.account_id, b.state, b.created_at, b.rule_json))
    }

    /// Items of `batch` with their state, ordered by `(mailbox, uid)`.
    ///
    /// Runs under the time budget (F6). `(mailbox, uid)` must be strictly
    /// increasing (a repeat means a damaged b-tree replaying cells, so a batch can
    /// never list an item twice) and there are at most `database bytes / 10` rows.
    ///
    /// # Errors
    /// `Corrupt` (out-of-range value, UID 0, repeated or out-of-order key, more rows than
    /// the file can hold), `Io` (`OutOfMemory`), `Sqlite`, `Timeout` when the time
    /// budget expires.
    pub fn trash_move_items(
        &self,
        batch: i64,
    ) -> Result<Vec<(TrashMoveItem, ItemState)>, StoreError> {
        let (_armed, bytes) = self.read_guard("the trash move items")?;
        self.trash_move_items_inner(batch, harden::max_rows(bytes))
            .map_err(harden::hostile)
    }

    fn trash_move_items_inner(
        &self,
        batch: i64,
        max_rows: u64,
    ) -> Result<Vec<(TrashMoveItem, ItemState)>, StoreError> {
        let mut st = self.conn.prepare_cached(
            "SELECT mailbox_id, uid, gm_msgid, size, state FROM purgatory_items \
                WHERE batch_id = ?1 ORDER BY mailbox_id, uid",
        )?;
        let mut rows = st.query([batch])?;
        let mut out: Vec<(TrashMoveItem, ItemState)> = Vec::new();
        while let Some(r) = rows.next()? {
            let (item, state) = item_row(r)?;
            if out
                .last()
                .is_some_and(|(p, _)| (item.mailbox, item.uid) <= (p.mailbox, p.uid))
            {
                return Err(StoreError::Corrupt(format!(
                    "purgatory_items: key (mailbox {}, uid {}) of batch {batch} is repeated or out of order (damaged b-tree)",
                    item.mailbox, item.uid
                )));
            }
            harden::push_bounded(&mut out, (item, state), max_rows, "purgatory_items")?;
        }
        Ok(out)
    }

    /// The digest of the batch (spec 07 section 7.3, v2), recomputed from the stored items and the record's
    /// fields: every item that is not `Cancelled`, ascending by `(mailbox, uid)`, after the fields of `record`
    /// (the engine parses `rule_json` and passes them; the store has no JSON reader). The states `Gone`,
    /// `Protected`, `Sending` and `Moved` do not change it, so a resumed batch still matches its code. A batch with
    /// no open item digests the empty list.
    ///
    /// Runs under the time budget (F6); the rows are streamed, never collected.
    ///
    /// # Errors
    /// `NotFound` (unknown batch), `Corrupt` (the items span several mailboxes, a key is repeated or out of order,
    /// a UID of 0, a value out of range, more items than a batch can hold, the item set changed while it was
    /// read), `Sqlite`, `Timeout` when the time budget expires.
    pub fn trash_move_digest(
        &self,
        batch: i64,
        record: &DigestRecord,
    ) -> Result<[u8; 32], StoreError> {
        let (_armed, bytes) = self.read_guard("the trash move digest")?;
        self.trash_move_digest_inner(batch, record, harden::max_rows(bytes))
            .map_err(harden::hostile)
    }

    fn trash_move_digest_inner(
        &self,
        batch: i64,
        record: &DigestRecord,
        max_rows: u64,
    ) -> Result<[u8; 32], StoreError> {
        read_batch(&self.conn, batch)?;
        let (count, lo, hi): (i64, Option<i64>, Option<i64>) = self
            .conn
            .prepare_cached(
                "SELECT count(*), min(mailbox_id), max(mailbox_id) FROM purgatory_items \
                 WHERE batch_id = ?1 AND state != 3",
            )?
            .query_row([batch], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        let count32 = u32::try_from(count).map_err(|_| corrupt("purgatory_items count", count))?;
        if count32 > MAX_TRASH_MOVE_ITEMS || u64::from(count32) > max_rows {
            return Err(StoreError::Corrupt(format!(
                "purgatory_items: batch {batch} holds {count32} items, more than a batch or this file can hold"
            )));
        }
        match (lo, hi) {
            (Some(lo), Some(hi)) if lo == hi => {
                u16::try_from(lo).map_err(|_| corrupt("purgatory_items.mailbox_id", lo))?;
            }
            (Some(_), Some(_)) => {
                return Err(StoreError::Corrupt(format!(
                    "purgatory_items: batch {batch} spans several mailboxes"
                )));
            }
            _ => {}
        }
        let changed = || {
            StoreError::Corrupt(format!(
                "purgatory_items: batch {batch} changed while its digest was read"
            ))
        };
        let mut digest = DigestBuilder::new(record);
        let mut st = self.conn.prepare_cached(
            "SELECT mailbox_id, uid, gm_msgid, size, state FROM purgatory_items \
             WHERE batch_id = ?1 AND state != 3 ORDER BY mailbox_id, uid",
        )?;
        let mut rows = st.query([batch])?;
        let mut seen = 0u32;
        let mut prev: Option<(u16, u32)> = None;
        while let Some(r) = rows.next()? {
            let (item, _) = item_row(r)?;
            let key = (item.mailbox, item.uid);
            if prev.is_some_and(|p| key <= p) {
                return Err(StoreError::Corrupt(format!(
                    "purgatory_items: key (mailbox {}, uid {}) of batch {batch} is repeated or out of order (damaged b-tree)",
                    item.mailbox, item.uid
                )));
            }
            prev = Some(key);
            seen = seen
                .checked_add(1)
                .filter(|n| *n <= count32)
                .ok_or_else(changed)?;
            digest.push(item.uid, item.gm_msgid);
        }
        if seen != count32 {
            return Err(changed());
        }
        Ok(digest.finish())
    }

    /// Persists verification classes (spec 07 section 7.4), in transactions of at most [`BATCH_ROWS`] keys.
    ///
    /// `state` is one of: `Gone` or `Protected` (a `Queued` item becomes it), or `Failed` (a `Queued` or
    /// `Sending` item that was observed still present after its `MOVE`; the spec lists no separate setter for
    /// it). A key that is not in a source state (`Moved`, `Gone`, `Protected`, `Cancelled`, ...) is left alone,
    /// so a final state never changes; unknown keys are ignored. The batch must be `Confirmed` or `Running`.
    ///
    /// # Errors
    /// `NotFound` (unknown batch), `InvalidInput` (a `state` other than the three above, or a batch in another
    /// state), `Sqlite`.
    pub fn trash_move_set_classes(
        &mut self,
        batch: i64,
        keys: &[(u16, u32)],
        state: ItemState,
    ) -> Result<(), StoreError> {
        let sources = match state {
            ItemState::Gone | ItemState::Protected => "state = 0",
            ItemState::Failed => "state IN (0, 4)",
            _ => {
                return Err(StoreError::InvalidInput(format!(
                    "trash_move_set_classes cannot set {state:?}"
                )));
            }
        };
        require_state(
            &self.conn,
            batch,
            "classifying items",
            &[BatchState::Confirmed, BatchState::Running],
        )?;
        let sql = format!(
            "UPDATE purgatory_items SET state = ?1 \
             WHERE batch_id = ?2 AND mailbox_id = ?3 AND uid = ?4 AND {sources}"
        );
        for chunk in keys.chunks(BATCH_ROWS as usize) {
            let tx = self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            {
                let mut st = tx.prepare_cached(&sql)?;
                for &(mailbox, uid) in chunk {
                    st.execute((state as u8, batch, mailbox, uid))?;
                }
            }
            tx.commit()?;
        }
        Ok(())
    }

    /// One transaction: `Queued` to `Sending` for these keys. The journal, written before the line is sent
    /// (invariant I39).
    ///
    /// All or nothing: every key must name a `Queued` item of the batch (an unknown key, or an item in any
    /// other state, makes the call fail and writes nothing), so no `MOVE` can name an item that was not queued.
    /// The batch must be `Confirmed` or `Running`.
    ///
    /// # Errors
    /// `NotFound` (unknown batch), `InvalidInput` (a key that is not a `Queued` item, a batch in another
    /// state, more than [`MAX_TRASH_MOVE_ITEMS`] keys), `Sqlite`.
    pub fn trash_move_mark_sending(
        &mut self,
        batch: i64,
        keys: &[(u16, u32)],
    ) -> Result<(), StoreError> {
        if keys.len() > MAX_TRASH_MOVE_ITEMS as usize {
            return Err(StoreError::InvalidInput(format!(
                "{} keys in one journal write, above the {MAX_TRASH_MOVE_ITEMS} limit",
                keys.len()
            )));
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_state(
            &tx,
            batch,
            "journaling a move",
            &[BatchState::Confirmed, BatchState::Running],
        )?;
        {
            let mut st = tx.prepare_cached(
                "UPDATE purgatory_items SET state = 4 \
                 WHERE batch_id = ?1 AND mailbox_id = ?2 AND uid = ?3 AND state = 0",
            )?;
            for &(mailbox, uid) in keys {
                if st.execute((batch, mailbox, uid))? != 1 {
                    return Err(StoreError::InvalidInput(format!(
                        "trash move item (mailbox {mailbox}, uid {uid}) is not queued in batch {batch}"
                    )));
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// One transaction (invariant I40): the items become `Moved` (`moved_at` = now), their `messages` and
    /// `attachments` rows are deleted and `mailboxes.exists_count` is lowered by the `messages` rows deleted
    /// (never below 0; a NULL stays NULL). Nothing else changes: not `highest_modseq`, `uidnext`, `max_uid`,
    /// `last_full_scan_at`, `last_sync_at`, the chunks or the dictionaries. A failure before the commit undoes
    /// all of it.
    ///
    /// Only an item in `Queued`, `Sending` or `Failed` is moved (and only then are its local rows deleted): a
    /// `Gone`, `Protected`, `Cancelled` or already `Moved` item is left alone, so a replay moves and deletes
    /// nothing twice (spec 07 D13). Unknown keys are ignored. The batch must be `Confirmed`, `Running` or
    /// `Aborted` (a rerun after a crash records what it observed).
    ///
    /// Output: the `messages` rows deleted.
    ///
    /// # Errors
    /// `NotFound` (unknown batch), `InvalidInput` (a batch in another state, more than
    /// [`MAX_TRASH_MOVE_ITEMS`] keys), `Sqlite`.
    pub fn trash_move_apply_moved(
        &mut self,
        batch: i64,
        keys: &[(u16, u32)],
    ) -> Result<u32, StoreError> {
        self.apply_moved_with(batch, keys, || Ok(()))
    }

    /// [`Store::trash_move_apply_moved`] with a hook that runs just before `COMMIT` (a failure there undoes
    /// everything: the crash simulation of the unit tests).
    fn apply_moved_with(
        &mut self,
        batch: i64,
        keys: &[(u16, u32)],
        before_commit: impl FnOnce() -> Result<(), StoreError>,
    ) -> Result<u32, StoreError> {
        if keys.len() > MAX_TRASH_MOVE_ITEMS as usize {
            return Err(StoreError::InvalidInput(format!(
                "{} keys in one removal, above the {MAX_TRASH_MOVE_ITEMS} limit",
                keys.len()
            )));
        }
        let now = db::now_secs();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_state(
            &tx,
            batch,
            "recording moved items",
            &[
                BatchState::Confirmed,
                BatchState::Running,
                BatchState::Aborted,
            ],
        )?;
        let mut deleted_per_mailbox: BTreeMap<u16, u32> = BTreeMap::new();
        let mut deleted = 0u32;
        {
            let mut mark = tx.prepare_cached(
                "UPDATE purgatory_items SET state = 1, moved_at = ?1 \
                 WHERE batch_id = ?2 AND mailbox_id = ?3 AND uid = ?4 AND state IN (0, 2, 4)",
            )?;
            let mut del_msg =
                tx.prepare_cached("DELETE FROM messages WHERE mailbox_id = ?1 AND uid = ?2")?;
            let mut del_att =
                tx.prepare_cached("DELETE FROM attachments WHERE mailbox_id = ?1 AND uid = ?2")?;
            for &(mailbox, uid) in keys {
                if mark.execute((now, batch, mailbox, uid))? == 0 {
                    continue;
                }
                let removed = del_msg.execute((mailbox, uid))?;
                del_att.execute((mailbox, uid))?;
                if removed > 0 {
                    let slot = deleted_per_mailbox.entry(mailbox).or_insert(0);
                    *slot = slot.saturating_add(1);
                    deleted = deleted.saturating_add(1);
                }
            }
        }
        {
            let mut lower = tx.prepare_cached(
                "UPDATE mailboxes SET exists_count = max(exists_count - ?1, 0) \
                 WHERE id = ?2 AND exists_count IS NOT NULL",
            )?;
            for (mailbox, n) in &deleted_per_mailbox {
                lower.execute((n, mailbox))?;
            }
        }
        before_commit()?;
        tx.commit()?;
        Ok(deleted)
    }

    /// Items still `Sending` or `Failed` go back to `Queued` (resume, spec 07 D15). The batch must be
    /// `Confirmed`, `Running` or `Aborted`. Output: the items changed.
    ///
    /// # Errors
    /// `NotFound` (unknown batch), `InvalidInput` (a batch in another state), `Corrupt` (count out of range),
    /// `Sqlite`.
    pub fn trash_move_requeue(&mut self, batch: i64) -> Result<u32, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_state(
            &tx,
            batch,
            "requeueing items",
            &[
                BatchState::Confirmed,
                BatchState::Running,
                BatchState::Aborted,
            ],
        )?;
        let n = tx
            .prepare_cached(
                "UPDATE purgatory_items SET state = 0 WHERE batch_id = ?1 AND state IN (2, 4)",
            )?
            .execute([batch])?;
        tx.commit()?;
        u32::try_from(n)
            .map_err(|_| StoreError::Corrupt("trash move requeue count overflows".into()))
    }

    /// Count and bytes per item state of `batch`.
    ///
    /// Runs under the time budget (F6).
    ///
    /// # Errors
    /// `NotFound` (unknown batch), `Corrupt` (an unknown state code, a count or size out of range), `Sqlite`,
    /// `Timeout` when the time budget expires.
    pub fn trash_move_counts(&self, batch: i64) -> Result<TrashMoveCounts, StoreError> {
        let (_armed, _) = self.read_guard("the trash move counts")?;
        batch_state_on(&self.conn, batch)
            .and_then(|_| counts_on(&self.conn, batch))
            .map_err(harden::hostile)
    }

    /// The account's batches, newest first, at most `limit` and never more than [`MAX_LISTED_BATCHES`] (a
    /// `limit` of 0 gives an empty list), each with its per-state counts.
    ///
    /// Runs under the time budget (F6).
    ///
    /// # Errors
    /// `Corrupt` (a state code, time, account or `rule_json` out of range; ids out of order), `Sqlite`,
    /// `Timeout` when the time budget expires.
    pub fn list_trash_move_batches(
        &self,
        account_id: u32,
        limit: u32,
    ) -> Result<Vec<TrashBatchRow>, StoreError> {
        let (_armed, _) = self.read_guard("the trash move batches")?;
        self.list_batches_inner(account_id, limit.min(MAX_LISTED_BATCHES))
            .map_err(harden::hostile)
    }

    fn list_batches_inner(
        &self,
        account_id: u32,
        limit: u32,
    ) -> Result<Vec<TrashBatchRow>, StoreError> {
        let sql = format!(
            "SELECT {BATCH_COLUMNS} FROM purgatory_batches WHERE account_id = ?1 ORDER BY id DESC LIMIT ?3"
        );
        let mut st = self.conn.prepare_cached(&sql)?;
        let mut rows = st.query((account_id, MAX_RULE_JSON_BYTES as i64, limit))?;
        let mut records: Vec<BatchRecord> = Vec::new();
        while let Some(r) = rows.next()? {
            let b = check_batch(raw_batch(r)?)?;
            if b.account_id != account_id {
                return Err(StoreError::Corrupt(
                    "purgatory_batches: a row of another account was listed".into(),
                ));
            }
            if records.last().is_some_and(|p| b.id >= p.id) {
                return Err(StoreError::Corrupt(
                    "purgatory_batches: ids repeated or out of order (damaged b-tree)".into(),
                ));
            }
            records.push(b);
        }
        let mut out = Vec::with_capacity(records.len());
        for b in records {
            let counts = counts_on(&self.conn, b.id)?;
            out.push(TrashBatchRow {
                id: b.id,
                account_id: b.account_id,
                state: b.state,
                created_at: b.created_at,
                confirmed_at: b.confirmed_at,
                rule_json: b.rule_json,
                counts,
            });
        }
        Ok(out)
    }
}

/// Validates one `(mailbox_id, uid, gm_msgid, size, state)` row of `purgatory_items`.
fn item_row(r: &rusqlite::Row<'_>) -> Result<(TrashMoveItem, ItemState), StoreError> {
    let (mb, uid, gm, size, state): (i64, i64, i64, i64, i64) =
        (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?);
    let uid32 = u32::try_from(uid).map_err(|_| corrupt("purgatory_items.uid", uid))?;
    if uid32 == 0 {
        return Err(corrupt("purgatory_items.uid", uid));
    }
    let item = TrashMoveItem {
        mailbox: u16::try_from(mb).map_err(|_| corrupt("purgatory_items.mailbox_id", mb))?,
        uid: uid32,
        gm_msgid: gm as u64,
        size: u32::try_from(size).map_err(|_| corrupt("purgatory_items.size", size))?,
    };
    let state =
        ItemState::from_code(state).ok_or_else(|| corrupt("purgatory_items.state", state))?;
    Ok((item, state))
}

/// Marks the `Draft`s selected by `filter` (its one parameter is `?1`) `Aborted` and their open items
/// `Cancelled`, inside the caller's transaction. Output: the items cancelled.
fn cancel_drafts(
    tx: &rusqlite::Transaction<'_>,
    filter: &str,
    param: i64,
) -> Result<u32, StoreError> {
    let cancelled = tx
        .prepare_cached(&format!(
            "UPDATE purgatory_items SET state = 3 WHERE {CANCELLABLE} AND batch_id IN \
             (SELECT id FROM purgatory_batches WHERE {filter} AND state = 0)"
        ))?
        .execute([param])?;
    tx.prepare_cached(&format!(
        "UPDATE purgatory_batches SET state = 4 WHERE {filter} AND state = 0"
    ))?
    .execute([param])?;
    u32::try_from(cancelled)
        .map_err(|_| StoreError::Corrupt("trash move cancel count overflows".into()))
}

/// The per-state totals of `batch`, validated.
fn counts_on(conn: &Connection, batch: i64) -> Result<TrashMoveCounts, StoreError> {
    let mut st = conn.prepare_cached(
        "SELECT state, count(*), coalesce(sum(size), 0) FROM purgatory_items \
         WHERE batch_id = ?1 GROUP BY state",
    )?;
    let mut rows = st.query([batch])?;
    let mut counts = TrashMoveCounts::default();
    while let Some(r) = rows.next()? {
        let (state, n, bytes): (i64, i64, i64) = (r.get(0)?, r.get(1)?, r.get(2)?);
        let state =
            ItemState::from_code(state).ok_or_else(|| corrupt("purgatory_items.state", state))?;
        *counts.slot(state) = StateTotal {
            count: u32::try_from(n).map_err(|_| corrupt("purgatory_items count", n))?,
            bytes: u64::try_from(bytes).map_err(|_| corrupt("purgatory_items bytes", bytes))?,
        };
    }
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_state_codes_round_trip_and_seven_is_unknown() {
        for (i, s) in ItemState::ALL.iter().enumerate() {
            assert_eq!(*s as u8 as usize, i);
            assert_eq!(ItemState::from_code(i as i64), Some(*s));
        }
        assert_eq!(ItemState::from_code(7), None);
        assert_eq!(ItemState::from_code(99), None);
        assert_eq!(ItemState::from_code(-1), None);
    }

    #[test]
    fn sql_literals_match_the_enum_codes() {
        assert_eq!(ItemState::Queued as u8, 0);
        assert_eq!(ItemState::Moved as u8, 1);
        assert_eq!(ItemState::Failed as u8, 2);
        assert_eq!(ItemState::Cancelled as u8, 3);
        assert_eq!(ItemState::Sending as u8, 4);
        assert_eq!(BatchState::Draft as u8, 0);
        assert_eq!(BatchState::Aborted as u8, 4);
        assert_eq!(CANCELLABLE, "state IN (0, 2, 4)");
    }

    #[test]
    fn draft_expiry_is_strictly_after_24_hours() {
        assert!(!draft_expired(1_000, 1_000));
        assert!(!draft_expired(1_000, 1_000 + DRAFT_LIFETIME_SECS));
        assert!(draft_expired(1_000, 1_001 + DRAFT_LIFETIME_SECS));
        assert!(
            !draft_expired(1_000, 10),
            "a clock that went back is not expired"
        );
    }

    #[test]
    fn plan_items_are_validated() {
        let it = |mailbox, uid| TrashMoveItem {
            mailbox,
            uid,
            gm_msgid: 1,
            size: 1,
        };
        assert!(check_plan_items(&[it(0, 1), it(0, 2), it(1, 1)]).is_ok());
        for bad in [
            vec![],
            vec![it(0, 0)],
            vec![it(0, 2), it(0, 2)],
            vec![it(0, 3), it(0, 2)],
            vec![it(1, 1), it(0, 9)],
        ] {
            assert!(matches!(
                check_plan_items(&bad),
                Err(StoreError::InvalidInput(_))
            ));
        }
    }

    /// One row count per table touched by a removal, from the store's own connection.
    fn snapshot(s: &Store) -> Vec<i64> {
        let q = |sql: &str| -> i64 { s.conn.query_row(sql, [], |r| r.get(0)).unwrap() };
        vec![
            q("SELECT count(*) FROM messages"),
            q("SELECT count(*) FROM attachments"),
            q("SELECT exists_count FROM mailboxes WHERE id = 0"),
            q("SELECT count(*) FROM purgatory_items WHERE state = 1"),
            q("SELECT count(*) FROM purgatory_items WHERE moved_at IS NOT NULL"),
        ]
    }

    #[test]
    fn a_failure_just_before_commit_undoes_items_rows_and_count() {
        let mut s = Store::open_in_memory().unwrap();
        let acc = s.ensure_account("a@x.example").unwrap();
        let mb = s.ensure_mailbox(acc, "All", 7).unwrap();
        assert_eq!(mb, 0);
        s.conn
            .execute("UPDATE mailboxes SET exists_count = 50 WHERE id = 0", [])
            .unwrap();
        let items: Vec<TrashMoveItem> = (1..=6)
            .map(|uid| TrashMoveItem {
                mailbox: 0,
                uid,
                gm_msgid: 1,
                size: 1,
            })
            .collect();
        for it in &items {
            s.conn
                .execute(
                    "INSERT INTO messages VALUES (0, ?1, 1, 1, 1, 0, 0, 0)",
                    [it.uid],
                )
                .unwrap();
            s.conn
                .execute(
                    "INSERT INTO attachments VALUES (0, ?1, 1, 1, 0, 0, 0, 0, 0, 0)",
                    [it.uid],
                )
                .unwrap();
        }
        let batch = s.create_trash_plan(acc, "{}", &items).unwrap();
        s.set_trash_move_batch_state(batch, BatchState::Running)
            .unwrap();
        let before = snapshot(&s);
        assert_eq!(before, vec![6, 6, 50, 0, 0]);
        let keys: Vec<(u16, u32)> = items.iter().map(|i| (i.mailbox, i.uid)).collect();
        let err = s
            .apply_moved_with(batch, &keys, || {
                Err(StoreError::InvalidInput("simulated crash".into()))
            })
            .unwrap_err();
        assert!(matches!(err, StoreError::InvalidInput(_)));
        assert_eq!(snapshot(&s), before, "nothing of the failed call survived");
        // The same call without the failure does all of it.
        assert_eq!(s.trash_move_apply_moved(batch, &keys).unwrap(), 6);
        assert_eq!(snapshot(&s), vec![0, 0, 44, 6, 6]);
    }
}
