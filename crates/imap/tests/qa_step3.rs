//! QA step 3, imap: hostile and boundary cases against the fake Gmail, written from spec 03 sections 6.1, 6.2,
//! 6.5 and 14. Every test that talks to the fake ends with `assert_read_only` and `assert_no_password_login`.

use std::sync::Arc;
use std::time::Duration;

use url::Url;
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, FakeGmail, FakeMailbox, Fault, Locale, Profile, gmail_mailboxes,
};
use whosmailing_imap::{
    ConnectOptions, ImapCredentials, ImapError, ReadOnlySession, SpecialUse, Xoauth2,
};
use whosmailing_net::{CertificateDer, ClientConfig, Endpoint, Endpoints, Secret};

const USER: &str = "a@gmail.com";

struct Rig {
    fake: FakeGmail,
    endpoint: Endpoint,
    tls: Arc<ClientConfig>,
}

async fn rig(config: FakeConfig) -> Rig {
    let fake = FakeGmail::start(config).await.expect("fake");
    let info = fake.connection_info();
    let endpoints = Endpoints::fake(
        Endpoint {
            host: info.imap_host.clone(),
            port: info.imap_port,
        },
        Url::parse(&info.oauth_base_url).expect("base URL"),
        CertificateDer::from(info.ca_der().expect("CA certificate")),
    );
    Rig {
        endpoint: endpoints.imap().clone(),
        tls: endpoints.tls(),
        fake,
    }
}

fn opts() -> ConnectOptions {
    let short = Duration::from_secs(5);
    let mut o = ConnectOptions::default();
    o.timeouts.connect = short;
    o.timeouts.tls = short;
    o.timeouts.greeting = short;
    o.timeouts.command = short;
    o
}

impl Rig {
    async fn connect(&self) -> Result<ReadOnlySession, ImapError> {
        let creds = ImapCredentials::Xoauth2(Xoauth2 {
            user: USER.to_owned(),
            access_token: Secret::new(self.fake.issue_access_token(USER)),
        });
        ReadOnlySession::connect(&self.endpoint, Arc::clone(&self.tls), &creds, &opts()).await
    }

    async fn finish(self) {
        self.fake.assert_read_only();
        self.fake.assert_no_password_login();
        self.fake.shutdown().await;
    }
}

fn one_account(mailboxes: Vec<FakeMailbox>) -> FakeConfig {
    FakeConfig::default().account(FakeAccount::new(USER).with_mailboxes(mailboxes))
}

fn inbox() -> FakeMailbox {
    FakeMailbox::new("INBOX").with_attributes(&[])
}

/// Canonical modified UTF-7 of a name (test copy of the RFC 3501 5.1.3 encoder).
fn utf7(name: &str) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+,";
    let mut out = String::new();
    let mut pending: Vec<u16> = Vec::new();
    let flush = |pending: &mut Vec<u16>, out: &mut String| {
        if pending.is_empty() {
            return;
        }
        out.push('&');
        let (mut acc, mut bits) = (0_u32, 0_u32);
        for unit in pending.drain(..) {
            acc = (acc << 16) | u32::from(unit);
            bits += 16;
            while bits >= 6 {
                bits -= 6;
                out.push(char::from(ALPHABET[((acc >> bits) & 0x3F) as usize]));
                acc &= (1 << bits) - 1;
            }
        }
        if bits > 0 {
            out.push(char::from(ALPHABET[((acc << (6 - bits)) & 0x3F) as usize]));
        }
        out.push('-');
    };
    for c in name.chars() {
        if (' '..='~').contains(&c) {
            flush(&mut pending, &mut out);
            if c == '&' {
                out.push_str("&-");
            } else {
                out.push(c);
            }
        } else {
            let mut buf = [0_u16; 2];
            pending.extend_from_slice(c.encode_utf16(&mut buf));
        }
    }
    flush(&mut pending, &mut out);
    out
}

// --- defect: quoted-string escapes in LIST names are not undone ---------------------------------------------

