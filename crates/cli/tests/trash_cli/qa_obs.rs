//! Module `qa_obs` of the `trash_cli` binary: the observation fix of spec 07 (amendment of 2026-12-22, D8, D15, D19,
//! 5.4, 10) through the real `whosmailing` binary against the fake Gmail, in real time (the default waits of 1, 3 and 6 s).
//!
//! The 0.9.0 case: a batch whose messages Gmail moved but whose session kept a stale view ends `Aborted` with every
//! item `Failed` (the 0.9.0 outcome; reproduced here with `ViewDelay(60_000)`), then
//! (a) the same command again, (b) a `sync` first and the same command again, (c) a dry run on that batch;
//! the view delays 0.5, 3, 9 and 15 s; a process killed in each wait of the observation. Every test ends with the fake's
//! oracles (`assert_trash_moves_only`, `assert_conservation`, `assert_no_other_write`): never two `UID MOVE` for one UID.
//! No test passes `--real-account`.

use std::collections::BTreeMap;
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, Fault, GeneratedMessage, Locale, MessageLayout, Profile, Snapshot,
    TrashAllowed, TrashMoveMode,
};

use crate::support::{Harness, code, ok_json};

const EMAIL: &str = "me@gmail.com";
const ALL_MAIL: &str = "[Gmail]/All Mail";
const MESSAGES: u32 = 3_000;

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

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
        "200",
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

/// The busiest domain and the UIDs of its default plan (ground truth).
fn busiest(h: &Harness) -> (String, Vec<u32>) {
    let mut by: BTreeMap<String, Vec<GeneratedMessage>> = BTreeMap::new();
    for m in h.gmail().messages(ALL_MAIL) {
        if let Some(d) = m.expected_registrable.clone() {
            by.entry(d).or_default().push(m);
        }
    }
    let (domain, v) = by
        .into_iter()
        .max_by_key(|(d, v)| (v.len(), std::cmp::Reverse(d.clone())))
        .expect("messages");
    let mut uids: Vec<u32> = v
        .iter()
        .filter(|m| !m.flags.contains(&"\\Flagged") && !m.flags.contains(&"\\Draft") && !is_sent(m))
        .map(|m| m.uid)
        .collect();
    uids.sort_unstable();
    (domain, uids)
}

struct Planned {
    batch: i64,
    code: String,
    uids: Vec<u32>,
    before: Snapshot,
}

fn planned(h: &Harness) -> Planned {
    let (domain, uids) = busiest(h);
    assert!(
        uids.len() >= 20,
        "the busiest domain holds {} messages",
        uids.len()
    );
    assert!(uids.len() <= 500, "one slice is wanted: {}", uids.len());
    let node = format!("domain={domain}");
    let o = h.run(&[
        "trash",
        "plan",
        "--group-by",
        "domain,sender",
        "--node",
        &node,
        "--json",
    ]);
    let v = ok_json(&o);
    Planned {
        batch: v["plan"]["batchId"].as_i64().expect("batch"),
        code: v["plan"]["confirmCode"].as_str().expect("code").to_owned(),
        uids,
        before: h.gmail().snapshot(EMAIL).expect("snapshot"),
    }
}

/// `apply` with the default 500-UID slice and the default observation waits; `json` or the human report.
fn apply(h: &Harness, p: &Planned, confirm: bool, json: bool) -> Output {
    let batch = p.batch.to_string();
    let mut args = vec![
        "trash",
        "apply",
        "--batch",
        batch.as_str(),
        "--seed",
        "7",
        "--no-progress",
    ];
    if confirm {
        args.extend(["--confirm", p.code.as_str()]);
    }
    if json {
        args.push("--json");
    }
    h.run(&args)
}

fn status(h: &Harness) -> Value {
    ok_json(&h.run(&["trash", "status", "--json"]))["batches"][0].clone()
}

fn moved_once(h: &Harness) -> Vec<u32> {
    let mut all: Vec<u32> = h
        .gmail()
        .move_records()
        .into_iter()
        .flat_map(|r| r.uids)
        .collect();
    all.sort_unstable();
    let n = all.len();
    all.dedup();
    assert_eq!(n, all.len(), "a UID was named in two MOVEs");
    all
}

fn finish(h: &Harness, p: &Planned) {
    h.gmail()
        .assert_trash_moves_only(&TrashAllowed::new(p.uids.clone()));
    h.gmail().assert_conservation(&p.before, &p.uids);
    h.gmail().assert_no_other_write(&p.before);
    h.gmail().assert_no_password_login();
}

