//! QA regression suite for the security / bug-fix commits (`fcd18c4..d2e78ce`) of the
//! `whosmailing` binary: `--force` edge cases (`.bak` that is a directory or a link,
//! backups of databases with a live or crashed WAL), terminal-safe output of every
//! human sub-command (hostile database strings AND hostile path names), the count
//! cap on odd spellings, and `bench --db`.
//!
//! Written against the documented policy (`output::sanitize`, SECURITY.md), not the
//! implementation. Tests that expose a confirmed defect are `#[ignore = "QA: ..."]`.
//! Paths are always separate arguments.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use whosmailing_model::demo::DEMO_MAILBOX;
use whosmailing_model::{DemoConfig, Flags, MessageInput, Model, PartyInput, generate};
use whosmailing_store::Store;

// ----------------------------------------------------------------- helpers ---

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

const FORCE10: &[&str] = &["demo", "generate", "--count", "10", "--force", "--json"];

/// Creates a `Store` at `path` with the demo account/mailbox (src 0), ready for rows.
fn store_with_mailbox(path: &Path) -> Store {
    let mut s = Store::open(path).unwrap();
    let account = s.ensure_account("qa@example.com").unwrap();
    assert_eq!(s.ensure_mailbox(account, DEMO_MAILBOX, 1).unwrap(), 0);
    s
}

fn demo_model(count: u32) -> Model {
    generate(&DemoConfig {
        count,
        seed: 21,
        ..DemoConfig::default()
    })
}

/// Tries to create a file symlink; `false` when the platform / privileges refuse.
fn try_symlink_file(target: &Path, link: &Path) -> bool {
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

// ------------------------------------------------------------------ --force ---

/// `.bak` is a non-empty directory: `--force` fails with `io` (JSON and human) and
/// nothing changes: database, side files and the directory content stay as they were.
#[test]
fn force_with_a_non_empty_bak_directory_changes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("m.db");
    demo(&db, "60");
    let before = std::fs::read(&db).unwrap();
    let bak = side(&db, ".bak");
    std::fs::create_dir(&bak).unwrap();
    std::fs::write(bak.join("precious.txt"), b"keep me").unwrap();
    std::fs::write(side(&db, "-wal"), b"stale wal").unwrap();
    std::fs::write(side(&db, "-shm"), b"stale shm").unwrap();

    let o = with_db(FORCE10, &db);
    assert_eq!(json_err(&o, 3), "io");
    let o = with_db(&["demo", "generate", "--count", "10", "--force"], &db);
    assert_eq!(code(&o), 3, "{}", stderr(&o));
    assert!(stderr(&o).contains("directory"), "{}", stderr(&o));
    assert!(stdout(&o).is_empty(), "no success output on failure");

    assert_eq!(std::fs::read(&db).unwrap(), before, "database modified");
    assert_eq!(std::fs::read(side(&db, "-wal")).unwrap(), b"stale wal");
    assert_eq!(std::fs::read(side(&db, "-shm")).unwrap(), b"stale shm");
    assert_eq!(std::fs::read(bak.join("precious.txt")).unwrap(), b"keep me");
    assert!(bak.is_dir());
}

/// `.bak` is a symlink to a file elsewhere (G20): the link is neither followed nor
/// replaced, its target is untouched, and the old database goes to `.bak.1`.
/// Skipped without symlink privilege.
#[test]
fn force_with_a_bak_symlink_never_touches_the_link_target() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("m.db");
    demo(&db, "60");
    let old = std::fs::read(&db).unwrap();
    let precious = tmp.path().join("precious.txt");
    std::fs::write(&precious, b"do not touch").unwrap();
    if !try_symlink_file(&precious, &side(&db, ".bak")) {
        eprintln!("skipped: cannot create symlinks here");
        return;
    }
    let o = with_db(FORCE10, &db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(std::fs::read(&precious).unwrap(), b"do not touch");
    assert_eq!(rows_of(&db), 10);
    let link = side(&db, ".bak");
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink(),
        "the .bak link was replaced"
    );
    assert_eq!(std::fs::read(&link).unwrap(), b"do not touch");
    assert_eq!(std::fs::read(side(&db, ".bak.1")).unwrap(), old);
}

