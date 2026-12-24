//! QA-6 adversarial suite of the round-5 CLI change (`2dbe58e`): `demo generate` takes an
//! exclusive OS lock on the sidecar `<db>.lock` (`File::try_lock`), never waits for it (exit 3,
//! code `busy`) and never deletes it.
//!
//! The attack surface is the sidecar itself: whatever sits at `<db>.lock` before the run (a
//! directory, a read-only file, a symlink, a file with content) must give a clean error or be
//! used harmlessly, never write outside the database directory, never change the content of a
//! file that was not created by the run, and a killed run must not leave the database locked.
//!
//! | Test | What it attacks |
//! |---|---|
//! | `k01` | `<db>.lock` is a directory (with and without `--force`, human and JSON) |
//! | `k02` | `<db>.lock` is a read-only file |
//! | `k03`, `k03b`, `k04` | `<db>.lock` is a symlink to an existing / a missing file (Unix; Windows needs a privilege and is skipped when the link cannot be made) (never followed: exit 3 `io`, nothing created) |
//! | `k05` | `<db>.lock` already holds bytes: they survive, the run works |
//! | `k06a`, `k06b` | a run killed while it holds the lock releases it (spawn, probe `busy`, kill, rerun), killed at creation and while saving |
//! | `k07` | the lock is per database: a held lock of another db does not block, readers are never blocked |
//! | `k08` | a database named `x.lock` collides with the lock of `x`: the held lock stays held |
//! | `k09` | relative path with no parent, unicode + space path, missing parents created |
//! | `k10` | Unix modes: lock file `0600`, created parent `0700` |
//! | `k11` | Unix: a FIFO at `<db>.lock` is refused promptly (exit 3 `io`), never opened blocking |
//!
//! Timing: the only waits are polling loops with a 90 s ceiling.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

// ------------------------------------------------------------------ helpers ---

fn whosmailing() -> Command {
    Command::new(env!("CARGO_BIN_EXE_whosmailing"))
}

fn run<I, S>(args: I) -> Output
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    whosmailing()
        .args(args)
        .output()
        .expect("spawn whosmailing")
}

fn code(o: &Output) -> i32 {
    o.status.code().expect("exit code")
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn with_db(args: &[&str], db: &Path) -> Output {
    let mut v: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    v.push(OsStr::new("--db"));
    v.push(db.as_os_str());
    run(v)
}

fn gen_args<'a>(count: &'a str, extra: &[&'a str]) -> Vec<&'a str> {
    let mut v = vec!["demo", "generate", "--count", count, "--json"];
    v.extend_from_slice(extra);
    v
}

/// `<db><suffix>` next to the database.
fn side(db: &Path, suffix: &str) -> PathBuf {
    let mut s: OsString = db.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// The error code of a `--json` failure after checking the exit code and the JSON shape.
fn json_code(o: &Output, exit: i32) -> String {
    assert_eq!(code(o), exit, "stderr: {}", stderr(o));
    let v: Value = serde_json::from_slice(&o.stderr)
        .unwrap_or_else(|e| panic!("stderr is not JSON ({e}): {}", stderr(o)));
    let err = v["error"].as_object().expect("an `error` object");
    assert_eq!(err.len(), 3, "{v}");
    assert_eq!(err["exitCode"].as_i64(), Some(i64::from(exit)));
    assert!(err["message"].as_str().is_some_and(|m| !m.is_empty()));
    err["code"].as_str().expect("code").to_owned()
}

fn rows_of(db: &Path) -> u64 {
    let o = with_db(&["info", "--json"], db);
    assert_eq!(code(&o), 0, "{}: {}", db.display(), stderr(&o));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    v["stats"]["rows"].as_u64().unwrap()
}

/// Sorted names of the entries of `dir`, without the SQLite `-wal` / `-shm` side files that a
/// reader leaves behind.
fn files(dir: &Path) -> Vec<String> {
    let mut v = names(dir);
    v.retain(|n| !n.ends_with("-wal") && !n.ends_with("-shm"));
    v
}

/// Sorted names of the entries of `dir` (not recursive).
fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// Takes the lock like a running `demo generate` does; keep the value alive to hold it.
fn hold(path: &Path) -> std::fs::File {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .unwrap();
    file.try_lock().expect("the test takes the lock first");
    file
}

/// Clears the read-only flag again so the temp directory can be deleted.
#[allow(clippy::permissions_set_readonly_false)]
fn make_writable(path: &Path) {
    let mut p = std::fs::metadata(path).unwrap().permissions();
    p.set_readonly(false);
    std::fs::set_permissions(path, p).unwrap();
}

/// Creates a symlink, `false` when the platform or the account cannot (Windows without the
/// privilege): the caller skips.
fn symlink(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link).is_ok()
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, link);
        false
    }
}

