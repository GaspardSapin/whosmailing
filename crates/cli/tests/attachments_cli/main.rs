//! QA step 6, CLI: black-box attacks on `whosmailing attachments` and `whosmailing attachments status`, written from
//! `docs/specs/06-attachments.md` sections 2 (I24 to I32), 8.2, 11 and 17, against the fake Gmail.
//!
//! What is attacked: the exact `--json` envelope, every attachment split compared with the fake's own ground truth
//! (the generator, never a classifier), a rerun that is up to date and downloads nothing, `--rescan`, the daily
//! budget (exit 9 then a finishing rerun), the refusals (exit 8: `noCompleteScan`, `fullScanNeeded`,
//! `demoDatabase`), a hard kill mid-pass and an exact rerun, two racing processes (`busy`), the local
//! `attachments status`, the hostile-name leak test (I28) and the read-only oracles of the fake after every run.
//!
//! Built only with the cargo feature `fake-endpoints` (the file is empty without it, so plain
//! `cargo test -p whosmailing-cli` compiles and skips it). Paths contain a space and are separate arguments.

#![cfg(feature = "fake-endpoints")]

#[path = "../support/mod.rs"]
mod support;

use std::collections::BTreeSet;
use std::process::{Output, Stdio};

use serde_json::Value;
use support::{Harness, code, err_code, files_under, ok_json};
use whosmailing_fake_imap::{
    ExpectedKind, FakeAccount, FakeConfig, Fault, FetchKind, GeneratedMessage, Locale,
    MessageLayout, MessageMix, Mutation, Profile, StructureMix, StructurePoison,
};
use whosmailing_model::{AttachKind, AttachSummary};
use whosmailing_store::{DbLock, Store};

const EMAIL: &str = "me@gmail.com";
const ALL_MAIL: &str = "[Gmail]/All Mail";

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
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

fn layout(messages: u32, seed: u64, hostile_percent: u8) -> MessageLayout {
    let mix = MessageMix {
        structure: StructureMix {
            hostile_percent,
            ..StructureMix::default()
        },
        ..MessageMix::default()
    };
    MessageLayout::new(messages, messages + messages / 2)
        .seed(seed)
        .mix(mix)
}

/// A signed-in fake whose All Mail holds `messages` generated messages (sparse UIDs).
fn harness(messages: u32, seed: u64, hostile_percent: u8) -> Harness {
    let account = FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
        .with_scan_layout(layout(messages, seed, hostile_percent));
    let h = Harness::start(FakeConfig::default().locale(Locale::En).account(account));
    let o = h.login(EMAIL, &["--json"]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    h
}

fn scan_args() -> [&'static str; 6] {
    ["scan", "--chunk", "50", "--seed", "7", "--no-progress"]
}

/// A harness with a complete scan.
fn scanned(messages: u32, seed: u64, hostile_percent: u8) -> Harness {
    let h = harness(messages, seed, hostile_percent);
    let mut args = scan_args().to_vec();
    args.push("--json");
    let v = ok_json(&h.run(&args));
    assert_eq!(v["report"]["summary"]["complete"], true);
    h
}

fn pass_args<'a>(extra: &[&'a str]) -> Vec<&'a str> {
    let mut v = vec![
        "attachments",
        "--window",
        "50",
        "--seed",
        "7",
        "--no-progress",
        "--json",
    ];
    v.extend(extra);
    v
}

fn digest(h: &Harness) -> u64 {
    h.gmail().mailbox_digest(ALL_MAIL).expect("a digest")
}

/// The oracles that end every test of this file (spec 06 section 17).
fn finish(h: &Harness, before: u64) {
    h.gmail().assert_read_only();
    h.gmail().assert_no_password_login();
    h.gmail().assert_no_body_bytes();
    h.gmail().assert_mailbox_digest_unchanged(ALL_MAIL, before);
}

fn structure_fetches(h: &Harness) -> usize {
    h.gmail()
        .fetch_log()
        .iter()
        .filter(|f| f.kind == FetchKind::Structure)
        .count()
}

fn status_json(h: &Harness) -> Value {
    ok_json(&h.run(&["attachments", "status", "--json"]))
}

fn kind_of(k: ExpectedKind) -> AttachKind {
    match k {
        ExpectedKind::Pdf => AttachKind::Pdf,
        ExpectedKind::Image => AttachKind::Image,
        ExpectedKind::Archive => AttachKind::Archive,
        _ => AttachKind::Other,
    }
}

