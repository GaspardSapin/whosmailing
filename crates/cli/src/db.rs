//! Thin façade over `whosmailing-store` used by the commands: load the model of
//! an existing database, create a fresh database holding a demo model, file
//! sizes, and the mapping of `StoreError` to exit code 3.
//!
//! `demo generate` first takes [`lock_target`] (an OS advisory lock on `<db>.lock`, `whosmailing_store::DbLock`).
//!
//! Commands never open a database that does not exist (`Store::open` would
//! silently create an empty one): `query`, `detail`, `info` fail with
//! `notFound` instead.

use std::path::Path;
use std::time::Instant;

use whosmailing_model::Model;
use whosmailing_model::demo::DEMO_MAILBOX;
use whosmailing_store::{DbLock, LockError, Store, StoreError};

use crate::error::CliError;

/// `src` of the single demo mailbox (spec §6).
const DEMO_SRC: u16 = 0;
/// UIDVALIDITY recorded for the demo mailbox.
const DEMO_UIDVALIDITY: u32 = 1;

/// A model loaded from a database.
pub struct Loaded {
    /// The model.
    pub model: Model,
    /// `PRAGMA user_version` of the database.
    pub schema_version: u32,
    /// Wall time of `load_model` alone, in milliseconds.
    pub load_ms: f64,
}

/// Outcome of writing a model to a new database.
pub struct Saved {
    /// Rows written.
    pub rows: u32,
    /// Transactions used.
    pub transactions: u32,
    /// Wall time of `save_model` (checkpoint included), in milliseconds.
    pub save_ms: f64,
}

/// Maps a store failure on the database at `path` to a [`CliError`] (exit 3).
///
/// Stable codes: `sqlite`, `io`, `outOfMemory` (an `Io` error of kind
/// `OutOfMemory`), `timeout`, `schemaTooNew`, `corrupt`, `invalidInput`,
/// `notFound`, and `store` for anything else (the store enum is
/// `#[non_exhaustive]`). The message of a timeout or an out-of-memory failure
/// is prefixed with the database path, because the store's own text names no
/// file (N4); every other message is the store's text unchanged.
///
/// There is deliberately no `From<StoreError>`: every call site names the file.
pub(crate) fn store_error(e: &StoreError, path: &Path) -> CliError {
    let code = match e {
        StoreError::Sqlite(_) => "sqlite",
        StoreError::Io(io) if io.kind() == std::io::ErrorKind::OutOfMemory => "outOfMemory",
        StoreError::Io(_) => "io",
        StoreError::Timeout { .. } => "timeout",
        StoreError::SchemaTooNew { .. } => "schemaTooNew",
        StoreError::Corrupt(_) => "corrupt",
        StoreError::InvalidInput(_) => "invalidInput",
        StoreError::NotFound(_) => "notFound",
        _ => "store",
    };
    let message = if matches!(code, "timeout" | "outOfMemory") {
        format!("{}: {e}", path.display())
    } else {
        e.to_string()
    };
    CliError::store(code, message)
}

/// Adapter for `map_err`: `.map_err(on_store(path))?`.
fn on_store(path: &Path) -> impl Fn(StoreError) -> CliError + '_ {
    move |e| store_error(&e, path)
}

/// Size in bytes of the database file and of its `-wal` file (0 when absent).
pub fn file_sizes(path: &Path) -> (u64, u64) {
    let main = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let wal = std::fs::metadata(with_suffix(path, "-wal"))
        .map(|m| m.len())
        .unwrap_or(0);
    (main, wal)
}

fn with_suffix(path: &Path, suffix: &str) -> std::path::PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(suffix);
    p.into()
}

/// Loads the model of an existing database, opened read-only
/// (`Store::open_read_only`): used by `query`, `detail`, `info` and `__bench-load`.
///
/// # Errors
/// [`CliError::Store`] when the file does not exist or the store fails.
pub fn load(path: &Path) -> Result<Loaded, CliError> {
    ensure_exists(path)?;
    // Read-only: no migration, no WAL switch, the file is never modified.
    let store = Store::open_read_only(path).map_err(on_store(path))?;
    let t = Instant::now();
    let model = store.load_model().map_err(on_store(path))?;
    let load_ms = crate::output::ms(t.elapsed());
    Ok(Loaded {
        model,
        schema_version: store.schema_version(),
        load_ms,
    })
}

