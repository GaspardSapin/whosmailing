//! QA-4 adversarial suite for the round-3 store changes: payload cap and value limits (G19),
//! `StoreError::Timeout` (G22), read-only open of foreign files (G18), Windows path hardening
//! (G10 / G17) and the watchdog thread's cost.
//!
//! Written against the documented behaviour (`crates/store/README.md`, SECURITY.md), not the
//! implementation; public API only. Tests that expose a confirmed defect are
//! `#[ignore = "QA: ..."]`.
//!
//! What cannot be tested black-box: a real `Timeout` needs a pass longer than the 10 s base
//! budget, and the only public call that can take that long on a hostile file is
//! `message_count` on a 260 MiB shared-page file (`tests/hardening.rs`, `#[ignore]`, 75 s).
//! The CLI never calls it, so `Timeout` is unreachable from the command line today.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use whosmailing_model::{MessageInput, Model, PartyInput};
use whosmailing_store::{Store, StoreError};

// ------------------------------------------------------------------ helpers ---

fn one_party(addr: &str, name: &str, host: &str, domain: &str) -> Model {
    let mut m = Model::new();
    m.append(&[MessageInput {
        uid: 1,
        party: Some(PartyInput {
            addr,
            name,
            host,
            domain,
        }),
        ..MessageInput::default()
    }]);
    m
}

fn good_model() -> Model {
    one_party("good@x.example", "Good", "x.example", "x.example")
}

/// Directory content: file name -> bytes (`None` for a sub-directory).
fn snapshot(dir: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            let bytes = if e.file_type().unwrap().is_dir() {
                None
            } else {
                Some(std::fs::read(e.path()).unwrap())
            };
            (e.file_name().to_string_lossy().into_owned(), bytes)
        })
        .collect()
}

fn names(dir: &Path) -> Vec<String> {
    snapshot(dir).into_keys().collect()
}

/// Deterministic pseudo-random bytes (xorshift), so a failure is reproducible.
fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

// ============================================================== G22 Timeout ===

#[test]
fn t01_timeout_is_a_distinct_clear_non_corruption_error() {
    let e = StoreError::Timeout {
        secs: 75,
        operation: "the message count",
    };
    assert_eq!(
        e.to_string(),
        "reading the message count from the database took longer than 75 s"
    );
    assert!(format!("{e:?}").contains("Timeout"));
    assert!(!matches!(e, StoreError::Corrupt(_)));
    // Usable as a boxed error across threads (the CLI and a UI worker thread both do it).
    let boxed: Box<dyn std::error::Error + Send + Sync + 'static> = Box::new(e);
    assert!(boxed.to_string().contains("75"));
    // The message never claims corruption: a slow share is not a damaged file.
    for secs in [1u64, 10, 75, 3600] {
        let msg = StoreError::Timeout {
            secs,
            operation: "the model",
        }
        .to_string();
        assert!(msg.contains(&secs.to_string()), "{msg}");
        assert!(!msg.to_lowercase().contains("corrupt"), "{msg}");
    }
}

// ======================================================== value limits (G19) ===

fn pad_to(total: usize, suffix: &str) -> String {
    format!("{}{}", "a".repeat(total - suffix.len()), suffix)
}

/// Saves `m` into a fresh database and reloads it; returns the save result and, when it
/// succeeded, the reload result.
fn save_and_reload(m: &Model) -> (Result<(), StoreError>, Option<Result<Model, StoreError>>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("limits.db");
    let mut store = Store::open(&path).unwrap();
    match store.save_model(m) {
        Err(e) => (Err(e), None),
        Ok(_) => {
            drop(store);
            let store = Store::open(&path).unwrap();
            (Ok(()), Some(store.load_model()))
        }
    }
}

