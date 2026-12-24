//! `AUTHENTICATE PLAIN` on the fake (spec 09 D9, D18, I60, I66, I73), spoken by a raw TLS client: capabilities,
//! success and refusal, the faults, the oracles, and the `--app-passwords` flag of the binary.

mod common;

use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use common::{Raw, last};
use whosmailing_fake_imap::{
    AuthOutcome, ConnectionInfo, FAKE_APP_PASSWORD, FakeAccount, FakeConfig, FakeGmail, Fault,
};

const EMAIL: &str = "a@gmail.com";
/// A made-up per-account password (16 letters), distinct from `FAKE_APP_PASSWORD`.
const OTHER_PASSWORD: &str = "zyxwvutsrqponmlk";
const PRE_AUTH_PLAIN: &str =
    "SASL-IR AUTH=XOAUTH2 AUTH=PLAIN AUTH=PLAIN-CLIENTTOKEN AUTH=OAUTHBEARER";
const ALERT: &str = "NO [ALERT] Application-specific password required";
const FAILED: &str = "NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)";

async fn start(config: FakeConfig) -> FakeGmail {
    FakeGmail::start(config).await.expect("starts")
}

fn plain(authz: &str, user: &str, password: &str) -> String {
    STANDARD.encode(format!("{authz}\0{user}\0{password}"))
}

/// Connects, reads the capability list (so PLAIN is announced on the connection) and returns the client.
async fn with_capability(fake: &FakeGmail) -> (Raw, String) {
    let (mut raw, _) = Raw::connect(fake).await;
    let reply = raw.cmd("C1", "CAPABILITY").await;
    let caps = reply.first().cloned().unwrap_or_default();
    (raw, caps)
}

/// `AUTHENTICATE PLAIN` in the continuation form: the command, the `+`, the response; the tagged answer.
async fn authenticate(raw: &mut Raw, tag: &str, response: &str) -> String {
    raw.send(&format!("{tag} AUTHENTICATE PLAIN")).await;
    let plus = raw.line().await;
    assert!(plus.starts_with('+'), "{plus}");
    raw.send(response).await;
    raw.line().await
}

fn panics(f: impl FnOnce()) -> bool {
    catch_unwind(AssertUnwindSafe(f)).is_err()
}

