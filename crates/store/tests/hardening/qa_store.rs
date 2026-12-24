//! QA-2 adversarial tests of `whosmailing-store` (spec 01 §5, §11).
//!
//! Idempotent save → reload → save cycles, older/newer schemas, corrupt and
//! truncated files, two handles on one WAL database (including a reader racing
//! a writer), `persist_chunk` edge cases, `delete_messages` of unknown keys,
//! very long / unicode / NUL-containing strings and extreme column values.

use crate::common;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::Connection;
use whosmailing_model::dates::MAX_DAY;
use whosmailing_model::{
    AttachKind, AttachSummary, DemoConfig, Flags, MessageInput, Model, PartyInput, generate,
};
use whosmailing_store::{SCHEMA_VERSION, Store, StoreError};

fn demo(count: u32, seed: u64) -> Model {
    generate(&DemoConfig {
        count,
        seed,
        ..DemoConfig::default()
    })
}

/// Every table of the file as sorted text rows (content fingerprint).
fn dump(path: &Path) -> Vec<String> {
    let conn = Connection::open(path).unwrap();
    let mut out = Vec::new();
    for table in [
        "names",
        "hosts",
        "domains",
        "labels",
        "addresses",
        "label_sets",
        "messages",
        "attachments",
        "accounts",
        "mailboxes",
        "scan_chunks",
    ] {
        let mut st = conn
            .prepare(&format!("SELECT * FROM {table} ORDER BY 1, 2"))
            .unwrap();
        let n = st.column_count();
        let rows = st
            .query_map([], |r| {
                let mut s = format!("{table}:");
                for i in 0..n {
                    let v: rusqlite::types::Value = r.get(i)?;
                    s.push_str(&format!("{v:?}|"));
                }
                Ok(s)
            })
            .unwrap();
        for row in rows {
            out.push(row.unwrap());
        }
    }
    out
}

fn is_store_err(e: &StoreError) -> bool {
    matches!(
        e,
        StoreError::Sqlite(_) | StoreError::Corrupt(_) | StoreError::Io(_)
    )
}

// ------------------------------------------- save → reload → save again ---

#[test]
fn save_reload_save_is_idempotent_on_disk() {
    let (_dir, path) = common::temp_db("idem.db");
    let model = demo(12_000, 21);
    {
        let mut s = Store::open(&path).unwrap();
        let st = s.save_model(&model).unwrap();
        assert_eq!(st.rows, 12_000);
        assert_eq!(st.transactions, 2, "≤ BATCH_ROWS rows per transaction");
    }
    let first = dump(&path);

    // Same handle: load, then save the loaded model back.
    let mut s = Store::open(&path).unwrap();
    let loaded = s.load_model().unwrap();
    assert_eq!(loaded, model);
    s.save_model(&loaded).unwrap();
    s.save_model(&loaded).unwrap();
    // Saving the original (not the loaded copy) is accepted too.
    s.save_model(&model).unwrap();
    assert_eq!(s.message_count().unwrap(), 12_000);
    drop(s);
    assert_eq!(dump(&path), first, "re-saving must not change any row");

    // Fresh handle, loaded model saved again, several cycles.
    for _ in 0..3 {
        let mut s = Store::open(&path).unwrap();
        let m = s.load_model().unwrap();
        s.save_model(&m).unwrap();
        let again = s.load_model().unwrap();
        common::assert_same_data(&m, &again);
        assert_eq!(again, model);
    }
    assert_eq!(dump(&path), first);
    // WAL truncated after every save_model.
    let wal = std::fs::metadata(format!("{}-wal", path.display())).map_or(0, |m| m.len());
    assert_eq!(wal, 0);
}

