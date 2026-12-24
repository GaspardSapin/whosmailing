//! QA step 4, store: black-box attacks on the scan state, written from spec 04 sections 2 (I13, I14), 6.2, 6.6,
//! 6.7 and 7. A naive oracle drives the chunk state machine; the lock is raced by threads; hostile values are
//! written behind the store's back with a second SQLite connection.

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Barrier};

use proptest::prelude::*;
use rusqlite::Connection;
use whosmailing_model::{DemoConfig, Model, generate};
use whosmailing_store::{ChunkSummary, DbLock, LockError, MailboxState, Store, StoreError};

const UIDVALIDITY: u32 = 5;
const ALL_MAIL: &str = "[Gmail]/All Mail";

fn demo(count: u32, seed: u64) -> Model {
    generate(&DemoConfig {
        count,
        seed,
        ..DemoConfig::default()
    })
}

fn planned(path: &Path, chunks: &[(u32, u32)]) -> Store {
    let mut s = Store::open(path).unwrap();
    let acc = s.ensure_account("qa@gmail.com").unwrap();
    let mb = s.ensure_mailbox(acc, ALL_MAIL, UIDVALIDITY).unwrap();
    assert_eq!(mb, 0);
    s.plan_chunks(mb, UIDVALIDITY, chunks).unwrap();
    s
}

fn sql(path: &Path, statement: &str) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(statement).unwrap();
}

fn file_bytes(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

// ---------------------------------------------------------------------------------------------------------------
// A naive oracle for the chunk state machine (I14)
// ---------------------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
enum Op {
    Done(usize, u64),
    Fail(usize),
    Requeue,
    Plan,
    Reset,
}

fn op_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        (0_usize..6, 0_u64..1_000_000).prop_map(|(i, b)| Op::Done(i, b)),
        (0_usize..6).prop_map(Op::Fail),
        Just(Op::Requeue),
        Just(Op::Plan),
        Just(Op::Reset),
    ]
}

const CHUNKS: [(u32, u32); 6] = [
    (1, 100),
    (101, 200),
    (201, 300),
    (301, 400),
    (401, 500),
    (501, 600),
];

/// 0 pending, 1 done, 2 failed; the done value carries its bytes.
type Naive = BTreeMap<u32, (u8, u64)>;

