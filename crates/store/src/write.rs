//! Write path (spec §5.3): dictionaries above the watermarks, batched row
//! upserts, updates, deletes, `save_model`, `persist_chunk`.
//!
//! Every transaction first writes the dictionary entries the model gained since
//! the last commit, then the rows; the in-memory watermarks advance only after
//! a successful commit, so a rolled-back transaction leaves them untouched.

use std::cell::Cell;
use std::ops::Range;
use std::time::Instant;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use whosmailing_model::{Dictionaries, Flags, Model, StrPool};

use crate::harden::{MAX_ADDR_BYTES, MAX_LABEL_SET_MEMBERS, MAX_TEXT_BYTES};
use crate::{BATCH_ROWS, SaveStats, Store, StoreError, Watermarks, db};

const UPSERT_MESSAGE: &str = "INSERT INTO messages \
     (mailbox_id, uid, gm_msgid, size, day, flags, label_set, party_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
     ON CONFLICT (mailbox_id, uid) DO UPDATE SET \
     gm_msgid = excluded.gm_msgid, size = excluded.size, day = excluded.day, \
     flags = excluded.flags, label_set = excluded.label_set, party_id = excluded.party_id";

const UPSERT_ATTACHMENT: &str = "INSERT INTO attachments \
     (mailbox_id, uid, pdf_n, pdf_bytes, img_n, img_bytes, arc_n, arc_bytes, oth_n, oth_bytes) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
     ON CONFLICT (mailbox_id, uid) DO UPDATE SET \
     pdf_n = excluded.pdf_n, pdf_bytes = excluded.pdf_bytes, \
     img_n = excluded.img_n, img_bytes = excluded.img_bytes, \
     arc_n = excluded.arc_n, arc_bytes = excluded.arc_bytes, \
     oth_n = excluded.oth_n, oth_bytes = excluded.oth_bytes";

const DELETE_ATTACHMENT: &str = "DELETE FROM attachments WHERE mailbox_id = ?1 AND uid = ?2";
const DELETE_MESSAGE: &str = "DELETE FROM messages WHERE mailbox_id = ?1 AND uid = ?2";

fn invalid(msg: String) -> StoreError {
    StoreError::InvalidInput(msg)
}

/// Rejects a row range that is reversed or exceeds the model.
fn check_range(model: &Model, rows: &Range<u32>) -> Result<(), StoreError> {
    if rows.start > rows.end || rows.end > model.len() {
        return Err(invalid(format!(
            "row range {}..{} outside model of {} rows",
            rows.start,
            rows.end,
            model.len()
        )));
    }
    Ok(())
}

/// Checks one pool against the database: the model must hold at least the
/// persisted entries, and the last persisted entry must be identical.
fn check_pool(
    conn: &Connection,
    sql: &str,
    what: &str,
    pool: &StrPool,
    wm: u32,
) -> Result<(), StoreError> {
    if wm == 0 {
        return Ok(());
    }
    if pool.len() < wm {
        return Err(invalid(format!(
            "model has {} {what} but the database already has {wm}: \
             the model does not come from this database",
            pool.len()
        )));
    }
    let last = wm - 1;
    let value: Option<String> = conn
        .prepare_cached(sql)?
        .query_row([last], |r| r.get(0))
        .optional()?;
    if value.as_deref() != Some(pool.get(last)) {
        return Err(invalid(format!(
            "{what} id {last} differs between the model and the database: \
             the model does not come from this database"
        )));
    }
    Ok(())
}

