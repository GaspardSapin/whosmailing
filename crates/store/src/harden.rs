//! Defences against hostile or damaged database files and unsafe paths
//! (SECURITY.md G1, G5, G7, G8, G10, G12, G17; QA-2 truncation).
//!
//! - connection hardening: defensive mode, no views/triggers, untrusted schema,
//!   lowered `SQLITE_LIMIT_LENGTH`;
//! - [`Budget`]: a wall-clock budget enforced through SQLite's progress handler
//!   and, for the operations that never call it (`OP_Count`, ...), through a
//!   watchdog thread that interrupts the connection;
//! - file checks: size against `page_count * page_size`, `PRAGMA quick_check`;
//! - path handling: absolute paths only (SQLite never sees a `file:` URI), no
//!   NTFS alternate data streams on Windows, private permissions on Unix.

use std::cell::Cell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rusqlite::config::DbConfig;
use rusqlite::limits::Limit;
use rusqlite::{Connection, ErrorCode, InterruptHandle, OptionalExtension};

use crate::StoreError;

/// `SQLITE_LIMIT_LENGTH` applied to every connection: SQLite refuses any string
/// or blob longer than this and any row (the whole record, header included)
/// longer than this, with `SQLITE_TOOBIG`.
const SQLITE_LENGTH_LIMIT: i32 = 1 << 20;

/// Largest display name or label accepted on load and save: 1 MiB minus the six
/// bytes of record around it (BUG-5).
///
/// The limit applies to the *record* of the row, not to the bound text alone. A
/// `names` / `labels` row is `(id INTEGER PRIMARY KEY, value TEXT)`: the id is a
/// rowid alias stored as NULL (1 serial-type byte), the text has a serial type of
/// `2 * len + 13`, a 4-byte varint from `len = 1,048,570` on, and the header
/// starts with its own size byte. The record is therefore `len + 1 + 1 + 4`
/// bytes, so the longest value that still fits is `limit - 6` = 1,048,570
/// (checked against SQLite itself by `value_limits_match_sqlite` in the unit tests).
/// Writing the same constant on save and checking it on load keeps a database
/// from ever holding a value the reader would refuse.
pub(crate) const MAX_TEXT_BYTES: usize = SQLITE_LENGTH_LIMIT as usize - 6;

/// Most members of one label set: the `label_sets.members` blob is 4 bytes per
/// member and, like a text, has to fit the record (`len + 1 + 1 + 4` bytes from
/// `len = 1,048,570`, `len + 5` below). The largest multiple of 4 that fits is
/// 1,048,568 bytes.
pub(crate) const MAX_LABEL_SET_MEMBERS: usize = 262_142;

/// Largest address, host or domain accepted on load and save. The headers crate
/// caps addresses at 320 bytes and DNS names at 253.
pub(crate) const MAX_ADDR_BYTES: usize = 4096;

/// Largest free text the store binds on behalf of its caller (account email,
/// mailbox name, special-use attribute, `meta` key and value, trash move rule
/// JSON). Those rows carry up to ten other small columns (and the `mailboxes` row
/// a second text, the special-use attribute, capped at [`MAX_SPECIAL_USE_BYTES`]),
/// so 8 KiB is left for the record around the text: a longer value is
/// `InvalidInput`, never a raw `SQLITE_TOOBIG` from the write.
pub(crate) const MAX_FREE_TEXT_BYTES: usize = SQLITE_LENGTH_LIMIT as usize - 8192;

/// Largest RFC 6154 special-use attribute (`\All`, `\Sent`, ...) stored next to a
/// mailbox name in the same row.
pub(crate) const MAX_SPECIAL_USE_BYTES: usize = 4096;

/// Lower bound of the on-disk size of one `messages` row, used to cap the number
/// of rows a file of a given size can hold (G12).
///
/// The smallest possible cell of the `messages` primary-key b-tree is a one-byte
/// payload length plus a record of one header-size byte and eight one-byte serial
/// types (every column a constant 0 or 1, no body) = 10 bytes, and each cell also
/// needs a 2-byte cell pointer, so a row occupies at least 12 bytes. Using 10
/// leaves slack: a legitimate file is never refused, while a file of `n` bytes
/// still cannot yield more than `n / 10` rows.
pub(crate) const MIN_MESSAGE_BYTES: u64 = 10;

/// Typical on-disk size of one message row (a 9-byte record header, a length
/// byte, about 22 bytes of values and a 2-byte pointer, before page fill). Only a
/// *hint* for the up-front allocation of the model, which replaces `count(*)`: a
/// file with more rows than that simply grows the columns.
pub(crate) const ESTIMATED_MESSAGE_BYTES: u64 = 32;

/// Upper bound of the rows reserved up front (50 million, the largest demo
/// database): a hostile file cannot make the reader reserve more than that
/// before a single row has been validated.
pub(crate) const MAX_PREALLOC_ROWS: u64 = 50_000_000;

/// Largest database (bytes) that gets a `PRAGMA quick_check` at open (about 1 s).
pub(crate) const QUICK_CHECK_MAX_BYTES: u64 = 256 << 20;

/// VM instructions between two progress-handler calls.
const PROGRESS_OPS: i32 = 1000;

/// Base time budget of a guarded operation, before the per-size allowance.
const BUDGET_BASE_SECS: u64 = 10;
/// Size allowance: one extra second per 4 MiB of database (about 30x slower
/// than the measured 150 MB/s load throughput).
const BUDGET_BYTES_PER_SEC: u64 = 4 << 20;

fn corrupt(msg: String) -> StoreError {
    StoreError::Corrupt(msg)
}

/// Shortens untrusted text for an error message.
pub(crate) fn clip(s: &str) -> String {
    let mut out: String = s.chars().take(80).collect();
    if out.len() < s.len() {
        out.push('…');
    }
    out
}

/// Whether `e` is SQLite's `SQLITE_NOMEM` (`ErrorCode::OutOfMemory`).
pub(crate) fn is_out_of_memory(e: &rusqlite::Error) -> bool {
    use rusqlite::Error as E;
    match e {
        E::SqliteFailure(f, _) => f.code == ErrorCode::OutOfMemory,
        E::SqlInputError { error, .. } => error.code == ErrorCode::OutOfMemory,
        _ => false,
    }
}

/// Maps the SQLite errors a hostile file can provoke onto `Corrupt`, an
/// exceeded time budget onto `Timeout` (G22: slow storage is not corruption) and
/// `SQLITE_NOMEM` onto `Io` (`OutOfMemory`), which is no damage either.
pub(crate) fn map_hostile(e: rusqlite::Error) -> StoreError {
    use rusqlite::Error as E;
    match &e {
        E::SqliteFailure(f, _) => match f.code {
            ErrorCode::OperationInterrupted => {
                let (secs, operation) = ARMED.with(Cell::get);
                StoreError::Timeout { secs, operation }
            }
            ErrorCode::TooBig => corrupt("a value exceeds the length limit".into()),
            ErrorCode::DatabaseCorrupt => corrupt(e.to_string()),
            _ => StoreError::from(e),
        },
        E::InvalidColumnType(..) | E::FromSqlConversionFailure(..) | E::Utf8Error(..) => {
            corrupt(format!("unexpected column content: {e}"))
        }
        _ => StoreError::from(e),
    }
}

