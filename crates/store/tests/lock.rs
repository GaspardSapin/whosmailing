//! `DbLock` (spec 04 section 7, decision A5, invariant I13): the sidecar `<db>.lock`, never waited for, never
//! following a link, released on drop and when the holder process dies.
//!
//! The Unix-only tests (symlinks, FIFO, modes) are compiled out on Windows and were not run there; run them under
//! WSL Ubuntu or Linux.

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use whosmailing_store::{DbLock, LockError, Store};

/// Environment variable that turns the test binary into the lock-holding child of
/// `a_second_process_gets_busy_and_a_killed_holder_releases`.
const CHILD_ENV: &str = "WHOSMAILING_LOCK_TEST_CHILD_DB";
/// Line the child prints once it holds the lock.
/// (libtest prefixes it with the test name on the same line, so the parent looks for it with `contains`).
const CHILD_READY: &str = "WHOSMAILING_LOCK_HELD";

fn side(db: &Path, suffix: &str) -> PathBuf {
    let mut p = db.as_os_str().to_owned();
    p.push(suffix);
    p.into()
}

fn db_in(dir: &tempfile::TempDir, name: &str) -> PathBuf {
    dir.path().join(name)
}

#[test]
fn acquire_creates_the_sidecar_and_drop_releases_it() {
    let dir = tempfile::tempdir().unwrap();
    let db = db_in(&dir, "a.db");
    let lock = DbLock::acquire(&db).unwrap();
    let sidecar = side(&db, ".lock");
    assert!(sidecar.is_file());
    assert_eq!(std::fs::metadata(&sidecar).unwrap().len(), 0, "left empty");
    assert!(!db.exists(), "the lock never creates the database");
    drop(lock);
    assert!(sidecar.is_file(), "the sidecar is never deleted");
    drop(DbLock::acquire(&db).unwrap());
}

#[test]
fn a_held_lock_is_busy_and_is_never_waited_for() {
    let dir = tempfile::tempdir().unwrap();
    let db = db_in(&dir, "busy.db");
    let held = DbLock::acquire(&db).unwrap();
    let started = std::time::Instant::now();
    assert!(matches!(DbLock::acquire(&db), Err(LockError::Busy)));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "must fail fast"
    );
    drop(held);
    DbLock::acquire(&db).unwrap();
}

#[test]
fn the_lock_is_per_database() {
    let dir = tempfile::tempdir().unwrap();
    let _a = DbLock::acquire(&db_in(&dir, "a.db")).unwrap();
    let _b = DbLock::acquire(&db_in(&dir, "b.db")).unwrap();
}

#[test]
fn a_database_named_like_a_sidecar_has_its_own_independent_lock() {
    let dir = tempfile::tempdir().unwrap();
    let db = db_in(&dir, "x.db");
    let _held = DbLock::acquire(&db).unwrap();
    // `x.db.lock` is the sidecar of `x.db`; as a database name its own sidecar is `x.db.lock.lock`: independent.
    let other = side(&db, ".lock");
    let _second = DbLock::acquire(&other).unwrap();
    assert!(matches!(DbLock::acquire(&db), Err(LockError::Busy)));
}

#[test]
fn missing_parent_directories_are_created() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("one").join("two").join("c.db");
    let _lock = DbLock::acquire(&db).unwrap();
    assert!(side(&db, ".lock").is_file());
}

#[test]
fn an_existing_lock_file_keeps_its_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let db = db_in(&dir, "k.db");
    std::fs::write(side(&db, ".lock"), b"keep me").unwrap();
    let lock = DbLock::acquire(&db).unwrap();
    // Windows locks are mandatory: the content is readable only once the lock is released.
    drop(lock);
    assert_eq!(std::fs::read(side(&db, ".lock")).unwrap(), b"keep me");
}

#[test]
fn a_directory_at_the_lock_path_is_an_io_error_and_stays_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let db = db_in(&dir, "d.db");
    let sidecar = side(&db, ".lock");
    std::fs::create_dir(&sidecar).unwrap();
    let err = DbLock::acquire(&db).unwrap_err();
    assert!(
        matches!(err, LockError::Io(_) | LockError::LinkRefused),
        "{err:?}"
    );
    assert!(sidecar.is_dir());
    assert_eq!(std::fs::read_dir(&sidecar).unwrap().count(), 0);
}

