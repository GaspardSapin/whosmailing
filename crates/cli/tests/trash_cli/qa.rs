//! Module `qa` of the `trash_cli` binary: QA step 7 (`make qa-step7`), black-box attacks on `whosmailing trash`
//! written from `docs/specs/07-trash.md` sections 2, 10 and 16, against the fake Gmail in trash move mode.
//!
//! - the JSON shapes of the spec's example (dry run and move), key by key;
//! - a process killed in the middle of a move, then the same command again (I39 at the process level);
//! - two processes racing for one database (one wins, one is `busy`, nothing moves twice);
//! - numeric and textual edge cases of the flags, and hostile text reflected in an error;
//! - a dry run that is repeated, a mismatch that exits 8 and leaves the Draft a Draft.
//!
//! Every test ends with the fake's oracles. No test passes `--real-account` or talks to a production endpoint.

use std::collections::BTreeMap;
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, Fault, GeneratedMessage, IdsPoison, Locale, MessageLayout, Profile,
    TrashAllowed, TrashMoveMode,
};

use crate::support::{Harness, code, err_code, ok_json};

const EMAIL: &str = "me@gmail.com";
const ALL_MAIL: &str = "[Gmail]/All Mail";
const MESSAGES: u32 = 600;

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
        .unwrap();
    let mut uids: Vec<u32> = v
        .iter()
        .filter(|m| !m.flags.contains(&"\\Flagged") && !m.flags.contains(&"\\Draft") && !is_sent(m))
        .map(|m| m.uid)
        .collect();
    uids.sort_unstable();
    (domain, uids)
}

fn plan(h: &Harness, domain: &str) -> (i64, String, Vec<u32>) {
    let (_, uids) = busiest(h);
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
    (
        v["plan"]["batchId"].as_i64().unwrap(),
        v["plan"]["confirmCode"].as_str().unwrap().to_owned(),
        uids,
    )
}

fn apply(h: &Harness, batch: i64, confirm: Option<&str>) -> Output {
    let batch = batch.to_string();
    let mut args = vec![
        "trash",
        "apply",
        "--batch",
        batch.as_str(),
        "--chunk",
        "25",
        "--seed",
        "7",
        "--no-progress",
        "--json",
    ];
    if let Some(c) = confirm {
        args.extend(["--confirm", c]);
    }
    h.run(&args)
}

fn keys(v: &Value) -> Vec<&str> {
    let mut k: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    k.sort_unstable();
    k
}

// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_dry_run_and_the_move_print_the_shapes_of_the_spec() {
    let h = scanned();
    let (domain, _) = busiest(&h);
    let (batch, confirm, uids) = plan(&h, &domain);
    let before = h.gmail().snapshot(EMAIL).unwrap();

    let dry = ok_json(&apply(&h, batch, None));
    assert_eq!(keys(&dry), ["database", "durationMs", "report"], "{dry}");
    let report = &dry["report"];
    assert_eq!(report["mode"], "dryRun");
    assert_eq!(report["batchId"], batch);
    assert_eq!(report["confirmCode"], confirm.as_str());
    assert_eq!(
        keys(&report["verify"]),
        [
            "checked",
            "gone",
            "protected",
            "sample",
            "verified",
            "verifiedBytes"
        ],
        "{dry}"
    );
    assert_eq!(report["verify"]["verified"], uids.len());
    assert_eq!(report["verify"]["checked"], uids.len());
    assert!(
        h.gmail().select_records().is_empty(),
        "a dry run never SELECTs"
    );
    assert!(h.gmail().move_records().is_empty());

    let mark = h.gmail().log_mark();
    let moved = ok_json(&apply(&h, batch, Some(&confirm)));
    assert_eq!(
        keys(&moved),
        ["database", "durationMs", "peakRssBytes", "report"],
        "{moved}"
    );
    let status = &moved["report"]["status"];
    assert_eq!(status["kind"], "trash");
    assert_eq!(status["phase"], "done");
    assert_eq!(status["percent"], 100);
    let run = &status["trash"];
    for key in [
        "batchId",
        "dryRun",
        "stage",
        "itemsTotal",
        "verified",
        "gone",
        "protected",
        "moved",
        "failed",
        "movesSent",
        "reconnects",
    ] {
        assert!(
            run.get(key).is_some(),
            "status.trash.{key} missing: {moved}"
        );
    }
    assert_eq!(run["dryRun"], false);
    let summary = &moved["report"]["summary"]["trash"];
    assert_eq!(summary["state"], "done");
    assert_eq!(summary["moved"], uids.len());
    assert!(summary["movedAt"].as_i64().unwrap() > 1_700_000_000);
    assert_eq!(moved["report"]["summary"]["complete"], true);
    // 25 UIDs per move: the number of commands is the number of slices.
    assert_eq!(
        run["movesSent"].as_u64().unwrap(),
        (uids.len() as u64).div_ceil(25)
    );

    h.gmail()
        .assert_trash_moves_only(&TrashAllowed::new(uids.clone()).confirmed_at(mark));
    h.gmail().assert_conservation(&before, &uids);
    h.gmail().assert_no_other_write(&before);
    h.gmail().assert_no_password_login();
}