/// A read-only stale `.bak`: either it is replaced (exit 0, backup loadable) or the
/// command fails cleanly (exit 3) with the database untouched. Never a half state.
#[test]
fn force_with_a_read_only_stale_bak_is_all_or_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("m.db");
    demo(&db, "70");
    let old = std::fs::read(&db).unwrap();
    let bak = side(&db, ".bak");
    std::fs::write(&bak, b"older backup").unwrap();
    let mut perm = std::fs::metadata(&bak).unwrap().permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(&bak, perm).unwrap();

    let o = with_db(FORCE10, &db);
    match code(&o) {
        0 => {
            assert_eq!(rows_of(&db), 10);
            assert_eq!(std::fs::read(&bak).unwrap(), old);
        }
        3 => {
            assert_eq!(std::fs::read(&db).unwrap(), old, "database changed");
            assert_eq!(std::fs::read(&bak).unwrap(), b"older backup");
        }
        c => panic!("exit {c}: {}", stderr(&o)),
    }
    // Let tempdir clean up.
    let mut perm = std::fs::metadata(&bak).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(false);
    let _ = std::fs::set_permissions(&bak, perm);
}

/// Four successive `--force` runs (G20): no generation is ever replaced. The
/// previous database goes to the next free name (`.bak`, `.bak.1`, `.bak.2`,
/// `.bak.3`), byte for byte and loadable, and the directory holds nothing else.
#[test]
fn force_chain_keeps_every_previous_generation_as_its_own_backup() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("my mail.db");
    demo(&db, "200");
    let mut kept: Vec<(PathBuf, Vec<u8>, u64)> = Vec::new();
    let mut previous = std::fs::read(&db).unwrap();
    let mut previous_rows = 200;
    for (i, count) in ["120", "80", "40", "20"].into_iter().enumerate() {
        let name = if i == 0 {
            ".bak".to_owned()
        } else {
            format!(".bak.{i}")
        };
        let o = with_db(
            &["demo", "generate", "--count", count, "--force", "--json"],
            &db,
        );
        assert_eq!(code(&o), 0, "{count}: {}", stderr(&o));
        let bak = side(&db, &name);
        assert_eq!(
            std::fs::read(&bak).unwrap(),
            previous,
            "{count}: {name} bytes"
        );
        kept.push((bak.clone(), previous, previous_rows));
        // Human read-only commands also work on the backup.
        let o = with_db(&["info"], &bak);
        assert_eq!(code(&o), 0, "{}", stderr(&o));
        let o = with_db(&["query", "--group-by", "domain"], &bak);
        assert_eq!(code(&o), 0, "{}", stderr(&o));
        previous = std::fs::read(&db).unwrap();
        previous_rows = count.parse().unwrap();
        assert_eq!(rows_of(&db), previous_rows);
    }
    // Every earlier generation is still there, unchanged and loadable.
    for (bak, bytes, rows) in &kept {
        assert_eq!(&std::fs::read(bak).unwrap(), bytes, "{}", bak.display());
        assert_eq!(rows_of(bak), *rows, "{}", bak.display());
    }
    // Read-only handles may leave empty `-wal` / `-shm` side files (documented in
    // `Store::open_read_only`); nothing else may be left behind.
    let mut names: Vec<String> = std::fs::read_dir(tmp.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| !n.ends_with("-wal") && !n.ends_with("-shm") && !n.ends_with(".lock"))
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "my mail.db",
            "my mail.db.bak",
            "my mail.db.bak.1",
            "my mail.db.bak.2",
            "my mail.db.bak.3"
        ],
        "stray files left"
    );
}

/// `--force` pointed at the backup itself renames it to `.bak.bak`, still loadable.
#[test]
fn force_on_a_bak_file_backs_it_up_in_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("m.db");
    demo(&db, "90");
    let o = with_db(FORCE10, &db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let bak = side(&db, ".bak");
    let o = with_db(FORCE10, &bak);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(rows_of(&side(&bak, ".bak")), 90);
    assert_eq!(rows_of(&bak), 10);
    assert_eq!(rows_of(&db), 10);
}