#[test]
fn the_lock_does_not_block_a_store_on_the_same_database() {
    let dir = tempfile::tempdir().unwrap();
    let db = db_in(&dir, "s.db");
    let _lock = DbLock::acquire(&db).unwrap();
    let mut store = Store::open(&db).unwrap();
    store.ensure_account("a@gmail.com").unwrap();
}

#[cfg(windows)]
#[test]
fn a_colon_in_a_component_is_refused_before_anything_is_created() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("name:stream.db");
    let err = DbLock::acquire(&db).unwrap_err();
    assert!(matches!(err, LockError::InvalidPath(_)), "{err:?}");
    assert!(!dir.path().join("name").exists(), "no side effect");
}

/// Child half of the cross-process test: holds the lock, tells the parent, then waits to be killed.
#[test]
fn child_holds_the_lock_until_killed() {
    let Some(db) = std::env::var_os(CHILD_ENV) else {
        return; // not the child: nothing to do
    };
    let _lock = DbLock::acquire(Path::new(&db)).unwrap();
    println!("{CHILD_READY}");
    std::io::stdout().flush().unwrap();
    std::thread::sleep(std::time::Duration::from_secs(120));
}

#[test]
fn a_second_process_gets_busy_and_a_killed_holder_releases() {
    let dir = tempfile::tempdir().unwrap();
    let db = db_in(&dir, "proc.db");
    let exe = std::env::current_exe().unwrap();
    let mut child = Command::new(exe)
        .args([
            "--exact",
            "child_holds_the_lock_until_killed",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_ENV, &db)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let ready = loop {
        match lines.next() {
            Some(Ok(l)) if l.contains(CHILD_READY) => break true,
            Some(Ok(_)) => {}
            _ => break false,
        }
    };
    let busy = matches!(DbLock::acquire(&db), Err(LockError::Busy));
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(ready, "the child must report that it holds the lock");
    assert!(busy, "a lock held by another process is Busy");
    // The operating system released the lock when the holder died.
    DbLock::acquire(&db).unwrap();
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    #[test]
    fn a_symlink_at_the_lock_path_is_refused_and_its_target_is_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let db = db_in(&dir, "l.db");
        let target = dir.path().join("target.txt");
        std::fs::write(&target, b"precious").unwrap();
        symlink(&target, side(&db, ".lock")).unwrap();
        assert!(matches!(DbLock::acquire(&db), Err(LockError::LinkRefused)));
        assert_eq!(std::fs::read(&target).unwrap(), b"precious");
    }

    #[test]
    fn a_dangling_symlink_never_creates_its_target() {
        let dir = tempfile::tempdir().unwrap();
        let db = db_in(&dir, "m.db");
        let target = dir.path().join("never-created");
        symlink(&target, side(&db, ".lock")).unwrap();
        assert!(matches!(DbLock::acquire(&db), Err(LockError::LinkRefused)));
        assert!(!target.exists());
    }

    #[test]
    fn a_fifo_at_the_lock_path_is_refused_promptly() {
        let dir = tempfile::tempdir().unwrap();
        let db = db_in(&dir, "f.db");
        let fifo = side(&db, ".lock");
        let status = Command::new("mkfifo").arg(&fifo).status().unwrap();
        assert!(status.success());
        let started = std::time::Instant::now();
        assert!(matches!(DbLock::acquire(&db), Err(LockError::LinkRefused)));
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn modes_are_private() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("sub").join("p.db");
        let _lock = DbLock::acquire(&db).unwrap();
        let file = std::fs::metadata(side(&db, ".lock")).unwrap();
        assert_eq!(file.permissions().mode() & 0o777, 0o600);
        let parent = std::fs::metadata(dir.path().join("sub")).unwrap();
        assert_eq!(parent.permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn a_read_only_lock_file_is_an_io_error() {
        let dir = tempfile::tempdir().unwrap();
        let db = db_in(&dir, "r.db");
        let sidecar = side(&db, ".lock");
        std::fs::write(&sidecar, b"x").unwrap();
        std::fs::set_permissions(&sidecar, std::fs::Permissions::from_mode(0o400)).unwrap();
        let writable = std::fs::OpenOptions::new()
            .write(true)
            .open(&sidecar)
            .is_ok();
        if !writable {
            assert!(matches!(DbLock::acquire(&db), Err(LockError::Io(_))));
        }
        std::fs::set_permissions(&sidecar, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
}