/// Bytes downloaded from Gmail by `account_id` on UTC day `day` (`imap_usage`), read from an existing database
/// opened read-only: no lock, no migration, no write (`scan status`).
///
/// # Errors
/// [`CliError::Store`] when the file does not exist or the store fails.
pub fn imap_bytes(path: &Path, account_id: u32, day: u32) -> Result<u64, CliError> {
    ensure_exists(path)?;
    let store = Store::open_read_only(path).map_err(on_store(path))?;
    store.imap_bytes(account_id, day).map_err(on_store(path))
}

/// Creates a database at `path` and saves the demo `model` into it (account
/// `account`, mailbox [`DEMO_MAILBOX`] = `src` 0, `meta.demo_seed`).
///
/// An existing non-empty file is refused (`exists`) unless `force`; with
/// `force` it must be a WhosMailing database and is moved to the first free
/// `<name>.bak[.N]`, no existing backup being deleted (see [`prepare_new`]).
///
/// # Errors
/// [`CliError::Store`].
pub fn create_and_save(
    path: &Path,
    model: &Model,
    account: &str,
    seed: u64,
    force: bool,
) -> Result<Saved, CliError> {
    prepare_new(path, force)?;
    let mut store = Store::open(path).map_err(on_store(path))?;
    let account_id = store.ensure_account(account).map_err(on_store(path))?;
    let src = store
        .ensure_mailbox(account_id, DEMO_MAILBOX, DEMO_UIDVALIDITY)
        .map_err(on_store(path))?;
    if src != DEMO_SRC {
        return Err(CliError::store(
            "corrupt",
            format!("demo mailbox got id {src}, expected {DEMO_SRC} on a fresh database"),
        ));
    }
    store
        .set_meta("demo_seed", &seed.to_string())
        .map_err(on_store(path))?;
    let t = Instant::now();
    let stats = store.save_model(model).map_err(on_store(path))?;
    let save_ms = crate::output::ms(t.elapsed());
    Ok(Saved {
        rows: stats.rows,
        transactions: stats.transactions,
        save_ms,
    })
}

/// Fails with `notFound` unless `path` is an existing file.
fn ensure_exists(path: &Path) -> Result<(), CliError> {
    if path.is_file() {
        Ok(())
    } else {
        Err(CliError::store(
            "notFound",
            format!("database not found: {}", path.display()),
        ))
    }
}

/// What the destination of a new database holds.
enum Existing {
    /// Nothing, or an empty regular file: nothing to protect.
    Nothing,
    /// A non-empty regular file (validated when `--force` is given).
    NonEmpty,
}

/// First 16 bytes of every SQLite 3 database.
const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";
/// Byte offset of the big-endian `application_id` in the database header.
const APPLICATION_ID_OFFSET: usize = 68;
/// `PRAGMA application_id` of a WhosMailing database (`"MSCN"`).
const WHOSMAILING_APPLICATION_ID: u32 = 0x4D53_434E;
/// Name suffixes of SQLite side files; `--force` never targets them.
const SIDE_FILE_SUFFIXES: [&str; 3] = ["-wal", "-shm", "-journal"];

fn refused(path: &Path, why: &str) -> CliError {
    CliError::store(
        "forceRefused",
        format!("refusing --force on {}: {why}", path.display()),
    )
}

/// `true` when `meta` is a link or another kind of reparse point.
fn is_link(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

/// Why a file is not a WhosMailing database (`None` when it is one).
fn not_whosmailing_reason(path: &Path) -> Option<&'static str> {
    use std::io::Read as _;
    let mut head = [0u8; APPLICATION_ID_OFFSET + 4];
    let read = std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok();
    if !read || &head[..16] != SQLITE_MAGIC {
        return Some("it is not a SQLite database");
    }
    let id = u32::from_be_bytes([head[68], head[69], head[70], head[71]]);
    if id != WHOSMAILING_APPLICATION_ID {
        return Some("it is a SQLite database but not a WhosMailing one (application_id differs)");
    }
    None
}