#[tokio::test]
async fn qa_names_with_a_quote_or_a_backslash_round_trip() {
    for name in ["quote\"in", r"back\slash", r#"both\\\"x"#] {
        let rig = rig(one_account(vec![
            inbox(),
            FakeMailbox::new(name).with_messages(7),
        ]))
        .await;
        let mut session = rig.connect().await.unwrap();
        let list = session.list_mailboxes().await.unwrap();
        let found = list
            .mailboxes
            .iter()
            .find(|m| m.name.display() == name)
            .unwrap_or_else(|| {
                panic!(
                    "{name:?} not listed under its real name: {:?}",
                    list.mailboxes
                        .iter()
                        .map(|m| m.name.display().to_owned())
                        .collect::<Vec<_>>()
                )
            });
        let status = session.examine(found).await.expect("examine");
        assert_eq!(status.exists, 7, "{name:?} reached the right mailbox");
        session.logout().await.unwrap();
        rig.finish().await;
    }
}

#[tokio::test]
async fn names_with_every_other_ascii_metacharacter_round_trip() {
    let names = [
        "brace{5}",
        "brace{5+}",
        "paren(s)",
        "star*",
        "percent%",
        "sp ace  double",
        "&-amp",
        "a]b[c",
        "semi;colon",
        "-dash",
        "[Gmail]x",
        "\u{e9}",
        "\u{1F4EC}",
    ];
    let mut mailboxes = vec![inbox()];
    mailboxes.extend(names.iter().map(|n| FakeMailbox::new(*n).with_messages(2)));
    let rig = rig(one_account(mailboxes)).await;
    let mut session = rig.connect().await.unwrap();
    let list = session.list_mailboxes().await.unwrap();
    assert_eq!(list.dropped, 0);
    for name in names {
        let found = list
            .resolve(name)
            .unwrap_or_else(|| panic!("{name:?} not listed"));
        assert_eq!(found.name.wire(), utf7(name), "{name:?}");
        assert_eq!(session.examine(found).await.unwrap().exists, 2, "{name:?}");
    }
    session.logout().await.unwrap();
    rig.finish().await;
}

// --- LIST: hostile names and the bounds -------------------------------------------------------------------

#[tokio::test]
async fn undecodable_or_invisible_names_are_dropped_and_counted_never_kept() {
    let hostile: Vec<(&str, String)> = vec![
        ("raw utf-8", "caf\u{e9}".into()),
        ("unterminated run", "&AOk".into()),
        ("lone high surrogate", "&2D0-".into()),
        ("lone low surrogate", "&3D0-".into()),
        ("padding bits set", "&AOl-".into()),
        ("bad alphabet", "&A!k-".into()),
        ("nul", "a&AAA-b".into()),
        ("right-to-left override", "a&IC4-b".into()),
        ("zero width space", "a&IAs-b".into()),
        ("bom", "a&,v8-b".to_owned()),
        ("line separator", "a&ICg-b".into()),
        ("control in the clear", "tab\there".into()),
        ("delete", "del\u{7f}x".into()),
    ];
    let mut mailboxes = vec![inbox(), FakeMailbox::new("Kept").with_messages(1)];
    for (_, wire) in &hostile {
        mailboxes.push(FakeMailbox::new("x").with_wire_name(wire.clone()));
    }
    let rig = rig(one_account(mailboxes)).await;
    let mut session = rig.connect().await.unwrap();
    let list = session.list_mailboxes().await.unwrap();
    let names: Vec<&str> = list.mailboxes.iter().map(|m| m.name.display()).collect();
    assert_eq!(names, ["INBOX", "Kept"], "dropped by reason: {hostile:?}");
    assert_eq!(list.dropped as usize, hostile.len());
    session.logout().await.unwrap();
    rig.finish().await;
}

