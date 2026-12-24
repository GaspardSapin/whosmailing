//! Black-box suite (module `cli` of the `sync_cli` binary) of `whosmailing sync` and of `whosmailing scan` on a complete database (spec
//! `docs/specs/05-sync.md` section 10).
//!
//! Built only with the cargo feature `fake-endpoints` (it drives the fake Gmail). The first group needs no
//! engine behaviour beyond argument parsing and the missing-database path; the second group drives the real
//! sync engine and is `#[ignore]`d until stream S3 lands. Every path has a space in it and is a separate
//! argument, never a shell string.

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

fn whosmailing() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_whosmailing"));
    cmd.stdin(Stdio::null());
    cmd.env_remove("WHOSMAILING_GOOGLE_CLIENT_ID");
    cmd.env_remove("WHOSMAILING_GOOGLE_CLIENT_SECRET");
    cmd
}

fn run(args: &[&str]) -> Output {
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

fn tmp_db() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("dir with space").join("missing.db");
    (dir, db)
}

#[test]
fn sync_without_db_is_a_usage_error() {
    let o = run(&["sync"]);
    assert_eq!(code(&o), 2, "{}", stderr(&o));
    assert!(stderr(&o).contains("--db"), "{}", stderr(&o));
}

#[test]
fn sync_has_no_restart_and_no_subcommand() {
    let (_dir, db) = tmp_db();
    let db = db.to_str().expect("utf-8 path");
    for extra in [&["--restart"][..], &["status"][..]] {
        let mut args = vec!["sync", "--db", db];
        args.extend(extra);
        let o = run(&args);
        assert_eq!(code(&o), 2, "{extra:?}: {}", stderr(&o));
    }
}

#[test]
fn out_of_range_sync_flags_are_usage_errors() {
    let (_dir, db) = tmp_db();
    let db = db.to_str().expect("utf-8 path");
    for bad in [
        ["--connections", "0"],
        ["--connections", "11"],
        ["--daily-limit-mb", "0"],
        ["--chunk", "49"],
        ["--seed", "-1"],
    ] {
        let o = run(&["sync", "--db", db, bad[0], bad[1]]);
        assert_eq!(code(&o), 2, "{bad:?}: {}", stderr(&o));
    }
    let o = run(&[
        "sync",
        "--db",
        db,
        "--email",
        "a@gmail.com",
        "--account",
        "1",
    ]);
    assert_eq!(code(&o), 2, "{}", stderr(&o));
}

#[test]
fn a_sync_never_creates_the_database() {
    let (_dir, db) = tmp_db();
    let o = whosmailing()
        .args(["sync", "--verify", "--db"])
        .arg(&db)
        .output()
        .expect("spawn whosmailing");
    assert_eq!(code(&o), 3, "{}", stderr(&o));
    assert!(!db.exists(), "sync created {}", db.display());
    assert!(
        !db.parent().is_some_and(std::path::Path::exists),
        "sync created the folder of the database"
    );
}

#[test]
fn verify_is_a_documented_flag_of_both_commands_and_the_test_flags_stay_hidden() {
    for command in ["scan", "sync"] {
        let o = run(&[command, "--help"]);
        assert_eq!(code(&o), 0);
        let help = String::from_utf8_lossy(&o.stdout).into_owned();
        for shown in [
            "--verify",
            "--connections",
            "--daily-limit-mb",
            "--no-progress",
            "--db",
        ] {
            assert!(
                help.contains(shown),
                "{command}: {shown} missing from:\n{help}"
            );
        }
        for hidden in ["--seed", "--chunk", "--fake-gmail"] {
            assert!(
                !help.contains(hidden),
                "{command}: {hidden} leaked into:\n{help}"
            );
        }
    }
    let sync_help = String::from_utf8_lossy(&run(&["sync", "--help"]).stdout).into_owned();
    assert!(!sync_help.contains("--restart"), "{sync_help}");
    let top = String::from_utf8_lossy(&run(&["--help"]).stdout).into_owned();
    assert!(top.contains("sync"), "{top}");
}

mod fake {
    use super::{code, stderr};
    use crate::support::{Harness, err_code, ok_json};
    use whosmailing_fake_imap::{FakeAccount, FakeConfig, Locale, MessageLayout, Profile};

