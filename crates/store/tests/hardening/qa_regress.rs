//! QA regression suite for the security / bug-fix commits (`fcd18c4..d2e78ce`):
//! consistent loads and `Store::open_read_only` on WAL databases with a live writer.
//!
//! - repeated reload while another handle commits (read-write and read-only
//!   readers), every snapshot compared with a snapshot the writer announced;
//! - read-only open of a WAL database whose newest rows only exist in the
//!   `-wal` file, with an uncommitted foreign transaction, and from a copy of a
//!   crashed writer's files (main file + `-wal`, no `-shm`);
//! - the main file is never modified by a read-only handle.

use crate::common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::Connection;
use whosmailing_model::{DemoConfig, MessageInput, Model, PartyInput, generate};
use whosmailing_store::{Store, StoreError};

const BATCHES: u32 = 40;
const BATCH_ROWS: u32 = 100;

/// Appends batch `b` (new party, host and label per row, so the dictionaries
/// grow in every transaction) and returns the new row range.
fn append_batch(m: &mut Model, b: u32) -> std::ops::Range<u32> {
    let addrs: Vec<String> = (0..BATCH_ROWS)
        .map(|k| format!("p{}@h{}.example", b * BATCH_ROWS + k, b))
        .collect();
    let hosts: Vec<String> = (0..BATCH_ROWS).map(|_| format!("h{b}.example")).collect();
    let domains: Vec<String> = (0..BATCH_ROWS).map(|_| format!("d{b}.example")).collect();
    let labels: Vec<String> = (0..BATCH_ROWS)
        .map(|k| format!("L{}", b * BATCH_ROWS + k))
        .collect();
    let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let msgs: Vec<MessageInput<'_>> = (0..BATCH_ROWS)
        .map(|k| {
            let i = (b * BATCH_ROWS + k) as usize;
            MessageInput {
                src: 0,
                uid: i as u32 + 1,
                size: 100 + i as u32,
                day: 20_000 + b,
                labels: std::slice::from_ref(&label_refs[k as usize]),
                party: Some(PartyInput {
                    addr: &addrs[k as usize],
                    name: "",
                    host: &hosts[k as usize],
                    domain: &domains[k as usize],
                }),
                ..MessageInput::default()
            }
        })
        .collect();
    m.append(&msgs)
}

/// Shared list of the states the writer is about to commit (announced BEFORE the
/// commit, so a reader may legitimately see the last one early).
type Announced = Arc<Mutex<Vec<Model>>>;

fn is_announced(announced: &Announced, m: &Model) -> bool {
    let list = announced.lock().unwrap();
    list.iter().rev().any(|s| s == m)
}