/// Cheap consistency check run once per public write call: ids above the
/// watermarks are only valid if the model extends what is already persisted.
fn check_model(conn: &Connection, d: &Dictionaries, wm: &Watermarks) -> Result<(), StoreError> {
    check_pool(
        conn,
        "SELECT value FROM names WHERE id = ?1",
        "names",
        d.names(),
        wm.names,
    )?;
    check_pool(
        conn,
        "SELECT value FROM hosts WHERE id = ?1",
        "hosts",
        d.hosts(),
        wm.hosts,
    )?;
    check_pool(
        conn,
        "SELECT value FROM domains WHERE id = ?1",
        "domains",
        d.domains(),
        wm.domains,
    )?;
    check_pool(
        conn,
        "SELECT value FROM labels WHERE id = ?1",
        "labels",
        d.labels(),
        wm.labels,
    )?;
    check_pool(
        conn,
        "SELECT value FROM addresses WHERE id = ?1",
        "addresses",
        d.addresses(),
        wm.addresses,
    )?;
    let sets = d.label_sets();
    if wm.label_sets > 0 {
        if sets.len() < wm.label_sets {
            return Err(invalid(format!(
                "model has {} label sets but the database already has {}",
                sets.len(),
                wm.label_sets
            )));
        }
        let last = wm.label_sets - 1;
        let blob: Option<Vec<u8>> = conn
            .prepare_cached("SELECT members FROM label_sets WHERE id = ?1")?
            .query_row([last], |r| r.get(0))
            .optional()?;
        if blob != Some(encode_members(sets.get(last))) {
            return Err(invalid(format!(
                "label set id {last} differs between the model and the database"
            )));
        }
    }
    Ok(())
}

/// Label-set members as little-endian `u32`s.
pub(crate) fn encode_members(members: &[u32]) -> Vec<u8> {
    members.iter().flat_map(|m| m.to_le_bytes()).collect()
}

/// Writes the pool entries from `from` on. A value longer than `max` bytes is
/// refused (`InvalidInput`): `load_model` caps every value with the same limit,
/// a database must never hold what it cannot read back, and a longer value would
/// only fail inside SQLite with a raw `SQLITE_TOOBIG` (BUG-5, see
/// [`MAX_TEXT_BYTES`]).
fn write_pool(
    conn: &Connection,
    sql: &str,
    what: &str,
    pool: &StrPool,
    from: u32,
    max: usize,
) -> Result<(), StoreError> {
    if from >= pool.len() {
        return Ok(());
    }
    let mut st = conn.prepare_cached(sql)?;
    for id in from..pool.len() {
        let value = pool.get(id);
        check_len(what, id, value, max)?;
        st.execute((id, value))?;
    }
    Ok(())
}

fn check_len(what: &str, id: u32, value: &str, max: usize) -> Result<(), StoreError> {
    if value.len() > max {
        return Err(invalid(format!(
            "{what} id {id} is {} bytes, above the {max}-byte limit",
            value.len()
        )));
    }
    Ok(())
}

