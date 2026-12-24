//! Module `qa_amend` of the `trash_cli` binary: QA step 7, round 2 (`make qa-step7`), black-box attacks on the
//! 2026-12-20 amendment seen from the terminal (`docs/specs/07-trash.md` section 10, D10, D14, D20):
//!
//! - a dry run of a batch planned with `--include-starred` prints its code and a warning, and the process exits 0;
//! - `--confirm CODE` is the CLI's confirmation (no second prompt, no window), and applies that batch;
//! - a draft is protected on the CLI path too, an unprotected batch included;
//! - the exit codes did not move (0, 2, 3, 8);
//! - a hidden Trash (`FakeAccount::hide_trash`) is refused with exit 8 before anything is written.
//!
//! Every test ends with the fake's oracles. No test passes `--real-account`.

use std::collections::BTreeMap;
use std::process::Output;

use serde_json::Value;
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, GeneratedMessage, Locale, MessageLayout, Mutation, Profile, Snapshot,
    TrashAllowed, TrashMoveMode,
};

use crate::support::{Harness, code, err_code, ok_json};

const EMAIL: &str = "me@gmail.com";
const ALL_MAIL: &str = "[Gmail]/All Mail";
const SMALL: [&str; 3] = ["--seed", "7", "--no-progress"];

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn harness(account: FakeAccount) -> Harness {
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

fn account() -> FakeAccount {
    FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
        .with_scan_layout(MessageLayout::new(900, 1400).seed(31))
}

fn scanned() -> Harness {
    harness(account())
}

fn is_sent(m: &GeneratedMessage) -> bool {
    m.labels.iter().any(|l| l == "\\Sent")
}

fn busiest(h: &Harness) -> (String, Vec<GeneratedMessage>) {
    let mut by: BTreeMap<String, Vec<GeneratedMessage>> = BTreeMap::new();
    for m in h.gmail().messages(ALL_MAIL) {
        if let Some(d) = m.expected_registrable.clone() {
            by.entry(d).or_default().push(m);
        }
    }
    by.into_iter()
        .max_by_key(|(d, v)| (v.len(), std::cmp::Reverse(d.clone())))
        .expect("messages")
}

fn plan(h: &Harness, domain: &str, extra: &[&str]) -> Value {
    let node = format!("domain={domain}");
    let mut args = vec![
        "trash",
        "plan",
        "--group-by",
        "domain,sender",
        "--node",
        node.as_str(),
        "--json",
    ];
    args.extend(extra);
    ok_json(&h.run(&args))
}

fn apply(h: &Harness, batch: i64, confirm: Option<&str>, json: bool) -> Output {
    let batch = batch.to_string();
    let mut args = vec!["trash", "apply", "--batch", batch.as_str(), "--chunk", "50"];
    args.extend(SMALL);
    if json {
        args.push("--json");
    }
    if let Some(c) = confirm {
        args.extend(["--confirm", c]);
    }
    h.run(&args)
}

fn snapshot(h: &Harness) -> Snapshot {
    h.gmail().snapshot(EMAIL).expect("account")
}

fn finish_read_only(h: &Harness) {
    h.gmail().assert_read_only();
    assert!(h.gmail().move_records().is_empty());
    assert!(h.gmail().select_records().is_empty());
    h.gmail().assert_no_password_login();
}

#[test]
fn the_dry_run_of_an_unprotected_batch_prints_its_code_and_a_warning_and_exits_0() {
    let h = scanned();
    let (domain, _) = busiest(&h);
    let p = plan(&h, &domain, &["--include-starred"]);
    let batch = p["plan"]["batchId"].as_i64().unwrap();
    let code_text = p["plan"]["confirmCode"].as_str().unwrap().to_owned();

    let human = apply(&h, batch, None, false);
    assert_eq!(code(&human), 0, "{}", stderr(&human));
    let text = format!("{}{}", stdout(&human), stderr(&human));
    assert!(text.contains("NOT protected"), "{text}");
    assert!(
        text.contains(&code_text),
        "the code stays next to the warning: {text}"
    );

    let json = ok_json(&apply(&h, batch, None, true));
    assert_eq!(json["report"]["mode"], "dryRun");
    assert_eq!(json["report"]["confirmCode"], code_text.as_str());
    assert_eq!(json["report"]["starredProtected"], false, "{json}");
    finish_read_only(&h);
}

#[test]
fn a_protected_batch_dry_run_has_no_warning_and_no_extra_key() {
    let h = scanned();
    let (domain, _) = busiest(&h);
    let p = plan(&h, &domain, &[]);
    let batch = p["plan"]["batchId"].as_i64().unwrap();
    let human = apply(&h, batch, None, false);
    let text = format!("{}{}", stdout(&human), stderr(&human));
    assert!(!text.contains("NOT protected"), "{text}");
    let json = ok_json(&apply(&h, batch, None, true));
    assert!(json["report"].get("starredProtected").is_none(), "{json}");
    let mut keys: Vec<&str> = json["report"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["batchId", "confirmCode", "mode", "verify"]);
    finish_read_only(&h);
}

#[test]
fn confirm_is_the_whole_confirmation_for_an_unprotected_batch_and_a_draft_still_stays() {
    let h = scanned();
    let (domain, messages) = busiest(&h);
    let p = plan(&h, &domain, &["--include-starred"]);
    let batch = p["plan"]["batchId"].as_i64().unwrap();
    let confirm = p["plan"]["confirmCode"].as_str().unwrap().to_owned();
    let planned: Vec<u32> = {
        let mut v: Vec<u32> = messages
            .iter()
            .filter(|m| !m.flags.contains(&"\\Draft") && !is_sent(m))
            .map(|m| m.uid)
            .collect();
        v.sort_unstable();
        v
    };
    assert_eq!(p["plan"]["count"], planned.len(), "{p}");
    // After the plan: one planned message becomes a draft on Gmail.
    let draft = planned[0];
    h.gmail()
        .mutate(EMAIL, ALL_MAIL, &[Mutation::SetDraft(draft, true)])
        .unwrap();
    let before = snapshot(&h);
    let mark = h.gmail().log_mark();
    let o = apply(&h, batch, Some(&confirm), true);
    let v = ok_json(&o);
    let moved: Vec<u32> = planned.iter().copied().filter(|u| *u != draft).collect();
    let summary = &v["report"]["summary"]["trash"];
    assert_eq!(summary["state"], "done", "{v}");
    assert_eq!(summary["moved"], moved.len(), "{v}");
    assert_eq!(summary["protected"], 1, "{v}");
    h.gmail()
        .assert_trash_moves_only(&TrashAllowed::new(moved.clone()).confirmed_at(mark));
    h.gmail().assert_conservation(&before, &moved);
    h.gmail().assert_no_other_write(&before);
    h.gmail().assert_no_password_login();
}

#[test]
fn the_exit_codes_of_the_refusals_did_not_move() {
    let h = scanned();
    let (domain, _) = busiest(&h);
    let p = plan(&h, &domain, &[]);
    let batch = p["plan"]["batchId"].as_i64().unwrap();
    // 8: an unknown batch, a wrong code.
    let o = apply(&h, 9999, None, true);
    assert_eq!((code(&o), err_code(&o).as_str()), (8, "trashRefused"));
    let o = apply(&h, batch, Some("000000000000"), true);
    assert_eq!((code(&o), err_code(&o).as_str()), (8, "trashRefused"));
    // 2: a malformed code, a missing batch value.
    for bad in ["xyz", "ABCDEF012345", "0123456789a", "0123456789abc", ""] {
        let o = apply(&h, batch, Some(bad), true);
        assert_eq!(code(&o), 2, "{bad:?}: {}", stderr(&o));
    }
    // 0: status, a dry run.
    assert_eq!(code(&h.run(&["trash", "status", "--json"])), 0);
    assert_eq!(code(&apply(&h, batch, None, true)), 0);
    finish_read_only(&h);
}

#[test]
fn a_hidden_trash_is_refused_with_exit_8_before_anything_is_written() {
    let h = harness(account().hide_trash());
    let (domain, _) = busiest(&h);
    // The plan is local: it works without a Trash.
    let p = plan(&h, &domain, &[]);
    let batch = p["plan"]["batchId"].as_i64().unwrap();
    let confirm = p["plan"]["confirmCode"].as_str().unwrap().to_owned();
    for c in [None, Some(confirm.as_str())] {
        let o = apply(&h, batch, c, true);
        assert_eq!(code(&o), 8, "{c:?}: {}", stderr(&o));
        assert_eq!(err_code(&o), "trashRefused");
        assert!(
            stderr(&o).contains("Trash folder is hidden"),
            "{}",
            stderr(&o)
        );
    }
    let status = ok_json(&h.run(&["trash", "status", "--json"]));
    assert_eq!(status["batches"][0]["state"], "draft", "{status}");
    finish_read_only(&h);
}