/// The 0.9.0 outcome: Gmail moved the slice, the session kept seeing it, every item `Failed`, the batch `Aborted`.
fn the_0_9_0_outcome(h: &Harness, p: &Planned) {
    h.gmail().set_faults(vec![Fault::ViewDelay(60_000)]);
    let started = Instant::now();
    let o = apply(h, p, true, false);
    // Four rounds and 10 s of waiting, then exit 9; never more.
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(code(&o), 9, "{}\n{}", stdout(&o), stderr(&o));
    let human = format!("{}\n{}", stdout(&o), stderr(&o));
    // The reason line (stderr) is the amended wording. The report table still has a `failed` row (observation: the
    // spec says the human line should read "still shown by Gmail, rerun to check").
    let reason = stderr(&o);
    assert!(reason.contains("Gmail still shows"), "{human}");
    assert!(reason.contains("Trash"), "{human}");
    assert!(
        !reason.contains("failed"),
        "the old wording is gone: {reason}"
    );
    assert!(!human.contains("could not be moved"), "{human}");
    assert_eq!(
        h.gmail().trash_messages(EMAIL).len(),
        p.uids.len(),
        "Gmail did move them"
    );
    let b = status(h);
    assert_eq!(b["state"], "aborted", "{b}");
    assert_eq!(b["failed"], p.uids.len(), "{b}");
    assert_eq!(b["moved"], 0, "{b}");
    h.gmail().set_faults(Vec::new());
}

#[test]
fn story_a_the_same_command_again_finishes_the_batch_with_no_move() {
    let h = scanned();
    let p = planned(&h);
    the_0_9_0_outcome(&h, &p);
    let moves = h.gmail().move_records().len();
    let o = apply(&h, &p, true, true);
    assert_eq!(code(&o), 0, "{}\n{}", stdout(&o), stderr(&o));
    let v = ok_json(&o);
    let s = &v["report"]["summary"]["trash"];
    assert_eq!(
        (
            s["moved"].as_u64(),
            s["failed"].as_u64(),
            s["gone"].as_u64()
        ),
        (Some(p.uids.len() as u64), Some(0), Some(0)),
        "{v}"
    );
    assert_eq!(s["state"], "done");
    assert_eq!(
        h.gmail().move_records().len(),
        moves,
        "the rerun sent no MOVE"
    );
    assert_eq!(status(&h)["state"], "done");
    // The local database agrees: a sync has nothing to remove, and the rows are gone.
    let sy = ok_json(&h.run(&["sync", "--seed", "7", "--no-progress", "--json"]));
    assert_eq!(sy["report"]["status"]["sync"]["removed"], 0, "{sy}");
    assert_eq!(moved_once(&h), p.uids);
    finish(&h, &p);
}

#[test]
fn story_b_a_sync_first_then_the_same_command_counts_them_moved_not_gone() {
    let h = scanned();
    let p = planned(&h);
    the_0_9_0_outcome(&h, &p);
    let sy = ok_json(&h.run(&["sync", "--seed", "7", "--no-progress", "--json"]));
    assert_eq!(
        sy["report"]["status"]["sync"]["removed"],
        p.uids.len(),
        "{sy}"
    );
    let moves = h.gmail().move_records().len();
    let o = apply(&h, &p, true, true);
    assert_eq!(code(&o), 0, "{}\n{}", stdout(&o), stderr(&o));
    let s = &ok_json(&o)["report"]["summary"]["trash"];
    assert_eq!(
        (
            s["moved"].as_u64(),
            s["gone"].as_u64(),
            s["failed"].as_u64()
        ),
        (Some(p.uids.len() as u64), Some(0), Some(0)),
        "{s}"
    );
    assert_eq!(h.gmail().move_records().len(), moves);
    assert_eq!(status(&h)["state"], "done");
    let sy = ok_json(&h.run(&["sync", "--seed", "7", "--no-progress", "--json"]));
    assert_eq!(sy["report"]["status"]["sync"]["removed"], 0, "{sy}");
    finish(&h, &p);
}

#[test]
fn story_c_a_dry_run_of_that_batch_says_nothing_false_and_the_batch_can_still_be_finished() {
    let h = scanned();
    let p = planned(&h);
    the_0_9_0_outcome(&h, &p);
    let moves = h.gmail().move_records().len();
    let o = apply(&h, &p, false, true);
    assert_eq!(code(&o), 0, "{}\n{}", stdout(&o), stderr(&o));
    let v = ok_json(&o);
    let r = &v["report"];
    eprintln!("dry run JSON of the 0.9.0 batch: {r}");
    assert_eq!(r["mode"], "dryRun", "{r}");
    let c = &r["verify"];
    assert_eq!(
        (c["verified"].as_u64(), c["gone"].as_u64()),
        (Some(0), Some(0)),
        "{r}"
    );
    // The human dry run: it must not call them gone, vanished or missing.
    let o = apply(&h, &p, false, false);
    let human = format!("{}\n{}", stdout(&o), stderr(&o));
    eprintln!("dry run text of the 0.9.0 batch:\n{human}");
    assert!(
        !human.to_lowercase().contains("no longer in all mail"),
        "{human}"
    );
    assert_eq!(h.gmail().move_records().len(), moves);
    assert_eq!(status(&h)["state"], "aborted", "a dry run writes nothing");
    // The CLI can still finish it.
    let o = apply(&h, &p, true, true);
    assert_eq!(code(&o), 0, "{}\n{}", stdout(&o), stderr(&o));
    assert_eq!(status(&h)["state"], "done");
    finish(&h, &p);
}

