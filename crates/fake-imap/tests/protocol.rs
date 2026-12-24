//! The IMAP set of the fake, spoken by a raw TLS client (spec 03 section 11.2).

mod common;

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use common::{Raw, last, xoauth2};
use whosmailing_fake_imap::{
    CommandClass, FakeAccount, FakeConfig, FakeGmail, FakeMailbox, Fault, Locale, Profile,
};

const EMAIL: &str = "a@gmail.com";

async fn start() -> FakeGmail {
    FakeGmail::start(FakeConfig::default())
        .await
        .expect("starts")
}

async fn start_with(config: FakeConfig) -> FakeGmail {
    FakeGmail::start(config).await.expect("starts")
}

#[tokio::test]
async fn greeting_and_capability_follow_the_real_gmail_list() {
    let fake = start().await;
    let (mut raw, greeting) = Raw::connect(&fake).await;
    assert!(greeting.starts_with("* OK Gimap ready"), "{greeting}");
    let reply = raw.cmd("A1", "CAPABILITY").await;
    assert_eq!(
        reply.first().map(String::as_str),
        Some(
            "* CAPABILITY IMAP4rev1 UNSELECT IDLE NAMESPACE QUOTA ID XLIST CHILDREN X-GM-EXT-1 UIDPLUS COMPRESS=DEFLATE ENABLE MOVE CONDSTORE ESEARCH UTF8=ACCEPT LIST-EXTENDED LIST-STATUS LITERAL- SPECIAL-USE AUTH=XOAUTH2 AUTH=OAUTHBEARER"
        )
    );
    assert!(last(&reply).starts_with("A1 OK"));
    fake.shutdown().await;
}

#[tokio::test]
async fn xoauth2_with_an_initial_response_logs_in_and_changes_the_capability_list() {
    let fake = start().await;
    let (mut raw, _) = Raw::connect(&fake).await;
    let token = fake.issue_access_token(EMAIL);
    let reply = raw
        .cmd(
            "A1",
            &format!("AUTHENTICATE XOAUTH2 {}", xoauth2(EMAIL, &token)),
        )
        .await;
    assert!(
        last(&reply).starts_with("A1 OK [CAPABILITY IMAP4rev1"),
        "{reply:?}"
    );
    let after = raw.cmd("A2", "CAPABILITY").await;
    let caps = after.first().cloned().unwrap_or_default();
    assert!(
        caps.contains("CONDSTORE") && !caps.contains("AUTH="),
        "{caps}"
    );
    fake.assert_read_only();
    fake.assert_no_password_login();
    fake.shutdown().await;
}

#[tokio::test]
async fn xoauth2_with_a_continuation_logs_in() {
    let fake = start().await;
    let (mut raw, _) = Raw::connect(&fake).await;
    let token = fake.issue_access_token(EMAIL);
    raw.send("A1 AUTHENTICATE XOAUTH2").await;
    assert_eq!(raw.line().await, "+ ");
    raw.send(&xoauth2(EMAIL, &token)).await;
    assert!(raw.line().await.starts_with("A1 OK"));
    let list = fake.commands();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].line, "AUTHENTICATE XOAUTH2");
    assert_eq!(list[0].class, CommandClass::Auth);
    fake.shutdown().await;
}

#[tokio::test]
async fn a_bad_token_gets_the_gmail_challenge_then_an_authenticationfailed_no() {
    let fake = start().await;
    let (mut raw, _) = Raw::connect(&fake).await;
    raw.send(&format!(
        "A1 AUTHENTICATE XOAUTH2 {}",
        xoauth2(EMAIL, "ya29.nope")
    ))
    .await;
    let challenge = raw.line().await;
    let encoded = challenge.strip_prefix("+ ").expect("a continuation");
    let json = String::from_utf8(STANDARD.decode(encoded).expect("base64")).expect("utf-8");
    assert_eq!(
        json,
        r#"{"status":"400","schemes":"Bearer","scope":"https://mail.google.com/"}"#
    );
    raw.send("").await; // the client answers the challenge with an empty line
    assert_eq!(
        raw.line().await,
        "A1 NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)"
    );
    // The connection is still usable and unauthenticated.
    let reply = raw.cmd("A2", "LIST \"\" \"*\"").await;
    assert!(last(&reply).starts_with("A2 BAD"), "{reply:?}");
    fake.shutdown().await;
}

