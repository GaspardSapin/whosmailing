//! `load_model` (spec §5.3), in one read transaction: dictionaries in id order (gap → `Corrupt`), rows in
//! primary-key order through `Model::push_raw`, then attachments by merge join.

use rusqlite::Connection;
use rusqlite::types::{FromSqlError, ValueRef};
use whosmailing_model::{AttachSummary, Dictionaries, Flags, Model, ModelError, RawRow};

use crate::harden::{self, MAX_ADDR_BYTES, MAX_LABEL_SET_MEMBERS, MAX_TEXT_BYTES};
use crate::{Store, StoreError};

fn corrupt(msg: String) -> StoreError {
    StoreError::Corrupt(msg)
}

/// A full dictionary is damage; a failed allocation is not (G6): it surfaces as an
/// `Io` error of kind `OutOfMemory`, never as `Corrupt` and never as an abort.
fn model_err(what: &str, e: ModelError) -> StoreError {
    match e {
        ModelError::OutOfMemory => StoreError::Io(std::io::Error::new(
            std::io::ErrorKind::OutOfMemory,
            format!("{what}: not enough memory to load the database"),
        )),
        e => corrupt(format!("{what}: {e}")),
    }
}

/// Cumulative budget for the bytes of text and blobs read by one load (G19).
///
/// A legitimate database stores every dictionary value once, inside its pages, so
/// the values of one load never add up to more than the file holds. A crafted file
/// can make many rows share one overflow chain: each row then yields up to 1 MiB
/// from a few pages, and the interned copies would dwarf the file. The sum of the
/// values read is therefore capped at the file size (`harden::payload_cap`).
struct Payload {
    left: u64,
    cap: u64,
}

impl Payload {
    fn new(cap: u64) -> Self {
        Self { left: cap, cap }
    }

    /// Accounts for `n` bytes about to be interned; `Corrupt` past the cap.
    #[inline]
    fn charge(&mut self, n: usize, what: &str) -> Result<(), StoreError> {
        match self.left.checked_sub(n as u64) {
            Some(left) => {
                self.left = left;
                Ok(())
            }
            None => Err(corrupt(format!(
                "{what}: the values read exceed the {} bytes of the database file \
                 (rows sharing one overflow chain)",
                self.cap
            ))),
        }
    }
}

fn sql_type(what: &str, e: FromSqlError) -> StoreError {
    corrupt(format!("{what}: {e}"))
}

/// Reads an integer column and converts it to `T`; wrong type or range → `Corrupt`.
#[inline]
fn int<T: TryFrom<i64>>(v: ValueRef<'_>, what: &str) -> Result<T, StoreError> {
    let n = v.as_i64().map_err(|e| sql_type(what, e))?;
    T::try_from(n).map_err(|_| corrupt(format!("{what}: value {n} out of range")))
}

/// Reads a text column of at most `max` bytes; wrong type or longer -> `Corrupt`.
#[inline]
fn text<'a>(v: ValueRef<'a>, what: &str, max: usize) -> Result<&'a str, StoreError> {
    let s = v.as_str().map_err(|e| sql_type(what, e))?;
    if s.len() > max {
        return Err(corrupt(format!(
            "{what}: value of {} bytes exceeds the {max}-byte limit",
            s.len()
        )));
    }
    Ok(s)
}

/// Checks that a dictionary entry got the id it was persisted under.
#[inline]
fn expect_id(table: &str, expected: u32, got: u32) -> Result<(), StoreError> {
    if expected == got {
        Ok(())
    } else {
        Err(corrupt(format!(
            "{table}: id gap or duplicate value (row id {expected} interned as {got})"
        )))
    }
}

/// Loads a `(id, value)` string table in id order through `push`.
fn load_strings(
    conn: &Connection,
    sql: &str,
    table: &str,
    d: &mut Dictionaries,
    max: usize,
    payload: &mut Payload,
    push: fn(&mut Dictionaries, &str) -> Result<u32, ModelError>,
) -> Result<(), StoreError> {
    let mut st = conn.prepare(sql)?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let id: u32 = int(r.get_ref(0)?, table)?;
        let value = text(r.get_ref(1)?, table, max)?;
        payload.charge(value.len(), table)?;
        let got = push(d, value).map_err(|e| model_err(table, e))?;
        expect_id(table, id, got)?;
    }
    Ok(())
}

