//! QA step 4, CLI: `whosmailing scan` and `whosmailing scan status` against the fake Gmail, written from spec 04
//! sections 9 and 16. The developer suite (`scan_cli.rs`) proves the nominal exits; this one attacks the wire
//! contract (exact JSON keys, one document on stdout, progress events on stderr), selectors with two accounts,
//! the exit code 9 on every kind of incomplete scan, the lock between processes, and a hostile database.
//!
//! Gated on the cargo feature `fake-endpoints` (the hidden `--fake-gmail` flag exists only in that build). Every
//! test ends with the fake's `assert_read_only` and `assert_no_password_login`. Paths have a space and are
//! separate arguments, never a shell string.

#![cfg(feature = "fake-endpoints")]

mod support;

use std::collections::BTreeSet;
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;
use support::{CHILD_TIMEOUT, Harness, code, err_code, ok_json};
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, Fault, Locale, MessageLayout, PoisonKind, Profile,
};
use whosmailing_store::{DbLock, Store};

const EMAIL: &str = "me@gmail.com";
const OTHER: &str = "other@gmail.com";
const MESSAGES: u32 = 600;

fn account(email: &str, messages: u32, seed: u64) -> FakeAccount {
    FakeAccount::with_profile(email, Locale::Fr, Profile::Standard)
        .with_scan_layout(MessageLayout::new(messages, messages + messages / 2).seed(seed))
}

fn logged_in(accounts: &[(&str, u32)]) -> Harness {
    let mut cfg = FakeConfig::default().locale(Locale::Fr);
    for (i, (email, n)) in accounts.iter().enumerate() {
        cfg = cfg.account(account(email, *n, 10 + i as u64));
    }
    let h = Harness::start(cfg);
    for (email, _) in accounts {
        let o = h.login(email, &["--json"]);
        assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    }
    h
}

fn finish(h: &Harness) {
    h.gmail().assert_read_only();
    h.gmail().assert_no_password_login();
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

const SMALL: [&str; 6] = ["--chunk", "50", "--seed", "7", "--no-progress", "--json"];

fn keys(v: &Value) -> BTreeSet<String> {
    v.as_object().expect("an object").keys().cloned().collect()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| (*s).to_owned()).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// The wire contract (spec 9.1, 9.2, 8.1)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_json_report_has_exactly_the_documented_shape_and_stdout_is_one_document() {
    let h = logged_in(&[(EMAIL, MESSAGES)]);
    let mut args = vec!["scan"];
    args.extend(SMALL);
    let o = h.run(&args);
    let v = ok_json(&o);
    assert_eq!(
        keys(&v),
        set(&["report", "database", "peakRssBytes", "durationMs"])
    );
    assert_eq!(keys(&v["report"]), set(&["status", "summary"]));
    assert_eq!(
        keys(&v["report"]["status"]),
        set(&[
            "phase",
            "accountId",
            "elapsedSecs",
            "messagesTotal",
            "messagesDone",
            "percent",
            "chunksTotal",
            "chunksDone",
            "chunksFailed",
            "bytesDownloaded",
            "bytesToday",
            "dailyLimitBytes",
            "messagesPerSec",
            "etaSecs",
            "connectionsActive",
            "connectionsTarget",
            "throttledForSecs",
            "resumed",
            "restarted",
            "skippedMessages",
            "droppedLabels",
            "stopReason",
            "error",
            // Step 5 (spec 05 section 9).
            "kind",
            "revision",
            "sync",
            // Step 6 (spec 06 section 10).
            "attachments",
            // Step 7 (spec 07 section 9).
            "trash",
        ])
    );
    assert_eq!(
        keys(&v["report"]["summary"]),
        set(&[
            "messages",
            "complete",
            "lastScanAt",
            "lastSyncAt",
            "attachmentsDoneAt",
            "chunksPending",
            "chunksFailed",
            // Step 7 (spec 07 section 9).
            "trash"
        ])
    );
    // One JSON document, a trailing newline, UTF-8, no ANSI escape.
    let text = String::from_utf8(o.stdout.clone()).expect("UTF-8");
    assert!(text.ends_with('\n'), "{text:?}");
    assert!(!text.contains('\u{1b}'));
    let status = &v["report"]["status"];
    assert_eq!(status["percent"], 100);
    assert_eq!(status["messagesTotal"], MESSAGES);
    assert!(
        status["connectionsActive"].as_u64().is_some_and(|n| n == 0),
        "no connection left open at the end"
    );
    assert_eq!(status["accountId"], 1);
    assert!(v["peakRssBytes"].is_u64() || v["peakRssBytes"].is_null());
    // Integers only on the wire.
    fn no_float(v: &Value) {
        match v {
            Value::Number(n) => assert!(!n.is_f64(), "a float on the wire: {n}"),
            Value::Array(a) => a.iter().for_each(no_float),
            Value::Object(o) => o.values().for_each(no_float),
            _ => {}
        }
    }
    no_float(&v);
    // No token, no server string, no mailbox name in the report.
    for needle in [
        concat!("ya", "29."),
        "1//",
        "Bearer",
        "Tous les messages",
        "All Mail",
        concat!("imap.", "gmail.com"),
    ] {
        assert!(!text.contains(needle), "{needle}: {text}");
    }
    finish(&h);
}