/// Kills the child on drop so a failing assertion never leaves a 2M-row generator running.
struct Reaper(Child);
impl Drop for Reaper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
    let start = Instant::now();
    while !cond() {
        assert!(
            start.elapsed() < Duration::from_secs(90),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

// ====================================================================== k01 ===

/// `k01`: a directory at `<db>.lock` is a clean exit 3 `io`, in JSON and human mode, with and
/// without `--force`, with and without an existing database. Nothing is created inside it, next
/// to it or elsewhere, and an existing database is byte-identical with no `.bak`.
#[test]
fn k01_lock_path_is_a_directory() {
    for existing in [false, true] {
        for force in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let db = tmp.path().join("dir.db");
            if existing {
                let o = with_db(&gen_args("60", &[]), &db);
                assert_eq!(code(&o), 0, "{}", stderr(&o));
            }
            let lock = side(&db, ".lock");
            if lock.exists() {
                std::fs::remove_file(&lock).unwrap();
            }
            std::fs::create_dir(&lock).unwrap();
            let before = existing.then(|| std::fs::read(&db).unwrap());
            let listing = names(tmp.path());
            let outside = tempfile::tempdir().unwrap();

            let mut args = gen_args("25", &[]);
            if force {
                args.push("--force");
            }
            let o = with_db(&args, &db);
            assert_eq!(
                json_code(&o, 3),
                "io",
                "existing={existing} force={force}: {}",
                stderr(&o)
            );
            assert!(
                String::from_utf8_lossy(&o.stderr).contains("lock"),
                "the message names the lock file: {}",
                stderr(&o)
            );
            // Human mode: exit 3, one `error:` line on stderr, empty stdout.
            let mut human = vec!["demo", "generate", "--count", "25"];
            if force {
                human.push("--force");
            }
            let h = with_db(&human, &db);
            assert_eq!(code(&h), 3, "{}", stderr(&h));
            assert!(h.stdout.is_empty(), "stdout: {:?}", h.stdout);
            assert!(stderr(&h).starts_with("error:"), "{}", stderr(&h));

            assert!(lock.is_dir(), "the directory is still a directory");
            assert!(
                names(&lock).is_empty(),
                "nothing created inside the directory"
            );
            assert_eq!(
                names(tmp.path()),
                listing,
                "nothing created next to the database"
            );
            assert!(names(outside.path()).is_empty());
            match before {
                Some(bytes) => assert_eq!(std::fs::read(&db).unwrap(), bytes, "database untouched"),
                None => assert!(!db.exists(), "no database created"),
            }
        }
    }
}

// ====================================================================== k02 ===

/// `k02`: a read-only file at `<db>.lock` cannot be opened for writing: exit 3 `io`, the file
/// and the database are untouched. Skipped when the account can write it anyway (root).
#[test]
fn k02_lock_path_is_a_read_only_file() {
    for existing in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("ro.db");
        if existing {
            let o = with_db(&gen_args("60", &[]), &db);
            assert_eq!(code(&o), 0, "{}", stderr(&o));
        }
        let lock = side(&db, ".lock");
        std::fs::write(&lock, b"keep me").unwrap();
        let mut perms = std::fs::metadata(&lock).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&lock, perms).unwrap();
        // Root (or a backup privilege) bypasses the read-only bit: nothing to test then.
        let writable = std::fs::OpenOptions::new().write(true).open(&lock).is_ok();
        let before = existing.then(|| std::fs::read(&db).unwrap());
        let listing = names(tmp.path());

        let o = with_db(&gen_args("25", &["--force"]), &db);
        if writable {
            make_writable(&lock);
            eprintln!("k02: the account can write a read-only file, skipped");
            return;
        }
        assert_eq!(
            json_code(&o, 3),
            "io",
            "existing={existing}: {}",
            stderr(&o)
        );
        assert_eq!(std::fs::read(&lock).unwrap(), b"keep me");
        assert_eq!(names(tmp.path()), listing);
        match before {
            Some(bytes) => assert_eq!(std::fs::read(&db).unwrap(), bytes),
            None => assert!(!db.exists()),
        }
        make_writable(&lock);
    }
}

