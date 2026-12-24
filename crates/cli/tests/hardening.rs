//! Hardening tests of the `whosmailing` binary (security findings G2, G4, G6, G7, G9):
//! `--force` only replaces WhosMailing databases (and keeps a `.bak`), human output
//! never carries control or bidi characters, `--count` / `--demo` are capped,
//! read-only commands never modify the database, and `bench` uses a private
//! random temporary directory.
//!
//! Paths are always separate arguments (never one shell string).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use whosmailing_model::demo::DEMO_MAILBOX;
use whosmailing_model::{Flags, MessageInput, Model, PartyInput};
use whosmailing_store::Store;

fn run<I, S>(args: I) -> Output
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    Command::new(env!("CARGO_BIN_EXE_whosmailing"))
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

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn with_db(args: &[&str], db: &Path) -> Output {
    let mut v: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    v.push(OsStr::new("--db"));
    v.push(db.as_os_str());
    run(v)
}

/// Error code of a `--json` failure, exit code checked.
fn json_err(o: &Output, exit: i32) -> String {
    assert_eq!(code(o), exit, "stderr: {}", stderr(o));
    let v: Value = serde_json::from_slice(&o.stderr)
        .unwrap_or_else(|e| panic!("stderr is not JSON ({e}): {}", stderr(o)));
    assert_eq!(v["error"]["exitCode"].as_i64(), Some(i64::from(exit)));
    v["error"]["code"].as_str().unwrap().to_owned()
}

fn demo(db: &Path, count: &str) {
    let o = with_db(&["demo", "generate", "--count", count, "--json"], db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
}

fn rows_of(db: &Path) -> u64 {
    let o = with_db(&["info", "--json"], db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    v["stats"]["rows"].as_u64().unwrap()
}

fn side(path: &Path, suffix: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(suffix);
    p.into()
}

fn patch(src: &Path, dst: &Path, offset: usize, value: u32) {
    let mut bytes = std::fs::read(src).unwrap();
    bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    std::fs::write(dst, bytes).unwrap();
}

// ------------------------------------------------------------ finding 1 ---

const FORCE_ARGS: &[&str] = &["demo", "generate", "--count", "10", "--force", "--json"];

#[test]
fn force_refuses_a_file_that_is_not_a_sqlite_database() {
    let tmp = tempfile::tempdir().unwrap();
    let doc = tmp.path().join("thesis.docx");
    std::fs::write(&doc, b"my precious thesis").unwrap();
    let wal = side(&doc, "-wal");
    let shm = side(&doc, "-shm");
    std::fs::write(&wal, b"unrelated wal").unwrap();
    std::fs::write(&shm, b"unrelated shm").unwrap();

    let o = with_db(FORCE_ARGS, &doc);
    assert_eq!(json_err(&o, 3), "forceRefused");
    assert_eq!(std::fs::read(&doc).unwrap(), b"my precious thesis");
    assert_eq!(std::fs::read(&wal).unwrap(), b"unrelated wal");
    assert_eq!(std::fs::read(&shm).unwrap(), b"unrelated shm");
    assert!(!side(&doc, ".bak").exists(), "nothing renamed");
}

#[test]
fn force_refuses_a_tiny_file_and_a_file_with_the_magic_but_no_header() {
    let tmp = tempfile::tempdir().unwrap();
    let tiny = tmp.path().join("tiny.db");
    std::fs::write(&tiny, b"x").unwrap();
    assert_eq!(json_err(&with_db(FORCE_ARGS, &tiny), 3), "forceRefused");
    assert_eq!(std::fs::read(&tiny).unwrap(), b"x");

    // Magic only (16 bytes): too short to carry an application_id.
    let magic = tmp.path().join("magic.db");
    std::fs::write(&magic, b"SQLite format 3\0").unwrap();
    assert_eq!(json_err(&with_db(FORCE_ARGS, &magic), 3), "forceRefused");
    assert_eq!(std::fs::read(&magic).unwrap(), b"SQLite format 3\0");
}

#[test]
fn force_refuses_a_foreign_sqlite_database() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("mail.db");
    demo(&db, "50");
    for (name, app_id) in [("foreign.db", 0x1234_5678_u32), ("zero.db", 0)] {
        let foreign = tmp.path().join(name);
        patch(&db, &foreign, 68, app_id);
        let before = std::fs::read(&foreign).unwrap();
        let o = with_db(FORCE_ARGS, &foreign);
        assert_eq!(json_err(&o, 3), "forceRefused", "{name}");
        assert_eq!(std::fs::read(&foreign).unwrap(), before, "{name} untouched");
        assert!(!side(&foreign, ".bak").exists(), "{name}");
    }
}

#[test]
fn force_refuses_sqlite_side_file_names() {
    let tmp = tempfile::tempdir().unwrap();
    for name in [
        "live.db-wal",
        "live.db-shm",
        "live.db-journal",
        "LIVE.DB-WAL",
    ] {
        let p = tmp.path().join(name);
        std::fs::write(&p, b"live transactions").unwrap();
        let o = with_db(FORCE_ARGS, &p);
        assert_eq!(json_err(&o, 3), "forceRefused", "{name}");
        assert_eq!(std::fs::read(&p).unwrap(), b"live transactions", "{name}");
    }
    // Refused even when the file does not exist yet: nothing is created.
    let missing = tmp.path().join("missing.db-wal");
    let o = with_db(FORCE_ARGS, &missing);
    assert_eq!(json_err(&o, 3), "forceRefused");
    assert!(!missing.exists());
}

#[test]
fn force_refuses_a_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("a directory");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("keep.txt"), b"x").unwrap();
    let o = with_db(FORCE_ARGS, &dir);
    assert_eq!(json_err(&o, 3), "io");
    assert!(dir.join("keep.txt").is_file());
}