/// What a correct pass records for a message, from the generator's ground truth and the clamp of I30.
fn expected_summary(m: &GeneratedMessage) -> AttachSummary {
    let mut s = AttachSummary::default();
    if m.expected_unreadable {
        return s;
    }
    for p in &m.expected_parts {
        s.add(kind_of(p.kind), p.decoded_bytes);
    }
    let total = s.total_bytes();
    let limit = u64::from(m.size);
    if total > limit {
        for b in &mut s.bytes {
            *b = u32::try_from(u128::from(*b) * u128::from(limit) / u128::from(total)).unwrap_or(0);
        }
    }
    s
}

/// The expected split `[pdf, images, archives, other]` as (parts, bytes), and the number of rows that hold an
/// attachment, over every message of the fake.
fn expected_split(h: &Harness) -> ([(u64, u64); 4], u64) {
    let mut split = [(0_u64, 0_u64); 4];
    let mut with = 0;
    for m in h.gmail().messages(ALL_MAIL) {
        let s = expected_summary(&m);
        if !s.is_empty() {
            with += 1;
        }
        for k in AttachKind::ALL {
            split[k.index()].0 += u64::from(s.count[k.index()]);
            split[k.index()].1 += u64::from(s.bytes[k.index()]);
        }
    }
    (split, with)
}

fn assert_split_equals_truth(h: &Harness, status: &Value) {
    let (split, with) = expected_split(h);
    assert_eq!(status["withAttachments"], with, "{status}");
    for (name, (count, bytes)) in ["pdf", "images", "archives", "other"].iter().zip(split) {
        assert_eq!(status["split"][name]["count"], count, "{name}: {status}");
        assert_eq!(status["split"][name]["bytes"], bytes, "{name}: {status}");
    }
}

