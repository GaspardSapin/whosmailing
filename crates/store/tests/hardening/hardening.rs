//! Hardening tests of `whosmailing-store` (SECURITY.md G1, G5, G7, G8, G10 and the
//! QA-2 truncation / host-link / refused-file findings).
//!
//! - SEC-a: hostile but valid-looking databases (views, triggers, extra or
//!   altered objects, oversized values) are refused or bounded;
//! - SEC-b: paths are never URIs;
//! - SEC-c: `Store::open_read_only`;
//! - SEC-d: private permissions and symlink refusal (Unix only).

use crate::common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use whosmailing_model::{DemoConfig, MessageInput, Model, PartyInput, generate};
use whosmailing_store::{SCHEMA_VERSION, Store, StoreError};

fn demo(count: u32, seed: u64) -> Model {
    generate(&DemoConfig {
        count,
        seed,
        ..DemoConfig::default()
    })
}

/// A closed, checkpointed database holding `count` demo rows.
fn saved_db(name: &str, count: u32) -> (tempfile::TempDir, PathBuf, Model) {
    let (dir, path) = common::temp_db(name);
    let model = demo(count, 4);
    Store::open(&path).unwrap().save_model(&model).unwrap();
    (dir, path, model)
}

/// Runs `sql` on a raw connection (no WhosMailing checks) and closes it.
fn tamper(path: &Path, sql: &str) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(sql).unwrap();
}

fn assert_corrupt<T>(r: Result<T, StoreError>, what: &str) -> String {
    match r {
        Err(StoreError::Corrupt(msg)) => msg,
        Err(e) => panic!("{what}: expected Corrupt, got {e:?}"),
        Ok(_) => panic!("{what}: expected Corrupt, got Ok"),
    }
}

// ================================================= SEC-a: hostile files ===

/// The G1 attack: `messages` replaced by a view over an infinite recursive CTE.
/// Before the fix `info` hung forever; now the schema check refuses it at open.
#[test]
fn view_replacing_a_table_is_refused_without_hanging() {
    let (_dir, path, _) = saved_db("view.db", 500);
    tamper(
        &path,
        "DROP TABLE messages;
         CREATE VIEW messages AS WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c)
           SELECT x AS mailbox_id, x AS uid, x AS gm_msgid, x AS size, x AS day, x AS flags,
                  x AS label_set, x AS party_id FROM c;",
    );
    let start = Instant::now();
    let msg = assert_corrupt(Store::open(&path), "view as table");
    assert!(msg.contains("view"), "{msg}");
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "open took too long"
    );
    assert_corrupt(Store::open_read_only(&path), "view as table (read-only)");
}

#[test]
fn view_returning_huge_strings_is_refused() {
    let (_dir, path, _) = saved_db("bigview.db", 500);
    tamper(
        &path,
        "DROP TABLE names;
         CREATE VIEW names AS SELECT 0 AS id, hex(zeroblob(150000000)) AS value;",
    );
    assert_corrupt(Store::open(&path), "string-bomb view");
}

#[test]
fn trigger_extra_table_and_extra_index_are_refused() {
    let cases = [
        (
            "trigger",
            "CREATE TRIGGER evil AFTER INSERT ON messages BEGIN DELETE FROM names; END;",
        ),
        ("extra table", "CREATE TABLE sneaky (x INTEGER);"),
        ("extra index", "CREATE INDEX msg_day ON messages (day);"),
        ("extra view", "CREATE VIEW v AS SELECT id FROM names;"),
    ];
    for (what, sql) in cases {
        let (_dir, path, _) = saved_db("extra.db", 300);
        tamper(&path, sql);
        let msg = assert_corrupt(Store::open(&path), what);
        assert!(msg.contains("unexpected"), "{what}: {msg}");
    }
}

#[test]
fn altered_table_definition_is_refused() {
    let (_dir, path, _) = saved_db("altered.db", 300);
    tamper(
        &path,
        "ALTER TABLE names ADD COLUMN extra TEXT DEFAULT 'x';",
    );
    let msg = assert_corrupt(Store::open(&path), "added column");
    assert!(msg.contains("differs"), "{msg}");

    // Same table, different definition (a CHECK constraint that is not ours).
    let (_dir, path, _) = saved_db("altered2.db", 300);
    tamper(
        &path,
        "PRAGMA writable_schema = ON;
         UPDATE sqlite_schema SET sql = replace(sql, 'value TEXT NOT NULL', 'value TEXT')
           WHERE name = 'labels';",
    );
    assert_corrupt(Store::open(&path), "weakened constraint");
}

#[test]
fn missing_table_is_refused_at_open() {
    let (_dir, path, _) = saved_db("missing.db", 300);
    tamper(&path, "DROP TABLE label_sets;");
    let msg = assert_corrupt(Store::open(&path), "dropped table");
    assert!(msg.contains("missing"), "{msg}");
}

#[test]
fn whitespace_differences_in_the_schema_sql_are_tolerated() {
    let (_dir, path, model) = saved_db("ws.db", 300);
    tamper(
        &path,
        "PRAGMA writable_schema = ON;
         UPDATE sqlite_schema SET sql = replace(sql, 'id INTEGER PRIMARY KEY, value', 'id INTEGER PRIMARY KEY,   value')
           WHERE name = 'domains';",
    );
    assert_eq!(Store::open(&path).unwrap().load_model().unwrap(), model);
}

/// A refused database must be left exactly as it was (QA-2).
#[test]
fn refused_files_are_left_byte_identical() {
    // Foreign SQLite file (tables, no WhosMailing version), foreign application id,
    // newer schema in rollback-journal mode, and a tampered WhosMailing database.
    let mut files: Vec<(&str, PathBuf, tempfile::TempDir)> = Vec::new();
    {
        let (dir, path) = common::temp_db("foreign.db");
        let c = Connection::open(&path).unwrap();
        c.execute_batch("CREATE TABLE t (x); INSERT INTO t VALUES (1);")
            .unwrap();
        files.push(("foreign tables", path, dir));
    }
    {
        let (dir, path) = common::temp_db("app.db");
        let c = Connection::open(&path).unwrap();
        c.execute_batch("PRAGMA application_id = 1234; CREATE TABLE t (x);")
            .unwrap();
        files.push(("foreign application_id", path, dir));
    }
    {
        let (dir, path, _) = saved_db("newer.db", 200);
        tamper(
            &path,
            &format!(
                "PRAGMA journal_mode = DELETE; PRAGMA user_version = {};",
                SCHEMA_VERSION + 1
            ),
        );
        files.push(("newer schema", path, dir));
    }
    {
        let (dir, path, _) = saved_db("trigger.db", 200);
        tamper(
            &path,
            "PRAGMA journal_mode = DELETE;
             CREATE TRIGGER t AFTER INSERT ON names BEGIN SELECT 1; END;",
        );
        files.push(("trigger", path, dir));
    }
    for (what, path, _dir) in &files {
        let before = std::fs::read(path).unwrap();
        assert!(Store::open(path).is_err(), "{what}: open succeeded");
        assert!(
            Store::open_read_only(path).is_err(),
            "{what}: read-only open succeeded"
        );
        assert!(
            before == std::fs::read(path).unwrap(),
            "{what}: refused file was modified"
        );
    }
}

