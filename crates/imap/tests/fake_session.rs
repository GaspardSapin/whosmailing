//! `ReadOnlySession` against the fake Gmail over real TLS sockets (spec 03 section 14, row `imap`): the same
//! `async-imap` client, the same guard, the same TLS validation as production, only the trust anchor of the fake's
//! CA is added. Every test ends with `assert_read_only` and `assert_no_password_login`.

use std::sync::Arc;
use std::time::Duration;

use url::Url;
use whosmailing_fake_imap::{
    CommandClass, FakeAccount, FakeConfig, FakeGmail, FakeMailbox, Fault, GreetingFault, Locale,
    Profile,
};
use whosmailing_imap::{
    ConnectOptions, ImapCredentials, ImapError, Limits, MailboxList, ReadOnlySession, SpecialUse,
    Timeouts, Xoauth2,
};
use whosmailing_net::{
    CertificateDer, ClientConfig, Endpoint, Endpoints, NetError, Secret, TlsKind,
};

const USER: &str = "a@gmail.com";

/// A running fake and what a client needs to reach it.
struct Rig {
    fake: FakeGmail,
    endpoint: Endpoint,
    tls: Arc<ClientConfig>,
}

fn endpoints_for(fake: &FakeGmail) -> Endpoints {
    let info = fake.connection_info();
    Endpoints::fake(
        Endpoint {
            host: info.imap_host.clone(),
            port: info.imap_port,
        },
        Url::parse(&info.oauth_base_url).expect("base URL"),
        CertificateDer::from(info.ca_der().expect("CA certificate")),
    )
}

async fn rig(config: FakeConfig) -> Rig {
    let fake = FakeGmail::start(config).await.expect("fake");
    let endpoints = endpoints_for(&fake);
    Rig {
        endpoint: endpoints.imap().clone(),
        tls: endpoints.tls(),
        fake,
    }
}

fn fast() -> ConnectOptions {
    let short = Duration::from_millis(700);
    ConnectOptions {
        timeouts: Timeouts {
            connect: short,
            tls: short,
            greeting: short,
            command: short,
        },
        limits: Limits::default(),
    }
}

impl Rig {
    fn creds(&self) -> ImapCredentials {
        ImapCredentials::Xoauth2(Xoauth2 {
            user: USER.to_owned(),
            access_token: Secret::new(self.fake.issue_access_token(USER)),
        })
    }

    async fn connect_with(&self, opts: &ConnectOptions) -> Result<ReadOnlySession, ImapError> {
        ReadOnlySession::connect(&self.endpoint, Arc::clone(&self.tls), &self.creds(), opts).await
    }

    async fn connect(&self) -> ReadOnlySession {
        self.connect_with(&ConnectOptions::default())
            .await
            .expect("connect")
    }

    /// Ends the test: the server saw only reads and no password login.
    async fn finish(self) {
        self.fake.assert_read_only();
        self.fake.assert_no_password_login();
        self.fake.shutdown().await;
    }
}

fn account(locale: Locale, profile: Profile) -> FakeConfig {
    FakeConfig::default()
        .locale(locale)
        .account(FakeAccount::with_profile(USER, locale, profile))
}

fn verbs(rig: &Rig) -> Vec<String> {
    rig.fake.commands().into_iter().map(|c| c.verb).collect()
}

