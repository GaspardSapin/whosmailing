//! `whosmailing sync` against a fake Gmail that changes between two runs (spec 05 sections 7 and 10, I17 to I19):
//! read marks and labels, new mail, deletions, a run that cannot read some changes (exit 9), hostile answers
//! (exit 8, nothing deleted), a server without `CONDSTORE`, a changed `UIDVALIDITY`, the daily budget and
//! Ctrl-C. Every test ends with the read-only oracles of the fake: no write verb, no password `LOGIN`, and the
//! digest of the mailbox (flags, labels, UIDs) equal to what the test left before the sync.

use std::process::Output;

use crate::support::{Harness, code, err_code, ok_json};
use serde_json::Value;
use whosmailing_fake_imap::{
    ChangesPoison, FakeAccount, FakeConfig, Fault, Locale, MessageLayout, Mutation, Profile,
    SearchPoison,
};

const EMAIL: &str = "me@gmail.com";
const ALL_MAIL: &str = "[Gmail]/All Mail";
const MESSAGES: u32 = 600;
/// Flags that keep a run small and fast.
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

/// A signed-in fake with `messages` messages, already scanned completely.
fn scanned(messages: u32) -> Harness {
    let account = FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
        .with_scan_layout(MessageLayout::new(messages, messages + messages / 2));
    let h = Harness::start(FakeConfig::default().locale(Locale::En).account(account));
    let o = h.login(EMAIL, &["--json"]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let v = ok_json(&h.run(&args("scan", &[])));
    assert_eq!(v["report"]["summary"]["complete"], true);
    assert_eq!(v["report"]["status"]["kind"], "scan");
    h
}

/// The end-of-test oracles: nothing the client sent can write, and no flag or label moved since `before`.
fn finish(h: &Harness, before: u64) {
    h.gmail().assert_read_only();
    h.gmail().assert_no_password_login();
    h.gmail().assert_mailbox_digest_unchanged(ALL_MAIL, before);
}

fn digest(h: &Harness) -> u64 {
    h.gmail().mailbox_digest(ALL_MAIL).expect("a digest")
}

/// `whosmailing query` on the database only (no fake needed): the JSON of one level.
fn query(h: &Harness, extra: &[&str]) -> Value {
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_whosmailing"))
        .args(["query", "--json", "--surface", "count"])
        .args(extra)
        .arg("--db")
        .arg(&h.db)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("spawn whosmailing query");
    ok_json(&o)
}

/// Messages and unread messages the database holds, as `whosmailing query` counts them (the model, not a counter).
fn counts(h: &Harness) -> (u64, u64) {
    let totals = &query(h, &[])["totals"];
    (
        totals["count"].as_u64().expect("count"),
        totals["unread"].as_u64().expect("unread"),
    )
}

/// UIDs of messages the fake holds that satisfy `keep`.
fn uids_where(
    h: &Harness,
    keep: impl Fn(&whosmailing_fake_imap::GeneratedMessage) -> bool,
) -> Vec<u32> {
    h.gmail()
        .messages(ALL_MAIL)
        .iter()
        .filter(|m| keep(m))
        .map(|m| m.uid)
        .collect()
}

fn unread_uids(h: &Harness) -> Vec<u32> {
    uids_where(h, |m| !m.flags.contains(&"\\Seen"))
}

fn mutate(h: &Harness, ops: &[Mutation]) {
    h.gmail().mutate(EMAIL, ALL_MAIL, ops).expect("mutate");
}

fn sync_of(v: &Value) -> &Value {
    &v["report"]["status"]["sync"]
}

#[test]
fn read_marks_and_labels_are_applied_and_nothing_else_moves() {
    let h = scanned(MESSAGES);
    let (total0, unread0) = counts(&h);
    assert_eq!(total0, u64::from(MESSAGES));
    let unread = unread_uids(&h);
    assert!(unread.len() >= 5, "the fake has unread mail");
    mutate(
        &h,
        &[
            Mutation::MarkSeen(unread[0]),
            Mutation::MarkSeen(unread[1]),
            Mutation::MarkSeen(unread[2]),
            Mutation::AddLabel(unread[3], "Receipts".to_owned()),
            Mutation::AddLabel(unread[4], "Receipts".to_owned()),
        ],
    );
    let before = digest(&h);
    let v = ok_json(&h.run(&args("sync", &[])));
    let status = &v["report"]["status"];
    assert_eq!(
        (status["kind"].as_str(), status["phase"].as_str()),
        (Some("sync"), Some("done"))
    );
    assert_eq!(sync_of(&v)["updated"], 5);
    assert_eq!(sync_of(&v)["newMessages"], 0);
    assert_eq!(sync_of(&v)["removed"], 0);
    assert_eq!(sync_of(&v)["upToDate"], false);
    assert_eq!(sync_of(&v)["complete"], true);
    assert!(
        status["revision"].as_u64().is_some_and(|r| r > 0),
        "{status}"
    );
    assert!(v["report"]["summary"]["lastSyncAt"].is_i64());
    assert_eq!(v["report"]["summary"]["messages"], MESSAGES);
    let (total, unread_now) = counts(&h);
    assert_eq!((total, unread_now), (total0, unread0 - 3));
    // A read mark does not change the count, so no deletion search ran.
    assert!(
        h.gmail().search_log().is_empty(),
        "no SEARCH without a count gap"
    );
    // The base advanced: the same sync again finds nothing.
    let again = ok_json(&h.run(&args("sync", &[])));
    assert_eq!(sync_of(&again)["upToDate"], true);
    assert_eq!(counts(&h).1, unread0 - 3);
    finish(&h, before);
}

#[test]
fn new_mail_is_fetched_by_the_tail() {
    let h = scanned(MESSAGES);
    mutate(&h, &[Mutation::Append(25)]);
    let before = digest(&h);
    let v = ok_json(&h.run(&args("sync", &[])));
    assert_eq!(sync_of(&v)["newMessages"], 25);
    assert_eq!(sync_of(&v)["updated"], 0);
    assert_eq!(sync_of(&v)["complete"], true);
    assert_eq!(v["report"]["status"]["messagesDone"], 25);
    assert_eq!(v["report"]["summary"]["messages"], MESSAGES + 25);
    assert_eq!(counts(&h).0, u64::from(MESSAGES) + 25);
    finish(&h, before);
}

#[test]
fn deletions_are_found_by_the_count_gate_and_removed_locally_only() {
    let h = scanned(MESSAGES);
    let uids = h.gmail().existing_uids(ALL_MAIL);
    mutate(
        &h,
        &[
            Mutation::Delete(uids[10]),
            Mutation::Delete(uids[200]),
            Mutation::Delete(uids[300]),
            Mutation::Delete(uids[599]),
        ],
    );
    let before = digest(&h);
    let v = ok_json(&h.run(&args("sync", &[])));
    assert_eq!(sync_of(&v)["removed"], 4);
    assert_eq!(sync_of(&v)["complete"], true);
    assert_eq!(sync_of(&v)["stage"], "deletions");
    assert_eq!(v["report"]["summary"]["messages"], MESSAGES - 4);
    assert_eq!(counts(&h).0, u64::from(MESSAGES) - 4);
    let searches = h.gmail().search_log();
    assert!(!searches.is_empty() && searches.iter().all(|s| s.criteria_exact));
    // Nothing was written to Gmail: it still holds what is left, and the scan status agrees.
    assert_eq!(
        h.gmail().existing_uids(ALL_MAIL).len(),
        (MESSAGES - 4) as usize
    );
    let status = ok_json(&h.run(&["scan", "status", "--json"]));
    assert_eq!(status["summary"]["messages"], MESSAGES - 4);
    finish(&h, before);
}

#[test]
fn every_kind_of_change_at_once_and_a_swap_is_found_by_the_gate() {
    let h = scanned(MESSAGES);
    let unread = unread_uids(&h);
    // The deleted message is a read one, so it is not also counted as a change.
    let read = uids_where(&h, |m| m.flags.contains(&"\\Seen"));
    mutate(
        &h,
        &[
            Mutation::MarkSeen(unread[0]),
            Mutation::AddLabel(unread[1], "Travel".to_owned()),
            Mutation::Delete(read[5]),
            Mutation::Append(7),
        ],
    );
    let before = digest(&h);
    let v = ok_json(&h.run(&args("sync", &[])));
    let s = sync_of(&v);
    assert_eq!(
        (
            s["newMessages"].as_u64(),
            s["updated"].as_u64(),
            s["removed"].as_u64()
        ),
        (Some(7), Some(2), Some(1))
    );
    assert_eq!(s["complete"], true);
    assert_eq!(v["report"]["summary"]["messages"], MESSAGES - 1 + 7);
    h.gmail().assert_mailbox_digest_unchanged(ALL_MAIL, before);
    // One message leaves and one arrives: the tail runs first, so the local count is one too high and the gate
    // fires without `--verify`.
    mutate(&h, &[Mutation::Delete(read[20]), Mutation::Append(1)]);
    let swap = digest(&h);
    let found = ok_json(&h.run(&args("sync", &[])));
    assert_eq!(sync_of(&found)["newMessages"], 1);
    assert_eq!(sync_of(&found)["removed"], 1);
    assert_eq!(sync_of(&found)["complete"], true);
    assert_eq!(counts(&h).0, u64::from(MESSAGES) - 2 + 8);
    finish(&h, swap);
}

#[test]
fn unreadable_changes_exit_9_keep_the_base_and_the_rerun_finishes() {
    let h = scanned(MESSAGES);
    let unread = unread_uids(&h);
    mutate(
        &h,
        &[Mutation::MarkSeen(unread[0]), Mutation::MarkSeen(unread[1])],
    );
    let before = digest(&h);
    let (_, unread0) = counts(&h);
    h.gmail()
        .set_faults(vec![Fault::PoisonChanges(ChangesPoison::Garbage)]);
    let o = h.run(&args("sync", &[]));
    assert_eq!(code(&o), 9, "{}", stderr(&o));
    assert_eq!(err_code(&o), "scanIncomplete");
    let v: Value = serde_json::from_slice(&o.stdout).expect("the report is on stdout at exit 9");
    assert_eq!(v["report"]["status"]["phase"], "done");
    assert_eq!(sync_of(&v)["complete"], false);
    assert!(
        sync_of(&v)["changesSkipped"]
            .as_u64()
            .is_some_and(|n| n > 0),
        "{v}"
    );
    // The fault is gone: the same command reads every change again, and now the base advances.
    h.gmail().set_faults(Vec::new());
    let again = ok_json(&h.run(&args("sync", &[])));
    assert_eq!(sync_of(&again)["complete"], true);
    assert!(again["report"]["summary"]["lastSyncAt"].is_i64());
    assert_eq!(
        counts(&h).1,
        unread0 - 2,
        "both read marks are in the database"
    );
    finish(&h, before);
}

/// What a hostile `SEARCH` answer does: a well-formed list that disagrees with `EXISTS` fails the totals check
/// (exit 8, `SyncInconsistent`); a malformed list gives the window up (exit 9, the sync is incomplete). In both
/// cases nothing is deleted and the base does not advance.
#[test]
fn a_hostile_search_answer_deletes_nothing() {
    for (poison, exit) in [
        (SearchPoison::Empty, 8),
        (SearchPoison::Truncated, 8),
        (SearchPoison::Unsorted, 9),
        (SearchPoison::Duplicate, 9),
        (SearchPoison::OutOfRange, 9),
        (SearchPoison::Garbage, 9),
        (SearchPoison::TooMany, 9),
    ] {
        let h = scanned(MESSAGES);
        let uids = h.gmail().existing_uids(ALL_MAIL);
        mutate(&h, &[Mutation::Delete(uids[3]), Mutation::Delete(uids[4])]);
        let before = digest(&h);
        let (total0, _) = counts(&h);
        h.gmail().set_faults(vec![Fault::PoisonSearch(poison)]);
        let o = h.run(&args("sync", &[]));
        assert_eq!(code(&o), exit, "{poison:?}: {}", stderr(&o));
        if exit == 8 {
            assert_eq!(err_code(&o), "imapProtocol", "{poison:?}");
            assert!(o.stdout.is_empty(), "{poison:?}");
        } else {
            assert_eq!(err_code(&o), "scanIncomplete", "{poison:?}");
            let v: Value = serde_json::from_slice(&o.stdout).expect("the report is on stdout");
            assert_eq!(sync_of(&v)["complete"], false, "{poison:?}");
            assert_eq!(sync_of(&v)["removed"], 0, "{poison:?}");
        }
        assert!(
            !stderr(&o).contains("panicked"),
            "{poison:?}: {}",
            stderr(&o)
        );
        // Nothing deleted: the local database still holds both messages, and the base did not move.
        assert_eq!(counts(&h).0, total0, "{poison:?}");
        let status = ok_json(&h.run(&["scan", "status", "--json"]));
        assert_eq!(status["summary"]["messages"], MESSAGES, "{poison:?}");
        assert_eq!(
            status["summary"]["lastSyncAt"],
            Value::Null,
            "{poison:?}: the base did not advance"
        );
        // Healthy again: the same command deletes them.
        h.gmail().set_faults(Vec::new());
        let v = ok_json(&h.run(&args("sync", &[])));
        assert_eq!(sync_of(&v)["removed"], 2, "{poison:?}");
        finish(&h, before);
    }
}

#[test]
fn a_server_without_condstore_fails_with_exit_8_and_says_scan_restart() {
    let h = scanned(MESSAGES);
    let unread = unread_uids(&h);
    mutate(&h, &[Mutation::MarkSeen(unread[0])]);
    let before = digest(&h);
    h.gmail().set_faults(vec![Fault::NoCondstore]);
    let o = h.run(&args("sync", &[]));
    assert_eq!(code(&o), 8, "{}", stderr(&o));
    assert_eq!(err_code(&o), "imapProtocol");
    assert!(stderr(&o).contains("scan --restart"), "{}", stderr(&o));
    let status = ok_json(&h.run(&["scan", "status", "--json"]));
    assert_eq!(status["summary"]["lastSyncAt"], Value::Null);
    finish(&h, before);
}

#[test]
fn a_changed_uidvalidity_is_refused_by_sync_and_restarts_a_scan() {
    let h = scanned(MESSAGES);
    mutate(&h, &[Mutation::NewUidValidity(4_242)]);
    let before = digest(&h);
    let o = h.run(&args("sync", &[]));
    assert_eq!(code(&o), 8, "{}", stderr(&o));
    assert_eq!(err_code(&o), "scanRefused");
    assert!(stderr(&o).contains("full scan"), "{}", stderr(&o));
    assert_eq!(counts(&h).0, u64::from(MESSAGES), "nothing was touched");
    let v = ok_json(&h.run(&args("scan", &[])));
    assert_eq!(v["report"]["status"]["kind"], "scan");
    assert_eq!(v["report"]["status"]["restarted"], true);
    assert_eq!(v["report"]["status"]["messagesDone"], MESSAGES);
    finish(&h, before);
}

#[test]
fn the_daily_budget_stops_a_sync_with_exit_9_and_the_rerun_finishes() {
    let h = scanned(MESSAGES);
    mutate(&h, &[Mutation::Append(5_000)]);
    let before = digest(&h);
    let mut a = args("sync", &["--daily-limit-mb", "1"]);
    a.extend(["--connections", "1"]);
    let o = h.run(&a);
    assert_eq!(code(&o), 9, "{}", stderr(&o));
    let v: Value = serde_json::from_slice(&o.stdout).expect("the report is on stdout at exit 9");
    assert_eq!(v["report"]["status"]["kind"], "sync");
    assert_eq!(v["report"]["status"]["phase"], "stopped");
    assert_eq!(v["report"]["status"]["stopReason"], "dailyBudget");
    assert_eq!(v["report"]["summary"]["lastSyncAt"], Value::Null);
    let v = ok_json(&h.run(&args("sync", &[])));
    assert_eq!(v["report"]["status"]["phase"], "done");
    assert_eq!(sync_of(&v)["complete"], true);
    assert_eq!(counts(&h).0, u64::from(MESSAGES) + 5_000);
    finish(&h, before);
}

/// Ctrl-C is a clean stop (exit 9) or the sync was already done (exit 0); the base moves only on a finished
/// run and the same command then finishes. Unix only: a console signal cannot be sent to a child on Windows.
#[cfg(unix)]
#[test]
fn ctrl_c_stops_a_sync_cleanly_and_the_same_command_finishes() {
    let h = scanned(MESSAGES);
    mutate(&h, &[Mutation::Append(5_000)]);
    let before = digest(&h);
    let mut cmd = h.command(&args("sync", &["--connections", "1"]), true);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let child = cmd.spawn().expect("spawn");
    std::thread::sleep(std::time::Duration::from_millis(200));
    // The `kill` shell utility, not an FFI call (the crate denies `unsafe`).
    let sent = std::process::Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("kill");
    assert!(sent.success());
    let o = child.wait_with_output().expect("wait");
    assert!(matches!(code(&o), 0 | 9), "{}", stderr(&o));
    let again = ok_json(&h.run(&args("sync", &[])));
    assert_eq!(again["report"]["status"]["phase"], "done");
    assert_eq!(counts(&h).0, u64::from(MESSAGES) + 5_000);
    finish(&h, before);
}