/// Oversized values are refused on load (`Corrupt`), never loaded.
#[test]
fn oversized_values_are_refused_on_load() {
    // An address above the 4 KiB cap, inserted behind the store's back.
    let (_dir, path, _) = saved_db("longaddr.db", 300);
    let huge = "a".repeat(5_000);
    let conn = Connection::open(&path).unwrap();
    conn.execute(
        "UPDATE addresses SET value = ?1 WHERE id = 1",
        [huge.as_str()],
    )
    .unwrap();
    drop(conn);
    let store = Store::open(&path).unwrap();
    assert_corrupt(store.load_model(), "5000-byte address");

    // A name above SQLITE_LIMIT_LENGTH (1 MiB): the length limit triggers.
    let (_dir, path, _) = saved_db("longname.db", 300);
    let conn = Connection::open(&path).unwrap();
    conn.execute(
        "UPDATE names SET value = ?1 WHERE id = 1",
        [&"n".repeat(2 << 20)],
    )
    .unwrap();
    drop(conn);
    let store = Store::open(&path).unwrap();
    assert_corrupt(store.load_model(), "2 MiB name");
}

/// The save side refuses what `load_model` would refuse, so a database never
/// holds an unreadable value.
#[test]
fn oversized_address_is_refused_on_save() {
    let mut store = Store::open_in_memory().unwrap();
    let long = format!("{}@x.example", "a".repeat(5_000));
    let mut m = Model::new();
    m.append(&[MessageInput {
        uid: 1,
        party: Some(PartyInput {
            addr: &long,
            name: "",
            host: "x.example",
            domain: "x.example",
        }),
        ..MessageInput::default()
    }]);
    match store.save_model(&m) {
        Err(StoreError::InvalidInput(msg)) => assert!(msg.contains("address"), "{msg}"),
        Err(e) => panic!("expected InvalidInput, got {e:?}"),
        Ok(_) => panic!("expected InvalidInput, got Ok"),
    }
    assert_eq!(store.message_count().unwrap(), 0, "nothing was written");
}

// ====================================================== SEC-b: paths ===

/// A relative name is resolved against the current directory, whatever it
/// looks like. Serialised: it changes the process working directory.
#[test]
fn relative_paths_become_absolute() {
    static CWD: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = CWD.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let old = std::env::current_dir().unwrap();
    std::env::set_current_dir(dir.path()).unwrap();
    let result = std::panic::catch_unwind(|| {
        let mut s = Store::open(Path::new("rel/plain.db")).unwrap();
        s.save_model(&demo(50, 1)).unwrap();
        drop(s);
        // `./` forms and bare names too.
        drop(Store::open(Path::new("./dot.db")).unwrap());
        drop(Store::open(Path::new("bare.db")).unwrap());
    });
    std::env::set_current_dir(old).unwrap();
    result.unwrap();
    assert!(dir.path().join("rel").join("plain.db").is_file());
    assert!(dir.path().join("dot.db").is_file());
    assert!(dir.path().join("bare.db").is_file());
}

/// G5: `file:x.db?mode=memory` must create a file with that literal name, not an
/// in-memory database. (Unix only: `:` and `?` are not valid in Windows names.)
#[cfg(unix)]
#[test]
fn file_uri_is_a_plain_file_name() {
    static CWD: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = CWD.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let old = std::env::current_dir().unwrap();
    std::env::set_current_dir(dir.path()).unwrap();
    let result = std::panic::catch_unwind(|| {
        let mut s = Store::open(Path::new("file:x.db?mode=memory")).unwrap();
        s.save_model(&demo(50, 1)).unwrap();
        drop(s);
        drop(Store::open(Path::new("file:plain.db")).unwrap());
    });
    std::env::set_current_dir(old).unwrap();
    result.unwrap();
    let on_disk = std::fs::metadata(dir.path().join("file:x.db?mode=memory")).unwrap();
    assert!(on_disk.len() > 0, "the data went to a real file");
    assert!(dir.path().join("file:plain.db").is_file());
    assert!(!dir.path().join("plain.db").exists());
}

// ================================================ SEC-c: read-only open ===

#[test]
fn read_only_open_of_a_missing_file_is_not_found_and_creates_nothing() {
    let (dir, path) = common::temp_db("nope/missing.db");
    match Store::open_read_only(&path) {
        Err(StoreError::NotFound(_)) => {}
        other => panic!("expected NotFound, got {:?}", other.err()),
    }
    assert!(!path.exists());
    assert!(
        !dir.path().join("nope").exists(),
        "directory must not be created"
    );
}

#[test]
fn read_only_open_loads_and_refuses_writes() {
    let (_dir, path, model) = saved_db("ro.db", 2_000);
    let before = std::fs::read(&path).unwrap();
    let mut ro = Store::open_read_only(&path).unwrap();
    assert_eq!(ro.schema_version(), SCHEMA_VERSION);
    assert_eq!(ro.message_count().unwrap(), 2_000);
    assert_eq!(ro.load_model().unwrap(), model);
    assert!(ro.set_meta("k", "v").is_err());
    assert!(ro.save_model(&demo(10, 9)).is_err());
    assert!(ro.clear_model().is_err());
    drop(ro);
    assert!(before == std::fs::read(&path).unwrap(), "file was modified");
}

/// `info`-style commands must not turn a stranger's file into a WhosMailing one.
#[test]
fn read_only_open_never_initialises_or_migrates() {
    // 0-byte file and an empty SQLite file stay as they are.
    let (_dir, path) = common::temp_db("zero.db");
    std::fs::write(&path, b"").unwrap();
    assert_corrupt(Store::open_read_only(&path), "0-byte file");
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);

    let (_dir, path) = common::temp_db("empty-sqlite.db");
    drop(Connection::open(&path).unwrap());
    let before = std::fs::read(&path).unwrap();
    assert_corrupt(Store::open_read_only(&path), "empty SQLite file");
    assert!(before == std::fs::read(&path).unwrap());

    // Foreign tables, garbage, newer schema.
    let (_dir, path) = common::temp_db("foreign.db");
    tamper(&path, "CREATE TABLE t (x);");
    assert_corrupt(Store::open_read_only(&path), "foreign tables");

    let (_dir, path) = common::temp_db("garbage.db");
    std::fs::write(&path, vec![0x5Au8; 8192]).unwrap();
    assert!(matches!(
        Store::open_read_only(&path),
        Err(StoreError::Sqlite(_))
    ));

    let (_dir, path, _) = saved_db("newer.db", 100);
    tamper(
        &path,
        &format!("PRAGMA user_version = {};", SCHEMA_VERSION + 1),
    );
    assert!(matches!(
        Store::open_read_only(&path),
        Err(StoreError::SchemaTooNew { .. })
    ));
}