#[test]
fn reload_extend_save_reload_keeps_every_id() {
    let (_dir, path) = common::temp_db("extend.db");
    let mut model = demo(3_000, 5);
    // One nameless address (demo addresses all carry a display name).
    model.append(&[MessageInput {
        src: 0,
        uid: 8_000_000,
        size: 5,
        day: 19_000,
        party: Some(PartyInput {
            addr: "nameless@quiet.example",
            name: "",
            host: "mx.quiet.example",
            domain: "quiet.example",
        }),
        ..MessageInput::default()
    }]);
    Store::open(&path).unwrap().save_model(&model).unwrap();
    let mut s = Store::open(&path).unwrap();
    let mut m = s.load_model().unwrap();
    // New party, new label, and a late display name on an existing address.
    let first_nameless = m
        .dict()
        .addresses()
        .lookup("nameless@quiet.example")
        .unwrap();
    assert_eq!(m.dict().addr_name(first_nameless), 0);
    m.append(&[
        MessageInput {
            src: 0,
            uid: 9_000_001,
            size: 10,
            day: 20_000,
            labels: &["Brand new label"],
            party: Some(PartyInput {
                addr: "new@new.example",
                name: "New",
                host: "new.example",
                domain: "new.example",
            }),
            ..MessageInput::default()
        },
        MessageInput {
            src: 0,
            uid: 9_000_002,
            size: 20,
            day: 20_001,
            party: Some(PartyInput {
                addr: "nameless@quiet.example",
                name: "Late Name",
                host: "mx.quiet.example",
                domain: "quiet.example",
            }),
            ..MessageInput::default()
        },
    ]);
    assert_eq!(m.dict().addr_name_dirty(), &[first_nameless]);
    s.persist_rows(&m, 3_001..3_003).unwrap();
    drop(s);
    let back = Store::open(&path).unwrap().load_model().unwrap();
    common::assert_same_data(&m, &back);
    common::assert_same_levels(&m, &back);
}

// ---------------------------------------------- older / newer schemas ---

#[test]
fn older_schema_states_are_migrated_or_rejected() {
    // v0 = empty file with user_version 0: migrated to the current version.
    let (_dir, path) = common::temp_db("v0.db");
    drop(Connection::open(&path).unwrap());
    let s = Store::open(&path).unwrap();
    assert_eq!(s.schema_version(), SCHEMA_VERSION);
    drop(s);

    // WhosMailing tables present but user_version reset to 0 (pre-release / tampered).
    let (_dir2, path2) = common::temp_db("v0-tables.db");
    Store::open(&path2)
        .unwrap()
        .save_model(&demo(100, 1))
        .unwrap();
    Connection::open(&path2)
        .unwrap()
        .execute_batch("PRAGMA user_version = 0")
        .unwrap();
    match Store::open(&path2) {
        Err(StoreError::Corrupt(_)) => {}
        other => panic!("expected Corrupt, got {:?}", other.err()),
    }

    // Negative user_version.
    let (_dir3, path3) = common::temp_db("neg.db");
    drop(Store::open(&path3).unwrap());
    Connection::open(&path3)
        .unwrap()
        .execute_batch("PRAGMA user_version = -1")
        .unwrap();
    assert!(matches!(Store::open(&path3), Err(StoreError::Corrupt(_))));

    // Right version but a table is missing: load fails cleanly.
    let (_dir4, path4) = common::temp_db("missing-table.db");
    Store::open(&path4)
        .unwrap()
        .save_model(&demo(100, 1))
        .unwrap();
    Connection::open(&path4)
        .unwrap()
        .execute_batch("DROP TABLE label_sets")
        .unwrap();
    let r = catch_unwind(AssertUnwindSafe(|| {
        Store::open(&path4).and_then(|s| s.load_model())
    }));
    match r {
        Ok(Err(e)) => assert!(is_store_err(&e), "{e}"),
        Ok(Ok(_)) => panic!("load succeeded without label_sets"),
        Err(_) => panic!("panicked on a missing table"),
    }
}

#[test]
fn newer_schema_with_huge_version_is_rejected() {
    let (_dir, path) = common::temp_db("huge.db");
    drop(Store::open(&path).unwrap());
    Connection::open(&path)
        .unwrap()
        .execute_batch("PRAGMA user_version = 2147483647")
        .unwrap();
    match Store::open(&path) {
        Err(StoreError::SchemaTooNew { found, supported }) => {
            assert_eq!(found, 2_147_483_647);
            assert_eq!(supported, SCHEMA_VERSION);
        }
        other => panic!("expected SchemaTooNew, got {:?}", other.err()),
    }
}