#[test]
fn scan_status_has_exactly_the_documented_shape_before_and_after_a_scan() {
    let h = logged_in(&[(EMAIL, MESSAGES)]);
    let before = ok_json(&h.run(&["scan", "status", "--json"]));
    assert_eq!(
        keys(&before),
        set(&["account", "summary", "bytesToday", "dailyLimitBytes"])
    );
    assert_eq!(before["summary"], Value::Null);
    let mut args = vec!["scan"];
    args.extend(SMALL);
    ok_json(&h.run(&args));
    let after = ok_json(&h.run(&["scan", "status", "--json"]));
    assert_eq!(
        keys(&after),
        set(&["account", "summary", "bytesToday", "dailyLimitBytes"])
    );
    assert_eq!(
        keys(&after["summary"]),
        set(&[
            "messages",
            "complete",
            "lastScanAt",
            "lastSyncAt",
            "attachmentsDoneAt",
            "chunksPending",
            "chunksFailed",
            // Step 7 (spec 07 section 9).
            "trash"
        ])
    );
    assert_eq!(after["summary"]["messages"], MESSAGES);
    assert_eq!(after["dailyLimitBytes"], 2_500_000_000_u64);
    finish(&h);
}

#[test]
fn scan_status_needs_no_network_and_no_lock() {
    let mut h = logged_in(&[(EMAIL, MESSAGES)]);
    let mut args = vec!["scan"];
    args.extend(SMALL);
    ok_json(&h.run(&args));
    let connections = h.gmail().imap_connections();
    // Another run holds the lock and the fake is gone: the status still answers.
    let lock = DbLock::acquire(&h.db).expect("lock");
    h.stop_gmail();
    let o = h
        .command(&["scan", "status", "--json"], true)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let v = ok_json(&o);
    assert_eq!(v["summary"]["complete"], true);
    drop(lock);
    let _ = connections;
}

#[test]
fn json_progress_events_go_to_stderr_one_per_line_and_stdout_stays_one_document() {
    let h = logged_in(&[(EMAIL, 900)]);
    // About 4 s: one connection, 18 chunks of 50 messages, a delay on each FETCH.
    h.gmail().set_faults(vec![Fault::FetchDelay(250)]);
    let o = h.run(&[
        "scan",
        "--chunk",
        "50",
        "--seed",
        "7",
        "--connections",
        "1",
        "--json",
    ]);
    let v = ok_json(&o);
    assert_eq!(v["report"]["status"]["phase"], "done");
    let err = stderr(&o);
    let events: Vec<Value> = err
        .lines()
        .filter(|l| l.starts_with('{'))
        .map(|l| {
            serde_json::from_str(l)
                .unwrap_or_else(|e| panic!("a stderr line is not JSON ({e}): {l}"))
        })
        .collect();
    assert!(
        !events.is_empty(),
        "a 4 s scan prints at least one progress event every 2 s: {err}"
    );
    let mut last_done = 0;
    for e in &events {
        assert_eq!(e["event"], "scanProgress", "{e}");
        assert_eq!(keys(e), set(&["event", "status"]));
        let st = &e["status"];
        assert!(
            st["percent"].as_u64().unwrap() <= 99,
            "a progress event is a running scan: {st}"
        );
        let done = st["messagesDone"].as_u64().unwrap();
        assert!(done >= last_done, "progress never goes backwards");
        last_done = done;
    }
    assert!(
        err.lines()
            .all(|l| l.starts_with('{') || l.trim().is_empty()),
        "with --json, stderr holds only JSON lines: {err}"
    );
    h.gmail().set_faults(Vec::new());
    finish(&h);
}

