//! QA step 9, fake-imap: the fake must count and refuse exactly, or every engine test that relies on its numbers
//! proves nothing (spec 09 D9, I66, I73). Written from the spec's description of the faults and oracles.
//!
//! - `AppPasswordRevokedAfter(n)` and `PlainRefuseNext(n)` are exact even with many connections racing;
//! - `auth_attempts()` counts every `AUTHENTICATE PLAIN` of every connection, refused or not;
//! - the secret never reaches the log, whatever garbage the client sends in the response line.

mod common;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use common::Raw;
use whosmailing_fake_imap::{FAKE_APP_PASSWORD, FakeConfig, FakeGmail, Fault};

const EMAIL: &str = "a@gmail.com";

fn plain(user: &str, password: &str) -> String {
    STANDARD.encode(format!("\0{user}\0{password}"))
}

/// One connection: capability, `AUTHENTICATE PLAIN`, the tagged answer.
async fn attempt(fake: &FakeGmail, password: &str) -> bool {
    let (mut raw, _) = Raw::connect(fake).await;
    raw.cmd("C1", "CAPABILITY").await;
    raw.send("A1 AUTHENTICATE PLAIN").await;
    let plus = raw.line().await;
    assert!(plus.starts_with('+'), "{plus}");
    raw.send(&plain(EMAIL, password)).await;
    raw.line().await.starts_with("A1 OK")
}

async fn racing(fake: &FakeGmail, n: usize, password: &str) -> usize {
    let mut tasks = Vec::new();
    for _ in 0..n {
        let info = fake.connection_info();
        let password = password.to_owned();
        tasks.push(tokio::spawn(async move {
            let (mut raw, _) = Raw::connect_info(&info).await;
            raw.cmd("C1", "CAPABILITY").await;
            raw.send("A1 AUTHENTICATE PLAIN").await;
            let _ = raw.line().await;
            raw.send(&plain(EMAIL, &password)).await;
            raw.line().await.starts_with("A1 OK")
        }));
    }
    let mut ok = 0;
    for t in tasks {
        if t.await.expect("task") {
            ok += 1;
        }
    }
    ok
}

#[tokio::test]
async fn revoked_after_n_lets_exactly_n_of_forty_racing_connections_in() {
    for n in [0usize, 1, 7, 39, 40, 41] {
        let fake = FakeGmail::start(FakeConfig::default().app_passwords(true))
            .await
            .expect("fake");
        fake.set_faults(vec![Fault::AppPasswordRevokedAfter(n as u32)]);
        let ok = racing(&fake, 40, FAKE_APP_PASSWORD).await;
        assert_eq!(ok, n.min(40), "revoked after {n}");
        assert_eq!(
            fake.auth_attempts(),
            40,
            "every attempt is counted, refused or not"
        );
        fake.assert_secret_not_logged(FAKE_APP_PASSWORD);
        fake.shutdown().await;
    }
}

#[tokio::test]
async fn refuse_next_k_refuses_exactly_k_of_thirty_racing_connections() {
    for k in [0u32, 1, 5, 30, 31] {
        let fake = FakeGmail::start(FakeConfig::default().app_passwords(true))
            .await
            .expect("fake");
        fake.set_faults(vec![Fault::PlainRefuseNext(k)]);
        let ok = racing(&fake, 30, FAKE_APP_PASSWORD).await;
        assert_eq!(ok, 30usize.saturating_sub(k as usize), "refuse next {k}");
        assert_eq!(fake.auth_attempts(), 30);
        fake.shutdown().await;
    }
}

#[tokio::test]
async fn a_wrong_password_is_counted_and_a_right_one_after_it_still_works() {
    let fake = FakeGmail::start(FakeConfig::default().app_passwords(true))
        .await
        .expect("fake");
    for _ in 0..3 {
        assert!(!attempt(&fake, "aaaaaaaaaaaaaaaa").await);
    }
    assert!(attempt(&fake, FAKE_APP_PASSWORD).await);
    assert_eq!(fake.auth_attempts(), 4);
    fake.assert_no_password_login();
    fake.shutdown().await;
}

#[tokio::test]
async fn garbage_in_the_response_line_never_puts_the_secret_in_the_log_and_never_panics_the_fake() {
    let fake = FakeGmail::start(FakeConfig::default().app_passwords(true))
        .await
        .expect("fake");
    let garbage: Vec<String> = vec![
        String::new(),
        "*".into(),
        "=".into(),
        "====".into(),
        STANDARD.encode(FAKE_APP_PASSWORD),
        STANDARD.encode(format!("\0\0{FAKE_APP_PASSWORD}")),
        STANDARD.encode(format!("{FAKE_APP_PASSWORD}\0{EMAIL}\0{FAKE_APP_PASSWORD}")),
        STANDARD.encode(format!(
            "\0{EMAIL}\0{FAKE_APP_PASSWORD}\0{FAKE_APP_PASSWORD}"
        )),
        "A".repeat(5_000),
        "\u{1f600}".repeat(50),
    ];
    for response in &garbage {
        let (mut raw, _) = Raw::connect(&fake).await;
        raw.cmd("C1", "CAPABILITY").await;
        raw.send("A1 AUTHENTICATE PLAIN").await;
        let _ = raw.line().await;
        raw.send(response).await;
        let _ = raw.try_line(std::time::Duration::from_secs(2)).await;
    }
    fake.assert_secret_not_logged(FAKE_APP_PASSWORD);
    fake.assert_no_password_login();
    // The fake still serves a normal client.
    assert!(attempt(&fake, FAKE_APP_PASSWORD).await);
    fake.shutdown().await;
}