#[test]
fn a_dry_run_repeated_prints_the_same_numbers_and_never_confirms() {
    let h = scanned();
    let (domain, _) = busiest(&h);
    let (batch, confirm, _) = plan(&h, &domain);
    let mut seen = Vec::new();
    for _ in 0..3 {
        let o = apply(&h, batch, None);
        let mut v = ok_json(&o);
        v.as_object_mut().unwrap().remove("durationMs");
        assert!(!stdout(&o).contains('\r'), "CRLF in JSON output");
        seen.push(v);
    }
    assert_eq!(seen[0], seen[1]);
    assert_eq!(seen[1], seen[2]);
    assert_eq!(seen[0]["report"]["confirmCode"], confirm.as_str());
    let list = ok_json(&h.run(&["trash", "status", "--json"]));
    assert_eq!(list["batches"][0]["state"], "draft", "{list}");
    h.gmail().assert_read_only();
    h.gmail().assert_no_password_login();
}

#[test]
fn a_verification_that_finds_another_message_exits_8_and_leaves_the_draft_untouched() {
    let h = scanned();
    let (domain, _) = busiest(&h);
    let (batch, confirm, _) = plan(&h, &domain);
    h.gmail()
        .set_faults(vec![Fault::IdsPoison(IdsPoison::WrongMsgId)]);
    for c in [None, Some(confirm.as_str())] {
        let o = apply(&h, batch, c);
        assert_eq!(code(&o), 8, "{c:?}: {}", stderr(&o));
        assert_eq!(err_code(&o), "imapProtocol");
        assert!(
            o.stdout.is_empty() || !stdout(&o).contains("moved"),
            "{}",
            stdout(&o)
        );
    }
    let list = ok_json(&h.run(&["trash", "status", "--json"]));
    assert_eq!(list["batches"][0]["state"], "draft", "{list}");
    assert_eq!(list["batches"][0]["moved"], 0);
    h.gmail().assert_read_only();
    assert!(h.gmail().select_records().is_empty());
}