/// A database the binary refuses must be left exactly as it was, journal
/// mode included (a newer binary may have chosen another journal mode).
#[test]
fn refused_newer_database_is_not_modified() {
    let (_dir, path) = common::temp_db("newer-delete-mode.db");
    Store::open(&path)
        .unwrap()
        .save_model(&demo(500, 2))
        .unwrap();
    {
        let conn = Connection::open(&path).unwrap();
        let mode: String = conn
            .query_row("PRAGMA journal_mode = DELETE", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "delete");
        conn.execute_batch(&format!("PRAGMA user_version = {}", SCHEMA_VERSION + 1))
            .unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(
        Store::open(&path),
        Err(StoreError::SchemaTooNew { .. })
    ));
    let after = std::fs::read(&path).unwrap();
    let conn = Connection::open(&path).unwrap();
    let mode: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        mode, "delete",
        "opening a newer database switched it to WAL before refusing it"
    );
    assert!(before == after, "refused database file was rewritten");
}

// ----------------------------------------- corrupt / truncated files ---

fn saved_template(dir: &Path) -> (std::path::PathBuf, Model) {
    let p = dir.join("template.db");
    let m = demo(20_000, 8);
    Store::open(&p).unwrap().save_model(&m).unwrap();
    (p, m)
}

/// Opening and loading never panics; the result is either a clean error or a
/// model (when the damage missed every page that is read).
fn open_and_load(path: &Path) -> Result<Model, StoreError> {
    match catch_unwind(AssertUnwindSafe(|| {
        Store::open(path).and_then(|s| s.load_model())
    })) {
        Ok(r) => r,
        Err(_) => panic!("panic while opening/loading {}", path.display()),
    }
}

#[test]
fn truncated_files_fail_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let (template, original) = saved_template(dir.path());
    let full = std::fs::read(&template).unwrap();
    assert!(full.len() > 100_000);
    for (i, keep) in [
        1,
        50,
        99,
        100,
        512,
        4096,
        full.len() / 3,
        full.len() / 2,
        full.len() - 4096,
    ]
    .into_iter()
    .enumerate()
    {
        let p = dir.path().join(format!("trunc-{i}.db"));
        std::fs::write(&p, &full[..keep]).unwrap();
        match open_and_load(&p) {
            Err(e) => assert!(is_store_err(&e), "keep {keep}: {e}"),
            // Loading is only acceptable when nothing was lost.
            Ok(m) => assert!(
                m == original,
                "truncated to {keep} of {} bytes: loaded {} rows without error (silent data loss)",
                full.len(),
                m.len()
            ),
        }
    }
}

/// A file whose last page is only partly present (torn copy, full disk) must
/// not load as if nothing happened: SQLite zero-fills the missing tail of the
/// page, which silently alters cell contents (cells grow from the page end).
#[test]
fn partially_truncated_last_page_is_detected() {
    let dir = tempfile::tempdir().unwrap();
    let (template, original) = saved_template(dir.path());
    let full = std::fs::read(&template).unwrap();
    for cut in [1usize, 2, 16, 100, 2_000] {
        let p = dir.path().join(format!("torn-{cut}.db"));
        std::fs::write(&p, &full[..full.len() - cut]).unwrap();
        match open_and_load(&p) {
            Err(e) => assert!(is_store_err(&e), "cut {cut}: {e}"),
            Ok(m) => {
                assert_eq!(m.len(), original.len(), "cut {cut}: rows lost silently");
                common::assert_same_data(&original, &m);
            }
        }
    }
}