/// Writes every dictionary entry above the watermarks and the pending display
/// names of already-persisted addresses. Output: the watermarks to install
/// after the transaction commits.
fn write_dicts(
    conn: &Connection,
    d: &Dictionaries,
    wm: &Watermarks,
) -> Result<Watermarks, StoreError> {
    write_pool(
        conn,
        "INSERT INTO names (id, value) VALUES (?1, ?2)",
        "name",
        d.names(),
        wm.names,
        MAX_TEXT_BYTES,
    )?;
    write_pool(
        conn,
        "INSERT INTO domains (id, value) VALUES (?1, ?2)",
        "domain",
        d.domains(),
        wm.domains,
        MAX_ADDR_BYTES,
    )?;
    write_pool(
        conn,
        "INSERT INTO labels (id, value) VALUES (?1, ?2)",
        "label",
        d.labels(),
        wm.labels,
        MAX_TEXT_BYTES,
    )?;
    let hosts = d.hosts();
    // Hosts persisted without a domain that the model has linked since (QA-3),
    // then the new hosts; what is still unlinked is remembered for the next write.
    let mut unlinked = Vec::new();
    if !wm.unlinked_hosts.is_empty() {
        let mut st = conn.prepare_cached("UPDATE hosts SET domain_id = ?1 WHERE id = ?2")?;
        for &h in &wm.unlinked_hosts {
            let domain = if h < hosts.len() { d.host_domain(h) } else { 0 };
            if domain == 0 {
                unlinked.push(h);
            } else {
                st.execute((domain, h))?;
            }
        }
    }
    if wm.hosts < hosts.len() {
        let mut st =
            conn.prepare_cached("INSERT INTO hosts (id, value, domain_id) VALUES (?1, ?2, ?3)")?;
        for id in wm.hosts..hosts.len() {
            let value = hosts.get(id);
            check_len("host", id, value, MAX_ADDR_BYTES)?;
            let domain = d.host_domain(id);
            st.execute((id, value, domain))?;
            if domain == 0 {
                unlinked.push(id);
            }
        }
    }
    let addrs = d.addresses();
    if wm.addresses < addrs.len() {
        let mut st = conn.prepare_cached(
            "INSERT INTO addresses (id, value, name_id, host_id, domain_id) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for id in wm.addresses..addrs.len() {
            let value = addrs.get(id);
            check_len("address", id, value, MAX_ADDR_BYTES)?;
            st.execute((
                id,
                value,
                d.addr_name(id),
                d.addr_host(id),
                d.addr_domain(id),
            ))?;
        }
    }
    // Display names that arrived after their address was persisted.
    let log = d.addr_name_dirty();
    let seen = match wm.dirty_seen.get() {
        s if s > log.len() => 0, // log drained by the caller (or another model)
        s => s,
    };
    if seen < log.len() {
        let mut st = conn.prepare_cached("UPDATE addresses SET name_id = ?1 WHERE id = ?2")?;
        for &a in &log[seen..] {
            if a < wm.addresses {
                st.execute((d.addr_name(a), a))?;
            }
        }
    }
    let sets = d.label_sets();
    if wm.label_sets < sets.len() {
        let mut st = conn.prepare_cached("INSERT INTO label_sets (id, members) VALUES (?1, ?2)")?;
        let mut blob = Vec::new();
        for id in wm.label_sets..sets.len() {
            let members = sets.get(id);
            if members.len() > MAX_LABEL_SET_MEMBERS {
                return Err(invalid(format!(
                    "label set id {id} has {} members, above the {MAX_LABEL_SET_MEMBERS}-member limit",
                    members.len()
                )));
            }
            blob.clear();
            blob.extend(members.iter().flat_map(|m| m.to_le_bytes()));
            st.execute((id, blob.as_slice()))?;
        }
    }
    Ok(Watermarks {
        names: d.names().len(),
        hosts: hosts.len(),
        domains: d.domains().len(),
        labels: d.labels().len(),
        addresses: addrs.len(),
        label_sets: sets.len(),
        dirty_seen: Cell::new(log.len()),
        unlinked_hosts: unlinked,
    })
}

/// Upserts the given rows (tombstoned rows are skipped) and their attachment
/// summaries. With `sync_attachments`, a row without summary also deletes any
/// persisted one. Output: rows written.
fn write_rows(
    conn: &Connection,
    model: &Model,
    rows: impl Iterator<Item = u32>,
    sync_attachments: bool,
) -> Result<u32, StoreError> {
    let c = model.columns();
    let (src, uid, gm, size, day, flags, labels, party) = (
        c.src(),
        c.uid(),
        c.gm_msgid(),
        c.size(),
        c.day(),
        c.flags(),
        c.labels(),
        c.sender(),
    );
    let mut msg = conn.prepare_cached(UPSERT_MESSAGE)?;
    let mut att = conn.prepare_cached(UPSERT_ATTACHMENT)?;
    let mut del = if sync_attachments {
        Some(conn.prepare_cached(DELETE_ATTACHMENT)?)
    } else {
        None
    };
    let mut n = 0u32;
    for r in rows {
        let i = r as usize;
        let f = flags[i];
        if f & Flags::TOMBSTONE != 0 {
            continue;
        }
        msg.execute((
            src[i],
            uid[i],
            gm[i] as i64, // u64 bit-cast (fragile point 11)
            size[i],
            day[i],
            f & !Flags::TOMBSTONE,
            labels[i],
            party[i],
        ))?;
        match model.attachments(r) {
            Some(s) if !s.is_empty() => {
                att.execute((
                    src[i], uid[i], s.count[0], s.bytes[0], s.count[1], s.bytes[1], s.count[2],
                    s.bytes[2], s.count[3], s.bytes[3],
                ))?;
            }
            _ => {
                if let Some(d) = &mut del {
                    d.execute((src[i], uid[i]))?;
                }
            }
        }
        n += 1;
    }
    Ok(n)
}