#[test]
fn v01_address_host_and_domain_are_accepted_up_to_exactly_4096_bytes() {
    for n in [4094usize, 4095, 4096] {
        let addr = pad_to(n, "@x.example");
        let host = "h".repeat(n);
        for m in [
            one_party(&addr, "", "x.example", "x.example"),
            one_party("a@x.example", "", &host, "x.example"),
            one_party("a@x.example", "", "x.example", &host),
        ] {
            let (saved, loaded) = save_and_reload(&m);
            saved.unwrap_or_else(|e| panic!("{n}: {e:?}"));
            let loaded = loaded.unwrap().unwrap_or_else(|e| panic!("{n}: {e:?}"));
            assert_eq!(loaded.len(), 1);
            assert_eq!(loaded.dict().addresses(), m.dict().addresses());
            assert_eq!(loaded.dict().hosts(), m.dict().hosts());
            assert_eq!(loaded.dict().domains(), m.dict().domains());
        }
    }
}

#[test]
fn v02_one_byte_over_the_4096_limit_is_invalid_input_and_writes_nothing() {
    let addr = pad_to(4097, "@x.example");
    let host = "h".repeat(4097);
    let cases = [
        ("address", one_party(&addr, "", "x.example", "x.example")),
        ("host", one_party("a@x.example", "", &host, "x.example")),
        ("domain", one_party("a@x.example", "", "x.example", &host)),
        (
            "name",
            one_party(
                "a@x.example",
                &"n".repeat((1 << 20) + 1),
                "x.example",
                "x.example",
            ),
        ),
    ];
    for (what, m) in cases {
        let mut store = Store::open_in_memory().unwrap();
        match store.save_model(&m) {
            Err(StoreError::InvalidInput(msg)) => {
                assert!(msg.contains(what), "{what}: {msg}");
                assert!(msg.contains("limit"), "{what}: {msg}");
            }
            other => panic!("{what}: expected InvalidInput, got {other:?}"),
        }
        assert_eq!(
            store.message_count().unwrap(),
            0,
            "{what}: nothing was written"
        );
        // The refusal does not poison the handle: a good model saves right after.
        store
            .clear_model()
            .and_then(|()| store.save_model(&good_model()).map(|_| ()))
            .unwrap_or_else(|e| panic!("{what}: store unusable after refusal: {e:?}"));
        assert_eq!(store.message_count().unwrap(), 1, "{what}");
    }
}

/// The largest name `save_model` accepts is 1,048,570 bytes (6 below the documented limit):
/// the record around the value counts against SQLite's `LENGTH` limit. The write path claims
/// to refuse "the same values as load" with `InvalidInput`; between 1,048,571 and 1,048,576
/// bytes it passes its own check and then fails with a raw `Sqlite(TooBig)`.
#[test]
fn b01_names_at_the_limit_are_saved_or_refused_as_invalid_input() {
    for n in [1_048_571usize, 1_048_572, 1_048_575, 1_048_576] {
        let m = one_party("a@x.example", &"n".repeat(n), "x.example", "x.example");
        let mut store = Store::open_in_memory().unwrap();
        match store.save_model(&m) {
            Ok(_) | Err(StoreError::InvalidInput(_)) => {}
            Err(e) => panic!("name of {n} bytes: expected Ok or InvalidInput, got {e:?}"),
        }
    }
}

#[test]
fn v03_the_largest_accepted_name_round_trips() {
    let m = one_party(
        "a@x.example",
        &"n".repeat(1_048_570),
        "x.example",
        "x.example",
    );
    let (saved, loaded) = save_and_reload(&m);
    saved.unwrap();
    let loaded = loaded
        .unwrap()
        .expect("a name the writer accepted must reload");
    assert_eq!(loaded.dict().names(), m.dict().names());
}