#[test]
fn force_refuses_a_symlink() {
    let tmp = tempfile::tempdir().unwrap();
    let real = tmp.path().join("real.db");
    demo(&real, "30");
    let link = tmp.path().join("link.db");
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&real, &link);
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_file(&real, &link);
    #[cfg(not(any(unix, windows)))]
    let linked: std::io::Result<()> = Err(std::io::Error::other("no symlinks"));
    if let Err(e) = linked {
        eprintln!("skipping the symlink check: cannot create a symlink here ({e})");
        return;
    }
    let o = with_db(FORCE_ARGS, &link);
    assert_eq!(json_err(&o, 3), "forceRefused");
    assert_eq!(rows_of(&real), 30, "target untouched");
    assert!(!side(&link, ".bak").exists());
    assert!(!side(&real, ".bak").exists());
}

#[test]
fn force_renames_a_whosmailing_database_to_bak_and_never_replaces_an_older_one() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("my mail.db");
    let bak = side(&db, ".bak");
    demo(&db, "300");
    let old_bytes = std::fs::read(&db).unwrap();
    std::fs::write(side(&db, "-wal"), b"stale wal").unwrap();
    std::fs::write(side(&db, "-shm"), b"stale shm").unwrap();

    let o = with_db(
        &["demo", "generate", "--count", "40", "--force", "--json"],
        &db,
    );
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(rows_of(&db), 40, "new database in place");
    assert_eq!(
        std::fs::read(&bak).unwrap(),
        old_bytes,
        "old file kept as .bak"
    );
    assert_eq!(
        rows_of(&bak),
        300,
        "the backup is a readable WhosMailing database"
    );

    // G20: a second --force never replaces the older .bak; the previous
    // generation goes to the first free numbered name.
    let first_gen = std::fs::read(&db).unwrap();
    let o = with_db(
        &["demo", "generate", "--count", "20", "--force", "--json"],
        &db,
    );
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(rows_of(&db), 20);
    assert_eq!(
        std::fs::read(&bak).unwrap(),
        old_bytes,
        ".bak kept as it was"
    );
    assert_eq!(rows_of(&bak), 300);
    assert_eq!(std::fs::read(side(&db, ".bak.1")).unwrap(), first_gen);
    assert_eq!(rows_of(&side(&db, ".bak.1")), 40);
}