#[tokio::test]
async fn a_french_account_has_its_roles_from_the_attributes_and_its_names_decoded() {
    let rig = rig(account(Locale::Fr, Profile::Standard)).await;
    let mut session = rig.connect().await;
    let list = session.list_mailboxes().await.unwrap();

    assert_eq!(list.dropped, 0);
    assert!(list.missing_expected().is_empty());
    let name = |role| list.find_special(role).unwrap().name.display().to_owned();
    assert_eq!(name(SpecialUse::All), "[Gmail]/Tous les messages");
    assert_eq!(name(SpecialUse::Sent), "[Gmail]/Messages envoy\u{e9}s");
    assert_eq!(name(SpecialUse::Trash), "[Gmail]/Corbeille");
    assert_eq!(
        list.find_special(SpecialUse::Sent).unwrap().name.wire(),
        "[Gmail]/Messages envoy&AOk-s"
    );
    for role in [
        SpecialUse::Junk,
        SpecialUse::Drafts,
        SpecialUse::Important,
        SpecialUse::Flagged,
    ] {
        assert!(list.find_special(role).is_some(), "{role:?}");
    }
    assert!(list.mailboxes.iter().any(|m| m.name.is_inbox()));
    assert!(
        list.mailboxes.iter().any(|m| !m.selectable),
        "[Gmail] is a \\Noselect parent"
    );
    assert!(list.resolve("[Gmail]/Corbeille").is_some());
    assert!(
        list.resolve("[Gmail]/Trash").is_none(),
        "an English name on a French account"
    );
    session.logout().await.unwrap();
    rig.finish().await;
}

#[tokio::test]
async fn an_english_account_yields_the_same_roles() {
    let rig = rig(account(Locale::En, Profile::Standard)).await;
    let mut session = rig.connect().await;
    let list = session.list_mailboxes().await.unwrap();
    assert_eq!(
        list.find_special(SpecialUse::All).unwrap().name.display(),
        "[Gmail]/All Mail"
    );
    assert_eq!(
        list.find_special(SpecialUse::Trash).unwrap().name.display(),
        "[Gmail]/Trash"
    );
    assert!(list.missing_expected().is_empty());
    session.logout().await.unwrap();
    rig.finish().await;
}

#[tokio::test]
async fn a_hidden_all_mail_is_reported_not_hidden() {
    let rig = rig(account(Locale::En, Profile::HiddenAll)).await;
    let mut session = rig.connect().await;
    let list = session.list_mailboxes().await.unwrap();
    assert!(list.find_special(SpecialUse::All).is_none());
    assert_eq!(list.missing_expected(), vec![SpecialUse::All]);
    session.logout().await.unwrap();
    rig.finish().await;
}

#[tokio::test]
async fn nested_labels_keep_their_hierarchy_and_delimiter() {
    let rig = rig(account(Locale::En, Profile::Nested)).await;
    let mut session = rig.connect().await;
    let list = session.list_mailboxes().await.unwrap();
    assert!(
        list.mailboxes
            .iter()
            .any(|m| m.name.display().contains('/') && m.special_use.is_none())
    );
    assert!(list.mailboxes.iter().all(|m| m.delimiter == Some('/')));
    session.logout().await.unwrap();
    rig.finish().await;
}

#[tokio::test]
async fn ten_thousand_labels_parse_and_an_eleven_thousandth_is_too_large() {
    let rig = rig(account(Locale::En, Profile::Many(9_990))).await;
    let mut session = rig.connect().await;
    let started = std::time::Instant::now();
    let list: MailboxList = session.list_mailboxes().await.unwrap();
    assert!(list.mailboxes.len() >= 9_990);
    if !cfg!(debug_assertions) {
        assert!(
            started.elapsed() < Duration::from_millis(150),
            "10,000 mailboxes took {:?}",
            started.elapsed()
        );
    }
    session.logout().await.unwrap();
    rig.finish().await;

    let rig = self::rig(account(Locale::En, Profile::Many(10_500))).await;
    let mut session = rig.connect().await;
    assert!(matches!(
        session.list_mailboxes().await,
        Err(ImapError::TooLarge(_))
    ));
    drop(session);
    rig.finish().await;
}