/// Applies [`map_hostile`] to the `Sqlite` variant of an error (the `?` operator
/// has already wrapped a raw `rusqlite::Error`); other errors pass through.
pub(crate) fn hostile(e: StoreError) -> StoreError {
    match e {
        StoreError::Sqlite(e) => map_hostile(e),
        other => other,
    }
}

/// A failed allocation is not damage: it is `Io` of kind `OutOfMemory` (G6).
pub(crate) fn out_of_memory(what: &str) -> StoreError {
    StoreError::Io(std::io::Error::new(
        std::io::ErrorKind::OutOfMemory,
        format!("{what}: not enough memory to read the database"),
    ))
}

/// Rows reserved ahead at a time by [`push_bounded`].
const RESERVE_CHUNK: u64 = 1 << 16;

/// Appends one row of a bounded read (F6).
///
/// The b-tree of an untrusted file is not trusted to be a tree, so the number of
/// rows is capped by what a file of `db_bytes` can hold (`max_rows`, see
/// [`max_rows`]); and `Vec::push` aborts when it cannot allocate, so the room is
/// reserved ahead and fallibly, at most [`RESERVE_CHUNK`] rows at a time and never
/// past the cap.
///
/// # Errors
/// `Corrupt` once `out` already holds `max_rows` rows; `Io` (`OutOfMemory`) when
/// the reserve fails.
pub(crate) fn push_bounded<T>(
    out: &mut Vec<T>,
    item: T,
    max_rows: u64,
    what: &str,
) -> Result<(), StoreError> {
    let have = out.len() as u64;
    if have >= max_rows {
        return Err(corrupt(format!(
            "{what}: more than {max_rows} rows, which a file of this size cannot hold"
        )));
    }
    if out.len() == out.capacity() {
        let more = usize::try_from((max_rows - have).min(RESERVE_CHUNK)).unwrap_or(1);
        out.try_reserve(more).map_err(|_| out_of_memory(what))?;
    }
    out.push(item);
    Ok(())
}

/// Most rows of one of the tables read here (`messages`, `scan_chunks`,
/// `purgatory_items`) that a database of `db_bytes` bytes can hold. The smallest
/// row of those tables is a cell of 9 bytes (`purgatory_items`: payload length,
/// header of 8 bytes, no body) plus its 2-byte pointer, so dividing by
/// [`MIN_MESSAGE_BYTES`] (10) never refuses a real file.
pub(crate) fn max_rows(db_bytes: u64) -> u64 {
    (db_bytes / MIN_MESSAGE_BYTES).min(u64::from(u32::MAX))
}

/// Refuses a free text that cannot be bound without hitting `SQLITE_LIMIT_LENGTH`.
///
/// # Errors
/// `InvalidInput` naming `what` when `value` is longer than [`MAX_FREE_TEXT_BYTES`].
pub(crate) fn check_free_text(what: &str, value: &str) -> Result<(), StoreError> {
    check_max_len(what, value, MAX_FREE_TEXT_BYTES)
}

/// `InvalidInput` naming `what` when `value` is longer than `max` bytes.
pub(crate) fn check_max_len(what: &str, value: &str, max: usize) -> Result<(), StoreError> {
    if value.len() > max {
        return Err(StoreError::InvalidInput(format!(
            "{what} is {} bytes, above the {max}-byte limit",
            value.len()
        )));
    }
    Ok(())
}

// ------------------------------------------------------------ budget ---

static BASE: OnceLock<Instant> = OnceLock::new();

thread_local! {
    /// Whole seconds (rounded up) and operation name of the budget armed last on this
    /// thread, read by [`map_hostile`] to say which budget ran out and on what. Per thread because a `Store` is
    /// used (and its guards are armed and dropped) on one thread; kept after the
    /// guard drops, since the error is mapped afterwards; an inner guard hands the
    /// outer value back.
    static ARMED: Cell<(u64, &'static str)> = const { Cell::new((0, "the database")) };
}

/// Milliseconds since the first call, plus one (never 0, which means "off").
fn now_ms() -> u64 {
    let base = BASE.get_or_init(Instant::now);
    u64::try_from(base.elapsed().as_millis())
        .unwrap_or(u64::MAX - 1)
        .saturating_add(1)
}

/// Wall-clock deadline shared with the connection's progress handler and with a
/// watchdog thread.
///
/// While armed, SQLite aborts the running statement with `SQLITE_INTERRUPT` once
/// the deadline passes: the progress handler does it between VM instructions, and
/// the watchdog thread (see [`Budget::watch`]) calls `sqlite3_interrupt` for the
/// operations that run inside one instruction and never consult the handler
/// (`SELECT count(*)` on a b-tree whose pages are shared, G12). Disarmed (the
/// default) the handler costs one atomic load per [`PROGRESS_OPS`] VM
/// instructions and the watchdog sleeps.
#[derive(Clone, Debug, Default)]
pub(crate) struct Budget {
    deadline: Arc<AtomicU64>,
    dog: Arc<OnceLock<Watchdog>>,
    /// Guards armed so far (tests: proves that a read runs under the budget).
    #[cfg(test)]
    arms: Arc<AtomicU64>,
}

/// Restores the deadline that was armed before it when dropped (none: disarms).
/// Guards nest: an inner guard (a statement run under a tighter or looser budget
/// inside a larger pass) hands the outer deadline back, it never switches the
/// budget off for the rest of the outer pass (G22).
pub(crate) struct Armed<'a> {
    budget: &'a Budget,
    /// Deadline of the progress handler before this guard (0 = off).
    prev_ms: u64,
    /// Deadline of the watchdog thread before this guard.
    prev_dog: Option<Instant>,
    /// Budget seconds and operation reported before this guard (see `ARMED`).
    prev_armed: (u64, &'static str),
}

impl Budget {
    /// Starts a deadline `d` from now.
    pub(crate) fn arm(&self, d: Duration, operation: &'static str) -> Armed<'_> {
        #[cfg(test)]
        self.arms.fetch_add(1, Ordering::Relaxed);
        let ms = u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
        let prev_ms = self
            .deadline
            .swap(now_ms().saturating_add(ms).max(1), Ordering::Relaxed);
        let prev_dog = self.dog.get().and_then(|dog| dog.arm(d));
        let secs = d.as_secs() + u64::from(d.subsec_nanos() > 0);
        let prev_armed = ARMED.with(|c| c.replace((secs, operation)));
        Armed {
            budget: self,
            prev_ms,
            prev_dog,
            prev_armed,
        }
    }

    /// Starts the watchdog thread of this budget for `conn`: from now on an armed
    /// budget that expires interrupts whatever statement `conn` is running, even
    /// one that never calls the progress handler. Idempotent.
    ///
    /// # Errors
    /// `Io` when the thread cannot be started (the open fails closed: without the
    /// watchdog the budget would not hold).
    pub(crate) fn watch(&self, conn: &Connection) -> Result<(), StoreError> {
        if self.dog.get().is_none() {
            let dog = Watchdog::spawn(conn.get_interrupt_handle())?;
            // A concurrent caller may have won: its watchdog stays, ours stops.
            let _ = self.dog.set(dog);
        }
        Ok(())
    }

    /// Number of guards armed so far.
    #[cfg(test)]
    pub(crate) fn arms(&self) -> u64 {
        self.arms.load(Ordering::Relaxed)
    }

    fn handler(&self) -> impl FnMut() -> bool + Send + 'static {
        let deadline = Arc::clone(&self.deadline);
        move || {
            let t = deadline.load(Ordering::Relaxed);
            t != 0 && now_ms() > t
        }
    }
}

impl Drop for Armed<'_> {
    fn drop(&mut self) {
        self.budget.deadline.store(self.prev_ms, Ordering::Relaxed);
        if self.prev_ms != 0 {
            // An outer guard is still armed: it is the budget in force again.
            ARMED.with(|c| c.set(self.prev_armed));
        }
        if let Some(dog) = self.budget.dog.get() {
            dog.restore(self.prev_dog);
        }
    }
}