#[test]
fn force_with_a_stale_bak_that_is_a_directory_fails_without_losing_the_database() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("m.db");
    demo(&db, "60");
    std::fs::create_dir(side(&db, ".bak")).unwrap();
    let o = with_db(FORCE_ARGS, &db);
    assert_eq!(json_err(&o, 3), "io");
    assert_eq!(rows_of(&db), 60, "database still there");
}

#[test]
fn force_on_an_empty_or_missing_file_just_creates_the_database() {
    let tmp = tempfile::tempdir().unwrap();
    let empty = tmp.path().join("empty.db");
    std::fs::write(&empty, b"").unwrap();
    let o = with_db(FORCE_ARGS, &empty);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(rows_of(&empty), 10);
    assert!(
        !side(&empty, ".bak").exists(),
        "an empty file is not backed up"
    );

    let fresh = tmp.path().join("fresh.db");
    let o = with_db(FORCE_ARGS, &fresh);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(rows_of(&fresh), 10);
}

#[test]
fn without_force_an_existing_database_is_still_refused_and_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("m.db");
    demo(&db, "25");
    let before = std::fs::read(&db).unwrap();
    let o = with_db(&["demo", "generate", "--count", "5", "--json"], &db);
    assert_eq!(json_err(&o, 3), "exists");
    assert_eq!(std::fs::read(&db).unwrap(), before);
    assert!(!side(&db, ".bak").exists());
}

// ------------------------------------------------------------ finding 2 ---

const ESC: char = '\u{1b}';

/// No byte of `s` may be a control character (newlines of the layout excepted)
/// nor a bidi / zero-width character.
fn assert_terminal_safe(s: &str, what: &str) {
    for c in s.chars() {
        let bad = (c.is_control() && c != '\n')
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}' | '\u{061c}');
        assert!(!bad, "{what}: unescaped U+{:04X} in {s:?}", u32::from(c));
    }
}

