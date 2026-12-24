//! Schema creation, reopen idempotence, `SchemaTooNew`, foreign and corrupt files.

mod common;

use rusqlite::Connection;
use whosmailing_model::{DemoConfig, generate};
use whosmailing_store::{APPLICATION_ID, MIGRATIONS, SCHEMA_VERSION, Store, StoreError};

fn demo(count: u32) -> whosmailing_model::Model {
    generate(&DemoConfig {
        count,
        seed: 3,
        ..DemoConfig::default()
    })
}

#[test]
fn migrates_from_empty() {
    assert_eq!(SCHEMA_VERSION as usize, MIGRATIONS.len());
    let (_dir, path) = common::temp_db("nested/dirs/new.db");
    let store = Store::open(&path).unwrap();
    assert!(path.exists(), "parent directories created");
    assert_eq!(store.schema_version(), SCHEMA_VERSION);
    assert_eq!(
        store.meta("app_version").unwrap().as_deref(),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert!(store.meta("created_at").unwrap().is_some());
    assert_eq!(store.message_count().unwrap(), 0);
    drop(store);

    let conn = Connection::open(&path).unwrap();
    let mode: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    let app: i32 = conn
        .query_row("PRAGMA application_id", [], |r| r.get(0))
        .unwrap();
    assert_eq!(app, APPLICATION_ID);
    let tables: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE type = 'table'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(tables, 15);

    let mem = Store::open_in_memory().unwrap();
    assert_eq!(mem.schema_version(), SCHEMA_VERSION);
}

#[test]
fn reopen_is_idempotent_and_keeps_watermarks() {
    let (_dir, path) = common::temp_db("reopen.db");
    let model = demo(4_000);
    {
        let mut store = Store::open(&path).unwrap();
        store.set_meta("demo_seed", "3").unwrap();
        store.persist_rows(&model, 0..2_500).unwrap();
    }
    for _ in 0..3 {
        let store = Store::open(&path).unwrap();
        assert_eq!(store.schema_version(), SCHEMA_VERSION);
        assert_eq!(store.meta("demo_seed").unwrap().as_deref(), Some("3"));
        assert_eq!(store.message_count().unwrap(), 2_500);
    }
    // Watermarks are re-read at open: the remaining rows append cleanly.
    let mut store = Store::open(&path).unwrap();
    let stats = store.persist_rows(&model, 2_500..4_000).unwrap();
    assert_eq!(stats.rows, 1_500);
    // Re-persisting already stored rows is an idempotent upsert.
    store.save_model(&model).unwrap();
    assert_eq!(store.message_count().unwrap(), 4_000);
    assert_eq!(store.load_model().unwrap(), model);
}

#[test]
fn newer_schema_is_rejected() {
    let (_dir, path) = common::temp_db("newer.db");
    drop(Store::open(&path).unwrap());
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(&format!("PRAGMA user_version = {}", SCHEMA_VERSION + 1))
        .unwrap();
    drop(conn);
    match Store::open(&path) {
        Err(StoreError::SchemaTooNew { found, supported }) => {
            assert_eq!(found, SCHEMA_VERSION + 1);
            assert_eq!(supported, SCHEMA_VERSION);
        }
        other => panic!("expected SchemaTooNew, got {:?}", other.err()),
    }
}

#[test]
fn foreign_files_are_rejected_without_panic() {
    // A SQLite file of another application.
    let (_dir, path) = common::temp_db("foreign.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE t (x INTEGER)").unwrap();
    drop(conn);
    assert!(matches!(Store::open(&path), Err(StoreError::Corrupt(_))));

    // Another application id.
    let (_dir2, path2) = common::temp_db("other_app.db");
    let conn = Connection::open(&path2).unwrap();
    conn.execute_batch("PRAGMA application_id = 1234").unwrap();
    drop(conn);
    assert!(matches!(Store::open(&path2), Err(StoreError::Corrupt(_))));

    // Not a database at all.
    let (_dir3, path3) = common::temp_db("garbage.db");
    std::fs::write(&path3, vec![0x5Au8; 8192]).unwrap();
    assert!(matches!(Store::open(&path3), Err(StoreError::Sqlite(_))));
}

/// Copies the saved `template` database, applies `sql` through a raw
/// connection, then expects `load_model` to fail with `Corrupt`.
fn expect_corrupt_after(template: &std::path::Path, sql: &str) {
    let (_dir, path) = common::temp_db("corrupt.db");
    std::fs::copy(template, &path).unwrap();
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(sql).unwrap();
    drop(conn);
    let store = Store::open(&path).unwrap();
    match store.load_model() {
        Err(StoreError::Corrupt(msg)) => assert!(!msg.is_empty()),
        other => panic!("{sql}: expected Corrupt, got {other:?}"),
    }
}

#[test]
fn corrupt_content_is_detected() {
    let (_dir, template) = common::temp_db("template.db");
    {
        let mut store = Store::open(&template).unwrap();
        store.save_model(&demo(2_000)).unwrap();
    } // closed: WAL checkpointed into the main file
    let check = |sql: &str| expect_corrupt_after(&template, sql);
    // Sanity: the untouched copy loads.
    let (_d, copy) = common::temp_db("ok.db");
    std::fs::copy(&template, &copy).unwrap();
    assert_eq!(
        Store::open(&copy).unwrap().load_model().unwrap().len(),
        2_000
    );

    // Id gaps in every dictionary (fragile point 1).
    check("DELETE FROM names WHERE id = 3");
    check("DELETE FROM domains WHERE id = 2");
    check("DELETE FROM hosts WHERE id = 2");
    check("DELETE FROM addresses WHERE id = 5");
    check("DELETE FROM labels WHERE id = 1");
    check("DELETE FROM label_sets WHERE id = 1");
    // Duplicate dictionary value.
    check("UPDATE domains SET value = (SELECT value FROM domains WHERE id = 1) WHERE id = 2");
    // Dangling ids and out-of-range or wrongly typed values.
    check("UPDATE messages SET party_id = 99999999 WHERE uid = 10");
    check("UPDATE messages SET label_set = 99999 WHERE uid = 10");
    check("UPDATE messages SET uid = -1 WHERE uid = 10");
    check("UPDATE messages SET flags = 70000 WHERE uid = 10");
    check("UPDATE messages SET size = 'big' WHERE uid = 10");
    check("UPDATE addresses SET host_id = 999999 WHERE id = 1");
    check("UPDATE hosts SET domain_id = 999999 WHERE id = 1");
    check("UPDATE label_sets SET members = x'010203' WHERE id = 1");
    check("UPDATE label_sets SET members = x'0200000001000000' WHERE id = 1");
    check("UPDATE attachments SET pdf_n = 300");
    check("UPDATE names SET value = x'FFFE' WHERE id = 1");
}