/// Delay between two interrupts while an expired budget is still armed: a lone
/// `sqlite3_interrupt` is forgotten when it lands between two statements.
const WATCHDOG_RETRY: Duration = Duration::from_millis(50);

/// A thread that interrupts one connection when the armed deadline passes.
#[derive(Debug)]
struct Watchdog {
    shared: Arc<DogShared>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Debug, Default)]
struct DogShared {
    state: Mutex<DogState>,
    wake: Condvar,
}

#[derive(Debug, Default)]
struct DogState {
    /// Instant at which to interrupt; `None` while disarmed.
    deadline: Option<Instant>,
    stop: bool,
    /// Interrupts issued so far (tests).
    fired: u32,
}

impl DogShared {
    fn lock(&self) -> MutexGuard<'_, DogState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Thread body: sleeps until the deadline, then interrupts `handle`. Arm,
    /// disarm and the interrupt are serialised by the state lock, so a disarmed
    /// budget is never interrupted afterwards.
    fn run(&self, handle: &InterruptHandle) {
        let mut st = self.lock();
        loop {
            if st.stop {
                return;
            }
            let Some(deadline) = st.deadline else {
                st = self.wake.wait(st).unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            let now = Instant::now();
            if now >= deadline {
                handle.interrupt();
                st.fired = st.fired.saturating_add(1);
                st.deadline = Some(now + WATCHDOG_RETRY);
            } else {
                st = self
                    .wake
                    .wait_timeout(st, deadline - now)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        }
    }
}

impl Watchdog {
    fn spawn(handle: InterruptHandle) -> std::io::Result<Self> {
        let shared = Arc::new(DogShared::default());
        let thread = {
            let shared = Arc::clone(&shared);
            std::thread::Builder::new()
                .name("whosmailing-store-watchdog".into())
                .stack_size(64 << 10)
                .spawn(move || shared.run(&handle))?
        };
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// Arms the deadline `d` from now and returns the one it replaces.
    fn arm(&self, d: Duration) -> Option<Instant> {
        // A deadline too far away to represent is the same as none.
        let prev = std::mem::replace(
            &mut self.shared.lock().deadline,
            Instant::now().checked_add(d),
        );
        self.shared.wake.notify_all();
        prev
    }

    /// Puts `prev` (the deadline before the guard being dropped; `None` = off) back.
    fn restore(&self, prev: Option<Instant>) {
        self.shared.lock().deadline = prev;
        self.shared.wake.notify_all();
    }

    #[cfg(test)]
    fn fired(&self) -> u32 {
        self.shared.lock().fired
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.wake.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Time allowed for a pass over a database of `db_bytes` bytes.
pub(crate) fn time_budget(db_bytes: u64) -> Duration {
    Duration::from_secs(BUDGET_BASE_SECS.saturating_add(db_bytes / BUDGET_BYTES_PER_SEC))
}

// -------------------------------------------------------- connection ---

/// Applies the defensive settings to a fresh connection (before any read of an
/// untrusted file) and installs the budget's progress handler and watchdog.
pub(crate) fn harden(conn: &mut Connection, budget: &Budget) -> Result<(), StoreError> {
    // Schema objects of an untrusted file may not run application functions.
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    // Corrupting the file through SQL (writable_schema, shadow tables) is refused.
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    // WhosMailing has neither views nor triggers (the schema check rejects them;
    // this is the second line).
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW, false)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false)?;
    conn.set_limit(Limit::SQLITE_LIMIT_LENGTH, SQLITE_LENGTH_LIMIT)?;
    conn.progress_handler(PROGRESS_OPS, Some(budget.handler()))?;
    budget.watch(conn)?;
    Ok(())
}

// ------------------------------------------------------- file checks ---

fn wal_path(path: &Path) -> PathBuf {
    let mut s: OsString = path.as_os_str().to_owned();
    s.push("-wal");
    PathBuf::from(s)
}

/// Total size of the database as SQLite sees it: `page_count * page_size`.
pub(crate) fn db_bytes(conn: &Connection) -> Result<u64, StoreError> {
    let size: i64 = conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
    let count: i64 = conn.query_row("PRAGMA page_count", [], |r| r.get(0))?;
    Ok(u64::try_from(size)
        .unwrap_or(0)
        .saturating_mul(u64::try_from(count).unwrap_or(0)))
}

/// Size of the `-wal` file next to the database `conn` has open (0 when there is
/// none, or for an in-memory database).
fn wal_bytes(conn: &Connection) -> u64 {
    conn.path()
        .filter(|p| !p.is_empty())
        .and_then(|p| std::fs::metadata(wal_path(Path::new(p))).ok())
        .map_or(0, |m| m.len())
}

/// Most bytes of text and blobs one load may read in total (G19): the database
/// size plus the WAL file. WhosMailing stores each dictionary value once, inside its
/// pages, so honest data never exceeds this; rows that share one overflow chain
/// (a crafted file) do.
pub(crate) fn payload_cap(conn: &Connection) -> Result<u64, StoreError> {
    Ok(db_bytes(conn)?.saturating_add(wal_bytes(conn)))
}

/// Detects a truncated file: SQLite rounds a torn last page up and zero-fills
/// it, silently altering cells, so the size must be a whole number of pages and
/// must cover `page_count` pages. A WAL with frames may legitimately extend the
/// database beyond the main file, so the second test is skipped then.
pub(crate) fn check_file_size(conn: &Connection, path: &Path) -> Result<(), StoreError> {
    let page_size: i64 = conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
    let page_size = u64::try_from(page_size)
        .ok()
        .filter(|&p| p > 0)
        .ok_or_else(|| corrupt(format!("invalid page size {page_size}")))?;
    let expected = db_bytes(conn)?;
    let len = std::fs::metadata(path)?.len();
    if len % page_size != 0 {
        return Err(corrupt(format!(
            "file size {len} is not a multiple of the page size {page_size}: truncated file"
        )));
    }
    let wal_frames = std::fs::metadata(wal_path(path)).is_ok_and(|m| m.len() > 0);
    if len < expected && !wal_frames {
        return Err(corrupt(format!(
            "file size {len} is smaller than {expected} bytes (page_count x page_size): truncated file"
        )));
    }
    Ok(())
}

/// `PRAGMA quick_check(1)`: b-tree structure, NOT NULL and cell checks without
/// index cross-checks. Any finding → `Corrupt`. Measured at about 3.3 ms per MiB
/// (+150 ms on the 1M-row, 42.6 MiB demo database), so databases above
/// [`QUICK_CHECK_MAX_BYTES`] skip it. That is safe only because the reader no
/// longer trusts the b-trees it walks (G12): the watchdog bounds the time of every
/// armed statement, `load_model` requires strictly increasing keys and caps the
/// row count by the file size, and SQLite still reports malformed pages while
/// loading. The schema and size checks always run.
pub(crate) fn quick_check(conn: &Connection, db_bytes: u64) -> Result<(), StoreError> {
    if db_bytes > QUICK_CHECK_MAX_BYTES {
        return Ok(());
    }
    let first: Option<String> = conn
        .prepare("PRAGMA quick_check(1)")
        .and_then(|mut st| st.query_row([], |r| r.get(0)).optional())
        .map_err(map_hostile)?;
    match first.as_deref() {
        None | Some("ok") => Ok(()),
        Some(msg) => Err(corrupt(format!("integrity check failed: {}", clip(msg)))),
    }
}

// -------------------------------------------------------------- paths ---

/// Turns `path` into an absolute path so that SQLite never interprets it as a
/// `file:` URI (the bundled SQLite is built with `SQLITE_USE_URI`, which makes
/// any name starting with `file:` a URI even without `SQLITE_OPEN_URI`).
pub(crate) fn absolute(path: &Path) -> Result<PathBuf, StoreError> {
    Ok(std::path::absolute(path)?)
}

/// Windows only: refuses a `:` in any path component after the drive prefix.
/// `C:\dir\file:plain.db` is not a file named `file:plain.db` but the NTFS
/// alternate data stream `plain.db` of a 0-byte file `file`, invisible to `dir`
/// and Explorer (G17). `abs` is the output of [`absolute`].
///
/// # Errors
/// `InvalidInput` naming the offending component.
#[cfg(windows)]
pub(crate) fn reject_stream_path(abs: &Path) -> Result<(), StoreError> {
    use std::path::Component;
    for c in abs.components() {
        if let Component::Normal(name) = c {
            let name = name.to_string_lossy();
            if name.contains(':') {
                return Err(StoreError::InvalidInput(format!(
                    "path component \"{}\" contains ':' (an NTFS alternate data stream, not a database file)",
                    clip(&name)
                )));
            }
        }
    }
    Ok(())
}

/// No-op outside Windows, where `:` is an ordinary file-name character.
#[cfg(not(windows))]
pub(crate) fn reject_stream_path(_abs: &Path) -> Result<(), StoreError> {
    Ok(())
}

/// On Unix, resolves the symlinks of the directory part: `SQLITE_OPEN_NOFOLLOW`
/// refuses a symlink in *any* component (for example macOS `/var`), while only
/// the final component is the file the user pointed at.
#[cfg(unix)]
pub(crate) fn resolve_parent(abs: PathBuf) -> PathBuf {
    if let (Some(parent), Some(name)) = (abs.parent(), abs.file_name())
        && let Ok(p) = std::fs::canonicalize(parent)
    {
        return p.join(name);
    }
    abs
}

/// No-op outside Unix (SQLite's Windows VFS ignores `SQLITE_OPEN_NOFOLLOW`).
#[cfg(not(unix))]
pub(crate) fn resolve_parent(abs: PathBuf) -> PathBuf {
    abs
}

/// Creates the missing directories of `dir` (mode 0700 on Unix).
#[cfg(unix)]
pub(crate) fn create_private_dirs(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

/// Creates the missing directories of `dir` (Windows inherits the parent ACL).
#[cfg(not(unix))]
pub(crate) fn create_private_dirs(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)
}

/// Creates the database file with mode 0600 when it does not exist yet; SQLite
/// copies the mode of the main file to `-wal` and `-shm`. `O_EXCL` neither
/// follows nor replaces an existing file or symlink.
#[cfg(unix)]
pub(crate) fn create_private_file(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => Err(e),
        _ => Ok(()),
    }
}

/// No-op outside Unix.
#[cfg(not(unix))]
pub(crate) fn create_private_file(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Unix: tightens an EXISTING database (and its `-wal` / `-shm`) to mode 0600
/// when it is wider than that (G8: [`create_private_file`] only protects new
/// files). Best effort: a file we do not own, or any other failure, is ignored
/// (the open goes on, nothing panics). Only regular files are touched, never a
/// symlink (`chmod` would follow it). Directories keep their mode on purpose: the
/// parent of a user-chosen database may be `~/Documents`.
#[cfg(unix)]
pub(crate) fn tighten_existing(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut shm: OsString = path.as_os_str().to_owned();
    shm.push("-shm");
    for p in [path.to_path_buf(), wal_path(path), PathBuf::from(shm)] {
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        let mode = meta.permissions().mode() & 0o7777;
        if mode & !0o600 != 0 {
            let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
        }
    }
}

/// No-op outside Unix.
#[cfg(not(unix))]
pub(crate) fn tighten_existing(_path: &Path) {}

/// Unix: tightens the directory of the database to 0700 when it is WhosMailing's OWN
/// default data directory, i.e. the parent of `default` (`Store::default_path()`)
/// (G8). Any other existing directory is the user's choice and is never touched
/// (it may be `~/Documents`); [`create_private_dirs`] only protects directories it
/// creates. Best effort: failures are ignored. A symlinked directory is resolved
/// first, so the check compares real paths.
#[cfg(unix)]
pub(crate) fn tighten_default_dir(db: &Path, default: Option<&Path>) {
    use std::os::unix::fs::PermissionsExt;
    let (Some(dir), Some(own)) = (db.parent(), default.and_then(Path::parent)) else {
        return;
    };
    let (Ok(dir), Ok(own)) = (std::fs::canonicalize(dir), std::fs::canonicalize(own)) else {
        return;
    };
    if dir != own {
        return;
    }
    if let Ok(meta) = std::fs::metadata(&dir)
        && meta.is_dir()
        && meta.permissions().mode() & 0o7077 != 0
    {
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
}

/// No-op outside Unix.
#[cfg(not(unix))]
pub(crate) fn tighten_default_dir(_db: &Path, _default: Option<&Path>) {}

/// Windows: refuses a database path whose final component is a symbolic link,
/// junction or any other reparse point (G10). SQLite's Windows VFS ignores
/// `SQLITE_OPEN_NOFOLLOW`, so without this a link planted next to the user's
/// database would be followed. A path that does not exist yet is fine.
///
/// # Errors
/// `InvalidInput` for a link; `Io` when the metadata cannot be read.
#[cfg(windows)]
pub(crate) fn reject_reparse_point(abs: &Path) -> Result<(), StoreError> {
    use std::os::windows::fs::MetadataExt;
    /// `FILE_ATTRIBUTE_REPARSE_POINT`.
    const REPARSE_POINT: u32 = 0x400;
    match std::fs::symlink_metadata(abs) {
        Ok(m) if m.file_type().is_symlink() || m.file_attributes() & REPARSE_POINT != 0 => {
            Err(StoreError::InvalidInput(format!(
                "database path {} is a symbolic link or reparse point",
                clip(&abs.display().to_string())
            )))
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// No-op outside Windows (Unix uses `SQLITE_OPEN_NOFOLLOW`).
#[cfg(not(windows))]
pub(crate) fn reject_reparse_point(_abs: &Path) -> Result<(), StoreError> {
    Ok(())
}

/// `"SQLite format 3\0"`, the first 16 bytes of every SQLite database.
const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";
/// Size of the database header.
const HEADER_BYTES: usize = 100;

/// Validates the 100-byte header of the file at `path` BEFORE SQLite opens it
/// read-only (G18), so that a foreign file is refused without SQLite creating a
/// `-shm` / `-wal` next to it (it does so for any file whose header says "WAL"),
/// and without it deleting a stray `-wal` next to a 0-byte file.
///
/// Same verdicts, same messages as `schema::identify` plus the read-only rules
/// of `db::init`: foreign `application_id` and an empty or version-0 file
/// (`Corrupt`), a schema newer than this binary (`SchemaTooNew`), an older one
/// (`Corrupt`: read-only cannot migrate), bad magic (the `NOTADB` error SQLite
/// itself would return, as `Sqlite`).
///
/// A non-empty `-wal` is the exception: the live `application_id` and
/// `user_version` may exist only in its frames, and the side files are already
/// there, so only the size and the magic are checked and SQLite (which validates
/// again) decides.
///
/// # Errors
/// As above; `Io` when the file cannot be read.
pub(crate) fn check_header_read_only(path: &Path) -> Result<(), StoreError> {
    use std::io::Read;
    let mut head = Vec::with_capacity(HEADER_BYTES);
    std::fs::File::open(path)?
        .take(HEADER_BYTES as u64)
        .read_to_end(&mut head)?;
    if head.len() < HEADER_BYTES {
        // A WhosMailing database always has its header page in the main file (turning
        // on WAL writes it), so a stray `-wal` next to an empty file is no reason
        // to let SQLite look at it (it would delete it).
        return Err(corrupt(if head.is_empty() {
            "not a WhosMailing database (empty, never initialised)".into()
        } else {
            format!(
                "file of {} bytes is shorter than a SQLite header: truncated file",
                head.len()
            )
        }));
    }
    if head[..16] != SQLITE_MAGIC[..] {
        // What SQLite reports for a file that is not a database.
        return Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_NOTADB),
            Some("file is not a database".into()),
        )));
    }
    // The live `application_id` / `user_version` may exist only in the frames of a
    // non-empty `-wal`: the side files are already there, SQLite validates again.
    if std::fs::metadata(wal_path(path)).is_ok_and(|m| m.len() > 0) {
        return Ok(());
    }
    let be32 = |at: usize| i32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let app_id = be32(68);
    if app_id != 0 && app_id != crate::schema::APPLICATION_ID {
        return Err(corrupt(format!(
            "not a WhosMailing database (application_id {app_id:#x})"
        )));
    }
    let version = be32(60);
    let found =
        u32::try_from(version).map_err(|_| corrupt(format!("invalid user_version {version}")))?;
    let current = crate::schema::SCHEMA_VERSION;
    if found > current {
        return Err(StoreError::SchemaTooNew {
            found,
            supported: current,
        });
    }
    if found == 0 {
        return Err(corrupt(
            "not a WhosMailing database (empty, never initialised, or a foreign SQLite file)"
                .into(),
        ));
    }
    if found != current {
        return Err(corrupt(format!(
            "database schema v{found} needs a migration (current v{current}); open it read-write once"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_paths_never_look_like_uris() {
        for name in ["file:x.db", "file:x.db?mode=memory", ":memory:", "rel.db"] {
            let abs = absolute(Path::new(name)).unwrap();
            assert!(abs.is_absolute(), "{name}");
            assert!(!abs.to_string_lossy().starts_with("file:"), "{name}");
        }
        assert!(absolute(Path::new("")).is_err());
    }

    /// `SQLITE_NOMEM` is `Io(OutOfMemory)` on every path an error can take into a
    /// `StoreError`: `?` (the `From` impl), `map_hostile` and `hostile`; the other
    /// codes keep their variant.
    #[test]
    fn sqlite_nomem_maps_to_io_out_of_memory_everywhere() {
        use rusqlite::ffi;
        let nomem = || rusqlite::Error::SqliteFailure(ffi::Error::new(ffi::SQLITE_NOMEM), None);
        let is_oom = |e: StoreError| match e {
            StoreError::Io(io) => io.kind() == std::io::ErrorKind::OutOfMemory,
            _ => false,
        };
        assert!(is_out_of_memory(&nomem()));
        assert!(is_oom(StoreError::from(nomem())));
        assert!(is_oom(map_hostile(nomem())));
        assert!(is_oom(hostile(StoreError::Sqlite(nomem()))));
        let via_question_mark = || -> Result<(), StoreError> { Err(nomem())? };
        assert!(is_oom(via_question_mark().unwrap_err()));
        let input = rusqlite::Error::SqlInputError {
            error: ffi::Error::new(ffi::SQLITE_NOMEM),
            msg: "out of memory".into(),
            sql: "SELECT 1".into(),
            offset: 0,
        };
        assert!(is_oom(StoreError::from(input)));
        // Extended code: still the same primary code.
        let extended = ffi::Error::new(ffi::SQLITE_NOMEM | (1 << 8));
        assert!(is_out_of_memory(&rusqlite::Error::SqliteFailure(
            extended, None
        )));
        // Everything else is untouched.
        for code in [ffi::SQLITE_BUSY, ffi::SQLITE_FULL, ffi::SQLITE_CANTOPEN] {
            let e = rusqlite::Error::SqliteFailure(ffi::Error::new(code), None);
            assert!(!is_out_of_memory(&e));
            assert!(matches!(StoreError::from(e), StoreError::Sqlite(_)));
        }
        assert!(!is_out_of_memory(&rusqlite::Error::QueryReturnedNoRows));
    }

    /// The watchdog thread wakes on `stop`, it does not poll: dropping it while a
    /// deadline an hour away is armed (or while it is idle) returns at once. A
    /// regression to "sleep until the next poll / the deadline" would take an hour
    /// here, so the bound is loose and load-proof.
    #[test]
    fn dropping_a_watchdog_does_not_wait_for_its_deadline() {
        let conn = Connection::open_in_memory().unwrap();
        for armed in [true, false] {
            let dog = Watchdog::spawn(conn.get_interrupt_handle()).unwrap();
            if armed {
                dog.arm(Duration::from_secs(3600));
            }
            let start = Instant::now();
            drop(dog);
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "armed = {armed}: {:?}",
                start.elapsed()
            );
        }
    }

    #[test]
    fn expired_budget_interrupts_a_runaway_query() {
        let mut conn = Connection::open_in_memory().unwrap();
        let budget = Budget::default();
        harden(&mut conn, &budget).unwrap();
        let spin = "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) \
                    SELECT count(*) FROM c";
        let start = Instant::now();
        let err = {
            let _armed = budget.arm(Duration::from_millis(100), "the test query");
            conn.query_row(spin, [], |r| r.get::<_, i64>(0))
                .unwrap_err()
        };
        assert!(start.elapsed() < Duration::from_secs(10));
        match map_hostile(err) {
            StoreError::Timeout { secs, operation } => {
                assert_eq!(secs, 1);
                assert_eq!(operation, "the test query");
            }
            other => panic!("expected Timeout, got {other:?}"),
        }
        // Disarmed: the handler does not interrupt anything.
        let n: i64 = conn
            .query_row(
                "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 200000) \
                 SELECT count(*) FROM c",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 200_000);
    }

    /// G12: the watchdog stops a statement although the progress handler is not
    /// installed (the situation of `OP_Count`, which never calls it).
    #[test]
    fn watchdog_interrupts_without_the_progress_handler() {
        let conn = Connection::open_in_memory().unwrap();
        let budget = Budget::default();
        budget.watch(&conn).unwrap();
        budget.watch(&conn).unwrap(); // idempotent
        let spin = "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) \
                    SELECT count(*) FROM c";
        let start = Instant::now();
        let err = {
            let _armed = budget.arm(Duration::from_millis(200), "the test query");
            conn.query_row(spin, [], |r| r.get::<_, i64>(0))
                .unwrap_err()
        };
        let took = start.elapsed();
        assert!(took >= Duration::from_millis(150), "{took:?}");
        assert!(took < Duration::from_secs(10), "{took:?}");
        match map_hostile(err) {
            StoreError::Timeout { secs, operation } => {
                assert_eq!(secs, 1);
                assert_eq!(operation, "the test query");
            }
            other => panic!("expected Timeout, got {other:?}"),
        }
        let dog = budget.dog.get().unwrap();
        assert!(dog.fired() >= 1);
        // Disarmed: neither the deadline nor a stale interrupt stops the next query.
        std::thread::sleep(2 * WATCHDOG_RETRY);
        let fired = dog.fired();
        let n: i64 = conn
            .query_row(
                "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 200000) \
                 SELECT count(*) FROM c",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 200_000);
        assert_eq!(dog.fired(), fired, "a disarmed watchdog stays quiet");
    }

    const SPIN: &str = "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) \
        SELECT count(*) FROM c";

    /// G22: an inner guard hands the outer deadline back (it used to switch the
    /// budget off for the rest of the outer pass).
    #[test]
    fn inner_guard_restores_the_outer_deadline() {
        let mut conn = Connection::open_in_memory().unwrap();
        let budget = Budget::default();
        harden(&mut conn, &budget).unwrap();
        let dog = budget.dog.get().unwrap();

        let outer = budget.arm(Duration::from_millis(400), "the outer pass");
        let outer_ms = budget.deadline.load(Ordering::Relaxed);
        assert_ne!(outer_ms, 0);
        {
            // A far looser inner budget: while it lives, it is the deadline.
            let _inner = budget.arm(Duration::from_secs(3600), "the inner pass");
            assert!(budget.deadline.load(Ordering::Relaxed) > outer_ms + 1000);
            assert!(dog.shared.lock().deadline.is_some());
        }
        assert_eq!(budget.deadline.load(Ordering::Relaxed), outer_ms);
        // Still armed: the runaway query is cut off at the OUTER deadline.
        let start = Instant::now();
        let err = conn
            .query_row(SPIN, [], |r| r.get::<_, i64>(0))
            .unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(10));
        // Reported as the OUTER budget (400 ms, rounded up to 1 s) and operation, not the
        // inner hour.
        assert!(matches!(
            map_hostile(err),
            StoreError::Timeout {
                secs: 1,
                operation: "the outer pass"
            }
        ));
        drop(outer);
        assert_eq!(budget.deadline.load(Ordering::Relaxed), 0);
        assert!(dog.shared.lock().deadline.is_none(), "fully disarmed");
    }

    /// G22: a tight inner budget expires on its own; the longer outer one survives it.
    #[test]
    fn inner_expiry_leaves_the_outer_budget_running() {
        let mut conn = Connection::open_in_memory().unwrap();
        let budget = Budget::default();
        harden(&mut conn, &budget).unwrap();
        let outer = budget.arm(Duration::from_secs(3600), "the outer pass");
        let outer_ms = budget.deadline.load(Ordering::Relaxed);
        {
            let _inner = budget.arm(Duration::from_millis(100), "the inner pass");
            let err = conn
                .query_row(SPIN, [], |r| r.get::<_, i64>(0))
                .unwrap_err();
            assert!(matches!(
                map_hostile(err),
                StoreError::Timeout {
                    secs: 1,
                    operation: "the inner pass"
                }
            ));
        }
        assert_eq!(budget.deadline.load(Ordering::Relaxed), outer_ms);
        // Quiet for longer than the watchdog retry: the stale interrupt is gone.
        std::thread::sleep(2 * WATCHDOG_RETRY);
        let n: i64 = conn
            .query_row(
                "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 200000) \
                    SELECT count(*) FROM c",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 200_000);
        drop(outer);
        assert_eq!(budget.deadline.load(Ordering::Relaxed), 0);
    }

    /// G8: only WhosMailing's own default data directory is tightened.
    #[cfg(unix)]
    #[test]
    fn only_the_default_data_dir_is_tightened() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o7777;
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("own");
        let other = dir.path().join("other");
        for d in [&own, &other] {
            std::fs::create_dir(d).unwrap();
            std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let default = own.join("whosmailing.db");
        // A database elsewhere: the directory keeps its mode.
        tighten_default_dir(&other.join("a.db"), Some(&default));
        assert_eq!(mode(&other), 0o755);
        // No default path known: nothing happens.
        tighten_default_dir(&own.join("a.db"), None);
        assert_eq!(mode(&own), 0o755);
        // The default directory: 0700 (also through a symlinked spelling).
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&own, &link).unwrap();
        tighten_default_dir(&link.join("whosmailing.db"), Some(&default));
        assert_eq!(mode(&own), 0o700);
        // Already 0700 or narrower stays as it is.
        std::fs::set_permissions(&own, std::fs::Permissions::from_mode(0o500)).unwrap();
        tighten_default_dir(&default, Some(&default));
        assert_eq!(mode(&own), 0o500);
    }

    #[test]
    fn timeout_error_message_names_the_budget() {
        let e = StoreError::Timeout {
            secs: 75,
            operation: "the pending scan chunks",
        };
        assert_eq!(
            e.to_string(),
            "reading the pending scan chunks from the database took longer than 75 s"
        );
    }

    /// G22, store level and CLI independent: a query of a real `Store` that runs
    /// past its (armed) budget is `Timeout { secs }`, never `Corrupt`, and the
    /// `Store` is usable afterwards.
    #[test]
    fn expired_budget_on_a_store_is_a_timeout_not_corruption() {
        let store = crate::Store::open_in_memory().unwrap();
        let err = {
            let _armed = store
                .budget
                .arm(Duration::from_millis(150), "the test query");
            store
                .conn
                .query_row(SPIN, [], |r| r.get::<_, i64>(0))
                .unwrap_err()
        };
        match map_hostile(err) {
            StoreError::Timeout { secs, operation } => {
                assert_eq!(secs, 1);
                assert_eq!(operation, "the test query");
            }
            other => panic!("expected Timeout, got {other:?}"),
        }
        assert_eq!(store.message_count().unwrap(), 0);
    }

    /// G18: the header verdicts, without SQLite.
    #[test]
    fn header_check_matches_identify() {
        use crate::schema::{APPLICATION_ID, SCHEMA_VERSION};
        let dir = tempfile::tempdir().unwrap();
        let header = |app: i32, version: i32| {
            let mut h = vec![0u8; HEADER_BYTES];
            h[..16].copy_from_slice(SQLITE_MAGIC);
            h[60..64].copy_from_slice(&version.to_be_bytes());
            h[68..72].copy_from_slice(&app.to_be_bytes());
            h
        };
        let check = |name: &str, bytes: &[u8]| {
            let p = dir.path().join(name);
            std::fs::write(&p, bytes).unwrap();
            check_header_read_only(&p)
        };
        let v = SCHEMA_VERSION as i32;
        assert!(check("ok", &header(APPLICATION_ID, v)).is_ok());
        assert!(matches!(
            check("foreign", &header(1234, v)),
            Err(StoreError::Corrupt(m)) if m.contains("application_id 0x4d2")
        ));
        assert!(matches!(
            check("new", &header(APPLICATION_ID, v + 1)),
            Err(StoreError::SchemaTooNew { found, supported })
                if found == SCHEMA_VERSION + 1 && supported == SCHEMA_VERSION
        ));
        assert!(matches!(
            check("neg", &header(APPLICATION_ID, -1)),
            Err(StoreError::Corrupt(m)) if m.contains("invalid user_version")
        ));
        for (name, h) in [("v0", header(APPLICATION_ID, 0)), ("blank", header(0, 0))] {
            assert!(
                matches!(check(name, &h), Err(StoreError::Corrupt(_))),
                "{name}"
            );
        }
        assert!(matches!(check("empty", b""), Err(StoreError::Corrupt(_))));
        assert!(matches!(
            check("short", &[0x53; 99]),
            Err(StoreError::Corrupt(m)) if m.contains("shorter")
        ));
        let mut bad = header(APPLICATION_ID, v);
        bad[0] = b'X';
        assert!(matches!(
            check("magic", &bad),
            Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(f, _)))
                if f.code == ErrorCode::NotADatabase
        ));
        assert!(matches!(
            check_header_read_only(&dir.path().join("missing")),
            Err(StoreError::Io(_))
        ));
        // Frames in a `-wal` make the header non-authoritative: only the magic counts.
        let p = dir.path().join("walled");
        std::fs::write(&p, header(0, 0)).unwrap();
        std::fs::write(dir.path().join("walled-wal"), [1u8; 32]).unwrap();
        assert!(check_header_read_only(&p).is_ok());
        std::fs::write(&p, &bad).unwrap();
        assert!(matches!(
            check_header_read_only(&p),
            Err(StoreError::Sqlite(_))
        ));
    }

    #[test]
    fn watchdog_stops_with_its_budget() {
        let conn = Connection::open_in_memory().unwrap();
        let budget = Budget::default();
        budget.watch(&conn).unwrap();
        let armed = budget.arm(Duration::from_secs(3600), "the test query");
        // Dropping the last handle joins the thread, although its sleep is an hour.
        drop(armed);
        let start = Instant::now();
        drop(budget);
        assert!(start.elapsed() < Duration::from_secs(5));
        conn.query_row("SELECT 1", [], |r| r.get::<_, i64>(0))
            .unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn streams_are_refused_but_drive_prefixes_are_not() {
        for bad in [
            r"C:\x\file:plain.db",
            r"C:\x\file:plain.db:$DATA",
            r"C:\x\dir:s\plain.db",
            r"C:\x\a.db::$DATA",
        ] {
            assert!(
                matches!(
                    reject_stream_path(Path::new(bad)),
                    Err(StoreError::InvalidInput(_))
                ),
                "{bad}"
            );
        }
        for ok in [r"C:\x\plain.db", r"\\?\C:\x\plain.db", r"\\srv\share\a.db"] {
            reject_stream_path(Path::new(ok)).expect(ok);
        }
        // A relative name is judged after it was made absolute.
        let abs = absolute(Path::new("file:plain.db")).unwrap();
        assert!(matches!(
            reject_stream_path(&abs),
            Err(StoreError::InvalidInput(_))
        ));
    }

    #[test]
    fn connection_is_hardened() {
        let mut conn = Connection::open_in_memory().unwrap();
        harden(&mut conn, &Budget::default()).unwrap();
        assert!(conn.db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE).unwrap());
        assert!(
            !conn
                .db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA)
                .unwrap()
        );
        assert!(
            !conn
                .db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW)
                .unwrap()
        );
        assert!(
            !conn
                .db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER)
                .unwrap()
        );
        assert_eq!(conn.limit(Limit::SQLITE_LIMIT_LENGTH).unwrap(), 1 << 20);
        // A value above the limit is refused by SQLite itself.
        let err = conn
            .query_row("SELECT length(zeroblob(2000000))", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_err();
        assert!(matches!(map_hostile(err), StoreError::Corrupt(_)));
    }