#[test]
fn bit_flipped_files_never_panic() {
    let dir = tempfile::tempdir().unwrap();
    let (template, _) = saved_template(dir.path());
    let full = std::fs::read(&template).unwrap();
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let mut errors = 0;
    for i in 0..40 {
        let mut bytes = full.clone();
        for _ in 0..16 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let at = 100 + (x as usize) % (bytes.len() - 100); // keep the 100-byte header
            bytes[at] ^= 1 << (x >> 61);
        }
        let p = dir.path().join(format!("flip-{i}.db"));
        std::fs::write(&p, &bytes).unwrap();
        match open_and_load(&p) {
            Err(e) => {
                assert!(is_store_err(&e), "{e}");
                errors += 1;
            }
            Ok(m) => assert!(m.len() <= 20_000),
        }
    }
    assert!(errors > 0, "no corruption was ever detected");
    // Header damage: bad magic, then a page size that is not a power of two.
    for (at, val) in [(0usize, b'X'), (16, 0x03)] {
        let mut bytes = full.clone();
        bytes[at] = val;
        let p = dir.path().join(format!("header-{at}.db"));
        std::fs::write(&p, &bytes).unwrap();
        assert!(open_and_load(&p).is_err(), "header byte {at}");
    }
}

#[test]
fn zero_length_file_becomes_a_fresh_database() {
    let (_dir, path) = common::temp_db("empty.db");
    std::fs::write(&path, b"").unwrap();
    let s = Store::open(&path).unwrap();
    assert_eq!(s.schema_version(), SCHEMA_VERSION);
    assert_eq!(s.load_model().unwrap().len(), 0);
}

#[test]
fn directory_and_unusable_paths_are_errors() {
    let dir = tempfile::tempdir().unwrap();
    // A directory.
    let r = Store::open(dir.path());
    assert!(matches!(r, Err(StoreError::Sqlite(_) | StoreError::Io(_))));
    // A parent that is a file.
    let file = dir.path().join("plain.txt");
    std::fs::write(&file, b"x").unwrap();
    let r = Store::open(&file.join("child.db"));
    assert!(matches!(r, Err(StoreError::Io(_) | StoreError::Sqlite(_))));
    // `file:` prefix is a plain name (no URI interpretation).
    let uri_like = dir.path().join("file:evil.db?mode=memory");
    if let Ok(s) = Store::open(&uri_like) {
        drop(s);
        assert!(uri_like.exists() || cfg!(windows), "opened as a plain file");
    }
}

#[test]
#[allow(clippy::permissions_set_readonly_false)] // restores the temp file afterwards
fn read_only_file_can_be_loaded_but_not_written() {
    let (_dir, path) = common::temp_db("ro.db");
    let model = demo(2_000, 3);
    Store::open(&path).unwrap().save_model(&model).unwrap();
    let mut perm = std::fs::metadata(&path).unwrap().permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(&path, perm.clone()).unwrap();
    let result = catch_unwind(AssertUnwindSafe(|| {
        let opened = Store::open(&path);
        let mut s = match opened {
            Ok(s) => s,
            Err(e) => return Err(format!("open failed: {e}")),
        };
        let loaded = s.load_model().map_err(|e| format!("load failed: {e}"))?;
        assert_eq!(loaded, model);
        let w = s.save_model(&demo(10, 99));
        assert!(w.is_err(), "write to a read-only database succeeded");
        Ok(())
    }));
    perm.set_readonly(false);
    std::fs::set_permissions(&path, perm).unwrap();
    match result {
        Ok(Ok(())) => {}
        Ok(Err(msg)) => panic!("read-only database: {msg}"),
        Err(_) => panic!("panic on a read-only database"),
    }
}

// ----------------------------------------------------- concurrency ---

#[test]
fn two_handles_on_one_wal_database() {
    let (_dir, path) = common::temp_db("two.db");
    let model = demo(5_000, 13);
    let mut a = Store::open(&path).unwrap();
    let b = Store::open(&path).unwrap();
    assert_eq!(b.load_model().unwrap().len(), 0);
    a.save_model(&model).unwrap();
    // B sees A's committed data on its next read.
    assert_eq!(b.message_count().unwrap(), 5_000);
    assert_eq!(b.load_model().unwrap(), model);
    // B was opened before A wrote: its watermarks are stale. Writing another
    // model through B must fail without corrupting A's data.
    let mut b = b;
    let other = demo(300, 77);
    let r = b.save_model(&other);
    assert!(r.is_err(), "stale handle overwrote dictionaries");
    assert_eq!(a.load_model().unwrap(), model);
    drop(b);
    // A fresh handle reads it intact.
    assert_eq!(Store::open(&path).unwrap().load_model().unwrap(), model);
}