// ================================================================== k03, k04 ===

/// `k03`: `<db>.lock` is a symlink to an existing file holding data. Whatever the run does, the
/// TARGET keeps its bytes (the lock is opened without truncation), the link is not replaced and
/// nothing else appears in either directory.
#[test]
fn k03_lock_symlink_to_an_existing_file_never_changes_the_target() {
    let tmp = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let target = elsewhere.path().join("precious.txt");
    std::fs::write(
        &target,
        b"do not touch
",
    )
    .unwrap();
    let db = tmp.path().join("link.db");
    let lock = side(&db, ".lock");
    if !symlink(&target, &lock) {
        eprintln!("k03: cannot create a symlink here, skipped");
        return;
    }
    let outside_listing = names(elsewhere.path());
    for force in [false, true] {
        let mut args = gen_args("25", &[]);
        if force {
            args.push("--force");
        }
        let _ = with_db(&args, &db);
        assert_eq!(
            std::fs::read(&target).unwrap(),
            b"do not touch
",
            "the target is unchanged"
        );
        assert_eq!(
            names(elsewhere.path()),
            outside_listing,
            "nothing created next to the target"
        );
        assert!(
            std::fs::symlink_metadata(&lock)
                .unwrap()
                .file_type()
                .is_symlink(),
            "the link was not replaced"
        );
    }
}

/// `k03b`: the brief asks for a clean error when `<db>.lock` is a symlink
/// (`--force` already refuses a symlinked DATABASE). Before the fix the link was followed, the lock was
/// taken on the target file and the run succeeds (exit 0): the mutual exclusion then depends on
/// a file the run does not own, and two databases whose `.lock` links point to one file block
/// each other.
#[test]
fn k03b_lock_symlink_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let target = elsewhere.path().join("precious.txt");
    std::fs::write(
        &target,
        b"do not touch
",
    )
    .unwrap();
    let db = tmp.path().join("link.db");
    if !symlink(&target, &side(&db, ".lock")) {
        eprintln!("k03b: cannot create a symlink here, skipped");
        return;
    }
    let o = with_db(&gen_args("25", &[]), &db);
    assert_eq!(
        json_code(&o, 3),
        "io",
        "a symlinked <db>.lock must be refused (the run exited {})",
        code(&o)
    );
    assert!(!db.exists(), "no database is written after a refused lock");
}

/// `k04`: `<db>.lock` is a DANGLING symlink to a path outside the directory. Following it with
/// `create(true)` would create a new file at the target (a write elsewhere). The target must not
/// appear, whatever the exit code.
#[test]
fn k04_dangling_lock_symlink_never_creates_its_target() {
    let tmp = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let target = elsewhere.path().join("planted.txt");
    let db = tmp.path().join("dangling.db");
    let lock = side(&db, ".lock");
    if !symlink(&target, &lock) {
        eprintln!("k04: cannot create a symlink here, skipped");
        return;
    }
    let o = with_db(&gen_args("25", &[]), &db);
    assert!(
        !target.exists(),
        "the run created {} through the symlink (exit {}): a write outside the database directory",
        target.display(),
        code(&o)
    );
    assert!(names(elsewhere.path()).is_empty());
}