    const EMAIL: &str = "me@gmail.com";
    const MESSAGES: u32 = 600;
    /// Flags that keep a test run small and fast.
    const SMALL: [&str; 6] = ["--chunk", "50", "--seed", "7", "--no-progress", "--json"];

    fn logged_in() -> Harness {
        let account = FakeAccount::with_profile(EMAIL, Locale::Fr, Profile::Standard)
            .with_scan_layout(MessageLayout::new(MESSAGES, MESSAGES + MESSAGES / 2));
        let h = Harness::start(FakeConfig::default().locale(Locale::Fr).account(account));
        let o = h.login(EMAIL, &["--json"]);
        assert_eq!(code(&o), 0, "{}", stderr(&o));
        h
    }

    fn finish(h: &Harness) {
        h.gmail().assert_read_only();
        h.gmail().assert_no_password_login();
    }

    fn args<'a>(command: &'a str, extra: &[&'a str]) -> Vec<&'a str> {
        let mut v = vec![command];
        v.extend(SMALL);
        v.extend(extra);
        v
    }

    #[test]
    fn sync_on_a_never_scanned_database_is_refused_with_exit_8() {
        let h = logged_in();
        let o = h.run(&args("sync", &[]));
        assert_eq!(code(&o), 8, "{}", stderr(&o));
        assert_eq!(err_code(&o), "scanRefused");
        assert!(o.stdout.is_empty());
        assert!(stderr(&o).contains("whosmailing scan"), "{}", stderr(&o));
        // Nothing downloaded beyond the control connection: no row, no chunk.
        let s = ok_json(&h.run(&["scan", "status", "--json"]));
        assert_eq!(s["summary"], serde_json::Value::Null);
        finish(&h);
    }

    #[test]
    fn sync_after_a_complete_scan_is_up_to_date_and_exits_0() {
        let h = logged_in();
        ok_json(&h.run(&args("scan", &[])));
        let v = ok_json(&h.run(&args("sync", &[])));
        let status = &v["report"]["status"];
        assert_eq!(status["phase"], "done");
        assert_eq!(status["kind"], "sync");
        assert_eq!(status["sync"]["upToDate"], true);
        assert_eq!(status["sync"]["complete"], true);
        assert_eq!(status["messagesTotal"], serde_json::Value::Null);
        assert_eq!(v["report"]["summary"]["messages"], MESSAGES);
        assert!(v["report"]["summary"]["lastSyncAt"].is_i64());
        assert!(v["durationMs"].is_u64());
        let s = ok_json(&h.run(&["scan", "status", "--json"]));
        assert!(s["summary"]["lastSyncAt"].is_i64());
        finish(&h);
    }

    #[test]
    fn scan_on_a_complete_database_syncs_and_verify_forces_the_search() {
        let h = logged_in();
        ok_json(&h.run(&args("scan", &[])));
        let v = ok_json(&h.run(&args("scan", &[])));
        assert_eq!(v["report"]["status"]["kind"], "sync");
        let v = ok_json(&h.run(&args("scan", &["--verify"])));
        assert_eq!(v["report"]["status"]["kind"], "sync");
        assert_eq!(v["report"]["status"]["sync"]["complete"], true);
        assert_eq!(v["report"]["status"]["sync"]["removed"], 0);
        let v = ok_json(&h.run(&args("sync", &["--verify"])));
        assert_eq!(v["report"]["status"]["sync"]["upToDate"], false);
        finish(&h);
    }

    #[test]
    fn the_human_sync_report_names_the_kind_and_the_counts() {
        let h = logged_in();
        ok_json(&h.run(&args("scan", &[])));
        let o = h.run(&["sync", "--no-progress"]);
        assert_eq!(code(&o), 0, "{}", stderr(&o));
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        assert!(out.contains("sync      done"), "{out}");
        assert!(
            out.contains("0 new, 0 updated, 0 removed, 0 recovered"),
            "{out}"
        );
        assert!(out.contains("up to date"), "{out}");
        finish(&h);
    }

    #[test]
    fn a_database_locked_by_another_run_is_busy_with_exit_3() {
        let h = logged_in();
        ok_json(&h.run(&args("scan", &[])));
        let lock = whosmailing_store::DbLock::acquire(&h.db).expect("take the lock");
        let o = h.run(&args("sync", &[]));
        assert_eq!(code(&o), 3, "{}", stderr(&o));
        assert_eq!(err_code(&o), "busy");
        drop(lock);
        finish(&h);
    }
}