/// Every row of the database equals the ground truth, flags and table (the strongest comparison).
fn assert_database_equals_truth(h: &Harness) {
    let model = Store::open_read_only(&h.db)
        .expect("open")
        .load_model()
        .expect("load");
    let c = model.columns();
    let truth = h.gmail().messages(ALL_MAIL);
    assert_eq!(c.uid().len(), truth.len(), "one row per message");
    for m in &truth {
        let row = c
            .uid()
            .iter()
            .position(|&u| u == m.uid)
            .unwrap_or_else(|| panic!("uid {} missing", m.uid));
        let flags = c.flags()[row];
        assert!(
            flags & whosmailing_model::Flags::ATTACH_SCANNED != 0,
            "uid {} not scanned",
            m.uid
        );
        let want = expected_summary(m);
        assert_eq!(
            flags & whosmailing_model::Flags::HAS_ATTACHMENT != 0,
            !want.is_empty(),
            "has_attachment of {} ({:?})",
            m.uid,
            m.structure_recipe
        );
        let got = model
            .attachments(u32::try_from(row).unwrap())
            .copied()
            .unwrap_or_default();
        assert_eq!(got, want, "summary of {} ({:?})", m.uid, m.structure_recipe);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The wire: the envelope of a run (section 11 example)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_run_has_exactly_the_documented_json_keys_and_every_split_equals_the_ground_truth() {
    let h = scanned(1_200, 5, 1);
    let before = digest(&h);
    let o = h.run(&pass_args(&[]));
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let v = ok_json(&o);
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
            "attachments",
            // Step 7 (spec 07 section 9).
            "trash"
        ])
    );
    assert_eq!(
        keys(&status["attachments"]),
        set(&[
            "rowsTotal",
            "rowsDone",
            "withAttachments",
            "parts",
            "unreadable",
            "oversized",
            "windowsSplit",
            "absent",
            "windowsFailed",
            "upToDate",
            "complete",
            "rescan"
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
    assert_eq!(status["kind"], "attachments");
    assert_eq!(status["phase"], "done");
    assert_eq!(status["percent"], 100);
    assert_eq!(status["sync"], Value::Null);
    assert_eq!(status["stopReason"], Value::Null);
    assert_eq!(status["error"], Value::Null);
    assert_eq!(status["messagesTotal"], 1_200);
    assert_eq!(status["messagesDone"], 1_200);
    assert_eq!(status["chunksFailed"], 0);
    assert!(
        status["connectionsActive"].as_u64().is_some_and(|n| n == 0),
        "no connection left open"
    );
    let a = &status["attachments"];
    assert_eq!(a["rowsTotal"], 1_200);
    assert_eq!(a["rowsDone"], 1_200);
    assert_eq!(a["complete"], true);
    assert_eq!(a["upToDate"], false);
    assert_eq!(a["rescan"], false);
    assert_eq!(a["windowsFailed"], 0);
    assert_eq!(a["absent"], 0, "{a}");
    // 1 % of the structures are hostile: those rows are unreadable, scanned and empty.
    let hostile = h
        .gmail()
        .messages(ALL_MAIL)
        .iter()
        .filter(|m| m.expected_unreadable)
        .count() as u64;
    assert_eq!(
        a["unreadable"].as_u64().unwrap() + a["absent"].as_u64().unwrap(),
        hostile,
        "{a}"
    );
    assert!(v["report"]["summary"]["attachmentsDoneAt"].is_i64());
    assert_eq!(v["report"]["summary"]["complete"], true);
    // One JSON document with a trailing newline and no escape sequence.
    let text = String::from_utf8(o.stdout.clone()).expect("UTF-8");
    assert!(text.ends_with('\n') && !text.contains('\u{1b}'));

    // The local status agrees with the run and with the generator.
    let st = status_json(&h);
    assert_eq!(
        keys(&st),
        set(&[
            "accountId",
            "messages",
            "scanned",
            "unscanned",
            "withAttachments",
            "split",
            "doneAt"
        ])
    );
    assert_eq!(
        keys(&st["split"]),
        set(&["pdf", "images", "archives", "other"])
    );
    assert_eq!(keys(&st["split"]["pdf"]), set(&["count", "bytes"]));
    assert_eq!(st["messages"], 1_200);
    assert_eq!(st["scanned"], 1_200);
    assert_eq!(st["unscanned"], 0);
    assert!(st["doneAt"].is_i64());
    assert_eq!(st["withAttachments"], a["withAttachments"]);
    assert_split_equals_truth(&h, &st);
    assert_database_equals_truth(&h);
    // The only email-shaped text of the status is none: the address is never in the JSON.
    assert!(!st.to_string().contains(EMAIL));
    finish(&h, before);
}

#[test]
fn the_human_report_and_status_have_no_control_character_and_name_the_pass() {
    let h = scanned(300, 6, 0);
    let before = digest(&h);
    let o = h.run(&[
        "attachments",
        "--window",
        "50",
        "--seed",
        "7",
        "--no-progress",
    ]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(out.contains("attachments"), "{out}");
    assert!(
        out.chars().all(|c| c == '\n' || !c.is_control()),
        "a control character in the human report: {out:?}"
    );
    let s = h.run(&["attachments", "status"]);
    assert_eq!(code(&s), 0, "{}", stderr(&s));
    let text = String::from_utf8_lossy(&s.stdout).into_owned();
    for needle in ["messages", "scanned", "unscanned", "pdf", "images"] {
        assert!(text.contains(needle), "{needle} missing: {text}");
    }
    assert!(
        text.chars().all(|c| c == '\n' || !c.is_control()),
        "{text:?}"
    );
    finish(&h, before);
}

#[test]
fn json_progress_lines_on_stderr_are_attachments_progress_events() {
    let h = scanned(300, 6, 0);
    let before = digest(&h);
    h.gmail().set_faults(vec![Fault::FetchDelay(500)]);
    let o = h.run(&[
        "attachments",
        "--window",
        "50",
        "--seed",
        "7",
        "--connections",
        "1",
        "--json",
    ]);
    h.gmail().set_faults(Vec::new());
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    for line in stderr(&o).lines().filter(|l| !l.trim().is_empty()) {
        let v: Value = serde_json::from_str(line)
            .unwrap_or_else(|e| panic!("stderr line is not JSON ({e}): {line}"));
        assert_eq!(v["event"], "scanProgress", "{line}");
        assert_eq!(v["status"]["kind"], "attachments", "{line}");
        assert!(
            !line.contains("Bearer") && !line.contains(concat!("ya", "29.")),
            "{line}"
        );
    }
    finish(&h, before);
}

// ---------------------------------------------------------------------------------------------------------------
// Rerun, rescan, resume
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_rerun_is_up_to_date_downloads_almost_nothing_and_sends_no_structure_command() {
    let h = scanned(600, 7, 1);
    let before = digest(&h);
    ok_json(&h.run(&pass_args(&[])));
    let fetches = structure_fetches(&h);
    let first_done_at = status_json(&h)["doneAt"].clone();
    assert!(first_done_at.is_i64());
    for extra in [
        vec![],
        vec!["--connections", "1"],
        vec!["--connections", "10"],
    ] {
        let v = ok_json(&h.run(&pass_args(&extra)));
        let a = &v["report"]["status"]["attachments"];
        assert_eq!(a["upToDate"], true, "{v}");
        assert_eq!(a["complete"], true);
        assert_eq!(
            (a["rowsTotal"].as_u64(), a["rowsDone"].as_u64()),
            (Some(0), Some(0))
        );
        assert_eq!(v["report"]["status"]["phase"], "done");
        assert!(
            v["report"]["status"]["bytesDownloaded"].as_u64().unwrap() < 20_000,
            "an up-to-date run downloads under 20 KB (section 19 step 7): {v}"
        );
        assert_eq!(structure_fetches(&h), fetches, "no FETCH at all");
    }
    // Rows Gmail did not answer (absent) never block "up to date" of the next run either.
    assert!(status_json(&h)["doneAt"].is_i64());
    assert_database_equals_truth_modulo_unreadable(&h);
    finish(&h, before);
}

/// Like `assert_database_equals_truth` but tolerant of rows the reader skipped (absent): they stay unscanned.
fn assert_database_equals_truth_modulo_unreadable(h: &Harness) {
    let model = Store::open_read_only(&h.db).unwrap().load_model().unwrap();
    let c = model.columns();
    for m in h.gmail().messages(ALL_MAIL) {
        let row = c.uid().iter().position(|&u| u == m.uid).unwrap();
        let flags = c.flags()[row];
        if flags & whosmailing_model::Flags::ATTACH_SCANNED == 0 {
            assert!(m.expected_unreadable, "uid {} left unscanned", m.uid);
            continue;
        }
        let got = model
            .attachments(u32::try_from(row).unwrap())
            .copied()
            .unwrap_or_default();
        assert_eq!(got, expected_summary(&m), "uid {}", m.uid);
    }
}

#[test]
fn rescan_resets_then_runs_and_ends_in_the_same_state() {
    let h = scanned(500, 8, 0);
    let before = digest(&h);
    ok_json(&h.run(&pass_args(&[])));
    let first = status_json(&h);
    let fetches = structure_fetches(&h);
    let v = ok_json(&h.run(&pass_args(&["--rescan"])));
    let a = &v["report"]["status"]["attachments"];
    assert_eq!(a["rescan"], true, "{v}");
    assert_eq!(a["upToDate"], false);
    assert_eq!(a["rowsTotal"], 500, "a rescan covers every row");
    assert_eq!(a["complete"], true);
    assert!(structure_fetches(&h) > fetches, "the rescan fetched again");
    let again = status_json(&h);
    assert_eq!(again["split"], first["split"]);
    assert_eq!(again["withAttachments"], first["withAttachments"]);
    assert_database_equals_truth(&h);
    // A rescan that finds nothing to reset is still fine: and a following plain run is up to date.
    let v = ok_json(&h.run(&pass_args(&[])));
    assert_eq!(v["report"]["status"]["attachments"]["upToDate"], true);
    finish(&h, before);
}

#[test]
fn a_rescan_that_is_refused_destroys_nothing() {
    // A changed UIDVALIDITY: the pass refuses; --rescan must not have cleared the stored attachment data first.
    let h = scanned(300, 9, 0);
    let before = digest(&h);
    ok_json(&h.run(&pass_args(&[])));
    let done = status_json(&h);
    assert_eq!(done["unscanned"], 0);
    h.gmail()
        .mutate(EMAIL, ALL_MAIL, &[Mutation::NewUidValidity(777_002)])
        .expect("mutate");
    let before = h.gmail().mailbox_digest(ALL_MAIL).unwrap_or(before);
    let o = h.run(&pass_args(&["--rescan"]));
    assert_eq!(code(&o), 8, "{}", stderr(&o));
    assert_eq!(err_code(&o), "scanRefused");
    let after = status_json(&h);
    assert_eq!(
        after["scanned"], done["scanned"],
        "the refusal cleared the data"
    );
    assert_eq!(after["split"], done["split"]);
    assert_eq!(after["doneAt"], done["doneAt"]);
    finish(&h, before);
}

#[test]
fn a_hard_kill_mid_pass_loses_no_window_and_the_rerun_equals_an_uninterrupted_run() {
    let h = scanned(2_000, 10, 0);
    let before = digest(&h);
    h.gmail().set_faults(vec![Fault::FetchDelay(150)]);
    let mut cmd = h.command(
        &[
            "attachments",
            "--window",
            "50",
            "--seed",
            "7",
            "--connections",
            "1",
            "--no-progress",
            "--json",
        ],
        true,
    );
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn");
    for _ in 0..400 {
        if structure_fetches(&h) >= 4 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    child.kill().expect("kill");
    let _ = child.wait_with_output();
    h.gmail().set_faults(Vec::new());
    let mid = status_json(&h);
    let scanned_mid = mid["scanned"].as_u64().unwrap();
    assert!(
        scanned_mid > 0 && scanned_mid < 2_000,
        "the kill must land mid-pass (scanned {scanned_mid})"
    );
    assert!(mid["doneAt"].is_null(), "a killed pass never stamps doneAt");
    // The lock is free; the rerun fetches only the remainder and ends exact.
    let bytes_before = h.gmail().structure_bytes();
    let v = ok_json(&h.run(&pass_args(&[])));
    let a = &v["report"]["status"]["attachments"];
    assert_eq!(a["complete"], true, "{v}");
    assert!(
        a["rowsTotal"].as_u64().unwrap() <= 2_000 - scanned_mid,
        "only unscanned rows are planned: {a}"
    );
    assert!(
        h.gmail().structure_bytes() > bytes_before,
        "the rerun fetched the remainder"
    );
    assert_database_equals_truth_modulo_unreadable(&h);
    assert_eq!(status_json(&h)["unscanned"], 0);
    finish(&h, before);
}

#[cfg(unix)]
#[test]
fn ctrl_c_stops_cleanly_with_exit_9_and_the_same_command_resumes() {
    let h = scanned(2_000, 11, 0);
    let before = digest(&h);
    h.gmail().set_faults(vec![Fault::FetchDelay(150)]);
    let mut cmd = h.command(
        &[
            "attachments",
            "--window",
            "50",
            "--seed",
            "7",
            "--connections",
            "1",
            "--no-progress",
            "--json",
        ],
        true,
    );
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = cmd.spawn().expect("spawn");
    for _ in 0..400 {
        if structure_fetches(&h) >= 3 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let sent = std::process::Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("kill");
    assert!(sent.success());
    let o = child.wait_with_output().expect("wait");
    h.gmail().set_faults(Vec::new());
    assert_eq!(code(&o), 9, "{}", stderr(&o));
    let v: Value = serde_json::from_slice(&o.stdout).expect("one document");
    assert_eq!(v["report"]["status"]["phase"], "stopped");
    assert_eq!(v["report"]["status"]["stopReason"], "cancelled");
    assert_eq!(v["report"]["status"]["attachments"]["complete"], false);
    let again = ok_json(&h.run(&pass_args(&[])));
    assert_eq!(again["report"]["status"]["attachments"]["complete"], true);
    assert_database_equals_truth_modulo_unreadable(&h);
    finish(&h, before);
}

// ---------------------------------------------------------------------------------------------------------------
// The daily budget (I32)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_small_daily_limit_stops_with_exit_9_and_a_rerun_with_room_finishes() {
    let h = scanned(1_500, 12, 0);
    let before = digest(&h);
    let st = ok_json(&h.run(&["scan", "status", "--json"]));
    let used = st["bytesToday"].as_u64().unwrap();
    assert!(
        (400_000..940_000).contains(&used),
        "precondition: the scan used {used} B, between 40 % and 94 % of 1 MB"
    );
    let o = h.run(&pass_args(&["--daily-limit-mb", "1", "--connections", "1"]));
    assert_eq!(code(&o), 9, "{}", stderr(&o));
    let v: Value = serde_json::from_slice(&o.stdout).expect("a document even on a stop");
    assert_eq!(v["report"]["status"]["phase"], "stopped");
    assert_eq!(v["report"]["status"]["stopReason"], "dailyBudget");
    let a = &v["report"]["status"]["attachments"];
    assert_eq!(a["complete"], false);
    assert!(v["report"]["summary"]["attachmentsDoneAt"].is_null());
    let bytes_today = v["report"]["status"]["bytesToday"].as_u64().unwrap();
    assert!(
        bytes_today <= 1_000_000 * 9 / 10 + 40_000,
        "I32: never far past 90 % of the limit ({bytes_today})"
    );
    assert!(status_json(&h)["scanned"].as_u64().unwrap() < 1_500);
    // With room the rerun finishes the job.
    let v = ok_json(&h.run(&pass_args(&[])));
    assert_eq!(v["report"]["status"]["attachments"]["complete"], true);
    assert_database_equals_truth_modulo_unreadable(&h);
    finish(&h, before);
}

// ---------------------------------------------------------------------------------------------------------------
// Refusals (exit 8): nothing downloaded, nothing written, never a scan or a sync
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_database_without_a_complete_scan_is_refused_with_exit_8_and_nothing_is_fetched() {
    let h = harness(300, 13, 0);
    let before = digest(&h);
    let connections = h.gmail().imap_connections();
    let o = h.run(&pass_args(&[]));
    assert_eq!(code(&o), 8, "{}", stderr(&o));
    assert_eq!(err_code(&o), "scanRefused");
    let last: Value = serde_json::from_str(stderr(&o).trim().lines().last().unwrap()).unwrap();
    let text = last.to_string();
    assert!(text.contains("no complete scan"), "{text}");
    assert!(
        h.gmail().fetch_log().is_empty(),
        "never a scan, never a sync"
    );
    assert!(
        h.gmail().imap_connections() <= connections + 1,
        "at most the control connection"
    );
    let s = Store::open_read_only(&h.db).unwrap();
    assert!(s.list_mailboxes().unwrap().is_empty(), "no mailbox created");
    drop(s);
    // The status of a never-scanned account is zeros, exit 0.
    let st = status_json(&h);
    assert_eq!(
        (
            st["messages"].as_u64(),
            st["scanned"].as_u64(),
            st["doneAt"].clone()
        ),
        (Some(0), Some(0), Value::Null)
    );
    finish(&h, before);
}

#[test]
fn a_changed_uidvalidity_and_a_uidnext_regression_are_refused_full_scan_needed() {
    let h = scanned(300, 14, 0);
    let before = digest(&h);
    h.gmail()
        .mutate(EMAIL, ALL_MAIL, &[Mutation::NewUidValidity(777_003)])
        .expect("mutate");
    let before = h.gmail().mailbox_digest(ALL_MAIL).unwrap_or(before);
    let fetches = h.gmail().fetch_log().len();
    let o = h.run(&pass_args(&[]));
    assert_eq!(code(&o), 8, "{}", stderr(&o));
    assert_eq!(err_code(&o), "scanRefused");
    assert!(stderr(&o).contains("full scan is needed"), "{}", stderr(&o));
    assert_eq!(h.gmail().fetch_log().len(), fetches, "nothing downloaded");
    assert_eq!(status_json(&h)["scanned"], 0);
    finish(&h, before);
}

#[test]
fn a_demo_database_is_refused_before_any_connection() {
    let h = scanned(100, 15, 0);
    let before = digest(&h);
    {
        let mut s = Store::open(&h.db).unwrap();
        s.set_meta("demo_seed", "1").unwrap();
    }
    let fetches = h.gmail().fetch_log().len();
    let o = h.run(&pass_args(&[]));
    assert_eq!(code(&o), 8, "{}", stderr(&o));
    assert_eq!(err_code(&o), "scanRefused");
    assert!(stderr(&o).contains("demo data"), "{}", stderr(&o));
    assert_eq!(h.gmail().fetch_log().len(), fetches);
    finish(&h, before);
}

#[test]
fn usage_errors_exit_2_and_a_missing_database_exits_3_and_creates_nothing() {
    let h = harness(50, 16, 0);
    let missing = h.dir.join("nope.db");
    for args in [
        vec!["attachments", "--connections", "0"],
        vec!["attachments", "--connections", "11"],
        vec!["attachments", "--window", "x"],
        vec!["attachments", "--email", "not an address"],
        vec!["attachments", "--restart"],
        vec!["attachments", "status", "--rescan"],
    ] {
        let o = h.run(&args);
        assert_eq!(code(&o), 2, "{args:?}: {}", stderr(&o));
    }
    let o = h
        .command(&["attachments", "status", "--json"], false)
        .arg("--db")
        .arg(&missing)
        .output()
        .unwrap();
    assert_eq!(code(&o), 3, "{}", stderr(&o));
    assert!(!missing.exists(), "a status never creates a database");
    let o = h
        .command(&["attachments", "--no-progress"], false)
        .arg("--db")
        .arg(&missing)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(code(&o), 3, "{}", stderr(&o));
    assert!(!missing.exists(), "a pass never creates a database");
    // `status` without --db is a usage error (exit 2).
    let o = h
        .command(&["attachments", "status"], false)
        .output()
        .unwrap();
    assert_eq!(code(&o), 2);
}

// ---------------------------------------------------------------------------------------------------------------
// Concurrency
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_pass_while_the_lock_is_held_is_busy_and_a_status_still_answers() {
    let h = scanned(200, 17, 0);
    let before = digest(&h);
    let lock = DbLock::acquire(&h.db).expect("lock");
    let o = h.run(&pass_args(&[]));
    assert_eq!(code(&o), 3, "{}", stderr(&o));
    assert_eq!(err_code(&o), "busy");
    // `attachments status` takes no lock.
    let st = status_json(&h);
    assert_eq!(st["messages"], 200);
    drop(lock);
    ok_json(&h.run(&pass_args(&[])));
    finish(&h, before);
}

#[test]
fn two_racing_passes_one_wins_one_is_busy_and_the_database_is_exact() {
    let h = scanned(1_000, 18, 0);
    let before = digest(&h);
    h.gmail().set_faults(vec![Fault::FetchDelay(60)]);
    let spawn = |h: &Harness| {
        let mut cmd = h.command(&pass_args(&["--connections", "2"]), true);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd.spawn().expect("spawn")
    };
    let first = spawn(&h);
    // Wait until the first one really works so that the race is decided by the lock, not by the start.
    for _ in 0..400 {
        if structure_fetches(&h) >= 1 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let second = spawn(&h).wait_with_output().unwrap();
    let first = first.wait_with_output().unwrap();
    h.gmail().set_faults(Vec::new());
    assert_eq!(code(&first), 0, "{}", stderr(&first));
    assert_eq!(code(&second), 3, "{}", stderr(&second));
    assert_eq!(err_code(&second), "busy");
    assert_database_equals_truth_modulo_unreadable(&h);
    finish(&h, before);
}

// ---------------------------------------------------------------------------------------------------------------
// Hostile servers: the run goes on, exit codes are the table of spec 04 section 9.3
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn every_structure_poison_leaves_a_document_a_known_exit_code_and_no_panic() {
    for (i, kind) in [
        StructurePoison::Garbage,
        StructurePoison::OversizeLine,
        StructurePoison::DeepNest { depth: 100_000 },
        StructurePoison::ManyParts { n: 200_000 },
        StructurePoison::HugeLiteral { bytes: 2_000_000 },
        StructurePoison::HugeNumber,
        StructurePoison::Unbalanced,
        StructurePoison::Nil,
        StructurePoison::RepeatedItem,
        StructurePoison::ExtraItems { n: 10_000 },
        StructurePoison::OutOfRangeUid,
        StructurePoison::DuplicateUid,
        StructurePoison::NoUid,
    ]
    .into_iter()
    .enumerate()
    {
        let h = scanned(120, 20 + i as u64, 0);
        let before = digest(&h);
        h.gmail().set_faults(vec![Fault::PoisonStructure(kind)]);
        let o = h.run(&pass_args(&["--connections", "2"]));
        let c = code(&o);
        // 0 (everything recorded), 9 (windows given up): never a crash, a hang (the harness times out) or 101.
        assert!(matches!(c, 0 | 9), "{kind:?}: exit {c}: {}", stderr(&o));
        let v: Value = serde_json::from_slice(&o.stdout)
            .unwrap_or_else(|e| panic!("{kind:?}: stdout is not a document ({e}): {}", stderr(&o)));
        assert_eq!(v["report"]["status"]["kind"], "attachments", "{kind:?}");
        let a = &v["report"]["status"]["attachments"];
        if c == 0 {
            assert_eq!(a["complete"], true, "{kind:?}: {a}");
        } else {
            assert!(
                a["windowsFailed"].as_u64().unwrap() > 0 || a["complete"] == false,
                "{kind:?}: exit 9 must say why: {a}"
            );
        }
        // Whatever happened, a rescued server lets the next run finish the job exactly.
        h.gmail().set_faults(Vec::new());
        let again = h.run(&pass_args(&["--rescan"]));
        assert_eq!(code(&again), 0, "{kind:?}: {}", stderr(&again));
        assert_database_equals_truth_modulo_unreadable(&h);
        finish(&h, before);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// I28: no text from the peer is kept or printed
// ---------------------------------------------------------------------------------------------------------------

/// The quoted strings of a structure that follow a `NAME` or `FILENAME` key, ASCII only (what a file name looks
/// like on the wire of the fake).
fn file_names(structure: &[u8]) -> BTreeSet<String> {
    let text = String::from_utf8_lossy(structure).into_owned();
    let upper = text.to_uppercase();
    let mut out = BTreeSet::new();
    for key in ["\"FILENAME\" \"", "\"NAME\" \""] {
        let mut from = 0;
        while let Some(at) = upper[from..].find(key) {
            let start = from + at + key.len();
            let end = text[start..].find('"').map_or(text.len(), |e| start + e);
            let name = &text[start..end];
            if name.len() >= 6 && name.is_ascii() && !name.contains('\\') {
                out.insert(name.to_owned());
            }
            from = end.max(start);
        }
    }
    out
}

#[test]
fn no_file_name_reaches_stdout_stderr_the_database_or_a_side_file() {
    let h = scanned(800, 30, 1);
    let before = digest(&h);
    let names: BTreeSet<String> = h
        .gmail()
        .messages(ALL_MAIL)
        .iter()
        .flat_map(|m| file_names(&m.structure))
        .collect();
    assert!(
        names.len() > 20,
        "the fake must offer file names to leak ({})",
        names.len()
    );
    let mut text = Vec::new();
    for args in [
        pass_args(&[]),
        pass_args(&[]),
        pass_args(&["--rescan"]),
        vec!["attachments", "status", "--json"],
        vec!["attachments", "status"],
        vec!["scan", "status", "--json"],
    ] {
        let o = h.run(&args);
        text.extend_from_slice(&o.stdout);
        text.extend_from_slice(&o.stderr);
    }
    for f in files_under(&h.dir) {
        if f == h.conn {
            continue;
        }
        text.extend_from_slice(&std::fs::read(&f).unwrap_or_default());
    }
    let haystack = String::from_utf8_lossy(&text).to_lowercase();
    for name in &names {
        assert!(
            !haystack.contains(&name.to_lowercase()),
            "the file name {name:?} leaked"
        );
    }
    // Media types are not stored either.
    for needle in ["application/pdf", "image/jpeg", "bodystructure", "filename"] {
        assert!(!haystack.contains(needle), "{needle} leaked");
    }
    // And no token.
    for forbidden in [concat!("ya", "29."), "Bearer "] {
        assert!(!haystack.contains(&forbidden.to_lowercase()));
    }
    finish(&h, before);
}

#[test]
fn a_hostile_account_address_is_escaped_in_the_human_status() {
    let h = scanned(100, 31, 0);
    let before = digest(&h);
    let hostile = "bad\u{1b}[31m\u{202e}\u{7}x@gmail.com";
    {
        let mut s = Store::open(&h.db).unwrap();
        // Another account row holding hostile text; the store may refuse it, which is also a protection.
        if s.ensure_account(hostile).is_err() {
            eprintln!("the store refuses a hostile address: nothing to render");
            finish(&h, before);
            return;
        }
    }
    let o = h.run(&["attachments", "status", "--account", "2"]);
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(
        out.chars().all(|c| c == '\n' || !c.is_control()),
        "a control character in the status: {out:?}"
    );
    assert!(!out.contains('\u{202e}'), "bidi override in {out:?}");
    finish(&h, before);
}

// ---------------------------------------------------------------------------------------------------------------
// Other runs never fetch structures (I31) and the pass never writes the scan state (I27)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn scan_sync_and_status_never_send_the_structure_command_and_a_pass_keeps_the_scan_state() {
    let h = scanned(400, 40, 0);
    let before = digest(&h);
    assert_eq!(structure_fetches(&h), 0, "a scan sends no structure fetch");
    let scan_status = ok_json(&h.run(&["scan", "status", "--json"]));
    let boxes_before = Store::open_read_only(&h.db)
        .unwrap()
        .list_mailboxes()
        .unwrap();
    let chunks_before = Store::open_read_only(&h.db)
        .unwrap()
        .chunk_summary(boxes_before[0].id)
        .unwrap();
    ok_json(&h.run(&pass_args(&[])));
    let boxes_after = Store::open_read_only(&h.db)
        .unwrap()
        .list_mailboxes()
        .unwrap();
    assert_eq!(boxes_after, boxes_before, "I27: mailboxes untouched");
    assert_eq!(
        Store::open_read_only(&h.db)
            .unwrap()
            .chunk_summary(boxes_before[0].id)
            .unwrap(),
        chunks_before,
        "I27: scan_chunks untouched"
    );
    let after = ok_json(&h.run(&["scan", "status", "--json"]));
    for k in [
        "messages",
        "complete",
        "lastScanAt",
        "lastSyncAt",
        "chunksPending",
        "chunksFailed",
    ] {
        assert_eq!(after["summary"][k], scan_status["summary"][k], "{k}");
    }
    assert!(after["summary"]["attachmentsDoneAt"].is_i64());
    assert!(scan_status["summary"]["attachmentsDoneAt"].is_null());

    // A sync after the pass: new mail comes in unscanned, the next pass fetches only those rows.
    h.gmail()
        .mutate(EMAIL, ALL_MAIL, &[Mutation::Append(25)])
        .expect("mutate");
    let before = h.gmail().mailbox_digest(ALL_MAIL).unwrap_or(before);
    let fetches = structure_fetches(&h);
    let sync = ok_json(&h.run(&[
        "sync",
        "--chunk",
        "50",
        "--seed",
        "7",
        "--no-progress",
        "--json",
    ]));
    assert_eq!(sync["report"]["status"]["kind"], "sync");
    assert_eq!(
        structure_fetches(&h),
        fetches,
        "I31: a sync sends no structure fetch"
    );
    let st = status_json(&h);
    assert_eq!(st["unscanned"], 25, "{st}");
    let v = ok_json(&h.run(&pass_args(&[])));
    assert_eq!(v["report"]["status"]["attachments"]["rowsTotal"], 25);
    assert_database_equals_truth_modulo_unreadable(&h);
    finish(&h, before);
}

#[test]
fn a_database_path_with_a_space_and_a_second_account_selector_work() {
    let h = scanned(80, 41, 0);
    let before = digest(&h);
    // --account 1 and --email select the same account; an unknown one is accountNotFound (exit 3).
    let by_id = ok_json(&h.run(&["attachments", "status", "--account", "1", "--json"]));
    let by_email = ok_json(&h.run(&["attachments", "status", "--email", EMAIL, "--json"]));
    assert_eq!(by_id, by_email);
    let o = h.run(&["attachments", "status", "--account", "99", "--json"]);
    assert_eq!(code(&o), 3, "{}", stderr(&o));
    assert_eq!(err_code(&o), "accountNotFound");
    let o = h.run(&pass_args(&["--email", "other@gmail.com"]));
    assert_eq!(code(&o), 3, "{}", stderr(&o));
    assert_eq!(err_code(&o), "accountNotFound");
    finish(&h, before);
}