    fn too_big(r: rusqlite::Result<usize>) -> bool {
        matches!(
            r,
            Err(rusqlite::Error::SqliteFailure(f, _)) if f.code == ErrorCode::TooBig
        )
    }

    /// BUG-5: the constants are exact against SQLite itself. The longest text that
    /// fits a `names` / `labels` row is `MAX_TEXT_BYTES`, one byte more is
    /// `SQLITE_TOOBIG`; same for the label-set blob (`MAX_LABEL_SET_MEMBERS` x 4
    /// bytes, and one member more). If a SQLite upgrade ever changes the record
    /// layout, this test fails instead of the write path.
    #[test]
    fn value_limits_match_sqlite() {
        let store = crate::Store::open_in_memory().unwrap();
        let conn = &store.conn;
        for table in ["names", "labels"] {
            let sql = format!("INSERT INTO {table} (id, value) VALUES (?1, ?2)");
            let ok = "n".repeat(MAX_TEXT_BYTES);
            assert_eq!(conn.execute(&sql, (1, ok.as_str())).unwrap(), 1, "{table}");
            let over = "n".repeat(MAX_TEXT_BYTES + 1);
            assert!(too_big(conn.execute(&sql, (2, over.as_str()))), "{table}");
            // The id changes the record size only through its own serial type (a
            // rowid alias is always stored as NULL), so a large id changes nothing.
            assert_eq!(
                conn.execute(&sql, (i64::from(u32::MAX), ok.as_str()))
                    .unwrap(),
                1,
                "{table}"
            );
        }
        let sql = "INSERT INTO label_sets (id, members) VALUES (?1, ?2)";
        let ok = vec![7u8; MAX_LABEL_SET_MEMBERS * 4];
        assert_eq!(conn.execute(sql, (1, ok.as_slice())).unwrap(), 1);
        let over = vec![7u8; (MAX_LABEL_SET_MEMBERS + 1) * 4];
        assert!(too_big(conn.execute(sql, (2, over.as_slice()))));
        assert_eq!(
            conn.execute(sql, (i64::from(u32::MAX), ok.as_slice()))
                .unwrap(),
            1
        );
        // Free text: even with the widest rows around it, MAX_FREE_TEXT_BYTES fits.
        let text = "e".repeat(MAX_FREE_TEXT_BYTES);
        conn.execute(
            "INSERT INTO accounts (id, email, created_at, quota_used_kb, quota_limit_kb, \
                quota_checked_at) VALUES (?1, ?2, ?3, ?4, ?4, ?3)",
            (i64::MAX, text.as_str(), i64::MAX, i64::MIN),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO mailboxes (id, account_id, name, special_use, uidvalidity, uidnext, \
                highest_modseq, max_uid, exists_count, last_full_scan_at, last_sync_at) \
                VALUES (?1, ?1, ?2, ?3, ?1, ?1, ?1, ?1, ?1, ?1, ?1)",
            (65535, text.as_str(), "s".repeat(MAX_SPECIAL_USE_BYTES)),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO purgatory_batches (id, account_id, rule_json, created_at, \
                confirmed_at, state) VALUES (?1, ?1, ?2, ?1, ?1, ?1)",
            (i64::MAX, text.as_str()),
        )
        .unwrap();
    }