#[test]
fn headers_parse_human_output_escapes_controls_and_bidi() {
    let value = format!("\"ev{ESC}[31mil\u{202e}x\u{200b}y\" <a{ESC}]0;T\u{7}@x{ESC}[2J.com>");
    let o = run(["headers", "parse", "--field", "from", "--value", &value]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let out = stdout(&o);
    assert_terminal_safe(&out, "headers parse");
    assert!(
        out.contains("\\u{1b}") || out.contains("No address found"),
        "{out:?}"
    );

    // The same value through --json is escaped by serde (untouched code path).
    let o = run([
        "headers", "parse", "--json", "--field", "from", "--value", &value,
    ]);
    assert_eq!(code(&o), 0);
    assert!(!stdout(&o).contains(ESC), "JSON never carries a raw ESC");
}

#[test]
fn headers_parse_plain_text_is_unchanged() {
    let o = run([
        "headers",
        "parse",
        "--field",
        "from",
        "--value",
        "\"Zoë 日本\" <z@News.Example.com>",
    ]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let out = stdout(&o);
    assert!(out.contains("Zoë 日本"), "{out}");
    assert!(out.contains("z@news.example.com"), "{out}");
}

/// A database whose strings are hostile: terminal escapes, bidi and zero-width
/// characters in the address, name, host, domain and label.
fn hostile_db(path: &Path) {
    // Lowercase only: domains are resolved case-folded (`--node domain=...`).
    let evil_domain = format!("ev{ESC}[31mil\u{202e}.com");
    let evil_host = format!("mail.{evil_domain}");
    let evil_addr = format!("{ESC}]0;PWNED\u{7}@{evil_host}");
    let evil_name = format!("{ESC}[31mred\u{200b}\u{202e}name\u{9b}");
    let evil_label = format!("lab{ESC}[2Jel\u{2066}x");
    let labels = [evil_label.as_str()];
    let msg = MessageInput {
        src: 0,
        uid: 1,
        gm_msgid: 1,
        size: 1234,
        day: 20_000,
        flags: Flags::default(),
        labels: &labels,
        party: Some(PartyInput {
            addr: &evil_addr,
            name: &evil_name,
            host: &evil_host,
            domain: &evil_domain,
        }),
    };
    let mut model = Model::new();
    model.append(&[msg]);
    let mut store = Store::open(path).unwrap();
    let account = store.ensure_account("hostile@example.com").unwrap();
    let src = store.ensure_mailbox(account, DEMO_MAILBOX, 1).unwrap();
    assert_eq!(src, 0);
    store.save_model(&model).unwrap();
}

#[test]
fn human_tables_escape_hostile_database_strings() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("hostile.db");
    hostile_db(&db);

    for group in ["domain", "sender", "message", "subdomain", "label"] {
        let o = with_db(&["query", "--group-by", group], &db);
        assert_eq!(code(&o), 0, "{group}: {}", stderr(&o));
        let out = stdout(&o);
        assert_terminal_safe(&out, group);
        assert!(!out.contains(ESC), "{group}: {out:?}");
    }
    // Something was actually escaped (not silently dropped).
    let o = with_db(&["query", "--group-by", "domain"], &db);
    assert!(stdout(&o).contains("\\u{1b}"), "{}", stdout(&o));
    assert!(stdout(&o).contains("\\u{202e}"), "{}", stdout(&o));
    let o = with_db(&["query", "--group-by", "label"], &db);
    assert!(stdout(&o).contains("\\u{2066}"), "{}", stdout(&o));

    // detail (node line, sublabel, top senders).
    let o = with_db(&["query", "--group-by", "domain", "--json"], &db);
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let label = v["nodes"][0]["label"].as_str().unwrap().to_owned();
    let node = format!("domain={label}");
    for group in ["domain,sender", "domain,sender,message"] {
        let o = with_db(
            &["detail", "--group-by", group, "--node", node.as_str()],
            &db,
        );
        assert_eq!(code(&o), 0, "{group}: {}", stderr(&o));
        assert_terminal_safe(&stdout(&o), "detail");
    }

    // JSON keeps the raw value (escaped by serde, not by us).
    assert!(label.contains(ESC));
}

#[test]
fn error_messages_escape_user_supplied_labels() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("m.db");
    demo(&db, "100");
    let bad = format!("nope{ESC}[2J\u{202e}");
    let path_arg = format!("domain={bad}");
    let o = with_db(&["query", "--path", path_arg.as_str()], &db);
    assert_eq!(code(&o), 4, "{}", stderr(&o));
    assert_terminal_safe(&stderr(&o), "stderr");
    assert!(stderr(&o).contains("\\u{1b}"), "{}", stderr(&o));
}

// ------------------------------------------------------------ finding 3 ---

#[test]
fn counts_above_the_cap_are_usage_errors_without_allocation() {
    for args in [
        &["query", "--demo", "50000001"][..],
        &["query", "--demo", "4294967295"],
        &["detail", "--demo", "4294967295", "--node", "domain=x"],
        &["bench", "--count", "50000001"],
        &["bench", "--count", "4294967295"],
    ] {
        let o = run(args);
        assert_eq!(code(&o), 2, "{args:?}: {}", stderr(&o));
    }
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("big.db");
    for count in ["50000001", "4294967295"] {
        let o = with_db(&["demo", "generate", "--count", count], &db);
        assert_eq!(code(&o), 2, "{count}: {}", stderr(&o));
        assert!(!db.exists(), "nothing created");
    }
}

#[test]
fn help_documents_the_cap() {
    for args in [
        &["demo", "generate", "--help"][..],
        &["query", "--help"],
        &["bench", "--help"],
    ] {
        let o = run(args);
        assert_eq!(code(&o), 0);
        assert!(stdout(&o).contains("50,000,000"), "{args:?}");
    }
}