pub(crate) fn persist_rows(
    store: &mut Store,
    model: &Model,
    rows: Range<u32>,
) -> Result<SaveStats, StoreError> {
    let start = Instant::now();
    check_range(model, &rows)?;
    check_model(&store.conn, model.dict(), &store.wm)?;
    let mut stats = SaveStats::default();
    let mut lo = rows.start;
    loop {
        let hi = rows.end.min(lo.saturating_add(BATCH_ROWS));
        let tx = store
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let wm = write_dicts(&tx, model.dict(), &store.wm)?;
        stats.rows += write_rows(&tx, model, lo..hi, false)?;
        tx.commit()?;
        store.wm = wm;
        stats.transactions += 1;
        lo = hi;
        if lo >= rows.end {
            break;
        }
    }
    stats.elapsed_ms = start.elapsed().as_millis() as u64;
    Ok(stats)
}

/// `persist_chunk` with a hook run just before `COMMIT` (crash simulation in tests).
pub(crate) fn persist_chunk_with(
    store: &mut Store,
    model: &Model,
    rows: Range<u32>,
    mailbox: u16,
    uid_lo: u32,
    bytes: u64,
    before_commit: impl FnOnce() -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    check_range(model, &rows)?;
    let bytes =
        i64::try_from(bytes).map_err(|_| invalid(format!("chunk bytes {bytes} too large")))?;
    check_model(&store.conn, model.dict(), &store.wm)?;
    let tx = store
        .conn
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    let wm = write_dicts(&tx, model.dict(), &store.wm)?;
    let fetched = write_rows(&tx, model, rows, false)?;
    let updated = tx
        .prepare_cached(
            "UPDATE scan_chunks SET state = 1, fetched = ?1, bytes = ?2, updated_at = ?3 \
             WHERE mailbox_id = ?4 AND uid_lo = ?5",
        )?
        .execute((fetched, bytes, db::now_secs(), mailbox, uid_lo))?;
    if updated == 0 {
        // `tx` is dropped here: rows and dictionaries are rolled back.
        return Err(invalid(format!(
            "scan chunk (mailbox {mailbox}, uid_lo {uid_lo}) is not planned"
        )));
    }
    before_commit()?;
    tx.commit()?;
    store.wm = wm;
    Ok(())
}

pub(crate) fn persist_updates(
    store: &mut Store,
    model: &Model,
    rows: &[u32],
) -> Result<(), StoreError> {
    if let Some(&bad) = rows.iter().find(|&&r| r >= model.len()) {
        return Err(invalid(format!(
            "row {bad} outside model of {} rows",
            model.len()
        )));
    }
    check_model(&store.conn, model.dict(), &store.wm)?;
    let mut batches = rows.chunks(BATCH_ROWS as usize).peekable();
    if batches.peek().is_none() {
        // Still persist new dictionary entries / display names.
        let tx = store
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let wm = write_dicts(&tx, model.dict(), &store.wm)?;
        tx.commit()?;
        store.wm = wm;
        return Ok(());
    }
    for batch in batches {
        let tx = store
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let wm = write_dicts(&tx, model.dict(), &store.wm)?;
        write_rows(&tx, model, batch.iter().copied(), true)?;
        tx.commit()?;
        store.wm = wm;
    }
    Ok(())
}

pub(crate) fn delete_messages(store: &mut Store, keys: &[(u16, u32)]) -> Result<u32, StoreError> {
    let mut deleted = 0u32;
    for batch in keys.chunks(BATCH_ROWS as usize) {
        let tx = store
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut msg = tx.prepare_cached(DELETE_MESSAGE)?;
            let mut att = tx.prepare_cached(DELETE_ATTACHMENT)?;
            for &(mailbox, uid) in batch {
                att.execute((mailbox, uid))?;
                deleted += msg.execute((mailbox, uid))? as u32;
            }
        }
        tx.commit()?;
    }
    Ok(deleted)
}