/// G19 false-positive hunt: the cumulative payload cap (database bytes + WAL) must never
/// refuse an honest file, even one made of nothing but maximum-size, incompressible values.
#[test]
fn v04_honest_files_full_of_huge_values_are_never_mistaken_for_a_payload_bomb() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.db");
    // 24 distinct 900 kB names (about 21 MiB) behind 24 parties, plus a 4 KiB host and address
    // per party: most of the file is dictionary text, the worst case for the cap.
    let mut m = Model::new();
    let mut inputs = Vec::new();
    let texts: Vec<(String, String, String)> = (0..24u32)
        .map(|i| {
            let name = format!(
                "{i:04}{}",
                String::from_utf8(
                    noise(900_000, u64::from(i) + 7)
                        .iter()
                        .map(|b| b'a' + b % 26)
                        .collect()
                )
                .unwrap()
            );
            let host = format!("{i:04}{}", "h".repeat(4_000));
            let addr = format!("{i:04}{}@{host}", "l".repeat(60));
            (name, host, addr)
        })
        .collect();
    for (i, (name, host, addr)) in texts.iter().enumerate() {
        inputs.push(MessageInput {
            uid: i as u32 + 1,
            party: Some(PartyInput {
                addr,
                name,
                host,
                domain: host,
            }),
            ..MessageInput::default()
        });
    }
    m.append(&inputs);
    {
        let mut store = Store::open(&path).unwrap();
        store.save_model(&m).expect("save");
    }
    let loaded = Store::open_read_only(&path)
        .expect("open")
        .load_model()
        .expect("honest file with huge values must load");
    assert_eq!(loaded.len(), 24);
    assert_eq!(loaded.dict().names(), m.dict().names());
    assert_eq!(loaded.dict().hosts(), m.dict().hosts());
    assert_eq!(loaded.dict().addresses(), m.dict().addresses());
}

/// The same data still loads while it only exists in the `-wal` (the cap counts the WAL).
#[test]
fn v05_a_wal_only_database_with_large_values_still_loads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wal.db");
    let name =
        String::from_utf8(noise(600_000, 3).iter().map(|b| b'a' + b % 26).collect()).unwrap();
    let m = one_party("a@x.example", &name, "x.example", "x.example");
    let mut writer = Store::open(&path).unwrap();
    writer
        .persist_rows(&m, 0..m.len())
        .expect("persist without checkpoint");
    // The writer is still open: the rows live in the WAL. Another handle reads them.
    let reader = Store::open_read_only(&path).unwrap();
    let loaded = reader.load_model().expect("WAL data counts toward the cap");
    assert_eq!(loaded.dict().names(), m.dict().names());
    drop(writer);
}

// ================================================ foreign files, read-only (G18) ===