/// A reader loading the model while a writer commits batches must always see
/// one consistent snapshot (spec §1.8: queries/reloads run during a scan).
#[test]
fn load_model_while_another_handle_writes_is_consistent() {
    let (_dir, path) = common::temp_db("race.db");
    drop(Store::open(&path).unwrap());
    let done = Arc::new(AtomicBool::new(false));

    let writer_path = path.clone();
    let writer_done = done.clone();
    let writer = std::thread::spawn(move || {
        let mut s = Store::open(&writer_path).unwrap();
        let mut m = Model::new();
        let names: Vec<String> = (0..60_000).map(|i| format!("p{i}@h{i}.example")).collect();
        let hosts: Vec<String> = (0..60_000).map(|i| format!("h{i}.example")).collect();
        let labels: Vec<String> = (0..60_000).map(|i| format!("L{i}")).collect();
        let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        for batch in 0..300u32 {
            let msgs: Vec<MessageInput<'_>> = (0..200u32)
                .map(|k| {
                    let i = (batch * 200 + k) as usize;
                    MessageInput {
                        src: 0,
                        uid: i as u32 + 1,
                        size: 100,
                        day: 20_000,
                        labels: std::slice::from_ref(&label_refs[i]),
                        party: Some(PartyInput {
                            addr: &names[i],
                            name: "",
                            host: &hosts[i],
                            domain: &hosts[i],
                        }),
                        ..MessageInput::default()
                    }
                })
                .collect();
            let r = m.append(&msgs);
            s.persist_rows(&m, r).unwrap();
        }
        writer_done.store(true, Ordering::SeqCst);
        m
    });

    let reader = Store::open(&path).unwrap();
    let mut loads = 0u32;
    let mut failures = Vec::new();
    while !done.load(Ordering::SeqCst) {
        match reader.load_model() {
            Ok(m) => {
                // Every row references dictionary entries that were loaded.
                assert!(m.len() % 200 == 0, "partial batch visible: {}", m.len());
                loads += 1;
            }
            Err(e) => failures.push(e.to_string()),
        }
    }
    let final_model = writer.join().unwrap();
    assert!(loads + failures.len() as u32 > 0, "reader never ran");
    assert!(
        failures.is_empty(),
        "{} of {} concurrent loads failed, first: {}",
        failures.len(),
        loads as usize + failures.len(),
        failures[0]
    );
    assert_eq!(reader.load_model().unwrap(), final_model);
}

// --------------------------------------------------- persist_chunk ---