#[tokio::test]
async fn examine_reports_the_counters_and_read_only_from_the_server() {
    let mailbox = FakeMailbox::new("INBOX")
        .with_attributes(&[])
        .with_messages(4321)
        .with_uid_validity(77)
        .with_uid_next(5000)
        .with_highest_modseq(Some(123_456));
    let rig =
        rig(FakeConfig::default().account(FakeAccount::new(USER).with_mailboxes(vec![mailbox])))
            .await;
    let mut session = rig.connect().await;
    let list = session.list_mailboxes().await.unwrap();
    let status = session
        .examine(list.resolve("inbox").unwrap())
        .await
        .unwrap();
    assert_eq!(status.exists, 4321);
    assert_eq!(status.uid_validity, 77);
    assert_eq!(status.uid_next, 5000);
    assert_eq!(status.highest_modseq, Some(123_456));
    assert!(status.read_only, "the fake answers [READ-ONLY]");
    assert!(session.bytes_received() > 0);
    session.logout().await.unwrap();

    let sent = verbs(&rig);
    assert_eq!(
        sent,
        [
            "CAPABILITY",
            "AUTHENTICATE",
            "CAPABILITY",
            "ENABLE",
            "LIST",
            "EXAMINE",
            "LOGOUT"
        ]
    );
    assert!(
        rig.fake
            .commands()
            .iter()
            .all(|c| matches!(c.class, CommandClass::Read | CommandClass::Auth))
    );
    rig.finish().await;
}

#[tokio::test]
async fn a_missing_highestmodseq_in_examine_is_fetched_with_status() {
    let mut config = account(Locale::En, Profile::Standard);
    config.examine_reports_modseq = false;
    let rig = rig(config).await;
    let mut session = rig.connect().await;
    let list = session.list_mailboxes().await.unwrap();
    let all = list.find_special(SpecialUse::All).unwrap();
    let status = session.examine(all).await.unwrap();
    assert!(
        status.highest_modseq.is_some(),
        "the STATUS fallback filled it"
    );
    assert_eq!(rig.fake.commands_with_verb("STATUS").len(), 1);
    session.logout().await.unwrap();
    rig.finish().await;
}

#[tokio::test]
async fn hostile_counters_from_the_server_are_refused() {
    let hostile = |m: FakeMailbox| {
        FakeConfig::default().account(FakeAccount::new(USER).with_mailboxes(vec![m]))
    };
    for (mailbox, why) in [
        (
            FakeMailbox::new("INBOX").with_messages(60_000_000),
            "EXISTS out of range",
        ),
        (
            FakeMailbox::new("INBOX").with_uid_validity(0),
            "UIDVALIDITY missing or zero",
        ),
        (
            FakeMailbox::new("INBOX").with_uid_next(0),
            "UIDNEXT missing or zero",
        ),
        (
            FakeMailbox::new("INBOX").with_highest_modseq(Some(1 << 53)),
            "HIGHESTMODSEQ out of range",
        ),
    ] {
        let rig = rig(hostile(mailbox)).await;
        let mut session = rig.connect().await;
        let list = session.list_mailboxes().await.unwrap();
        match session.examine(list.resolve("INBOX").unwrap()).await {
            Err(ImapError::Protocol(got)) => assert_eq!(got, why),
            other => panic!("{why}: {other:?}"),
        }
        drop(session);
        rig.finish().await;
    }
}

#[tokio::test]
async fn a_wrong_token_is_auth_rejected_and_nothing_else_is_sent() {
    let rig = rig(FakeConfig::default()).await;
    let creds = ImapCredentials::Xoauth2(Xoauth2 {
        user: USER.to_owned(),
        access_token: Secret::new("not-issued-by-the-fake"),
    });
    let result = ReadOnlySession::connect(
        &rig.endpoint,
        Arc::clone(&rig.tls),
        &creds,
        &ConnectOptions::default(),
    )
    .await;
    assert!(matches!(result, Err(ImapError::AuthRejected)), "{result:?}");
    // CAPABILITY, AUTHENTICATE, and the empty answer to the error challenge: no command after the failure.
    assert_eq!(verbs(&rig), ["CAPABILITY", "AUTHENTICATE"]);
    rig.finish().await;
}