#[test]
fn a_process_killed_in_the_middle_of_a_move_is_finished_by_the_same_command() {
    let h = scanned();
    let (domain, _) = busiest(&h);
    let (batch, confirm, uids) = plan(&h, &domain);
    assert!(uids.len() >= 6, "{}", uids.len());
    let before = h.gmail().snapshot(EMAIL).unwrap();
    let mark = h.gmail().log_mark();
    // Each move waits 300 ms, so there is time to kill the process between two of them.
    h.gmail().set_faults(vec![Fault::MoveSlow(300)]);
    let b = batch.to_string();
    let mut child = h
        .command(
            &[
                "trash",
                "apply",
                "--batch",
                &b,
                "--confirm",
                &confirm,
                "--chunk",
                "2",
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
    let deadline = Instant::now() + Duration::from_secs(30);
    while h.gmail().move_records().is_empty() {
        assert!(Instant::now() < deadline, "no MOVE within 30 s");
        std::thread::sleep(Duration::from_millis(20));
    }
    child.kill().expect("kill");
    child.wait().expect("reap");
    h.gmail().set_faults(Vec::new());
    let honoured_before: usize = h.gmail().move_records().iter().map(|r| r.moved.len()).sum();
    assert!(honoured_before < uids.len(), "the kill came too late");

    // The lock a killed process held is gone with it; the same command resumes.
    let o = apply(&h, batch, Some(&confirm));
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let v = ok_json(&o);
    assert_eq!(v["report"]["summary"]["trash"]["failed"], 0, "{v}");
    let list = ok_json(&h.run(&["trash", "status", "--json"]));
    assert_eq!(list["batches"][0]["state"], "done", "{list}");
    assert_eq!(h.gmail().trash_messages(EMAIL).len(), uids.len());
    // No UID was honoured twice.
    let mut honoured: Vec<u32> = h
        .gmail()
        .move_records()
        .into_iter()
        .flat_map(|r| r.moved)
        .collect();
    honoured.sort_unstable();
    let n = honoured.len();
    honoured.dedup();
    assert_eq!(n, honoured.len());
    // The local database agrees with Gmail after a sync. The fake logs a `UID MOVE` when it arrives and applies it
    // 300 ms later, so a process killed in that gap leaves a slice (`--chunk 2`) that Gmail finishes after the
    // rerun looked: the rerun counts those two `Gone` and the sync owns their local rows (spec 07 I40). The first
    // sync may therefore remove at most that slice; the second removes nothing (found by QA step 9: a full CLI run
    // failed once with `removed: 2`, the test was timing-dependent, the product converged).
    let s = ok_json(&h.run(&["sync", "--seed", "7", "--no-progress", "--json"]));
    let removed = s["report"]["status"]["sync"]["removed"]
        .as_u64()
        .expect("removed");
    assert!(removed <= 2, "{s}");
    let s = ok_json(&h.run(&["sync", "--seed", "7", "--no-progress", "--json"]));
    assert_eq!(s["report"]["status"]["sync"]["removed"], 0, "{s}");
    h.gmail()
        .assert_trash_moves_only(&TrashAllowed::new(uids.clone()).confirmed_at(mark));
    h.gmail().assert_conservation(&before, &uids);
    h.gmail().assert_no_other_write(&before);
    h.gmail().assert_no_password_login();
}

#[test]
fn two_processes_on_one_batch_never_move_a_message_twice() {
    let h = scanned();
    let (domain, _) = busiest(&h);
    let (batch, confirm, uids) = plan(&h, &domain);
    let before = h.gmail().snapshot(EMAIL).unwrap();
    let mark = h.gmail().log_mark();
    h.gmail().set_faults(vec![Fault::MoveSlow(150)]);
    let b = batch.to_string();
    let args = [
        "trash",
        "apply",
        "--batch",
        &b,
        "--confirm",
        &confirm,
        "--chunk",
        "2",
        "--seed",
        "7",
        "--no-progress",
        "--json",
    ];
    let spawn = || {
        h.command(&args, true)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn")
    };
    let first = spawn();
    let second = spawn();
    let (a, b2) = (
        first.wait_with_output().unwrap(),
        second.wait_with_output().unwrap(),
    );
    h.gmail().set_faults(Vec::new());
    let codes = [code(&a), code(&b2)];
    // Exactly one runs; the other is refused (`busy`, 3) or, if it started after the first one ended, `alreadyDone` (8).
    assert!(
        codes.contains(&0),
        "{codes:?}\n{}\n{}",
        stderr(&a),
        stderr(&b2)
    );
    assert!(
        codes.iter().all(|c| [0, 3, 8].contains(c)),
        "{codes:?}\n{}\n{}",
        stderr(&a),
        stderr(&b2)
    );
    assert_eq!(h.gmail().trash_messages(EMAIL).len(), uids.len());
    let honoured: Vec<u32> = h
        .gmail()
        .move_records()
        .into_iter()
        .flat_map(|r| r.moved)
        .collect();
    let mut sorted = honoured.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), honoured.len(), "a UID moved twice");
    h.gmail()
        .assert_trash_moves_only(&TrashAllowed::new(uids.clone()).confirmed_at(mark));
    h.gmail().assert_conservation(&before, &uids);
    h.gmail().assert_no_other_write(&before);
    h.gmail().assert_no_password_login();
}