/// Writer: 40 batches of 100 rows; every 5th batch also flips a flag on an
/// older row and persists it (`persist_updates`), so a snapshot is not just a prefix.
fn run_writer(path: PathBuf, announced: Announced, done: Arc<AtomicBool>) -> Model {
    let mut s = Store::open(&path).unwrap();
    let mut m = Model::new();
    for b in 0..BATCHES {
        let r = append_batch(&mut m, b);
        announced.lock().unwrap().push(m.clone());
        s.persist_rows(&m, r).unwrap();
        if b % 5 == 4 {
            let row = b * BATCH_ROWS / 2;
            m.set_flags(row, 1 << ((b / 5) % 5), 0).unwrap();
            announced.lock().unwrap().push(m.clone());
            s.persist_updates(&m, &[row]).unwrap();
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    done.store(true, Ordering::SeqCst);
    m
}

/// Reads until the writer is done (at least one load), checking every snapshot.
fn run_reader(
    path: PathBuf,
    read_only: bool,
    reopen_each_time: bool,
    announced: Announced,
    done: Arc<AtomicBool>,
) -> (u32, u32) {
    let open = |p: &Path| -> Result<Store, StoreError> {
        if read_only {
            Store::open_read_only(p)
        } else {
            Store::open(p)
        }
    };
    let mut store = open(&path).expect("reader open");
    let (mut loads, mut during) = (0u32, 0u32);
    loop {
        let finished = done.load(Ordering::SeqCst);
        if reopen_each_time {
            store = open(&path).expect("reader reopen while a writer commits");
        }
        let m = store.load_model().expect("load while a writer commits");
        assert!(
            is_announced(&announced, &m),
            "load returned a state no commit ever produced: {} rows",
            m.len()
        );
        loads += 1;
        if !finished {
            during += 1;
        }
        if finished {
            return (loads, during);
        }
    }
}

/// Fresh initialised WAL database (the empty `Store` is dropped before returning).
fn init_db(name: &str) -> (tempfile::TempDir, PathBuf) {
    let (dir, path) = common::temp_db(name);
    drop(Store::open(&path).unwrap());
    (dir, path)
}

/// Six rounds: a writer thread commits while one long-lived read-write reader,
/// one long-lived read-only reader and one reader that reopens read-only before
/// every load run. No error, and every snapshot equals a state the writer announced.
#[test]
fn reload_during_concurrent_write_many_rounds() {
    let mut total_during = 0;
    for round in 0..6 {
        let (_dir, path) = init_db(&format!("round{round}.db"));
        // The empty database is a legitimate state from the start.
        let announced: Announced = Arc::new(Mutex::new(vec![Model::new()]));
        let done = Arc::new(AtomicBool::new(false));

        let w = {
            let (p, a, d) = (path.clone(), announced.clone(), done.clone());
            std::thread::spawn(move || run_writer(p, a, d))
        };
        let readers: Vec<_> = [(false, false), (true, false), (true, true)]
            .into_iter()
            .map(|(ro, reopen)| {
                let (p, a, d) = (path.clone(), announced.clone(), done.clone());
                std::thread::spawn(move || run_reader(p, ro, reopen, a, d))
            })
            .collect();

        let final_model = w.join().expect("writer panicked");
        for r in readers {
            let (loads, during) = r.join().expect("reader panicked");
            assert!(loads >= 1);
            total_during += during;
        }
        // After the writer is done every handle sees the final state.
        let ro = Store::open_read_only(&path).unwrap();
        assert_eq!(ro.load_model().unwrap(), final_model, "round {round}");
        assert_eq!(
            Store::open(&path).unwrap().load_model().unwrap(),
            final_model,
            "round {round}"
        );
    }
    // The readers really overlapped with the writer (the writer sleeps 1 ms per batch).
    assert!(
        total_during > 6,
        "readers never ran during a write: {total_during}"
    );
}

/// A WAL database whose newest rows live only in the `-wal` file (the writer is
/// open and has not checkpointed): a read-only handle sees them, and neither
/// opening nor loading modifies the main file.
#[test]
fn read_only_sees_rows_that_only_exist_in_the_wal_and_leaves_the_main_file_alone() {
    let (_dir, path) = init_db("walonly.db");
    let mut rw = Store::open(&path).unwrap();
    let mut m = Model::new();
    for b in 0..10 {
        let r = append_batch(&mut m, b);
        rw.persist_rows(&m, r).unwrap();
    }
    let wal = PathBuf::from(format!("{}-wal", path.display()));
    assert!(
        std::fs::metadata(&wal)
            .map(|x| x.len() > 0)
            .unwrap_or(false),
        "the writer's WAL should hold the rows (no checkpoint yet)"
    );
    let before = std::fs::read(&path).unwrap();

    let ro = Store::open_read_only(&path).unwrap();
    assert_eq!(ro.message_count().unwrap(), 1_000);
    assert_eq!(ro.load_model().unwrap(), m);
    // Writes through the read-only handle are refused, and nothing changes.
    let mut ro = ro;
    assert!(ro.set_meta("k", "v").is_err());
    assert!(ro.persist_rows(&m, 0..10).is_err());
    drop(ro);

    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "the main file changed under a read-only handle"
    );
    // The writer keeps working and a new read-only handle sees the next batch.
    let r = append_batch(&mut m, 10);
    rw.persist_rows(&m, r).unwrap();
    let ro = Store::open_read_only(&path).unwrap();
    assert_eq!(ro.load_model().unwrap(), m);
}

/// Another connection holds an open (uncommitted) write transaction: a read-only
/// handle opens, validates and loads the last committed state, not the pending one.
#[test]
fn read_only_open_during_an_uncommitted_foreign_transaction() {
    let (_dir, path) = init_db("pending.db");
    let model = generate(&DemoConfig {
        count: 2_000,
        seed: 9,
        ..DemoConfig::default()
    });
    Store::open(&path).unwrap().save_model(&model).unwrap();

    let raw = Connection::open(&path).unwrap();
    raw.execute_batch("BEGIN IMMEDIATE; DELETE FROM messages;")
        .unwrap();
    // A second writer would block (busy) here; readers must not.
    let ro = Store::open_read_only(&path).expect("open_read_only blocked by a pending writer");
    assert_eq!(ro.message_count().unwrap(), 2_000);
    assert_eq!(ro.load_model().unwrap(), model);
    raw.execute_batch("ROLLBACK").unwrap();
    assert_eq!(ro.load_model().unwrap(), model);
}

/// A writer that crashed leaves `db` + `db-wal` (the `-shm` is rebuilt). Copy those
/// two files from a live writer into a new directory, then open the copy read-only
/// and read-write: both must recover every committed row.
#[test]
fn copy_of_a_crashed_writer_recovers_from_the_wal() {
    let (_dir, path) = init_db("live.db");
    let mut rw = Store::open(&path).unwrap();
    let mut m = Model::new();
    for b in 0..8 {
        let r = append_batch(&mut m, b);
        rw.persist_rows(&m, r).unwrap();
    }
    let wal = PathBuf::from(format!("{}-wal", path.display()));
    let crashed = tempfile::tempdir().unwrap();
    let cpath = crashed.path().join("crashed.db");
    std::fs::copy(&path, &cpath).unwrap();
    std::fs::copy(&wal, crashed.path().join("crashed.db-wal")).expect("copy of the live WAL");
    drop(rw);

    let ro = match Store::open_read_only(&cpath) {
        Ok(s) => s,
        Err(e) => panic!("read-only open of a crashed writer's files failed: {e}"),
    };
    assert_eq!(
        ro.load_model().unwrap(),
        m,
        "rows lost from the crashed WAL"
    );
    drop(ro);
    let rw2 = Store::open(&cpath).unwrap();
    assert_eq!(rw2.load_model().unwrap(), m);
}

/// Opening a read-only handle on a clean WAL database many times (no writer, no
/// side files) always works and never changes the main file.
#[test]
fn repeated_read_only_opens_are_idempotent() {
    let (_dir, path) = init_db("again.db");
    let model = generate(&DemoConfig {
        count: 1_500,
        seed: 12,
        ..DemoConfig::default()
    });
    Store::open(&path).unwrap().save_model(&model).unwrap();
    let before = std::fs::read(&path).unwrap();
    for _ in 0..25 {
        let ro = Store::open_read_only(&path).unwrap();
        assert_eq!(ro.load_model().unwrap(), model);
    }
    assert_eq!(std::fs::read(&path).unwrap(), before);
}