#[tokio::test]
async fn refused_credentials_never_authenticate() {
    let fake = start_with(
        FakeConfig::default()
            .account(FakeAccount::new("a@gmail.com"))
            .account(FakeAccount::new("b@gmail.com")),
    )
    .await;
    // A token of another user, a user the fake does not know, a user in another case (accepted).
    let token_b = fake.issue_access_token("b@gmail.com");
    for (user, token, ok) in [
        ("a@gmail.com", token_b.as_str(), false),
        ("nobody@gmail.com", token_b.as_str(), false),
        ("B@GMAIL.COM", token_b.as_str(), true),
    ] {
        let (mut raw, _) = Raw::connect(&fake).await;
        raw.send(&format!("A1 AUTHENTICATE XOAUTH2 {}", xoauth2(user, token)))
            .await;
        let first = raw.line().await;
        if ok {
            assert!(first.starts_with("A1 OK"), "{user}: {first}");
        } else {
            assert!(first.starts_with("+ "), "{user}: {first}");
            raw.send("").await;
            assert!(raw.line().await.contains("AUTHENTICATIONFAILED"));
        }
    }
    // Garbage that is not base64, not XOAUTH2 data, or has no terminator.
    for garbage in [
        "!!!!",
        &STANDARD.encode("hello"),
        &STANDARD.encode("user=a@gmail.com\x01auth=Bearer x\x01"),
    ] {
        let (mut raw, _) = Raw::connect(&fake).await;
        raw.send(&format!("A1 AUTHENTICATE XOAUTH2 {garbage}"))
            .await;
        assert!(raw.line().await.starts_with("+ "));
        raw.send("").await;
        assert!(raw.line().await.contains("AUTHENTICATIONFAILED"));
    }
    // Another mechanism, and a cancelled exchange.
    let (mut raw, _) = Raw::connect(&fake).await;
    let reply = raw.cmd("A1", "AUTHENTICATE PLAIN").await;
    assert!(last(&reply).starts_with("A1 NO [CANNOT]"), "{reply:?}");
    raw.send("A2 AUTHENTICATE XOAUTH2").await;
    assert_eq!(raw.line().await, "+ ");
    raw.send("*").await;
    assert!(raw.line().await.starts_with("A2 BAD"));
    fake.shutdown().await;
}

#[tokio::test]
async fn expired_tokens_are_refused() {
    let fake = start_with(FakeConfig::default().token_ttl(Duration::ZERO)).await;
    let (mut raw, _) = Raw::connect(&fake).await;
    let token = fake.issue_access_token(EMAIL);
    raw.send(&format!(
        "A1 AUTHENTICATE XOAUTH2 {}",
        xoauth2(EMAIL, &token)
    ))
    .await;
    assert!(raw.line().await.starts_with("+ "));
    raw.send("").await;
    assert!(raw.line().await.contains("AUTHENTICATIONFAILED"));
    fake.shutdown().await;
}

#[tokio::test]
async fn auth_failures_fault_refuses_a_valid_token_n_times() {
    let fake = start().await;
    fake.set_faults(vec![Fault::AuthFailures(2)]);
    for expected_ok in [false, false, true] {
        let (mut raw, _) = Raw::connect(&fake).await;
        let token = fake.issue_access_token(EMAIL);
        raw.send(&format!(
            "A1 AUTHENTICATE XOAUTH2 {}",
            xoauth2(EMAIL, &token)
        ))
        .await;
        let first = raw.line().await;
        assert_eq!(first.starts_with("A1 OK"), expected_ok, "{first}");
        if !expected_ok {
            raw.send("").await;
            raw.line().await;
        }
    }
    fake.shutdown().await;
}

#[tokio::test]
async fn plain_login_is_refused_and_logged() {
    let fake = start().await;
    let (mut raw, _) = Raw::connect(&fake).await;
    let reply = raw.cmd("A1", "LOGIN alice hunter2").await;
    assert_eq!(
        last(&reply),
        "A1 NO [ALERT] Application-specific password required"
    );
    let logged = fake.commands();
    assert_eq!(logged[0].verb, "LOGIN");
    assert_eq!(logged[0].class, CommandClass::Write);
    assert_eq!(logged[0].line, "LOGIN <elided>");
    assert!(!format!("{logged:?}").contains("hunter2"));
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        fake.assert_no_password_login()
    }));
    assert!(caught.is_err());
    fake.shutdown().await;
}

