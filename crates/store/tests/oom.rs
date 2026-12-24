//! SQLite running out of memory (`SQLITE_NOMEM`) is `StoreError::Io` of kind
//! `OutOfMemory`, never `Sqlite`, so a caller that tells memory exhaustion apart
//! (the CLI's `outOfMemory` code) sees it whichever store call hit it.
//!
//! The failure is forced with SQLite's process-wide *hard heap limit*
//! (`PRAGMA hard_heap_limit`, no `unsafe` needed). The pragma can only lower the
//! limit, never lift it, and the limit is global: this file therefore holds exactly
//! one test (its own process under `cargo test`), and the limit stays down until the
//! process ends. It is an absolute number of bytes, smaller than the 900 kB value
//! used below, so the test does not depend on what SQLite holds already.

use rusqlite::Connection;
use whosmailing_store::{Store, StoreError};

/// Bytes of the value that cannot be copied under [`LIMIT`].
const VALUE_BYTES: usize = 900_000;
/// The heap limit once lowered: below one copy of the value, above what a small
/// in-memory database needs.
const LIMIT: i64 = 700_000;

#[track_caller]
fn assert_out_of_memory<T: std::fmt::Debug>(r: Result<T, StoreError>, what: &str) {
    match r {
        Err(StoreError::Io(e)) if e.kind() == std::io::ErrorKind::OutOfMemory => {}
        other => panic!("{what}: expected Io(OutOfMemory), got {other:?}"),
    }
}

#[test]
fn sqlite_nomem_is_io_out_of_memory() {
    let ctl = Connection::open_in_memory().unwrap();
    let mut store = Store::open_in_memory().unwrap();
    let value = "x".repeat(VALUE_BYTES);
    store.set_meta("small", "fits").unwrap();
    store.set_meta("big", &value).unwrap();

    // Lower the process-wide heap limit (the pragma answers with the limit now in force).
    let now: i64 = ctl
        .query_row(&format!("PRAGMA hard_heap_limit = {LIMIT}"), [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(now, LIMIT, "the heap limit was not applied");

    // Write path: binding the value needs a copy SQLite cannot allocate.
    assert_out_of_memory(store.set_meta("big2", &value), "set_meta");

    // Read path (guarded read, `harden::hostile`): reading the value back needs the
    // same copy.
    assert_out_of_memory(store.meta("big"), "meta");
}