#[test]
fn human_progress_lines_say_estimate_only_while_running_and_stdout_has_the_final_report() {
    let h = logged_in(&[(EMAIL, 900)]);
    h.gmail().set_faults(vec![Fault::FetchDelay(250)]);
    let o = h.run(&["scan", "--chunk", "50", "--seed", "7", "--connections", "1"]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let err = stderr(&o);
    let progress: Vec<&str> = err
        .lines()
        .filter(|l| l.trim_start().starts_with("scan"))
        .collect();
    assert!(!progress.is_empty(), "no progress line in {err:?}");
    for line in &progress {
        assert!(line.contains('%'), "{line}");
        assert!(
            line.to_lowercase().contains("msg/s") || line.contains("conn"),
            "{line}"
        );
    }
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(
        !out.contains("estimate"),
        "the final report is exact: {out}"
    );
    for needle in ["done", "900", "failed", "skipped"] {
        assert!(
            out.to_lowercase().contains(needle),
            "the human report lacks {needle:?}: {out}"
        );
    }
    assert!(!out.contains('\u{1b}'));
    h.gmail().set_faults(Vec::new());
    finish(&h);
}

// ---------------------------------------------------------------------------------------------------------------
// Exit codes
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_done_scan_with_a_failed_chunk_exits_9_prints_the_report_and_the_rerun_exits_0() {
    let h = logged_in(&[(EMAIL, MESSAGES)]);
    let uids = h.gmail().existing_uids("[Gmail]/Tous les messages");
    h.gmail().set_faults(vec![Fault::PoisonUid {
        uid: uids[300],
        kind: PoisonKind::OversizeLiteral,
    }]);
    let mut args = vec!["scan"];
    args.extend(SMALL);
    let o = h.run(&args);
    assert_eq!(code(&o), 9, "{}", stderr(&o));
    let v: Value =
        serde_json::from_slice(&o.stdout).expect("the report is on stdout even at exit 9");
    assert_eq!(v["report"]["status"]["phase"], "done");
    assert_eq!(v["report"]["status"]["chunksFailed"], 1);
    assert_eq!(v["report"]["summary"]["complete"], false);
    assert_eq!(v["report"]["summary"]["lastScanAt"], Value::Null);
    assert_eq!(err_code(&o), "scanIncomplete");
    // `scan status` tells the same, locally.
    let s = ok_json(&h.run(&["scan", "status", "--json"]));
    assert_eq!(s["summary"]["chunksFailed"], 1);
    assert_eq!(s["summary"]["complete"], false);
    // Fault gone: the same command retries the failed chunk and exits 0.
    h.gmail().set_faults(Vec::new());
    let again = ok_json(&h.run(&args));
    assert_eq!(again["report"]["status"]["messagesDone"], MESSAGES);
    assert_eq!(again["report"]["summary"]["complete"], true);
    finish(&h);
}

#[test]
fn a_rerun_of_a_complete_scan_exits_0_with_nothing_downloaded_and_a_restart_downloads_again() {
    let h = logged_in(&[(EMAIL, MESSAGES)]);
    let mut args = vec!["scan"];
    args.extend(SMALL);
    ok_json(&h.run(&args));
    let fetches = h.gmail().fetch_log().len();
    let again = ok_json(&h.run(&args));
    // Since step 5 a complete scan is followed by a sync (spec 05 D1): nothing changed, so it is up to date.
    let status = &again["report"]["status"];
    assert_eq!(status["kind"], "sync");
    assert_eq!(status["phase"], "done");
    assert_eq!(status["sync"]["upToDate"], true);
    assert_eq!(status["sync"]["complete"], true);
    assert_eq!(status["messagesDone"], 0);
    assert!(
        status["bytesDownloaded"]
            .as_u64()
            .is_some_and(|b| b < 16_384),
        "an up-to-date sync downloads almost nothing: {status}"
    );
    assert_eq!(h.gmail().fetch_log().len(), fetches, "nothing fetched");
    let mut restart = args.clone();
    restart.push("--restart");
    let v = ok_json(&h.run(&restart));
    assert_eq!(v["report"]["status"]["resumed"], false);
    assert_eq!(
        v["report"]["status"]["restarted"], false,
        "--restart is not a UIDVALIDITY reset"
    );
    assert!(h.gmail().fetch_log().len() >= 2 * fetches);
    finish(&h);
}

#[test]
fn a_uidvalidity_change_between_two_cli_runs_is_announced_and_resets() {
    let h = logged_in(&[(EMAIL, MESSAGES)]);
    let mut args = vec!["scan"];
    args.extend(SMALL);
    ok_json(&h.run(&args));
    h.gmail().set_faults(vec![Fault::UidValidityChange {
        after_examines: 0,
        new_value: 4_242,
    }]);
    let v = ok_json(&h.run(&args));
    assert_eq!(v["report"]["status"]["restarted"], true);
    assert_eq!(v["report"]["status"]["resumed"], false);
    assert_eq!(v["report"]["status"]["messagesDone"], MESSAGES);
    h.gmail().set_faults(Vec::new());
    finish(&h);
}

#[test]
fn a_hostile_exists_ends_with_exit_8_and_no_panic_message() {
    let h = logged_in(&[(EMAIL, MESSAGES)]);
    h.gmail().set_faults(vec![Fault::ExistsLie {
        reported: 10_000_001,
    }]);
    let mut args = vec!["scan"];
    args.extend(SMALL);
    let o = h.run(&args);
    assert_eq!(code(&o), 8, "{}", stderr(&o));
    assert_eq!(err_code(&o), "scanRefused");
    assert!(!stderr(&o).contains("panicked"), "{}", stderr(&o));
    assert!(o.stdout.is_empty());
    h.gmail().set_faults(Vec::new());
    finish(&h);
}

#[test]
fn a_lying_low_exists_fails_with_exit_8_and_the_progress_is_saved() {
    let h = logged_in(&[(EMAIL, 3_000)]);
    h.gmail()
        .set_faults(vec![Fault::ExistsLie { reported: 10 }]);
    let mut args = vec!["scan"];
    args.extend(SMALL);
    let o = h.run(&args);
    assert_eq!(code(&o), 8, "{}", stderr(&o));
    assert_eq!(err_code(&o), "imapProtocol");
    h.gmail().set_faults(Vec::new());
    let s = ok_json(&h.run(&["scan", "status", "--json"]));
    assert_eq!(s["summary"]["complete"], false);
    let v = ok_json(&h.run(&args));
    assert_eq!(v["report"]["status"]["messagesDone"], 3_000);
    finish(&h);
}

// ---------------------------------------------------------------------------------------------------------------
// Selectors
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn with_two_accounts_a_missing_selector_is_refused_and_nothing_is_fetched() {
    let h = logged_in(&[(EMAIL, 300), (OTHER, 200)]);
    let before = std::fs::read(&h.db).unwrap();
    let mut args = vec!["scan"];
    args.extend(SMALL);
    let o = h.run(&args);
    assert_ne!(
        code(&o),
        0,
        "two accounts and no --email/--account must not guess"
    );
    assert!(
        o.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&o.stdout)
    );
    assert!(
        h.gmail().fetch_log().is_empty(),
        "nothing was fetched for a guessed account"
    );
    let _ = before;
    // Each selector works and scans only its own account.
    let mut a = vec!["scan", "--email", OTHER];
    a.extend(SMALL);
    let v = ok_json(&h.run(&a));
    assert_eq!(v["report"]["status"]["messagesDone"], 200);
    assert_eq!(v["report"]["status"]["accountId"], 2);
    let mut b = vec!["scan", "--account", "1"];
    b.extend(SMALL);
    let v = ok_json(&h.run(&b));
    assert_eq!(v["report"]["status"]["messagesDone"], 300);
    assert_eq!(v["report"]["status"]["accountId"], 1);
    let s = ok_json(&h.run(&["scan", "status", "--email", EMAIL, "--json"]));
    assert_eq!(s["summary"]["messages"], 300);
    let s = ok_json(&h.run(&["scan", "status", "--account", "2", "--json"]));
    assert_eq!(s["summary"]["messages"], 200);
    finish(&h);
}

