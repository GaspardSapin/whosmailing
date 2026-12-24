//! `whosmailing-store`: SQLite persistence for WhosMailing (bundled `rusqlite`).
//!
//! Owns the on-disk schema and its migrations, saves and reloads a
//! [`whosmailing_model::Model`], and records scan state, IMAP usage and trash
//! batches. See `docs/specs/01-core-model.md` §5.
//!
//! Design rules:
//! - The in-memory [`Model`] is the single source of truth: every write method
//!   reads its data from a `&Model`.
//! - Dictionary ids **are** pool ids. Pools are append-only and persisted above a
//!   per-pool watermark; [`Store::load_model`] rejects id gaps (`Corrupt`).
//! - Writes run in `IMMEDIATE` transactions of at most [`BATCH_ROWS`] rows through
//!   cached prepared statements. All SQL is parameterized.
//! - Corrupt or foreign database files yield errors, never panics.
//!
//! Typical demo flow:
//! ```no_run
//! # fn main() -> Result<(), whosmailing_store::StoreError> {
//! use whosmailing_model::{DemoConfig, generate, demo::DEMO_MAILBOX};
//! use whosmailing_store::Store;
//! let cfg = DemoConfig { count: 10_000, ..DemoConfig::default() };
//! let model = generate(&cfg);
//! let mut store = Store::open(std::path::Path::new("demo.db"))?;
//! let account = store.ensure_account(&cfg.account)?;
//! let mailbox = store.ensure_mailbox(account, DEMO_MAILBOX, 1)?; // 0 on a fresh DB = demo `src`
//! assert_eq!(mailbox, 0);
//! store.save_model(&model)?;
//! let reloaded = store.load_model()?;
//! assert_eq!(reloaded.len(), model.len());
//! # Ok(()) }
//! ```

#![warn(missing_docs)]

mod attach_state;
mod db;
mod harden;
mod load;
mod lock;
mod scan_state;
mod schema;
mod trash;
mod trash_move_digest;
mod usage;
mod write;

use std::cell::Cell;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

pub use attach_state::AttachRowCounts;
pub use lock::{DbLock, LockError};
pub use scan_state::{
    AccountRow, ChunkSummary, MAX_ACCOUNTS, MAX_CHUNK_UIDS, MailboxRow, MailboxState,
};
pub use schema::{
    APPLICATION_ID, MIGRATIONS, SCHEMA_VERSION, TRASH_BATCHES_TABLE, TRASH_ITEMS_TABLE,
};
pub use trash::{
    BatchState, DRAFT_LIFETIME_SECS, ItemState, MAX_LISTED_BATCHES, MAX_RULE_JSON_BYTES,
    MAX_TRASH_MOVE_ITEMS, StateTotal, TrashBatchRow, TrashMoveCounts, TrashMoveItem, draft_expired,
};
pub use trash_move_digest::{
    CONFIRM_CODE_LEN, DIGEST_HEX_LEN, DigestRecord, DigestSample, confirm_code, digest_batch,
    digest_from_hex, digest_to_hex, is_confirm_code,
};

/// Maximum number of message rows written per transaction (spec §5.3).
pub const BATCH_ROWS: u32 = 10_000;

/// Statistics returned by bulk writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SaveStats {
    /// Message rows written (tombstoned rows are skipped and not counted).
    pub rows: u32,
    /// Committed transactions.
    pub transactions: u32,
    /// Wall time in milliseconds (checkpoint included for `save_model`).
    pub elapsed_ms: u64,
}

/// Errors of the store.
///
/// Marked `#[non_exhaustive]`: match with a wildcard arm.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StoreError {
    /// SQLite error (open, I/O inside SQLite, constraint, busy, ...).
    ///
    /// Never `SQLITE_NOMEM`: SQLite running out of memory is `Io` of kind
    /// `OutOfMemory`, like every other failed allocation of the store (see the
    /// `From<rusqlite::Error>` impl).
    #[error("sqlite: {0}")]
    Sqlite(#[source] rusqlite::Error),
    /// Filesystem error (creating the parent directory).
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    /// The database was written by a newer binary.
    #[error("database schema v{found} is newer than supported v{supported}")]
    SchemaTooNew {
        /// `PRAGMA user_version` of the file.
        found: u32,
        /// Highest version this binary knows.
        supported: u32,
    },
    /// The database content is inconsistent (id gap, out-of-range value,
    /// foreign file, ...).
    #[error("corrupt database: {0}")]
    Corrupt(String),
    /// A caller argument is invalid (row range, model not matching the database,
    /// unplanned scan chunk, value out of range, ...). Nothing was written.
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// A referenced account, mailbox or trash move batch does not exist.
    #[error("not found: {0}")]
    NotFound(String),
    /// A pass over the database exceeded its time budget (10 s plus 1 s per 4 MiB):
    /// slow storage (network share, cloud placeholder) as much as a hostile file,
    /// so it is not proof of corruption (G22). The message names what was being read.
    #[error("reading {operation} from the database took longer than {secs} s")]
    Timeout {
        /// The budget that was exceeded, in whole seconds.
        secs: u64,
        /// What was being read, as a noun phrase (`"the model"`, `"the pending scan
        /// chunks"`, ...), so a message names what timed out.
        operation: &'static str,
    },
}

