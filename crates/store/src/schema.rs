//! Schema DDL, migrations and `user_version` handling (spec §5.2).

use rusqlite::{Connection, TransactionBehavior};

use crate::StoreError;
use crate::harden::{clip, map_hostile};

/// `PRAGMA application_id` written on creation (`"MSCN"`): identifies a WhosMailing
/// database. A file carrying another non-zero id is rejected as foreign.
pub const APPLICATION_ID: i32 = 0x4D53_434E;

/// Schema v1 (spec §5.2).
const V1: &str = "
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE accounts (
  id INTEGER PRIMARY KEY, email TEXT NOT NULL UNIQUE, created_at INTEGER NOT NULL,
  quota_used_kb INTEGER, quota_limit_kb INTEGER, quota_checked_at INTEGER);
CREATE TABLE mailboxes (
  id INTEGER PRIMARY KEY CHECK (id BETWEEN 0 AND 65535), account_id INTEGER NOT NULL,
  name TEXT NOT NULL, special_use TEXT, uidvalidity INTEGER NOT NULL, uidnext INTEGER,
  highest_modseq INTEGER, max_uid INTEGER NOT NULL DEFAULT 0, exists_count INTEGER,
  last_full_scan_at INTEGER, last_sync_at INTEGER, UNIQUE (account_id, name));