/// `PRAGMA wal_checkpoint(TRUNCATE)` (fragile point 12).
pub(crate) fn checkpoint(conn: &Connection) -> Result<(), StoreError> {
    // Returns (busy, log frames, checkpointed frames); a busy checkpoint is not an error.
    let _: (i64, i64, i64) = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
    })?;
    Ok(())
}

pub(crate) fn save_model(store: &mut Store, model: &Model) -> Result<SaveStats, StoreError> {
    let start = Instant::now();
    let mut stats = persist_rows(store, model, 0..model.len())?;
    checkpoint(&store.conn)?;
    stats.elapsed_ms = start.elapsed().as_millis() as u64;
    Ok(stats)
}

pub(crate) fn clear_model(store: &mut Store) -> Result<(), StoreError> {
    let tx = store
        .conn
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "DELETE FROM messages; DELETE FROM attachments; DELETE FROM names; DELETE FROM hosts;
         DELETE FROM domains; DELETE FROM labels; DELETE FROM addresses; DELETE FROM label_sets;
         DELETE FROM scan_chunks;
         UPDATE mailboxes SET uidnext = NULL, highest_modseq = NULL, max_uid = 0,
           exists_count = NULL, last_full_scan_at = NULL, last_sync_at = NULL;",
    )?;
    tx.commit()?;
    store.wm = Watermarks::default();
    checkpoint(&store.conn)
}

impl Store {
    /// Folds the WAL into the main file and truncates it (`PRAGMA wal_checkpoint(TRUNCATE)`). A checkpoint
    /// that cannot finish because a reader holds the log is not an error.
    ///
    /// # Errors
    /// `Sqlite`.
    pub fn checkpoint(&mut self) -> Result<(), StoreError> {
        checkpoint(&self.conn)
    }

    /// Persists rows `rows` of `model` (plus every new dictionary entry) in
    /// transactions of at most [`BATCH_ROWS`] rows.
    ///
    /// Rows are upserted on `(mailbox_id, uid)` (idempotent re-scan); rows flagged
    /// `TOMBSTONE` are skipped. An empty range still persists new dictionary
    /// entries in one transaction.
    ///
    /// # Errors
    /// `InvalidInput` when the range exceeds the model or the model's dictionaries
    /// do not extend the persisted ones; `Sqlite`. Batches committed before an
    /// error stay committed.
    pub fn persist_rows(
        &mut self,
        model: &Model,
        rows: Range<u32>,
    ) -> Result<SaveStats, StoreError> {
        persist_rows(self, model, rows)
    }

    /// Persists rows `rows` **and** marks scan chunk `(mailbox, uid_lo)` done
    /// (`fetched` = rows written, `bytes`) in ONE transaction (fragile point 5):
    /// after a crash either both or neither are on disk.
    ///
    /// # Errors
    /// `InvalidInput` (bad range, foreign model, `bytes > i64::MAX`, chunk not
    /// planned — nothing is written in that case); `Sqlite`.
    pub fn persist_chunk(
        &mut self,
        model: &Model,
        rows: Range<u32>,
        mailbox: u16,
        uid_lo: u32,
        bytes: u64,
    ) -> Result<(), StoreError> {
        persist_chunk_with(self, model, rows, mailbox, uid_lo, bytes, || Ok(()))
    }

    /// Re-persists the flags, label set and attachment summary of `rows` (and new
    /// dictionary entries). A row without attachment summary deletes any
    /// persisted one. Rows not yet persisted are inserted; tombstoned rows are
    /// skipped (use [`Store::delete_messages`]).
    ///
    /// # Errors
    /// `InvalidInput` (row id out of range, foreign model); `Sqlite`.
    pub fn persist_updates(&mut self, model: &Model, rows: &[u32]) -> Result<(), StoreError> {
        persist_updates(self, model, rows)
    }

    /// Deletes messages (and their attachment summaries) by `(mailbox, uid)`.
    /// Output: number of messages actually deleted. Dictionaries are kept.
    ///
    /// # Errors
    /// `Sqlite`.
    pub fn delete_messages(&mut self, keys: &[(u16, u32)]) -> Result<u32, StoreError> {
        delete_messages(self, keys)
    }

