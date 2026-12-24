//! The command log and its assertions, seen from the wire (spec 03 section 11.3).

mod common;

use common::Raw;
use whosmailing_fake_imap::{CommandClass, FakeConfig, FakeGmail};

const EMAIL: &str = "a@gmail.com";

async fn start() -> FakeGmail {
    FakeGmail::start(FakeConfig::default())
        .await
        .expect("starts")
}

fn panics(f: impl FnOnce()) -> Option<String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .err()
        .map(|e| {
            e.downcast_ref::<String>()
                .cloned()
                .or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                .unwrap_or_default()
        })
}

#[tokio::test]
async fn a_read_only_session_passes_both_assertions() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    for (tag, command) in [
        ("A1", "CAPABILITY"),
        ("A2", "ENABLE CONDSTORE"),
        ("A3", "LIST \"\" \"*\""),
        ("A4", "EXAMINE INBOX"),
        ("A5", "STATUS INBOX (MESSAGES)"),
        ("A6", "NOOP"),
        ("A7", "LOGOUT"),
    ] {
        raw.cmd(tag, command).await;
    }
    fake.assert_read_only();
    fake.assert_no_password_login();
    let log = fake.commands();
    let verbs: Vec<&str> = log.iter().map(|c| c.verb.as_str()).collect();
    assert_eq!(
        verbs,
        [
            "AUTHENTICATE",
            "CAPABILITY",
            "ENABLE",
            "LIST",
            "EXAMINE",
            "STATUS",
            "NOOP",
            "LOGOUT"
        ]
    );
    assert!(log.iter().all(|c| c.conn == 1));
    assert_eq!(log[1].tag, "A1");
    assert_eq!(log[0].line, "AUTHENTICATE XOAUTH2 <elided>");
    assert_eq!(fake.imap_connections(), 1);
    assert_eq!(fake.commands_with_verb("LIST").len(), 1);
    fake.shutdown().await;
}

#[tokio::test]
async fn fetch_items_are_classified_and_unimplemented_commands_are_still_logged() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    raw.cmd("F1", "EXAMINE INBOX").await;
    let cases = [
        (
            "UID FETCH 1:* (UID FLAGS INTERNALDATE RFC822.SIZE)",
            "UID FETCH",
            CommandClass::Read,
        ),
        (
            "UID FETCH 1:* (BODY.PEEK[HEADER.FIELDS (FROM TO)])",
            "UID FETCH",
            CommandClass::Read,
        ),
        (
            "UID FETCH 1 (X-GM-MSGID X-GM-THRID X-GM-LABELS BODYSTRUCTURE)",
            "UID FETCH",
            CommandClass::Read,
        ),
        ("UID FETCH 1 (BODY[])", "UID FETCH", CommandClass::SetsSeen),
        (
            "UID FETCH 1 (BODY[HEADER])",
            "UID FETCH",
            CommandClass::SetsSeen,
        ),
        ("UID FETCH 1 RFC822", "UID FETCH", CommandClass::SetsSeen),
        (
            "UID FETCH 1 (RFC822.TEXT)",
            "UID FETCH",
            CommandClass::SetsSeen,
        ),
        ("FETCH 1 (BODY[1])", "FETCH", CommandClass::SetsSeen),
        ("UID SEARCH ALL", "UID SEARCH", CommandClass::Read),
        ("IDLE", "IDLE", CommandClass::Unknown),
        ("COMPRESS DEFLATE", "COMPRESS", CommandClass::Unknown),
        ("FROBNICATE", "FROBNICATE", CommandClass::Unknown),
    ];
    for (i, (command, _, _)) in cases.iter().enumerate() {
        let reply = raw.cmd(&format!("C{i}"), command).await;
        assert!(
            common::last(&reply).contains(" NO ") || common::last(&reply).contains(" BAD "),
            "{command}: {reply:?}"
        );
    }
    let log = fake.commands();
    for (i, (command, verb, class)) in cases.iter().enumerate() {
        let entry = &log[i + 2];
        assert_eq!(
            (entry.verb.as_str(), entry.class),
            (*verb, *class),
            "{command}"
        );
    }
    let message =
        panics(|| fake.assert_read_only()).expect("SetsSeen and Unknown fail the assertion");
    assert!(
        message.contains("SetsSeen") && message.contains("Unknown"),
        "{message}"
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn logged_lines_are_sanitized_elided_and_bounded() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    raw.send("S1 LIST \"\" \"caf\u{e9}\"").await;
    raw.until("S1").await;
    // A literal's content is never logged.
    raw.send("S2 LOGIN {6}").await;
    assert!(raw.line().await.starts_with("+ "));
    raw.send("secret {8}").await;
    assert!(raw.line().await.starts_with("+ "));
    raw.send("password").await;
    raw.until("S2").await;
    // A 10 KiB line is cut at 4 KiB in the log.
    let long = "x".repeat(10_000);
    raw.send(&format!("S3 LIST \"\" \"{long}\"")).await;
    raw.until("S3").await;

    let log = fake.commands();
    let find = |tag: &str| log.iter().find(|c| c.tag == tag).expect("logged");
    assert_eq!(find("S1").line, "LIST \"\" \"caf?\"");
    assert_eq!(find("S2").line, "LOGIN <elided>");
    assert!(find("S3").line.len() <= 4096);
    let dump = format!("{log:?}");
    assert!(!dump.contains("secret") && !dump.contains("password"));
    assert!(
        log.iter()
            .all(|c| c.line.bytes().all(|b| (0x20..0x7f).contains(&b)))
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn lines_that_do_not_parse_are_logged_as_unknown() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    raw.send("N1 LIST \"unterminated").await;
    raw.until("N1").await;
    raw.send_bytes(b"+ bad tag\r\n").await;
    assert!(raw.line().await.starts_with("* BAD"));
    let log = fake.commands();
    let unknown: Vec<_> = log
        .iter()
        .filter(|c| c.class == CommandClass::Unknown)
        .collect();
    assert_eq!(unknown.len(), 2, "{log:?}");
    assert!(panics(|| fake.assert_read_only()).is_some());
    fake.shutdown().await;
}

#[tokio::test]
async fn connections_get_increasing_ids() {
    let fake = start().await;
    let mut first = Raw::logged_in(&fake, EMAIL).await;
    let mut second = Raw::logged_in(&fake, EMAIL).await;
    second.cmd("B1", "NOOP").await;
    first.cmd("A1", "NOOP").await;
    let log = fake.commands();
    let conn_of = |tag: &str| log.iter().find(|c| c.tag == tag).map(|c| c.conn);
    assert_eq!(conn_of("A1"), Some(1));
    assert_eq!(conn_of("B1"), Some(2));
    assert_eq!(fake.imap_connections(), 2);
    fake.shutdown().await;
}