enum Foreign {
    Bytes(&'static str, Vec<u8>),
    Sqlite(&'static str, &'static str),
}

fn foreign_files() -> Vec<Foreign> {
    let mut magic_only = b"SQLite format 3\0".to_vec();
    magic_only.resize(4096, 0);
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    png.extend(noise(3000, 5));
    let mut zip = b"PK\x03\x04".to_vec();
    zip.extend(noise(3000, 6));
    vec![
        Foreign::Bytes("random 4k.db", noise(4096, 1)),
        Foreign::Bytes("random 100.db", noise(100, 2)),
        Foreign::Bytes("short 99.db", noise(99, 3)),
        Foreign::Bytes("zeros 100.db", vec![0; 100]),
        Foreign::Bytes("magic only.db", magic_only),
        Foreign::Bytes("image.png", png),
        Foreign::Bytes("archive.zip", zip),
        Foreign::Bytes("note é.txt", b"hello world\n".to_vec()),
        Foreign::Bytes("json.db", br#"{"a": [1, 2, 3]}"#.to_vec()),
        Foreign::Sqlite(
            "plain sqlite.db",
            "CREATE TABLE t(x); INSERT INTO t VALUES (1);",
        ),
        Foreign::Sqlite(
            "other appid.db",
            "PRAGMA application_id = 305419896; CREATE TABLE t(x); INSERT INTO t VALUES (1);",
        ),
        Foreign::Sqlite(
            "newer version.db",
            "PRAGMA user_version = 99; CREATE TABLE t(x); INSERT INTO t VALUES (1);",
        ),
    ]
}

fn make_foreign(dir: &Path, f: &Foreign) -> PathBuf {
    match f {
        Foreign::Bytes(name, bytes) => {
            let p = dir.join(name);
            std::fs::write(&p, bytes).unwrap();
            p
        }
        Foreign::Sqlite(name, sql) => {
            let p = dir.join(name);
            let conn = Connection::open(&p).unwrap();
            conn.execute_batch(sql).unwrap();
            drop(conn);
            p
        }
    }
}

#[test]
fn r01_read_only_open_of_any_foreign_file_leaves_the_directory_byte_identical() {
    for f in foreign_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = make_foreign(dir.path(), &f);
        let before = snapshot(dir.path());
        let what = path.file_name().unwrap().to_string_lossy().into_owned();
        for round in 0..3 {
            let err = match Store::open_read_only(&path) {
                Err(e) => e,
                Ok(store) => {
                    // A handle that opened must not be able to load a foreign file.
                    let r = store.load_model();
                    panic!(
                        "{what}: open_read_only accepted a foreign file (load: {:?})",
                        r.map(|m| m.len())
                    );
                }
            };
            assert!(!err.to_string().is_empty(), "{what}: empty error message");
            assert_eq!(
                snapshot(dir.path()),
                before,
                "{what}: round {round} changed the directory: {:?}",
                names(dir.path())
            );
        }
    }
}

#[test]
fn r02_read_write_open_of_a_foreign_file_is_refused_and_leaves_it_untouched() {
    for f in foreign_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = make_foreign(dir.path(), &f);
        let before = snapshot(dir.path());
        let what = path.file_name().unwrap().to_string_lossy().into_owned();
        match Store::open(&path) {
            Err(_) => {}
            Ok(_) => panic!("{what}: read-write open accepted a foreign file"),
        }
        assert_eq!(
            snapshot(dir.path()),
            before,
            "{what}: {:?}",
            names(dir.path())
        );
    }
}

#[test]
fn r03_foreign_sqlite_files_are_corrupt_not_a_raw_sqlite_error() {
    let dir = tempfile::tempdir().unwrap();
    for f in foreign_files()
        .into_iter()
        .filter(|f| matches!(f, Foreign::Sqlite(..)))
    {
        let path = make_foreign(dir.path(), &f);
        let what = path.file_name().unwrap().to_string_lossy().into_owned();
        match Store::open_read_only(&path) {
            Err(StoreError::Corrupt(_)) | Err(StoreError::SchemaTooNew { .. }) => {}
            other => panic!(
                "{what}: expected Corrupt or SchemaTooNew, got {:?}",
                other.map(|_| ())
            ),
        }
    }
}

#[test]
fn r04_empty_and_missing_files_create_nothing_when_opened_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.db");
    assert!(matches!(
        Store::open_read_only(&missing),
        Err(StoreError::NotFound(_))
    ));
    assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));

    let empty = dir.path().join("empty.db");
    std::fs::write(&empty, b"").unwrap();
    assert!(Store::open_read_only(&empty).is_err());
    assert_eq!(names(dir.path()), ["empty.db"]);
    assert_eq!(std::fs::metadata(&empty).unwrap().len(), 0);

    // A directory is not a database: error, no panic, nothing created inside it.
    let sub = dir.path().join("a.db");
    std::fs::create_dir(&sub).unwrap();
    assert!(Store::open_read_only(&sub).is_err());
    assert!(names(&sub).is_empty(), "{:?}", names(&sub));
}