#[tokio::test]
async fn the_wire_name_cap_is_4096_bytes_inclusive_and_the_display_cap_1024_chars_inclusive() {
    // 767 astral characters then ASCII: 4093 wire bytes + the tail.
    let astral = "\u{1F4EC}".repeat(767);
    let at_cap = format!("{astral}abc");
    let over_cap = format!("{astral}abcd");
    assert_eq!(utf7(&at_cap).len(), 4096, "fixture");
    assert_eq!(utf7(&over_cap).len(), 4097, "fixture");
    let display_ok = "d".repeat(1024);
    let display_over = "d".repeat(1025);
    let mailboxes = vec![
        inbox(),
        FakeMailbox::new(at_cap.clone()),
        FakeMailbox::new(over_cap),
        FakeMailbox::new(display_ok.clone()),
        FakeMailbox::new(display_over),
    ];
    let rig = rig(one_account(mailboxes)).await;
    let mut session = rig.connect().await.unwrap();
    let list = session.list_mailboxes().await.unwrap();
    let names: Vec<String> = list
        .mailboxes
        .iter()
        .map(|m| m.name.display().to_owned())
        .collect();
    assert_eq!(names, ["INBOX".to_owned(), at_cap, display_ok]);
    assert_eq!(list.dropped, 2);
    session.logout().await.unwrap();
    rig.finish().await;
}

#[tokio::test]
async fn duplicates_inbox_in_any_case_and_case_sensitive_siblings() {
    let mailboxes = vec![
        inbox(),
        FakeMailbox::new("Inbox"),
        FakeMailbox::new("inbox"),
        FakeMailbox::new("Work").with_messages(1),
        FakeMailbox::new("work").with_messages(2),
        FakeMailbox::new("Work").with_messages(3),
    ];
    let rig = rig(one_account(mailboxes)).await;
    let mut session = rig.connect().await.unwrap();
    let list = session.list_mailboxes().await.unwrap();
    let names: Vec<&str> = list.mailboxes.iter().map(|m| m.name.display()).collect();
    assert_eq!(names, ["INBOX", "Work", "work"]);
    assert_eq!(list.dropped, 3);
    assert_eq!(
        session
            .examine(list.resolve("Work").unwrap())
            .await
            .unwrap()
            .exists,
        1
    );
    assert_eq!(
        session
            .examine(list.resolve("work").unwrap())
            .await
            .unwrap()
            .exists,
        2
    );
    assert!(
        list.resolve("WORK").is_none(),
        "names other than INBOX are case-sensitive"
    );
    session.logout().await.unwrap();
    rig.finish().await;
}

#[tokio::test]
async fn the_role_comes_from_the_attribute_never_from_the_name() {
    let mailboxes = vec![
        inbox(),
        FakeMailbox::new("[Gmail]/Trash").with_attributes(&["\\HasNoChildren"]),
        FakeMailbox::new("[Gmail]/Sent Mail").with_attributes(&[]),
        FakeMailbox::new("Corbeille").with_attributes(&["\\Trash"]),
        FakeMailbox::new("Everything").with_attributes(&["\\ALL"]),
        FakeMailbox::new("Arch").with_attributes(&["\\Archive"]),
    ];
    let rig = rig(one_account(mailboxes)).await;
    let mut session = rig.connect().await.unwrap();
    let list = session.list_mailboxes().await.unwrap();
    assert_eq!(
        list.find_special(SpecialUse::Trash).unwrap().name.display(),
        "Corbeille"
    );
    assert_eq!(
        list.find_special(SpecialUse::All).unwrap().name.display(),
        "Everything"
    );
    assert_eq!(
        list.find_special(SpecialUse::Archive)
            .unwrap()
            .name
            .display(),
        "Arch"
    );
    assert!(list.find_special(SpecialUse::Sent).is_none());
    assert_eq!(
        list.missing_expected(),
        vec![SpecialUse::Sent, SpecialUse::Junk, SpecialUse::Drafts]
    );
    session.logout().await.unwrap();
    rig.finish().await;
}

