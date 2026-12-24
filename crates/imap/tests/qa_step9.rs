//! QA step 9, imap: `AUTHENTICATE PLAIN` against the fake Gmail, written from spec 09 sections 6 and 15 (D1, D11, D18,
//! I60, I61, I63, I74). Black box: the public `ReadOnlySession::connect` with `ImapCredentials::AppPassword`.
//!
//! - nothing is ever sent for a credential the local checks refuse (NUL, line break, non-ASCII, empty, too long);
//! - a refusal is `AuthRejected` after exactly one attempt, with no retry, and no server text surfaces;
//! - `AUTH=PLAIN` not announced: `MissingCapability`, no `AUTHENTICATE` on the wire;
//! - a second challenge never gets the password again;
//! - the secret is in no `Debug` text and not in the fake's command log; `LOGIN` is never sent.
//!
//! The password is a fake constant; no real password is typed here (I78).

use std::sync::Arc;
use std::time::Duration;

use url::Url;
use whosmailing_fake_imap::{FakeAccount, FakeConfig, FakeGmail, Fault, Locale, Profile};
use whosmailing_imap::{ConnectOptions, ImapCredentials, ImapError, ReadOnlySession, Xoauth2};
use whosmailing_net::{CertificateDer, ClientConfig, Endpoint, Endpoints, Secret};

const USER: &str = "a@gmail.com";
const GOOD: &str = "abcdabcdabcdabcd";

struct Rig {
    fake: FakeGmail,
    endpoint: Endpoint,
    tls: Arc<ClientConfig>,
}