fn naive_summary(n: &Naive) -> ChunkSummary {
    let mut s = ChunkSummary::default();
    for (lo, (state, bytes)) in n {
        let hi = CHUNKS.iter().find(|c| c.0 == *lo).unwrap().1;
        s.max_uid_hi = Some(s.max_uid_hi.map_or(hi, |m| m.max(hi)));
        match state {
            0 => s.pending += 1,
            1 => {
                s.done += 1;
                s.bytes_done += bytes;
            }
            _ => s.failed += 1,
        }
    }
    s
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, ..ProptestConfig::default() })]

    /// Any sequence of plan, persist, fail, requeue and reset leaves `chunk_summary` and `pending_chunks`
    /// equal to a naive model, and a persist of an unplanned chunk changes nothing.
    #[test]
    fn the_chunk_state_machine_equals_a_naive_oracle(ops in proptest::collection::vec(op_strategy(), 1..30)) {
        let model = demo(10, 1);
        let (_dir, path) = common::temp_db("oracle.db");
        let mut s = planned(&path, &[]);
        let mut naive: Naive = BTreeMap::new();
        for op in ops {
            match op {
                Op::Plan => {
                    s.plan_chunks(0, UIDVALIDITY, &CHUNKS).unwrap();
                    for (lo, _) in CHUNKS { naive.entry(lo).or_insert((0, 0)); }
                }
                Op::Reset => {
                    s.reset_mailbox(0).unwrap();
                    naive.clear();
                }
                Op::Requeue => {
                    let want = naive.values().filter(|v| v.0 == 2).count() as u32;
                    prop_assert_eq!(s.requeue_failed_chunks(0).unwrap(), want);
                    for v in naive.values_mut() { if v.0 == 2 { v.0 = 0; } }
                    prop_assert_eq!(s.requeue_failed_chunks(0).unwrap(), 0, "requeue is idempotent");
                }
                Op::Fail(i) => {
                    let lo = CHUNKS[i].0;
                    let r = s.mark_chunk_failed(0, lo);
                    match naive.get(&lo).map(|v| v.0) {
                        None => prop_assert!(matches!(r, Err(StoreError::NotFound(_))), "{r:?}"),
                        Some(1) => prop_assert!(r.is_err(), "a done chunk is never marked failed"),
                        Some(_) => {
                            prop_assert!(r.is_ok(), "{r:?}");
                            naive.insert(lo, (2, 0));
                        }
                    }
                }
                Op::Done(i, bytes) => {
                    let (lo, _) = CHUNKS[i];
                    match naive.get(&lo).map(|v| v.0) {
                        None => {
                            let before = s.message_count().unwrap();
                            prop_assert!(s.persist_chunk(&model, 0..10, 0, lo, bytes).is_err());
                            prop_assert_eq!(s.message_count().unwrap(), before, "nothing written for an unplanned chunk");
                        }
                        Some(1) => {} // a redo is not specified: skipped
                        Some(_) => {
                            // Rows are keyed by (mailbox, uid): an empty range keeps the oracle simple.
                            s.persist_chunk(&model, 0..0, 0, lo, bytes).unwrap();
                            naive.insert(lo, (1, bytes));
                        }
                    }
                }
            }
            if naive.is_empty() {
                // A summary of a mailbox with no chunk is the default.
                prop_assert_eq!(s.chunk_summary(0).unwrap(), ChunkSummary::default());
            } else {
                prop_assert_eq!(s.chunk_summary(0).unwrap(), naive_summary(&naive));
            }
            let want: Vec<(u32, u32)> = CHUNKS.iter().copied()
                .filter(|c| naive.get(&c.0).is_some_and(|v| v.0 == 0)).collect();
            prop_assert_eq!(s.pending_chunks(0).unwrap(), want);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Boundaries
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn bytes_at_the_i64_boundary_are_accepted_and_one_more_is_refused_without_writing() {
    let model = demo(10, 2);
    let (_dir, path) = common::temp_db("bytes.db");
    let mut s = planned(&path, &[(1, 5), (6, 10), (11, 15)]);
    let max = i64::MAX as u64;
    s.persist_chunk(&model, 0..0, 0, 1, max).unwrap();
    s.persist_chunk(&model, 0..0, 0, 6, max).unwrap();
    // Two chunks of i64::MAX bytes sum past i64::MAX: the summary must not wrap, saturate silently or panic.
    let sum = s.chunk_summary(0).unwrap();
    assert_eq!(sum.bytes_done, max * 2);
    let before = s.chunk_summary(0).unwrap();
    assert!(matches!(
        s.persist_chunk(&model, 0..0, 0, 11, max + 1),
        Err(StoreError::InvalidInput(_))
    ));
    assert_eq!(
        s.chunk_summary(0).unwrap(),
        before,
        "the refused persist wrote nothing"
    );
    assert_eq!(s.pending_chunks(0).unwrap(), vec![(11, 15)]);
}

#[test]
fn the_top_of_the_uid_space_is_a_plain_chunk() {
    let (_dir, path) = common::temp_db("top.db");
    let s = planned(&path, &[(u32::MAX - 9, u32::MAX), (1, 1)]);
    assert_eq!(
        s.pending_chunks(0).unwrap(),
        vec![(1, 1), (u32::MAX - 9, u32::MAX)]
    );
    assert_eq!(s.chunk_summary(0).unwrap().max_uid_hi, Some(u32::MAX));
}

#[test]
fn a_chunk_of_one_uid_and_a_reversed_one() {
    let (_dir, path) = common::temp_db("one.db");
    let mut s = planned(&path, &[(7, 7)]);
    assert!(matches!(
        s.plan_chunks(0, UIDVALIDITY, &[(9, 8)]),
        Err(StoreError::InvalidInput(_))
    ));
    // A reversed range in a list refuses the whole list: the valid chunk beside it is not planned either.
    assert!(s.plan_chunks(0, UIDVALIDITY, &[(20, 30), (9, 8)]).is_err());
    assert_eq!(s.pending_chunks(0).unwrap(), vec![(7, 7)]);
}

#[test]
fn replanning_with_another_hi_keeps_the_stored_chunk() {
    // "Existing chunks are never re-planned": same uid_lo, different hi, the first wins.
    let (_dir, path) = common::temp_db("replan.db");
    let mut s = planned(&path, &[(1, 100)]);
    s.plan_chunks(0, UIDVALIDITY, &[(1, 5_000)]).unwrap();
    assert_eq!(s.pending_chunks(0).unwrap(), vec![(1, 100)]);
}

#[test]
fn imap_usage_saturates_and_refuses_what_does_not_fit() {
    let (_dir, path) = common::temp_db("usage.db");
    let mut s = planned(&path, &[]);
    let max = i64::MAX as u64;
    s.add_imap_bytes(1, 20_000, max).unwrap();
    s.add_imap_bytes(1, 20_000, max).unwrap();
    assert_eq!(
        s.imap_bytes(1, 20_000).unwrap(),
        max,
        "saturated, not wrapped"
    );
    assert!(matches!(
        s.add_imap_bytes(1, 20_000, max + 1),
        Err(StoreError::InvalidInput(_))
    ));
    assert_eq!(s.imap_bytes(1, 20_000).unwrap(), max);
    // Days are independent, including the extremes.
    s.add_imap_bytes(1, 0, 3).unwrap();
    s.add_imap_bytes(1, u32::MAX, 4).unwrap();
    assert_eq!(s.imap_bytes(1, 0).unwrap(), 3);
    assert_eq!(s.imap_bytes(1, u32::MAX).unwrap(), 4);
    assert_eq!(s.imap_bytes(1, 20_001).unwrap(), 0);
    // Zero bytes is a no-op that must not fail.
    s.add_imap_bytes(1, 5, 0).unwrap();
    assert_eq!(s.imap_bytes(1, 5).unwrap(), 0);
}

#[test]
fn reset_of_one_mailbox_never_touches_another() {
    let model = demo(40, 3);
    let (_dir, path) = common::temp_db("iso.db");
    let mut s = Store::open(&path).unwrap();
    let a = s.ensure_account("a@gmail.com").unwrap();
    let b = s.ensure_account("b@gmail.com").unwrap();
    let m0 = s.ensure_mailbox(a, ALL_MAIL, 1).unwrap();
    let m1 = s.ensure_mailbox(b, ALL_MAIL, 2).unwrap();
    s.plan_chunks(m0, 1, &[(1, 20), (21, 40)]).unwrap();
    s.plan_chunks(m1, 2, &[(1, 20), (21, 40)]).unwrap();
    // Rows of a model carry their own mailbox id (0 here): they belong to m0.
    s.persist_chunk(&model, 0..20, m0, 1, 77).unwrap();
    s.mark_chunk_failed(m0, 21).unwrap();
    let other = s.chunk_summary(m0).unwrap();
    let messages = s.message_count().unwrap();
    assert_eq!(messages, 20);
    s.reset_mailbox(m1).unwrap();
    assert_eq!(s.chunk_summary(m1).unwrap(), ChunkSummary::default());
    assert_eq!(s.chunk_summary(m0).unwrap(), other);
    assert_eq!(s.message_count().unwrap(), messages);
    // The reset keeps the identity and the uidvalidity of the mailbox (the caller sets the new one).
    let boxes = s.list_mailboxes().unwrap();
    assert_eq!(boxes.len(), 2);
    assert_eq!(boxes[1].state.uidvalidity, 2);
    assert_eq!(boxes[1].state.max_uid, 0);
    assert_eq!(boxes[1].state.last_full_scan_at, None);
}

#[test]
fn a_mailbox_state_with_extreme_values_round_trips() {
    let (_dir, path) = common::temp_db("state.db");
    let mut s = planned(&path, &[]);
    let st = MailboxState {
        uidvalidity: u32::MAX,
        uidnext: Some(u32::MAX),
        highest_modseq: Some(i64::MAX as u64),
        max_uid: u32::MAX,
        exists_count: Some(u32::MAX),
        last_full_scan_at: Some(i64::MAX),
        last_sync_at: Some(0),
        special_use: Some("all".into()),
    };
    s.set_mailbox_state(0, &st).unwrap();
    assert_eq!(s.mailbox_state(0).unwrap(), st);
    drop(s);
    let reopened = Store::open_read_only(&path).unwrap();
    assert_eq!(reopened.mailbox_state(0).unwrap(), st);
    assert_eq!(reopened.list_mailboxes().unwrap()[0].state, st);
}

// ---------------------------------------------------------------------------------------------------------------
// Checkpoint, read-only handles, missing and hostile files
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn checkpoint_folds_the_wal_and_is_repeatable_and_a_no_op_in_memory() {
    let model = demo(300, 4);
    let (_dir, path) = common::temp_db("ckpt.db");
    let mut s = planned(&path, &[(1, 300)]);
    s.persist_chunk(&model, 0..300, 0, 1, 1).unwrap();
    s.checkpoint().unwrap();
    let wal = path.with_file_name("ckpt.db-wal");
    assert!(
        !wal.exists() || std::fs::metadata(&wal).unwrap().len() == 0,
        "the WAL is truncated"
    );
    s.checkpoint().unwrap();
    s.checkpoint().unwrap();
    // The data are in the main file: a read-only open sees them.
    drop(s);
    assert_eq!(
        Store::open_read_only(&path)
            .unwrap()
            .chunk_summary(0)
            .unwrap()
            .done,
        1
    );
    Store::open_in_memory().unwrap().checkpoint().unwrap();
}

#[test]
fn a_read_only_handle_refuses_every_scan_write_and_leaves_the_file_identical() {
    let model = demo(100, 5);
    let (_dir, path) = common::temp_db("ro.db");
    {
        let mut s = planned(&path, &[(1, 50), (51, 100)]);
        s.persist_chunk(&model, 0..50, 0, 1, 9).unwrap();
        s.checkpoint().unwrap();
    }
    let before = file_bytes(&path);
    let mut ro = Store::open_read_only(&path).unwrap();
    assert!(ro.mark_chunk_failed(0, 51).is_err());
    assert!(ro.requeue_failed_chunks(0).is_err() || ro.chunk_summary(0).unwrap().failed == 0);
    assert!(ro.plan_chunks(0, UIDVALIDITY, &[(101, 200)]).is_err());
    assert!(ro.persist_chunk(&model, 50..100, 0, 51, 1).is_err());
    assert!(ro.add_imap_bytes(1, 1, 1).is_err());
    assert!(ro.reset_mailbox(0).is_err());
    assert!(ro.set_mailbox_state(0, &MailboxState::default()).is_err());
    assert_eq!(ro.chunk_summary(0).unwrap().done, 1, "nothing changed");
    drop(ro);
    assert_eq!(file_bytes(&path), before, "the file is byte-identical");
}

#[test]
fn open_existing_never_creates_a_file_or_a_directory() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("not yet").join("scan.db");
    assert!(Store::open_existing(&missing).is_err());
    assert!(!missing.exists());
    assert!(!dir.path().join("not yet").exists(), "no directory either");
    // The lock, by contrast, creates its parent (it is the first thing a scan takes): documented behaviour.
    let _lock = DbLock::acquire(&missing).unwrap();
    assert!(dir.path().join("not yet").join("scan.db.lock").exists());
    assert!(!missing.exists(), "the lock never creates the database");
}

#[test]
fn hostile_chunk_rows_are_corrupt_or_left_alone_never_a_panic_or_a_silent_requeue() {
    let cases: &[(&str, &str)] = &[
        ("state 3", "UPDATE scan_chunks SET state = 3"),
        ("state -1", "UPDATE scan_chunks SET state = -1"),
        (
            "negative fetched",
            "UPDATE scan_chunks SET state = 1, fetched = -5",
        ),
        (
            "negative bytes",
            "UPDATE scan_chunks SET state = 1, bytes = -5",
        ),
        (
            "uid_lo 2^32",
            "UPDATE scan_chunks SET uid_lo = 4294967296 WHERE uid_lo = 1",
        ),
        ("uid_hi -1", "UPDATE scan_chunks SET uid_hi = -1"),
        ("text state", "UPDATE scan_chunks SET state = 'x'"),
        (
            "real bytes",
            "UPDATE scan_chunks SET state = 1, bytes = 1.5",
        ),
        (
            "huge fetched",
            "UPDATE scan_chunks SET state = 1, fetched = 9223372036854775807",
        ),
    ];
    for (name, statement) in cases {
        let (_dir, path) = common::temp_db("hostile.db");
        drop(planned(&path, &[(1, 10), (11, 20)]));
        sql(&path, statement);
        let before = file_bytes(&path);
        let mut s = match Store::open(&path) {
            Ok(s) => s,
            Err(_) => {
                // Refused at open: the file must be untouched.
                assert_eq!(file_bytes(&path), before, "{name}");
                continue;
            }
        };
        // None of these may panic. A reading either fails typed or returns a coherent value.
        let summary = s.chunk_summary(0);
        let pending = s.pending_chunks(0);
        let failed = s.mark_chunk_failed(0, 1);
        let requeued = s.requeue_failed_chunks(0);
        if let Ok(sum) = summary {
            // Whatever the store returns, it never invents a negative or overflowing counter.
            assert!(sum.pending + sum.done + sum.failed <= 2, "{name}");
        }
        let _ = (pending, failed, requeued);
        // A requeue must not promote a state outside 0..=2 to pending, and must not rewrite a done chunk's counters.
        let conn = Connection::open(&path).unwrap();
        let promoted: i64 = conn
            .query_row(
                "SELECT count(*) FROM scan_chunks WHERE state = 0 AND (fetched <> 0 OR bytes <> 0)",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        assert_eq!(promoted, 0, "{name}");
        if name.starts_with("state ") {
            let still: i64 = conn
                .query_row(
                    "SELECT count(*) FROM scan_chunks WHERE state IN (3, -1)",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(
                still, 2,
                "{name}: an unknown state is left as it is, never promoted"
            );
        }
    }
}

#[test]
fn hostile_mailbox_rows_never_panic_list_mailboxes() {
    let cases: &[&str] = &[
        "UPDATE mailboxes SET uidvalidity = -1",
        "UPDATE mailboxes SET uidvalidity = 4294967296",
        "UPDATE mailboxes SET uidnext = 'abc'",
        "UPDATE mailboxes SET highest_modseq = -1",
        "UPDATE mailboxes SET exists_count = 1.5",
        "UPDATE mailboxes SET account_id = -3",
        "UPDATE mailboxes SET name = char(0) || 'x'",
    ];
    for statement in cases {
        let (_dir, path) = common::temp_db("hostile-mb.db");
        drop(planned(&path, &[(1, 10)]));
        sql(&path, statement);
        let before = file_bytes(&path);
        if let Ok(s) = Store::open_read_only(&path) {
            let r = s.list_mailboxes();
            let c = s.chunk_summary(0);
            let _ = (r, c);
        }
        assert_eq!(
            file_bytes(&path),
            before,
            "{statement}: a read never changes the file"
        );
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The lock (I13)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn sixteen_threads_racing_for_one_lock_give_exactly_one_winner_and_fifteen_busy() {
    let dir = tempfile::tempdir().unwrap();
    let path = Arc::new(dir.path().join("race.db"));
    let barrier = Arc::new(Barrier::new(17));
    let release = Arc::new(Barrier::new(17));
    let handles: Vec<_> = (0..16)
        .map(|_| {
            let (path, barrier, release) = (path.clone(), barrier.clone(), release.clone());
            std::thread::spawn(move || {
                barrier.wait();
                let r = DbLock::acquire(&path);
                let won = r.is_ok();
                let busy = matches!(r, Err(LockError::Busy));
                // Hold the guard until every thread has tried.
                release.wait();
                drop(r);
                (won, busy)
            })
        })
        .collect();
    barrier.wait();
    release.wait();
    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(results.iter().filter(|r| r.0).count(), 1, "one winner");
    assert_eq!(
        results.iter().filter(|r| r.1).count(),
        15,
        "fifteen Busy, never an Io error"
    );
    // And the lock is free again.
    drop(DbLock::acquire(&path).unwrap());
}

#[test]
fn the_lock_is_reacquirable_a_thousand_times_and_paths_with_spaces_and_unicode_work() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .join("a dir with spaces")
        .join("\u{e9}t\u{e9} \u{65e5}\u{672c}.db");
    for _ in 0..1_000 {
        drop(DbLock::acquire(&path).unwrap());
    }
    let held = DbLock::acquire(&path).unwrap();
    assert!(matches!(DbLock::acquire(&path), Err(LockError::Busy)));
    // The store opens beside the held lock (the scan holds both).
    let _store = Store::open(&path).unwrap();
    drop(held);
}

#[test]
fn degenerate_lock_paths_are_errors_not_panics() {
    // Every path is inside a temporary directory: a relative or empty path would write beside the test binary.
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let odd: Vec<std::path::PathBuf> = vec![
        base.to_path_buf(),                         // a directory as the database
        base.join("sub").join("..").join("a.db"),   // dot-dot components
        base.join("trailing").join(""),             // a trailing separator
        base.join("x".repeat(300)).join("scan.db"), // a 300-character component
        base.join("\u{e9}\u{301}.db"),              // a decomposed name
    ];
    for p in &odd {
        let r = std::panic::catch_unwind(|| DbLock::acquire(p).map(drop));
        assert!(r.is_ok(), "{p:?} panicked");
    }
    let r = DbLock::acquire(&base.join("x".repeat(300)).join("scan.db"));
    assert!(
        r.is_ok() || matches!(r, Err(LockError::Io(_))),
        "a 300-char component is Io at worst"
    );
}

#[test]
fn the_lock_file_stays_empty_and_is_never_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("keep.db");
    {
        let _l = DbLock::acquire(&db).unwrap();
    }
    let lock = dir.path().join("keep.db.lock");
    assert!(lock.exists(), "the sidecar survives the drop");
    assert_eq!(std::fs::metadata(&lock).unwrap().len(), 0);
}