    /// Persists the whole model (demo), then checkpoints the WAL
    /// (`wal_checkpoint(TRUNCATE)`, fragile point 12).
    ///
    /// The database must be empty or hold a prefix of this model's dictionaries
    /// (see [`Store::clear_model`] to replace a different model).
    ///
    /// # Errors
    /// Same as [`Store::persist_rows`].
    pub fn save_model(&mut self, model: &Model) -> Result<SaveStats, StoreError> {
        save_model(self, model)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use whosmailing_model::{DemoConfig, generate};

    fn demo(count: u32) -> Model {
        generate(&DemoConfig {
            count,
            seed: 11,
            ..DemoConfig::default()
        })
    }

    fn chunk_state(store: &Store, uid_lo: u32) -> i64 {
        store
            .conn
            .query_row(
                "SELECT state FROM scan_chunks WHERE mailbox_id = 0 AND uid_lo = ?1",
                [uid_lo],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// Simulated crash: the transaction is dropped (unwinding) just before COMMIT.
    /// After reopening the file, rows are absent and the chunk is still pending.
    #[test]
    fn persist_chunk_crash_leaves_chunk_pending() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("crash.db");
        let model = demo(3_000);
        {
            let mut store = Store::open(&path).unwrap();
            let acc = store.ensure_account("a@x.com").unwrap();
            let mb = store.ensure_mailbox(acc, "INBOX", 7).unwrap();
            assert_eq!(mb, 0);
            store
                .plan_chunks(0, 7, &[(1, 1000), (1001, 2000), (2001, 3000)])
                .unwrap();
            store.persist_chunk(&model, 0..1000, 0, 1, 10).unwrap();

            let crash = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = persist_chunk_with(&mut store, &model, 1000..2000, 0, 1001, 20, || {
                    panic!("simulated crash before COMMIT")
                });
            }));
            assert!(crash.is_err());
            // Same connection: rolled back, watermarks unchanged.
            assert_eq!(store.message_count().unwrap(), 1000);
            assert_eq!(chunk_state(&store, 1001), 0);

            // Error before COMMIT (e.g. I/O failure) behaves the same.
            let err = persist_chunk_with(&mut store, &model, 1000..2000, 0, 1001, 20, || {
                Err(StoreError::Corrupt("injected".into()))
            });
            assert!(err.is_err());
            assert_eq!(store.message_count().unwrap(), 1000);
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.message_count().unwrap(), 1000);
        assert_eq!(chunk_state(&store, 1), 1);
        assert_eq!(chunk_state(&store, 1001), 0);
        assert_eq!(
            store.pending_chunks(0).unwrap(),
            vec![(1001, 2000), (2001, 3000)]
        );
        // Resume: redo the chunk, then everything reloads.
        let mut store = store;
        store
            .persist_chunk(&model, 1000..2000, 0, 1001, 20)
            .unwrap();
        store
            .persist_chunk(&model, 2000..3000, 0, 2001, 30)
            .unwrap();
        assert!(store.pending_chunks(0).unwrap().is_empty());
        assert_eq!(store.load_model().unwrap(), model);
    }

    #[test]
    fn foreign_model_is_rejected() {
        let mut store = Store::open_in_memory().unwrap();
        store.save_model(&demo(500)).unwrap();
        let other = generate(&DemoConfig {
            count: 500,
            seed: 99,
            ..DemoConfig::default()
        });
        assert!(matches!(
            store.save_model(&other),
            Err(StoreError::InvalidInput(_))
        ));
        store.clear_model().unwrap();
        store.save_model(&other).unwrap();
        assert_eq!(store.load_model().unwrap(), other);
    }

    #[test]
    fn bad_ranges_are_rejected() {
        let mut store = Store::open_in_memory().unwrap();
        let m = demo(10);
        assert!(store.persist_rows(&m, 0..11).is_err());
        #[allow(clippy::reversed_empty_ranges)]
        let reversed = 5..2;
        assert!(store.persist_rows(&m, reversed).is_err());
        assert!(store.persist_updates(&m, &[10]).is_err());
        assert!(store.persist_chunk(&m, 0..5, 0, 1, u64::MAX).is_err());
        assert_eq!(store.message_count().unwrap(), 0);
    }
}