#[test]
fn read_only_open_keeps_a_rollback_journal_database_as_is() {
    let (_dir, path, model) = saved_db("delete-mode.db", 500);
    tamper(&path, "PRAGMA journal_mode = DELETE;");
    let before = std::fs::read(&path).unwrap();
    let ro = Store::open_read_only(&path).unwrap();
    assert_eq!(ro.load_model().unwrap(), model);
    drop(ro);
    assert!(before == std::fs::read(&path).unwrap());
    let mode: String = Connection::open(&path)
        .unwrap()
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "delete", "journal mode must not change");
}

#[test]
fn read_only_handle_sees_a_live_writer() {
    let (_dir, path) = common::temp_db("live.db");
    let mut rw = Store::open(&path).unwrap();
    let model = demo(3_000, 6);
    rw.save_model(&model).unwrap();
    let ro = Store::open_read_only(&path).unwrap();
    assert_eq!(ro.load_model().unwrap(), model);
    let more = demo(3_000, 6);
    rw.save_model(&more).unwrap();
    assert_eq!(ro.message_count().unwrap(), 3_000);
}

// ============================================ open_existing (never creates) ===

/// Every entry under `dir` (recursively) with its length, sorted: a missing file or
/// directory, and any stray `-wal` / `-shm`, would show up as a difference.
fn tree(dir: &Path) -> Vec<(String, u64)> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, u64)>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let p = e.path();
            let rel = p.strip_prefix(base).unwrap().display().to_string();
            let meta = e.metadata().unwrap();
            out.push((rel, if meta.is_dir() { 0 } else { meta.len() }));
            if meta.is_dir() {
                walk(&p, base, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

#[test]
fn open_existing_of_a_missing_file_is_not_found_and_creates_nothing() {
    let (dir, path) = common::temp_db("absent.db");
    let before = tree(dir.path());
    match Store::open_existing(&path) {
        Err(StoreError::NotFound(msg)) => assert!(msg.contains("absent.db"), "{msg}"),
        other => panic!("expected NotFound, got {:?}", other.err()),
    }
    assert!(!path.exists(), "the file must not be created");
    assert_eq!(tree(dir.path()), before);

    // A missing directory is not created either, and is the same verdict.
    let (dir, path) = common::temp_db("nope/deeper/missing.db");
    assert!(matches!(
        Store::open_existing(&path),
        Err(StoreError::NotFound(_))
    ));
    assert!(
        !dir.path().join("nope").exists(),
        "directory must not be created"
    );

    // `open_existing` and `open` differ exactly there: `open` creates it.
    drop(Store::open(&path).unwrap());
    assert!(path.exists());
}

/// A path that names a directory is not a database and nothing appears next to it.
#[test]
fn open_existing_of_a_directory_is_an_error_and_creates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let before = tree(dir.path());
    assert!(Store::open_existing(dir.path()).is_err());
    assert_eq!(tree(dir.path()), before);
}

/// Same validation, hardening and write access as `open` on a real database, and
/// it sees (and extends) what another handle wrote.
#[test]
fn open_existing_opens_loads_and_writes_like_open() {
    let (_dir, path, model) = saved_db("existing.db", 2_000);
    let mut store = Store::open_existing(&path).unwrap();
    assert_eq!(store.schema_version(), SCHEMA_VERSION);
    assert_eq!(store.message_count().unwrap(), 2_000);
    assert_eq!(store.load_model().unwrap(), model);
    // Read-write: meta and a checkpointing clear both work.
    store.set_meta("k", "v").unwrap();
    assert_eq!(store.meta("k").unwrap().as_deref(), Some("v"));
    store.clear_model().unwrap();
    assert_eq!(store.message_count().unwrap(), 0);
    drop(store);
    // The data written through it is durable and readable by a plain `open`.
    let again = Store::open(&path).unwrap();
    assert_eq!(again.meta("k").unwrap().as_deref(), Some("v"));
    assert_eq!(again.message_count().unwrap(), 0);
}

/// An existing but still empty file is initialised exactly as `open` does: the file
/// exists, so nothing is created; what it becomes is the caller's choice of file.
#[test]
fn open_existing_initialises_an_existing_empty_file_like_open() {
    let (_dir, path) = common::temp_db("empty.db");
    std::fs::write(&path, b"").unwrap();
    let store = Store::open_existing(&path).unwrap();
    assert_eq!(store.schema_version(), SCHEMA_VERSION);
    drop(store);
    assert!(Store::open_read_only(&path).is_ok());
}

/// It checkpoints the WAL of a database that a crashed run left behind, which is
/// what `--force` needs it for.
#[test]
fn open_existing_checkpoints_a_left_over_wal() {
    let (_dir, path, model) = saved_db("wal.db", 1_000);
    {
        let mut live = Store::open(&path).unwrap();
        live.set_meta("late", "1").unwrap();
        std::mem::forget(live); // simulate a run that never closed its handle
    }
    let mut store = Store::open_existing(&path).unwrap();
    assert_eq!(store.meta("late").unwrap().as_deref(), Some("1"));
    assert_eq!(store.load_model().unwrap(), model);
    store.clear_model().unwrap(); // checkpoints the WAL
}

/// A refused file is refused the same way as by `open`, and stays byte-identical.
#[test]
fn open_existing_refuses_what_open_refuses_and_leaves_the_file_alone() {
    let (dir, path) = common::temp_db("foreign.db");
    tamper(&path, "CREATE TABLE t (x);");
    let before = std::fs::read(&path).unwrap();
    let listing = tree(dir.path());
    assert_corrupt(Store::open_existing(&path), "foreign tables");
    assert!(before == std::fs::read(&path).unwrap(), "file modified");
    assert_eq!(tree(dir.path()), listing);

    let (_dir, path) = common::temp_db("garbage.db");
    std::fs::write(&path, vec![0x5Au8; 8192]).unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(Store::open_existing(&path).is_err());
    assert!(before == std::fs::read(&path).unwrap(), "file modified");

    let (_dir, path, _) = saved_db("newer.db", 100);
    tamper(
        &path,
        &format!("PRAGMA user_version = {};", SCHEMA_VERSION + 1),
    );
    assert!(matches!(
        Store::open_existing(&path),
        Err(StoreError::SchemaTooNew { .. })
    ));

    let (_dir, path, _) = saved_db("view.db", 100);
    tamper(
        &path,
        "DROP TABLE names; CREATE VIEW names AS SELECT 0 AS id, 'x' AS value;",
    );
    assert_corrupt(Store::open_existing(&path), "view as table");
}

/// A relative `file:` name is a plain file name here too (never a URI): with no file by
/// that name the answer is `NotFound`, not an in-memory database. (On Windows the `:` is
/// refused first, as for `open`.)
#[test]
fn open_existing_treats_a_file_uri_as_a_plain_missing_name() {
    let name = Path::new("file:open-existing-never-created.db?mode=memory");
    let r = Store::open_existing(name);
    if cfg!(windows) {
        assert!(
            matches!(r, Err(StoreError::InvalidInput(_))),
            "{:?}",
            r.err()
        );
    } else {
        assert!(matches!(r, Err(StoreError::NotFound(_))), "{:?}", r.err());
    }
    assert!(!name.exists());
}

// ===================================================== QA-3 / QA-4 extras ===

fn one_party(uid: u32, host: &str, domain: &str) -> MessageInput<'static> {
    // Leak the small strings: test-only convenience for a 'static input.
    let host: &'static str = Box::leak(host.to_owned().into_boxed_str());
    let domain: &'static str = Box::leak(domain.to_owned().into_boxed_str());
    let addr: &'static str = Box::leak(format!("u{uid}@{host}").into_boxed_str());
    MessageInput {
        uid,
        party: Some(PartyInput {
            addr,
            name: "",
            host,
            domain,
        }),
        ..MessageInput::default()
    }
}

