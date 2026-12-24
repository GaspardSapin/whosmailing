//! The accounts API of step 3 (spec 03-auth-imap.md section 7): `list_accounts`, `account_by_email`,
//! `account_email`, the bound of 64 accounts and the guarded read of a damaged file.

mod common;

use std::path::Path;

use rusqlite::Connection;
use whosmailing_store::{Store, StoreError};

/// The bound of the spec (`MAX_ACCOUNTS` of `scan_state.rs`).
const BOUND: usize = 64;

fn be16(d: &[u8], at: usize) -> usize {
    usize::from(u16::from_be_bytes([d[at], d[at + 1]]))
}

#[test]
fn list_accounts_is_ordered_by_id_and_matches_the_lookups() {
    let mut s = Store::open_in_memory().unwrap();
    assert!(s.list_accounts().unwrap().is_empty());
    let a = s.ensure_account("me@gmail.com").unwrap();
    let b = s.ensure_account("other@example.com").unwrap();
    assert_eq!(s.ensure_account("me@gmail.com").unwrap(), a, "idempotent");

    let rows = s.list_accounts().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!((rows[0].id, rows[0].email.as_str()), (a, "me@gmail.com"));
    assert_eq!(
        (rows[1].id, rows[1].email.as_str()),
        (b, "other@example.com")
    );
    assert!(rows[0].created_at > 0);
    assert!(rows[0].id < rows[1].id);

    assert_eq!(s.account_by_email("other@example.com").unwrap(), Some(b));
    assert_eq!(s.account_by_email("nobody@example.com").unwrap(), None);
    assert_eq!(s.account_email(a).unwrap(), "me@gmail.com");
    assert!(matches!(
        s.account_email(9999),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn a_new_account_beyond_the_bound_is_refused_and_an_existing_one_still_resolves() {
    let mut s = Store::open_in_memory().unwrap();
    for i in 0..BOUND {
        s.ensure_account(&format!("user{i}@example.com")).unwrap();
    }
    assert_eq!(s.list_accounts().unwrap().len(), BOUND);
    assert!(matches!(
        s.ensure_account("one-too-many@example.com"),
        Err(StoreError::InvalidInput(_))
    ));
    // A known address is not a new account.
    assert!(s.ensure_account("user0@example.com").is_ok());
    assert_eq!(s.list_accounts().unwrap().len(), BOUND);
}

#[test]
fn a_file_with_more_accounts_than_the_bound_is_corrupt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("many.db");
    drop(Store::open(&path).unwrap());
    {
        let conn = Connection::open(&path).unwrap();
        for i in 0..=BOUND {
            conn.execute(
                "INSERT INTO accounts (email, created_at) VALUES (?1, 1)",
                [format!("user{i}@example.com")],
            )
            .unwrap();
        }
    }
    let s = Store::open(&path).expect("structurally valid");
    match s.list_accounts() {
        Err(StoreError::Corrupt(msg)) => assert!(msg.contains("accounts"), "{msg}"),
        other => panic!("expected Corrupt, got {other:?}"),
    }
    // The damage is confined to that one read.
    assert_eq!(s.account_by_email("user0@example.com").unwrap(), Some(1));
}

/// Swaps the first two cell pointers of the `accounts` leaf: the rowids come back out of order, which a
/// forward scan must not trust.
fn swap_first_two_account_cells(path: &Path) {
    let conn = Connection::open(path).unwrap();
    let _mode: String = conn
        .query_row("PRAGMA journal_mode = DELETE", [], |r| r.get(0))
        .unwrap();
    let ps: i64 = conn
        .query_row("PRAGMA page_size", [], |r| r.get(0))
        .unwrap();
    let root: i64 = conn
        .query_row(
            "SELECT rootpage FROM sqlite_schema WHERE name = 'accounts'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    drop(conn);
    let (ps, root) = (ps as usize, root as usize);
    let mut d = std::fs::read(path).unwrap();
    let l = (root - 1) * ps;
    assert_eq!(d[l], 0x0D, "accounts fits one table leaf");
    assert!(be16(&d, l + 3) >= 2);
    let first: [u8; 2] = d[l + 8..l + 10].try_into().unwrap();
    let second: [u8; 2] = d[l + 10..l + 12].try_into().unwrap();
    d[l + 8..l + 10].copy_from_slice(&second);
    d[l + 10..l + 12].copy_from_slice(&first);
    std::fs::write(path, &d).unwrap();
}

#[test]
fn out_of_order_account_rows_are_corrupt_or_refused_at_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("swap.db");
    {
        let mut s = Store::open(&path).unwrap();
        for i in 0..3 {
            s.ensure_account(&format!("user{i}@example.com")).unwrap();
        }
    }
    swap_first_two_account_cells(&path);
    // SQLite's own `quick_check` may already see the unordered rowids at open: both outcomes are
    // `Corrupt`, never a silently wrong list.
    match Store::open(&path) {
        Err(StoreError::Corrupt(_)) => {}
        Ok(s) => match s.list_accounts() {
            Err(StoreError::Corrupt(msg)) => {
                assert!(msg.contains("out of order"), "{msg}");
            }
            other => panic!("expected Corrupt, got {other:?}"),
        },
        Err(other) => panic!("expected Corrupt, got {other:?}"),
    }
}

#[test]
fn reads_work_on_a_read_only_open() {
    let (_dir, path) = common::temp_db("ro.db");
    {
        let mut s = Store::open(&path).unwrap();
        s.ensure_account("me@gmail.com").unwrap();
    }
    let s = Store::open_read_only(&path).unwrap();
    assert_eq!(s.list_accounts().unwrap().len(), 1);
    assert_eq!(s.account_by_email("me@gmail.com").unwrap(), Some(1));
}