/// Copies `db` + `db-wal` of a live writer into a new directory (a crashed writer's
/// files, the `-shm` is rebuilt on open) and returns the copied database path.
fn crash_copy(tmp: &Path, live: &Path) -> PathBuf {
    let dir = tmp.join("crashed");
    std::fs::create_dir(&dir).unwrap();
    let db = dir.join("m.db");
    std::fs::copy(live, &db).unwrap();
    std::fs::copy(side(live, "-wal"), side(&db, "-wal")).unwrap();
    db
}

/// A WhosMailing database whose header was checkpointed but whose newest committed rows
/// only exist in its `-wal` file (a writer that crashed after a scan chunk). `--force`
/// must not silently lose those committed rows: the `.bak` has to hold all of them
/// (by checkpointing first, or by renaming the `-wal` along with the main file).
///
/// Confirmed defect: `prepare_new` renames only the main file and then DELETES the
/// `-wal` / `-shm`, so the backup contains whatever was last checkpointed.
#[test]
fn force_keeps_committed_wal_rows_of_a_crashed_database_in_the_bak() {
    let tmp = tempfile::tempdir().unwrap();
    let live = tmp.path().join("live.db");
    let mut s = store_with_mailbox(&live);
    let mut model = demo_model(500);
    s.save_model(&model).unwrap(); // checkpoints (TRUNCATE): the header is in the main file
    let msgs: Vec<MessageInput<'_>> = (0..300)
        .map(|i| MessageInput {
            uid: 1_000_000 + i,
            size: 10,
            day: 20_000,
            ..MessageInput::default()
        })
        .collect();
    let range = model.append(&msgs);
    s.persist_rows(&model, range).unwrap();
    assert!(
        std::fs::metadata(side(&live, "-wal")).unwrap().len() > 0,
        "precondition: the last 300 rows are in the WAL only"
    );
    let db = crash_copy(tmp.path(), &live);
    drop(s);

    let o = with_db(FORCE10, &db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(rows_of(&db), 10);
    let bak = side(&db, ".bak");
    assert_eq!(rows_of(&bak), 800, "committed rows lost from the backup");
}

/// The same crashed files, but from a database that was never checkpointed (the
/// header, `application_id` included, only exists in the `-wal`): `--force` looks at
/// the main file only, cannot recognise a WhosMailing database and refuses. It fails
/// closed (database and `-wal` untouched, nothing renamed), which is what is
/// asserted; the message ("not a WhosMailing one") is misleading but harmless.
#[test]
fn force_on_a_never_checkpointed_database_fails_closed() {
    let tmp = tempfile::tempdir().unwrap();
    let live = tmp.path().join("live.db");
    let mut s = store_with_mailbox(&live);
    let model = demo_model(400);
    s.persist_rows(&model, 0..model.len()).unwrap();
    let db = crash_copy(tmp.path(), &live);
    drop(s);
    let main_before = std::fs::read(&db).unwrap();
    let wal_before = std::fs::read(side(&db, "-wal")).unwrap();

    let o = with_db(FORCE10, &db);
    assert_eq!(json_err(&o, 3), "forceRefused");
    assert_eq!(std::fs::read(&db).unwrap(), main_before);
    assert_eq!(std::fs::read(side(&db, "-wal")).unwrap(), wal_before);
    assert!(!side(&db, ".bak").exists());
    // Without --force the existing-database refusal is the same as ever.
    let o = with_db(&["demo", "generate", "--count", "5", "--json"], &db);
    let c = json_err(&o, 3);
    assert!(c == "exists" || c == "io", "{c}");
}

/// `--force` while another handle has the database open with committed rows in the
/// WAL: either the command refuses cleanly (exit 3, database intact, rows still
/// there) or it succeeds and the backup holds every committed row.
#[test]
fn force_while_the_database_is_open_elsewhere_loses_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("m.db");
    let mut s = store_with_mailbox(&db);
    let model = demo_model(500);
    s.persist_rows(&model, 0..model.len()).unwrap();

    let o = with_db(FORCE10, &db);
    match code(&o) {
        3 => {
            assert_eq!(s.message_count().unwrap(), 500);
            drop(s);
            assert_eq!(rows_of(&db), 500, "database damaged by a refused --force");
        }
        0 => {
            drop(s);
            assert_eq!(rows_of(&side(&db, ".bak")), 500, "backup lost rows");
        }
        c => panic!("exit {c}: {}", stderr(&o)),
    }
}