/// Checks that `path` (an existing non-empty regular file) is a WhosMailing
/// database: SQLite magic and `application_id` `MSCN`.
fn ensure_whosmailing_file(path: &Path) -> Result<(), CliError> {
    match not_whosmailing_reason(path) {
        Some(why) => Err(refused(path, why)),
        None => Ok(()),
    }
}

/// Validates the destination of a new database without touching anything.
///
/// - A directory is refused (`io`).
/// - A missing or empty file is accepted.
/// - A non-empty file is refused (`exists`) unless `force`.
/// - With `force` the path must not end in `-wal`, `-shm` or `-journal`, must
///   not be a symlink (or other reparse point), and the existing file must be
///   a WhosMailing database (SQLite magic and `application_id` `MSCN`); otherwise
///   `forceRefused`.
///
/// # Errors
/// [`CliError::Store`] (`exists`, `forceRefused`, `io`).
pub fn check_new(path: &Path, force: bool) -> Result<(), CliError> {
    check_new_inner(path, force).map(drop)
}

fn check_new_inner(path: &Path, force: bool) -> Result<Existing, CliError> {
    if force {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if SIDE_FILE_SUFFIXES.iter().any(|s| name.ends_with(s)) {
            return Err(refused(
                path,
                "the name ends in -wal, -shm or -journal (a SQLite side file)",
            ));
        }
    }
    // `--force` looks at the link itself; without it the target is inspected.
    let inspected = if force {
        std::fs::symlink_metadata(path)
    } else {
        std::fs::metadata(path)
    };
    let meta = match inspected {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Existing::Nothing),
        Err(e) => {
            return Err(CliError::store(
                "io",
                format!("cannot inspect {}: {e}", path.display()),
            ));
        }
    };
    if meta.is_dir() {
        return Err(CliError::store(
            "io",
            format!("{} is a directory", path.display()),
        ));
    }
    if force && is_link(&meta) {
        return Err(refused(path, "it is a symbolic link"));
    }
    if meta.len() == 0 {
        return Ok(Existing::Nothing);
    }
    if !force {
        return Err(CliError::store(
            "exists",
            format!(
                "refusing to overwrite the non-empty database {} (use --force)",
                path.display()
            ),
        ));
    }
    if !meta.is_file() {
        return Err(refused(path, "it is not a regular file"));
    }
    ensure_whosmailing_file(path)?;
    Ok(Existing::NonEmpty)
}

/// Takes the exclusive advisory lock `<db>.lock` of the database at `path`, without waiting (the code lives in
/// `whosmailing_store::DbLock`, shared with the scan engine: spec 04 section 7, decision A5). `demo generate` holds it
/// for the whole replace-and-write sequence.
///
/// # Errors
/// [`CliError::Store`] with code `busy` (another run holds the lock: "another whosmailing run is replacing
/// <db>"), `io` (the lock file cannot be opened or locked, or is a symbolic link / reparse point, which is never
/// followed, or is not a regular file) or `invalidInput` (a `:` in a path component on Windows).
pub fn lock_target(path: &Path) -> Result<DbLock, CliError> {
    DbLock::acquire(path).map_err(|e| match e {
        LockError::Busy => CliError::store(
            "busy",
            format!("another whosmailing run is replacing {}", path.display()),
        ),
        LockError::LinkRefused => io_err(format!(
            "refusing the lock file {}: it is a symbolic link, a reparse point or not a regular file (the lock file is never followed)",
            with_suffix(path, ".lock").display()
        )),
        LockError::InvalidPath(why) => CliError::store(
            "invalidInput",
            format!("invalid database path {}: {why}", path.display()),
        ),
        other => io_err(format!(
            "cannot take the lock {}: {other}",
            with_suffix(path, ".lock").display()
        )),
    })
}

/// Highest numbered backup name tried (`<name>.bak.100`) before giving up.
const MAX_BAK_SUFFIX: u32 = 100;

fn io_err(msg: String) -> CliError {
    CliError::store("io", msg)
}

/// `true` when something (of any kind, links included) exists at `path`.
fn exists_any(path: &Path) -> Result<bool, CliError> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io_err(format!("cannot inspect {}: {e}", path.display()))),
    }
}