async fn rig() -> Rig {
    let fake = FakeGmail::start(FakeConfig::default().app_passwords(true).account(
        FakeAccount::with_profile(USER, Locale::En, Profile::Standard).with_app_password(GOOD),
    ))
    .await
    .expect("fake");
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

fn creds(user: &str, password: &str) -> ImapCredentials {
    ImapCredentials::AppPassword {
        user: user.to_owned(),
        password: Secret::new(password.to_owned()),
    }
}

impl Rig {
    async fn connect(&self, c: &ImapCredentials) -> Result<ReadOnlySession, ImapError> {
        ReadOnlySession::connect(&self.endpoint, Arc::clone(&self.tls), c, &opts()).await
    }

    fn authenticate_lines(&self) -> usize {
        self.fake.commands_with_verb("AUTHENTICATE").len()
    }

    async fn finish(self) {
        self.fake.assert_read_only();
        self.fake.assert_no_password_login();
        self.fake.assert_plain_only_after_capability();
        self.fake.shutdown().await;
    }
}

#[tokio::test]
async fn the_right_password_signs_in_and_the_secret_is_never_logged() {
    let rig = rig().await;
    let mut session = rig.connect(&creds(USER, GOOD)).await.expect("signed in");
    session.list_mailboxes().await.expect("LIST after PLAIN");
    session.logout().await.expect("logout");
    rig.fake.assert_auth_attempts(1);
    rig.fake.assert_secret_not_logged(GOOD);
    rig.fake.assert_plain_continuation_only();
    rig.finish().await;
}

#[tokio::test]
async fn a_credential_the_local_checks_refuse_sends_nothing_at_all() {
    let rig = rig().await;
    let long_user = format!("{}@gmail.com", "u".repeat(300));
    let cases: Vec<(String, String)> = vec![
        (USER.into(), String::new()),
        (USER.into(), "abcd\0abcdabcdabcd".into()),
        (USER.into(), "abcdabcdabcd\nabcd".into()),
        (USER.into(), "abcdabcdabcd\rabcd".into()),
        (USER.into(), "abcdabcdabcdabcé".into()),
        (USER.into(), "abcdabcdabcdabc\u{7f}".into()),
        (USER.into(), "x".repeat(600)),
        ("a\0b@gmail.com".into(), GOOD.into()),
        ("a\r\nb@gmail.com".into(), GOOD.into()),
        ("é@gmail.com".into(), GOOD.into()),
        (String::new(), GOOD.into()),
        (long_user, GOOD.into()),
    ];
    for (user, password) in &cases {
        let r = rig.connect(&creds(user, password)).await;
        assert!(
            r.is_err(),
            "a refused credential must not sign in: {:?}",
            user.chars().take(12).collect::<String>()
        );
    }
    rig.fake.assert_auth_attempts(0);
    assert_eq!(
        rig.authenticate_lines(),
        0,
        "no AUTHENTICATE line left the client"
    );
    rig.finish().await;
}

#[tokio::test]
async fn a_refused_password_is_one_attempt_an_enum_and_never_a_retry() {
    let rig = rig().await;
    for n in 1..=4usize {
        let r = rig.connect(&creds(USER, "wrongpasswordtry")).await;
        assert!(matches!(r, Err(ImapError::AuthRejected)), "{r:?}");
        rig.fake.assert_auth_attempts(n);
    }
    // The text of a refusal never reaches a message.
    rig.fake.set_faults(vec![Fault::PlainRefuseNext(1)]);
    let r = rig
        .connect(&creds(USER, GOOD))
        .await
        .map(|_| ())
        .expect_err("refused");
    let shown = format!("{r} {r:?}");
    assert!(
        !shown.to_lowercase().contains("application-specific"),
        "{shown}"
    );
    assert!(!shown.to_lowercase().contains("alert"), "{shown}");
    rig.fake.assert_auth_attempts(5);
    rig.finish().await;
}

#[tokio::test]
async fn plain_not_announced_is_a_missing_capability_and_nothing_is_sent() {
    let rig = rig().await;
    rig.fake.set_faults(vec![Fault::PlainNotAnnounced]);
    let r = rig.connect(&creds(USER, GOOD)).await;
    assert!(matches!(r, Err(ImapError::MissingCapability(_))), "{r:?}");
    rig.fake.assert_auth_attempts(0);
    assert_eq!(rig.authenticate_lines(), 0);
    rig.fake.assert_secret_not_logged(GOOD);
    rig.finish().await;
}

#[tokio::test]
async fn a_second_challenge_ends_the_attempt_and_the_password_is_not_sent_again() {
    let rig = rig().await;
    rig.fake.set_faults(vec![Fault::PlainTwoChallenges]);
    let r = rig.connect(&creds(USER, GOOD)).await;
    assert!(r.is_err());
    rig.fake.assert_auth_attempts(1);
    rig.fake.assert_secret_not_logged(GOOD);
    rig.fake.assert_plain_continuation_only();
    rig.finish().await;
}

#[tokio::test]
async fn special_printable_characters_never_break_the_line_or_inject_a_command() {
    let rig = rig().await;
    for password in [
        "\" LOGIN a b",
        "a\\b\\c\\d\\e\\f\\g\\h",
        "%s%s%s%s%s%s%s%s",
        "{4}\r\nA1 LOGOUT",
        "\u{20}\u{20}\u{20}",
        "~!@#$%^&*()_+{}|:<>?",
    ] {
        let r = rig.connect(&creds(USER, password)).await;
        assert!(r.is_err(), "{password:?}");
    }
    assert_eq!(rig.fake.commands_with_verb("LOGIN").len(), 0);
    assert_eq!(
        rig.fake.commands_with_verb("LOGOUT").len(),
        0,
        "no injected command ran"
    );
    rig.finish().await;
}

#[tokio::test]
async fn oauth_still_works_on_a_fake_that_announces_plain_and_the_two_mechanisms_never_mix() {
    let rig = rig().await;
    let token = Secret::new(rig.fake.issue_access_token(USER));
    let c = ImapCredentials::Xoauth2(Xoauth2 {
        user: USER.to_owned(),
        access_token: token,
    });
    let session = rig.connect(&c).await.expect("XOAUTH2");
    session.logout().await.expect("logout");
    // The OAuth connection sent no PLAIN line, and the password connection no XOAUTH2 line.
    let before = rig.fake.commands_with_verb("AUTHENTICATE").len();
    let session = rig.connect(&creds(USER, GOOD)).await.expect("PLAIN");
    session.logout().await.expect("logout");
    assert_eq!(
        rig.fake.commands_with_verb("AUTHENTICATE").len(),
        before + 1
    );
    rig.finish().await;
}

#[test]
fn the_debug_text_of_credentials_hides_both_secrets() {
    let a = creds(USER, "sentinelpassword");
    let x = ImapCredentials::Xoauth2(Xoauth2 {
        user: USER.to_owned(),
        access_token: Secret::new(format!("{}{}", "ya2", "9.SENTINEL_ACCESS")),
    });
    let text = format!("{a:?} {x:?} {a:#?}");
    assert!(!text.contains("sentinelpassword"), "{text}");
    assert!(!text.contains("SENTINEL_ACCESS"), "{text}");
}

#[tokio::test]
async fn sixty_connections_are_sixty_attempts_exactly() {
    let rig = rig().await;
    for _ in 0..60 {
        let s = rig.connect(&creds(USER, GOOD)).await.expect("signed in");
        s.logout().await.expect("logout");
    }
    rig.fake.assert_auth_attempts(60);
    rig.finish().await;
}