CREATE TABLE names   (id INTEGER PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE hosts   (id INTEGER PRIMARY KEY, value TEXT NOT NULL, domain_id INTEGER NOT NULL);
CREATE TABLE domains (id INTEGER PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE labels  (id INTEGER PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE addresses (id INTEGER PRIMARY KEY, value TEXT NOT NULL,
  name_id INTEGER NOT NULL, host_id INTEGER NOT NULL, domain_id INTEGER NOT NULL);
CREATE TABLE label_sets (id INTEGER PRIMARY KEY, members BLOB NOT NULL);
CREATE TABLE messages (
  mailbox_id INTEGER NOT NULL, uid INTEGER NOT NULL,
  gm_msgid INTEGER NOT NULL,
  size INTEGER NOT NULL, day INTEGER NOT NULL,
  flags INTEGER NOT NULL,
  label_set INTEGER NOT NULL, party_id INTEGER NOT NULL,
  PRIMARY KEY (mailbox_id, uid)) WITHOUT ROWID;
CREATE TABLE attachments (mailbox_id INTEGER NOT NULL, uid INTEGER NOT NULL,
  pdf_n INTEGER NOT NULL, pdf_bytes INTEGER NOT NULL, img_n INTEGER NOT NULL, img_bytes INTEGER NOT NULL,
  arc_n INTEGER NOT NULL, arc_bytes INTEGER NOT NULL, oth_n INTEGER NOT NULL, oth_bytes INTEGER NOT NULL,
  PRIMARY KEY (mailbox_id, uid)) WITHOUT ROWID;
CREATE TABLE scan_chunks (mailbox_id INTEGER NOT NULL, uidvalidity INTEGER NOT NULL,
  uid_lo INTEGER NOT NULL, uid_hi INTEGER NOT NULL, state INTEGER NOT NULL,
  fetched INTEGER NOT NULL DEFAULT 0, bytes INTEGER NOT NULL DEFAULT 0, updated_at INTEGER NOT NULL,
  PRIMARY KEY (mailbox_id, uid_lo)) WITHOUT ROWID;
CREATE TABLE purgatory_batches (id INTEGER PRIMARY KEY, account_id INTEGER NOT NULL,
  rule_json TEXT NOT NULL, created_at INTEGER NOT NULL, confirmed_at INTEGER,
  state INTEGER NOT NULL);
CREATE TABLE purgatory_items (batch_id INTEGER NOT NULL, mailbox_id INTEGER NOT NULL,
  uid INTEGER NOT NULL, gm_msgid INTEGER NOT NULL, size INTEGER NOT NULL,
  state INTEGER NOT NULL,
  moved_at INTEGER, PRIMARY KEY (batch_id, mailbox_id, uid)) WITHOUT ROWID;
CREATE TABLE imap_usage (account_id INTEGER NOT NULL, day INTEGER NOT NULL,
  bytes_down INTEGER NOT NULL, PRIMARY KEY (account_id, day)) WITHOUT ROWID;
";

/// Name of the table of Trash batches, for callers that write raw SQL (tests that damage a database).
///
/// The stored tables keep the name the feature had when the schema was written (`purgatory_*`): databases already on
/// users' disks hold them and `Store::open` refuses any schema that differs, so the DDL above and every SQL statement
/// of this crate must keep spelling them so.
pub const TRASH_BATCHES_TABLE: &str = "purgatory_batches";
/// Name of the table of a batch's items; see [`TRASH_BATCHES_TABLE`].
pub const TRASH_ITEMS_TABLE: &str = "purgatory_items";

/// Migration scripts: `MIGRATIONS[i]` upgrades schema version `i` to `i + 1`.
pub const MIGRATIONS: &[&str] = &[V1];

/// Schema version written by this binary (`MIGRATIONS.len()`).
pub const SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32;

/// Reads the file identity: `application_id` and `user_version`. Read-only.
///
/// Output: the schema version found (0 for a fresh, empty database).
///
/// # Errors
/// `Corrupt` (foreign `application_id`, invalid `user_version`, tables without a
/// WhosMailing version), `SchemaTooNew`, `Sqlite`.
pub(crate) fn identify(conn: &Connection) -> Result<u32, StoreError> {
    let app_id: i32 = conn.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    if app_id != 0 && app_id != APPLICATION_ID {
        return Err(StoreError::Corrupt(format!(
            "not a WhosMailing database (application_id {app_id:#x})"
        )));
    }
    let found: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let found = u32::try_from(found)
        .map_err(|_| StoreError::Corrupt(format!("invalid user_version {found}")))?;
    if found > SCHEMA_VERSION {
        return Err(StoreError::SchemaTooNew {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    if found == 0 {
        // Not `count(*)`: one row is enough, and `count(*)` never consults the
        // progress handler (G12).
        let any: bool = conn.query_row("SELECT EXISTS (SELECT 1 FROM sqlite_schema)", [], |r| {
            r.get(0)
        })?;
        if any {
            return Err(StoreError::Corrupt(
                "foreign SQLite database (tables present, no WhosMailing schema version)".into(),
            ));
        }
    }
    Ok(found)
}

/// Applies pending migrations in one `IMMEDIATE` transaction (the identity is
/// read again under the lock, another process may have migrated meanwhile).
///
/// Output: the schema version after migration.
pub(crate) fn migrate(conn: &mut Connection) -> Result<u32, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let found = identify(&tx)?;
    if found == SCHEMA_VERSION {
        return Ok(found);
    }
    for script in &MIGRATIONS[found as usize..] {
        tx.execute_batch(script)?;
    }
    // Both values are compile-time integers (never user data): PRAGMA arguments
    // cannot be bound as parameters.
    tx.execute_batch(&format!(
        "PRAGMA user_version = {SCHEMA_VERSION}; PRAGMA application_id = {APPLICATION_ID};"
    ))?;
    if found == 0 {
        let now = crate::db::now_secs().to_string();
        let mut stmt = tx.prepare("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)")?;
        stmt.execute(("app_version", env!("CARGO_PKG_VERSION")))?;
        stmt.execute(("created_at", now.as_str()))?;
    }
    tx.commit()?;
    Ok(SCHEMA_VERSION)
}

/// One row of `sqlite_schema`, with the SQL text whitespace-normalized.
#[derive(Debug, PartialEq, Eq)]
struct SchemaObject {
    kind: String,
    name: String,
    table: String,
    sql: Option<String>,
}

/// Collapses runs of ASCII whitespace (SQLite stores the statement text verbatim).
///
/// Only the characters SQLite's tokenizer treats as separators (space, tab, line
/// feed, form feed, carriage return) are collapsed. Unicode whitespace such as
/// U+00A0 is an identifier character to SQLite, so folding it here would accept a
/// definition that parses differently (`NOT<U+00A0>NULL` loses its constraint,
/// G13); [`read_objects`] refuses non-ASCII SQL before this runs.
fn normalize(sql: &str) -> String {
    sql.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

/// Every object of `sqlite_schema` in a canonical order.
fn read_objects(conn: &Connection) -> Result<Vec<SchemaObject>, StoreError> {
    let mut st = conn
        .prepare("SELECT type, name, tbl_name, sql FROM sqlite_schema ORDER BY type, name")
        .map_err(map_hostile)?;
    let rows = st
        .query_map([], |r| {
            Ok(SchemaObject {
                kind: r.get(0)?,
                name: r.get(1)?,
                table: r.get(2)?,
                sql: r.get::<_, Option<String>>(3)?,
            })
        })
        .map_err(map_hostile)?;
    let mut objects = Vec::new();
    for row in rows {
        let mut o = row.map_err(map_hostile)?;
        if let Some(sql) = &o.sql {
            // WhosMailing's own DDL is pure ASCII; anything else is either damage or an
            // attempt to hide a change from the whitespace folding (G13).
            if !sql.is_ascii() {
                return Err(StoreError::Corrupt(format!(
                    "schema object {} \"{}\" contains a non-ASCII character",
                    clip(&o.kind),
                    clip(&o.name)
                )));
            }
            o.sql = Some(normalize(sql));
        }
        objects.push(o);
    }
    Ok(objects)
}

/// The objects schema `version` must contain: the migrations replayed in a
/// private in-memory database (so the check follows `MIGRATIONS` automatically).
fn expected_objects(version: u32) -> Result<Vec<SchemaObject>, StoreError> {
    let conn = Connection::open_in_memory()?;
    for script in &MIGRATIONS[..version as usize] {
        conn.execute_batch(script)?;
    }
    read_objects(&conn)
}

/// Checks that `sqlite_schema` holds exactly the objects of schema `version`
/// (same type, name, table and normalized SQL): no view, trigger or extra table
/// or index, no altered definition (SECURITY.md G1).
///
/// # Errors
/// `Corrupt` naming the first difference.
pub(crate) fn verify_schema(conn: &Connection, version: u32) -> Result<(), StoreError> {
    let want = expected_objects(version)?;
    let have = read_objects(conn)?;
    for h in &have {
        match want.iter().find(|w| w.kind == h.kind && w.name == h.name) {
            None => {
                return Err(StoreError::Corrupt(format!(
                    "unexpected schema object: {} \"{}\"",
                    clip(&h.kind),
                    clip(&h.name)
                )));
            }
            Some(w) if w != h => {
                return Err(StoreError::Corrupt(format!(
                    "schema object {} \"{}\" differs from the WhosMailing definition",
                    clip(&h.kind),
                    clip(&h.name)
                )));
            }
            Some(_) => {}
        }
    }
    if let Some(w) = want
        .iter()
        .find(|w| !have.iter().any(|h| h.kind == w.kind && h.name == w.name))
    {
        return Err(StoreError::Corrupt(format!(
            "missing schema object: {} \"{}\"",
            w.kind, w.name
        )));
    }
    Ok(())
}