#[tokio::test]
async fn off_by_default_nothing_changes() {
    let fake = start(FakeConfig::default()).await;
    let (mut raw, caps) = with_capability(&fake).await;
    assert!(
        !caps.contains("PLAIN") && !caps.contains("SASL-IR"),
        "{caps}"
    );
    let reply = raw.cmd("A1", "AUTHENTICATE PLAIN").await;
    assert!(last(&reply).starts_with("A1 NO [CANNOT]"), "{reply:?}");
    assert!(fake.plain_attempts().is_empty());
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn the_pre_auth_list_mirrors_gmail_and_the_post_auth_list_has_no_mechanism() {
    let fake = start(FakeConfig::default().app_passwords(true)).await;
    let (mut raw, caps) = with_capability(&fake).await;
    assert!(caps.contains(PRE_AUTH_PLAIN), "{caps}");
    // The order of real Gmail: SASL-IR directly before the first AUTH=, PLAIN words after XOAUTH2.
    let words: Vec<&str> = caps.split(' ').collect();
    let at = words.iter().position(|w| *w == "SASL-IR").expect("SASL-IR");
    assert_eq!(words.get(at + 1), Some(&"AUTH=XOAUTH2"));
    let reply = authenticate(&mut raw, "A1", &plain("", EMAIL, FAKE_APP_PASSWORD)).await;
    assert!(reply.starts_with("A1 OK [CAPABILITY IMAP4rev1"), "{reply}");
    assert!(
        !reply.contains("AUTH=") && !reply.contains("SASL-IR"),
        "{reply}"
    );
    let after = raw.cmd("A2", "CAPABILITY").await;
    assert!(!after.first().cloned().unwrap_or_default().contains("AUTH="));
    fake.shutdown().await;
}

#[tokio::test]
async fn a_right_password_logs_in_and_the_oracles_pass() {
    let fake = start(FakeConfig::default().app_passwords(true)).await;
    let (mut raw, _) = with_capability(&fake).await;
    let reply = authenticate(&mut raw, "A1", &plain("", EMAIL, FAKE_APP_PASSWORD)).await;
    assert!(
        reply.ends_with(&format!("{EMAIL} authenticated (Success)")),
        "{reply}"
    );
    let list = raw.cmd("A2", "LIST \"\" \"*\"").await;
    assert!(last(&list).starts_with("A2 OK"), "{list:?}");
    assert_eq!(fake.auth_attempts(), 1);
    let records = fake.plain_attempts();
    assert_eq!(records.len(), 1);
    let record = records.first().expect("one record");
    assert_eq!(record.user, EMAIL);
    assert!(record.announced && !record.initial_response);
    assert_eq!(record.response_lines, 1);
    assert_eq!(record.outcome, AuthOutcome::Accepted);
    fake.assert_auth_attempts(1);
    fake.assert_no_password_login();
    fake.assert_secret_not_logged(FAKE_APP_PASSWORD);
    fake.assert_plain_only_after_capability();
    fake.assert_plain_continuation_only();
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn a_wrong_password_user_or_identity_is_refused_without_a_challenge() {
    let fake = start(FakeConfig::default().app_passwords(true)).await;
    let cases = [
        ("wrong password", plain("", EMAIL, "aaaaaaaaaaaaaaaa")),
        ("empty password", plain("", EMAIL, "")),
        (
            "prefix of the password",
            plain("", EMAIL, &FAKE_APP_PASSWORD[..15]),
        ),
        (
            "password plus one",
            plain("", EMAIL, &format!("{FAKE_APP_PASSWORD}x")),
        ),
        (
            "unknown user",
            plain("", "nobody@gmail.com", FAKE_APP_PASSWORD),
        ),
        (
            "another identity",
            plain("other@gmail.com", EMAIL, FAKE_APP_PASSWORD),
        ),
        ("not base64", "!!!not base64!!!".to_owned()),
        (
            "one NUL",
            STANDARD.encode(format!("{EMAIL}\0{FAKE_APP_PASSWORD}")),
        ),
        (
            "three NULs",
            STANDARD.encode(format!("\0{EMAIL}\0{FAKE_APP_PASSWORD}\0")),
        ),
        ("not UTF-8", STANDARD.encode([0u8, 0xff, 0, 0xfe])),
    ];
    for (name, response) in &cases {
        let (mut raw, _) = with_capability(&fake).await;
        let reply = authenticate(&mut raw, "A1", response).await;
        assert_eq!(reply, format!("A1 {FAILED}"), "{name}");
        // Still not authenticated.
        let list = raw.cmd("A2", "LIST \"\" \"*\"").await;
        assert!(last(&list).starts_with("A2 BAD"), "{name}: {list:?}");
    }
    assert_eq!(fake.auth_attempts(), cases.len());
    fake.assert_no_password_login();
    fake.shutdown().await;
}

#[tokio::test]
async fn the_user_is_matched_without_case_and_the_identity_may_repeat_it() {
    let fake = start(FakeConfig::default().app_passwords(true)).await;
    let (mut raw, _) = with_capability(&fake).await;
    let reply = authenticate(
        &mut raw,
        "A1",
        &plain(EMAIL, "A@GMAIL.COM", FAKE_APP_PASSWORD),
    )
    .await;
    assert!(reply.starts_with("A1 OK"), "{reply}");
    fake.shutdown().await;
}

#[tokio::test]
async fn each_account_has_its_own_password() {
    let config = FakeConfig::default()
        .app_passwords(true)
        .account(FakeAccount::new("one@gmail.com").with_app_password(OTHER_PASSWORD))
        .account(FakeAccount::new("two@gmail.com"));
    let fake = start(config).await;
    let (mut raw, _) = with_capability(&fake).await;
    let reply = authenticate(
        &mut raw,
        "A1",
        &plain("", "one@gmail.com", FAKE_APP_PASSWORD),
    )
    .await;
    assert_eq!(
        reply,
        format!("A1 {FAILED}"),
        "the default is not the password of account one"
    );
    let (mut raw, _) = with_capability(&fake).await;
    let reply = authenticate(&mut raw, "A1", &plain("", "one@gmail.com", OTHER_PASSWORD)).await;
    assert!(reply.starts_with("A1 OK"), "{reply}");
    let (mut raw, _) = with_capability(&fake).await;
    let reply = authenticate(&mut raw, "A1", &plain("", "two@gmail.com", OTHER_PASSWORD)).await;
    assert_eq!(reply, format!("A1 {FAILED}"));
    let (mut raw, _) = with_capability(&fake).await;
    let reply = authenticate(
        &mut raw,
        "A1",
        &plain("", "two@gmail.com", FAKE_APP_PASSWORD),
    )
    .await;
    assert!(reply.starts_with("A1 OK"), "{reply}");
    fake.shutdown().await;
}

#[tokio::test]
async fn xoauth2_still_works_next_to_plain() {
    let fake = start(FakeConfig::default().app_passwords(true)).await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    let list = raw.cmd("A2", "LIST \"\" \"*\"").await;
    assert!(last(&list).starts_with("A2 OK"));
    assert_eq!(fake.auth_attempts(), 1);
    assert!(fake.plain_attempts().is_empty());
    fake.shutdown().await;
}

#[tokio::test]
async fn a_second_authentication_on_a_logged_in_connection_is_bad() {
    let fake = start(FakeConfig::default().app_passwords(true)).await;
    let (mut raw, _) = with_capability(&fake).await;
    authenticate(&mut raw, "A1", &plain("", EMAIL, FAKE_APP_PASSWORD)).await;
    let reply = raw.cmd("A2", "AUTHENTICATE PLAIN").await;
    assert!(last(&reply).starts_with("A2 BAD"), "{reply:?}");
    fake.shutdown().await;
}

#[tokio::test]
async fn plain_not_announced_hides_the_mechanism_and_the_oracle_catches_a_blind_client() {
    let fake = start(FakeConfig::default().app_passwords(true)).await;
    fake.set_faults(vec![Fault::PlainNotAnnounced]);
    let (mut raw, caps) = with_capability(&fake).await;
    assert!(
        !caps.contains("PLAIN") && !caps.contains("SASL-IR"),
        "{caps}"
    );
    assert!(caps.contains("AUTH=XOAUTH2"), "{caps}");
    fake.assert_plain_only_after_capability();
    // A client that sends the password anyway: the fake serves it (a broken server) and the oracle names it.
    authenticate(&mut raw, "A1", &plain("", EMAIL, FAKE_APP_PASSWORD)).await;
    assert!(panics(|| fake.assert_plain_only_after_capability()));
    fake.shutdown().await;
}

#[tokio::test]
async fn a_client_that_never_asked_for_the_capability_is_blind_too() {
    let fake = start(FakeConfig::default().app_passwords(true)).await;
    let (mut raw, _) = Raw::connect(&fake).await;
    authenticate(&mut raw, "A1", &plain("", EMAIL, FAKE_APP_PASSWORD)).await;
    assert!(panics(|| fake.assert_plain_only_after_capability()));
    fake.shutdown().await;
}

#[tokio::test]
async fn plain_refuse_next_refuses_that_many_then_serves_again() {
    let fake = start(FakeConfig::default().app_passwords(true)).await;
    fake.set_faults(vec![Fault::PlainRefuseNext(2)]);
    for _ in 0..2 {
        let (mut raw, _) = with_capability(&fake).await;
        let reply = authenticate(&mut raw, "A1", &plain("", EMAIL, FAKE_APP_PASSWORD)).await;
        assert_eq!(reply, format!("A1 {ALERT}"));
    }
    let (mut raw, _) = with_capability(&fake).await;
    let reply = authenticate(&mut raw, "A1", &plain("", EMAIL, FAKE_APP_PASSWORD)).await;
    assert!(reply.starts_with("A1 OK"), "{reply}");
    assert_eq!(fake.auth_attempts(), 3);
    // `set_faults` restarts the counter.
    fake.set_faults(vec![Fault::PlainRefuseNext(1)]);
    let (mut raw, _) = with_capability(&fake).await;
    let reply = authenticate(&mut raw, "A1", &plain("", EMAIL, FAKE_APP_PASSWORD)).await;
    assert_eq!(reply, format!("A1 {ALERT}"));
    fake.shutdown().await;
}

#[tokio::test]
async fn auth_failures_also_refuse_plain() {
    let fake = start(FakeConfig::default().app_passwords(true)).await;
    fake.set_faults(vec![Fault::AuthFailures(1)]);
    let (mut raw, _) = with_capability(&fake).await;
    let reply = authenticate(&mut raw, "A1", &plain("", EMAIL, FAKE_APP_PASSWORD)).await;
    assert!(reply.starts_with("A1 NO"), "{reply}");
    let (mut raw, _) = with_capability(&fake).await;
    let reply = authenticate(&mut raw, "A1", &plain("", EMAIL, FAKE_APP_PASSWORD)).await;
    assert!(reply.starts_with("A1 OK"), "{reply}");
    fake.shutdown().await;
}

#[tokio::test]
async fn a_revoked_password_fails_every_later_attempt() {
    let fake = start(FakeConfig::default().app_passwords(true)).await;
    fake.set_faults(vec![Fault::AppPasswordRevokedAfter(2)]);
    for round in 1..=5 {
        let (mut raw, _) = with_capability(&fake).await;
        let reply = authenticate(&mut raw, "A1", &plain("", EMAIL, FAKE_APP_PASSWORD)).await;
        if round <= 2 {
            assert!(reply.starts_with("A1 OK"), "round {round}: {reply}");
        } else {
            assert_eq!(reply, format!("A1 {FAILED}"), "round {round}");
        }
    }
    assert_eq!(fake.auth_attempts(), 5);
    // A revoked-at-once password (`0`).
    fake.set_faults(vec![Fault::AppPasswordRevokedAfter(0)]);
    let (mut raw, _) = with_capability(&fake).await;
    let reply = authenticate(&mut raw, "A1", &plain("", EMAIL, FAKE_APP_PASSWORD)).await;
    assert_eq!(reply, format!("A1 {FAILED}"));
    fake.shutdown().await;
}

#[tokio::test]
async fn two_challenges_ask_for_a_second_line_and_the_attempt_ends_refused() {
    let fake = start(FakeConfig::default().app_passwords(true)).await;
    fake.set_faults(vec![Fault::PlainTwoChallenges]);
    let (mut raw, _) = with_capability(&fake).await;
    raw.send("A1 AUTHENTICATE PLAIN").await;
    assert!(raw.line().await.starts_with('+'));
    raw.send(&plain("", EMAIL, FAKE_APP_PASSWORD)).await;
    let second = raw.line().await;
    assert!(second.starts_with('+'), "a second challenge: {second}");
    raw.send("*").await;
    assert_eq!(raw.line().await, format!("A1 {FAILED}"));
    let records = fake.plain_attempts();
    assert_eq!(records.first().map(|r| r.response_lines), Some(2));
    assert_eq!(
        records.first().map(|r| r.outcome),
        Some(AuthOutcome::Refused)
    );
    // The client that does not answer the second challenge but closes: no panic, no record of success.
    let (mut raw, _) = with_capability(&fake).await;
    raw.send("A1 AUTHENTICATE PLAIN").await;
    raw.line().await;
    raw.send(&plain("", EMAIL, FAKE_APP_PASSWORD)).await;
    raw.line().await;
    drop(raw);
    fake.shutdown().await;
}

#[tokio::test]
async fn cancel_an_oversize_line_and_a_close_are_recorded() {
    let fake = start(FakeConfig::default().app_passwords(true)).await;
    let (mut raw, _) = with_capability(&fake).await;
    raw.send("A1 AUTHENTICATE PLAIN").await;
    raw.line().await;
    raw.send("*").await;
    assert!(raw.line().await.starts_with("A1 BAD"));
    let (mut raw, _) = with_capability(&fake).await;
    raw.send("A1 AUTHENTICATE PLAIN").await;
    raw.line().await;
    raw.send(&"A".repeat(20_000)).await;
    let answer = raw
        .try_line(Duration::from_secs(5))
        .await
        .unwrap_or_default();
    assert!(answer.starts_with("A1 BAD"), "{answer}");
    let (mut raw, _) = with_capability(&fake).await;
    raw.send("A1 AUTHENTICATE PLAIN").await;
    raw.line().await;
    drop(raw);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let outcomes: Vec<AuthOutcome> = fake.plain_attempts().iter().map(|r| r.outcome).collect();
    assert_eq!(
        outcomes,
        vec![
            AuthOutcome::Cancelled,
            AuthOutcome::TooLong,
            AuthOutcome::Closed
        ]
    );
    fake.assert_auth_attempts(3);
    fake.shutdown().await;
}

#[tokio::test]
async fn an_inline_response_works_but_the_oracle_names_it_and_the_log_elides_it() {
    let fake = start(FakeConfig::default().app_passwords(true)).await;
    let (mut raw, _) = with_capability(&fake).await;
    let reply = raw
        .cmd(
            "A1",
            &format!("AUTHENTICATE PLAIN {}", plain("", EMAIL, FAKE_APP_PASSWORD)),
        )
        .await;
    assert!(last(&reply).starts_with("A1 OK"), "{reply:?}");
    assert!(
        fake.plain_attempts()
            .first()
            .is_some_and(|r| r.initial_response)
    );
    assert!(panics(|| fake.assert_plain_continuation_only()));
    fake.assert_secret_not_logged(FAKE_APP_PASSWORD);
    let logged = fake.commands_with_verb("AUTHENTICATE");
    assert_eq!(
        logged.first().map(|c| c.line.as_str()),
        Some("AUTHENTICATE PLAIN <elided>")
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn login_stays_refused_and_trips_its_oracle() {
    let fake = start(FakeConfig::default().app_passwords(true)).await;
    let (mut raw, _) = with_capability(&fake).await;
    let reply = raw
        .cmd("A1", &format!("LOGIN {EMAIL} {FAKE_APP_PASSWORD}"))
        .await;
    assert!(
        last(&reply).starts_with(&format!("A1 {ALERT}")),
        "{reply:?}"
    );
    assert!(panics(|| fake.assert_no_password_login()));
    fake.assert_secret_not_logged(FAKE_APP_PASSWORD);
    fake.shutdown().await;
}

#[tokio::test]
async fn the_secret_oracle_finds_a_secret_that_was_logged() {
    let fake = start(FakeConfig::default().app_passwords(true)).await;
    let (mut raw, _) = with_capability(&fake).await;
    // An unknown command keeps its text in the log: a client that leaked the secret in one would be caught.
    raw.send(&format!("A1 NOOP {FAKE_APP_PASSWORD}")).await;
    raw.until("A1").await;
    assert!(panics(|| fake.assert_secret_not_logged(FAKE_APP_PASSWORD)));
    assert!(panics(|| fake.assert_secret_not_logged("")));
    fake.shutdown().await;
}

#[tokio::test]
async fn the_secret_oracle_finds_the_base64_forms_too() {
    let fake = start(FakeConfig::default().app_passwords(true)).await;
    let (mut raw, _) = with_capability(&fake).await;
    authenticate(&mut raw, "A1", &plain("", EMAIL, FAKE_APP_PASSWORD)).await;
    fake.assert_secret_not_logged(FAKE_APP_PASSWORD);
    let (mut raw, _) = with_capability(&fake).await;
    raw.send(&format!("A2 NOOP {}", STANDARD.encode(FAKE_APP_PASSWORD)))
        .await;
    raw.until("A2").await;
    assert!(panics(|| fake.assert_secret_not_logged(FAKE_APP_PASSWORD)));
    fake.shutdown().await;
}

#[tokio::test]
async fn a_refused_attempt_does_not_authenticate_the_next_commands() {
    let fake = start(FakeConfig::default().app_passwords(true)).await;
    let (mut raw, _) = with_capability(&fake).await;
    authenticate(&mut raw, "A1", &plain("", EMAIL, "aaaaaaaaaaaaaaaa")).await;
    let reply = raw.cmd("A2", "EXAMINE INBOX").await;
    assert!(last(&reply).starts_with("A2 BAD"), "{reply:?}");
    fake.shutdown().await;
}

/// Stops the child even when an assertion fails.
struct Guard(std::process::Child);

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn the_binary_flag_accepts_the_fake_password_and_the_file_does_not_hold_it() {
    let dir = std::env::temp_dir().join(format!("fake gmail pw {}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let file = dir.join("conn.json");
    let child = Command::new(env!("CARGO_BIN_EXE_fake-gmail"))
        .arg("--out")
        .arg(&file)
        .args(["--app-passwords", "--account", "x@gmail.com"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawns");
    let mut guard = Guard(child);
    let deadline = Instant::now() + Duration::from_secs(20);
    while !file.exists() {
        assert!(Instant::now() < deadline, "no connection file");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let text = std::fs::read_to_string(&file).expect("reads");
    assert!(
        !text.contains(FAKE_APP_PASSWORD),
        "the file must not hold the password"
    );
    let info: ConnectionInfo = serde_json::from_str(&text).expect("parses");
    let (mut raw, _) = Raw::connect_info(&info).await;
    let caps = raw.cmd("C1", "CAPABILITY").await;
    assert!(
        caps.first().is_some_and(|l| l.contains(PRE_AUTH_PLAIN)),
        "{caps:?}"
    );
    let reply = authenticate(&mut raw, "A1", &plain("", "x@gmail.com", FAKE_APP_PASSWORD)).await;
    assert!(reply.starts_with("A1 OK"), "{reply}");
    let _ = guard.0.kill();
    let mut stderr = String::new();
    if let Some(mut pipe) = guard.0.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    assert!(!stderr.contains(FAKE_APP_PASSWORD), "{stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn without_the_flag_the_binary_does_not_announce_plain() {
    let dir = std::env::temp_dir().join(format!("fake gmail nopw {}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let file = dir.join("conn.json");
    let child = Command::new(env!("CARGO_BIN_EXE_fake-gmail"))
        .arg("--out")
        .arg(&file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawns");
    let _guard = Guard(child);
    let deadline = Instant::now() + Duration::from_secs(20);
    while !file.exists() {
        assert!(Instant::now() < deadline, "no connection file");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let info: ConnectionInfo =
        serde_json::from_str(&std::fs::read_to_string(&file).expect("reads")).expect("parses");
    let (mut raw, _) = Raw::connect_info(&info).await;
    let caps = raw.cmd("C1", "CAPABILITY").await;
    assert!(!caps.first().cloned().unwrap_or_default().contains("PLAIN"));
    let _ = std::fs::remove_dir_all(&dir);
}
