//! QA step 3, fake-imap: the oracle itself. Every engine, imap and CLI test ends with `assert_read_only()` and
//! `assert_no_password_login()`, so the claim "no write verb ever reached the server" is only as good as these two
//! assertions. These tests attack them from the wire (spec 03 section 11.3): odd casing and spacing, commands
//! before the login, pipelined and split writes, a log that overflows its bound.

mod common;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

use common::{Raw, last};
use whosmailing_fake_imap::{CommandClass, FakeAccount, FakeConfig, FakeGmail};

const ME: &str = "a@gmail.com";

async fn fake() -> FakeGmail {
    FakeGmail::start(FakeConfig::default().account(FakeAccount::new(ME)))
        .await
        .expect("fake")
}

fn read_only_holds(fake: &FakeGmail) -> bool {
    catch_unwind(AssertUnwindSafe(|| fake.assert_read_only())).is_ok()
}

fn no_password_login(fake: &FakeGmail) -> bool {
    catch_unwind(AssertUnwindSafe(|| fake.assert_no_password_login())).is_ok()
}

/// Sends one raw line on a fresh authenticated connection, then a `NOOP` fence: once the fence answers, the line
/// before it has been parsed and logged (commands are handled in order).
async fn send_and_fence(fake: &FakeGmail, line: &str) {
    let mut raw = Raw::logged_in(fake, ME).await;
    raw.send(line).await;
    raw.send("ZZ NOOP").await;
    // Read until the fence or the end of the connection (a hostile line may be answered with BYE).
    while let Some(text) = raw.try_line(Duration::from_secs(5)).await {
        if text.starts_with("ZZ ") {
            break;
        }
    }
}

/// The classes of the commands logged since `before`.
fn new_classes(fake: &FakeGmail, before: usize) -> Vec<(String, CommandClass)> {
    fake.commands()
        .into_iter()
        .skip(before)
        .filter(|c| c.tag != "ZZ")
        .map(|c| (c.line, c.class))
        .collect()
}

/// Verbs and shapes that are writes, or that the fake cannot vouch for: the oracle must flip on each of them.
const MUST_FLIP: &[&str] = &[
    "A1 STORE 1 +FLAGS (\\Seen)",
    "a1 store 1 +flags (\\deleted)",
    "A1 Store 1 +FlAgS (\\Deleted)",
    "A1 UID STORE 1 +FLAGS (\\Seen)",
    "A1 UID  STORE 1 +FLAGS (\\Seen)",
    "A1 uid store 1 +flags (\\seen)",
    "A1 STORE 1:* +X-GM-LABELS (\\Trash)",
    "A1 EXPUNGE",
    "A1 UID EXPUNGE 1:*",
    "A1 CLOSE",
    "A1 SELECT INBOX",
    "a1 select inbox",
    "A1 SELECT \"INBOX\" (CONDSTORE)",
    "A1 COPY 1 \"[Gmail]/Trash\"",
    "A1 UID COPY 1 \"[Gmail]/Trash\"",
    "A1 MOVE 1 \"[Gmail]/Trash\"",
    "A1 UID MOVE 1:* \"[Gmail]/Trash\"",
    "A1 CREATE Evil",
    "A1 DELETE Evil",
    "A1 RENAME a b",
    "A1 SUBSCRIBE INBOX",
    "A1 UNSUBSCRIBE INBOX",
    "A1 SETQUOTA \"\" (STORAGE 1)",
    "A1 SETMETADATA INBOX (/private/comment \"x\")",
    "A1 SETACL INBOX anyone lrswipcda",
    "A1 DELETEACL INBOX anyone",
    "A1 IDLE",
    "A1 COMPRESS DEFLATE",
    "A1 STARTTLS",
    "A1 UNSELECT",
    "A1 CHECK",
    "A1 SORT (DATE) UTF-8 ALL",
    "A1 THREAD REFERENCES UTF-8 ALL",
    "A1 X-GM-SOMETHING",
    "A1 UID FOO",
    "A1 FOO",
    "A1 UID FETCH 1 BODY[]",
    "A1 UID FETCH 1 (BODY[])",
    "A1 UID FETCH 1 (BODY[HEADER])",
    "A1 UID FETCH 1 (BODY[]<0.10>)",
    "A1 UID FETCH 1 (BODY[TEXT])",
    "a1 uid fetch 1 (body[])",
    "A1 FETCH 1 BODY[]",
    "A1 FETCH 1:* (FLAGS BODY[1.MIME])",
    "A1 UID FETCH 1 RFC822",
    "A1 UID FETCH 1 (RFC822)",
    "A1 UID FETCH 1 (RFC822.TEXT)",
    "A1 UID FETCH 1 (BINARY[1])",
    "A1 UID FETCH 1 (UID FLAGS BODY[HEADER.FIELDS (FROM)])",
    "A1 UID FETCH 1 (X-GM-LABELS BODY[1.MIME])",
    // Shapes with no verb the log can classify as a read.
    "STORE 1 +FLAGS (\\Seen)",
    "* STORE 1 +FLAGS (\\Seen)",
    "A1\tSTORE 1 +FLAGS (\\Seen)",
    "A1",
    "A1 ",
    " STORE 1 +FLAGS (\\Seen)",
    "A1 \u{e9}XPUNGE",
    "A1 EXPUNGE\u{0}",
];