// ----------------------------------------------------- terminal-safe output ---

const ESC: char = '\u{1b}';

/// Independent of the implementation's list: no control character other than the
/// layout newline, no C1, no bidi / zero-width / separator / BOM character.
fn assert_safe(s: &str, what: &str) {
    for c in s.chars() {
        let bad = (c.is_control() && c != '\n')
            || matches!(
                c,
                '\u{200b}'..='\u{200f}'
                    | '\u{2028}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{feff}'
                    | '\u{061c}'
            );
        assert!(!bad, "{what}: unescaped U+{:04X} in {s:?}", u32::from(c));
    }
}

fn assert_output_safe(o: &Output, what: &str) {
    assert_safe(&stdout(o), &format!("{what} stdout"));
    assert_safe(&stderr(o), &format!("{what} stderr"));
}

/// File name with a right-to-left override and a zero-width space (valid on every
/// OS), plus an ESC sequence where the file system allows control characters.
fn hostile_name(stem: &str) -> String {
    let mut n = format!("{stem}\u{202e}ev\u{200b}il");
    if cfg!(unix) {
        n.push(ESC);
        n.push_str("[2J");
    }
    n.push_str(".db");
    n
}

fn hostile_db(path: &Path) {
    let evil_domain = format!("ev{ESC}[31mil\u{202e}.com");
    let evil_host = format!("mail.{evil_domain}");
    let evil_addr = format!("{ESC}]0;pwned\u{7}@{evil_host}");
    let evil_name = format!("{ESC}[31mred\u{200b}\u{202e}name\u{9b}\u{2028}x");
    let evil_label = format!("lab{ESC}[2Jel\u{2066}x\r\ny");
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
    let mut store = store_with_mailbox(path);
    store.save_model(&model).unwrap();
}