// ------------------------------------------------------------ finding 4 ---

#[test]
fn read_only_commands_never_modify_the_database() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("m.db");
    demo(&db, "300");
    let before = std::fs::read(&db).unwrap();
    for args in [
        &["query", "--json"][..],
        &["info", "--json"],
        &[
            "detail",
            "--json",
            "--group-by",
            "year",
            "--node",
            "year=2020",
        ],
    ] {
        let o = with_db(args, &db);
        // `detail` may exit 4 (unknown year); the file must be untouched anyway.
        assert!(matches!(code(&o), 0 | 4), "{args:?}: {}", stderr(&o));
        assert_eq!(std::fs::read(&db).unwrap(), before, "{args:?} wrote");
    }
}

#[test]
fn read_only_commands_do_not_adopt_an_empty_or_foreign_file() {
    let tmp = tempfile::tempdir().unwrap();

    // A 0-byte file stays 0 bytes, with no side files.
    let empty = tmp.path().join("empty.db");
    std::fs::write(&empty, b"").unwrap();
    for cmd in ["info", "query"] {
        let o = with_db(&[cmd, "--json"], &empty);
        assert_eq!(code(&o), 3, "{cmd}: {}", stderr(&o));
        assert_eq!(std::fs::metadata(&empty).unwrap().len(), 0, "{cmd}");
        assert!(!side(&empty, "-wal").exists(), "{cmd}");
        assert!(!side(&empty, "-shm").exists(), "{cmd}");
    }

    // A foreign SQLite file (another application id) is refused and unchanged.
    let db = tmp.path().join("m.db");
    demo(&db, "50");
    let foreign = tmp.path().join("foreign.db");
    patch(&db, &foreign, 68, 0x1234_5678);
    let before = std::fs::read(&foreign).unwrap();
    for cmd in ["info", "query"] {
        let o = with_db(&[cmd, "--json"], &foreign);
        assert_eq!(code(&o), 3, "{cmd}: {}", stderr(&o));
        assert_eq!(std::fs::read(&foreign).unwrap(), before, "{cmd}");
    }
}