#[tokio::test]
async fn every_write_or_unknown_shape_flips_the_oracle() {
    let fake = fake().await;
    let mut missed = Vec::new();
    for line in MUST_FLIP {
        let before = fake.commands().len();
        send_and_fence(&fake, line).await;
        let classes = new_classes(&fake, before);
        let flips = classes
            .iter()
            .any(|(_, class)| !matches!(class, CommandClass::Read | CommandClass::Auth));
        if !flips {
            missed.push(format!("{line:?} -> {classes:?}"));
        }
    }
    assert!(
        missed.is_empty(),
        "the command log classifies these as read-only:\n{}",
        missed.join("\n")
    );
    assert!(
        !read_only_holds(&fake),
        "assert_read_only must panic after writes"
    );
    fake.shutdown().await;
}

const MUST_STAY_QUIET: &[&str] = &[
    "A1 NOOP",
    "a1 noop",
    "A1 CAPABILITY",
    "A1 ID NIL",
    "A1 NAMESPACE",
    "A1 ENABLE CONDSTORE",
    "A1 LIST \"\" \"*\"",
    "A1 LIST \"\" \"\"",
    "A1 EXAMINE INBOX",
    "A1 EXAMINE \"INBOX\" (CONDSTORE)",
    "A1 STATUS INBOX (MESSAGES UIDNEXT)",
    "A1 UID SEARCH ALL",
    "A1 UID FETCH 1 (UID FLAGS INTERNALDATE RFC822.SIZE X-GM-MSGID X-GM-THRID X-GM-LABELS BODYSTRUCTURE)",
    "A1 UID FETCH 1 (BODY.PEEK[HEADER.FIELDS (FROM TO SUBJECT)])",
    "A1 UID FETCH 1 (BODY.PEEK[])",
    "A1 UID FETCH 1 (RFC822.HEADER)",
    "A1 UID FETCH 1 (RFC822.SIZE)",
    "a1 uid fetch 1 (body.peek[header])",
    "A1 LOGOUT",
];

#[tokio::test]
async fn the_read_only_commands_of_the_spec_do_not_trip_the_oracle() {
    let fake = fake().await;
    for line in MUST_STAY_QUIET {
        let before = fake.commands().len();
        send_and_fence(&fake, line).await;
        let classes = new_classes(&fake, before);
        for (logged, class) in &classes {
            assert!(
                matches!(class, CommandClass::Read | CommandClass::Auth),
                "{line:?} logged as {logged:?} {class:?}"
            );
        }
    }
    assert!(read_only_holds(&fake));
    assert!(no_password_login(&fake));
    fake.shutdown().await;
}