/// QA-3 across a reopen: the unlinked hosts are rediscovered from the database.
#[test]
fn host_link_is_written_after_a_reopen() {
    let (_dir, path) = common::temp_db("link-reopen.db");
    let mut m = Model::new();
    m.append(&[
        one_party(1, "a.example", ""),
        one_party(2, "b.example", ""),
        one_party(3, "lan", ""), // never gets a domain
    ]);
    Store::open(&path).unwrap().save_model(&m).unwrap();

    // Fresh handle, model loaded from the database, then the links are learned.
    let mut s = Store::open(&path).unwrap();
    let mut m = s.load_model().unwrap();
    m.append(&[
        one_party(4, "a.example", "a.example"),
        one_party(5, "b.example", "b.example"),
    ]);
    s.save_model(&m).unwrap();
    // `lan` stays unlinked and costs no write; a later save is a no-op.
    s.save_model(&m).unwrap();
    drop(s);
    let back = Store::open(&path).unwrap().load_model().unwrap();
    assert_eq!(back.dict().host_domains(), m.dict().host_domains());
    let lan = back.dict().hosts().lookup("lan").unwrap();
    assert_eq!(back.dict().host_domain(lan), 0);
    let a = back.dict().hosts().lookup("a.example").unwrap();
    assert_ne!(back.dict().host_domain(a), 0);
}

#[test]
fn truncated_files_are_corrupt_not_a_sqlite_error() {
    let (_dir, path, _) = saved_db("trunc.db", 20_000);
    let full = std::fs::read(&path).unwrap();
    assert_eq!(full.len() % 4096, 0);
    for cut in [1usize, 100, 2_000, 4_095, 4_096, 8_192, 100_000] {
        let p = path.with_file_name(format!("cut-{cut}.db"));
        std::fs::write(&p, &full[..full.len() - cut]).unwrap();
        let msg = assert_corrupt(Store::open(&p), &format!("cut {cut}"));
        assert!(!msg.is_empty());
        assert_corrupt(Store::open_read_only(&p), &format!("cut {cut} (read-only)"));
        assert_eq!(
            std::fs::read(&p).unwrap().len(),
            full.len() - cut,
            "refused file changed size"
        );
    }
}

/// A stub shorter than a page is damage, not an empty database to initialise
/// (some SQLite builds read a 1-byte file as empty and would overwrite it).
#[test]
fn tiny_stub_files_are_refused_and_untouched() {
    let (_dir, path, _) = saved_db("stubsrc.db", 2_000);
    let full = std::fs::read(&path).unwrap();
    for keep in [1usize, 16, 99, 100, 512, 4_095] {
        let p = path.with_file_name(format!("stub-{keep}.db"));
        std::fs::write(&p, &full[..keep]).unwrap();
        assert!(Store::open(&p).is_err(), "keep {keep}: open succeeded");
        assert!(Store::open_read_only(&p).is_err(), "keep {keep}: read-only");
        assert!(
            std::fs::read(&p).unwrap() == full[..keep],
            "keep {keep}: stub was modified"
        );
    }
}

/// With frames in the WAL the main file may be shorter than `page_count` pages:
/// that is a healthy state and must open.
#[test]
fn live_wal_database_with_short_main_file_opens() {
    let (_dir, path) = common::temp_db("live-wal.db");
    let mut writer = Store::open(&path).unwrap();
    let m = demo(8_000, 2);
    writer.persist_rows(&m, 0..8_000).unwrap(); // no checkpoint
    let conn = Connection::open(&path).unwrap();
    let pages: i64 = conn
        .query_row("PRAGMA page_count", [], |r| r.get(0))
        .unwrap();
    let size: i64 = conn
        .query_row("PRAGMA page_size", [], |r| r.get(0))
        .unwrap();
    drop(conn);
    let len = std::fs::metadata(&path).unwrap().len();
    assert!(
        len < (pages * size) as u64,
        "precondition: the WAL extends the database ({len} vs {})",
        pages * size
    );
    let reader = Store::open(&path).unwrap();
    assert_eq!(reader.load_model().unwrap().len(), 8_000);
    assert_eq!(
        Store::open_read_only(&path)
            .unwrap()
            .message_count()
            .unwrap(),
        8_000
    );
}

// ====================== G12 / G13 / G17: b-tree replay, schema, streams ===

/// Big-endian `u16` at `at`.
fn be16(d: &[u8], at: usize) -> usize {
    usize::from(u16::from_be_bytes([d[at], d[at + 1]]))
}

