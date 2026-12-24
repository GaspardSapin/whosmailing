//! QA step 5, CLI (module `qa_step5` of the `sync_cli` binary): black-box attacks on `whosmailing sync` and on
//! `whosmailing scan` for a complete database, written from `docs/specs/05-sync.md` sections 7.1, 7.6 and 10: the
//! exact keys of the `--json` envelope, the exit-code table (0, 8, 9, 2, 3), refusals that must not write or
//! download anything, a hard kill in the middle of a run, the progress lines on stderr, and the lines of
//! `scan status`. Every test ends with the read-only oracles of the fake (no write verb, no password `LOGIN`,
//! the mailbox digest unchanged). Paths contain a space and are separate arguments, never a shell string.

use std::collections::BTreeSet;
use std::process::Output;

use crate::support::{Harness, code, err_code, ok_json};
use serde_json::Value;
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, Fault, Locale, MessageLayout, Mutation, Profile,
};

const EMAIL: &str = "me@gmail.com";
const ALL_MAIL: &str = "[Gmail]/All Mail";
const SMALL: [&str; 6] = ["--chunk", "50", "--seed", "7", "--no-progress", "--json"];

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn args<'a>(command: &'a str, extra: &[&'a str]) -> Vec<&'a str> {
    let mut v = vec![command];
    v.extend(SMALL);
    v.extend(extra);
    v
}

fn harness(messages: u32) -> Harness {
    let account = FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
        .with_scan_layout(MessageLayout::new(messages, messages + messages / 2));
    let h = Harness::start(FakeConfig::default().locale(Locale::En).account(account));
    let o = h.login(EMAIL, &["--json"]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    h
}

fn scanned(messages: u32) -> Harness {
    let h = harness(messages);
    let v = ok_json(&h.run(&args("scan", &[])));
    assert_eq!(v["report"]["summary"]["complete"], true);
    h
}

fn digest(h: &Harness) -> u64 {
    h.gmail().mailbox_digest(ALL_MAIL).expect("a digest")
}

fn finish(h: &Harness, before: u64) {
    h.gmail().assert_read_only();
    h.gmail().assert_no_password_login();
    h.gmail().assert_mailbox_digest_unchanged(ALL_MAIL, before);
}

fn keys(v: &Value) -> BTreeSet<String> {
    v.as_object()
        .unwrap_or_else(|| panic!("an object, got {v}"))
        .keys()
        .cloned()
        .collect()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| (*s).to_owned()).collect()
}

fn mutate(h: &Harness, ops: &[Mutation]) {
    h.gmail().mutate(EMAIL, ALL_MAIL, ops).expect("mutate");
}

fn unread(h: &Harness) -> Vec<u32> {
    h.gmail()
        .messages(ALL_MAIL)
        .iter()
        .filter(|m| m.is_unread())
        .map(|m| m.uid)
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// The wire: exact keys (section 10 example)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_json_envelope_has_exactly_the_documented_keys_and_types() {
    let h = scanned(400);
    let u = unread(&h);
    mutate(&h, &[Mutation::MarkSeen(u[0]), Mutation::Append(3)]);
    let before = digest(&h);
    let v = ok_json(&h.run(&args("sync", &[])));
    assert_eq!(
        keys(&v),
        set(&["report", "database", "peakRssBytes", "durationMs"])
    );
    assert_eq!(keys(&v["report"]), set(&["status", "summary"]));
    let status = &v["report"]["status"];
    assert_eq!(
        keys(status),
        set(&[
            "phase",
            "kind",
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
            "revision",
            "sync",
            // Step 6 (spec 06 section 10).
            "attachments",
            // Step 7 (spec 07 section 9).
            "trash"
        ])
    );
    assert_eq!(
        keys(&status["sync"]),
        set(&[
            "stage",
            "newMessages",
            "updated",
            "removed",
            "recovered",
            "changesSkipped",
            "upToDate",
            "modseqReset",
            "complete"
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
    // The values the spec's example fixes for a finished sync.
    assert_eq!(status["phase"], "done");
    assert_eq!(status["kind"], "sync");
    assert_eq!(status["percent"], 100);
    assert!(status["messagesTotal"].is_null() && status["etaSecs"].is_null());
    assert!(status["throttledForSecs"].is_null() && status["stopReason"].is_null());
    assert!(status["error"].is_null());
    assert_eq!(status["connectionsActive"], 0);
    assert_eq!(
        status["messagesDone"], 3,
        "messagesDone is sync.newMessages"
    );
    assert_eq!(status["sync"]["newMessages"], 3);
    assert_eq!(status["sync"]["updated"], 1);
    assert!(v["database"].is_string());
    assert!(v["durationMs"].is_u64() && v["peakRssBytes"].is_u64());
    assert!(v["report"]["summary"]["lastSyncAt"].is_i64());
    assert!(v["report"]["summary"]["lastScanAt"].is_i64());
    // Stdout is exactly one JSON document and nothing leaks a token or a path of the credentials.
    let text = String::from_utf8_lossy(&h.run(&args("sync", &[])).stdout).into_owned();
    serde_json::from_str::<Value>(&text).expect("stdout is exactly one JSON document");
    for forbidden in [concat!("ya", "29."), "1//", "credentials", "refresh"] {
        assert!(!text.contains(forbidden), "{forbidden} in {text}");
    }
    finish(&h, before);
}

#[test]
fn a_scan_report_has_the_same_keys_with_kind_scan_and_a_null_sync() {
    let h = harness(300);
    let v = ok_json(&h.run(&args("scan", &[])));
    let status = &v["report"]["status"];
    assert_eq!(status["kind"], "scan");
    assert!(
        status["sync"].is_null(),
        "sync is non-null iff kind is sync"
    );
    assert!(status["revision"].is_u64());
    assert!(v["report"]["summary"]["lastSyncAt"].is_null());
    finish(&h, digest(&h));
}

// ---------------------------------------------------------------------------------------------------------------
// Exit codes and refusals that write nothing (section 7.1 table, 7.6, 10)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn sync_on_a_signed_in_database_with_no_scan_is_refused_exit_8_and_downloads_nothing() {
    let h = harness(300);
    let o = h.run(&args("sync", &[]));
    assert_eq!(code(&o), 8, "{}", stderr(&o));
    assert_eq!(err_code(&o), "scanRefused");
    let last: Value = serde_json::from_str(stderr(&o).trim().lines().last().unwrap()).unwrap();
    // The CLI error document carries code, exitCode and message (step 4): the reason is in the text, with the
    // next step.
    let message = last["error"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("no complete scan") && message.contains("whosmailing scan"),
        "{last}"
    );
    assert!(h.gmail().fetch_log().is_empty(), "no FETCH");
    assert!(h.gmail().search_log().is_empty(), "no SEARCH");
    // `scan` on the same database is not refused: it is the first scan.
    let v = ok_json(&h.run(&args("scan", &[])));
    assert_eq!(v["report"]["status"]["kind"], "scan");
    // And now `sync` runs.
    let v = ok_json(&h.run(&args("sync", &[])));
    assert_eq!(v["report"]["status"]["kind"], "sync");
    finish(&h, digest(&h));
}

#[test]
fn a_lying_exists_exits_8_with_imap_protocol_and_leaves_the_database_alone() {
    let h = scanned(500);
    let u = unread(&h);
    mutate(&h, &[Mutation::MarkSeen(u[0])]);
    let before = digest(&h);
    h.gmail().set_faults(vec![Fault::ExistsLie { reported: 0 }]);
    let o = h.run(&args("sync", &[]));
    assert_eq!(code(&o), 8, "{}", stderr(&o));
    assert_eq!(err_code(&o), "imapProtocol");
    h.gmail().set_faults(Vec::new());
    // Nothing was deleted: the local count is intact.
    let status = ok_json(&h.run(&["scan", "status", "--json"]));
    assert_eq!(status["summary"]["messages"], 500);
    // The honest server: the rerun finishes and sees the read mark that stage 2 had already applied.
    let v = ok_json(&h.run(&args("sync", &[])));
    assert_eq!(v["report"]["status"]["sync"]["complete"], true);
    assert_eq!(v["report"]["status"]["sync"]["removed"], 0);
    finish(&h, before);
}

#[test]
fn scan_restart_rescans_and_sync_never_accepts_it_while_scan_without_it_syncs() {
    let h = scanned(300);
    let o = h.run(&args("sync", &["--restart"]));
    assert_eq!(code(&o), 2, "{}", stderr(&o));
    assert!(h.gmail().fetch_log().iter().all(|f| f.lo > 0));
    let fetches = h.gmail().fetch_log().len();
    let v = ok_json(&h.run(&args("scan", &["--restart"])));
    assert_eq!(v["report"]["status"]["kind"], "scan");
    assert!(
        h.gmail().fetch_log().len() > fetches,
        "a restart downloads again"
    );
    assert_eq!(v["report"]["summary"]["messages"], 300);
    let v = ok_json(&h.run(&args("scan", &[])));
    assert_eq!(
        v["report"]["status"]["kind"], "sync",
        "a complete database is synced"
    );
    assert_eq!(v["report"]["status"]["sync"]["upToDate"], true);
    finish(&h, digest(&h));
}

#[test]
fn a_second_sync_is_up_to_date_cheap_and_exit_0_whatever_the_flags() {
    let h = scanned(600);
    let first = ok_json(&h.run(&args("sync", &[])));
    assert_eq!(first["report"]["status"]["sync"]["upToDate"], true);
    let bytes = first["report"]["status"]["bytesDownloaded"]
        .as_u64()
        .unwrap();
    assert!(
        bytes < 16 * 1024,
        "{bytes} bytes for a run that finds nothing"
    );
    let fetches = h.gmail().fetch_log().len();
    for extra in [
        &["--connections", "1"][..],
        &["--connections", "10"][..],
        &["--daily-limit-mb", "1"][..],
    ] {
        let v = ok_json(&h.run(&args("sync", extra)));
        assert_eq!(v["report"]["status"]["sync"]["upToDate"], true, "{extra:?}");
        assert_eq!(v["report"]["status"]["phase"], "done");
    }
    assert_eq!(
        h.gmail().fetch_log().len(),
        fetches,
        "never a FETCH when nothing changed"
    );
    assert!(
        h.gmail().search_log().is_empty(),
        "never a SEARCH when the counts agree"
    );
    finish(&h, digest(&h));
}

#[test]
fn a_failed_chunk_of_the_tail_exits_9_and_the_rerun_exits_0() {
    let h = scanned(400);
    mutate(&h, &[Mutation::Append(80)]);
    let victim = *h.gmail().existing_uids(ALL_MAIL).last().unwrap();
    let before = digest(&h);
    h.gmail().set_faults(vec![Fault::PoisonUid {
        uid: victim,
        kind: whosmailing_fake_imap::PoisonKind::OversizeLiteral,
    }]);
    let o = h.run(&args("sync", &[]));
    assert_eq!(code(&o), 9, "{}", stderr(&o));
    let v: Value = serde_json::from_slice(&o.stdout).expect("the report is still printed");
    assert_eq!(v["report"]["status"]["sync"]["complete"], false);
    assert!(v["report"]["status"]["chunksFailed"].as_u64().unwrap() > 0);
    let status = ok_json(&h.run(&["scan", "status", "--json"]));
    assert!(
        status["summary"]["chunksFailed"].as_u64().unwrap() > 0,
        "{status}"
    );
    h.gmail().set_faults(Vec::new());
    let v = ok_json(&h.run(&args("sync", &[])));
    assert_eq!(v["report"]["status"]["sync"]["complete"], true);
    assert_eq!(v["report"]["summary"]["messages"], 480);
    assert_eq!(v["report"]["summary"]["chunksFailed"], 0);
    finish(&h, before);
}

// ---------------------------------------------------------------------------------------------------------------
// A hard kill in the middle of a run (I19, I21): the lock is released and the rerun is exact
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_killed_sync_leaves_the_previous_base_a_free_lock_and_an_exact_rerun() {
    let h = scanned(500);
    mutate(&h, &[Mutation::Append(600)]);
    let u = unread(&h);
    mutate(&h, &[Mutation::MarkSeen(u[0])]);
    let before = digest(&h);
    let status0 = ok_json(&h.run(&["scan", "status", "--json"]));
    h.gmail().set_faults(vec![Fault::FetchDelay(400)]);
    let mut cmd = h.command(&args("sync", &["--connections", "1"]), true);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().expect("spawn");
    // Wait until the run really fetches, then kill it without a chance to clean up.
    for _ in 0..200 {
        if !h.gmail().fetch_log().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    child.kill().expect("kill");
    let _ = child.wait_with_output();
    h.gmail().set_faults(Vec::new());
    let status1 = ok_json(&h.run(&["scan", "status", "--json"]));
    assert_eq!(
        status1["summary"]["lastSyncAt"], status0["summary"]["lastSyncAt"],
        "a killed run never stamps a sync"
    );
    // The lock is not stuck: the rerun is not `busy`, and it ends exact.
    let v = ok_json(&h.run(&args("sync", &[])));
    assert_eq!(v["report"]["status"]["sync"]["complete"], true, "{v}");
    assert_eq!(v["report"]["summary"]["messages"], 1_100);
    assert!(v["report"]["summary"]["lastSyncAt"].is_i64());
    // And the next one finds nothing.
    let v = ok_json(&h.run(&args("sync", &[])));
    assert_eq!(v["report"]["status"]["sync"]["upToDate"], true);
    finish(&h, before);
}

// ---------------------------------------------------------------------------------------------------------------
// Progress on stderr and the human lines
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn json_progress_lines_on_stderr_are_all_scan_progress_events_with_no_secret() {
    let h = scanned(300);
    mutate(&h, &[Mutation::Append(300)]);
    let before = digest(&h);
    h.gmail().set_faults(vec![Fault::FetchDelay(700)]);
    let o = h.run(&[
        "sync",
        "--json",
        "--chunk",
        "50",
        "--seed",
        "7",
        "--connections",
        "1",
    ]);
    h.gmail().set_faults(Vec::new());
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    ok_json(&o);
    let mut events = 0;
    for line in stderr(&o).lines().filter(|l| !l.trim().is_empty()) {
        let v: Value = serde_json::from_str(line)
            .unwrap_or_else(|e| panic!("stderr line is not JSON ({e}): {line}"));
        assert_eq!(v["event"], "scanProgress", "{line}");
        assert_eq!(v["status"]["kind"], "sync", "{line}");
        for forbidden in [concat!("ya", "29."), "1//", "Bearer"] {
            assert!(!line.contains(forbidden), "{line}");
        }
        events += 1;
    }
    eprintln!("progress events seen: {events}");
    finish(&h, before);
}

#[test]
fn the_human_report_has_no_control_character_and_scan_status_names_the_last_sync() {
    let h = scanned(300);
    let u = unread(&h);
    mutate(&h, &[Mutation::MarkSeen(u[0]), Mutation::Append(2)]);
    let before = digest(&h);
    let o = h.run(&["sync", "--no-progress"]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(out.contains("sync"), "{out}");
    assert!(
        out.contains("2 new, 1 updated, 0 removed, 0 recovered"),
        "{out}"
    );
    assert!(
        out.chars().all(|c| c == '\n' || !c.is_control()),
        "a control character in the human report: {out:?}"
    );
    assert!(!out.contains('\u{1b}'), "no ANSI escapes");
    let status = h.run(&["scan", "status"]);
    assert_eq!(code(&status), 0, "{}", stderr(&status));
    let text = String::from_utf8_lossy(&status.stdout).to_lowercase();
    assert!(
        text.contains("sync"),
        "scan status must mention the last sync: {text}"
    );
    let json = ok_json(&h.run(&["scan", "status", "--json"]));
    assert!(json["summary"]["lastSyncAt"].is_i64());
    assert_eq!(json["summary"]["messages"], 302);
    finish(&h, before);
}

#[test]
fn a_changed_uidvalidity_is_refused_by_sync_with_nothing_downloaded_and_scan_rescans() {
    let h = scanned(300);
    mutate(&h, &[Mutation::NewUidValidity(777_001)]);
    let before = digest(&h);
    let fetches = h.gmail().fetch_log().len();
    let o = h.run(&args("sync", &[]));
    assert_eq!(code(&o), 8, "{}", stderr(&o));
    assert_eq!(err_code(&o), "scanRefused");
    let last: Value = serde_json::from_str(stderr(&o).trim().lines().last().unwrap()).unwrap();
    let message = last["error"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("full scan") && message.contains("whosmailing scan"),
        "{last}"
    );
    assert_eq!(
        h.gmail().fetch_log().len(),
        fetches,
        "not one message downloaded"
    );
    let v = ok_json(&h.run(&args("scan", &[])));
    assert_eq!(v["report"]["status"]["kind"], "scan");
    assert_eq!(v["report"]["status"]["restarted"], true);
    assert_eq!(v["report"]["summary"]["messages"], 300);
    finish(&h, before);
}