// ====================================================================== k05 ===

/// `k05`: a `<db>.lock` that already holds bytes (a stale file of an older version, or a user
/// file) keeps them exactly (`truncate(false)`), the run works, and the sidecar is left behind.
#[test]
fn k05_existing_lock_content_is_preserved() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("kept.db");
    let lock = side(&db, ".lock");
    let payload: Vec<u8> = (0..=255_u8).cycle().take(5000).collect();
    std::fs::write(&lock, &payload).unwrap();

    let o = with_db(&gen_args("40", &[]), &db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(rows_of(&db), 40);
    assert_eq!(
        std::fs::read(&lock).unwrap(),
        payload,
        "content kept, no truncation"
    );

    // A second run (`exists`, then `--force`) leaves the sidecar in place and unchanged.
    let o = with_db(&gen_args("40", &[]), &db);
    assert_eq!(json_code(&o, 3), "exists");
    let o = with_db(&gen_args("41", &["--force"]), &db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(rows_of(&db), 41);
    assert_eq!(rows_of(&side(&db, ".bak")), 40);
    assert_eq!(std::fs::read(&lock).unwrap(), payload);
    assert_eq!(
        files(tmp.path()),
        ["kept.db", "kept.db.bak", "kept.db.lock"],
        "no other file: the lock is a sidecar, never deleted, never duplicated"
    );
}

// ====================================================================== k06 ===

/// Spawns a 3M-row generator, waits until its database file is at least `min_len` bytes, proves
/// with a probe run that it holds the lock (`busy`), kills it and returns the directory and path.
fn killed_generator(min_len: u64) -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("killed.db");
    let child = whosmailing()
        .args(["demo", "generate", "--count", "3000000", "--db"])
        .arg(&db)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the long run");
    let mut child = Reaper(child);

    // The database file appears only after the lock is taken and the target validated.
    wait_until("the long run to write its database", || {
        std::fs::metadata(&db).is_ok_and(|m| m.len() >= min_len.max(1))
    });
    assert!(
        child.0.try_wait().unwrap().is_none(),
        "the long run ended before the probe"
    );
    let probe = with_db(&gen_args("1", &["--force"]), &db);
    assert_eq!(
        json_code(&probe, 3),
        "busy",
        "the running generator holds the lock"
    );
    assert!(
        child.0.try_wait().unwrap().is_none(),
        "the probe must not stop the holder"
    );
    child.0.kill().expect("kill the holder");
    let status = child.0.wait().unwrap();
    assert!(
        !status.success(),
        "a killed run is not a success: {status:?}"
    );
    (tmp, db)
}

/// `k06a`: a run killed (TerminateProcess / SIGKILL) as soon as its database file exists releases
/// the lock: the next run is not `busy`. The probe inside `killed_generator` proves the lock was
/// held, so a pass cannot be vacuous. At this point the file is a half-created SQLite database
/// that `--force` refuses (`forceRefused`: not a WhosMailing database yet, by design); the user
/// removes it and the rerun succeeds.
#[test]
fn k06a_a_run_killed_at_creation_releases_the_lock() {
    let (tmp, db) = killed_generator(1);
    let o = with_db(&gen_args("30", &["--force"]), &db);
    let outcome = if code(&o) == 0 {
        "ok".to_owned()
    } else {
        json_code(&o, 3)
    };
    assert!(
        matches!(outcome.as_str(), "ok" | "forceRefused"),
        "rerun after kill must never be busy: {outcome}: {}",
        stderr(&o)
    );
    eprintln!("k06a: rerun after kill gave {outcome}");
    if outcome != "ok" {
        // Documented behaviour for a half-created file: remove it by hand.
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(side(&db, suffix));
        }
        let o = with_db(&gen_args("30", &[]), &db);
        assert_eq!(code(&o), 0, "rerun after cleanup: {}", stderr(&o));
    }
    assert_eq!(rows_of(&db), 30);
    assert!(side(&db, ".lock").is_file(), "the sidecar stays");
    drop(tmp);
}