#[test]
fn persist_chunk_edge_cases() {
    let (_dir, path) = common::temp_db("chunks.db");
    let model = demo(3_000, 31);
    let mut s = Store::open(&path).unwrap();
    let acc = s.ensure_account("me@gmail.com").unwrap();
    let mb0 = s.ensure_mailbox(acc, "[Gmail]/All Mail", 7).unwrap();
    let mb1 = s.ensure_mailbox(acc, "INBOX", 9).unwrap();
    assert_eq!((mb0, mb1), (0, 1));
    s.plan_chunks(mb1, 9, &[(1, 1000)]).unwrap();
    s.plan_chunks(mb0, 7, &[(1, 1000), (1001, 2000)]).unwrap();
    let dicts_before = dump(&path);

    // Planned on another mailbox only → unplanned here: nothing written,
    // dictionaries included.
    let r = s.persist_chunk(&model, 0..1000, 2, 1, 0);
    assert!(matches!(r, Err(StoreError::InvalidInput(_))), "{r:?}");
    // uid_lo inside a planned range but not its start.
    let r = s.persist_chunk(&model, 0..1000, mb0, 2, 0);
    assert!(matches!(r, Err(StoreError::InvalidInput(_))), "{r:?}");
    // Reversed and out-of-model ranges; bytes above i64::MAX.
    #[allow(clippy::reversed_empty_ranges)]
    let r = s.persist_chunk(&model, 10..5, mb0, 1, 0);
    assert!(matches!(r, Err(StoreError::InvalidInput(_))));
    let r = s.persist_chunk(&model, 0..3_001, mb0, 1, 0);
    assert!(matches!(r, Err(StoreError::InvalidInput(_))));
    let r = s.persist_chunk(&model, 0..1000, mb0, 1, u64::MAX);
    assert!(matches!(r, Err(StoreError::InvalidInput(_))));
    assert_eq!(s.message_count().unwrap(), 0);
    assert_eq!(dump(&path), dicts_before, "a refused chunk wrote something");
    assert_eq!(
        s.pending_chunks(mb0).unwrap(),
        vec![(1, 1000), (1001, 2000)]
    );

    // The same handle then persists normally (watermarks were not advanced).
    s.persist_chunk(&model, 0..1000, mb0, 1, 123).unwrap();
    // Redoing a done chunk (resume after crash between commit and ack) is idempotent.
    s.persist_chunk(&model, 0..1000, mb0, 1, 123).unwrap();
    assert_eq!(s.message_count().unwrap(), 1_000);
    assert_eq!(s.pending_chunks(mb0).unwrap(), vec![(1001, 2000)]);
    // Empty row range still marks the chunk done (an empty UID range on the server).
    s.persist_chunk(&model, 1000..1000, mb0, 1001, 0).unwrap();
    assert!(s.pending_chunks(mb0).unwrap().is_empty());
    s.persist_rows(&model, 1000..3_000).unwrap();
    // After a UIDVALIDITY reset the chunk is gone again → unplanned.
    s.reset_mailbox(mb0).unwrap();
    assert!(s.persist_chunk(&model, 0..10, mb0, 1, 0).is_err());
    assert_eq!(s.message_count().unwrap(), 0);
}

// ------------------------------------------------- delete_messages ---