fn load_dictionaries(conn: &Connection, d: &mut Dictionaries) -> Result<(), StoreError> {
    let mut payload = Payload::new(harden::payload_cap(conn)?);
    let payload = &mut payload;
    load_strings(
        conn,
        "SELECT id, value FROM names ORDER BY id",
        "names",
        d,
        MAX_TEXT_BYTES,
        payload,
        Dictionaries::try_push_name,
    )?;
    load_strings(
        conn,
        "SELECT id, value FROM domains ORDER BY id",
        "domains",
        d,
        MAX_ADDR_BYTES,
        payload,
        Dictionaries::try_push_domain,
    )?;
    load_strings(
        conn,
        "SELECT id, value FROM labels ORDER BY id",
        "labels",
        d,
        MAX_TEXT_BYTES,
        payload,
        Dictionaries::try_push_label,
    )?;

    let mut st = conn.prepare("SELECT id, value, domain_id FROM hosts ORDER BY id")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let id: u32 = int(r.get_ref(0)?, "hosts.id")?;
        let value = text(r.get_ref(1)?, "hosts.value", MAX_ADDR_BYTES)?;
        payload.charge(value.len(), "hosts")?;
        let domain: u32 = int(r.get_ref(2)?, "hosts.domain_id")?;
        let got = d
            .try_push_host(value, domain)
            .map_err(|e| model_err("hosts", e))?;
        expect_id("hosts", id, got)?;
    }
    drop(rows);
    drop(st);

    let mut st =
        conn.prepare("SELECT id, value, name_id, host_id, domain_id FROM addresses ORDER BY id")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let id: u32 = int(r.get_ref(0)?, "addresses.id")?;
        let value = text(r.get_ref(1)?, "addresses.value", MAX_ADDR_BYTES)?;
        payload.charge(value.len(), "addresses")?;
        let name: u32 = int(r.get_ref(2)?, "addresses.name_id")?;
        let host: u32 = int(r.get_ref(3)?, "addresses.host_id")?;
        let domain: u32 = int(r.get_ref(4)?, "addresses.domain_id")?;
        let got = d
            .try_push_address(value, name, host, domain)
            .map_err(|e| model_err("addresses", e))?;
        expect_id("addresses", id, got)?;
    }
    drop(rows);
    drop(st);

    let mut st = conn.prepare("SELECT id, members FROM label_sets ORDER BY id")?;
    let mut rows = st.query([])?;
    let mut members = Vec::new();
    while let Some(r) = rows.next()? {
        let id: u32 = int(r.get_ref(0)?, "label_sets.id")?;
        let blob = r
            .get_ref(1)?
            .as_blob()
            .map_err(|e| sql_type("label_sets.members", e))?;
        payload.charge(blob.len(), "label_sets")?;
        if blob.len() > MAX_LABEL_SET_MEMBERS * 4 {
            return Err(corrupt(format!(
                "label_sets: set {id} has {} members, above the {MAX_LABEL_SET_MEMBERS}-member limit",
                blob.len() / 4
            )));
        }
        if blob.len() % 4 != 0 {
            return Err(corrupt(format!(
                "label_sets: set {id} has a {}-byte member blob",
                blob.len()
            )));
        }
        members.clear();
        members
            .try_reserve(blob.len() / 4)
            .map_err(|_| model_err("label_sets", ModelError::OutOfMemory))?;
        members.extend(
            blob.as_chunks::<4>()
                .0
                .iter()
                .map(|b| u32::from_le_bytes(*b)),
        );
        if members.windows(2).any(|w| w[0] >= w[1]) {
            return Err(corrupt(format!(
                "label_sets: set {id} is not sorted and deduplicated"
            )));
        }
        let got = d
            .try_push_label_set(&members)
            .map_err(|e| model_err("label_sets", e))?;
        expect_id("label_sets", id, got)?;
    }
    Ok(())
}