#[test]
fn bench_reload_child_works_on_a_read_only_open() {
    // `__bench-load` is a read-only command: it must work on a database whose
    // file is read-only (no write, no WAL switch).
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("m.db");
    demo(&db, "500");
    let before = std::fs::read(&db).unwrap();
    let o = with_db(&["__bench-load", "--iterations", "1"], &db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(std::fs::read(&db).unwrap(), before);
}

// ------------------------------------------------------------ finding 5 ---

fn bench_in(tmpdir: &Path, extra: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_whosmailing"));
    cmd.args(["bench", "--count", "1000", "--iterations", "1", "--json"])
        .args(extra)
        .env("TMPDIR", tmpdir)
        .env("TMP", tmpdir)
        .env("TEMP", tmpdir);
    cmd.output().expect("spawn whosmailing")
}

#[test]
fn bench_uses_a_private_random_temporary_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let t = tmp.path().join("tmp root");
    std::fs::create_dir_all(&t).unwrap();

    // Without --keep: removed afterwards.
    let o = bench_in(&t, &[]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(
        std::fs::read_dir(&t).unwrap().count(),
        0,
        "temp dir removed"
    );

    // With --keep: reported, random name, not the old `<pid>-<nanos>` pattern.
    let mut names = Vec::new();
    for _ in 0..2 {
        let o = bench_in(&t, &["--keep"]);
        assert_eq!(code(&o), 0, "{}", stderr(&o));
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        let db = PathBuf::from(v["db_path"].as_str().unwrap());
        assert!(db.is_file());
        let dir = db.parent().unwrap();
        assert_eq!(dir.parent().unwrap(), t.as_path());
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let suffix = name.strip_prefix("whosmailing-bench-").expect("prefix");
        assert!(!suffix.is_empty());
        let predictable = suffix.split_once('-').is_some_and(|(a, b)| {
            !a.is_empty()
                && !b.is_empty()
                && a.bytes().all(|c| c.is_ascii_digit())
                && b.bytes().all(|c| c.is_ascii_digit())
        });
        assert!(!predictable, "predictable directory name: {name}");
        names.push(name);
    }
    assert_ne!(names[0], names[1], "names are random");
}

// ------------------------------------------------ G14 / G15 / QA-2 fixes ---

/// G14: a `.bak` that is not a WhosMailing database is never deleted; the old
/// database goes to the first free `.bak.N`, and a WhosMailing `.bak.N` is not replaced.
#[test]
fn force_never_deletes_a_foreign_bak_and_uses_the_next_free_name() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("live.db");
    demo(&db, "300");
    std::fs::write(side(&db, ".bak"), b"manual backup").unwrap();

    let o = with_db(FORCE_ARGS, &db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(std::fs::read(side(&db, ".bak")).unwrap(), b"manual backup");
    assert_eq!(rows_of(&side(&db, ".bak.1")), 300);
    assert_eq!(rows_of(&db), 10);

    // Second round: .bak is still foreign and .bak.1 is a WhosMailing DB that must be
    // kept, so the next free name is .bak.2.
    let o = with_db(
        &["demo", "generate", "--count", "20", "--force", "--json"],
        &db,
    );
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(std::fs::read(side(&db, ".bak")).unwrap(), b"manual backup");
    assert_eq!(rows_of(&side(&db, ".bak.1")), 300);
    assert_eq!(rows_of(&side(&db, ".bak.2")), 10);
    assert_eq!(rows_of(&db), 20);
}

/// G14: a SQLite file of another application is as foreign as a text file.
#[test]
fn force_never_deletes_a_foreign_sqlite_bak() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("live.db");
    demo(&db, "50");
    // A WhosMailing database with a different application_id is a foreign SQLite file.
    let foreign = side(&db, ".bak");
    std::fs::copy(&db, &foreign).unwrap();
    patch(&foreign, &foreign, 68, 0x1234_5678);
    let before = std::fs::read(&foreign).unwrap();

    let o = with_db(FORCE_ARGS, &db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(std::fs::read(&foreign).unwrap(), before);
    assert_eq!(rows_of(&side(&db, ".bak.1")), 50);
}

/// G20: a `.bak` that is a WhosMailing database (here also write-protected) is never
/// deleted or replaced: the old database goes to `.bak.1`, and the failure of the
/// later steps cannot lose it because it is never touched.
#[test]
fn force_never_deletes_a_whosmailing_bak_even_when_read_only() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("live.db");
    demo(&db, "50");
    let bak = side(&db, ".bak");
    std::fs::copy(&db, &bak).unwrap();
    let before = std::fs::read(&bak).unwrap();
    let mut perm = std::fs::metadata(&bak).unwrap().permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(&bak, perm).unwrap();

    let o = with_db(FORCE_ARGS, &db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(std::fs::read(&bak).unwrap(), before, ".bak was touched");
    assert_eq!(rows_of(&side(&db, ".bak.1")), 50);
    assert_eq!(rows_of(&db), 10);

    let mut perm = std::fs::metadata(&bak).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(false);
    let _ = std::fs::set_permissions(&bak, perm);
}

/// G20: a backup name is also taken when only its `-wal` / `-shm` exist (a
/// leftover side file would otherwise be adopted by the new backup).
#[test]
fn force_skips_a_backup_name_that_has_a_stray_side_file() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("live.db");
    demo(&db, "30");
    std::fs::write(side(&db, ".bak-wal"), b"stray wal").unwrap();
    std::fs::write(side(&db, ".bak.1-shm"), b"stray shm").unwrap();

    let o = with_db(FORCE_ARGS, &db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(std::fs::read(side(&db, ".bak-wal")).unwrap(), b"stray wal");
    assert_eq!(
        std::fs::read(side(&db, ".bak.1-shm")).unwrap(),
        b"stray shm"
    );
    assert!(!side(&db, ".bak").exists());
    assert!(!side(&db, ".bak.1").exists());
    assert_eq!(rows_of(&side(&db, ".bak.2")), 30);
}

/// G14: when `.bak` and `.bak.1` .. `.bak.100` are all taken, `--force` refuses
/// (exit 3) and changes nothing.
#[test]
fn force_refuses_when_one_hundred_backup_names_are_taken() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("live.db");
    demo(&db, "40");
    let before = std::fs::read(&db).unwrap();
    std::fs::write(side(&db, ".bak"), b"x").unwrap();
    for n in 1..=100 {
        std::fs::write(side(&db, &format!(".bak.{n}")), b"x").unwrap();
    }
    let o = with_db(FORCE_ARGS, &db);
    assert_eq!(json_err(&o, 3), "forceRefused");
    assert_eq!(std::fs::read(&db).unwrap(), before, "database untouched");
    assert!(!side(&db, ".bak.101").exists());
    assert_eq!(std::fs::read(side(&db, ".bak.100")).unwrap(), b"x");
}