#[tokio::test]
async fn a_token_for_another_user_is_auth_rejected() {
    let rig = rig(FakeConfig::default()).await;
    let creds = ImapCredentials::Xoauth2(Xoauth2 {
        user: USER.to_owned(),
        access_token: Secret::new(rig.fake.issue_access_token("someone-else@gmail.com")),
    });
    let result = ReadOnlySession::connect(
        &rig.endpoint,
        Arc::clone(&rig.tls),
        &creds,
        &ConnectOptions::default(),
    )
    .await;
    assert!(matches!(result, Err(ImapError::AuthRejected)), "{result:?}");
    rig.finish().await;
}

#[tokio::test]
async fn an_expired_token_is_auth_rejected() {
    let rig = rig(FakeConfig::default()).await;
    let creds = rig.creds();
    rig.fake.expire_access_tokens(USER);
    let result = ReadOnlySession::connect(
        &rig.endpoint,
        Arc::clone(&rig.tls),
        &creds,
        &ConnectOptions::default(),
    )
    .await;
    assert!(matches!(result, Err(ImapError::AuthRejected)), "{result:?}");
    rig.finish().await;
}

#[tokio::test]
async fn wrong_greetings_are_refused() {
    for (greeting, bye) in [
        (GreetingFault::Bye, true),
        (GreetingFault::Preauth, false),
        (GreetingFault::Garbage, false),
    ] {
        let rig = rig(FakeConfig::default()).await;
        rig.fake.set_faults(vec![Fault::Greeting(greeting)]);
        let result = rig.connect_with(&fast()).await;
        match (&result, bye) {
            (Err(ImapError::ServerBye), true) | (Err(ImapError::Protocol(_)), false) => {}
            _ => panic!("{greeting:?}: {result:?}"),
        }
        rig.finish().await;
    }
}