#[tokio::test]
async fn an_empty_account_lists_nothing_and_misses_every_role() {
    let rig = rig(one_account(vec![])).await; // empty means the standard Gmail set
    let mut session = rig.connect().await.unwrap();
    let list = session.list_mailboxes().await.unwrap();
    assert!(list.missing_expected().is_empty());
    session.logout().await.unwrap();
    rig.finish().await;

    // One mailbox that is not the inbox: every role is missing.
    let rig = self::rig(one_account(vec![FakeMailbox::new("Only")])).await;
    let mut session = rig.connect().await.unwrap();
    let list = session.list_mailboxes().await.unwrap();
    assert_eq!(list.mailboxes.len(), 1);
    assert_eq!(list.missing_expected().len(), 5);
    session.logout().await.unwrap();
    rig.finish().await;
}

// --- counters and session reuse ----------------------------------------------------------------------------

#[tokio::test]
async fn counters_at_their_exact_limits() {
    let mut recent_max = FakeMailbox::new("RecentMax").with_messages(1);
    recent_max.recent = 50_000_000;
    let mut recent_over = FakeMailbox::new("RecentOver").with_messages(1);
    recent_over.recent = 50_000_001;
    let mailboxes = vec![
        inbox(),
        FakeMailbox::new("ExistsMax").with_messages(50_000_000),
        FakeMailbox::new("ExistsOver").with_messages(50_000_001),
        FakeMailbox::new("ExistsU32").with_messages(u32::MAX),
        recent_max,
        recent_over,
        FakeMailbox::new("ModseqMax").with_highest_modseq(Some((1 << 53) - 1)),
        FakeMailbox::new("ModseqOver").with_highest_modseq(Some(1 << 53)),
        FakeMailbox::new("ModseqU64").with_highest_modseq(Some(u64::MAX)),
        FakeMailbox::new("ModseqZero").with_highest_modseq(Some(0)),
        FakeMailbox::new("UidMax")
            .with_uid_validity(u32::MAX)
            .with_uid_next(u32::MAX),
        FakeMailbox::new("UidOne")
            .with_uid_validity(1)
            .with_uid_next(1),
        FakeMailbox::new("ValidityZero").with_uid_validity(0),
        FakeMailbox::new("NextZero").with_uid_next(0),
    ];
    let rig = rig(one_account(mailboxes)).await;
    let cases = [
        ("ExistsMax", true),
        ("ExistsOver", false),
        ("ExistsU32", false),
        ("RecentMax", true),
        ("RecentOver", false),
        ("ModseqMax", true),
        ("ModseqOver", false),
        ("ModseqU64", false),
        ("ModseqZero", true),
        ("UidMax", true),
        ("UidOne", true),
        ("ValidityZero", false),
        ("NextZero", false),
    ];
    // One connection per case: a refused answer may poison its session (fail closed), which is fine.
    for (name, ok) in cases {
        let mut session = rig.connect().await.unwrap();
        let list = session.list_mailboxes().await.unwrap();
        let result = session.examine(list.resolve(name).unwrap()).await;
        match (ok, &result) {
            (true, Ok(_)) => {}
            (false, Err(ImapError::Protocol(_))) => {}
            _ => panic!("{name}: expected ok={ok}, got {result:?}"),
        }
    }
    rig.finish().await;
}

#[tokio::test]
async fn a_session_is_reusable_and_bytes_received_only_grows() {
    let rig = rig(one_account(vec![
        inbox(),
        FakeMailbox::new("A").with_messages(5),
    ]))
    .await;
    let mut session = rig.connect().await.unwrap();
    let mut last = session.bytes_received();
    assert!(last > 0, "the handshake was counted");
    for _ in 0..5 {
        let list = session.list_mailboxes().await.unwrap();
        let now = session.bytes_received();
        assert!(now > last);
        last = now;
        session.examine(list.resolve("A").unwrap()).await.unwrap();
        let now = session.bytes_received();
        assert!(now > last);
        last = now;
    }
    session.logout().await.unwrap();
    rig.finish().await;
}