/// Removes a stale side file of the old database; a missing one is fine.
/// Never used on a backup (G20).
fn remove_if_present(path: &Path) -> Result<(), CliError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_err(format!("cannot remove {}: {e}", path.display()))),
    }
}

/// `true` when `name` or one of its `-wal` / `-shm` side files exists.
fn name_taken(name: &Path) -> Result<bool, CliError> {
    Ok(exists_any(name)?
        || exists_any(&with_suffix(name, "-wal"))?
        || exists_any(&with_suffix(name, "-shm"))?)
}

/// Reserves `name` as an empty placeholder file. `false` when the name is
/// taken (it, or a side file of it, exists, or another process created it
/// first: `AlreadyExists`).
fn reserve(name: &Path) -> Result<bool, CliError> {
    if name_taken(name)? {
        return Ok(false);
    }
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(name)
    {
        Ok(_placeholder) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(io_err(format!(
            "cannot reserve the backup name {}: {e}",
            name.display()
        ))),
    }
}

/// Gives back a name reserved by [`choose_bak`] when the rename did not
/// happen. Only an empty regular file is removed, i.e. the placeholder itself:
/// never a database that ended up there.
fn release_bak(bak: &Path) {
    if let Ok(meta) = std::fs::symlink_metadata(bak)
        && meta.is_file()
        && meta.len() == 0
    {
        let _ = std::fs::remove_file(bak);
    }
}

/// Picks **and reserves** the backup name of `path` (G14, G20, N1): the first
/// free name among `<name>.bak`, `<name>.bak.1` .. `<name>.bak.100`.
///
/// An existing backup is **never** replaced or deleted, whatever it is (a
/// WhosMailing database, a foreign file, a link): its name is simply taken and
/// the next one is tried. A name is free when neither it nor its `-wal` /
/// `-shm` exist (`symlink_metadata`, so a dangling link counts as taken). Two
/// cases still refuse rather than route around: a directory at `<name>.bak`
/// (`io`) and a write-protected foreign file there (`forceRefused`): the user
/// protected it on purpose. When all 101 names are taken the operation is
/// refused with `forceRefused`.
///
/// The reservation is atomic: the chosen name is created as an empty
/// placeholder with `create_new` (`O_EXCL`), so two concurrent `--force` runs
/// can never pick the same name; the loser sees `AlreadyExists` and moves on to
/// the next suffix. The caller renames the old database over the placeholder
/// (its own file) and must call [`release_bak`] when it gives up.
fn choose_bak(path: &Path) -> Result<std::path::PathBuf, CliError> {
    let plain = with_suffix(path, ".bak");
    if exists_any(&plain)? {
        let meta = std::fs::symlink_metadata(&plain)
            .map_err(|e| io_err(format!("cannot inspect {}: {e}", plain.display())))?;
        if meta.is_dir() {
            return Err(io_err(format!("{} is a directory", plain.display())));
        }
        if !is_link(&meta)
            && meta.is_file()
            && not_whosmailing_reason(&plain).is_some()
            && meta.permissions().readonly()
        {
            return Err(refused(
                &plain,
                "the existing backup name holds a write-protected file that is not a WhosMailing database",
            ));
        }
    }
    if reserve(&plain)? {
        return Ok(plain);
    }
    for n in 1..=MAX_BAK_SUFFIX {
        let cand = with_suffix(path, &format!(".bak.{n}"));
        if reserve(&cand)? {
            return Ok(cand);
        }
    }
    Err(CliError::store(
        "forceRefused",
        format!(
            "refusing --force on {}: {} and {MAX_BAK_SUFFIX} numbered backup names are all taken",
            path.display(),
            plain.display()
        ),
    ))
}