#[tokio::test]
async fn a_slow_server_is_a_timeout_not_a_hang() {
    let rig = rig(FakeConfig::default()).await;
    rig.fake.set_faults(vec![Fault::Delay(5_000)]);
    let started = std::time::Instant::now();
    let result = rig.connect_with(&fast()).await;
    assert!(
        matches!(result, Err(ImapError::Timeout { .. })),
        "{result:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(3));
    rig.finish().await;
}

#[tokio::test]
async fn a_slow_loris_server_is_a_timeout() {
    let rig = rig(FakeConfig::default()).await;
    let mut session = rig.connect_with(&fast()).await.expect("connect");
    rig.fake.set_faults(vec![Fault::SlowLoris]);
    let started = std::time::Instant::now();
    let result = session.list_mailboxes().await;
    assert!(
        matches!(result, Err(ImapError::Timeout { op: "command" })),
        "{result:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(3));
    drop(session);
    rig.finish().await;
}

#[tokio::test]
async fn a_dropped_connection_is_a_network_error() {
    let rig = rig(FakeConfig::default()).await;
    let mut session = rig.connect().await;
    rig.fake.set_faults(vec![Fault::DropAfter(0)]);
    let result = session.list_mailboxes().await;
    assert!(matches!(result, Err(ImapError::Network(_))), "{result:?}");
    drop(session);
    rig.finish().await;
}

#[tokio::test]
async fn a_truncated_answer_is_never_a_result() {
    let rig = rig(account(Locale::En, Profile::Standard)).await;
    let mut session = rig.connect().await;
    rig.fake.set_faults(vec![Fault::Truncate]);
    let result = session.list_mailboxes().await;
    assert!(
        result.is_err(),
        "a half answer must not parse as a list: {result:?}"
    );
    drop(session);
    rig.finish().await;
}

#[tokio::test]
async fn a_server_bye_in_the_middle_of_the_session_is_a_protocol_error() {
    let rig = rig(account(Locale::En, Profile::Standard)).await;
    let mut session = rig.connect().await;
    rig.fake.set_faults(vec![Fault::Bye]);
    let result = session.list_mailboxes().await;
    assert!(
        matches!(
            result,
            Err(ImapError::ServerBye | ImapError::Network(_) | ImapError::Protocol(_))
        ),
        "{result:?}"
    );
    drop(session);
    rig.finish().await;
}

#[tokio::test]
async fn oversize_lines_and_literals_are_too_large_with_bounded_memory() {
    for fault in [
        Fault::OversizeLine,
        Fault::OversizeLiteral,
        Fault::EndlessLine,
    ] {
        let rig = rig(account(Locale::En, Profile::Standard)).await;
        let mut session = rig.connect().await;
        rig.fake.set_faults(vec![fault.clone()]);
        let result = session.list_mailboxes().await;
        assert!(
            matches!(result, Err(ImapError::TooLarge(_))),
            "{fault:?}: {result:?}"
        );
        // The session refuses to go on after a violation.
        assert!(session.list_mailboxes().await.is_err());
        // Far less than the 1 MiB / 1 GiB / 64 MiB the server offered was ever read.
        assert!(
            session.bytes_received() < 3 * 1024 * 1024,
            "{}",
            session.bytes_received()
        );
        drop(session);
        rig.finish().await;
    }
}

#[tokio::test]
async fn a_certificate_from_an_unknown_ca_is_refused_before_any_credential_is_sent() {
    let server = rig(FakeConfig::default()).await;
    // A client that trusts a different test CA.
    let other = FakeGmail::start(FakeConfig::default()).await.unwrap();
    let wrong = endpoints_for(&other);
    let result = ReadOnlySession::connect(
        &server.endpoint,
        wrong.tls(),
        &server.creds(),
        &ConnectOptions::default(),
    )
    .await;
    // Both fakes name their CA alike, so rustls may report the other key as an unknown issuer or as a bad
    // signature: either way the handshake is refused and the wire code is `tlsFailed`.
    assert!(
        matches!(
            result,
            Err(ImapError::Network(NetError::Tls(
                TlsKind::UnknownIssuer | TlsKind::Other
            )))
        ),
        "{result:?}"
    );
    assert_eq!(result.unwrap_err().code(), "tlsFailed");
    assert!(
        server.fake.commands().is_empty(),
        "nothing was sent over the refused connection"
    );
    other.shutdown().await;
    server.finish().await;
}

#[tokio::test]
async fn an_unreachable_endpoint_is_a_network_error() {
    let server = rig(FakeConfig::default()).await;
    let closed = Endpoint {
        host: "127.0.0.1".to_owned(),
        port: 1,
    };
    let result =
        ReadOnlySession::connect(&closed, Arc::clone(&server.tls), &server.creds(), &fast()).await;
    assert!(
        matches!(
            result,
            Err(ImapError::Network(_) | ImapError::Timeout { .. })
        ),
        "{result:?}"
    );
    let bad_name = Endpoint {
        host: "bad host".to_owned(),
        port: 993,
    };
    let result =
        ReadOnlySession::connect(&bad_name, Arc::clone(&server.tls), &server.creds(), &fast())
            .await;
    assert!(
        matches!(result, Err(ImapError::Network(NetError::InvalidName))),
        "{result:?}"
    );
    server.finish().await;
}

#[tokio::test]
async fn the_token_never_appears_in_the_command_log() {
    let rig = rig(FakeConfig::default()).await;
    let creds = rig.creds();
    let ImapCredentials::Xoauth2(inner) = &creds else {
        panic!("rig credentials are XOAUTH2");
    };
    let token = inner.access_token.expose().to_owned();
    let session = ReadOnlySession::connect(
        &rig.endpoint,
        Arc::clone(&rig.tls),
        &creds,
        &ConnectOptions::default(),
    )
    .await
    .unwrap();
    drop(session);
    for command in rig.fake.commands() {
        assert!(!command.line.contains(&token), "{}", command.line);
    }
    rig.finish().await;
}