/// Every human sub-command that reads a hostile database whose FILE NAME is hostile
/// too: stdout and stderr stay terminal-safe, the path really is shown (escaped).
#[test]
fn every_human_command_is_terminal_safe_with_hostile_data_and_hostile_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join(hostile_name("h"));
    hostile_db(&db);

    // info: the path line carries the escaped path.
    let o = with_db(&["info"], &db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_output_safe(&o, "info");
    assert!(
        stdout(&o).contains("\\u{202e}"),
        "path not shown: {}",
        stdout(&o)
    );

    // query on every axis, with sort / search flags that put labels in play.
    for group in ["domain", "subdomain", "sender", "message", "year", "label"] {
        let o = with_db(&["query", "--group-by", group], &db);
        assert_eq!(code(&o), 0, "{group}: {}", stderr(&o));
        assert_output_safe(&o, group);
    }
    let o = with_db(
        &[
            "query",
            "--group-by",
            "domain,sender,message",
            "--search",
            "ev",
        ],
        &db,
    );
    assert!(matches!(code(&o), 0 | 4), "{}", stderr(&o));
    assert_output_safe(&o, "query --search");
    let o = with_db(
        &["query", "--group-by", "label", "--sort", "label", "--asc"],
        &db,
    );
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_output_safe(&o, "query --sort label");

    // detail for the hostile node of several axes (raw label taken from JSON).
    for (group, axis) in [
        ("domain,sender,message", "domain"),
        ("label,domain", "label"),
        ("sender", "sender"),
    ] {
        let o = with_db(&["query", "--group-by", group, "--json"], &db);
        assert_eq!(code(&o), 0, "{}", stderr(&o));
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        let label = v["nodes"][0]["label"].as_str().unwrap().to_owned();
        let node = format!("{axis}={label}");
        let o = with_db(
            &["detail", "--group-by", group, "--node", node.as_str()],
            &db,
        );
        assert_eq!(code(&o), 0, "detail {group}: {}", stderr(&o));
        assert_output_safe(&o, "detail");
    }

    // demo generate (human): the path is printed back, escaped.
    let out_db = tmp.path().join(hostile_name("gen"));
    let o = with_db(&["demo", "generate", "--count", "50"], &out_db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_output_safe(&o, "demo generate");
    assert!(stdout(&o).contains("\\u{202e}"), "{}", stdout(&o));

    // bench (human) with a hostile --db path: "database kept at <path>".
    let bench_db = tmp.path().join(hostile_name("bench"));
    let o = with_db(
        &["bench", "--count", "1000", "--iterations", "1"],
        &bench_db,
    );
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_output_safe(&o, "bench");
    assert!(stdout(&o).contains("\\u{202e}"), "{}", stdout(&o));

    // headers parse: every field, hostile value.
    let value = format!(
        "\"a{ESC}[2J\u{202e}\u{200b}b\u{9b}\" <x{ESC}]0;T\u{7}@e\u{2066}v.com>, y@\u{202e}z.org"
    );
    for field in ["from", "to"] {
        let o = run(["headers", "parse", "--field", field, "--value", &value]);
        assert_eq!(code(&o), 0, "{field}: {}", stderr(&o));
        assert_output_safe(&o, field);
    }
    let date = format!("Tue, 1 Dec 2026{ESC}[2J 10:20:30 +0100\u{202e}\u{200b}");
    let o = run(["headers", "parse", "--field", "date", "--value", &date]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_output_safe(&o, "date");
}

/// Every human error path that names a hostile path or label stays terminal-safe,
/// keeps its exit code, and the same failure with `--json` is valid JSON with no raw
/// control character.
#[test]
fn human_errors_are_terminal_safe_and_json_errors_stay_valid() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join(hostile_name("missing"));
    let garbage = tmp.path().join(hostile_name("garbage"));
    std::fs::write(&garbage, b"this is not a database at all").unwrap();
    let existing = tmp.path().join(hostile_name("exists"));
    hostile_db(&existing);
    let dir = tmp.path().join(hostile_name("dir"));
    std::fs::create_dir(&dir).unwrap();
    let evil = format!("x{ESC}[2J\u{202e}\u{200b}y");

    let label_arg = format!("domain={evil}");
    let cases: Vec<(Vec<&str>, &Path, i32)> = vec![
        (vec!["info"], &missing, 3),
        (vec!["query"], &missing, 3),
        (vec!["info"], &garbage, 3),
        (vec!["demo", "generate", "--count", "5"], &existing, 3),
        (
            vec!["demo", "generate", "--count", "5", "--force"],
            &garbage,
            3,
        ),
        (vec!["demo", "generate", "--count", "5", "--force"], &dir, 3),
        (vec!["bench", "--count", "100"], &existing, 3),
        (vec!["query", "--path", label_arg.as_str()], &existing, 4),
        (
            vec![
                "detail",
                "--group-by",
                "domain",
                "--node",
                label_arg.as_str(),
            ],
            &existing,
            4,
        ),
    ];
    for (args, db, exit) in cases {
        let o = with_db(&args, db);
        assert_eq!(code(&o), exit, "{args:?}: {}", stderr(&o));
        assert_output_safe(&o, &format!("{args:?}"));
        assert!(stdout(&o).is_empty() || args[0] == "query", "{args:?}");

        let mut jargs = args.clone();
        jargs.push("--json");
        let o = with_db(&jargs, db);
        assert_eq!(code(&o), exit, "{jargs:?}: {}", stderr(&o));
        let v: Value = serde_json::from_slice(&o.stderr)
            .unwrap_or_else(|e| panic!("{jargs:?}: stderr is not JSON ({e})"));
        assert_eq!(v["error"]["exitCode"].as_i64(), Some(i64::from(exit)));
        assert!(
            !stderr(&o).chars().any(|c| c.is_control() && c != '\n'),
            "{jargs:?}: raw control character in the JSON error"
        );
    }
}

/// CLI usage errors (exit 2) echo the offending value: `output::sanitize` documents
/// that every string taken from an argument is escaped, but clap's own message is
/// printed as is, so a bidi override, zero-width character, C1 CSI (U+009B) or
/// carriage return in an argument reaches the terminal. Arguments come from the
/// invoking script (for example `--path "domain=$label"` built from a database).
///
/// Confirmed defect (low severity: needs a caller that forwards untrusted text).
#[test]
fn usage_errors_do_not_echo_control_or_bidi_characters() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("m.db");
    demo(&db, "30");
    let hostile = ["\u{202e}x", "a\u{200b}b", "\u{9b}2J", "a\rb", "a\u{2066}b"];
    for h in hostile {
        let o = with_db(&["query", "--group-by", h], &db);
        assert_eq!(code(&o), 2, "{}", stderr(&o));
        assert_safe(&stderr(&o), &format!("--group-by {h:?}"));
        let o = with_db(&["query", "--path", h], &db);
        assert_eq!(code(&o), 2, "{}", stderr(&o));
        assert_safe(&stderr(&o), &format!("--path {h:?}"));
        let o = run(["demo", "generate", "--seed", h, "--db", "x"]);
        assert_eq!(code(&o), 2, "{}", stderr(&o));
        assert_safe(&stderr(&o), &format!("--seed {h:?}"));
        let flag = format!("--{h}");
        let o = run([flag.as_str(), "info"]);
        assert_eq!(code(&o), 2, "{}", stderr(&o));
        assert_safe(&stderr(&o), &format!("unknown flag {h:?}"));
    }
}

