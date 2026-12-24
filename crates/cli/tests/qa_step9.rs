//! QA step 9, CLI (`make qa-step9`): the real `whosmailing` binary against the fake Gmail (`--app-passwords`), written
//! from `docs/specs/09-app-password.md` section 10 and the invariants I60 to I69, I74, I78. No OAuth client is ever
//! configured for the app-password journey.
//!
//! - the whole journey with no client: login, status, scan, sync, attachments, Trash move plan, dry run, move, logout,
//!   login again;
//! - every shape of text on stdin and what the refusal says;
//! - refusals before and during each kind of run, with exact attempt counts, then a new password and a finished run;
//! - switching both ways, the sentinel in every output and file, an account of 0.9.1.
//!
//! The suite needs the cargo feature `fake-endpoints`; without it the file is empty.

#![cfg(feature = "fake-endpoints")]

mod support;

use std::collections::BTreeMap;
use std::process::{Command, Output, Stdio};

use serde_json::Value;
use support::{CHILD_TIMEOUT, Harness, code, err_code, files_under, ok_json};
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, Fault, GeneratedMessage, Locale, MessageLayout, Profile, TrashAllowed,
    TrashMoveMode,
};

const EMAIL: &str = "me@gmail.com";
const ALL_MAIL: &str = "[Gmail]/All Mail";
/// The password the fake accepts for `EMAIL`: an obvious constant, 16 letters.
const GOOD: &str = "fakepasswordtest";
const WRONG: &str = "wrongpasswordtry";
/// A well-formed password that is only a sentinel: it is accepted by the fake of the sentinel test.
const SENTINEL: &str = "sentinelpassword";

fn config(messages: u32) -> FakeConfig {
    FakeConfig::default()
        .locale(Locale::En)
        .app_passwords(true)
        .trash_move(TrashMoveMode::On)
        .account(
            FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
                .with_scan_layout(MessageLayout::new(messages, messages + messages / 2))
                .with_app_password(GOOD),
        )
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn app_password_files(h: &Harness) -> Vec<std::path::PathBuf> {
    files_under(&h.credentials_dir().join("app-passwords"))
}

fn login(h: &Harness, line: &str) -> Output {
    h.login_with_password(EMAIL, line, &["--json"])
}

fn scan(h: &Harness) -> Output {
    h.run(&[
        "scan",
        "--chunk",
        "50",
        "--seed",
        "7",
        "--no-progress",
        "--json",
    ])
}

fn sync(h: &Harness) -> Output {
    h.run(&[
        "sync",
        "--chunk",
        "50",
        "--seed",
        "7",
        "--no-progress",
        "--json",
    ])
}

fn attachments(h: &Harness) -> Output {
    h.run(&[
        "attachments",
        "--window",
        "50",
        "--seed",
        "7",
        "--no-progress",
        "--json",
    ])
}

fn is_sent(m: &GeneratedMessage) -> bool {
    m.labels.iter().any(|l| l == "\\Sent")
}

/// The busiest registrable domain and its unprotected UIDs.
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
        .expect("a domain");
    let mut uids: Vec<u32> = v
        .iter()
        .filter(|m| !m.flags.contains(&"\\Flagged") && !m.flags.contains(&"\\Draft") && !is_sent(m))
        .map(|m| m.uid)
        .collect();
    uids.sort_unstable();
    (domain, uids)
}