/// Big-endian `u32` at `at`.
fn be32(d: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

/// Page size and root page of `messages` in a closed file, which is also turned
/// into a rollback-journal database (one file, no `-wal`).
fn page_size_and_messages_root(path: &Path) -> (usize, u32) {
    let conn = Connection::open(path).unwrap();
    let _mode: String = conn
        .query_row("PRAGMA journal_mode = DELETE", [], |r| r.get(0))
        .unwrap();
    let ps: i64 = conn
        .query_row("PRAGMA page_size", [], |r| r.get(0))
        .unwrap();
    let root: i64 = conn
        .query_row(
            "SELECT rootpage FROM sqlite_schema WHERE name = 'messages'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    (ps as usize, root as u32)
}

/// Byte offset of page `n` (1-based) in a file of `ps`-byte pages.
fn page_at(ps: usize, n: u32) -> usize {
    (n as usize - 1) * ps
}

/// Leftmost leaf page of the `messages` b-tree.
fn first_leaf(d: &[u8], ps: usize, root: u32) -> u32 {
    let mut n = root;
    loop {
        let o = page_at(ps, n);
        match d[o] {
            0x0A => return n,
            0x02 => n = be32(d, o + be16(d, o + 12)),
            t => panic!("unexpected b-tree page type {t:#x}"),
        }
    }
}

/// Rewrites the `messages` b-tree of the (closed) database `path` into a DAG:
/// every interior page points to the same child over and over, `depth` levels
/// deep, so a full scan visits `fan_out^depth` leaves. The file keeps the exact
/// schema and a valid header; only an integrity check can see the sharing. With
/// `pad_mib` the file is zero-extended to that size (`quick_check` is skipped
/// above 256 MiB). Returns the fan-out.
fn make_shared_page_btree(path: &Path, depth: u32, pad_mib: u64) -> usize {
    let (ps, root) = page_size_and_messages_root(path);
    let mut d = std::fs::read(path).unwrap();
    let mut npages = d.len() / ps;
    let r = page_at(ps, root);
    assert_eq!(d[r], 0x02, "messages root must be an interior index page");
    let leaf = be32(&d, r + 8);
    let l = page_at(ps, leaf);
    assert_eq!(d[l], 0x0A, "the rightmost child must be a leaf");
    let p0 = be16(&d, l + 8);
    let plen = usize::from(d[l + p0]);
    assert!(plen < 0x80);
    let cell: Vec<u8> = d[l + p0..l + p0 + 1 + plen].to_vec();

    let interior = |child: u32| -> (Vec<u8>, usize) {
        let csz = 4 + cell.len();
        let m = (ps - 12) / (2 + csz);
        let start = ps - m * csz;
        let mut pg = vec![0u8; ps];
        pg[0] = 0x02;
        pg[3..5].copy_from_slice(&(m as u16).to_be_bytes());
        pg[5..7].copy_from_slice(&(start as u16).to_be_bytes());
        pg[8..12].copy_from_slice(&child.to_be_bytes());
        for i in 0..m {
            let off = start + i * csz;
            pg[12 + 2 * i..14 + 2 * i].copy_from_slice(&(off as u16).to_be_bytes());
            pg[off..off + 4].copy_from_slice(&child.to_be_bytes());
            pg[off + 4..off + csz].copy_from_slice(&cell);
        }
        (pg, m)
    };
    let mut child = leaf;
    for _ in 0..depth - 1 {
        let (pg, _) = interior(child);
        d.extend_from_slice(&pg);
        npages += 1;
        child = npages as u32;
    }
    let (pg, m) = interior(child);
    d[r..r + ps].copy_from_slice(&pg);
    let total = if pad_mib > 0 {
        ((pad_mib << 20) as usize) / ps
    } else {
        npages
    };
    d[28..32].copy_from_slice(&(total as u32).to_be_bytes());
    let counter: [u8; 4] = d[24..28].try_into().unwrap();
    d[92..96].copy_from_slice(&counter); // version-valid-for
    std::fs::write(path, &d).unwrap();
    if pad_mib > 0 {
        let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        f.set_len((total * ps) as u64).unwrap();
    }
    m + 1
}

/// G12: a `messages` b-tree made of shared pages is refused at once (small files
/// get `quick_check`) instead of being walked for ever.
#[test]
fn shared_page_btree_is_refused_quickly() {
    let (_dir, path, _) = saved_db("dag-small.db", 5_000);
    let fan_out = make_shared_page_btree(&path, 5, 0);
    assert!(fan_out > 50, "fan-out {fan_out}");
    let t = Instant::now();
    assert_corrupt(Store::open(&path), "shared pages (read-write)");
    assert_corrupt(Store::open_read_only(&path), "shared pages (read-only)");
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
}

/// G12 end to end, above the `quick_check` limit: 260 MiB of zero padding skip the
/// integrity check, yet open + load ends at once with `Corrupt` (strictly
/// increasing keys), and `message_count` -- a `count(*)` that never consults the
/// progress handler -- is cut off by the watchdog when the time budget (10 s plus
/// 1 s per 4 MiB = 75 s) expires. Before the fix both ran for ever.
/// Needs 260 MiB of disk and about 80 s.
#[test]
#[ignore = "260 MiB file, waits for the 75 s time budget; run with --release --ignored"]
fn padded_shared_page_btree_cannot_hang_the_reader() {
    let (_dir, path, _) = saved_db("dag-260.db", 5_000);
    make_shared_page_btree(&path, 5, 260);
    let t = Instant::now();
    let store = Store::open_read_only(&path).expect("quick_check is skipped above 256 MiB");
    let msg = assert_corrupt(store.load_model(), "padded shared pages");
    assert!(msg.contains("out of order"), "{msg}");
    let took = t.elapsed();
    println!("open + load refused in {took:?}: {msg}");
    assert!(took < Duration::from_secs(10), "{took:?}");

    let t = Instant::now();
    let err = store.message_count().expect_err("count(*) on shared pages");
    let took = t.elapsed();
    println!("message_count cut off after {took:?}: {err}");
    // An exceeded budget is a `Timeout` (G22), not corruption.
    assert!(
        matches!(
            err,
            StoreError::Timeout {
                secs: 75,
                operation: "the message count"
            }
        ),
        "{err:?}"
    );
    assert!(took >= Duration::from_secs(70), "{took:?}");
    assert!(took < Duration::from_secs(90), "{took:?}");
}

/// Offsets of the cells of the first `messages` leaf, in pointer order.
fn first_leaf_cells(d: &[u8], ps: usize, root: u32) -> Vec<usize> {
    let l = page_at(ps, first_leaf(d, ps, root));
    (0..be16(d, l + 3))
        .map(|i| l + be16(d, l + 8 + 2 * i))
        .collect()
}

/// G12(c): keys out of order inside a page are structurally valid (`quick_check`
/// does not compare index keys), so the loader must notice.
#[test]
fn out_of_order_message_keys_are_refused_on_load() {
    let (_dir, path, _) = saved_db("order.db", 5_000);
    let (ps, root) = page_size_and_messages_root(&path);
    let mut d = std::fs::read(&path).unwrap();
    let leaf = page_at(ps, first_leaf(&d, ps, root));
    // Swap the first two cell pointers.
    let first: [u8; 2] = d[leaf + 8..leaf + 10].try_into().unwrap();
    let second: [u8; 2] = d[leaf + 10..leaf + 12].try_into().unwrap();
    d[leaf + 8..leaf + 10].copy_from_slice(&second);
    d[leaf + 10..leaf + 12].copy_from_slice(&first);
    std::fs::write(&path, &d).unwrap();
    let store = Store::open(&path).expect("the structure is valid, quick_check passes");
    let msg = assert_corrupt(store.load_model(), "swapped cells");
    assert!(msg.contains("out of order"), "{msg}");
}

/// G12(c): a repeated key (third cell given the uid of the second) is refused.
#[test]
fn duplicate_message_keys_are_refused_on_load() {
    let (_dir, path, _) = saved_db("dup.db", 5_000);
    let (ps, root) = page_size_and_messages_root(&path);
    let mut d = std::fs::read(&path).unwrap();
    let cells = first_leaf_cells(&d, ps, root);
    // Cells 1 and 2 hold uids 2 and 3 (uid 1 is the zero-byte type 9).
    // Record: payload length, header size, serial types (mailbox_id = 0 is type 8
    // with no bytes; uid is type 1, one byte), then the uid byte.
    let uid_at = |c: usize| {
        assert_eq!(d[c + 2], 8, "mailbox_id is the constant 0");
        assert_eq!(d[c + 3], 1, "uid is a one-byte integer");
        c + 1 + usize::from(d[c + 1])
    };
    let (u0, u1) = (uid_at(cells[1]), uid_at(cells[2]));
    d[u1] = d[u0];
    std::fs::write(&path, &d).unwrap();
    let store = Store::open(&path).expect("no structural damage");
    let msg = assert_corrupt(store.load_model(), "duplicate key");
    assert!(msg.contains("duplicated"), "{msg}");
}

/// G13: U+00A0 is an identifier character for SQLite, not a separator; folding it
/// like a space hid `NOT<U+00A0>NULL` (a column without its constraint).
#[test]
fn non_ascii_schema_sql_is_refused() {
    for (name, table, old, new) in [
        (
            "nbsp-notnull.db",
            "meta",
            "value TEXT NOT NULL",
            "value TEXT NOT\u{a0}NULL",
        ),
        (
            "nbsp-pk.db",
            "labels",
            "id INTEGER PRIMARY KEY",
            "id INTEGER PRIMARY\u{a0}KEY",
        ),
        (
            "ideographic.db",
            "domains",
            "id INTEGER PRIMARY KEY,",
            "id INTEGER PRIMARY KEY,\u{3000}",
        ),
        (
            "comment.db",
            "domains",
            "id INTEGER PRIMARY KEY,",
            "id INTEGER PRIMARY KEY, /* \u{e9} */",
        ),
    ] {
        let (_dir, path, _) = saved_db(name, 300);
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("PRAGMA writable_schema = ON;").unwrap();
        let n = conn
            .execute(
                "UPDATE sqlite_schema SET sql = replace(sql, ?1, ?2) WHERE name = ?3",
                (old, new, table),
            )
            .unwrap();
        assert_eq!(n, 1, "{name}: the definition was patched");
        drop(conn);
        let msg = assert_corrupt(Store::open(&path), name);
        assert!(msg.contains("non-ASCII"), "{name}: {msg}");
        assert_corrupt(Store::open_read_only(&path), name);
    }
}

/// G13: every ASCII whitespace character SQLite treats as a separator is still
/// folded (tab, line feed, form feed, carriage return, space).
#[test]
fn ascii_whitespace_variants_of_the_schema_sql_are_tolerated() {
    let (_dir, path, model) = saved_db("ws-ascii.db", 300);
    tamper(
        &path,
        "PRAGMA writable_schema = ON;
         UPDATE sqlite_schema SET sql = replace(sql, 'id INTEGER PRIMARY KEY, value',
           'id INTEGER PRIMARY KEY,' || char(9, 10, 12, 13, 32) || 'value')
           WHERE name = 'domains';",
    );
    assert_eq!(Store::open(&path).unwrap().load_model().unwrap(), model);
}

/// G17: `file:plain.db` must not reach NTFS as the stream `plain.db` of a file
/// named `file`.
#[cfg(windows)]
#[test]
fn alternate_data_stream_paths_are_refused_on_windows() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["file:plain.db", "plain.db::$DATA", "base:stream:$DATA"] {
        let p = dir.path().join(name);
        match Store::open(&p) {
            Err(StoreError::InvalidInput(msg)) => assert!(msg.contains(':'), "{name}: {msg}"),
            Err(e) => panic!("{name}: expected InvalidInput, got {e:?}"),
            Ok(_) => panic!("{name}: opened"),
        }
        assert!(matches!(
            Store::open_read_only(&p),
            Err(StoreError::InvalidInput(_))
        ));
    }
    // A `:` in a directory component is refused as well.
    let nested = dir.path().join("dir:stream").join("a.db");
    assert!(matches!(
        Store::open(&nested),
        Err(StoreError::InvalidInput(_))
    ));
    // Nothing was created by any of the refused opens.
    let created: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
    assert!(created.is_empty(), "nothing was created: {created:?}");
    // The drive prefix itself is fine.
    let ok = dir.path().join("ok.db");
    drop(Store::open(&ok).unwrap());
    assert!(ok.is_file());
}

// ============ G19: rows sharing one overflow chain (memory blow-up) ===

/// SQLite varint (`v` < 2^56 here).
fn varint(mut v: u64) -> Vec<u8> {
    if v < 0x80 {
        return vec![v as u8];
    }
    let mut out = Vec::new();
    while v > 0 {
        out.push((v & 0x7F) as u8);
        v >>= 7;
    }
    out.reverse();
    let last = out.len() - 1;
    for b in &mut out[..last] {
        *b |= 0x80;
    }
    out
}

/// Rewrites the `names` b-tree of the (closed) database `path` so that it holds
/// `extra_rows` more rows than before (ids `0..rows`), each holding a
/// `text_len`-byte value whose overflow part is ONE shared chain (the G19 file:
/// the values add up to far more than the file).
/// The schema and header stay valid; every row has a distinct text (a unique
/// prefix in its local part), so nothing is deduplicated. With `pad_mib` the file
/// is zero-extended to that size (`quick_check` is skipped above 256 MiB).
fn make_shared_overflow_names(path: &Path, extra_rows: u32, text_len: usize, pad_mib: u64) {
    let conn = Connection::open(path).unwrap();
    let ps = conn
        .query_row("PRAGMA page_size", [], |r| r.get::<_, i64>(0))
        .unwrap() as usize;
    let root = conn
        .query_row(
            "SELECT rootpage FROM sqlite_schema WHERE name = 'names'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap() as usize;
    let existing: i64 = conn
        .query_row("SELECT count(*) FROM names", [], |r| r.get(0))
        .unwrap();
    drop(conn);
    let rows = u32::try_from(existing).unwrap() + extra_rows;

    let mut d = std::fs::read(path).unwrap();
    let mut npages = d.len() / ps;
    let mut new_page = |d: &mut Vec<u8>, content: &[u8]| -> u32 {
        assert_eq!(content.len(), ps);
        d.extend_from_slice(content);
        npages += 1;
        npages as u32
    };

    // Record: header (size, NULL for the rowid alias, TEXT of `text_len`) + text.
    let serial = varint(2 * text_len as u64 + 13);
    let mut hdr = varint(2 + serial.len() as u64);
    hdr.push(0);
    hdr.extend_from_slice(&serial);
    let payload = hdr.len() + text_len;
    let max_local = ps - 35;
    let min_local = (ps - 12) * 32 / 255 - 23;
    let k = min_local + (payload - min_local) % (ps - 4);
    let local = if k <= max_local { k } else { min_local };
    let ovf_len = payload - local;

    // The shared chain, pure ASCII.
    let chain_pages = ovf_len.div_ceil(ps - 4);
    let first_ovf = (d.len() / ps) as u32 + 1;
    for i in 0..chain_pages {
        let mut pg = vec![b'x'; ps];
        let next = if i + 1 < chain_pages {
            first_ovf + i as u32 + 1
        } else {
            0
        };
        pg[..4].copy_from_slice(&next.to_be_bytes());
        new_page(&mut d, &pg);
    }

    let cell = |rowid: u32| -> Vec<u8> {
        if rowid == 0 {
            // id 0 is the empty string of every pool.
            let mut c = varint(3);
            c.extend(varint(0));
            c.extend([3, 0, 13]);
            return c;
        }
        let mut local_bytes = hdr.clone();
        local_bytes.extend_from_slice(format!("{rowid:010}").as_bytes());
        local_bytes.resize(local, b'y');
        let mut c = varint(payload as u64);
        c.extend(varint(u64::from(rowid)));
        c.extend_from_slice(&local_bytes[..local]);
        c.extend_from_slice(&first_ovf.to_be_bytes());
        c
    };

    let mut leaves: Vec<(u32, u32)> = Vec::new(); // (page, max rowid)
    let mut cur: Vec<Vec<u8>> = Vec::new();
    let mut flush = |d: &mut Vec<u8>, cur: &mut Vec<Vec<u8>>, last: u32| {
        let mut pg = vec![0u8; ps];
        pg[0] = 0x0D;
        pg[3..5].copy_from_slice(&(cur.len() as u16).to_be_bytes());
        let mut off = ps;
        for (i, c) in cur.iter().enumerate() {
            off -= c.len();
            pg[off..off + c.len()].copy_from_slice(c);
            pg[8 + 2 * i..10 + 2 * i].copy_from_slice(&(off as u16).to_be_bytes());
        }
        pg[5..7].copy_from_slice(&(off as u16).to_be_bytes());
        leaves.push((new_page(d, &pg), last));
        cur.clear();
    };
    let mut used = 8;
    for r in 0..rows {
        let c = cell(r);
        if used + c.len() + 2 > ps {
            flush(&mut d, &mut cur, r - 1);
            used = 8;
        }
        used += c.len() + 2;
        cur.push(c);
    }
    flush(&mut d, &mut cur, rows - 1);

    let interior = |children: &[(u32, u32)]| -> Vec<u8> {
        let mut pg = vec![0u8; ps];
        pg[0] = 0x05;
        let (right, rest) = children.split_last().unwrap();
        pg[3..5].copy_from_slice(&(rest.len() as u16).to_be_bytes());
        let mut off = ps;
        for (i, (page, key)) in rest.iter().enumerate() {
            let mut c = page.to_be_bytes().to_vec();
            c.extend(varint(u64::from(*key)));
            off -= c.len();
            pg[off..off + c.len()].copy_from_slice(&c);
            pg[12 + 2 * i..14 + 2 * i].copy_from_slice(&(off as u16).to_be_bytes());
        }
        pg[5..7].copy_from_slice(&(off as u16).to_be_bytes());
        pg[8..12].copy_from_slice(&right.0.to_be_bytes());
        pg
    };
    const FAN: usize = 200;
    while leaves.len() > FAN {
        let level: Vec<(u32, u32)> = leaves
            .chunks(FAN)
            .map(|g| (new_page(&mut d, &interior(g)), g.last().unwrap().1))
            .collect();
        leaves = level;
    }
    let r = (root - 1) * ps;
    d[r..r + ps].copy_from_slice(&interior(&leaves));

    let total = if pad_mib > 0 {
        ((pad_mib << 20) as usize / ps).max(npages)
    } else {
        npages
    };
    d[28..32].copy_from_slice(&(total as u32).to_be_bytes());
    let counter: [u8; 4] = d[24..28].try_into().unwrap();
    d[92..96].copy_from_slice(&counter); // version-valid-for
    std::fs::write(path, &d).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_len((total * ps) as u64)
        .unwrap();
}

/// G19: below 256 MiB `quick_check` sees the shared overflow pages at open.
#[test]
fn shared_overflow_chain_is_refused_at_open_in_small_files() {
    let (_dir, path, _) = saved_db("ovf-small.db", 200);
    make_shared_overflow_names(&path, 40, 1_000_000, 0);
    assert_corrupt(Store::open_read_only(&path), "shared overflow (small file)");
}

/// G19 end to end, above the `quick_check` limit: 400 `names` rows of 1 MB share one
/// overflow chain inside a 260 MiB file. The loader used to intern all of it (the
/// full-size repro reached 12 GiB of commit and then panicked); the cumulative cap
/// "bytes read <= file size" now stops it with `Corrupt` after about 260 rows.
#[test]
fn shared_overflow_chain_cannot_blow_up_the_loader() {
    let (_dir, path, _) = saved_db("ovf-260.db", 200);
    make_shared_overflow_names(&path, 400, 1_000_000, 260);
    let store = Store::open_read_only(&path).expect("quick_check is skipped above 256 MiB");
    let t = Instant::now();
    let msg = assert_corrupt(store.load_model(), "shared overflow chain");
    assert!(
        msg.contains("names") && msg.contains("exceed") && msg.contains("overflow chain"),
        "{msg}"
    );
    assert!(t.elapsed() < Duration::from_secs(20), "{:?}", t.elapsed());
    // The same Store keeps working: the failure was a clean error.
    assert!(store.load_model().is_err());
}

// ============ G18: the header is judged before SQLite opens the file ===

/// Names of the entries of `dir`, sorted.
fn entries(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// Creates a WAL-mode SQLite file at `p` and runs `sql` in it (side files are
/// removed again when the connection closes).
fn wal_file(p: &Path, sql: &str) {
    let c = Connection::open(p).unwrap();
    c.query_row("PRAGMA journal_mode = WAL", [], |r| r.get::<_, String>(0))
        .unwrap();
    c.execute_batch(sql).unwrap();
}

/// G18: foreign WAL-mode files used to get a `-shm` (and an empty `-wal`) before
/// being refused; now nothing is created, nothing is deleted, nothing changes.
#[test]
fn read_only_refusal_leaves_no_side_files() {
    let mscn = i64::from(whosmailing_store::APPLICATION_ID);
    for (name, sql) in [
        (
            "foreign tables",
            "CREATE TABLE t (x); INSERT INTO t VALUES (1);".to_string(),
        ),
        (
            "foreign application_id",
            "PRAGMA application_id = 1234; CREATE TABLE t (x);".to_string(),
        ),
        (
            "WhosMailing id, version 0",
            format!("PRAGMA application_id = {mscn}; CREATE TABLE t (x);"),
        ),
        (
            "newer schema",
            format!(
                "PRAGMA application_id = {mscn}; PRAGMA user_version = {}; CREATE TABLE t (x);",
                SCHEMA_VERSION + 1
            ),
        ),
    ] {
        let (dir, path) = common::temp_db("foreign.db");
        wal_file(&path, &sql);
        // The helper connection is closed: SQLite removed its own side files.
        assert_eq!(entries(dir.path()), ["foreign.db"], "{name}: precondition");
        assert_eq!(
            std::fs::read(&path).unwrap()[18..20],
            [2, 2],
            "{name}: a WAL-mode header"
        );
        let before = std::fs::read(&path).unwrap();
        match Store::open_read_only(&path) {
            Err(StoreError::Corrupt(_) | StoreError::SchemaTooNew { .. }) => {}
            other => panic!("{name}: expected a refusal, got {:?}", other.err()),
        }
        assert_eq!(entries(dir.path()), ["foreign.db"], "{name}: side files");
        assert!(before == std::fs::read(&path).unwrap(), "{name}: modified");
    }
}

/// G18: SQLite deletes a stray `-wal` that sits next to a 0-byte file; the header
/// check refuses the empty file first and leaves the `-wal` alone. Garbage keeps
/// SQLite's own "not a database" error.
#[test]
fn read_only_refusal_keeps_a_stray_wal_and_the_garbage_error() {
    let (dir, path) = common::temp_db("zero.db");
    std::fs::write(&path, b"").unwrap();
    let wal = dir.path().join("zero.db-wal");
    std::fs::write(&wal, [7u8; 48]).unwrap();
    assert_corrupt(Store::open_read_only(&path), "0-byte file with a -wal");
    assert_eq!(std::fs::read(&wal).unwrap(), [7u8; 48]);
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);

    let (dir, path) = common::temp_db("junk.db");
    std::fs::write(&path, vec![0x5Au8; 8192]).unwrap();
    match Store::open_read_only(&path) {
        Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(f, _))) => {
            assert_eq!(f.code, rusqlite::ErrorCode::NotADatabase);
        }
        other => panic!("expected NotADatabase, got {:?}", other.err()),
    }
    assert_eq!(entries(dir.path()), ["junk.db"]);
}