    #[test]
    fn free_text_limit_is_invalid_input() {
        assert!(check_free_text("x", &"a".repeat(MAX_FREE_TEXT_BYTES)).is_ok());
        match check_free_text("account email", &"a".repeat(MAX_FREE_TEXT_BYTES + 1)) {
            Err(StoreError::InvalidInput(m)) => {
                assert!(m.contains("account email") && m.contains("limit"), "{m}");
            }
            other => panic!("expected InvalidInput, got {other:?}"),
        }
    }

    /// F6: a bounded read refuses the row after the cap and reserves ahead.
    #[test]
    fn push_bounded_caps_rows_and_reserves_ahead() {
        let mut v: Vec<u32> = Vec::new();
        for i in 0..5 {
            push_bounded(&mut v, i, 5, "t").unwrap();
        }
        match push_bounded(&mut v, 5, 5, "t") {
            Err(StoreError::Corrupt(m)) => assert!(m.contains("more than 5 rows"), "{m}"),
            other => panic!("expected Corrupt, got {other:?}"),
        }
        assert_eq!(v.len(), 5);
        // Never reserves past the cap.
        assert!(v.capacity() <= 5 + RESERVE_CHUNK as usize);
        let mut w: Vec<u8> = Vec::new();
        push_bounded(&mut w, 1, u64::from(u32::MAX), "t").unwrap();
        assert!(w.capacity() >= 1);
        assert_eq!(max_rows(100), 10);
        assert_eq!(max_rows(u64::MAX), u64::from(u32::MAX));
    }