fn plan(h: &Harness) -> (i64, String, Vec<u32>) {
    let (domain, uids) = busiest(h);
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
        v["plan"]["batchId"].as_i64().expect("batch id"),
        v["plan"]["confirmCode"].as_str().expect("code").to_owned(),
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

/// Every file of the harness folder, outside the app-password store, must not hold the text.
fn assert_nowhere_on_disk(h: &Harness, secret: &str, what: &str) {
    let store = h.credentials_dir().join("app-passwords");
    for path in files_under(&h.dir) {
        if path.starts_with(&store) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let needle = secret.as_bytes();
        assert!(
            !bytes.windows(needle.len()).any(|w| w == needle),
            "{what}: {} holds the secret",
            path.display()
        );
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 1. the whole journey, no client
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_whole_journey_with_no_oauth_client_account_scan_sync_attachments_trash_logout_and_again() {
    let h = Harness::start(config(300));
    // add the account: typed the way Google shows it
    let v = ok_json(&login(&h, "fake pass word test"));
    assert_eq!(v["clientSource"], "none");
    assert_eq!(v["account"]["method"], "appPassword");
    let status = ok_json(&h.run(&["auth", "status", "--json"]));
    assert_eq!(status["accounts"][0]["account"]["method"], "appPassword");
    // scan, sync, attachments
    let o = scan(&h);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let o = sync(&h);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let o = attachments(&h);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    // Trash: plan (local), dry run, move
    let before = h.gmail().snapshot(EMAIL).expect("snapshot");
    let mark = h.gmail().log_mark();
    let (batch, confirm, uids) = plan(&h);
    assert!(uids.len() >= 6);
    let dry = apply(&h, batch, None);
    assert_eq!(code(&dry), 0, "{}", stderr(&dry));
    assert!(
        h.gmail().move_records().is_empty(),
        "a dry run moves nothing"
    );
    let moved = apply(&h, batch, Some(&confirm));
    assert_eq!(code(&moved), 0, "{}", stderr(&moved));
    assert_eq!(h.gmail().trash_messages(EMAIL).len(), uids.len());
    // logout, status, login again, sync
    let out = ok_json(&h.run(&["auth", "logout", "--email", EMAIL, "--json"]));
    assert_eq!(out["revoked"], false);
    assert!(app_password_files(&h).is_empty());
    let after = scan(&h);
    assert_ne!(code(&after), 0, "no credentials: not a success");
    assert!(!stderr(&after).is_empty());
    let again = ok_json(&login(&h, GOOD));
    assert_eq!(again["account"]["method"], "appPassword");
    let o = sync(&h);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    // The oracles of every earlier suite still hold for this method.
    h.gmail()
        .assert_trash_moves_only(&TrashAllowed::new(uids.clone()).confirmed_at(mark));
    h.gmail().assert_conservation(&before, &uids);
    h.gmail().assert_no_other_write(&before);
    h.gmail().assert_no_password_login();
    h.gmail().assert_secret_not_logged(GOOD);
    h.gmail().assert_plain_only_after_capability();
    assert_nowhere_on_disk(&h, GOOD, "journey");
}

// ---------------------------------------------------------------------------------------------------------------
// 2. every shape of text on stdin
// ---------------------------------------------------------------------------------------------------------------

fn raw_login(h: &Harness, bytes: &[u8]) -> Output {
    let mut cmd: Command = h.command(
        &[
            "auth",
            "login",
            "--email",
            EMAIL,
            "--app-password-stdin",
            "--json",
        ],
        true,
    );
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn");
    {
        use std::io::Write as _;
        let mut stdin = child.stdin.take().expect("stdin");
        // A child that stops reading early closes the pipe: the write error is expected for a huge input.
        let _ = stdin.write_all(bytes);
    }
    let started = std::time::Instant::now();
    loop {
        if child.try_wait().expect("wait").is_some() {
            break;
        }
        assert!(
            started.elapsed() < CHILD_TIMEOUT,
            "the command hangs on this input"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    child.wait_with_output().expect("output")
}

/// The password in four groups, padded with spaces to exactly `total` bytes (the line break excluded), then `end`.
fn padded_line(total: usize, end: &str) -> Vec<u8> {
    let core = "fake pass word test";
    let mut line = " ".repeat(total - core.len());
    line.push_str(core);
    assert_eq!(line.len(), total);
    line.push_str(end);
    line.into_bytes()
}

#[test]
fn text_a_beginner_pastes_is_accepted_when_it_is_the_password_in_any_of_its_usual_clothes() {
    let accepted: Vec<(&str, Vec<u8>)> = vec![
        ("plain", GOOD.as_bytes().to_vec()),
        ("plain and LF", format!("{GOOD}\n").into_bytes()),
        (
            "plain and CRLF (PowerShell, cmd)",
            format!("{GOOD}\r\n").into_bytes(),
        ),
        ("no line break at all", GOOD.as_bytes().to_vec()),
        ("four groups", b"fake pass word test\n".to_vec()),
        (
            "groups, double spaces",
            b"fake  pass  word  test\n".to_vec(),
        ),
        ("tabs", b"fake\tpass\tword\ttest\n".to_vec()),
        (
            "NBSP groups",
            "fake\u{a0}pass\u{a0}word\u{a0}test\n".as_bytes().to_vec(),
        ),
        ("spaces around", b"   fake pass word test   \n".to_vec()),
        (
            "zero-width characters between the groups",
            "fake\u{200b}pass\u{200c}word\u{200d}test\u{2060}\n"
                .as_bytes()
                .to_vec(),
        ),
        (
            "thin spaces",
            "fake\u{2009}pass\u{2009}word\u{2009}test\n"
                .as_bytes()
                .to_vec(),
        ),
        (
            "narrow no-break spaces",
            "fake\u{202f}pass\u{202f}word\u{202f}test\n"
                .as_bytes()
                .to_vec(),
        ),
        (
            "a byte order mark in front",
            "\u{feff}fake pass word test\n".as_bytes().to_vec(),
        ),
        (
            "a bidi override around the groups",
            "\u{202e}fake pass\u{202c} \u{2066}word test\u{2069}\n"
                .as_bytes()
                .to_vec(),
        ),
        ("exactly 256 bytes with no line break", padded_line(256, "")),
        ("255 bytes then a line feed", padded_line(255, "\n")),
    ];
    for (name, bytes) in accepted {
        let h = Harness::start(config(20));
        let o = raw_login(&h, &bytes);
        assert_eq!(code(&o), 0, "{name}: {}", stderr(&o));
        assert_eq!(h.gmail().auth_attempts(), 1, "{name}");
        assert_eq!(app_password_files(&h).len(), 1, "{name}");
    }
}

/// QA-S9-3. Spec 09 section 10 and I74: the line read from stdin is "at most 256 bytes". A line whose text is exactly
/// 256 bytes is accepted without a line break but refused as too long when it ends with the usual LF or CRLF, because
/// the cap counts the terminator (`read_line` reads 257 bytes). The text is the same; only the Enter key differs.
/// Reproduced: exit 2 `appPasswordFormat` for both terminated forms. Very low severity (a real code is 16 letters).
#[test]
fn a_line_of_exactly_256_bytes_is_accepted_with_its_line_break() {
    for (name, bytes) in [
        ("LF", padded_line(256, "\n")),
        ("CRLF", padded_line(256, "\r\n")),
    ] {
        let h = Harness::start(config(20));
        let o = raw_login(&h, &bytes);
        assert_eq!(code(&o), 0, "256 bytes then {name}: {}", stderr(&o));
    }
}

#[test]
fn text_that_is_not_the_password_is_refused_before_anything_with_a_message_that_says_what_to_do() {
    let long = "a".repeat(1_000_000);
    let shapes: Vec<(&str, Vec<u8>)> = vec![
        ("empty line", b"\n".to_vec()),
        ("nothing at all", Vec::new()),
        ("only spaces", b"        \n".to_vec()),
        ("15 letters", b"fakepasswordtes\n".to_vec()),
        ("17 letters", b"fakepasswordtestt\n".to_vec()),
        ("capitals", b"FAKEPASSWORDTEST\n".to_vec()),
        ("mixed capitals", b"Fakepasswordtest\n".to_vec()),
        ("digits", b"fakepassword1234\n".to_vec()),
        ("accents", "fakepasswordtést\n".as_bytes().to_vec()),
        ("a NUL inside", b"fakepass\0wordtest\n".to_vec()),
        ("not UTF-8", vec![0xff, 0xfe, 0x66, 0x61, 0x6b, 0x65, b'\n']),
        (
            "a real-looking Google password",
            b"Tr0ub4dor&3 correct horse\n".to_vec(),
        ),
        (
            "a long passphrase",
            b"correct horse battery staple again and again and again\n".to_vec(),
        ),
        ("quoted", b"\"fakepasswordtest\"\n".to_vec()),
        ("the e-mail address", format!("{EMAIL}\n").into_bytes()),
        (
            "256 bytes of letters",
            [vec![b'a'; 255], b"\n".to_vec()].concat(),
        ),
        (
            "257 bytes of letters",
            [vec![b'a'; 256], b"\n".to_vec()].concat(),
        ),
        ("257 bytes, the right letters", padded_line(257, "\n")),
        ("one megabyte", long.into_bytes()),
        (
            "one megabyte of lines",
            "abcd\n".repeat(200_000).into_bytes(),
        ),
    ];
    for (name, bytes) in shapes {
        let h = Harness::start(config(20));
        let o = raw_login(&h, &bytes);
        assert_eq!(code(&o), 2, "{name}: exit code, stderr: {}", stderr(&o));
        assert_eq!(err_code(&o), "appPasswordFormat", "{name}");
        let text = stderr(&o);
        // A useful message: it says what an app password is, and that a real password must not be typed.
        assert!(text.contains("16"), "{name}: {text}");
        assert!(text.to_lowercase().contains("lowercase"), "{name}: {text}");
        assert!(
            text.contains("never") || text.contains("must not"),
            "{name}: {text}"
        );
        // Nothing was echoed back: no 8-letter run of the input is in the message.
        let typed = String::from_utf8_lossy(&bytes).into_owned();
        let letters: String = typed
            .chars()
            .filter(char::is_ascii_alphabetic)
            .take(10)
            .collect();
        if letters.len() >= 10 && !letters.chars().all(|c| c == 'a') {
            assert!(
                !text.to_lowercase().contains(&letters.to_lowercase()),
                "{name}: the message repeats the input: {text}"
            );
        }
        assert!(
            text.len() < 2_000,
            "{name}: a message of {} bytes",
            text.len()
        );
        // Nothing happened: no connection, no database, no entry.
        assert_eq!(h.gmail().auth_attempts(), 0, "{name}");
        assert!(!h.db.exists(), "{name}: a database was created");
        assert!(app_password_files(&h).is_empty(), "{name}");
        assert!(stdout(&o).is_empty(), "{name}: {}", stdout(&o));
    }
}

#[test]
fn a_database_name_of_sixteen_letters_is_not_mistaken_for_a_password() {
    // `guard_arguments` refuses any argument of `auth login` that parses as an app password: a folder or file name
    // of exactly 16 lowercase letters is a legitimate argument.
    let h = Harness::start(config(10));
    // A relative name, so that the argument itself is exactly sixteen lowercase letters.
    let mut cmd = h.command(
        &[
            "auth",
            "login",
            "--email",
            EMAIL,
            "--app-password-stdin",
            "--json",
        ],
        false,
    );
    cmd.arg("--db").arg("whosmailingstore").current_dir(&h.dir);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn");
    {
        use std::io::Write as _;
        let mut stdin = child.stdin.take().expect("stdin");
        let _ = stdin.write_all(format!("{GOOD}\n").as_bytes());
    }
    let o = child.wait_with_output().expect("output");
    assert_eq!(
        code(&o),
        0,
        "a path that happens to have 16 lowercase letters must not be refused as a password: {}",
        stderr(&o)
    );
}

// ---------------------------------------------------------------------------------------------------------------
// 3. refusals, exact counts, the way back
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_wrong_code_is_exit_6_one_attempt_a_message_that_says_what_to_do_and_leaves_no_trace() {
    let h = Harness::start(config(20));
    let o = login(&h, WRONG);
    assert_eq!(code(&o), 6, "{}", stderr(&o));
    assert_eq!(err_code(&o), "appPasswordRejected");
    assert_eq!(h.gmail().auth_attempts(), 1);
    let text = stderr(&o).to_lowercase();
    assert!(
        text.contains("not try again") || text.contains("will not retry"),
        "the hint must say WhosMailing will not try again until a new code is entered: {text}"
    );
    for promise in [
        "one attempt",
        "once",
        "single attempt",
        "only attempt",
        "1 attempt",
    ] {
        assert!(
            !text.contains(promise),
            "the hint must never promise a number of attempts ({promise}): {text}"
        );
    }
    assert!(
        text.contains("new"),
        "the next step is to create a new password: {text}"
    );
    assert!(app_password_files(&h).is_empty());
    assert!(!h.db.exists());
    // The right one afterwards works.
    ok_json(&login(&h, GOOD));
    assert_eq!(h.gmail().auth_attempts(), 2);
}

#[test]
fn revoked_before_scan_sync_attachments_and_trash_is_one_attempt_a_clear_exit_and_a_rerun_after_a_new_password_finishes()
 {
    for kind in ["scan", "sync", "attachments", "dry run", "move"] {
        let h = Harness::start(config(300));
        ok_json(&login(&h, GOOD));
        assert_eq!(code(&scan(&h)), 0);
        let (batch, confirm, uids) = plan(&h);
        let before = h.gmail().snapshot(EMAIL).expect("snapshot");
        let mark = h.gmail().log_mark();
        let attempts = h.gmail().auth_attempts();
        // The user removes the password at Google.
        h.gmail()
            .set_faults(vec![Fault::AppPasswordRevokedAfter(0)]);
        let o = match kind {
            "scan" => scan(&h),
            "sync" => sync(&h),
            "attachments" => attachments(&h),
            "dry run" => apply(&h, batch, None),
            _ => apply(&h, batch, Some(&confirm)),
        };
        assert_eq!(code(&o), 6, "{kind}: {}", stderr(&o));
        assert_eq!(err_code(&o), "appPasswordRejected", "{kind}");
        assert_eq!(
            h.gmail().auth_attempts() - attempts,
            1,
            "{kind}: exactly one attempt"
        );
        assert!(h.gmail().move_records().is_empty(), "{kind}: nothing moved");
        let text = stderr(&o).to_lowercase();
        assert!(
            text.contains("new"),
            "{kind}: what to do next is missing: {text}"
        );
        // `auth status --check` is one more attempt, never two.
        let c = h.run(&["auth", "status", "--check", "--json"]);
        assert_eq!(
            h.gmail().auth_attempts() - attempts,
            2,
            "{kind}: the check is one attempt"
        );
        let _ = c;
        // A new password, then the same command finishes.
        h.gmail().set_faults(Vec::new());
        ok_json(&login(&h, GOOD));
        let o = match kind {
            "scan" => scan(&h),
            "sync" => sync(&h),
            "attachments" => attachments(&h),
            "dry run" => apply(&h, batch, None),
            _ => apply(&h, batch, Some(&confirm)),
        };
        assert_eq!(code(&o), 0, "{kind} after a new password: {}", stderr(&o));
        if kind == "move" {
            assert_eq!(h.gmail().trash_messages(EMAIL).len(), uids.len());
            h.gmail()
                .assert_trash_moves_only(&TrashAllowed::new(uids.clone()).confirmed_at(mark));
            h.gmail().assert_conservation(&before, &uids);
        }
        h.gmail().assert_no_password_login();
    }
}

#[test]
fn revoked_during_a_scan_a_sync_and_a_move_stops_with_progress_saved_and_the_same_command_finishes()
{
    // A scan with several connections: the start and one worker succeed, then the password is refused.
    let h = Harness::start(config(1_500));
    ok_json(&login(&h, GOOD));
    h.gmail()
        .set_faults(vec![Fault::AppPasswordRevokedAfter(2)]);
    let o = scan(&h);
    assert!(
        matches!(code(&o), 6 | 9),
        "scan: {} {}",
        code(&o),
        stderr(&o)
    );
    let attempts = h.gmail().auth_attempts();
    assert!(attempts <= 1 + 2 + 10, "{attempts} attempts");
    let status = ok_json(&h.run(&["scan", "status", "--json"]));
    assert_ne!(status["complete"], true, "{status}");
    h.gmail().set_faults(Vec::new());
    ok_json(&login(&h, GOOD));
    let o = scan(&h);
    assert_eq!(code(&o), 0, "{}", stderr(&o));

    // A move: the verification connection is accepted, a later one is refused.
    let h = Harness::start(config(400));
    ok_json(&login(&h, GOOD));
    assert_eq!(code(&scan(&h)), 0);
    let (batch, confirm, uids) = plan(&h);
    let before = h.gmail().snapshot(EMAIL).expect("snapshot");
    let mark = h.gmail().log_mark();
    h.gmail()
        .set_faults(vec![Fault::AppPasswordRevokedAfter(1)]);
    let o = apply(&h, batch, Some(&confirm));
    assert_ne!(
        code(&o),
        0,
        "a refused password cannot end as a success: {}",
        stderr(&o)
    );
    let moved_now: usize = h.gmail().move_records().iter().map(|r| r.moved.len()).sum();
    assert!(moved_now <= uids.len());
    h.gmail().set_faults(Vec::new());
    ok_json(&login(&h, GOOD));
    let o = apply(&h, batch, Some(&confirm));
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(h.gmail().trash_messages(EMAIL).len(), uids.len());
    let mut honoured: Vec<u32> = h
        .gmail()
        .move_records()
        .into_iter()
        .flat_map(|r| r.moved)
        .collect();
    honoured.sort_unstable();
    let n = honoured.len();
    honoured.dedup();
    assert_eq!(n, honoured.len(), "no UID moved twice");
    h.gmail()
        .assert_trash_moves_only(&TrashAllowed::new(uids.clone()).confirmed_at(mark));
    h.gmail().assert_conservation(&before, &uids);
    h.gmail().assert_no_other_write(&before);
}

// ---------------------------------------------------------------------------------------------------------------
// 4. switching, two accounts
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn switching_from_google_to_a_password_and_back_keeps_the_account_the_data_and_one_credential() {
    let h = Harness::start(config(120));
    let v = ok_json(&h.login(EMAIL, &["--json"]));
    assert_eq!(v["account"]["method"], "oauth");
    assert_eq!(code(&scan(&h)), 0);
    let to_password = login(&h, GOOD);
    let v = ok_json(&to_password);
    assert_eq!(v["account"]["method"], "appPassword");
    assert_eq!(v["account"]["id"], 1, "the same account row");
    // The old Google grant was removed here and Google confirmed it: nothing is left to tell the user.
    assert!(
        !stderr(&to_password).contains("note:"),
        "nothing is left of the old access, so no note: {}",
        stderr(&to_password)
    );
    let status = ok_json(&h.run(&["auth", "status", "--json"]));
    assert_eq!(status["accounts"].as_array().map(Vec::len), Some(1));
    assert_eq!(status["accounts"][0]["account"]["method"], "appPassword");
    // The data is untouched by the switch.
    let s = ok_json(&h.run(&["scan", "status", "--json"]));
    assert!(s.to_string().contains("120"), "{s}");
    let o = sync(&h);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    // And back to Google.
    let back = h.login(EMAIL, &["--json"]);
    let v = ok_json(&back);
    assert_eq!(v["account"]["method"], "oauth");
    assert!(
        app_password_files(&h).is_empty(),
        "the password is deleted by the switch"
    );
    // The old app password still works at Google until the user removes it there: the note says so, says where,
    // and never claims it was revoked.
    let note = stderr(&back).to_lowercase();
    assert!(
        note.contains("note:"),
        "a switch back must leave a note: {note}"
    );
    assert!(note.contains("app password"), "{note}");
    assert!(note.contains("still valid"), "{note}");
    assert!(
        note.contains("cannot revoke") || note.contains("delete it"),
        "{note}"
    );
    assert!(
        !note.contains("was revoked") && !note.contains("has been revoked"),
        "an app password is never claimed revoked: {note}"
    );
    assert!(
        !stdout(&back).to_lowercase().contains("still valid"),
        "the note is on stderr, stdout stays one JSON document"
    );
    // A new login with the same method says nothing about a replaced access.
    let same = h.login(EMAIL, &["--json"]);
    ok_json(&same);
    assert!(!stderr(&same).contains("note:"), "{}", stderr(&same));
    assert_eq!(code(&sync(&h)), 0);
    h.gmail().assert_no_password_login();
}

// ---------------------------------------------------------------------------------------------------------------
// 5. the sentinel
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_sentinel_is_in_no_output_no_file_and_no_server_log_on_success_and_on_failure() {
    let h = Harness::start(
        FakeConfig::default()
            .locale(Locale::En)
            .app_passwords(true)
            .trash_move(TrashMoveMode::On)
            .account(
                FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
                    .with_scan_layout(MessageLayout::new(200, 300))
                    .with_app_password(SENTINEL),
            )
            .account(
                FakeAccount::with_profile("other@gmail.com", Locale::En, Profile::Standard)
                    .with_app_password(GOOD),
            ),
    );
    let mut outputs: Vec<Output> = Vec::new();
    // failure: refused by the server (the sentinel typed for the other account)
    outputs.push(h.login_with_password("other@gmail.com", SENTINEL, &["--json"]));
    outputs.push(h.login_with_password("other@gmail.com", SENTINEL, &[]));
    // failure: a bad shape that contains the sentinel
    outputs.push(h.login_with_password(EMAIL, &format!("{SENTINEL}x"), &["--json"]));
    outputs.push(h.login_with_password(EMAIL, &SENTINEL.to_uppercase(), &[]));
    // success
    outputs.push(h.login_with_password(EMAIL, SENTINEL, &["--json"]));
    outputs.push(h.login_with_password(EMAIL, SENTINEL, &[]));
    outputs.push(scan(&h));
    outputs.push(sync(&h));
    outputs.push(attachments(&h));
    outputs.push(h.run(&["auth", "status", "--check", "--json"]));
    outputs.push(h.run(&["auth", "status"]));
    outputs.push(h.run(&["scan", "status"]));
    outputs.push(h.run(&["auth", "logout", "--email", EMAIL]));
    for o in &outputs {
        let all = format!("{}{}", stdout(o), stderr(o));
        assert!(
            !all.contains(SENTINEL),
            "an output holds the sentinel: {all}"
        );
        assert!(
            !all.to_lowercase().contains(&SENTINEL[..12]),
            "a piece of it: {all}"
        );
    }
    // as an argument: refused, and the refusal does not repeat it
    let o = h
        .command(
            &[
                "auth",
                "login",
                "--email",
                EMAIL,
                "--app-password",
                SENTINEL,
            ],
            true,
        )
        .stdin(Stdio::null())
        .output()
        .expect("spawn");
    assert_eq!(code(&o), 2);
    assert!(!format!("{}{}", stdout(&o), stderr(&o)).contains(SENTINEL));
    h.gmail().assert_secret_not_logged(SENTINEL);
    h.gmail().assert_no_password_login();
    assert_nowhere_on_disk(&h, SENTINEL, "after the commands");
}

// ---------------------------------------------------------------------------------------------------------------
// 6. the way it was in 0.9.1
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn an_oauth_account_still_works_with_the_new_binary_and_says_so() {
    let h = Harness::start(config(100));
    let v = ok_json(&h.login(EMAIL, &["--json"]));
    assert_eq!(v["account"]["method"], "oauth");
    assert_eq!(v["clientSource"], "fake");
    assert_eq!(code(&scan(&h)), 0);
    let status: Value = ok_json(&h.run(&["auth", "status", "--json"]));
    assert_eq!(status["accounts"][0]["account"]["method"], "oauth");
    let human = h.run(&["auth", "status"]);
    assert!(!stdout(&human).to_lowercase().contains("app password"));
    let out = ok_json(&h.run(&["auth", "logout", "--email", EMAIL, "--json"]));
    assert_eq!(out["revoked"], true);
    assert_eq!(out["method"], "oauth");
}

// ---------------------------------------------------------------------------------------------------------------
// 7. a killed move that the server finishes after the rerun started (the flaky `qa::a_process_killed_...` test)
// ---------------------------------------------------------------------------------------------------------------

/// The fake logs a `UID MOVE` when it receives it and applies it after its delay: a process killed in that gap
/// leaves a move the server completes later. A rerun that starts inside the gap sees the messages still in All Mail.
/// Whatever the timing, the run must end well, no UID may be honoured twice, nothing may be lost and, after a sync
/// or two, the database must agree with Gmail.
#[test]
fn a_rerun_that_starts_while_the_killed_runs_move_is_still_in_flight_ends_well_and_the_data_converges()
 {
    for slow_ms in [300u64, 1_500, 4_000] {
        let h = Harness::start(config(600));
        ok_json(&login(&h, GOOD));
        assert_eq!(code(&scan(&h)), 0);
        let (batch, confirm, uids) = plan(&h);
        assert!(uids.len() >= 6);
        let before = h.gmail().snapshot(EMAIL).expect("snapshot");
        let mark = h.gmail().log_mark();
        h.gmail().set_faults(vec![Fault::MoveSlow(slow_ms)]);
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
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while h.gmail().move_records().is_empty() {
            assert!(std::time::Instant::now() < deadline, "no MOVE within 30 s");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        child.kill().expect("kill");
        child.wait().expect("reap");
        h.gmail().set_faults(Vec::new());
        // The rerun starts at once, inside the gap of the killed move.
        let o = apply(&h, batch, Some(&confirm));
        let tag = format!("slow {slow_ms}");
        assert!(
            matches!(code(&o), 0 | 9),
            "{tag}: {} {}",
            code(&o),
            stderr(&o)
        );
        if code(&o) == 9 {
            let o = apply(&h, batch, Some(&confirm));
            assert_eq!(code(&o), 0, "{tag}: the next run finishes: {}", stderr(&o));
        }
        // Let the in-flight move of the killed process land, then converge.
        std::thread::sleep(std::time::Duration::from_millis(slow_ms + 300));
        let mut removed_total = 0u64;
        for _ in 0..2 {
            let s = ok_json(&sync(&h));
            removed_total += s["report"]["status"]["sync"]["removed"]
                .as_u64()
                .unwrap_or(0);
        }
        let last = ok_json(&sync(&h));
        assert_eq!(
            last["report"]["status"]["sync"]["removed"], 0,
            "{tag}: the database converges"
        );
        assert!(
            removed_total <= 2,
            "{tag}: at most the killed slice is left for the sync ({removed_total})"
        );
        assert_eq!(h.gmail().trash_messages(EMAIL).len(), uids.len(), "{tag}");
        let mut honoured: Vec<u32> = h
            .gmail()
            .move_records()
            .into_iter()
            .flat_map(|r| r.moved)
            .collect();
        honoured.sort_unstable();
        let n = honoured.len();
        honoured.dedup();
        assert_eq!(n, honoured.len(), "{tag}: no UID honoured twice");
        h.gmail()
            .assert_trash_moves_only(&TrashAllowed::new(uids.clone()).confirmed_at(mark));
        h.gmail().assert_conservation(&before, &uids);
        h.gmail().assert_no_other_write(&before);
    }
}
