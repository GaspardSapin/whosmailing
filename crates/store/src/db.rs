//! Connection setup: open, pragmas, default path, `meta` table (spec §5.1).

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags, OptionalExtension};

use crate::harden::{self, Budget};
use crate::schema::{self, SCHEMA_VERSION};
use crate::{Store, StoreError, Watermarks};

/// Prepared-statement cache size (all statements of the crate fit).
const STATEMENT_CACHE: usize = 64;

/// Current UTC time in unix seconds (0 if the clock is before 1970).
pub(crate) fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

pub(crate) fn default_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("app", "WhosMailing", "WhosMailing")
        .map(|d| d.data_dir().join("whosmailing.db"))
}

/// How a database file is opened.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    ReadWrite,
    ReadOnly,
}

/// Opens (creating it and its directories if needed) the database at `path`.
///
/// The path is made absolute first: the bundled SQLite is built with
/// `SQLITE_USE_URI`, so a relative name starting with `file:` would be read as a
/// URI (`mode=memory`, `nolock=1`, ...). On Unix the directories are created
/// with mode 0700 and the file with 0600, and symlinks are refused.
pub(crate) fn open_file(path: &Path) -> Result<Store, StoreError> {
    open_read_write(path, Create::Yes)
}

/// Like [`open_file`] but never creates anything: no directory, no file, no
/// `SQLITE_OPEN_CREATE`. A missing file is `NotFound`.
pub(crate) fn open_file_existing(path: &Path) -> Result<Store, StoreError> {
    open_read_write(path, Create::No)
}

/// Whether a read-write open may create the file and its directories.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Create {
    Yes,
    No,
}

fn open_read_write(path: &Path, create: Create) -> Result<Store, StoreError> {
    let abs = harden::absolute(path)?;
    harden::reject_stream_path(&abs)?;
    harden::reject_reparse_point(&abs)?;
    if create == Create::Yes
        && let Some(parent) = abs.parent()
    {
        harden::create_private_dirs(parent)?;
    }
    let full = harden::resolve_parent(abs);
    if create == Create::Yes {
        harden::create_private_file(&full)?;
    } else {
        // Checked here, and not left to SQLite, so that the error is `NotFound`
        // and nothing at all is created (the open below has no `CREATE` either).
        require_existing(&full, path)?;
    }
    harden::tighten_existing(&full);
    harden::tighten_default_dir(&full, default_path().as_deref());
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    if create == Create::Yes {
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    let conn = Connection::open_with_flags(&full, flags).map_err(|e| {
        if create == Create::No && is_cant_open(&e) && !full.exists() {
            // Removed between the check above and the open.
            StoreError::NotFound(format!("database file {}", path.display()))
        } else {
            StoreError::from(e)
        }
    })?;
    init(conn, Some(&full), Access::ReadWrite)
}

/// `NotFound` unless something (a file, a link, ...) exists at `full`.
fn require_existing(full: &Path, shown: &Path) -> Result<(), StoreError> {
    match std::fs::symlink_metadata(full) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(StoreError::NotFound(format!(
            "database file {}",
            shown.display()
        ))),
        Err(e) => Err(e.into()),
    }
}

/// `SQLITE_CANTOPEN`.
fn is_cant_open(e: &rusqlite::Error) -> bool {
    matches!(
        e,
        rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::CannotOpen
    )
}

/// Opens an existing database read-only: no creation, no migration, no journal
/// mode change; the same validation as [`open_file`].
pub(crate) fn open_file_read_only(path: &Path) -> Result<Store, StoreError> {
    let abs = harden::absolute(path)?;
    harden::reject_stream_path(&abs)?;
    let full = harden::resolve_parent(abs);
    require_existing(&full, path)?;
    harden::reject_reparse_point(&full)?;
    // The header is judged before SQLite sees the file: a refusal then leaves no
    // `-shm` / `-wal` behind (G18).
    harden::check_header_read_only(&full)?;
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let conn = Connection::open_with_flags(&full, flags)?;
    init(conn, Some(&full), Access::ReadOnly)
}

pub(crate) fn open_memory() -> Result<Store, StoreError> {
    init(Connection::open_in_memory()?, None, Access::ReadWrite)
}

/// Validates the file, applies the pragmas, migrates, and reads the watermarks.
///
/// Order matters: a refused file must be left untouched, so the identity, size
/// and schema checks run before the journal mode is changed or anything is
/// migrated.
fn init(conn: Connection, path: Option<&Path>, access: Access) -> Result<Store, StoreError> {
    init_inner(conn, path, access).map_err(|e| match e {
        // An aborted or oversized read on a hostile file is corruption, not an I/O fault.
        StoreError::Sqlite(e) => harden::map_hostile(e),
        other => other,
    })
}