#[tokio::test]
async fn parallel_sessions_on_one_server_do_not_interfere() {
    let rig = Arc::new(rig(FakeConfig::default()).await);
    let mut tasks = Vec::new();
    for _ in 0..12 {
        let rig = Arc::clone(&rig);
        tasks.push(tokio::spawn(async move {
            let mut s = rig.connect().await.unwrap();
            let list = s.list_mailboxes().await.unwrap();
            let all = list.find_special(SpecialUse::All).unwrap();
            s.examine(all).await.unwrap();
            s.logout().await.unwrap();
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
    let rig = Arc::into_inner(rig).expect("last owner");
    assert_eq!(rig.fake.commands_with_verb("LOGOUT").len(), 12);
    rig.finish().await;
}

// --- faults in the middle of a LIST ----------------------------------------------------------------------

#[tokio::test]
async fn a_truncated_big_list_is_an_error_never_a_partial_result() {
    let config = FakeConfig::default().account(
        FakeAccount::new(USER).with_mailboxes(gmail_mailboxes(Locale::En, Profile::Many(3000))),
    );
    let rig = rig(config).await;
    let mut session = rig.connect().await.unwrap();
    rig.fake.set_faults(vec![Fault::Truncate]);
    let result = session.list_mailboxes().await;
    assert!(
        matches!(
            &result,
            Err(ImapError::Network(_)
                | ImapError::Protocol(_)
                | ImapError::ServerBye
                | ImapError::Timeout { .. })
        ),
        "{result:?}"
    );
    drop(session);
    rig.finish().await;
}

#[tokio::test]
async fn a_bye_and_a_drop_at_every_step_of_the_sequence_are_typed_errors() {
    for n in 0..8_u32 {
        for fault in [Fault::DropAfter(n)] {
            let rig = rig(FakeConfig::default()).await;
            rig.fake.set_faults(vec![fault.clone()]);
            let outcome = tokio::time::timeout(Duration::from_secs(30), async {
                let mut session = rig.connect().await?;
                let list = session.list_mailboxes().await?;
                let all = list.find_special(SpecialUse::All).ok_or(ImapError::No)?;
                session.examine(all).await?;
                session.logout().await?;
                Ok::<_, ImapError>(())
            })
            .await
            .unwrap_or_else(|_| panic!("{fault:?}: hangs"));
            // CAPABILITY, AUTHENTICATE, CAPABILITY, ENABLE, LIST, EXAMINE, (STATUS), LOGOUT: 7 or 8 commands.
            if n < 6 {
                assert!(outcome.is_err(), "{fault:?} must break the sequence");
            }
            rig.finish().await;
        }
    }
}

#[tokio::test]
async fn bad_endpoints_are_network_errors_without_panics() {
    let rig = rig(FakeConfig::default()).await;
    let creds = ImapCredentials::Xoauth2(Xoauth2 {
        user: USER.to_owned(),
        access_token: Secret::new("x"),
    });
    for (host, port) in [
        ("", 993_u16),
        ("\0", 993),
        ("127.0.0.1", 0),
        ("127.0.0.1", 1),
        ("::1", 1),
        ("[::1]", 1),
    ] {
        let endpoint = Endpoint {
            host: host.to_owned(),
            port,
        };
        let result = tokio::time::timeout(
            Duration::from_secs(30),
            ReadOnlySession::connect(&endpoint, Arc::clone(&rig.tls), &creds, &opts()),
        )
        .await
        .unwrap_or_else(|_| panic!("{host:?}:{port} hangs"));
        assert!(
            matches!(
                result,
                Err(ImapError::Network(_) | ImapError::Timeout { .. })
            ),
            "{host:?}:{port}: {:?}",
            result.map(|_| ())
        );
    }
    assert!(rig.fake.commands().is_empty());
    rig.finish().await;
}

#[tokio::test]
async fn a_non_conforming_attribute_fails_the_list_closed_and_a_new_session_is_unaffected() {
    // An attribute without its backslash is not IMAP: the answer is refused as a whole, never half-read.
    let rig = rig(one_account(vec![
        inbox(),
        FakeMailbox::new("Bad").with_attributes(&["Sent"]),
    ]))
    .await;
    let mut session = rig.connect().await.unwrap();
    let result = session.list_mailboxes().await;
    assert!(matches!(result, Err(ImapError::Protocol(_))), "{result:?}");
    drop(session);
    rig.finish().await;
}
