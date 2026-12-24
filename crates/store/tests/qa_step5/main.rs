//! QA step 5, store: what the sync leaves in a database and what a hostile file may do to the sync reads, written
//! from spec 05 sections 8.1 to 8.3 and invariants I18 to I20. The developer suite (`sync_state.rs`) proves the
//! round trips; this one forges every sync column with out-of-range values, pushes the store calls to their
//! limits (duplicate and foreign keys, a very large key list, repeated updates) and checks that time grows
//! linearly with the number of keys.
//!
//! Hostile databases are written with `rusqlite` directly, the way another program or a damaged disk would.

#[path = "../common/mod.rs"]
mod common;

use std::time::{Duration, Instant};

use whosmailing_model::{DemoConfig, Flags, Model, generate};
use whosmailing_store::{MailboxState, Store, StoreError};

const MAX_MODSEQ: u64 = (1 << 53) - 1;

fn demo(count: u32) -> Model {
    generate(&DemoConfig {
        count,
        seed: 33,
        ..DemoConfig::default()
    })
}

fn keys_of(model: &Model, rows: impl Iterator<Item = usize>) -> Vec<(u16, u32)> {
    let c = model.columns();
    rows.map(|r| (c.src()[r], c.uid()[r])).collect()
}

fn toggle(model: &mut Model, row: u32, bit: u16) {
    let on = model.columns().flags()[row as usize] & bit != 0;
    if on {
        model.set_flags(row, 0, bit).unwrap();
    } else {
        model.set_flags(row, bit, 0).unwrap();
    }
}

fn fresh(name: &str) -> (tempfile::TempDir, std::path::PathBuf, u16) {
    let (dir, path) = common::temp_db(name);
    let mut store = Store::open(&path).unwrap();
    let account = store.ensure_account("me@gmail.com").unwrap();
    let mb = store
        .ensure_mailbox(account, "[Gmail]/All Mail", 5)
        .unwrap();
    (dir, path, mb)
}

fn digest(path: &std::path::Path) -> Vec<u8> {
    // The main file only: a refused open must not even touch it (WAL side files may exist).
    std::fs::read(path).unwrap()
}