/// G15: committed rows that only exist in the `-wal` of a crashed database end up
/// in the `.bak` (checkpointed on close), and no side file of the old database is
/// left next to the new one.
#[test]
fn force_checkpoints_the_old_wal_into_the_bak() {
    let tmp = tempfile::tempdir().unwrap();
    let live = tmp.path().join("live.db");
    let mut s = Store::open(&live).unwrap();
    let account = s.ensure_account("a@example.com").unwrap();
    assert_eq!(s.ensure_mailbox(account, DEMO_MAILBOX, 1).unwrap(), 0);
    let mut model = Model::new();
    model.append(&[MessageInput {
        uid: 1,
        size: 10,
        day: 20_000,
        ..MessageInput::default()
    }]);
    s.persist_rows(&model, 0..1).unwrap();
    s.save_model(&model).unwrap();
    let msgs: Vec<MessageInput<'_>> = (2..202)
        .map(|uid| MessageInput {
            uid,
            size: 10,
            day: 20_000,
            ..MessageInput::default()
        })
        .collect();
    let range = model.append(&msgs);
    s.persist_rows(&model, range).unwrap();
    assert!(std::fs::metadata(side(&live, "-wal")).unwrap().len() > 0);
    let dir = tmp.path().join("crashed");
    std::fs::create_dir(&dir).unwrap();
    let db = dir.join("m.db");
    std::fs::copy(&live, &db).unwrap();
    std::fs::copy(side(&live, "-wal"), side(&db, "-wal")).unwrap();
    drop(s);

    let o = with_db(FORCE_ARGS, &db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    // Checked before any read: read-only opens may create empty side files.
    assert!(!side(&db, ".bak-wal").exists(), "WAL already checkpointed");
    assert!(!side(&db, ".bak-shm").exists());
    assert_eq!(rows_of(&side(&db, ".bak")), 201);
    assert_eq!(rows_of(&db), 10);
}

/// QA-2: clap usage errors are escaped like every other human output, keep their
/// line layout and exit 2; `--help` and `--version` go to stdout with exit 0.
#[test]
fn clap_usage_errors_are_escaped_and_keep_their_layout() {
    let o = run(["query", "--demo", "10", "--group-by", "\u{202e}x\u{9b}\ry"]);
    assert_eq!(code(&o), 2, "{}", stderr(&o));
    let err = stderr(&o);
    assert!(stdout(&o).is_empty());
    assert!(err.contains("\\u{202e}x\\u{9b}\\u{d}y"), "{err}");
    assert!(err.lines().count() > 1, "newlines kept: {err}");
    assert!(
        !err.chars()
            .any(|c| (c.is_control() && c != '\n') || c == '\u{202e}'),
        "{err:?}"
    );

    // A multi-line usage error keeps its indentation and line breaks.
    let o = run(["query"]);
    assert_eq!(code(&o), 2, "{}", stderr(&o));
    assert!(
        stderr(&o).contains(
            "

Usage:"
        ),
        "{}",
        stderr(&o)
    );

    let o = run(["--help"]);
    assert_eq!(code(&o), 0);
    assert!(stdout(&o).lines().count() > 3, "{}", stdout(&o));
    assert!(stderr(&o).is_empty());
    let o = run(["--version"]);
    assert_eq!(code(&o), 0);
    assert!(stdout(&o).contains("whosmailing"), "{}", stdout(&o));
}

/// N1: two `--force` runs started at the same moment on the same database.
/// Whatever each of them reports (success, or a refusal because the other one
/// moved the file first), the original data must survive in some `.bak*` file,
/// and no empty reserved placeholder may be left behind.
#[test]
fn concurrent_force_runs_never_lose_the_original_database() {
    const TRIALS: usize = 30;
    const ORIGINAL_ROWS: u64 = 300;
    for trial in 0..TRIALS {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("race.db");
        demo(&db, &ORIGINAL_ROWS.to_string());

        let spawn = |count: &str| {
            Command::new(env!("CARGO_BIN_EXE_whosmailing"))
                .args(["demo", "generate", "--count", count, "--force", "--json"])
                .arg("--db")
                .arg(&db)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .expect("spawn whosmailing")
        };
        let a = spawn("40");
        let b = spawn("50");
        let outs = [a.wait_with_output().unwrap(), b.wait_with_output().unwrap()];
        for o in &outs {
            let c = code(o);
            assert!(
                c == 0 || c == 3,
                "trial {trial}: exit {c}, stderr: {}",
                stderr(o)
            );
        }

        let mut survivors = 0;
        let mut names = Vec::new();
        for entry in std::fs::read_dir(tmp.path()).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with("race.db.bak") {
                continue;
            }
            names.push(name.clone());
            let len = entry.metadata().unwrap().len();
            assert!(
                len > 0,
                "trial {trial}: empty placeholder {name} left behind"
            );
            if !name.ends_with("-wal")
                && !name.ends_with("-shm")
                && rows_of(&entry.path()) == ORIGINAL_ROWS
            {
                survivors += 1;
            }
        }
        assert_eq!(
            survivors,
            1,
            "trial {trial}: the original data must survive in exactly one backup, found {names:?} (exits {:?})",
            [code(&outs[0]), code(&outs[1])]
        );
    }
}

