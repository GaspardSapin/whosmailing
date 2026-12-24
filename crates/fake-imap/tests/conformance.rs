//! The fake against the IMAP client the production code uses (`async-imap`): proof that it speaks real IMAP
//! and not just what a hand-written client expects.

mod common;

use async_imap::imap_proto::{MailboxDatum, NameAttribute, Response};
use async_imap::types::Mailbox;
use async_imap::{Authenticator, Client, Session};
use common::{STEP, tls_connect};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use whosmailing_fake_imap::{FakeConfig, FakeGmail, Fault, Locale};

const EMAIL: &str = "a@gmail.com";

/// The XOAUTH2 authenticator: the initial challenge gets the credentials, a later one (Gmail's error JSON)
/// gets an empty line.
struct Xoauth2 {
    user: String,
    token: String,
    calls: u32,
}

impl Authenticator for &mut Xoauth2 {
    type Response = String;

    fn process(&mut self, _challenge: &[u8]) -> String {
        self.calls += 1;
        if self.calls == 1 {
            format!("user={}\x01auth=Bearer {}\x01\x01", self.user, self.token)
        } else {
            String::new()
        }
    }
}

type Conn = Session<TlsStream<TcpStream>>;

async fn client(fake: &FakeGmail) -> Client<TlsStream<TcpStream>> {
    let info = fake.connection_info();
    let mut client = Client::new(tls_connect(&info, info.imap_port).await);
    let greeting = tokio::time::timeout(STEP, client.read_response())
        .await
        .expect("greeting in time")
        .expect("read")
        .expect("a greeting");
    assert!(
        matches!(greeting.parsed(), Response::Data { .. }),
        "{greeting:?}"
    );
    client
}

async fn login(
    fake: &FakeGmail,
    email: &str,
    token: &str,
) -> Result<Conn, async_imap::error::Error> {
    let mut auth = Xoauth2 {
        user: email.to_owned(),
        token: token.to_owned(),
        calls: 0,
    };
    client(fake)
        .await
        .authenticate("XOAUTH2", &mut auth)
        .await
        .map_err(|(err, _)| err)
}

#[tokio::test]
async fn async_imap_authenticates_lists_examines_and_logs_out() {
    let fake = FakeGmail::start(FakeConfig::default())
        .await
        .expect("starts");
    let token = fake.issue_access_token(EMAIL);
    let mut session = login(&fake, EMAIL, &token).await.expect("authenticated");

    let caps = session.capabilities().await.expect("capabilities");
    assert!(caps.has_str("CONDSTORE") && caps.has_str("SPECIAL-USE"));
    assert!(!caps.has_str("AUTH=XOAUTH2"), "the post-auth list differs");

    // LIST through the client's own parser (`run_command` + `read_response` + imap-proto).
    let id = session.run_command("LIST \"\" \"*\"").await.expect("sent");
    let mut roles = Vec::new();
    loop {
        let response = session
            .read_response()
            .await
            .expect("read")
            .expect("a response");
        match response.parsed() {
            Response::MailboxData(MailboxDatum::List(entry)) => {
                let name = &entry.name;
                let special = entry.name_attributes.iter().find_map(|a| match a {
                    NameAttribute::All => Some("all"),
                    NameAttribute::Sent => Some("sent"),
                    NameAttribute::Trash => Some("trash"),
                    NameAttribute::Junk => Some("junk"),
                    NameAttribute::Drafts => Some("drafts"),
                    NameAttribute::Flagged => Some("flagged"),
                    NameAttribute::Extension(e) if e.eq_ignore_ascii_case("\\Important") => {
                        Some("important")
                    }
                    _ => None,
                });
                if let Some(role) = special {
                    roles.push((role, name.to_string()));
                }
            }
            Response::Done { tag, .. } => {
                assert_eq!(tag, &id);
                break;
            }
            _ => {}
        }
    }
    roles.sort();
    let roles: Vec<_> = roles.iter().map(|(r, _)| *r).collect();
    assert_eq!(
        roles,
        [
            "all",
            "drafts",
            "flagged",
            "important",
            "junk",
            "sent",
            "trash"
        ]
    );

    session
        .run_command_and_check_ok("ENABLE CONDSTORE")
        .await
        .expect("enable");
    let mailbox: Mailbox = session.examine("INBOX").await.expect("examine");
    assert_eq!(mailbox.exists, 12);
    assert_eq!(mailbox.recent, 0);
    assert_eq!(mailbox.uid_validity, Some(1000));
    assert_eq!(mailbox.uid_next, Some(13));
    assert_eq!(mailbox.highest_modseq, Some(121));
    assert!(mailbox.permanent_flags.is_empty());

    let status = session
        .status("INBOX", "(MESSAGES UIDNEXT HIGHESTMODSEQ)")
        .await
        .expect("status");
    assert_eq!(status.exists, 12);
    assert_eq!(status.uid_next, Some(13));
    session.noop().await.expect("noop");
    session.logout().await.expect("logout");

    fake.assert_read_only();
    fake.assert_no_password_login();
    fake.shutdown().await;
}