    /// F6: every public read outside open/load arms the time budget (the guard
    /// count rises by at least one per call), whatever its outcome.
    #[test]
    fn every_public_read_runs_under_the_budget() {
        use crate::MailboxState;
        let mut store = crate::Store::open_in_memory().unwrap();
        let acc = store.ensure_account("a@x.example").unwrap();
        let mb = store.ensure_mailbox(acc, "INBOX", 7).unwrap();
        store
            .set_mailbox_state(mb, &MailboxState::default())
            .unwrap();
        store.plan_chunks(mb, 7, &[(10, 20), (30, 40)]).unwrap();
        let one = [crate::TrashMoveItem {
            mailbox: mb,
            uid: 5,
            gm_msgid: 1,
            size: 1,
        }];
        let batch = store.create_trash_plan(acc, "{}", &one).unwrap();
        store.add_imap_bytes(acc, 1, 5).unwrap();
        store.set_quota(acc, 1, 2, 3).unwrap();
        let s = &store;
        let record = crate::DigestRecord {
            account_id: acc,
            mailbox: mb,
            uidvalidity: 7,
            count: 1,
            bytes: 1,
            first_day: 1,
            last_day: 1,
            last_sync_at: None,
            axis: 0,
            protect_starred: true,
            protect_drafts: true,
            starred: 0,
            drafts: 0,
            sent: 0,
            label: String::new(),
            sample: Vec::new(),
        };
        type Read<'a> = Box<dyn Fn() -> bool + 'a>;
        let reads: Vec<(&str, Read<'_>)> = vec![
            ("meta", Box::new(|| s.meta("created_at").is_ok())),
            ("message_count", Box::new(|| s.message_count().is_ok())),
            ("mailbox_state", Box::new(|| s.mailbox_state(mb).is_ok())),
            (
                "mailbox_state (unknown)",
                Box::new(|| s.mailbox_state(99).is_err()),
            ),
            ("pending_chunks", Box::new(|| s.pending_chunks(mb).is_ok())),
            (
                "trash_move_batch_state",
                Box::new(|| s.trash_move_batch_state(batch).is_ok()),
            ),
            (
                "trash_move_batch_state (unknown)",
                Box::new(|| s.trash_move_batch_state(99).is_err()),
            ),
            (
                "trash_move_items",
                Box::new(|| s.trash_move_items(batch).is_ok()),
            ),
            (
                "trash_move_digest",
                Box::new(|| s.trash_move_digest(batch, &record).is_ok()),
            ),
            (
                "trash_move_rule_json",
                Box::new(|| s.trash_move_rule_json(batch).is_ok()),
            ),
            (
                "trash_move_counts",
                Box::new(|| s.trash_move_counts(batch).is_ok()),
            ),
            (
                "list_trash_move_batches",
                Box::new(|| s.list_trash_move_batches(acc, 10).is_ok()),
            ),
            ("imap_bytes", Box::new(|| s.imap_bytes(acc, 1).is_ok())),
            ("quota", Box::new(|| s.quota(acc).is_ok())),
            ("quota (unknown)", Box::new(|| s.quota(99).is_err())),
            ("load_model", Box::new(|| s.load_model().is_ok())),
        ];
        for (name, read) in &reads {
            let before = store.budget.arms();
            assert!(read(), "{name}: unexpected result");
            assert!(
                store.budget.arms() > before,
                "{name} ran without the budget"
            );
            // The guard names what is read, for the `Timeout` message.
            let expected = match name.split(' ').next().unwrap() {
                "meta" => "the meta values",
                "message_count" => "the message count",
                "mailbox_state" => "the mailbox state",
                "pending_chunks" => "the pending scan chunks",
                "trash_move_batch_state" => "the trash move batch state",
                "trash_move_items" => "the trash move items",
                "trash_move_digest" => "the trash move digest",
                "trash_move_rule_json" => "the trash move batch",
                "trash_move_counts" => "the trash move counts",
                "list_trash_move_batches" => "the trash move batches",
                "imap_bytes" => "the IMAP usage counter",
                "quota" => "the account quota",
                _ => "the model",
            };
            assert_eq!(ARMED.with(Cell::get).1, expected, "{name}");
        }
    }

    #[test]
    fn budget_sizes_scale_with_the_file() {
        assert_eq!(time_budget(0), Duration::from_secs(10));
        assert_eq!(time_budget(44 << 20), Duration::from_secs(21));
    }
}