async fn list_names(raw: &mut Raw, tag: &str, args: &str) -> Vec<(String, String)> {
    let reply = raw.cmd(tag, &format!("LIST {args}")).await;
    assert!(last(&reply).starts_with(&format!("{tag} OK")), "{reply:?}");
    reply
        .iter()
        .filter_map(|l| l.strip_prefix("* LIST ("))
        .map(|rest| {
            let (attrs, name) = rest.split_once(") \"/\" ").expect("LIST shape");
            (attrs.to_owned(), name.to_owned())
        })
        .collect()
}

#[tokio::test]
async fn list_on_the_english_profile_carries_special_use_attributes() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    let names = list_names(&mut raw, "A1", "\"\" \"*\"").await;
    let find = |name: &str| {
        names
            .iter()
            .find(|(_, n)| n == &format!("\"{name}\""))
            .map(|(a, _)| a.as_str())
    };
    assert_eq!(find("INBOX"), Some("\\HasNoChildren"));
    assert_eq!(find("[Gmail]"), Some("\\HasChildren \\Noselect"));
    assert_eq!(find("[Gmail]/All Mail"), Some("\\All \\HasNoChildren"));
    assert_eq!(find("[Gmail]/Drafts"), Some("\\Drafts \\HasNoChildren"));
    assert_eq!(
        find("[Gmail]/Important"),
        Some("\\HasNoChildren \\Important")
    );
    assert_eq!(find("[Gmail]/Sent Mail"), Some("\\HasNoChildren \\Sent"));
    assert_eq!(find("[Gmail]/Spam"), Some("\\HasNoChildren \\Junk"));
    assert_eq!(find("[Gmail]/Starred"), Some("\\Flagged \\HasNoChildren"));
    assert_eq!(find("[Gmail]/Trash"), Some("\\HasNoChildren \\Trash"));
    assert_eq!(names.len(), 9);
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn list_on_the_french_profile_localizes_names_in_modified_utf7() {
    let fake = start_with(FakeConfig::default().locale(Locale::Fr)).await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    let names = list_names(&mut raw, "A1", "\"\" \"*\"").await;
    let by_name = |name: &str| {
        names
            .iter()
            .find(|(_, n)| n == name)
            .map(|(a, _)| a.as_str())
    };
    assert_eq!(
        by_name("\"[Gmail]/Tous les messages\""),
        Some("\\All \\HasNoChildren")
    );
    assert_eq!(
        by_name("\"[Gmail]/Messages envoy&AOk-s\""),
        Some("\\HasNoChildren \\Sent")
    );
    assert_eq!(
        by_name("\"[Gmail]/Corbeille\""),
        Some("\\HasNoChildren \\Trash")
    );
    assert_eq!(
        by_name("\"[Gmail]/Brouillons\""),
        Some("\\Drafts \\HasNoChildren")
    );
    assert_eq!(
        by_name("\"[Gmail]/Favoris\""),
        Some("\\Flagged \\HasNoChildren")
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn list_patterns_and_the_delimiter_query() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    let top = list_names(&mut raw, "A1", "\"\" \"%\"").await;
    let names: Vec<&str> = top.iter().map(|(_, n)| n.as_str()).collect();
    assert_eq!(names, ["\"INBOX\"", "\"[Gmail]\""]);
    let children = list_names(&mut raw, "A2", "\"[Gmail]/\" \"%\"").await;
    assert_eq!(children.len(), 7);
    let delimiter = list_names(&mut raw, "A3", "\"\" \"\"").await;
    assert_eq!(
        delimiter,
        vec![("\\Noselect".to_owned(), "\"\"".to_owned())]
    );
    let none = list_names(&mut raw, "A4", "\"\" \"Nothing*\"").await;
    assert!(none.is_empty());
    // LIST-EXTENDED selection options and RETURN are tolerated.
    let extended = list_names(&mut raw, "A5", "(SPECIAL-USE) \"\" \"*\" RETURN (CHILDREN)").await;
    assert_eq!(extended.len(), 9);
    fake.shutdown().await;
}

#[tokio::test]
async fn hidden_all_and_label_heavy_profiles() {
    let fake = start_with(
        FakeConfig::default()
            .account(FakeAccount::with_profile(
                "hidden@gmail.com",
                Locale::En,
                Profile::HiddenAll,
            ))
            .account(FakeAccount::with_profile(
                "many@gmail.com",
                Locale::En,
                Profile::Many(10_000),
            ))
            .account(FakeAccount::with_profile(
                "nested@gmail.com",
                Locale::En,
                Profile::Nested,
            )),
    )
    .await;
    let mut raw = Raw::logged_in(&fake, "hidden@gmail.com").await;
    let names = list_names(&mut raw, "A1", "\"\" \"*\"").await;
    assert!(names.iter().all(|(a, _)| !a.contains("\\All")));
    assert_eq!(names.len(), 8);

    let mut raw = Raw::logged_in(&fake, "many@gmail.com").await;
    let names = list_names(&mut raw, "A1", "\"\" \"*\"").await;
    assert_eq!(names.len(), 9 + 10_000);

    let mut raw = Raw::logged_in(&fake, "nested@gmail.com").await;
    let names = list_names(&mut raw, "A1", "\"\" \"*\"").await;
    let all: Vec<&str> = names.iter().map(|(_, n)| n.as_str()).collect();
    assert!(all.contains(&"\"Work/Clients/Acme\""));
    assert!(
        all.contains(&"\"Factures/&AMk-lectricit&AOk- &- Gaz\""),
        "{all:?}"
    );
    assert!(all.contains(&"\"Voyages/&ZeVnLA-\""), "{all:?}");
    assert!(all.contains(&"\"Humour/&2D3eAA-\""), "{all:?}");
    let work = names
        .iter()
        .find(|(_, n)| n == "\"Work\"")
        .map(|(a, _)| a.as_str());
    assert_eq!(work, Some("\\HasChildren"));
    fake.shutdown().await;
}

#[tokio::test]
async fn hostile_mailbox_names_are_sent_verbatim_and_can_be_examined() {
    let hostile = vec![
        FakeMailbox::new("x").with_wire_name("&bogus-utf7"),
        FakeMailbox::new("y").with_wire_name("quote\"back\\slash"),
        FakeMailbox::new("z").with_wire_name("raw \u{e9} utf8\r\nINJECT"),
    ];
    let fake =
        start_with(FakeConfig::default().account(FakeAccount::new(EMAIL).with_mailboxes(hostile)))
            .await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    raw.send("A1 LIST \"\" \"*\"").await;
    assert_eq!(
        raw.line().await,
        "* LIST (\\HasNoChildren) \"/\" \"&bogus-utf7\""
    );
    assert_eq!(
        raw.line().await,
        "* LIST (\\HasNoChildren) \"/\" \"quote\\\"back\\\\slash\""
    );
    let literal = raw.line().await;
    assert!(
        literal.starts_with("* LIST (\\HasNoChildren) \"/\" {"),
        "{literal}"
    );
    assert_eq!(raw.line().await, "raw \u{e9} utf8");
    assert_eq!(raw.line().await, "INJECT");
    assert!(raw.line().await.starts_with("A1 OK"));
    let reply = raw.cmd("A2", "EXAMINE \"&bogus-utf7\"").await;
    assert!(last(&reply).starts_with("A2 OK [READ-ONLY]"), "{reply:?}");
    fake.shutdown().await;
}

#[tokio::test]
async fn examine_reports_counters_and_is_read_only() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    let reply = raw.cmd("A1", "EXAMINE INBOX").await;
    let text = reply.join("\n");
    assert!(
        text.contains("* FLAGS (\\Answered \\Flagged \\Draft \\Deleted \\Seen"),
        "{text}"
    );
    assert!(text.contains("* OK [PERMANENTFLAGS ()]"), "{text}");
    assert!(text.contains("* OK [UIDVALIDITY 1000]"), "{text}");
    assert!(text.contains("* 12 EXISTS"), "{text}");
    assert!(text.contains("* 0 RECENT"), "{text}");
    assert!(text.contains("* OK [UIDNEXT 13]"), "{text}");
    assert!(!text.contains("HIGHESTMODSEQ"), "no CONDSTORE yet: {text}");
    assert!(last(&reply).starts_with("A1 OK [READ-ONLY]"), "{text}");
    // INBOX in any case, and a quoted name.
    let reply = raw.cmd("A2", "EXAMINE \"inbox\"").await;
    assert!(last(&reply).starts_with("A2 OK [READ-ONLY]"));
    let reply = raw.cmd("A3", "EXAMINE \"[Gmail]/All Mail\"").await;
    assert!(reply.join("\n").contains("* 40 EXISTS"));
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn highestmodseq_follows_condstore_and_the_config_knob() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    let enabled = raw.cmd("A1", "ENABLE CONDSTORE").await;
    assert_eq!(
        enabled.first().map(String::as_str),
        Some("* ENABLED CONDSTORE")
    );
    let reply = raw.cmd("A2", "EXAMINE INBOX").await;
    assert!(
        reply.join("\n").contains("* OK [HIGHESTMODSEQ 121]"),
        "{reply:?}"
    );
    // The `(CONDSTORE)` parameter alone also turns it on, on a fresh connection.
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    let reply = raw.cmd("A1", "EXAMINE INBOX (CONDSTORE)").await;
    assert!(reply.join("\n").contains("HIGHESTMODSEQ"), "{reply:?}");
    fake.shutdown().await;

    // EXAMINE silent about it, STATUS still answers: the client's fallback path.
    let config = FakeConfig {
        examine_reports_modseq: false,
        ..FakeConfig::default()
    };
    let fake = start_with(config).await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    raw.cmd("A1", "ENABLE CONDSTORE").await;
    let reply = raw.cmd("A2", "EXAMINE INBOX").await;
    assert!(!reply.join("\n").contains("HIGHESTMODSEQ"));
    let reply = raw.cmd("A3", "STATUS INBOX (HIGHESTMODSEQ)").await;
    assert_eq!(reply[0], "* STATUS \"INBOX\" (HIGHESTMODSEQ 121)");
    fake.shutdown().await;
}