/// Makes the old database self-contained before it is renamed (G15): opens it
/// with [`Store::open_existing`] (which validates it is a WhosMailing database and
/// never creates a file) and closes it again. Closing the last connection checkpoints the WAL into the main
/// file and removes `-wal` / `-shm`. Returns `true` when a non-empty `-wal`
/// is still there afterwards (another process holds the database open): the
/// caller then renames the side files together with the main file.
///
/// `Store::open_existing` never creates the file, so a path that vanished since
/// [`check_new`] (a process that does not take the [`lock_target`] lock renamed it) is
/// refused with `notFound` instead of being replaced by an empty database, and a
/// database freshly written by another run is never adopted by mistake.
fn checkpoint_old(path: &Path) -> Result<bool, CliError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => {
            return Err(refused(
                path,
                "it is no longer a regular file (another process changed it)",
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(CliError::store(
                "notFound",
                format!(
                    "database not found: {} (it was moved or deleted by another process)",
                    path.display()
                ),
            ));
        }
        Err(e) => return Err(io_err(format!("cannot inspect {}: {e}", path.display()))),
    }
    drop(Store::open_existing(path).map_err(on_store(path))?);
    let wal = with_suffix(path, "-wal");
    Ok(std::fs::metadata(&wal)
        .map(|m| m.len() > 0)
        .unwrap_or(false))
}

/// Prepares the destination of a new database ([`check_new`] rules).
///
/// With `force` and an existing WhosMailing database:
/// 1. the backup name is chosen and reserved atomically ([`choose_bak`]): the
///    first free of `<name>.bak`, `<name>.bak.1` ... `.bak.100` (G14, G20);
///    an existing backup of any kind is never replaced, a directory or a
///    write-protected foreign file at `<name>.bak` refuses;
/// 2. the old database is opened and closed with [`Store::open_existing`], which
///    checkpoints its WAL so the main file holds every committed row (G15);
/// 3. if a non-empty `-wal` is still present (database held open elsewhere),
///    the old `-wal` / `-shm` are renamed to `<bak>-wal` / `<bak>-shm` along
///    with the main file, so SQLite recovers them; otherwise stale side files
///    are removed after the rename.
///
/// # Errors
/// [`CliError::Store`] (`exists`, `forceRefused`, `io`, or the store error of
/// opening the old database); nothing is renamed on error and the reserved
/// backup name is released.
pub fn prepare_new(path: &Path, force: bool) -> Result<(), CliError> {
    if !matches!(check_new_inner(path, force)?, Existing::NonEmpty) {
        return Ok(());
    }
    // Only reached with `force` and a validated WhosMailing database.
    let bak = choose_bak(path)?;
    let keep_wal = match checkpoint_old(path) {
        Ok(keep) => keep,
        Err(e) => {
            release_bak(&bak);
            return Err(e);
        }
    };
    // Renames over our own placeholder (N1).
    if let Err(e) = std::fs::rename(path, &bak) {
        release_bak(&bak);
        return Err(io_err(format!(
            "cannot rename {} to {}: {e}",
            path.display(),
            bak.display()
        )));
    }
    for suffix in ["-wal", "-shm"] {
        let from = with_suffix(path, suffix);
        if !exists_any(&from)? {
            continue;
        }
        if keep_wal {
            let to = with_suffix(&bak, suffix);
            if let Err(e) = std::fs::rename(&from, &to) {
                // Put the main file back (and any side file already moved).
                let _ = std::fs::rename(&bak, path);
                let other = if suffix == "-shm" { "-wal" } else { "" };
                if !other.is_empty() {
                    let _ = std::fs::rename(with_suffix(&bak, other), with_suffix(path, other));
                }
                return Err(io_err(format!(
                    "cannot rename {} to {}: {e}",
                    from.display(),
                    to.display()
                )));
            }
        } else {
            remove_if_present(&from)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// N4: an out-of-memory I/O error has its own stable code (exit 3) and the
    /// message names the database. `StoreError::Timeout` is mapped by an
    /// explicit `{ .. }` arm of the same function and is not constructed here,
    /// so the test compiles whatever fields the variant gains.
    #[test]
    fn out_of_memory_has_its_own_code_and_names_the_database() {
        let path = Path::new("some dir/mail.db");
        let oom = StoreError::Io(std::io::Error::from(std::io::ErrorKind::OutOfMemory));
        let e = store_error(&oom, path);
        assert_eq!(e.code(), "outOfMemory");
        assert_eq!(e.exit_code(), 3);
        assert!(e.message().contains("some dir/mail.db"), "{}", e.message());

        let other = StoreError::Io(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        let e = store_error(&other, path);
        assert_eq!(e.code(), "io");
        assert!(!e.message().contains("mail.db"), "message unchanged");
    }
}