/// G18 must not refuse a healthy database whose newest state exists only in the
/// `-wal` (its main file header may still say version 0).
#[test]
fn read_only_open_accepts_a_live_wal_database_whose_header_is_stale() {
    let (_dir, path) = common::temp_db("live-header.db");
    let mut writer = Store::open(&path).unwrap();
    let m = demo(3_000, 5);
    writer.persist_rows(&m, 0..3_000).unwrap(); // no checkpoint
    let ro = Store::open_read_only(&path).unwrap();
    assert_eq!(ro.message_count().unwrap(), 3_000);
}

// ======================= G10: links are refused on Windows ===

#[cfg(windows)]
#[test]
fn junctions_and_symlinks_are_refused_on_windows() {
    let dir = tempfile::tempdir().unwrap();
    let real_dir = dir.path().join("real");
    std::fs::create_dir(&real_dir).unwrap();
    let junction = dir.path().join("junction");
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&junction)
        .arg(&real_dir)
        .output()
        .unwrap();
    assert!(made.status.success(), "mklink /J failed");
    for r in [
        Store::open(&junction),
        Store::open_read_only(&junction),
        Store::open_existing(&junction),
    ] {
        match r {
            Err(StoreError::InvalidInput(msg)) => assert!(msg.contains("reparse"), "{msg}"),
            other => panic!("junction: expected InvalidInput, got {:?}", other.err()),
        }
    }
    assert!(
        std::fs::read_dir(&real_dir).unwrap().next().is_none(),
        "nothing was created through the junction"
    );

    // A file symlink needs a privilege (or developer mode): skipped without it.
    let real = dir.path().join("real.db");
    Store::open(&real)
        .unwrap()
        .save_model(&demo(100, 1))
        .unwrap();
    let before = std::fs::read(&real).unwrap();
    let link = dir.path().join("link.db");
    if std::os::windows::fs::symlink_file(&real, &link).is_ok() {
        for r in [
            Store::open(&link),
            Store::open_read_only(&link),
            Store::open_existing(&link),
        ] {
            assert!(
                matches!(r, Err(StoreError::InvalidInput(_))),
                "symlink was followed"
            );
        }
        assert!(before == std::fs::read(&real).unwrap());
    } else {
        eprintln!("file symlinks need a privilege here: symlink half skipped");
    }
    // Plain and not-yet-existing files are unaffected.
    assert_eq!(
        Store::open_read_only(&real)
            .unwrap()
            .message_count()
            .unwrap(),
        100
    );
    drop(Store::open(&dir.path().join("fresh.db")).unwrap());
}