// --------------------------------------------------------------- count cap ---

/// Odd spellings of out-of-range counts are usage errors; nothing is created.
#[test]
fn count_cap_holds_for_odd_spellings() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("cap.db");
    for count in [
        "0",
        "-1",
        "+50000001",
        "50000001",
        "050000001",
        "4294967296",
        "18446744073709551616",
        "1e9",
        "50,000,000",
        "0x10",
        " 5",
        "",
        "NaN",
    ] {
        let o = with_db(&["demo", "generate", "--count", count], &db);
        assert_eq!(code(&o), 2, "{count:?}: {}", stderr(&o));
        assert!(!db.exists(), "{count:?}: file created");
        assert!(!side(&db, "-wal").exists());
    }
    for demo in ["0", "50000001", "4294967296", "-3"] {
        let o = run(["query", "--demo", demo]);
        assert_eq!(code(&o), 2, "--demo {demo}: {}", stderr(&o));
    }
    for args in [
        &["bench", "--iterations", "0"][..],
        &["bench", "--iterations", "10001"],
        &["query", "--demo", "10", "--limit", "0"],
        &["query", "--demo", "10", "--limit", "501"],
        &["query", "--demo", "10", "--db", "x"],
        &["query"],
    ] {
        let o = run(args);
        assert_eq!(code(&o), 2, "{args:?}: {}", stderr(&o));
    }
}

// ------------------------------------------------------------------- bench ---

/// `bench --db` on an existing non-empty file or on a directory fails before
/// generating anything and leaves the file as it was.
#[test]
fn bench_db_refuses_existing_files_and_directories() {
    let tmp = tempfile::tempdir().unwrap();
    let doc = tmp.path().join("thesis.docx");
    std::fs::write(&doc, b"my precious thesis").unwrap();
    let o = with_db(&["bench", "--count", "100", "--json"], &doc);
    assert_eq!(json_err(&o, 3), "exists");
    assert_eq!(std::fs::read(&doc).unwrap(), b"my precious thesis");

    let db = tmp.path().join("m.db");
    demo(&db, "40");
    let before = std::fs::read(&db).unwrap();
    let o = with_db(&["bench", "--count", "100", "--json"], &db);
    assert_eq!(json_err(&o, 3), "exists");
    assert_eq!(std::fs::read(&db).unwrap(), before);

    let o = with_db(&["bench", "--count", "100", "--json"], tmp.path());
    assert_eq!(json_err(&o, 3), "io");
}