#[tokio::test]
async fn commands_before_the_login_are_logged_too() {
    let fake = fake().await;
    for line in [
        "A1 STORE 1 +FLAGS (\\Seen)",
        "A1 SELECT INBOX",
        "A1 UID FETCH 1 BODY[]",
        "A1 EXPUNGE",
    ] {
        let (mut raw, _greeting) = Raw::connect(&fake).await;
        raw.send(line).await;
        raw.send("ZZ NOOP").await;
        while let Some(text) = raw.try_line(Duration::from_secs(5)).await {
            if text.starts_with("ZZ ") {
                break;
            }
        }
        let flips = fake
            .commands()
            .iter()
            .any(|c| c.line == line.split_once(' ').unwrap().1 || c.line == line);
        assert!(flips, "{line:?} was not logged before the login");
    }
    assert!(!read_only_holds(&fake));
    fake.shutdown().await;
}

#[tokio::test]
async fn a_password_login_is_logged_with_the_password_elided_and_trips_its_assertion() {
    let fake = fake().await;
    let (mut raw, _greeting) = Raw::connect(&fake).await;
    raw.send("A1 LOGIN a@gmail.com p4ssw0rd-SENTINEL").await;
    raw.send("A2 login \"a@gmail.com\" \"p4ssw0rd-SENTINEL\"")
        .await;
    raw.send("A3 LOGIN {16}").await;
    raw.send("p4ssw0rd-SENTINEL x").await;
    raw.send("ZZ NOOP").await;
    while let Some(text) = raw.try_line(Duration::from_secs(5)).await {
        if text.starts_with("ZZ ") {
            break;
        }
    }
    assert!(!no_password_login(&fake));
    assert!(!read_only_holds(&fake), "LOGIN is a write class too");
    for command in fake.commands() {
        assert!(!command.line.contains("p4ssw0rd"), "{command:?}");
    }
    fake.shutdown().await;
}

#[tokio::test]
async fn a_write_pipelined_between_two_reads_or_split_across_writes_is_still_logged() {
    let fake = fake().await;
    let mut raw = Raw::logged_in(&fake, ME).await;
    raw.send_bytes(b"P1 NOOP\r\nP2 STORE 1 +FLAGS (\\Seen)\r\nP3 NOOP\r\n")
        .await;
    raw.until("P3").await;
    assert!(
        fake.commands()
            .iter()
            .any(|c| c.tag == "P2" && c.class == CommandClass::Write)
    );
    assert!(!read_only_holds(&fake));
    fake.shutdown().await;

    let fake = self::fake().await;
    let mut raw = Raw::logged_in(&fake, ME).await;
    for chunk in ["S1 UID ST", "ORE 1 +FL", "AGS (\\Se", "en)\r", "\n"] {
        raw.send_bytes(chunk.as_bytes()).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    let reply = raw.until("S1").await;
    assert!(
        last(&reply).starts_with("S1 NO") || last(&reply).starts_with("S1 BAD"),
        "{reply:?}"
    );
    assert!(
        fake.commands()
            .iter()
            .any(|c| c.tag == "S1" && c.class == CommandClass::Write),
        "{:?}",
        fake.commands()
    );
    assert!(!read_only_holds(&fake));
    fake.shutdown().await;
}

#[tokio::test]
async fn a_full_log_still_keeps_the_write_that_arrives_after_the_bound() {
    let fake = fake().await;
    let mut raw = Raw::logged_in(&fake, ME).await;
    // 100,000 entries is the bound; send a few more reads, then the write.
    let batch: String = (0..10_000).map(|i| format!("N{i} NOOP\r\n")).collect();
    for round in 0..11 {
        raw.send_bytes(batch.as_bytes()).await;
        let tag = format!("N{}", 9_999);
        // Drain the 10,000 answers of this round.
        let mut seen = 0;
        while seen < 10_000 {
            let line = raw.line().await;
            if line.contains("NOOP completed") || line.contains(" OK ") {
                seen += 1;
            }
            let _ = &tag;
        }
        let _ = round;
    }
    raw.send("W1 STORE 1 +FLAGS (\\Seen)").await;
    raw.until("W1").await;
    let logged = fake.commands().len();
    assert!(
        (100_000..=100_000 + 1000).contains(&logged),
        "the log is full and bounded, got {logged}"
    );
    assert!(
        !read_only_holds(&fake),
        "a write after the bound is still caught"
    );
    fake.shutdown().await;
}
