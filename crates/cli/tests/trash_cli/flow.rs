//! Module `flow` of the `trash_cli` binary: the whole life of a batch through the real `whosmailing` binary
//! against the fake Gmail in trash move mode (spec 07 sections 10 and 16, decisions D5, D6, D8, D10, D15).
//!
//! Every test ends with the oracles of the fake: a test that moved mail ends with `assert_trash_moves_only`,
//! `assert_conservation`, `assert_no_other_write` and `assert_no_password_login`; one that moved nothing ends with
//! `assert_read_only`. The expected counts come from the fake's ground truth (its generated messages), never from
//! the code under test.

use std::collections::BTreeMap;
use std::process::Output;

use serde_json::Value;
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, Fault, GeneratedMessage, Locale, MessageLayout, Profile, Snapshot,
    TrashAllowed, TrashMoveMode,
};
use whosmailing_store::DbLock;

use crate::support::{Harness, code, err_code, ok_json};

const EMAIL: &str = "me@gmail.com";
const ALL_MAIL: &str = "[Gmail]/All Mail";
const MESSAGES: u32 = 600;
/// Flags that keep a run small and fast.
const SMALL: [&str; 3] = ["--seed", "7", "--no-progress"];

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// A signed-in fake in trash move mode whose All Mail holds `MESSAGES` messages, completely scanned.
fn scanned() -> Harness {
    let account = FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
        .with_scan_layout(MessageLayout::new(MESSAGES, MESSAGES + MESSAGES / 2));
    let h = Harness::start(
        FakeConfig::default()
            .locale(Locale::En)
            .trash_move(TrashMoveMode::On)
            .account(account),
    );
    let o = h.login(EMAIL, &["--json"]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let o = h.run(&[
        "scan",
        "--chunk",
        "50",
        "--seed",
        "7",
        "--no-progress",
        "--json",
    ]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    h
}

fn is_sent(m: &GeneratedMessage) -> bool {
    m.labels.iter().any(|l| l == "\\Sent")
}

fn has_flag(m: &GeneratedMessage, flag: &str) -> bool {
    m.flags.contains(&flag)
}

/// The domain with the most messages, and its messages (ground truth).
fn busiest_domain(h: &Harness) -> (String, Vec<GeneratedMessage>) {
    let all = h.gmail().messages(ALL_MAIL);
    let mut by: BTreeMap<String, Vec<GeneratedMessage>> = BTreeMap::new();
    for m in all {
        if let Some(d) = m.expected_registrable.clone() {
            by.entry(d).or_default().push(m);
        }
    }
    by.into_iter()
        .max_by_key(|(d, v)| (v.len(), std::cmp::Reverse(d.clone())))
        .expect("the fake generated messages")
}

/// The messages a default plan of the domain freezes: not starred, not a draft, not sent.
fn expected_plan(messages: &[GeneratedMessage]) -> Vec<&GeneratedMessage> {
    messages
        .iter()
        .filter(|m| !has_flag(m, "\\Flagged") && !has_flag(m, "\\Draft") && !is_sent(m))
        .collect()
}

fn plan_args(domain: &str) -> Vec<String> {
    ["trash", "plan", "--group-by", "domain,sender", "--node"]
        .iter()
        .map(|s| (*s).to_owned())
        .chain([format!("domain={domain}"), "--json".to_owned()])
        .collect()
}

fn run_owned(h: &Harness, args: &[String]) -> Output {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    h.run(&refs)
}

fn plan(h: &Harness, domain: &str, extra: &[&str]) -> Output {
    let mut args = plan_args(domain);
    args.extend(extra.iter().map(|s| (*s).to_owned()));
    run_owned(h, &args)
}

/// Plans the busiest domain and returns `(batch, code, uids of the expected plan, bytes of the expected plan)`.
fn planned(h: &Harness) -> (i64, String, Vec<u32>, u64) {
    let (domain, messages) = busiest_domain(h);
    let expected = expected_plan(&messages);
    let v = ok_json(&plan(h, &domain, &[]));
    let plan = &v["plan"];
    assert_eq!(plan["count"], expected.len(), "{v}");
    let mut uids: Vec<u32> = expected.iter().map(|m| m.uid).collect();
    uids.sort_unstable();
    let bytes: u64 = expected.iter().map(|m| u64::from(m.size)).sum();
    assert_eq!(plan["bytes"], bytes, "{v}");
    (
        plan["batchId"].as_i64().expect("a batch id"),
        plan["confirmCode"].as_str().expect("a code").to_owned(),
        uids,
        bytes,
    )
}

fn apply(h: &Harness, batch: i64, confirm: Option<&str>, extra: &[&str]) -> Output {
    let batch = batch.to_string();
    let mut args = vec!["trash", "apply", "--batch", batch.as_str(), "--chunk", "50"];
    args.extend(SMALL);
    args.push("--json");
    if let Some(c) = confirm {
        args.extend(["--confirm", c]);
    }
    args.extend(extra);
    h.run(&args)
}

fn batches(h: &Harness) -> Value {
    ok_json(&h.run(&["trash", "status", "--json"]))["batches"].clone()
}

fn snapshot(h: &Harness) -> Snapshot {
    h.gmail().snapshot(EMAIL).expect("the account")
}

/// The oracles that end a test that moved `moved` (and no other).
fn finish_moved(
    h: &Harness,
    before: &Snapshot,
    moved: &[u32],
    mark: whosmailing_fake_imap::LogMark,
) {
    h.gmail()
        .assert_trash_moves_only(&TrashAllowed::new(moved).confirmed_at(mark));
    h.gmail().assert_conservation(before, moved);
    h.gmail().assert_no_other_write(before);
    h.gmail().assert_no_password_login();
}

/// The oracles that end a test that moved nothing.
fn finish_read_only(h: &Harness) {
    h.gmail().assert_read_only();
    h.gmail().assert_no_password_login();
}

// ---------------------------------------------------------------------------------------------------------------
// plan
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_plan_freezes_the_ground_truth_and_needs_no_network() {
    let mut h = scanned();
    let (domain, messages) = busiest_domain(&h);
    // The fake is stopped: a plan that connects would fail with exit 7.
    h.stop_gmail();
    let o = plan(&h, &domain, &[]);
    let v = ok_json(&o);
    let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["database", "durationMs", "plan"], "{v}");
    let plan = &v["plan"];
    let expected = expected_plan(&messages);
    assert_eq!(plan["count"], expected.len(), "{v}");
    assert_eq!(plan["label"], domain.as_str());
    assert_eq!(plan["confirmCode"].as_str().map(str::len), Some(12));
    assert!(plan["batchId"].as_i64().unwrap_or(0) >= 1);
    assert_eq!(plan["needsTypedCount"], expected.len() > 1_000);
    assert!(plan["sample"].as_array().unwrap().len() <= 10);
    let total: u64 = expected.iter().map(|m| u64::from(m.size)).sum();
    assert_eq!(plan["bytes"], total);
    // The batch is a draft and `status` (local too) says so.
    let list = ok_json(&h.run(&["trash", "status", "--json"]))["batches"].clone();
    assert_eq!(list[0]["state"], "draft", "{list}");
    assert_eq!(list[0]["count"], expected.len());
}

#[test]
fn the_human_plan_has_the_code_and_the_next_step_and_no_control_character() {
    let h = scanned();
    let (domain, _messages) = busiest_domain(&h);
    let o = h.run(&[
        "trash",
        "plan",
        "--group-by",
        "domain,sender",
        "--node",
        &format!("domain={domain}"),
    ]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let text = stdout(&o);
    for needle in [
        "batch",
        "selection",
        "messages",
        "left out",
        "code",
        "expires",
        "next",
    ] {
        assert!(text.contains(needle), "{needle:?} missing from\n{text}");
    }
    assert!(text.contains("trash apply --batch"), "{text}");
    assert!(
        !text.chars().any(|c| c.is_control() && c != '\n'),
        "{text:?}"
    );
    finish_read_only(&h);
}

#[test]
fn include_starred_widens_the_plan_and_max_refuses_it_with_its_count() {
    let h = scanned();
    let (domain, messages) = busiest_domain(&h);
    let default = expected_plan(&messages).len();
    let with_starred = messages
        .iter()
        .filter(|m| !has_flag(m, "\\Draft") && !is_sent(m))
        .count();
    if with_starred > default {
        let v = ok_json(&plan(&h, &domain, &["--include-starred"]));
        assert_eq!(v["plan"]["count"], with_starred, "{v}");
    }
    assert!(
        default > 1,
        "the fake's busiest domain is too small: {default}"
    );
    let o = plan(&h, &domain, &["--max", "1"]);
    assert_eq!(code(&o), 8, "{}", stderr(&o));
    assert_eq!(err_code(&o), "trashRefused");
    assert!(stderr(&o).contains("narrow"), "{}", stderr(&o));
    finish_read_only(&h);
}

#[test]
fn an_unknown_label_is_a_query_error() {
    let h = scanned();
    let o = plan(&h, "no-such-domain.invalid", &[]);
    assert_eq!(code(&o), 4, "{}", stderr(&o));
    finish_read_only(&h);
}

#[test]
fn a_demo_database_is_never_planned_and_is_left_byte_identical() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("dir with space");
    std::fs::create_dir_all(&dir).expect("dir");
    let db = dir.join("demo.db");
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_whosmailing"))
        .args(["demo", "generate", "--count", "2000", "--db"])
        .arg(&db)
        .output()
        .expect("spawn");
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let before = std::fs::read(&db).expect("read");
    // A demo database holds no account: there is nothing to freeze a plan for (`accountNotFound`, exit 3), and no
    // batch is created. The engine's `demoDatabase` refusal is covered by its own tests.
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_whosmailing"))
        .args([
            "trash",
            "plan",
            "--group-by",
            "domain,sender",
            "--node",
            "domain=apple.com",
            "--json",
            "--db",
        ])
        .arg(&db)
        .output()
        .expect("spawn");
    assert_eq!(code(&o), 3, "{}", stderr(&o));
    assert_eq!(err_code(&o), "accountNotFound");
    assert_eq!(std::fs::read(&db).expect("read"), before);
}

// ---------------------------------------------------------------------------------------------------------------
// apply: dry run, move
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_dry_run_verifies_and_writes_nothing_anywhere() {
    let h = scanned();
    let (batch, confirm, uids, bytes) = planned(&h);
    let before = snapshot(&h);
    let o = apply(&h, batch, None, &[]);
    let v = ok_json(&o);
    let report = &v["report"];
    assert_eq!(report["mode"], "dryRun", "{v}");
    assert_eq!(report["batchId"], batch);
    assert_eq!(report["confirmCode"], confirm.as_str());
    assert_eq!(report["verify"]["checked"], uids.len());
    assert_eq!(report["verify"]["verified"], uids.len());
    assert_eq!(report["verify"]["verifiedBytes"], bytes);
    assert_eq!(report["verify"]["gone"], 0);
    assert_eq!(report["verify"]["protected"], 0);
    // The Draft stays a Draft, nothing moved, the server saw only reads.
    assert_eq!(batches(&h)[0]["state"], "draft");
    assert_eq!(batches(&h)[0]["moved"], 0);
    assert!(
        h.gmail().select_records().is_empty(),
        "a dry run never SELECTs"
    );
    assert!(h.gmail().move_records().is_empty(), "a dry run never moves");
    assert!(h.gmail().trash_messages(EMAIL).is_empty());
    h.gmail().assert_conservation(&before, &[]);
    finish_read_only(&h);
}

#[test]
fn the_human_dry_run_says_nothing_was_written_and_names_the_code() {
    let h = scanned();
    let (batch, confirm, _uids, _bytes) = planned(&h);
    let batch = batch.to_string();
    let o = h.run(&[
        "trash",
        "apply",
        "--batch",
        &batch,
        "--seed",
        "7",
        "--no-progress",
    ]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let text = stdout(&o);
    assert!(
        text.contains("dry run: nothing was moved or written"),
        "{text}"
    );
    assert!(text.contains(&format!("--confirm {confirm}")), "{text}");
    finish_read_only(&h);
}

#[test]
fn a_confirmed_move_sends_exactly_the_plan_to_the_trash_and_the_next_sync_is_clean() {
    let h = scanned();
    let (batch, confirm, uids, bytes) = planned(&h);
    let before = snapshot(&h);
    let mark = h.gmail().log_mark();
    let v = ok_json(&apply(&h, batch, Some(&confirm), &[]));
    let status = &v["report"]["status"];
    assert_eq!(status["kind"], "trash", "{v}");
    assert_eq!(status["phase"], "done");
    let summary = &v["report"]["summary"]["trash"];
    assert_eq!(summary["state"], "done", "{v}");
    assert_eq!(summary["moved"], uids.len());
    assert_eq!(summary["movedBytes"], bytes);
    assert_eq!(summary["failed"], 0);
    // Gmail: every planned message is in the Trash, in no other place, and nothing else changed.
    assert_eq!(h.gmail().trash_messages(EMAIL).len(), uids.len());
    finish_moved(&h, &before, &uids, mark);
    // Local: the batch is done and the rows are gone.
    let list = batches(&h);
    assert_eq!(list[0]["state"], "done", "{list}");
    assert_eq!(list[0]["moved"], uids.len());
    let scan = ok_json(&h.run(&["scan", "status", "--json"]));
    assert_eq!(
        scan["summary"]["messages"],
        u64::from(MESSAGES) - uids.len() as u64,
        "{scan}"
    );
    // The next sync finds nothing to do and leaves the database complete (I40).
    let s = ok_json(&h.run(&["sync", "--seed", "7", "--no-progress", "--json"]));
    assert_eq!(s["report"]["status"]["sync"]["complete"], true, "{s}");
    assert_eq!(s["report"]["status"]["sync"]["removed"], 0, "{s}");
    h.gmail().assert_no_other_write(&before);
}

#[test]
fn a_move_that_is_repeated_moves_nothing_and_is_refused_as_done() {
    let h = scanned();
    let (batch, confirm, uids, _bytes) = planned(&h);
    let before = snapshot(&h);
    let mark = h.gmail().log_mark();
    ok_json(&apply(&h, batch, Some(&confirm), &[]));
    let again = apply(&h, batch, Some(&confirm), &[]);
    assert_eq!(code(&again), 8, "{}", stderr(&again));
    assert_eq!(err_code(&again), "trashRefused");
    assert!(
        stderr(&again).contains("already moved"),
        "{}",
        stderr(&again)
    );
    assert_eq!(h.gmail().trash_messages(EMAIL).len(), uids.len());
    finish_moved(&h, &before, &uids, mark);
}

#[test]
fn a_wrong_code_and_an_unknown_batch_are_refused_before_anything_is_written() {
    let h = scanned();
    let (batch, confirm, _uids, _bytes) = planned(&h);
    let mut wrong = confirm.clone();
    let flipped = if wrong.starts_with('0') { "1" } else { "0" };
    wrong.replace_range(0..1, flipped);
    let o = apply(&h, batch, Some(&wrong), &[]);
    assert_eq!(code(&o), 8, "{}", stderr(&o));
    assert_eq!(err_code(&o), "trashRefused");
    let o = apply(&h, batch + 100, Some(&confirm), &[]);
    assert_eq!(code(&o), 8, "{}", stderr(&o));
    assert_eq!(err_code(&o), "trashRefused");
    assert!(stderr(&o).contains("trash status"), "{}", stderr(&o));
    assert!(h.gmail().move_records().is_empty());
    assert_eq!(batches(&h)[0]["state"], "draft");
    finish_read_only(&h);
}

#[test]
fn a_partial_move_exits_9_and_the_same_command_finishes_it() {
    let h = scanned();
    let (batch, confirm, uids, _bytes) = planned(&h);
    assert!(
        uids.len() >= 3,
        "the fake's busiest domain is too small: {}",
        uids.len()
    );
    let before = snapshot(&h);
    let mark = h.gmail().log_mark();
    // Gmail answers OK but moves only the first message of every command: the observation, not the answer, decides.
    h.gmail().set_faults(vec![Fault::MovePartial(1)]);
    let o = apply(&h, batch, Some(&confirm), &[]);
    assert_eq!(code(&o), 9, "{}", stderr(&o));
    assert!(
        stderr(&o).contains("rerun the same command"),
        "{}",
        stderr(&o)
    );
    let list = batches(&h);
    assert_ne!(list[0]["state"], "done", "{list}");
    assert!(list[0]["failed"].as_u64().unwrap_or(0) > 0, "{list}");
    // Fixed server: the same command re-verifies, retries the failed items and ends clean.
    h.gmail().set_faults(Vec::new());
    let v = ok_json(&apply(&h, batch, Some(&confirm), &[]));
    assert_eq!(v["report"]["summary"]["trash"]["failed"], 0, "{v}");
    assert_eq!(batches(&h)[0]["state"], "done");
    assert_eq!(h.gmail().trash_messages(EMAIL).len(), uids.len());
    finish_moved(&h, &before, &uids, mark);
}

#[test]
fn a_refused_move_exits_8_moves_nothing_and_leaves_the_batch_resumable() {
    let h = scanned();
    let (batch, confirm, uids, _bytes) = planned(&h);
    let before = snapshot(&h);
    let mark = h.gmail().log_mark();
    h.gmail()
        .set_faults(vec![Fault::MoveNo("cannot".to_owned())]);
    let o = apply(&h, batch, Some(&confirm), &[]);
    assert_eq!(code(&o), 8, "{}", stderr(&o));
    assert_eq!(err_code(&o), "imapProtocol");
    assert!(
        !stderr(&o).contains("cannot"),
        "no text from the peer: {}",
        stderr(&o)
    );
    assert!(h.gmail().trash_messages(EMAIL).is_empty());
    assert_eq!(batches(&h)[0]["state"], "aborted");
    // The same command, once the server accepts moves again, finishes the batch.
    h.gmail().set_faults(Vec::new());
    let v = ok_json(&apply(&h, batch, Some(&confirm), &[]));
    assert_eq!(v["report"]["summary"]["trash"]["state"], "done", "{v}");
    assert_eq!(h.gmail().trash_messages(EMAIL).len(), uids.len());
    finish_moved(&h, &before, &uids, mark);
}

#[test]
fn a_database_in_use_is_busy_exit_3() {
    let h = scanned();
    let (batch, confirm, _uids, _bytes) = planned(&h);
    let _held = DbLock::acquire(&h.db).expect("take the lock");
    let o = apply(&h, batch, Some(&confirm), &[]);
    assert_eq!(code(&o), 3, "{}", stderr(&o));
    assert_eq!(err_code(&o), "busy");
    assert!(h.gmail().move_records().is_empty());
    finish_read_only(&h);
}

// ---------------------------------------------------------------------------------------------------------------
// status, discard
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn status_lists_the_batches_newest_first_and_one_batch_by_number() {
    let h = scanned();
    let (domain, _messages) = busiest_domain(&h);
    let first = ok_json(&plan(&h, &domain, &[]))["plan"]["batchId"]
        .as_i64()
        .unwrap();
    let second = ok_json(&plan(&h, &domain, &[]))["plan"]["batchId"]
        .as_i64()
        .unwrap();
    assert!(second > first);
    let list = batches(&h);
    let ids: Vec<i64> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, [second, first], "newest first: {list}");
    // A new plan supersedes the earlier draft (D15): at most one draft exists.
    assert_eq!(list[0]["state"], "draft");
    assert_eq!(list[1]["state"], "aborted");
    let one = ok_json(&h.run(&["trash", "status", "--batch", &first.to_string(), "--json"]));
    assert_eq!(one["batches"].as_array().map(Vec::len), Some(1), "{one}");
    let missing = h.run(&["trash", "status", "--batch", "999", "--json"]);
    assert_eq!(code(&missing), 8, "{}", stderr(&missing));
    let text = h.run(&["trash", "status"]);
    assert_eq!(code(&text), 0, "{}", stderr(&text));
    assert!(stdout(&text).contains("BATCH"), "{}", stdout(&text));
    finish_read_only(&h);
}

#[test]
fn discard_turns_a_draft_into_an_aborted_batch_and_refuses_anything_else() {
    let h = scanned();
    let (batch, _confirm, uids, _bytes) = planned(&h);
    let b = batch.to_string();
    let v = ok_json(&h.run(&["trash", "discard", "--batch", &b, "--json"]));
    assert_eq!(v["batchId"], batch, "{v}");
    assert_eq!(v["itemsCancelled"], uids.len());
    assert_eq!(batches(&h)[0]["state"], "aborted");
    // An aborted batch is not a draft: a second discard is refused, and so is an unknown batch.
    let o = h.run(&["trash", "discard", "--batch", &b, "--json"]);
    assert_eq!(code(&o), 8, "{}", stderr(&o));
    assert_eq!(err_code(&o), "trashRefused");
    let o = h.run(&["trash", "discard", "--batch", "999", "--json"]);
    assert_eq!(code(&o), 8, "{}", stderr(&o));
    // A moved batch is not a draft either.
    let (batch2, confirm2, _u, _b) = planned(&h);
    ok_json(&apply(&h, batch2, Some(&confirm2), &[]));
    let o = h.run(&["trash", "discard", "--batch", &batch2.to_string(), "--json"]);
    assert_eq!(code(&o), 8, "{}", stderr(&o));
}

// ---------------------------------------------------------------------------------------------------------------
// the rail of D14 is for the production endpoints only
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_confirmed_move_against_the_fake_does_not_need_the_real_account_flag() {
    // The rail of D14 applies to the production endpoints only: with the hidden `--fake-gmail` a move is allowed.
    let h = scanned();
    let (batch, confirm, _uids, _bytes) = planned(&h);
    let o = apply(&h, batch, Some(&confirm), &[]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
}