#[test]
fn delete_messages_of_unknown_keys() {
    let (_dir, path) = common::temp_db("del.db");
    let model = demo(25_000, 17);
    let mut s = Store::open(&path).unwrap();
    s.save_model(&model).unwrap();
    let before = dump(&path);
    assert_eq!(s.delete_messages(&[]).unwrap(), 0);
    assert_eq!(
        s.delete_messages(&[(0, 0), (0, u32::MAX), (1, 1), (u16::MAX, 5)])
            .unwrap(),
        0
    );
    // More unknown keys than one batch.
    let unknown: Vec<(u16, u32)> = (0..25_000u32).map(|i| (7, i)).collect();
    assert_eq!(s.delete_messages(&unknown).unwrap(), 0);
    assert_eq!(
        dump(&path),
        before,
        "deleting unknown keys changed the file"
    );
    // Mixed known/unknown with duplicates: each existing message counted once.
    let c = model.columns();
    let k = |r: usize| (c.src()[r], c.uid()[r]);
    let mixed = [k(0), (9, 9), k(0), k(1), (0, 0), k(24_999)];
    assert_eq!(s.delete_messages(&mixed).unwrap(), 3);
    // Across batch boundaries.
    let many: Vec<(u16, u32)> = (2..20_002).map(k).collect();
    assert_eq!(s.delete_messages(&many).unwrap(), 20_000);
    assert_eq!(s.message_count().unwrap(), 25_000 - 3 - 20_000);
    let back = s.load_model().unwrap();
    assert_eq!(back.len(), 4_997);
    // Attachments of deleted rows are gone too.
    let att: i64 = Connection::open(&path)
        .unwrap()
        .query_row(
            "SELECT count(*) FROM attachments a WHERE NOT EXISTS \
             (SELECT 1 FROM messages m WHERE m.mailbox_id = a.mailbox_id AND m.uid = a.uid)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(att, 0, "orphan attachment summaries");
}

// ----------------------------------- long / unicode strings, extremes ---

#[test]
fn long_unicode_and_nul_strings_round_trip() {
    let (_dir, path) = common::temp_db("strings ü 日本.db");
    let long_label = "λ".repeat(100_000);
    let long_name = "N".repeat(1_000_000);
    let long_local = "x".repeat(300);
    let long_addr = format!("{long_local}@例え.テスト");
    let nul_label = "with\0nul";
    let mut m = Model::new();
    let all_bits = !Flags::TOMBSTONE & !Flags::HAS_ATTACHMENT & !Flags::ATTACH_SCANNED;
    let labels_many: Vec<String> = (0..1_000).map(|i| format!("lbl/{i:04}")).collect();
    let many_refs: Vec<&str> = labels_many.iter().map(String::as_str).collect();
    let labels_a = [long_label.as_str(), nul_label, "\u{1F4E7} mail", "Ünïcödé"];
    m.append(&[
        MessageInput {
            src: 0,
            uid: 0,
            gm_msgid: 1 << 63,
            size: 0,
            day: 0,
            flags: Flags(0),
            labels: &many_refs,
            party: Some(PartyInput {
                addr: "\"quoted local\"@[192.168.0.1]",
                name: "Ünïcödé \u{200D} ZWJ \u{FEFF}",
                host: "[192.168.0.1]",
                domain: "[192.168.0.1]",
            }),
        },
        MessageInput {
            src: 1,
            uid: 1,
            party: Some(PartyInput {
                addr: "élodie@bücher.de",
                name: "Élodie",
                host: "news.bücher.de",
                domain: "bücher.de",
            }),
            ..MessageInput::default()
        },
        MessageInput {
            src: u16::MAX,
            uid: u32::MAX,
            gm_msgid: u64::MAX,
            size: u32::MAX,
            day: MAX_DAY,
            flags: Flags(all_bits),
            labels: &labels_a,
            party: Some(PartyInput {
                addr: &long_addr,
                name: &long_name,
                host: "例え.テスト",
                domain: "例え.テスト",
            }),
        },
    ]);
    let mut a = AttachSummary::default();
    for _ in 0..300 {
        a.add(AttachKind::Other, u32::MAX);
    }
    // Rows are given in (src, uid) order: reload returns PK order (spec §5.3).
    m.set_attachments(1, a).unwrap();
    {
        let mut s = Store::open(&path).unwrap();
        s.save_model(&m).unwrap();
    }
    let back = Store::open(&path).unwrap().load_model().unwrap();
    common::assert_same_data(&m, &back);
    common::assert_same_levels(&m, &back);
    assert!(back.dict().labels().lookup(nul_label).is_some());
    assert_eq!(back.columns().gm_msgid()[0], 1 << 63);
    assert_eq!(
        back.attachments(1).unwrap().count[AttachKind::Other.index()],
        255
    );
}

/// A host first seen without a registrable domain and later linked to one: the
/// model updates `host_domain`; the store must persist that update too.
#[test]
fn host_domain_link_learned_after_persist_survives_reload() {
    let (_dir, path) = common::temp_db("hostlink.db");
    let mut m = Model::new();
    m.append(&[MessageInput {
        uid: 1,
        party: Some(PartyInput {
            addr: "a@h.example",
            name: "",
            host: "h.example",
            domain: "",
        }),
        ..MessageInput::default()
    }]);
    let mut s = Store::open(&path).unwrap();
    s.save_model(&m).unwrap();
    m.append(&[MessageInput {
        uid: 2,
        party: Some(PartyInput {
            addr: "b@h.example",
            name: "",
            host: "h.example",
            domain: "h.example",
        }),
        ..MessageInput::default()
    }]);
    let h = m.dict().hosts().lookup("h.example").unwrap();
    assert_ne!(m.dict().host_domain(h), 0, "model learned the link");
    s.save_model(&m).unwrap();
    drop(s);
    let back = Store::open(&path).unwrap().load_model().unwrap();
    assert_eq!(
        back.dict().host_domains(),
        m.dict().host_domains(),
        "host → domain link lost on reload"
    );
}