#[tokio::test]
async fn hostile_counters_come_through_unclamped() {
    let mailbox = FakeMailbox::new("INBOX")
        .with_messages(u32::MAX)
        .with_uid_validity(0)
        .with_uid_next(0)
        .with_highest_modseq(Some(u64::MAX));
    let fake = start_with(
        FakeConfig::default().account(FakeAccount::new(EMAIL).with_mailboxes(vec![mailbox])),
    )
    .await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    raw.cmd("A0", "ENABLE CONDSTORE").await;
    let text = raw.cmd("A1", "EXAMINE INBOX").await.join("\n");
    assert!(text.contains("* 4294967295 EXISTS"), "{text}");
    assert!(
        text.contains("[UIDVALIDITY 0]") && text.contains("[UIDNEXT 0]"),
        "{text}"
    );
    assert!(
        text.contains(&format!("[HIGHESTMODSEQ {}]", u64::MAX)),
        "{text}"
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn examine_refuses_unknown_and_unselectable_mailboxes() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    for name in ["Nope", "\"[Gmail]\"", "\"[Gmail]/Tous les messages\""] {
        let reply = raw.cmd("A1", &format!("EXAMINE {name}")).await;
        assert!(
            last(&reply).starts_with("A1 NO [NONEXISTENT]"),
            "{name}: {reply:?}"
        );
    }
    let reply = raw.cmd("A2", "EXAMINE").await;
    assert!(last(&reply).starts_with("A2 BAD"));
    fake.shutdown().await;
}

#[tokio::test]
async fn status_answers_the_asked_items_in_order() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    let reply = raw
        .cmd(
            "A1",
            "STATUS INBOX (MESSAGES RECENT UIDNEXT UIDVALIDITY UNSEEN HIGHESTMODSEQ)",
        )
        .await;
    assert_eq!(
        reply[0],
        "* STATUS \"INBOX\" (MESSAGES 12 RECENT 0 UIDNEXT 13 UIDVALIDITY 1000 UNSEEN 1 HIGHESTMODSEQ 121)"
    );
    let reply = raw.cmd("A2", "STATUS INBOX (BOGUS)").await;
    assert!(last(&reply).starts_with("A2 BAD"));
    let reply = raw.cmd("A3", "STATUS Nope (MESSAGES)").await;
    assert!(last(&reply).starts_with("A3 NO [NONEXISTENT]"));
    fake.shutdown().await;
}