#[test]
fn unknown_or_malformed_selectors_are_clean_errors() {
    let h = logged_in(&[(EMAIL, 100)]);
    for sel in [
        &["--account", "99"][..],
        &["--account", "0"],
        &["--email", "nobody@gmail.com"],
        &["--email", "ME@GMAIL.COM", "--account", "1"],
        &["--email", "not an address"],
        &["--email", ""],
        &["--account", "-1"],
        &["--account", "4294967296"],
    ] {
        let mut args = vec!["scan"];
        args.extend_from_slice(sel);
        args.extend(SMALL);
        let o = h.run(&args);
        assert!(
            [2, 3].contains(&code(&o)),
            "{sel:?}: exit {} {}",
            code(&o),
            stderr(&o)
        );
        assert!(!stderr(&o).contains("panicked"), "{sel:?}: {}", stderr(&o));
        assert!(o.stdout.is_empty(), "{sel:?}");
    }
    assert!(h.gmail().fetch_log().is_empty());
    finish(&h);
}

#[test]
fn the_email_selector_is_case_insensitive_like_the_login() {
    let h = logged_in(&[(EMAIL, 100)]);
    let mut args = vec!["scan", "--email", "ME@Gmail.COM"];
    args.extend(SMALL);
    let o = h.run(&args);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    finish(&h);
}