#[test]
fn hostile_flag_values_are_usage_or_query_errors_and_are_never_echoed_raw() {
    let h = scanned();
    let connections = h.gmail().imap_connections();
    let (domain, _) = busiest(&h);
    let hostile_nodes = [
        "domain=\u{1b}[2Jevil.test".to_owned(),
        "domain=a\u{202e}b.test".to_owned(),
        "domain=a\u{200b}b.test".to_owned(),
        "domain=".to_owned(),
        "domain=\n".to_owned(),
        format!("domain={}", "x".repeat(100_000)),
        "domain=%s%s%s".to_owned(),
        "=".to_owned(),
        "domain=é́".to_owned(),
        format!("domain={}\u{0}", domain),
    ];
    for node in &hostile_nodes {
        for json in [true, false] {
            let mut args = vec![
                "trash",
                "plan",
                "--group-by",
                "domain,sender",
                "--node",
                node,
            ];
            if json {
                args.push("--json");
            }
            let mut cmd = h.command(&args, true);
            // A NUL cannot be passed in an argument on any platform: spawning fails, the OS's refusal.
            let Ok(out) = cmd.stdin(Stdio::null()).output() else {
                continue;
            };
            let exit = code(&out);
            assert!(
                [2, 4, 8].contains(&exit),
                "node {node:.20?}: exit {exit}\n{}",
                stderr(&out)
            );
            for text in [stdout(&out), stderr(&out)] {
                // A raw escape sequence is never printed, in either mode.
                assert!(
                    !text.contains('\u{1b}'),
                    "an escape sequence was echoed: {text:?}"
                );
                if !json {
                    // The human text is the sanitized one (`output::sanitize`).
                    assert!(
                        !text.contains('\u{202e}') && !text.contains('\u{200b}'),
                        "an invisible character was echoed in human output: {text:?}"
                    );
                }
            }
        }
    }
    // Numbers at and beyond the edges of u32 and i64.
    for (flag, value) in [
        ("--batch", "9223372036854775808"),
        ("--batch", "99999999999999999999999999"),
        ("--batch", "1e3"),
        ("--batch", " 1"),
        ("--batch", "+1"),
        ("--batch", "0x10"),
        ("--chunk", "4294967296"),
        ("--chunk", "-0"),
        ("--chunk", "1.5"),
    ] {
        let args: Vec<&str> = if flag == "--batch" {
            vec!["trash", "apply", "--batch", value]
        } else {
            vec!["trash", "apply", "--batch", "1", flag, value]
        };
        let o = h.run(&args);
        assert!(
            [2, 8].contains(&code(&o)),
            "{flag} {value}: exit {}\n{}",
            code(&o),
            stderr(&o)
        );
    }
    for max in ["-1", "4294967296", "100000.0", "0100001"] {
        let o = h.run(&["trash", "plan", "--node", "domain=a.com", "--max", max]);
        assert_eq!(code(&o), 2, "--max {max}: {}", stderr(&o));
    }
    assert_eq!(
        h.gmail().imap_connections(),
        connections,
        "a usage error or a local refusal opened a connection"
    );
    h.gmail().assert_read_only();
}

#[test]
fn an_unknown_account_and_an_empty_database_are_clean_answers() {
    let h = scanned();
    let o = h.run(&["trash", "status", "--email", "nobody@example.com", "--json"]);
    assert_eq!(code(&o), 3, "{}", stderr(&o));
    // No batch yet: the list is empty and the exit code 0.
    let v = ok_json(&h.run(&["trash", "status", "--json"]));
    assert_eq!(v["batches"].as_array().map(Vec::len), Some(0), "{v}");
    let text = h.run(&["trash", "status"]);
    assert_eq!(code(&text), 0, "{}", stderr(&text));
    assert!(!stdout(&text).contains('\u{1b}'));
    h.gmail().assert_read_only();
}

#[test]
fn the_human_move_report_names_what_moved_and_how_to_get_it_back() {
    let h = scanned();
    let (domain, _) = busiest(&h);
    let (batch, confirm, uids) = plan(&h, &domain);
    let before = h.gmail().snapshot(EMAIL).unwrap();
    let mark = h.gmail().log_mark();
    let b = batch.to_string();
    let o = h.run(&[
        "trash",
        "apply",
        "--batch",
        &b,
        "--confirm",
        &confirm,
        "--chunk",
        "50",
        "--seed",
        "7",
        "--no-progress",
    ]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let text = format!("{}{}", stdout(&o), stderr(&o));
    assert!(
        text.to_lowercase().contains("trash"),
        "the report must say where the mail went:\n{text}"
    );
    assert!(
        !text
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\r' && c != '\t'),
        "{text:?}"
    );
    h.gmail()
        .assert_trash_moves_only(&TrashAllowed::new(uids.clone()).confirmed_at(mark));
    h.gmail().assert_conservation(&before, &uids);
    h.gmail().assert_no_other_write(&before);
    h.gmail().assert_no_password_login();
}