fn init_inner(
    mut conn: Connection,
    path: Option<&Path>,
    access: Access,
) -> Result<Store, StoreError> {
    let budget = Budget::default();
    harden::harden(&mut conn, &budget)?;
    conn.busy_timeout(std::time::Duration::from_millis(5000))?;
    conn.set_prepared_statement_cache_capacity(STATEMENT_CACHE);

    let mut found = {
        let _armed = budget.arm(harden::time_budget(0), "the file identity");
        schema::identify(&conn)?
    };
    if access == Access::ReadOnly && found != SCHEMA_VERSION {
        return Err(StoreError::Corrupt(if found == 0 {
            "not a WhosMailing database (empty, never initialised)".into()
        } else {
            format!(
                "database schema v{found} needs a migration (current v{SCHEMA_VERSION}); open it read-write once"
            )
        }));
    }
    // The whole validation runs under one budget scaled to the file size (the
    // header read of `db_bytes` is not a b-tree walk).
    let bytes = harden::db_bytes(&conn)?;
    {
        let _armed = budget.arm(harden::time_budget(bytes), "the file and its schema");
        // Also for a "fresh" file: a stub shorter than a page (some SQLite builds
        // read it as an empty database) must not be silently re-initialised.
        if let Some(p) = path {
            harden::check_file_size(&conn, p)?;
        }
        if found > 0 {
            schema::verify_schema(&conn, found)?;
            harden::quick_check(&conn, bytes)?;
        }
    }

    if access == Access::ReadWrite {
        // `journal_mode` returns the resulting mode ("memory" for in-memory DBs).
        let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        conn.execute_batch("PRAGMA synchronous = NORMAL;")?;
    } else {
        conn.execute_batch("PRAGMA query_only = ON;")?;
    }
    conn.execute_batch(
        "PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -16384;
         PRAGMA mmap_size = 0;
         PRAGMA foreign_keys = OFF;",
    )?;
    if access == Access::ReadWrite && found < SCHEMA_VERSION {
        found = schema::migrate(&mut conn)?;
    }
    let wm = {
        let _armed = budget.arm(
            harden::time_budget(harden::db_bytes(&conn)?),
            "the dictionary watermarks",
        );
        read_watermarks(&conn)?
    };
    Ok(Store {
        conn,
        wm,
        version: found,
        budget,
    })
}

/// `max(id) + 1` of a dictionary table (0 when empty).
fn next_id(conn: &Connection, sql: &str, what: &str) -> Result<u32, StoreError> {
    let max: Option<i64> = conn.query_row(sql, [], |r| r.get(0))?;
    match max {
        None => Ok(0),
        Some(m) => m
            .checked_add(1)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| StoreError::Corrupt(format!("{what}: id {m} out of range"))),
    }
}

/// Reads the per-dictionary watermarks (`max(id) + 1`). Gaps are detected at load.
pub(crate) fn read_watermarks(conn: &Connection) -> Result<Watermarks, StoreError> {
    Ok(Watermarks {
        names: next_id(conn, "SELECT max(id) FROM names", "names")?,
        hosts: next_id(conn, "SELECT max(id) FROM hosts", "hosts")?,
        domains: next_id(conn, "SELECT max(id) FROM domains", "domains")?,
        labels: next_id(conn, "SELECT max(id) FROM labels", "labels")?,
        addresses: next_id(conn, "SELECT max(id) FROM addresses", "addresses")?,
        label_sets: next_id(conn, "SELECT max(id) FROM label_sets", "label_sets")?,
        dirty_seen: Default::default(),
        unlinked_hosts: unlinked_hosts(conn)?,
    })
}

/// Ids of the persisted hosts that have no registrable domain yet.
fn unlinked_hosts(conn: &Connection) -> Result<Vec<u32>, StoreError> {
    let mut st = conn.prepare("SELECT id FROM hosts WHERE domain_id = 0 ORDER BY id")?;
    let mut rows = st.query([])?;
    let mut ids: Vec<u32> = Vec::new();
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let id = u32::try_from(id)
            .map_err(|_| StoreError::Corrupt(format!("hosts: id {id} out of range")))?;
        // Rows come back in rowid order: a repeat means shared b-tree pages, which
        // would otherwise replay the same ids until the time budget runs out (G12).
        if ids.last().is_some_and(|&last| id <= last) {
            return Err(StoreError::Corrupt(format!(
                "hosts: id {id} repeated or out of order (damaged b-tree)"
            )));
        }
        ids.push(id);
    }
    Ok(ids)
}

pub(crate) fn meta(conn: &Connection, key: &str) -> Result<Option<String>, StoreError> {
    Ok(conn
        .prepare_cached("SELECT value FROM meta WHERE key = ?1")?
        .query_row([key], |r| r.get(0))
        .optional()?)
}

pub(crate) fn set_meta(conn: &Connection, key: &str, value: &str) -> Result<(), StoreError> {
    conn.prepare_cached("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)")?
        .execute((key, value))?;
    Ok(())
}