// ---------------------------------------------------------------------------------------------------------------
// Processes at the same time, and a database that is not what it should be
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_second_scan_process_gets_busy_while_the_first_runs_and_the_first_is_untouched() {
    let h = logged_in(&[(EMAIL, 900)]);
    h.gmail().set_faults(vec![Fault::FetchDelay(200)]);
    let mut first = h.command(
        &[
            "scan",
            "--chunk",
            "50",
            "--seed",
            "7",
            "--connections",
            "1",
            "--json",
            "--no-progress",
        ],
        true,
    );
    first
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = first.spawn().expect("spawn");
    // Wait until the first process is really scanning (it has sent a FETCH, so it holds the lock).
    let t0 = Instant::now();
    while h.gmail().fetch_log().is_empty() {
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "the first scan never fetched"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut args = vec!["scan"];
    args.extend(SMALL);
    for _ in 0..3 {
        let o = h.run(&args);
        assert_eq!(code(&o), 3, "{}", stderr(&o));
        assert_eq!(err_code(&o), "busy");
        assert!(o.stdout.is_empty());
    }
    // A `demo generate --force` on the same file must also refuse (I13: every long writer shares the lock).
    let demo = std::process::Command::new(env!("CARGO_BIN_EXE_whosmailing"))
        .args(["demo", "generate", "--count", "100", "--force", "--db"])
        .arg(&h.db)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        code(&demo),
        3,
        "demo generate must not replace a database that a scan is writing: {}",
        stderr(&demo)
    );
    let o = child.wait_with_output().expect("wait");
    let v = ok_json(&o);
    assert_eq!(v["report"]["status"]["phase"], "done");
    assert_eq!(v["report"]["status"]["messagesDone"], 900);
    h.gmail().set_faults(Vec::new());
    // The lock is free afterwards.
    drop(DbLock::acquire(&h.db).expect("lock released at exit"));
    assert!(std::time::Instant::now().elapsed() < CHILD_TIMEOUT);
    finish(&h);
}

