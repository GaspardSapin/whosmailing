//! F6: reads outside open/load (`pending_chunks`, `trash_move_items`, ...) do not trust the
//! b-trees they walk: keys must be strictly increasing, so a damaged file that replays cells
//! is `Corrupt` instead of an endless or duplicated list. (That every read also runs under the
//! time budget is a unit test, `harden::tests::every_public_read_runs_under_the_budget`.)
//!
//! The files are forged the way `hardening.rs` forges `messages`: a structurally valid leaf
//! whose cell pointers or key bytes are rewritten, which `quick_check` cannot see.

use std::path::{Path, PathBuf};

use rusqlite::Connection;
use whosmailing_store::{ItemState, Store, StoreError, TrashMoveItem};

fn be16(d: &[u8], at: usize) -> usize {
    usize::from(u16::from_be_bytes([d[at], d[at + 1]]))
}

/// A closed database with six pending chunks of mailbox 0 (`uid_lo` 10, 20, ... 60) and one
/// trash move batch of five items (uids 10, 20, ... 50). Returns the directory guard, the path
/// and the batch id.
fn db_with_chunks_and_batch() -> (tempfile::TempDir, PathBuf, i64) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f6.db");
    let mut store = Store::open(&path).unwrap();
    let acc = store.ensure_account("a@x.example").unwrap();
    let mb = store.ensure_mailbox(acc, "INBOX", 7).unwrap();
    assert_eq!(mb, 0);
    let ranges: Vec<(u32, u32)> = (1..=6).map(|i| (i * 10, i * 10 + 5)).collect();
    store.plan_chunks(mb, 7, &ranges).unwrap();
    let items: Vec<TrashMoveItem> = (1..=5)
        .map(|i| TrashMoveItem {
            mailbox: 0,
            uid: i * 10,
            gm_msgid: 0,
            size: 100,
        })
        .collect();
    let batch = store.create_trash_plan(acc, "{}", &items).unwrap();
    // Honest data reads back in order.
    assert_eq!(store.pending_chunks(mb).unwrap(), ranges);
    let read = store.trash_move_items(batch).unwrap();
    assert_eq!(
        read.iter().map(|(i, _)| i.uid).collect::<Vec<_>>(),
        vec![10, 20, 30, 40, 50]
    );
    assert!(read.iter().all(|(_, s)| *s == ItemState::Queued));
    drop(store);
    (dir, path, batch)
}

/// Page size and root page of `table`; also turns the closed file into a rollback-journal
/// database (one file, no `-wal`).
fn page_size_and_root(path: &Path, table: &str) -> (usize, usize) {
    let conn = Connection::open(path).unwrap();
    let _mode: String = conn
        .query_row("PRAGMA journal_mode = DELETE", [], |r| r.get(0))
        .unwrap();
    let ps: i64 = conn
        .query_row("PRAGMA page_size", [], |r| r.get(0))
        .unwrap();
    let root: i64 = conn
        .query_row(
            "SELECT rootpage FROM sqlite_schema WHERE name = ?1",
            [table],
            |r| r.get(0),
        )
        .unwrap();
    (ps as usize, root as usize)
}

/// Offsets of the cells of the single leaf that is the root of `table`, in pointer order.
fn leaf_cells(d: &[u8], ps: usize, root: usize) -> (usize, Vec<usize>) {
    let l = (root - 1) * ps;
    assert_eq!(d[l], 0x0A, "the table fits one leaf page");
    (
        l,
        (0..be16(d, l + 3))
            .map(|i| l + be16(d, l + 8 + 2 * i))
            .collect(),
    )
}

fn assert_corrupt<T: std::fmt::Debug>(r: Result<T, StoreError>, what: &str) -> String {
    match r {
        Err(StoreError::Corrupt(msg)) => msg,
        other => panic!("{what}: expected Corrupt, got {other:?}"),
    }
}