/// Every `rusqlite::Error` the store propagates with `?` goes through here, so
/// SQLite's `SQLITE_NOMEM` (out of memory: a page-cache, statement or value
/// allocation failed) becomes `Io` of kind `OutOfMemory`, the same variant the
/// store's own fallible allocations use (`harden::out_of_memory`), and callers
/// that tell memory exhaustion apart from a damaged or unusable database see one
/// representation. Any other error stays `Sqlite`.
impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        if harden::is_out_of_memory(&e) {
            StoreError::Io(std::io::Error::new(
                std::io::ErrorKind::OutOfMemory,
                "SQLite ran out of memory",
            ))
        } else {
            StoreError::Sqlite(e)
        }
    }
}

/// Number of entries already persisted per dictionary (= next id to write).
#[derive(Clone, Debug, Default)]
pub(crate) struct Watermarks {
    pub names: u32,
    pub hosts: u32,
    pub domains: u32,
    pub labels: u32,
    pub addresses: u32,
    pub label_sets: u32,
    /// Prefix of `Dictionaries::addr_name_dirty` already written. Reset to 0
    /// when the log is shorter (drained by the caller, or another model).
    pub dirty_seen: Cell<usize>,
    /// Persisted hosts whose `domain_id` is still 0, ascending. The model may
    /// link such a host to a registrable domain later (`intern_host`, first
    /// non-empty link wins); the next write persists the link.
    pub unlinked_hosts: Vec<u32>,
}

/// A WhosMailing SQLite database.
///
/// Not `Sync`: one `Store` per thread (wrap it in a `Mutex` to share).
pub struct Store {
    pub(crate) conn: Connection,
    pub(crate) wm: Watermarks,
    pub(crate) version: u32,
    /// Time budget shared with the connection's progress handler.
    pub(crate) budget: harden::Budget,
}

impl Store {
    /// Arms the time budget (10 s + 1 s per 4 MiB) for one read outside open and
    /// load (F6) and returns the guard with the database size, which bounds the
    /// rows the read may collect ([`harden::max_rows`]). The guard restores the
    /// previous deadline when dropped. Writes stay unarmed on purpose.
    pub(crate) fn read_guard(
        &self,
        operation: &'static str,
    ) -> Result<(harden::Armed<'_>, u64), StoreError> {
        let bytes = harden::db_bytes(&self.conn).map_err(harden::hostile)?;
        Ok((
            self.budget.arm(harden::time_budget(bytes), operation),
            bytes,
        ))
    }