#[test]
fn a_database_that_holds_demo_data_refuses_the_scan_and_stays_as_it_was() {
    let h = logged_in(&[(EMAIL, 200)]);
    // Mark the database as holding demo data, the way `demo generate` does.
    {
        let mut store = Store::open(&h.db).unwrap();
        store.set_meta("demo_seed", "42").unwrap();
    }
    let mut args = vec!["scan"];
    args.extend(SMALL);
    let o = h.run(&args);
    assert_eq!(code(&o), 8, "{}", stderr(&o));
    assert_eq!(err_code(&o), "scanRefused");
    // The CLI error document carries code, exitCode and message (no `details`): the reason is in the text.
    assert!(stderr(&o).to_lowercase().contains("demo"), "{}", stderr(&o));
    assert!(h.gmail().fetch_log().is_empty());
    let store = Store::open_read_only(&h.db).unwrap();
    assert_eq!(
        store.message_count().unwrap(),
        0,
        "no demo and no scanned row was added"
    );
    finish(&h);
}

#[test]
fn a_scan_never_leaves_a_stray_file_beside_the_database() {
    let h = logged_in(&[(EMAIL, 300)]);
    let mut args = vec!["scan"];
    args.extend(SMALL);
    ok_json(&h.run(&args));
    ok_json(&h.run(&args));
    let names: BTreeSet<String> = std::fs::read_dir(&h.dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    for name in &names {
        let ok = name.starts_with("accounts.db")
            || name == "fake gmail.json"
            || name.starts_with("fake gmail.json.");
        assert!(
            ok,
            "unexpected file {name:?} beside the database: {names:?}"
        );
    }
    // The WAL was checkpointed and truncated at the end (spec 6.7).
    let wal = h.dir.join("accounts.db-wal");
    assert!(
        !wal.exists() || std::fs::metadata(&wal).unwrap().len() == 0,
        "the WAL was left behind"
    );
    finish(&h);
}

#[cfg(unix)]
#[test]
fn a_read_only_database_file_is_a_clean_error_not_a_panic() {
    use std::os::unix::fs::PermissionsExt;
    let h = logged_in(&[(EMAIL, 100)]);
    let mut perms = std::fs::metadata(&h.db).unwrap().permissions();
    perms.set_mode(0o400);
    std::fs::set_permissions(&h.db, perms).unwrap();
    let mut args = vec!["scan"];
    args.extend(SMALL);
    let o = h.run(&args);
    assert!(!stderr(&o).contains("panicked"), "{}", stderr(&o));
    assert_ne!(code(&o), 0);
    finish(&h);
}

#[test]
fn a_garbage_database_file_is_a_clean_error_and_stays_byte_identical() {
    let h = logged_in(&[(EMAIL, 100)]);
    let junk = h.dir.join("junk.db");
    std::fs::write(&junk, b"this is not a database, it is text\n".repeat(200)).unwrap();
    let before = std::fs::read(&junk).unwrap();
    for args in [vec!["scan"], vec!["scan", "status"]] {
        let o = std::process::Command::new(env!("CARGO_BIN_EXE_whosmailing"))
            .args(&args)
            .arg("--db")
            .arg(&junk)
            .arg("--fake-gmail")
            .arg(&h.conn)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(code(&o), 3, "{args:?}: {}", stderr(&o));
        assert!(!stderr(&o).contains("panicked"));
    }
    assert_eq!(
        std::fs::read(&junk).unwrap(),
        before,
        "a refused file stays byte-identical"
    );
    assert!(h.gmail().fetch_log().is_empty());
    finish(&h);
}

#[test]
fn a_scan_that_cannot_reach_gmail_is_exit_7_and_keeps_the_database() {
    let mut h = logged_in(&[(EMAIL, 300)]);
    let before = {
        let store = Store::open_read_only(&h.db).unwrap();
        store.list_accounts().unwrap().len()
    };
    h.stop_gmail();
    let mut args = vec!["scan"];
    args.extend(SMALL);
    let o = h.run(&args);
    assert!([6, 7].contains(&code(&o)), "{}", stderr(&o));
    assert!(!stderr(&o).contains("panicked"));
    let store = Store::open_read_only(&h.db).unwrap();
    assert_eq!(store.list_accounts().unwrap().len(), before);
    assert_eq!(store.message_count().unwrap(), 0);
}