// ========================================== SEC-d: Unix permissions ===

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn mode(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn data_dir_is_0700_and_database_files_are_0600() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("a").join("b");
        let path = nested.join("whosmailing.db");
        let mut s = Store::open(&path).unwrap();
        s.save_model(&demo(500, 1)).unwrap();
        assert_eq!(mode(&dir.path().join("a")), 0o700);
        assert_eq!(mode(&nested), 0o700);
        assert_eq!(mode(&path), 0o600);
        for suffix in ["-wal", "-shm"] {
            let side = PathBuf::from(format!("{}{suffix}", path.display()));
            if side.exists() {
                assert_eq!(mode(&side), 0o600, "{suffix}");
            }
        }
        // An existing directory and file keep their permissions.
        drop(s);
        std::fs::set_permissions(&nested, std::fs::Permissions::from_mode(0o755)).unwrap();
        drop(Store::open(&path).unwrap());
        assert_eq!(mode(&nested), 0o755);
    }

    /// G8: an existing database (and its side files) that is wider than 0600 is
    /// tightened on read-write open; the directory keeps its mode; narrower modes
    /// are left alone; a symlink is never chmod-ed through.
    #[test]
    fn existing_wide_database_is_tightened_to_0600() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("data");
        let path = sub.join("wide.db");
        let mut first = Store::open(&path).unwrap();
        first.persist_rows(&demo(2_000, 3), 0..2_000).unwrap(); // live -wal / -shm
        let side = |s: &str| PathBuf::from(format!("{}{s}", path.display()));
        for p in [path.clone(), side("-wal"), side("-shm")] {
            assert!(p.exists(), "{}", p.display());
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o666)).unwrap();
        }
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
        let second = Store::open(&path).unwrap();
        for p in [path.clone(), side("-wal"), side("-shm")] {
            assert_eq!(mode(&p), 0o600, "{}", p.display());
        }
        assert_eq!(mode(&sub), 0o755, "the directory is not touched");
        drop((first, second));

        // 0640, 0644 and 0700 are wider than 0600 and get tightened; 0400 is
        // narrower and stays read-only.
        for wide in [0o640, 0o644, 0o700] {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(wide)).unwrap();
            drop(Store::open(&path).unwrap());
            assert_eq!(mode(&path), 0o600, "from {wide:o}");
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();
        let _ = Store::open_read_only(&path).unwrap();
        assert_eq!(mode(&path), 0o400);

        // A symlink to a wide file: refused, and the target is not chmod-ed.
        let real = dir.path().join("real.db");
        drop(Store::open(&real).unwrap());
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o644)).unwrap();
        let link = dir.path().join("link.db");
        symlink(&real, &link).unwrap();
        assert!(Store::open(&link).is_err());
        assert_eq!(mode(&real), 0o644, "chmod followed the symlink");
    }

    #[test]
    fn symlinked_database_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.db");
        Store::open(&real)
            .unwrap()
            .save_model(&demo(100, 1))
            .unwrap();
        let link = dir.path().join("link.db");
        symlink(&real, &link).unwrap();
        assert!(
            Store::open(&link).is_err(),
            "read-write open followed a symlink"
        );
        assert!(
            Store::open_read_only(&link).is_err(),
            "read-only open followed a symlink"
        );

        // Dangling link: the target must not be created.
        let target = dir.path().join("created-by-link.db");
        let dangling = dir.path().join("dangling.db");
        symlink(&target, &dangling).unwrap();
        assert!(Store::open(&dangling).is_err());
        assert!(!target.exists(), "SQLite created the symlink target");
    }

    /// Only the final component is refused: a symlinked directory is the
    /// user's choice (macOS `/var` is one).
    #[test]
    fn symlinked_directory_is_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = dir.path().join("linkdir");
        symlink(&real, &link).unwrap();
        let mut s = Store::open(&link.join("x.db")).unwrap();
        s.save_model(&demo(100, 1)).unwrap();
        drop(s);
        assert!(real.join("x.db").is_file());
        assert_eq!(
            Store::open_read_only(&link.join("x.db"))
                .unwrap()
                .message_count()
                .unwrap(),
            100
        );
    }
}