/// A stray `-journal` (or `-wal`) next to a foreign file must not be played back, deleted or
/// created over; and next to a healthy WAL-mode database it must not stop the read.
#[test]
fn r05_stray_side_files_are_neither_replayed_nor_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let foreign = dir.path().join("foreign.db");
    std::fs::write(&foreign, noise(4096, 9)).unwrap();
    std::fs::write(dir.path().join("foreign.db-journal"), noise(2048, 10)).unwrap();
    std::fs::write(dir.path().join("foreign.db-wal"), noise(2048, 11)).unwrap();
    std::fs::write(dir.path().join("foreign.db-shm"), noise(32768, 12)).unwrap();
    let before = snapshot(dir.path());
    assert!(Store::open_read_only(&foreign).is_err());
    assert_eq!(snapshot(dir.path()), before);

    // Healthy database with a garbage `-journal` beside it. SQLite looks for a hot journal
    // before it reads the header, so a read-only handle cannot tell that the database is in
    // WAL mode: it may refuse (`SQLITE_READONLY_ROLLBACK`, it is not allowed to roll back) or
    // read normally. Either way it must neither modify, replay nor delete anything.
    let good = dir.path().join("good.db");
    Store::open(&good)
        .unwrap()
        .save_model(&good_model())
        .unwrap();
    let journal = dir.path().join("good.db-journal");
    std::fs::write(&journal, noise(2048, 13)).unwrap();
    let main_before = std::fs::read(&good).unwrap();
    match Store::open_read_only(&good).and_then(|s| s.load_model()) {
        Ok(m) => assert_eq!(m.len(), 1),
        Err(StoreError::Sqlite(_)) => {}
        Err(e) => panic!("unexpected error class for a stray journal: {e:?}"),
    }
    assert_eq!(
        std::fs::read(&good).unwrap(),
        main_before,
        "main file changed"
    );
    assert_eq!(
        std::fs::read(&journal).unwrap(),
        noise(2048, 13),
        "journal touched"
    );
}

#[test]
fn r06_parallel_read_only_opens_of_a_foreign_file_leave_no_side_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plain.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE t(x); INSERT INTO t VALUES (1);")
        .unwrap();
    drop(conn); // closing checkpoints and removes -wal / -shm
    let before = snapshot(dir.path());
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                for _ in 0..25 {
                    assert!(Store::open_read_only(&path).is_err());
                }
            });
        }
    });
    assert_eq!(snapshot(dir.path()), before, "{:?}", names(dir.path()));
}

// ===================================================== watchdog thread cost ===

/// Each `Store` starts a watchdog thread and joins it on drop; many handles opened and
/// dropped must stay cheap.
///
/// Only the DROP is timed. This test used to time 200 open + drop cycles against 20 s:
/// that measured the cost of *opening* (schema replay, `quick_check`, thread start), which
/// is 0.7 s on an idle machine but several seconds, up to the 12.3 s QA saw, when other
/// test binaries compete for the CPU, so it came close to failing with nothing wrong in the
/// watchdog. A drop is a thread join (about 0.1 ms idle; each join waits for a time slice
/// of the watchdog thread, so about 15 ms under heavy contention on Windows), so 64 drops
/// against 5 s are robust. A wall-clock bound cannot tell a 50 ms poll from machine load;
/// the precise "does not wait for the deadline" guard is the unit test
/// `harden::tests::dropping_a_watchdog_does_not_wait_for_its_deadline`.
#[test]
fn w01_open_and_drop_does_not_wait_for_the_watchdog_poll() {
    const HANDLES: usize = 64;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("w.db");
    drop(Store::open(&path).unwrap());

    let file_backed: Vec<Store> = (0..HANDLES)
        .map(|_| Store::open_read_only(&path).unwrap())
        .collect();
    let start = Instant::now();
    for store in file_backed {
        drop(store);
    }
    let took = start.elapsed();
    println!("{HANDLES} read-only drops: {took:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");

    let in_memory: Vec<Store> = (0..HANDLES)
        .map(|_| Store::open_in_memory().unwrap())
        .collect();
    let start = Instant::now();
    for store in in_memory {
        drop(store);
    }
    let took = start.elapsed();
    println!("{HANDLES} in-memory drops: {took:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");
}