#[tokio::test]
async fn async_imap_sees_a_rejected_login_as_an_error() {
    let fake = FakeGmail::start(FakeConfig::default())
        .await
        .expect("starts");
    let err = login(&fake, EMAIL, "ya29.not-issued").await.err();
    let text = err.map(|e| e.to_string()).unwrap_or_default();
    assert!(
        text.contains("AUTHENTICATIONFAILED")
            || text.to_lowercase().contains("invalid credentials"),
        "{text}"
    );
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn async_imap_parses_the_french_profile() {
    let fake = FakeGmail::start(FakeConfig::default().locale(Locale::Fr))
        .await
        .expect("starts");
    let token = fake.issue_access_token(EMAIL);
    let mut session = login(&fake, EMAIL, &token).await.expect("authenticated");
    let id = session.run_command("LIST \"\" \"*\"").await.expect("sent");
    let mut names = Vec::new();
    loop {
        let response = session
            .read_response()
            .await
            .expect("read")
            .expect("a response");
        match response.parsed() {
            Response::MailboxData(MailboxDatum::List(entry)) => names.push(entry.name.to_string()),
            Response::Done { tag, .. } if tag == &id => break,
            _ => {}
        }
    }
    // The client's parser hands the wire (modified UTF-7) form back: decoding is the imap crate's job.
    assert!(
        names.contains(&"[Gmail]/Messages envoy&AOk-s".to_owned()),
        "{names:?}"
    );
    assert!(names.contains(&"[Gmail]/Tous les messages".to_owned()));
    fake.shutdown().await;
}

#[tokio::test]
async fn faults_reach_a_real_client() {
    let fake = FakeGmail::start(FakeConfig::default())
        .await
        .expect("starts");
    let token = fake.issue_access_token(EMAIL);
    let mut session = login(&fake, EMAIL, &token).await.expect("authenticated");

    fake.set_faults(vec![Fault::Bye]);
    // Note: `Session::noop` swallows a BYE followed by a close (its parser stops at the end of the stream);
    // `run_command_and_check_ok` reports it.
    let err = session.run_command_and_check_ok("NOOP").await;
    assert!(err.is_err(), "BYE ends the session");

    fake.set_faults(vec![Fault::DropAfter(1)]);
    let token = fake.issue_access_token(EMAIL);
    // The handshake needs one command (AUTHENTICATE): it works, the next command is dropped.
    let mut session = login(&fake, EMAIL, &token).await.expect("authenticated");
    assert!(session.run_command_and_check_ok("NOOP").await.is_err());

    fake.set_faults(vec![Fault::Truncate]);
    let token = fake.issue_access_token(EMAIL);
    let result = login(&fake, EMAIL, &token).await;
    assert!(
        result.is_err(),
        "a truncated answer cannot complete the login"
    );
    fake.shutdown().await;
}
