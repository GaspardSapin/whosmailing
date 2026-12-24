//! Black-box suite of `whosmailing scan` and `whosmailing scan status` (spec `docs/specs/04-scan.md` section 9).
//!
//! Two groups. The first needs no network and no engine: usage errors (exit 2), a missing database (exit 3, nothing
//! created), the hidden flags. The second drives the fake Gmail and is built only with the cargo feature
//! `fake-endpoints`; its tests run against the real scan engine. Every path has a space in it and is a separate
//! argument, never a shell string.

use std::path::{Path, PathBuf};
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

/// Names of the entries of the parent directory of `db` (empty when it does not exist).
fn siblings(db: &Path) -> Vec<String> {
    let Some(parent) = db.parent() else {
        return Vec::new();
    };
    match std::fs::read_dir(parent) {
        Ok(rd) => rd
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect(),
        Err(_) => Vec::new(),
    }
}

#[test]
fn scan_without_db_is_a_usage_error() {
    for args in [&["scan"][..], &["scan", "status"][..]] {
        let o = run(args);
        assert_eq!(code(&o), 2, "{args:?}: {}", stderr(&o));
        assert!(stderr(&o).contains("--db"), "{}", stderr(&o));
    }
}

#[test]
fn out_of_range_flags_are_usage_errors() {
    let (_dir, db) = tmp_db();
    let db = db.to_str().expect("utf-8 path");
    for bad in [
        ["--connections", "0"],
        ["--connections", "11"],
        ["--connections", "x"],
        ["--daily-limit-mb", "0"],
        ["--daily-limit-mb", "1000001"],
        ["--chunk", "49"],
        ["--chunk", "10001"],
        ["--seed", "-1"],
    ] {
        let o = run(&["scan", "--db", db, bad[0], bad[1]]);
        assert_eq!(code(&o), 2, "{bad:?}: {}", stderr(&o));
    }
    let o = run(&[
        "scan",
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
fn the_bounds_of_the_flags_are_accepted() {
    // Parsing succeeds; the run then fails on the missing database (exit 3), never on usage (exit 2).
    let (_dir, db) = tmp_db();
    let db = db.to_str().expect("utf-8 path");
    for ok in [
        ["--connections", "1"],
        ["--connections", "10"],
        ["--daily-limit-mb", "1"],
        ["--daily-limit-mb", "1000000"],
        ["--chunk", "50"],
        ["--chunk", "10000"],
        ["--seed", "0x2A"],
    ] {
        let o = run(&["scan", "--db", db, ok[0], ok[1]]);
        assert_ne!(code(&o), 2, "{ok:?}: {}", stderr(&o));
    }
}

#[test]
fn a_scan_never_creates_the_database() {
    let (_dir, db) = tmp_db();
    for args in [&["scan"][..], &["scan", "status"][..]] {
        let o = whosmailing()
            .args(args)
            .arg("--db")
            .arg(&db)
            .output()
            .expect("spawn whosmailing");
        assert_eq!(code(&o), 3, "{args:?}: {}", stderr(&o));
        assert!(!db.exists(), "{args:?} created {}", db.display());
        let left = siblings(&db);
        assert!(
            left.iter().all(|n| !n.starts_with("missing.db")),
            "{args:?} left {left:?} beside the database"
        );
    }
}

#[test]
fn the_json_error_of_a_failed_scan_names_its_exit_code() {
    let (_dir, db) = tmp_db();
    let o = whosmailing()
        .args(["scan", "--json", "--db"])
        .arg(&db)
        .output()
        .expect("spawn whosmailing");
    assert_eq!(code(&o), 3);
    assert!(o.stdout.is_empty(), "stdout must stay empty on failure");
    let line = stderr(&o);
    let v: serde_json::Value = serde_json::from_str(line.trim().lines().last().unwrap_or(""))
        .unwrap_or_else(|e| panic!("stderr is not JSON ({e}): {line}"));
    assert_eq!(v["error"]["exitCode"], 3);
}

#[test]
fn the_test_flags_are_hidden_from_the_help() {
    let o = run(&["scan", "--help"]);
    assert_eq!(code(&o), 0);
    let help = String::from_utf8_lossy(&o.stdout).into_owned();
    for shown in [
        "--connections",
        "--restart",
        "--daily-limit-mb",
        "--no-progress",
        "--db",
        "status",
    ] {
        assert!(help.contains(shown), "{shown} missing from:\n{help}");
    }
    for hidden in ["--seed", "--chunk", "--fake-gmail"] {
        assert!(!help.contains(hidden), "{hidden} leaked into:\n{help}");
    }
    let top = String::from_utf8_lossy(&run(&["--help"]).stdout).into_owned();
    assert!(top.contains("scan"), "{top}");
    assert!(top.contains('9'), "the exit code 9 is documented: {top}");
}

/// A default build refuses `--fake-gmail` for `scan` and `scan status` like for `auth` and `imap` (exit 2).
#[cfg(not(feature = "fake-endpoints"))]
#[test]
fn a_release_style_build_refuses_the_fake_flag() {
    let (_dir, db) = tmp_db();
    for sub in [&["scan"][..], &["scan", "status"][..]] {
        let o = whosmailing()
            .args(sub)
            .arg("--db")
            .arg(&db)
            .arg("--fake-gmail")
            .arg("nowhere.json")
            .output()
            .expect("spawn whosmailing");
        assert_eq!(code(&o), 2, "{sub:?}: {}", stderr(&o));
        assert!(stderr(&o).contains("--fake-gmail"), "{}", stderr(&o));
        assert!(!db.exists());
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Against the fake Gmail (feature `fake-endpoints`), waiting for the scan engine.
// ---------------------------------------------------------------------------------------------------------------

#[cfg(feature = "fake-endpoints")]
mod fake {
    use super::{code, stderr};
    use crate::support::{Harness, err_code, ok_json};
    use serde_json::Value;
    use whosmailing_fake_imap::{FakeAccount, FakeConfig, Locale, MessageLayout, Profile};

    const EMAIL: &str = "me@gmail.com";
    const MESSAGES: u32 = 600;
    /// Enough mail to cross 90 % of the smallest daily limit (1 MB) at about 200 bytes of headers a message.
    const BIG: u32 = 20_000;

    fn account(profile: Profile, messages: u32) -> FakeAccount {
        FakeAccount::with_profile(EMAIL, Locale::Fr, profile)
            .with_scan_layout(MessageLayout::new(messages, messages + messages / 2))
    }

    fn logged_in(profile: Profile) -> Harness {
        logged_in_with(profile, MESSAGES)
    }

    fn logged_in_with(profile: Profile, messages: u32) -> Harness {
        let h = Harness::start(
            FakeConfig::default()
                .locale(Locale::Fr)
                .account(account(profile, messages)),
        );
        let o = h.login(EMAIL, &["--json"]);
        assert_eq!(code(&o), 0, "{}", stderr(&o));
        h
    }

    fn finish(h: &Harness) {
        h.gmail().assert_read_only();
        h.gmail().assert_no_password_login();
    }

    /// Flags that keep a test scan small and fast.
    const SMALL: [&str; 6] = ["--chunk", "50", "--seed", "7", "--no-progress", "--json"];

    #[test]
    fn a_full_scan_prints_one_report_and_exits_0() {
        let h = logged_in(Profile::Standard);
        let mut args = vec!["scan"];
        args.extend(SMALL);
        let o = h.run(&args);
        let v = ok_json(&o);
        assert_eq!(v["report"]["status"]["phase"], "done");
        assert_eq!(v["report"]["status"]["messagesDone"], MESSAGES);
        assert_eq!(v["report"]["summary"]["complete"], true);
        assert_eq!(v["report"]["summary"]["messages"], MESSAGES);
        assert_eq!(v["database"].as_str(), h.db.to_str());
        assert!(v["durationMs"].is_u64());
        assert!(v.get("peakRssBytes").is_some());
        // The status command agrees, locally, and a second run has nothing left to do (exit 0).
        let s = ok_json(&h.run(&["scan", "status", "--json"]));
        assert_eq!(s["summary"]["complete"], true);
        assert!(s["bytesToday"].as_u64().is_some_and(|b| b > 0));
        assert_eq!(s["dailyLimitBytes"], 2_500_000_000_u64);
        let again = ok_json(&h.run(&args));
        assert_eq!(again["report"]["status"]["phase"], "done");
        finish(&h);
    }

    #[test]
    fn the_status_of_a_never_scanned_account_is_null() {
        let h = logged_in(Profile::Standard);
        let s = ok_json(&h.run(&["scan", "status", "--json"]));
        assert_eq!(s["summary"], Value::Null);
        assert_eq!(s["bytesToday"], 0);
        assert_eq!(s["account"]["email"], EMAIL);
        finish(&h);
    }

    #[test]
    fn a_hidden_all_mail_is_refused_with_exit_8_and_no_scan_is_recorded() {
        let h = logged_in(Profile::HiddenAll);
        let mut args = vec!["scan"];
        args.extend(SMALL);
        let o = h.run(&args);
        assert_eq!(code(&o), 8, "{}", stderr(&o));
        assert_eq!(err_code(&o), "scanRefused");
        assert!(o.stdout.is_empty());
        // The refusal records no scan: no rows, no chunk, no state. (The bytes the control connection did
        // download are counted in the daily usage since S4-3, so the file itself is not byte-identical.)
        let s = ok_json(&h.run(&["scan", "status", "--json"]));
        assert_eq!(s["summary"], Value::Null);
        finish(&h);
    }

    #[test]
    fn a_daily_budget_stop_exits_9_prints_the_report_and_resumes() {
        let h = logged_in_with(Profile::Standard, BIG);
        let mut args = vec!["scan", "--daily-limit-mb", "1"];
        args.extend(SMALL);
        let o = h.run(&args);
        assert_eq!(code(&o), 9, "{}", stderr(&o));
        let v: Value = serde_json::from_slice(&o.stdout).expect("the report is on stdout");
        assert_eq!(v["report"]["status"]["phase"], "stopped");
        assert_eq!(v["report"]["status"]["stopReason"], "dailyBudget");
        assert_eq!(err_code(&o), "scanIncomplete");
        // Rerun with the default budget: resumes, finishes, exit 0.
        let mut again = vec!["scan"];
        again.extend(SMALL);
        let v = ok_json(&h.run(&again));
        assert_eq!(v["report"]["status"]["phase"], "done");
        assert_eq!(v["report"]["status"]["resumed"], true);
        finish(&h);
    }

    #[test]
    fn restart_discards_the_stored_scan() {
        let h = logged_in(Profile::Standard);
        let mut args = vec!["scan"];
        args.extend(SMALL);
        ok_json(&h.run(&args));
        args.push("--restart");
        let v = ok_json(&h.run(&args));
        assert_eq!(v["report"]["status"]["phase"], "done");
        assert_eq!(v["report"]["status"]["resumed"], false);
        assert_eq!(v["report"]["status"]["messagesDone"], MESSAGES);
        finish(&h);
    }

    #[test]
    fn a_database_locked_by_another_run_is_busy_with_exit_3() {
        let h = logged_in(Profile::Standard);
        let lock = whosmailing_store::DbLock::acquire(&h.db).expect("take the lock");
        let mut args = vec!["scan"];
        args.extend(SMALL);
        let o = h.run(&args);
        assert_eq!(code(&o), 3, "{}", stderr(&o));
        assert_eq!(err_code(&o), "busy");
        drop(lock);
        finish(&h);
    }

    /// Regression: the human output once showed `\u{a}` between its lines, and the date had no time zone.
    #[test]
    fn human_status_and_report_have_real_newlines_and_a_utc_date() {
        let h = logged_in(Profile::Standard);
        let o = h.run(&["scan", "status"]);
        assert_eq!(code(&o), 0, "{}", stderr(&o));
        let text = String::from_utf8_lossy(&o.stdout).into_owned();
        assert_eq!(text.lines().count(), 3, "{text:?}");
        assert!(text.contains("never scanned"), "{text}");
        assert!(!text.contains("\\u{"), "{text:?}");

        let o = h.run(&["scan", "--chunk", "50", "--seed", "7", "--no-progress"]);
        assert_eq!(code(&o), 0, "{}", stderr(&o));
        let report = String::from_utf8_lossy(&o.stdout).into_owned();
        assert!(report.lines().count() >= 8, "{report:?}");
        assert!(!report.contains("\\u{"), "{report:?}");

        let o = h.run(&["scan", "status"]);
        let text = String::from_utf8_lossy(&o.stdout).into_owned();
        assert!(!text.contains("\\u{"), "{text:?}");
        let at = text.find("last scan ").expect("the date line");
        let date = &text[at + "last scan ".len()..];
        let (day, rest) = date.split_at(10);
        assert!(
            day.as_bytes()[4] == b'-' && day.as_bytes()[7] == b'-',
            "{day}"
        );
        assert!(
            rest.starts_with(" UTC"),
            "the date says its time zone: {text}"
        );
        finish(&h);
    }

    #[test]
    fn human_progress_and_report_go_to_the_right_streams() {
        let h = logged_in(Profile::Standard);
        let o = h.run(&["scan", "--chunk", "50", "--seed", "7"]);
        assert_eq!(code(&o), 0, "{}", stderr(&o));
        let out = String::from_utf8_lossy(&o.stdout);
        assert!(out.contains("scan      done"), "{out}");
        assert!(out.contains("messages  600  (100 %)"), "{out}");
        assert!(!out.contains("estimate"), "{out}");
        finish(&h);
    }

    /// Ctrl-C is a clean stop (exit 9, progress saved). Unix only: a console signal cannot be sent to a child on
    /// Windows from a test.
    #[cfg(unix)]
    #[test]
    fn ctrl_c_stops_cleanly_and_the_same_command_resumes() {
        let h = logged_in(Profile::Standard);
        let mut cmd = h.command(&["scan", "--chunk", "50", "--json", "--no-progress"], true);
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let child = cmd.spawn().expect("spawn");
        std::thread::sleep(std::time::Duration::from_millis(300));
        // The `kill` shell utility, not an FFI call (the crate denies `unsafe`).
        let sent = std::process::Command::new("kill")
            .args(["-INT", &child.id().to_string()])
            .status()
            .expect("kill");
        assert!(sent.success());
        let o = child.wait_with_output().expect("wait");
        assert!(matches!(code(&o), 0 | 9), "{}", stderr(&o));
        let again = ok_json(&h.run(&["scan", "--chunk", "50", "--json", "--no-progress"]));
        assert_eq!(again["report"]["status"]["phase"], "done");
        finish(&h);
    }
}

#[cfg(feature = "fake-endpoints")]
mod support;