/// While another run holds the replace lock (`<db>.lock`), `demo generate` fails fast with exit 3,
/// code `busy`, and touches nothing: not the database, not a backup name. Once the lock is
/// released the same command succeeds and the original is kept in `<db>.bak`.
#[test]
fn a_second_run_fails_fast_with_busy_while_the_first_holds_the_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("busy.db");
    demo(&db, "300");
    let before = std::fs::read(&db).unwrap();

    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(side(&db, ".lock"))
        .unwrap();
    lock.try_lock().expect("the test takes the lock first");

    for force in [true, false] {
        let mut args = vec!["demo", "generate", "--count", "40", "--json"];
        if force {
            args.push("--force");
        }
        let started = std::time::Instant::now();
        let o = with_db(&args, &db);
        assert_eq!(json_err(&o, 3), "busy", "force={force}");
        let v: Value = serde_json::from_slice(&o.stderr).unwrap();
        let msg = v["error"]["message"].as_str().unwrap();
        assert!(
            msg.starts_with("another whosmailing run is replacing ") && msg.contains("busy.db"),
            "{msg}"
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "must fail fast, not wait for the lock"
        );
        assert_eq!(std::fs::read(&db).unwrap(), before, "database untouched");
        assert!(!side(&db, ".bak").exists(), "no backup name reserved");
    }

    drop(lock);
    let o = with_db(
        &["demo", "generate", "--count", "40", "--force", "--json"],
        &db,
    );
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(rows_of(&db), 40);
    assert_eq!(rows_of(&side(&db, ".bak")), 300);
}