/// Many live handles at once (one watchdog thread each) all work and all shut down.
#[test]
fn w02_many_simultaneous_handles_work() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("many.db");
    Store::open(&path)
        .unwrap()
        .save_model(&good_model())
        .unwrap();
    let handles: Vec<Store> = (0..64)
        .map(|_| Store::open_read_only(&path).unwrap())
        .collect();
    for s in &handles {
        assert_eq!(s.load_model().unwrap().len(), 1);
    }
    let start = Instant::now();
    drop(handles);
    assert!(start.elapsed() < Duration::from_secs(10));
}

// ========================================================= Windows paths ===

#[cfg(windows)]
mod windows {
    use super::*;

    /// G17: a `:` after the drive prefix is refused (`InvalidInput`) by both open calls, nothing
    /// is created, and an existing file's hidden stream is not created either.
    #[test]
    fn n01_alternate_data_stream_names_are_refused_everywhere_in_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.db");
        Store::open(&real)
            .unwrap()
            .save_model(&good_model())
            .unwrap();
        let before = snapshot(dir.path());
        let mut bad = vec![
            dir.path().join("real.db:alt"),
            dir.path().join("real.db:alt:$DATA"),
            dir.path().join("real.db::$DATA"),
            dir.path().join("real.db:Zone.Identifier"),
            dir.path().join("new.db:stream"),
            dir.path().join("dir:colon").join("x.db"),
        ];
        // Same thing through a verbatim path.
        let verbatim = std::fs::canonicalize(dir.path()).unwrap();
        bad.push(verbatim.join("real.db:alt"));
        for p in &bad {
            for (what, r) in [
                ("open", Store::open(p).map(|_| ())),
                ("open_read_only", Store::open_read_only(p).map(|_| ())),
            ] {
                match r {
                    Err(StoreError::InvalidInput(_)) => {}
                    other => panic!(
                        "{what}({}): expected InvalidInput, got {other:?}",
                        p.display()
                    ),
                }
            }
        }
        assert_eq!(snapshot(dir.path()), before, "{:?}", names(dir.path()));
    }

    #[test]
    fn n02_verbatim_and_mixed_separator_paths_still_open() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real db.db");
        Store::open(&real)
            .unwrap()
            .save_model(&good_model())
            .unwrap();
        let verbatim = std::fs::canonicalize(&real).unwrap();
        assert!(verbatim.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(
            Store::open_read_only(&verbatim)
                .unwrap()
                .load_model()
                .unwrap()
                .len(),
            1
        );
        let forward = PathBuf::from(real.to_string_lossy().replace('\\', "/"));
        assert_eq!(
            Store::open_read_only(&forward)
                .unwrap()
                .load_model()
                .unwrap()
                .len(),
            1
        );
        let dotted = dir.path().join(".").join("real db.db");
        assert_eq!(
            Store::open_read_only(&dotted)
                .unwrap()
                .load_model()
                .unwrap()
                .len(),
            1
        );
    }

    /// The `NUL` device is not a file: it must fail closed, never "succeed" and swallow writes.
    #[test]
    fn n03_the_nul_device_name_is_refused_and_creates_nothing() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["NUL", "nul", "Nul"] {
            let p = dir.path().join(name);
            assert!(Store::open(&p).is_err(), "{name}");
            assert!(Store::open_read_only(&p).is_err(), "{name}");
        }
        assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
    }

    /// Trailing dots and spaces are stripped by Win32, so `x.db.` is `x.db`: both names must
    /// reach the same file and never create a second database.
    #[test]
    fn n04_trailing_dot_and_space_names_do_not_fork_the_database() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("x.db");
        Store::open(&real)
            .unwrap()
            .save_model(&good_model())
            .unwrap();
        for alias in ["x.db.", "x.db "] {
            let p = dir.path().join(alias);
            if let Ok(s) = Store::open_read_only(&p) {
                assert_eq!(s.load_model().unwrap().len(), 1, "{alias:?}");
            }
        }
        let listing = names(dir.path())
            .into_iter()
            .filter(|n| !n.ends_with("-wal") && !n.ends_with("-shm"))
            .collect::<Vec<_>>();
        assert_eq!(listing, ["x.db"]);
    }
}