/// Swaps the first two cell pointers of `table`'s only leaf: the keys now come back out of
/// order, which `quick_check` does not compare.
fn swap_first_two_cells(path: &Path, table: &str) {
    let (ps, root) = page_size_and_root(path, table);
    let mut d = std::fs::read(path).unwrap();
    let l = (root - 1) * ps;
    assert_eq!(d[l], 0x0A, "{table} fits one leaf page");
    let first: [u8; 2] = d[l + 8..l + 10].try_into().unwrap();
    let second: [u8; 2] = d[l + 10..l + 12].try_into().unwrap();
    d[l + 8..l + 10].copy_from_slice(&second);
    d[l + 10..l + 12].copy_from_slice(&first);
    std::fs::write(path, &d).unwrap();
}

#[test]
fn out_of_order_scan_chunks_are_corrupt() {
    let (_dir, path, _) = db_with_chunks_and_batch();
    swap_first_two_cells(&path, "scan_chunks");
    let store = Store::open(&path).expect("structurally valid: quick_check passes");
    let msg = assert_corrupt(store.pending_chunks(0), "swapped chunk cells");
    assert!(
        msg.contains("scan_chunks") && msg.contains("out of order"),
        "{msg}"
    );
    // The damage is confined to the one read: the rest of the store still answers.
    assert_eq!(store.message_count().unwrap(), 0);
}

#[test]
fn repeated_scan_chunk_key_is_corrupt() {
    let (_dir, path, _) = db_with_chunks_and_batch();
    let (ps, root) = page_size_and_root(&path, "scan_chunks");
    let mut d = std::fs::read(&path).unwrap();
    let (_, cells) = leaf_cells(&d, ps, root);
    // WITHOUT ROWID: the key columns come first. Record: payload length, header size, serial
    // types (mailbox 0 = constant 0, uid_lo and uidvalidity one-byte integers), then `uid_lo`.
    let uid_lo_at = |d: &[u8], c: usize| {
        assert_eq!(&d[c + 2..c + 5], &[8, 1, 1], "layout of a scan_chunks cell");
        c + 1 + usize::from(d[c + 1])
    };
    let (a, b) = (uid_lo_at(&d, cells[1]), uid_lo_at(&d, cells[2]));
    d[b] = d[a]; // the third chunk now repeats the key of the second
    std::fs::write(&path, &d).unwrap();
    let store = Store::open(&path).expect("no structural damage");
    let msg = assert_corrupt(store.pending_chunks(0), "repeated chunk key");
    assert!(msg.contains("repeated or out of order"), "{msg}");
}

#[test]
fn out_of_order_trash_items_are_corrupt() {
    let (_dir, path, batch) = db_with_chunks_and_batch();
    swap_first_two_cells(&path, "purgatory_items");
    let store = Store::open(&path).expect("structurally valid: quick_check passes");
    let msg = assert_corrupt(store.trash_move_items(batch), "swapped item cells");
    assert!(
        msg.contains("purgatory_items") && msg.contains("out of order"),
        "{msg}"
    );
    // The batch state is a different table and still reads.
    store.trash_move_batch_state(batch).unwrap();
}

#[test]
fn repeated_trash_item_key_is_corrupt() {
    let (_dir, path, batch) = db_with_chunks_and_batch();
    let (ps, root) = page_size_and_root(&path, "purgatory_items");
    let mut d = std::fs::read(&path).unwrap();
    let (_, cells) = leaf_cells(&d, ps, root);
    // Record: batch 1 = constant 1, mailbox 0 = constant 0, uid one byte, then its byte.
    let uid_at = |d: &[u8], c: usize| {
        assert_eq!(
            &d[c + 2..c + 5],
            &[9, 8, 1],
            "layout of a purgatory_items cell"
        );
        c + 1 + usize::from(d[c + 1])
    };
    let (a, b) = (uid_at(&d, cells[2]), uid_at(&d, cells[3]));
    d[b] = d[a];
    std::fs::write(&path, &d).unwrap();
    let store = Store::open(&path).expect("no structural damage");
    let msg = assert_corrupt(store.trash_move_items(batch), "repeated item key");
    assert!(msg.contains("repeated or out of order"), "{msg}");
}