    /// Opens (or creates) the database at `path`.
    ///
    /// The path is made absolute first, so a name such as `file:x.db?mode=memory`
    /// is a plain file name, never a SQLite URI. Creates missing parent
    /// directories (mode 0700 on Unix) and the file (0600 on Unix; an existing
    /// file or `-wal`/`-shm` wider than that is tightened to 0600, best effort; the
    /// directory only when it is the default data directory),
    /// refuses symlinks (Unix: `NOFOLLOW`; Windows: a final component that is a
    /// symlink, junction or other reparse point is `InvalidInput`), then validates the file
    /// **before** touching it: identity (`application_id`, `user_version`), size
    /// against the page count, exact schema objects, `PRAGMA quick_check`. Only a
    /// validated file gets the pragmas of spec §5.1 (WAL, ...) and the pending
    /// migrations (one transaction). A refused file is left byte-identical.
    ///
    /// # Errors
    /// `Io` (parent directory), `Sqlite` (not a database, locked, ...),
    /// `SchemaTooNew`, `Corrupt` (foreign SQLite file, truncated file, unexpected
    /// schema objects, failed integrity check).
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        db::open_file(path)
    }

    /// Opens an EXISTING database read-write: the same path handling, validation,
    /// hardening, pragmas and migrations as [`Store::open`], but it never creates
    /// anything (no file, no directory, no `SQLITE_OPEN_CREATE`).
    ///
    /// For callers that must act on a database some other run owns (for example
    /// checkpointing the old file before replacing it) and must never create or
    /// adopt a file of their own by accident.
    ///
    /// # Errors
    /// `NotFound` (no such file or directory), otherwise as [`Store::open`].
    pub fn open_existing(path: &Path) -> Result<Store, StoreError> {
        db::open_file_existing(path)
    }

    /// Opens an existing database read-only (`SQLITE_OPEN_READ_ONLY`).
    ///
    /// Never creates the file, migrates, or changes the journal mode, and runs
    /// the same validation as [`Store::open`]. Write methods fail with `Sqlite`.
    /// The 100-byte header (magic, `application_id`, `user_version`) is read and
    /// judged BEFORE SQLite opens the file, so refusing a foreign file creates and
    /// deletes nothing next to it. A WhosMailing database in WAL mode may still get its
    /// `-shm`/`-wal` side files when the directory is writable; the main file is not
    /// modified.
    ///
    /// # Errors
    /// `NotFound` (no such file), `Corrupt` (not initialised, older schema that
    /// needs a migration, or any validation failure of [`Store::open`]),
    /// `SchemaTooNew`, `Sqlite`, `Io`.
    pub fn open_read_only(path: &Path) -> Result<Store, StoreError> {
        db::open_file_read_only(path)
    }

    /// Opens a private in-memory database (tests, benchmarks).
    ///
    /// # Errors
    /// `Sqlite` when SQLite cannot allocate the database.
    pub fn open_in_memory() -> Result<Store, StoreError> {
        db::open_memory()
    }

    /// Default per-user database path: `ProjectDirs("app", "WhosMailing",
    /// "WhosMailing").data_dir()/whosmailing.db` (Windows:
    /// `%APPDATA%\WhosMailing\WhosMailing\data\whosmailing.db`). `None` when no home
    /// directory can be determined.
    pub fn default_path() -> Option<PathBuf> {
        db::default_path()
    }

    /// Schema version of the open database (`PRAGMA user_version`, equal to
    /// [`SCHEMA_VERSION`] after a successful open).
    pub fn schema_version(&self) -> u32 {
        self.version
    }

    /// Reads a `meta` value (`app_version`, `created_at`, `demo_seed`, ...).
    ///
    /// Runs under the time budget like every read (F6).
    ///
    /// # Errors
    /// `Sqlite`; `Corrupt` (unreadable value); `Timeout` when the time budget expires.
    pub fn meta(&self, key: &str) -> Result<Option<String>, StoreError> {
        let (_armed, _) = self.read_guard("the meta values")?;
        db::meta(&self.conn, key).map_err(harden::hostile)
    }

    /// Inserts or replaces a `meta` value.
    ///
    /// # Errors
    /// `InvalidInput` (key and value together longer than the SQLite length limit,
    /// 1 MiB less 8 KiB); `Sqlite`.
    pub fn set_meta(&mut self, key: &str, value: &str) -> Result<(), StoreError> {
        harden::check_free_text("meta key", key)?;
        harden::check_free_text("meta value", value)?;
        if key.len() + value.len() > harden::MAX_FREE_TEXT_BYTES {
            return Err(StoreError::InvalidInput(format!(
                "meta key and value are {} bytes together, above the {}-byte limit",
                key.len() + value.len(),
                harden::MAX_FREE_TEXT_BYTES
            )));
        }
        db::set_meta(&self.conn, key, value)
    }

    /// Number of persisted messages (`SELECT count(*) FROM messages`).
    ///
    /// The scan runs under the time budget (a damaged b-tree cannot hang it).
    ///
    /// # Errors
    /// `Sqlite`; `Corrupt` on a negative count; `Timeout` when the time budget expires.
    pub fn message_count(&self) -> Result<u64, StoreError> {
        let (_armed, _) = self.read_guard("the message count")?;
        let n: i64 = self
            .conn
            .query_row("SELECT count(*) FROM messages", [], |r| r.get(0))
            .map_err(harden::map_hostile)?;
        u64::try_from(n).map_err(|_| StoreError::Corrupt(format!("negative count {n}")))
    }

    /// Removes every message, attachment, dictionary entry and scan chunk
    /// (accounts, mailboxes, trash move and usage are kept), resets the watermarks
    /// and checkpoints the WAL. Used before saving a different model (e.g.
    /// `demo generate --force`).
    ///
    /// # Errors
    /// `Sqlite`.
    pub fn clear_model(&mut self) -> Result<(), StoreError> {
        write::clear_model(self)
    }
}