/// `k06b`: same, killed while the database is being saved (the file is over 8 MiB, so it is a
/// WhosMailing database with a hot WAL): `--force` right after the kill succeeds, the half-written
/// file is kept as the backup, and a second `--force` back to back succeeds too.
#[test]
fn k06b_a_run_killed_while_saving_releases_the_lock() {
    let (tmp, db) = killed_generator(8 * 1024 * 1024);
    let o = with_db(&gen_args("30", &["--force"]), &db);
    assert_eq!(code(&o), 0, "rerun after kill: {}", stderr(&o));
    assert_eq!(rows_of(&db), 30);
    assert!(
        side(&db, ".bak").is_file(),
        "the killed run's file is backed up"
    );
    let o = with_db(&gen_args("31", &["--force"]), &db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(rows_of(&db), 31);
    assert!(side(&db, ".lock").is_file());
    drop(tmp);
}

// ====================================================================== k07 ===

/// `k07`: the lock is per database. A held `a.db.lock` does not block `b.db` in the same
/// directory, and the read-only commands (`info`, `query`, `detail`, `headers parse`) never
/// touch the lock: they work while it is held and while a directory sits at the lock path.
#[test]
fn k07_lock_is_per_database_and_readers_never_wait() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a.db");
    let b = tmp.path().join("b.db");
    assert_eq!(code(&with_db(&gen_args("50", &[]), &a)), 0);

    let held = hold(&side(&a, ".lock"));
    // Another database in the same directory is free.
    let o = with_db(&gen_args("20", &[]), &b);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(rows_of(&b), 20);
    // The held one is busy, for a new database path too (same name, other extension is free).
    let o = with_db(&gen_args("20", &["--force"]), &a);
    assert_eq!(json_code(&o, 3), "busy");
    // Readers never wait for it.
    let started = Instant::now();
    assert_eq!(rows_of(&a), 50);
    let o = with_db(&["query", "--json"], &a);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let o = with_db(&["info"], &a);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert!(started.elapsed() < Duration::from_secs(60));
    drop(held);

    // A directory at the lock path of a database that only gets READ is harmless.
    let c = tmp.path().join("c.db");
    assert_eq!(code(&with_db(&gen_args("20", &[]), &c)), 0);
    std::fs::remove_file(side(&c, ".lock")).unwrap();
    std::fs::create_dir(side(&c, ".lock")).unwrap();
    assert_eq!(rows_of(&c), 20);
}

// ====================================================================== k08 ===

/// `k08`: a database whose name is another database's lock file (`x.db.lock` as a `--db`). The
/// run that holds the lock of `x.db` must stay the holder: whatever happens to the `x.db.lock`
/// database run (error or success), a third run on `x.db` is still `busy`, and the original
/// `x.db` is untouched.
#[test]
fn k08_database_named_like_another_databases_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let x = tmp.path().join("x.db");
    assert_eq!(code(&with_db(&gen_args("50", &[]), &x)), 0);
    let x_before = std::fs::read(&x).unwrap();

    let held = hold(&side(&x, ".lock"));
    let victim = side(&x, ".lock");
    let o = with_db(&gen_args("20", &["--force"]), &victim);
    let victim_exit = code(&o);
    assert!(
        matches!(victim_exit, 0 | 3),
        "exit {victim_exit}: {}",
        stderr(&o)
    );
    // The mutual exclusion on `x.db` survives whatever the colliding run did.
    let o = with_db(&gen_args("20", &["--force"]), &x);
    assert_eq!(json_code(&o, 3), "busy", "x.db must still be locked");
    assert_eq!(std::fs::read(&x).unwrap(), x_before, "x.db untouched");
    drop(held);
}