fn delay_case(delay_ms: u64, expect_done: bool) {
    let h = scanned();
    let p = planned(&h);
    h.gmail().set_faults(vec![Fault::ViewDelay(delay_ms)]);
    let o = apply(&h, &p, true, true);
    let v = if expect_done {
        assert_eq!(code(&o), 0, "{delay_ms} ms: {}\n{}", stdout(&o), stderr(&o));
        ok_json(&o)
    } else {
        assert_eq!(code(&o), 9, "{delay_ms} ms: {}\n{}", stdout(&o), stderr(&o));
        serde_json::from_slice(&o.stdout).expect("the report is on stdout even for exit 9")
    };
    let s = &v["report"]["summary"]["trash"];
    if expect_done {
        assert_eq!(
            (s["moved"].as_u64(), s["failed"].as_u64()),
            (Some(p.uids.len() as u64), Some(0)),
            "{s}"
        );
    } else {
        assert_eq!(
            (s["moved"].as_u64(), s["failed"].as_u64()),
            (Some(0), Some(p.uids.len() as u64)),
            "{s}"
        );
    }
    h.gmail().set_faults(Vec::new());
    if !expect_done {
        let o = apply(&h, &p, true, true);
        assert_eq!(code(&o), 0, "{}\n{}", stdout(&o), stderr(&o));
    }
    assert_eq!(moved_once(&h), p.uids);
    finish(&h, &p);
}

#[test]
fn a_view_delay_of_half_a_second_is_seen_in_the_second_round() {
    delay_case(500, true);
}

#[test]
fn a_view_delay_of_three_seconds_is_seen_in_the_third_round() {
    delay_case(3_000, true);
}

#[test]
fn a_view_delay_of_nine_seconds_is_seen_in_the_last_round() {
    delay_case(9_000, true);
}

#[test]
fn a_view_delay_of_fifteen_seconds_fails_the_slice_exit_9_and_the_rerun_finishes() {
    delay_case(15_000, false);
}

/// Kills the process `after` the first `UID MOVE` (in a wait of the observation), then reruns on a server whose view caught up.
fn kill_case(after: Duration) {
    let h = scanned();
    let p = planned(&h);
    h.gmail().set_faults(vec![Fault::ViewDelay(60_000)]);
    let batch = p.batch.to_string();
    let mut child = h
        .command(
            &[
                "trash",
                "apply",
                "--batch",
                &batch,
                "--confirm",
                &p.code,
                "--seed",
                "7",
                "--no-progress",
                "--json",
            ],
            true,
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn");
    let deadline = Instant::now() + Duration::from_secs(60);
    while h.gmail().move_records().is_empty() {
        assert!(Instant::now() < deadline, "no MOVE within 60 s");
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(after);
    if child.try_wait().expect("poll").is_some() {
        panic!(
            "the process ended before the kill at +{after:?}: the wait is shorter than the test thinks"
        );
    }
    child.kill().expect("kill");
    child.wait().expect("reap");
    assert_eq!(
        h.gmail().move_records().len(),
        1,
        "one MOVE, nothing after the kill"
    );
    h.gmail().set_faults(Vec::new());
    // The killed batch is resumable with the same command, and nothing is sent again.
    let o = apply(&h, &p, true, true);
    assert_eq!(
        code(&o),
        0,
        "kill at +{after:?}: {}\n{}",
        stdout(&o),
        stderr(&o)
    );
    let s = &ok_json(&o)["report"]["summary"]["trash"];
    assert_eq!(
        (s["moved"].as_u64(), s["failed"].as_u64()),
        (Some(p.uids.len() as u64), Some(0)),
        "{s}"
    );
    assert_eq!(status(&h)["state"], "done");
    assert_eq!(h.gmail().move_records().len(), 1, "the rerun sent nothing");
    assert_eq!(moved_once(&h), p.uids);
    let sy = ok_json(&h.run(&["sync", "--seed", "7", "--no-progress", "--json"]));
    assert_eq!(sy["report"]["status"]["sync"]["removed"], 0, "{sy}");
    finish(&h, &p);
}

#[test]
fn a_kill_in_the_first_wait_of_the_observation_is_finished_by_the_same_command() {
    kill_case(Duration::from_millis(400));
}

#[test]
fn a_kill_in_the_second_wait_of_the_observation_is_finished_by_the_same_command() {
    kill_case(Duration::from_millis(2_500));
}

#[test]
fn a_kill_in_the_third_wait_of_the_observation_is_finished_by_the_same_command() {
    kill_case(Duration::from_millis(6_500));
}
