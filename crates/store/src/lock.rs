//! `DbLock`: the advisory lock `<db>.lock` that makes one process the only writer of a database (spec
//! `docs/specs/04-scan.md` section 7, decision A5, invariant I13).
//!
//! The code moved here from `crates/cli/src/db.rs` with the same semantics: the sidecar file `<db>.lock` is opened
//! without ever following a link at its final component, the lock is taken with [`std::fs::File::try_lock`], and a
//! held lock is never waited for. The operating system releases the lock when the value is dropped **and** when the
//! process dies, so a crashed run never blocks the next one. The sidecar is never deleted and is not part of the
//! database: it is an expected side file, like `-wal` and `-shm`.

use std::path::{Path, PathBuf};

use crate::harden;

/// Suffix of the sidecar lock file.
const LOCK_SUFFIX: &str = ".lock";

/// Why a lock could not be taken.
///
/// Marked `#[non_exhaustive]`: match with a wildcard arm.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LockError {
    /// Another run holds the lock. The lock is never waited for.
    #[error("the database is in use by another run")]
    Busy,
    /// The lock path is a symlink or reparse point (or the opened handle is not a regular file): refused, never
    /// followed.
    #[error("the lock path is a link or not a regular file: refused")]
    LinkRefused,
    /// The database path cannot name a lock file (the text is static).
    #[error("invalid database path: {0}")]
    InvalidPath(&'static str),
    /// Any other filesystem failure.
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
}

/// An exclusive advisory lock on `<db>.lock`, released when the value is dropped (or the process dies).
#[derive(Debug)]
pub struct DbLock {
    /// The open lock file; the lock lives as long as it.
    _file: std::fs::File,
}

/// `<path><suffix>` (the suffix is appended to the whole name, never replaces an extension).
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(suffix);
    p.into()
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

/// Windows: a `:` in a path component (an NTFS alternate data stream) is refused *before* the lock file is created,
/// because `<name>:stream.lock` would create `<name>` as a side effect. Other platforms accept any name.
#[cfg(windows)]
fn reject_stream_path(path: &Path) -> Result<(), LockError> {
    for c in path.components() {
        if let std::path::Component::Normal(name) = c
            && name.to_string_lossy().contains(':')
        {
            return Err(LockError::InvalidPath(
                "a path component contains ':' (an NTFS alternate data stream)",
            ));
        }
    }
    Ok(())
}

#[cfg(not(windows))]
#[allow(clippy::unnecessary_wraps)]
fn reject_stream_path(_path: &Path) -> Result<(), LockError> {
    Ok(())
}

/// Opens (creating it if missing, never truncating it) the lock file `lock_path` without ever following a link at
/// its final component: nothing is created or opened outside the database directory through a planted `<db>.lock`
/// link.
///
/// - Unix: `O_NOFOLLOW` (a link, dangling or not, fails with `ELOOP` and creates nothing), mode 0600, and
///   `O_NONBLOCK` so that opening a FIFO or a device planted at `<db>.lock` can never hang. The flag is harmless
///   afterwards: the lock content is never read or written and it has no effect on a regular file.
/// - Windows: a link or reparse point found by `symlink_metadata` is refused before opening; the open itself uses
///   `FILE_FLAG_OPEN_REPARSE_POINT` so a link swapped in meanwhile is opened as a link, not followed.
///
/// On every platform the opened handle must then be a regular file (a FIFO, a socket or a device is refused).
fn open_lock_file(lock_path: &Path) -> Result<std::fs::File, LockError> {
    let mut open = std::fs::OpenOptions::new();
    open.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        open.mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        /// `FILE_FLAG_OPEN_REPARSE_POINT`.
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        match std::fs::symlink_metadata(lock_path) {
            Ok(meta) if is_link(&meta) => return Err(LockError::LinkRefused),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(LockError::Io(e)),
        }
        open.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = match open.open(lock_path) {
        Ok(f) => f,
        #[cfg(unix)]
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Err(LockError::LinkRefused),
        Err(e) => return Err(LockError::Io(e)),
    };
    // The handle itself must be a regular file (not a link opened as such, not a FIFO, socket or device).
    let meta = file.metadata()?;
    if is_link(&meta) || !meta.is_file() {
        return Err(LockError::LinkRefused);
    }
    Ok(file)
}

impl DbLock {
    /// Takes the exclusive lock of the database at `db_path` without waiting.
    ///
    /// Input: the database path (the sidecar is `<db>.lock`, created empty next to it; missing parent directories
    /// are created, mode 0700 on Unix, as `Store::open` does). Output: the guard; the lock is released when it is
    /// dropped or the process dies.
    ///
    /// # Errors
    /// `Busy` (held by another run), `LinkRefused` (a symlink or reparse point at `<db>.lock`, or a FIFO, socket or
    /// device there), `InvalidPath` (Windows: a `:` in a component, an NTFS alternate data stream), `Io` (the
    /// parent cannot be created, the file cannot be opened or locked).
    pub fn acquire(db_path: &Path) -> Result<DbLock, LockError> {
        reject_stream_path(db_path)?;
        let lock_path = with_suffix(db_path, LOCK_SUFFIX);
        if let Some(parent) = db_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            harden::create_private_dirs(parent)?;
        }
        let file = open_lock_file(&lock_path)?;
        match file.try_lock() {
            Ok(()) => Ok(DbLock { _file: file }),
            Err(std::fs::TryLockError::WouldBlock) => Err(LockError::Busy),
            Err(std::fs::TryLockError::Error(e)) => Err(LockError::Io(e)),
        }
    }
}