/// Rows reserved ahead at a time while loading (about 2.5 MiB of columns).
const RESERVE_CHUNK: u64 = 1 << 16;

/// Reads the message rows in primary-key order.
///
/// The b-tree of an untrusted file is not trusted to be a tree: shared pages make
/// SQLite replay the same cells without end (G12). Keys must therefore be
/// strictly increasing (a replay repeats a smaller or equal key at once), and the
/// number of rows may not exceed `max_rows`, a bound derived from the file size.
fn load_rows(conn: &Connection, model: &mut Model, max_rows: u64) -> Result<(), StoreError> {
    let mut st = conn.prepare(
        "SELECT mailbox_id, uid, gm_msgid, size, day, flags, label_set, party_id \
            FROM messages ORDER BY mailbox_id, uid",
    )?;
    let mut rows = st.query([])?;
    let mut prev: Option<(u16, u32)> = None;
    let mut seen: u64 = 0;
    while let Some(r) = rows.next()? {
        seen += 1;
        if seen > max_rows {
            return Err(corrupt(format!(
                "messages: more than {max_rows} rows, which a file of this size cannot hold"
            )));
        }
        // Room for the next chunk of pushes, reserved fallibly (G6): `Vec::push`
        // aborts on allocation failure, so it must never need to allocate. The
        // chunk never goes past `max_rows`, which the file size bounds.
        if seen % RESERVE_CHUNK == 1 {
            let more = (max_rows - seen + 1).min(RESERVE_CHUNK);
            model
                .try_reserve(usize::try_from(more).unwrap_or(0))
                .map_err(|e| model_err("messages", e))?;
        }
        let flags: u16 = int(r.get_ref(5)?, "messages.flags")?;
        let raw = RawRow {
            src: int(r.get_ref(0)?, "messages.mailbox_id")?,
            uid: int(r.get_ref(1)?, "messages.uid")?,
            gm_msgid: r
                .get_ref(2)?
                .as_i64()
                .map_err(|e| sql_type("messages.gm_msgid", e))? as u64, // bit-cast back
            size: int(r.get_ref(3)?, "messages.size")?,
            day: int(r.get_ref(4)?, "messages.day")?,
            flags: Flags(flags & !Flags::TOMBSTONE),
            label_set: int(r.get_ref(6)?, "messages.label_set")?,
            party: int(r.get_ref(7)?, "messages.party_id")?,
        };
        let key = (raw.src, raw.uid);
        if prev.is_some_and(|p| key <= p) {
            return Err(corrupt(format!(
                "messages: key (mailbox {}, uid {}) is duplicated or out of order (damaged b-tree)",
                key.0, key.1
            )));
        }
        prev = Some(key);
        model.push_raw(raw).map_err(|e| model_err("messages", e))?;
    }
    Ok(())
}

/// Attachments in PK order merged with the rows (already in `(src, uid)` order).
/// Entries whose message is absent or lacks `HAS_ATTACHMENT` are stale and skipped.
fn load_attachments(conn: &Connection, model: &mut Model) -> Result<(), StoreError> {
    let mut st = conn.prepare(
        "SELECT mailbox_id, uid, pdf_n, pdf_bytes, img_n, img_bytes, arc_n, arc_bytes, \
         oth_n, oth_bytes FROM attachments ORDER BY mailbox_id, uid",
    )?;
    let mut rows = st.query([])?;
    let n = model.len() as usize;
    let mut cur = 0usize;
    let mut prev: Option<(u16, u32)> = None;
    while let Some(r) = rows.next()? {
        let key: (u16, u32) = (
            int(r.get_ref(0)?, "attachments.mailbox_id")?,
            int(r.get_ref(1)?, "attachments.uid")?,
        );
        // Same replay guard as for the messages (G12).
        if prev.is_some_and(|p| key <= p) {
            return Err(corrupt(format!(
                "attachments: key (mailbox {}, uid {}) is duplicated or out of order (damaged b-tree)",
                key.0, key.1
            )));
        }
        prev = Some(key);
        let mut s = AttachSummary::default();
        for k in 0..4 {
            s.count[k] = int(r.get_ref(2 + 2 * k)?, "attachments count")?;
            s.bytes[k] = int(r.get_ref(3 + 2 * k)?, "attachments bytes")?;
        }
        let row = {
            let c = model.columns();
            let (src, uid, flags) = (c.src(), c.uid(), c.flags());
            while cur < n && (src[cur], uid[cur]) < key {
                cur += 1;
            }
            (cur < n
                && (src[cur], uid[cur]) == key
                && flags[cur] & Flags::HAS_ATTACHMENT != 0
                // The database's `ATTACH_SCANNED` bit is kept as stored (S6-7): a row that is not marked scanned
                // stays unscanned in the model, so the next pass reads it again.
                && flags[cur] & Flags::ATTACH_SCANNED != 0
                && !s.is_empty())
            .then_some(cur as u32)
        };
        if let Some(row) = row {
            model
                .try_set_attachments(row, s)
                .map_err(|e| model_err("attachments", e))?;
        }
    }
    Ok(())
}