#[tokio::test]
async fn small_verbs_and_logout() {
    let fake = start().await;
    let (mut raw, _) = Raw::connect(&fake).await;
    assert!(last(&raw.cmd("A1", "NOOP").await).starts_with("A1 OK"));
    let id = raw.cmd("A2", "ID (\"name\" \"x\")").await;
    assert!(id[0].starts_with("* ID ("));
    let mut raw2 = Raw::logged_in(&fake, EMAIL).await;
    let ns = raw2.cmd("A3", "NAMESPACE").await;
    assert_eq!(ns[0], "* NAMESPACE ((\"\" \"/\")) NIL NIL");
    let bye = raw2.cmd("A4", "LOGOUT").await;
    assert_eq!(bye[0], "* BYE LOGOUT Requested");
    assert!(last(&bye).starts_with("A4 OK"));
    assert!(raw2.closes_within(Duration::from_secs(5)).await);
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn commands_that_need_a_login_get_a_bad_before_it() {
    let fake = start().await;
    let (mut raw, _) = Raw::connect(&fake).await;
    for command in [
        "LIST \"\" \"*\"",
        "EXAMINE INBOX",
        "STATUS INBOX (MESSAGES)",
        "ENABLE CONDSTORE",
        "NAMESPACE",
    ] {
        let reply = raw.cmd("A1", command).await;
        assert!(last(&reply).starts_with("A1 BAD"), "{command}: {reply:?}");
    }
    fake.shutdown().await;
}

#[tokio::test]
async fn every_write_verb_is_refused_and_logged_as_a_write() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    let writes = [
        "SELECT INBOX",
        "STORE 1 +FLAGS (\\Seen)",
        "UID STORE 1 +FLAGS (\\Deleted)",
        "COPY 1 Trash",
        "UID COPY 1 Trash",
        "MOVE 1 Trash",
        "UID MOVE 1 \"[Gmail]/Trash\"",
        "EXPUNGE",
        "UID EXPUNGE 1",
        "CLOSE",
        "CREATE Foo",
        "DELETE Foo",
        "RENAME Foo Bar",
        "SUBSCRIBE Foo",
        "UNSUBSCRIBE Foo",
        "SETQUOTA \"\" (STORAGE 1)",
        "SETMETADATA INBOX (/private/x \"y\")",
    ];
    for (i, command) in writes.iter().enumerate() {
        let tag = format!("W{i}");
        let reply = raw.cmd(&tag, command).await;
        assert_eq!(
            last(&reply),
            format!("{tag} NO [CANNOT] not implemented"),
            "{command}"
        );
    }
    let logged = fake.commands();
    let writes_logged: Vec<_> = logged
        .iter()
        .filter(|c| c.class == CommandClass::Write)
        .collect();
    assert_eq!(writes_logged.len(), writes.len());
    // The panic message names the offending commands.
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fake.assert_read_only()));
    let message = caught
        .err()
        .and_then(|e| e.downcast_ref::<String>().cloned())
        .unwrap_or_default();
    assert!(
        message.contains("not read-only") && message.contains("UID MOVE"),
        "{message}"
    );
    fake.assert_no_password_login();
    fake.shutdown().await;
}

#[tokio::test]
async fn a_synchronizing_literal_argument_is_accepted() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    raw.send("A1 EXAMINE {5}").await;
    assert!(raw.line().await.starts_with("+ "));
    raw.send("INBOX").await;
    let reply = raw.until("A1").await;
    assert!(last(&reply).starts_with("A1 OK [READ-ONLY]"), "{reply:?}");
    let entry = fake.commands().pop().expect("logged");
    assert_eq!(entry.line, "EXAMINE <literal:5>");
    fake.shutdown().await;
}

#[tokio::test]
async fn pipelined_commands_are_answered_in_order() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    raw.send_bytes(b"P1 NOOP\r\nP2 STATUS INBOX (MESSAGES)\r\nP3 NOOP\r\n")
        .await;
    let first = raw.until("P1").await;
    let second = raw.until("P2").await;
    let third = raw.until("P3").await;
    assert!(last(&first).starts_with("P1 OK"));
    assert!(second[0].starts_with("* STATUS"));
    assert!(last(&third).starts_with("P3 OK"));
    fake.shutdown().await;
}