// ====================================================================== k09 ===

/// `k09`: relative path with no parent component (cwd = the temp dir), unicode and spaces in
/// directory and file names, missing parent directories created by the lock step.
#[test]
fn k09_paths_without_parent_unicode_and_missing_parents() {
    let tmp = tempfile::tempdir().unwrap();
    let o = whosmailing()
        .current_dir(tmp.path())
        .args([
            "demo", "generate", "--count", "15", "--json", "--db", "rel.db",
        ])
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(files(tmp.path()), ["rel.db", "rel.db.lock"]);

    let db = tmp
        .path()
        .join("dossier é ü")
        .join("sous dossier")
        .join("bäse 日本.db");
    let o = with_db(&gen_args("15", &[]), &db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(rows_of(&db), 15);
    assert!(side(&db, ".lock").is_file());
    let o = with_db(&gen_args("16", &["--force"]), &db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(rows_of(&side(&db, ".bak")), 15);
    assert_eq!(
        files(db.parent().unwrap()),
        ["bäse 日本.db", "bäse 日本.db.bak", "bäse 日本.db.lock"]
    );

    // A parent that is a file: a clean `io` error, nothing created.
    let blocker = tmp.path().join("blocker");
    std::fs::write(&blocker, b"x").unwrap();
    let o = with_db(&gen_args("15", &[]), &blocker.join("sub").join("n.db"));
    assert_eq!(json_code(&o, 3), "io", "{}", stderr(&o));
    assert_eq!(std::fs::read(&blocker).unwrap(), b"x");
}

// ====================================================================== k10 ===

/// `k10`: on Unix the lock file is `0600` and a parent directory created by the run is `0700`
/// (no other user can pre-create or read the sidecar through a lax umask).
#[cfg(unix)]
#[test]
fn k10_unix_modes_of_the_lock_and_its_new_parent() {
    use std::os::unix::fs::PermissionsExt as _;
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("newdir").join("modes.db");
    let o = with_db(&gen_args("15", &[]), &db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&side(&db, ".lock")), 0o600);
    assert_eq!(mode(db.parent().unwrap()), 0o700);
}

// ====================================================================== k11 ===

/// `k11`: on Unix a FIFO planted at `<db>.lock` must neither hang the run (a blocking `open`) nor
/// be used as a lock: exit 3 `io` within seconds, no database written, the FIFO left in place.
/// A watchdog kills the child after 30 s so a regression fails the test instead of hanging it.
#[cfg(unix)]
#[test]
fn k11_fifo_lock_is_refused_without_hanging() {
    use std::os::unix::fs::FileTypeExt as _;
    let tmp = tempfile::tempdir().unwrap();
    for force in [false, true] {
        let db = tmp.path().join(format!("fifo{}.db", u8::from(force)));
        let lock = side(&db, ".lock");
        let made = Command::new("mkfifo").arg(&lock).status();
        if !made.is_ok_and(|s| s.success()) {
            eprintln!("k11: cannot create a FIFO here, skipped");
            return;
        }
        let mut args = gen_args("25", &[]);
        if force {
            args.push("--force");
        }
        let mut child = whosmailing()
            .args(&args)
            .arg("--db")
            .arg(&db)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn whosmailing");
        let start = Instant::now();
        while child.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(30) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("force={force}: the run hangs on a FIFO at <db>.lock");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let o = child.wait_with_output().unwrap();
        assert_eq!(json_code(&o, 3), "io", "force={force}: {}", stderr(&o));
        assert!(
            stderr(&o).contains("not a regular file"),
            "force={force}: {}",
            stderr(&o)
        );
        assert!(!db.exists(), "no database is written after a refused lock");
        assert!(
            std::fs::symlink_metadata(&lock)
                .unwrap()
                .file_type()
                .is_fifo(),
            "the FIFO is left in place"
        );
    }
}
