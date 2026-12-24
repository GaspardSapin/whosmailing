//! The `fake-gmail` binary: starts, writes its connection file (a path with a space), serves, and stops.

mod common;

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use whosmailing_fake_imap::ConnectionInfo;

/// Stops the child even when an assertion fails.
struct Guard(std::process::Child);

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn the_binary_writes_a_usable_connection_file() {
    let dir = std::env::temp_dir().join(format!("fake gmail bin {}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let file = dir.join("conn.json");
    let child = Command::new(env!("CARGO_BIN_EXE_fake-gmail"))
        .arg("--out")
        .arg(&file)
        .args(["--locale", "fr", "--account", "x@gmail.com", "--seed", "3"])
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
    let info: ConnectionInfo = serde_json::from_str(&text).expect("parses");
    assert_eq!(info.accounts, vec!["x@gmail.com".to_owned()]);
    assert!(!text.contains("PRIVATE KEY"));

    // It really serves: the French profile answers over TLS with the CA from the file.
    let tcp = tokio::net::TcpStream::connect(("127.0.0.1", info.imap_port))
        .await
        .expect("connect");
    let name = rustls::pki_types::ServerName::try_from("127.0.0.1".to_owned()).expect("name");
    let tls = tokio_rustls::TlsConnector::from(common::client_config(&info))
        .connect(name, tcp)
        .await
        .expect("handshake");
    let mut reader = tokio::io::BufReader::new(tls);
    let mut greeting = String::new();
    tokio::io::AsyncBufReadExt::read_line(&mut reader, &mut greeting)
        .await
        .expect("greeting");
    assert!(greeting.starts_with("* OK Gimap ready"));

    let _ = guard.0.kill();
    let mut stderr = String::new();
    if let Some(mut pipe) = guard.0.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    assert!(stderr.contains("fake-gmail: IMAP 127.0.0.1:"), "{stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_binary_rejects_unknown_arguments_with_usage_exit_code() {
    let output = Command::new(env!("CARGO_BIN_EXE_fake-gmail"))
        .arg("--nonsense")
        .output()
        .expect("runs");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("usage:"));
}

#[test]
fn help_prints_usage_and_succeeds() {
    let output = Command::new(env!("CARGO_BIN_EXE_fake-gmail"))
        .arg("--help")
        .output()
        .expect("runs");
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("usage:"));
}

/// Spawns the binary with these arguments and waits for its connection file.
async fn spawn_with(args: &[&str]) -> (Guard, ConnectionInfo, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "fake gmail scan bin {} {}",
        std::process::id(),
        args.len()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let file = dir.join("conn.json");
    let child = Command::new(env!("CARGO_BIN_EXE_fake-gmail"))
        .arg("--out")
        .arg(&file)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawns");
    let guard = Guard(child);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !file.exists() {
        assert!(Instant::now() < deadline, "no connection file");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let text = std::fs::read_to_string(&file).expect("reads");
    (guard, serde_json::from_str(&text).expect("parses"), dir)
}

/// A connection that signed in the way the client does: consent, token exchange, XOAUTH2.
async fn sign_in(info: &ConnectionInfo) -> common::Raw {
    let (code, _) = common::consent(info, "state-1", common::ME).await;
    let token = common::exchange(info, &code).await.json()["access_token"]
        .as_str()
        .expect("an access token")
        .to_owned();
    let (mut raw, greeting) = common::Raw::connect_info(info).await;
    assert!(greeting.starts_with("* OK"), "{greeting}");
    let reply = raw
        .cmd(
            "L1",
            &format!(
                "AUTHENTICATE XOAUTH2 {}",
                common::xoauth2(common::ME, &token)
            ),
        )
        .await;
    assert!(common::last(&reply).starts_with("L1 OK"), "{reply:?}");
    raw
}

#[tokio::test]
async fn the_scan_flags_serve_a_generated_mailbox_and_limit_connections() {
    let (mut guard, info, dir) = spawn_with(&[
        "--messages",
        "3000",
        "--uid-next",
        "4001",
        "--seed",
        "3",
        "--fast",
        "--sent-percent",
        "25",
        "--max-connections",
        "2",
    ])
    .await;
    let mut raw = sign_in(&info).await;
    let reply = raw
        .cmd("E1", &format!("EXAMINE \"{}\"", common::ALL_MAIL))
        .await;
    assert!(reply.contains(&"* 3000 EXISTS".to_owned()), "{reply:?}");
    assert!(
        reply.iter().any(|l| l.contains("[UIDNEXT 4001]")),
        "{reply:?}"
    );
    let (responses, tagged) = common::uid_fetch(&mut raw, "F1", "1:*").await;
    assert_eq!(responses.len(), 3000);
    assert_eq!(tagged, "F1 OK Success");
    assert!(
        responses
            .windows(2)
            .all(|w| w[0].uid < w[1].uid && w[0].seq + 1 == w[1].seq)
    );
    let sent = responses
        .iter()
        .filter(|r| r.head.contains("\\Sent"))
        .count();
    assert!((600..=900).contains(&sent), "25 % sent: {sent}");

    // `--max-connections 2`: the second connection is fine, the third is told to go away.
    let (_second, greeting) = common::Raw::connect_info(&info).await;
    assert!(greeting.starts_with("* OK"), "{greeting}");
    let (_third, greeting) = common::Raw::connect_info(&info).await;
    assert_eq!(greeting, "* BYE Too many simultaneous connections.");

    let _ = guard.0.kill();
    let mut stderr = String::new();
    if let Some(mut pipe) = guard.0.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    assert!(
        stderr.contains("scan layout of 3000 messages, UIDNEXT 4001"),
        "{stderr}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn inconsistent_scan_flags_are_a_usage_error() {
    let output = Command::new(env!("CARGO_BIN_EXE_fake-gmail"))
        .args(["--messages", "10", "--uid-next", "10"])
        .output()
        .expect("runs");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--uid-next"));
}

/// Examines All Mail, fetches `lo:hi` and returns the `EXAMINE` lines and the response lines by UID.
async fn examine_and_headers(
    info: &ConnectionInfo,
    hi: u32,
) -> (Vec<String>, std::collections::BTreeMap<u32, String>) {
    let mut raw = sign_in(info).await;
    raw.cmd("E0", "ENABLE CONDSTORE").await;
    let reply = raw
        .cmd("E1", &format!("EXAMINE \"{}\"", common::ALL_MAIL))
        .await;
    let (responses, _) = common::uid_fetch(&mut raw, "F1", &format!("1:{hi}")).await;
    (
        reply,
        responses.into_iter().map(|r| (r.uid, r.head)).collect(),
    )
}

#[tokio::test]
async fn the_mutate_flag_applies_a_plan_at_start_and_leaves_every_untouched_message_identical() {
    let base = ["--messages", "2000", "--uid-next", "3001", "--seed", "5"];
    let (mut plain, plain_info, plain_dir) = spawn_with(&base).await;
    let mutated_args: Vec<&str> = base
        .iter()
        .copied()
        .chain([
            "--mutate",
            "seed=3,flag_bp=100,delete_bp=100,append=10",
            "--expunge-bumps-modseq",
        ])
        .collect();
    let (mut mutated, mutated_info, mutated_dir) = spawn_with(&mutated_args).await;

    let (plain_examine, plain_heads) = examine_and_headers(&plain_info, 3000).await;
    let (mutated_examine, mutated_heads) = examine_and_headers(&mutated_info, 3000).await;
    assert!(plain_examine.contains(&"* 2000 EXISTS".to_owned()));
    assert!(
        plain_examine
            .iter()
            .any(|l| l.contains("[HIGHESTMODSEQ 20001]"))
    );
    // 1 % of 2,000 flagged (20), 1 % deleted (20), 10 appended; the delete moves the modseq here.
    assert!(
        mutated_examine.contains(&"* 1990 EXISTS".to_owned()),
        "{mutated_examine:?}"
    );
    assert!(
        mutated_examine
            .iter()
            .any(|l| l.contains("[HIGHESTMODSEQ 20051]")),
        "{mutated_examine:?}"
    );
    let missing: Vec<u32> = plain_heads
        .keys()
        .filter(|u| !mutated_heads.contains_key(u))
        .copied()
        .collect();
    assert_eq!(missing.len(), 20);
    let changed = mutated_heads
        .iter()
        .filter(|(uid, head)| plain_heads.get(uid).is_some_and(|p| p != *head))
        .count();
    // 20 flag changes show as a different FLAGS or sequence numbers moved after a delete: the untouched
    // messages are the same message, so compare what a delete cannot move: the same UID and size.
    assert!(changed > 0);
    let same_message = |uid: &u32| {
        let size = |h: &String| {
            h.split_once("RFC822.SIZE ")
                .map(|(_, r)| r.split(' ').next().map(str::to_owned))
        };
        plain_heads.get(uid).map(size) == mutated_heads.get(uid).map(size)
    };
    assert!(
        mutated_heads
            .keys()
            .filter(|u| plain_heads.contains_key(u))
            .all(same_message),
        "a message present in both is the same message"
    );

    for guard in [&mut plain, &mut mutated] {
        let _ = guard.0.kill();
    }
    let mut stderr = String::new();
    if let Some(mut pipe) = mutated.0.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    assert!(
        stderr.contains("mutation plan applied: 20 flagged, 0 relabeled, 20 deleted, 10 appended"),
        "{stderr}"
    );
    let _ = std::fs::remove_dir_all(&plain_dir);
    let _ = std::fs::remove_dir_all(&mutated_dir);
}

#[test]
fn bad_mutation_flags_are_a_usage_error() {
    for args in [
        &["--messages", "10", "--mutate", "colour=red"][..],
        &["--messages", "10", "--mutate", "flag_bp=9000,label_bp=2000"][..],
        &["--mutate", "seed=1"][..],
        &["--expunge-bumps-modseq"][..],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_fake-gmail"))
            .args(args)
            .output()
            .expect("runs");
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("--mutate")
                || String::from_utf8_lossy(&output.stderr).contains("--expunge")
        );
    }
}