/// Reads the whole model inside ONE read transaction: a writer committing on
/// another handle between two tables cannot produce a mixed snapshot (QA-1).
/// A time budget (progress handler plus watchdog thread) bounds the whole pass,
/// and the row count is bounded by the file size: a crafted file cannot hang the
/// reader or exhaust its memory (G12).
pub(crate) fn load_model(store: &Store) -> Result<Model, StoreError> {
    load_snapshot(store).map_err(harden::hostile)
}

fn load_snapshot(store: &Store) -> Result<Model, StoreError> {
    let tx = store.conn.unchecked_transaction()?;
    let db_bytes = harden::db_bytes(&tx)?;
    let _armed = store.budget.arm(harden::time_budget(db_bytes), "the model");
    // No `count(*)`: it walks the whole b-tree inside one VM instruction. The
    // capacity is a hint from the file size; the hard row limit is the model's own
    // (row ids are `u32`) and what the file can physically hold.
    let max_rows = (db_bytes / harden::MIN_MESSAGE_BYTES).min(u64::from(u32::MAX));
    let hint = (db_bytes / harden::ESTIMATED_MESSAGE_BYTES).min(harden::MAX_PREALLOC_ROWS);
    let mut model = Model::default();
    load_dictionaries(&tx, model.dict_mut())?;
    // The row columns are reserved only now (G19-opt): the hint is committed
    // memory, and a file that the dictionaries (or the payload cap) refuse must not
    // have paid for it. A hint only (G6): when it cannot be reserved the model
    // starts empty, and `load_rows` then grows it chunk by chunk, failing with an
    // error rather than an abort when memory really is short.
    let _ = model.try_reserve_exact(usize::try_from(hint).unwrap_or(0));
    load_rows(&tx, &mut model, max_rows)?;
    load_attachments(&tx, &mut model)?;
    drop(tx); // read-only: the rollback releases the snapshot
    // The fresh model has an empty display-name log.
    store.wm.dirty_seen.set(0);
    Ok(model)
}