// ---------------------------------------------------------------------------------------------------------------
// Forged sync columns: every one is Corrupt (never a panic, never a wrapped number) and refusing leaves the file
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn every_forged_sync_column_is_a_typed_error_never_a_panic_or_a_silent_wrap() {
    let forged: &[(&str, &str)] = &[
        ("highest_modseq", "-1"),
        ("highest_modseq", "-9223372036854775808"),
        ("highest_modseq", "'abc'"),
        ("highest_modseq", "1.5"),
        ("uidnext", "-1"),
        ("uidnext", "0"),
        ("uidnext", "4294967296"),
        ("uidnext", "'x'"),
        ("exists_count", "-1"),
        ("exists_count", "4294967296"),
        ("exists_count", "9223372036854775807"),
        ("exists_count", "'many'"),
        ("max_uid", "-1"),
        ("max_uid", "4294967296"),
        ("last_sync_at", "'yesterday'"),
        ("last_full_scan_at", "'yesterday'"),
        ("uidvalidity", "-3"),
        ("uidvalidity", "4294967296"),
    ];
    for (column, value) in forged {
        let (_dir, path, mb) = fresh("forged.db");
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(&format!("UPDATE mailboxes SET {column} = {value}"))
                .unwrap();
        }
        let before = digest(&path);
        // None of these may panic; each is Corrupt (or, for a value that is merely unusual, a sane read).
        let outcome = std::panic::catch_unwind(|| {
            let store = Store::open(&path)?;
            let state = store.mailbox_state(mb);
            let list = store.list_mailboxes();
            let chunks = store.chunk_summary(mb);
            Ok::<_, StoreError>((state.err(), list.err(), chunks.err()))
        });
        let outcome = outcome.unwrap_or_else(|_| panic!("{column}={value}: the store panicked"));
        match outcome {
            Err(e) => {
                assert!(
                    matches!(e, StoreError::Corrupt(_)),
                    "{column}={value}: open refused with {e:?}"
                );
                assert_eq!(
                    digest(&path),
                    before,
                    "{column}={value}: a refused file stays byte-identical"
                );
            }
            Ok((state, list, _)) => {
                for e in [state, list].into_iter().flatten() {
                    assert!(
                        matches!(e, StoreError::Corrupt(_)),
                        "{column}={value}: {e:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_base_above_the_wire_maximum_that_the_store_accepts_must_read_back_as_written_or_be_refused_at_write()
 {
    // `set_mailbox_state` stores the base as an i64. A value above i64::MAX would wrap to a negative number, which
    // `mailbox_state` then reports as Corrupt: a write that makes the database unreadable.
    let (_dir, path, mb) = fresh("wrap.db");
    let mut store = Store::open(&path).unwrap();
    for value in [
        MAX_MODSEQ,
        MAX_MODSEQ + 1,
        i64::MAX as u64,
        i64::MAX as u64 + 1,
        u64::MAX,
    ] {
        let mut st: MailboxState = store.mailbox_state(mb).unwrap();
        st.highest_modseq = Some(value);
        match store.set_mailbox_state(mb, &st) {
            Err(e) => assert!(
                matches!(e, StoreError::InvalidInput(_)),
                "{value}: refused with the wrong error {e:?}"
            ),
            Ok(()) => {
                let read = store.mailbox_state(mb);
                assert_eq!(
                    read.as_ref().map(|s| s.highest_modseq).ok().flatten(),
                    Some(value),
                    "{value}: written, so it must read back (got {read:?}); the list of mailboxes must still work: {:?}",
                    store.list_mailboxes().map(|l| l.len())
                );
            }
        }
        // Whatever happened, the database is still usable for the next account listing.
        assert!(
            store.list_mailboxes().is_ok(),
            "{value}: the mailbox list broke"
        );
        assert!(store.list_accounts().is_ok());
    }
}

// ---------------------------------------------------------------------------------------------------------------
// delete_messages and persist_updates at their limits (I18, I20, I22)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn delete_messages_edge_cases_never_delete_a_stranger_and_count_only_real_deletions() {
    let model = demo(300);
    let (_dir, path) = common::temp_db("del.db");
    let mut store = Store::open(&path).unwrap();
    store.save_model(&model).unwrap();
    // Nothing.
    assert_eq!(store.delete_messages(&[]).unwrap(), 0);
    let all = keys_of(&model, 0..300);
    // Foreign mailbox ids and uid 0 / u32::MAX that no row holds.
    let strangers = [
        (u16::MAX, 1),
        (0, 0),
        (0, u32::MAX),
        (7, all[0].1),
        (all[0].0, u32::MAX - 1),
    ];
    assert_eq!(store.delete_messages(&strangers).unwrap(), 0);
    assert_eq!(store.load_model().unwrap().len(), 300);
    // The same key five times deletes one row and reports one.
    let key = all[10];
    assert_eq!(store.delete_messages(&[key; 5]).unwrap(), 1);
    assert_eq!(store.load_model().unwrap().len(), 299);
    // The same key again: nothing left.
    assert_eq!(store.delete_messages(&[key]).unwrap(), 0);
    // Real keys mixed with strangers and duplicates: exactly the distinct real ones count.
    let mut mixed: Vec<(u16, u32)> = all[20..30].to_vec();
    mixed.extend_from_slice(&all[20..25]);
    mixed.extend_from_slice(&strangers);
    assert_eq!(store.delete_messages(&mixed).unwrap(), 10);
    assert_eq!(store.load_model().unwrap().len(), 289);
}

#[test]
fn a_huge_key_list_is_handled_in_batches_and_time_is_linear() {
    let model = demo(60_000);
    let mut results = Vec::new();
    for n in [10_000_usize, 40_000] {
        let (_dir, path) = common::temp_db("big.db");
        let mut store = Store::open(&path).unwrap();
        store.save_model(&model).unwrap();
        // Keys that exist, interleaved with keys that do not.
        let mut keys = keys_of(&model, 0..n);
        keys.extend((0..n as u32).map(|i| (0_u16, 4_000_000_000 + i)));
        let started = Instant::now();
        let deleted = store.delete_messages(&keys).unwrap();
        results.push(started.elapsed());
        assert_eq!(deleted as usize, n);
        assert_eq!(store.load_model().unwrap().len(), (60_000 - n) as u32);
    }
    let ratio = results[1].as_secs_f64() / results[0].as_secs_f64().max(1e-4);
    assert!(
        ratio < 12.0,
        "4x the keys took {ratio:.1}x the time ({:?} -> {:?})",
        results[0],
        results[1]
    );
    let _ = Duration::ZERO;
}

#[test]
fn persist_updates_edge_cases_and_idempotence() {
    let mut model = demo(500);
    let (_dir, path) = common::temp_db("upd.db");
    let mut store = Store::open(&path).unwrap();
    store.save_model(&model).unwrap();
    // Empty list and a row id out of range write nothing and say so.
    store.persist_updates(&model, &[]).unwrap();
    let bad = store.persist_updates(&model, &[0, 499, 500]);
    assert!(matches!(bad, Err(StoreError::InvalidInput(_))), "{bad:?}");
    assert!(matches!(
        store.persist_updates(&model, &[u32::MAX]),
        Err(StoreError::InvalidInput(_))
    ));
    let untouched = store.load_model().unwrap();
    common::assert_same_data(&untouched, &model);

    // A real change, listed twice and in descending order: applied once, correctly.
    toggle(&mut model, 7, Flags::SEEN);
    toggle(&mut model, 3, Flags::FLAGGED);
    store.persist_updates(&model, &[7, 3, 7, 3]).unwrap();
    let once = store.load_model().unwrap();
    common::assert_same_data(&once, &model);
    // Idempotent: again, same bytes of data.
    store.persist_updates(&model, &[3, 7]).unwrap();
    common::assert_same_data(&store.load_model().unwrap(), &model);
}

#[test]
fn a_tombstoned_row_is_never_resurrected_or_rewritten_by_an_update_batch() {
    let mut model = demo(200);
    let (_dir, path) = common::temp_db("tomb.db");
    let mut store = Store::open(&path).unwrap();
    store.save_model(&model).unwrap();
    let (src, uid) = {
        let c = model.columns();
        (c.src()[5], c.uid()[5])
    };
    model.tombstone(5).unwrap();
    toggle(&mut model, 6, Flags::SEEN);
    store.persist_updates(&model, &[5, 6]).unwrap();
    let loaded = store.load_model().unwrap();
    assert_eq!(
        loaded.len(),
        200,
        "a tombstone is memory only: the row stays until delete_messages"
    );
    assert_eq!(store.delete_messages(&[(src, uid)]).unwrap(), 1);
    assert_eq!(store.load_model().unwrap().len(), 199);
    assert!(store.load_model().unwrap().find_row(src, uid).is_none());
}

// ---------------------------------------------------------------------------------------------------------------
// The commit of a sync: one statement, every other column kept
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_state_write_changes_exactly_the_columns_it_names_and_survives_many_rewrites() {
    let (_dir, path, mb) = fresh("commit.db");
    let mut store = Store::open(&path).unwrap();
    let mut st = store.mailbox_state(mb).unwrap();
    st.highest_modseq = Some(10);
    st.last_full_scan_at = Some(1_700_000_000);
    st.uidnext = Some(100);
    st.exists_count = Some(90);
    st.max_uid = 99;
    store.set_mailbox_state(mb, &st).unwrap();
    let scan_chunks_before = {
        store
            .plan_chunks(mb, st.uidvalidity, &[(1, 50), (51, 99)])
            .unwrap();
        store.chunk_summary(mb).unwrap()
    };
    for round in 1..=200_u64 {
        let mut next = store.mailbox_state(mb).unwrap();
        next.highest_modseq = Some(10 + round);
        next.last_sync_at = Some(1_700_000_000 + round as i64);
        next.exists_count = Some(90 + round as u32);
        store.set_mailbox_state(mb, &next).unwrap();
        let read = store.mailbox_state(mb).unwrap();
        assert_eq!(read, next);
        assert_eq!(
            read.last_full_scan_at, st.last_full_scan_at,
            "a sync never touches the scan time"
        );
        assert_eq!(read.uidvalidity, st.uidvalidity);
    }
    assert_eq!(store.chunk_summary(mb).unwrap(), scan_chunks_before);
    // A write to an unknown mailbox is NotFound, not a silent success.
    let mut ghost = st.clone();
    ghost.highest_modseq = Some(1);
    assert!(matches!(
        store.set_mailbox_state(mb + 1, &ghost),
        Err(StoreError::NotFound(_))
    ));
}