impl Store {
    /// Rebuilds a [`Model`] from the database (spec §5.3 reload).
    ///
    /// Rows come back in `(mailbox_id, uid)` order (generation 0); tombstones are
    /// never persisted. Dictionary ids equal the persisted ids.
    ///
    /// # Errors
    /// `Corrupt` on an id gap or duplicate dictionary value, a dangling id, a
    /// malformed label set, or an out-of-range / wrongly typed value; `Sqlite`.
    pub fn load_model(&self) -> Result<Model, StoreError> {
        load_model(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use whosmailing_model::{DemoConfig, generate};

    /// G12(c): more rows than `max_rows` is `Corrupt`; exactly `max_rows` loads.
    #[test]
    fn row_count_is_capped_by_the_given_bound() {
        let model = generate(&DemoConfig {
            count: 500,
            ..DemoConfig::default()
        });
        let mut store = Store::open_in_memory().unwrap();
        store.save_model(&model).unwrap();
        let tx = store.conn.unchecked_transaction().unwrap();
        for max in [0u64, 1, 10, 499] {
            let mut m = Model::default();
            load_dictionaries(&tx, m.dict_mut()).unwrap();
            match load_rows(&tx, &mut m, max) {
                Err(StoreError::Corrupt(msg)) => {
                    assert!(msg.contains(&format!("more than {max} rows")), "{msg}");
                }
                other => panic!("max {max}: expected Corrupt, got {other:?}"),
            }
        }
        let mut m = Model::default();
        load_dictionaries(&tx, m.dict_mut()).unwrap();
        load_rows(&tx, &mut m, 500).unwrap();
        assert_eq!(m.len(), 500);
    }

    /// The bound used by `load_model` never refuses a real file: even the
    /// smallest legitimate rows take more than `MIN_MESSAGE_BYTES` each.
    #[test]
    fn real_databases_stay_far_below_the_row_bound() {
        let model = generate(&DemoConfig {
            count: 20_000,
            ..DemoConfig::default()
        });
        let mut store = Store::open_in_memory().unwrap();
        store.save_model(&model).unwrap();
        let bytes = harden::db_bytes(&store.conn).unwrap();
        assert!(u64::from(model.len()) * harden::MIN_MESSAGE_BYTES * 2 < bytes);
        assert_eq!(store.load_model().unwrap().len(), 20_000);
    }

    /// G6: rows load fine without any capacity hint, through the chunked fallible
    /// reserve (here across a chunk boundary), and the reserve never exceeds the
    /// row bound.
    #[test]
    fn rows_load_through_chunked_fallible_reserve() {
        let n = RESERVE_CHUNK as u32 + 5_000;
        let model = generate(&DemoConfig {
            count: n,
            ..DemoConfig::default()
        });
        let mut store = Store::open_in_memory().unwrap();
        store.save_model(&model).unwrap();
        let tx = store.conn.unchecked_transaction().unwrap();
        let mut m = Model::default();
        load_dictionaries(&tx, m.dict_mut()).unwrap();
        load_rows(&tx, &mut m, u64::from(n)).unwrap();
        assert_eq!(m.len(), n);
    }

    #[test]
    fn failed_allocation_is_not_corruption() {
        match model_err("messages", ModelError::OutOfMemory) {
            StoreError::Io(e) => assert_eq!(e.kind(), std::io::ErrorKind::OutOfMemory),
            other => panic!("expected Io(OutOfMemory), got {other:?}"),
        }
        let full = model_err(
            "names",
            ModelError::PoolFull {
                kind: whosmailing_model::IdKind::Name,
            },
        );
        assert!(matches!(full, StoreError::Corrupt(m) if m.contains("full")));
    }

    /// G19: the cumulative cap is exact (`left` hits 0 at `cap` bytes, one more is
    /// refused) and a real database stays far below it.
    #[test]
    fn payload_cap_is_exact_and_real_data_fits() {
        let mut p = Payload::new(10);
        p.charge(4, "t").unwrap();
        p.charge(6, "t").unwrap();
        p.charge(0, "t").unwrap();
        let msg = match p.charge(1, "names") {
            Err(StoreError::Corrupt(m)) => m,
            other => panic!("expected Corrupt, got {other:?}"),
        };
        assert!(msg.contains("names") && msg.contains("10 bytes"), "{msg}");

        let model = generate(&DemoConfig {
            count: 20_000,
            ..DemoConfig::default()
        });
        let mut store = Store::open_in_memory().unwrap();
        store.save_model(&model).unwrap();
        let cap = harden::payload_cap(&store.conn).unwrap();
        let text: u64 = [
            model.dict().names(),
            model.dict().hosts(),
            model.dict().domains(),
            model.dict().labels(),
            model.dict().addresses(),
        ]
        .iter()
        .map(|p| p.arena_bytes() as u64)
        .sum();
        assert!(text * 2 < cap, "text {text} vs cap {cap}");
        assert_eq!(store.load_model().unwrap().len(), 20_000);
    }
}
