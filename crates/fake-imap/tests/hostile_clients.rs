//! Hostile clients and injected faults (spec 03 section 11.2, invariant I8): the server never panics, never
//! grows without bound, and keeps serving the next honest client.

mod common;

use std::time::{Duration, Instant};

use common::{Raw, STEP, last, tls_connect};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use whosmailing_fake_imap::{FakeConfig, FakeGmail, Fault, GreetingFault};

const EMAIL: &str = "a@gmail.com";

async fn start() -> FakeGmail {
    FakeGmail::start(FakeConfig::default())
        .await
        .expect("starts")
}

/// Proves the server still serves an honest client end to end.
async fn assert_still_serving(fake: &FakeGmail) {
    let mut raw = Raw::logged_in(fake, EMAIL).await;
    let reply = raw.cmd("OK1", "EXAMINE INBOX").await;
    assert!(last(&reply).starts_with("OK1 OK [READ-ONLY]"), "{reply:?}");
}

#[tokio::test]
async fn an_oversize_tag_is_refused_and_the_session_continues() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    raw.send(&format!("{} NOOP", "t".repeat(10_000))).await;
    assert!(raw.line().await.starts_with("* BAD"));
    raw.send(&format!("{} NOOP", "t".repeat(65))).await;
    assert!(raw.line().await.starts_with("* BAD"));
    let reply = raw.cmd("A1", "NOOP").await;
    assert!(last(&reply).starts_with("A1 OK"));
    fake.shutdown().await;
}

#[tokio::test]
async fn binary_garbage_gets_bad_lines_not_a_crash() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    raw.send_bytes(b"\xff\xfe\x00\x01garbage\r\n").await;
    assert!(raw.line().await.starts_with("* BAD"));
    raw.send_bytes(b"A1 \x00\x01\x02\r\n").await;
    assert!(raw.line().await.starts_with("A1 BAD"));
    raw.send_bytes(b"A2 LIST \"\" \"\xff\xfe\"\r\n").await;
    let reply = raw.until("A2").await;
    assert!(last(&reply).starts_with("A2 OK"), "{reply:?}");
    raw.send_bytes(b"\r\n").await;
    assert!(raw.line().await.starts_with("* BAD"));
    raw.send_bytes(b"A3 NOOP\r\n").await;
    assert!(raw.line().await.starts_with("A3 OK"));
    fake.shutdown().await;
}

#[tokio::test]
async fn a_giant_literal_announcement_ends_the_connection_without_reading_it() {
    for marker in [
        "{1073741824}",
        "{1073741824+}",
        "{99999999999999999999999999}",
        "{16385}",
    ] {
        let fake = start().await;
        let mut raw = Raw::logged_in(&fake, EMAIL).await;
        raw.send(&format!("A1 EXAMINE {marker}")).await;
        let first = raw.line().await;
        assert!(first.starts_with("A1 BAD [TOOBIG]"), "{marker}: {first}");
        assert!(raw.line().await.starts_with("* BYE"));
        assert!(raw.closes_within(STEP).await, "{marker}");
        assert_still_serving(&fake).await;
        fake.shutdown().await;
    }
}

#[tokio::test]
async fn literals_are_capped_in_number_and_a_nul_is_refused() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    // A literal holding NUL.
    raw.send("A1 EXAMINE {3+}").await;
    raw.send_bytes(b"a\0b\r\n").await;
    assert!(raw.line().await.starts_with("A1 BAD"));
    // Seventeen literals in one command: the 17th is refused and the connection ends.
    raw.send("A2 NOOP {1+}").await;
    raw.send_bytes(b"x").await;
    for _ in 0..20 {
        raw.send_bytes(b" {1+}\r\n").await;
        raw.send_bytes(b"x").await;
    }
    let mut saw_toobig = false;
    while let Some(line) = raw.try_line(Duration::from_secs(2)).await {
        saw_toobig |= line.contains("TOOBIG");
    }
    assert!(saw_toobig);
    assert_still_serving(&fake).await;
    fake.shutdown().await;
}

#[tokio::test]
async fn an_over_long_line_is_refused_and_the_next_command_works() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    raw.send(&format!("A1 NOOP {}", "x".repeat(200_000))).await;
    assert!(raw.line().await.starts_with("* BAD"));
    let reply = raw.cmd("A2", "NOOP").await;
    assert!(last(&reply).starts_with("A2 OK"));
    fake.shutdown().await;
}

#[tokio::test]
async fn a_line_that_never_ends_is_dropped_by_closing() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    let chunk = vec![b'x'; 64 * 1024];
    let mut closed = false;
    for _ in 0..64 {
        // 4 MiB at most, far over the 1 MiB discard budget.
        let sent = tokio::time::timeout(STEP, async { raw.send_bytes_lossy(&chunk).await })
            .await
            .unwrap_or(false);
        if !sent {
            closed = true;
            break;
        }
    }
    assert!(closed || raw.closes_within(STEP).await);
    assert_still_serving(&fake).await;
    fake.shutdown().await;
}

#[tokio::test]
async fn random_bytes_from_many_clients_never_hurt_the_server() {
    let fake = start().await;
    let info = fake.connection_info();
    let mut seed: u32 = 7;
    for _ in 0..60 {
        let mut stream = tls_connect(&info, info.imap_port).await;
        let mut junk = Vec::new();
        for _ in 0..300 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            junk.push((seed >> 24) as u8);
        }
        let _ = stream.write_all(&junk).await;
        let _ = stream.write_all(b"\r\nA1 LOGOUT\r\n").await;
        let mut sink = vec![0u8; 4096];
        let _ = tokio::time::timeout(Duration::from_millis(300), stream.read(&mut sink)).await;
    }
    assert_still_serving(&fake).await;
    fake.assert_no_password_login();
    fake.shutdown().await;
}

#[tokio::test]
async fn plaintext_and_junk_on_the_tls_ports_are_ignored() {
    let fake = start().await;
    let info = fake.connection_info();
    let https_port: u16 = info
        .oauth_base_url
        .rsplit(':')
        .next()
        .and_then(|p| p.parse().ok())
        .expect("port");
    for port in [info.imap_port, https_port] {
        let mut plain = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        plain
            .write_all(b"A1 CAPABILITY\r\nGET / HTTP/1.1\r\n\r\n")
            .await
            .expect("write");
        let mut sink = [0u8; 256];
        let got = tokio::time::timeout(STEP, plain.read(&mut sink))
            .await
            .expect("closed in time");
        // The server answers a TLS alert or closes; it never answers in plaintext IMAP or HTTP.
        if let Ok(n) = got {
            assert!(!sink[..n].starts_with(b"* OK") && !sink[..n].starts_with(b"HTTP/"));
        }
    }
    assert_still_serving(&fake).await;
    fake.shutdown().await;
}

#[tokio::test]
async fn the_connection_cap_closes_the_excess_and_recovers() {
    let fake = start().await;
    let info = fake.connection_info();
    let mut held = Vec::new();
    for _ in 0..300 {
        if let Ok(stream) = TcpStream::connect(("127.0.0.1", info.imap_port)).await {
            held.push(stream);
        }
    }
    let mut closed = 0;
    for stream in &mut held {
        let mut byte = [0u8; 1];
        // Over the cap the server drops the socket at once; under it the handshake just waits for us.
        if let Ok(Ok(0)) | Ok(Err(_)) =
            tokio::time::timeout(Duration::from_millis(10), stream.read(&mut byte)).await
        {
            closed += 1;
        }
    }
    assert!(closed >= 30, "closed {closed} of {}", held.len());
    drop(held);
    // The permits come back as the dead handshakes end.
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let attempt = tokio::time::timeout(Duration::from_secs(3), async {
            let mut raw = Raw::try_logged_in(&fake, EMAIL).await?;
            Some(raw.cmd("Z1", "NOOP").await)
        })
        .await;
        if matches!(attempt, Ok(Some(_))) {
            break;
        }
        assert!(Instant::now() < deadline, "the server did not recover");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    fake.shutdown().await;
}

#[tokio::test]
async fn hostile_http_clients_get_errors_and_the_endpoints_survive() {
    let fake = start().await;
    let info = fake.connection_info();
    let port: u16 = info
        .oauth_base_url
        .rsplit(':')
        .next()
        .and_then(|p| p.parse().ok())
        .expect("port");
    let attacks: Vec<Vec<u8>> = vec![
        b"\xff\xfe\x00garbage\r\n\r\n".to_vec(),
        b"GET\r\n\r\n".to_vec(),
        b"POST /token HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n".to_vec(),
        b"POST /token HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n".to_vec(),
        [
            b"GET / HTTP/1.1\r\nX: ".as_slice(),
            &vec![b'a'; 40_000],
            b"\r\n\r\n",
        ]
        .concat(),
        b"POST /token HTTP/1.1\r\nContent-Length: 50\r\n\r\nshort".to_vec(),
    ];
    for attack in attacks {
        let mut stream = tls_connect(&info, port).await;
        let _ = stream.write_all(&attack).await;
        // End our side, as a client that gave up would: a short body must not hold the server for its timeout.
        let _ = stream.shutdown().await;
        let mut out = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(15), stream.read_to_end(&mut out)).await;
        let reply = common::parse_reply(&out);
        assert!(reply.status == 0 || reply.status >= 400, "{reply:?}");
    }
    let reply = common::https(&info, "GET", "/nope", None).await;
    assert_eq!(reply.status, 404);
    assert_still_serving(&fake).await;
    fake.shutdown().await;
}

// ---- injected faults ----

#[tokio::test]
async fn delay_slows_the_greeting_and_every_answer() {
    let fake = start().await;
    fake.set_faults(vec![Fault::Delay(300)]);
    let started = Instant::now();
    let (mut raw, _) = Raw::connect(&fake).await;
    assert!(
        started.elapsed() >= Duration::from_millis(300),
        "greeting delayed"
    );
    let started = Instant::now();
    raw.cmd("A1", "NOOP").await;
    assert!(
        started.elapsed() >= Duration::from_millis(300),
        "answer delayed"
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn wrong_greetings() {
    let fake = start().await;
    for (fault, expected) in [
        (GreetingFault::Bye, "* BYE"),
        (GreetingFault::Preauth, "* PREAUTH"),
        (GreetingFault::Garbage, "HELLO"),
    ] {
        fake.set_faults(vec![Fault::Greeting(fault)]);
        let (_, greeting) = Raw::connect(&fake).await;
        assert!(greeting.starts_with(expected), "{fault:?}: {greeting}");
    }
    fake.shutdown().await;
}

#[tokio::test]
async fn drop_after_closes_on_the_next_command_without_answering() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await; // one command (AUTHENTICATE)
    fake.set_faults(vec![Fault::DropAfter(2)]);
    raw.cmd("A1", "NOOP").await; // command 2 of this connection
    raw.send("A2 NOOP").await; // command 3: dropped
    assert!(raw.closes_within(STEP).await);
    assert!(
        fake.commands().iter().any(|c| c.tag == "A2"),
        "the dropped command is still logged"
    );
    fake.set_faults(vec![Fault::DropAfter(0)]);
    let (mut raw, _) = Raw::connect(&fake).await;
    raw.send("B1 CAPABILITY").await;
    assert!(raw.closes_within(STEP).await);
    fake.shutdown().await;
}

#[tokio::test]
async fn bye_answers_the_next_command_once() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    fake.set_faults(vec![Fault::Bye]);
    raw.send("A1 NOOP").await;
    assert!(raw.line().await.starts_with("* BYE"));
    assert!(raw.closes_within(STEP).await);
    // Consumed: the next connection is fine.
    assert_still_serving(&fake).await;
    fake.shutdown().await;
}

#[tokio::test]
async fn truncate_cuts_the_answer_and_closes() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    fake.set_faults(vec![Fault::Truncate]);
    raw.send("A1 LIST \"\" \"*\"").await;
    let mut lines = Vec::new();
    while let Some(line) = raw.try_line(STEP).await {
        lines.push(line);
    }
    assert!(!lines.is_empty());
    assert!(
        lines.iter().all(|l| !l.starts_with("A1 ")),
        "the tagged answer never arrives"
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn oversize_line_and_literal_faults_reach_the_client() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    fake.set_faults(vec![Fault::OversizeLine]);
    raw.send("A1 NOOP").await;
    let line = raw.line().await;
    assert!(line.len() > 1024 * 1024, "{}", line.len());
    assert!(
        raw.until("A1")
            .await
            .last()
            .is_some_and(|l| l.starts_with("A1 OK"))
    );

    fake.set_faults(vec![Fault::OversizeLiteral]);
    raw.send("A2 NOOP").await;
    let announcement = raw.line().await;
    assert!(announcement.ends_with("{1073741824}"), "{announcement}");
    fake.shutdown().await;
}

#[tokio::test]
async fn an_endless_line_stops_when_the_client_leaves_and_shutdown_still_completes() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    fake.set_faults(vec![Fault::EndlessLine]);
    raw.send("A1 NOOP").await;
    let mut got = 0usize;
    let mut buf = vec![0u8; 64 * 1024];
    while got < 2 * 1024 * 1024 {
        let n = raw.read_some(&mut buf).await;
        assert!(n > 0);
        assert!(!buf[..n].contains(&b'\n'), "the line must not end");
        got += n;
    }
    drop(raw);
    let started = Instant::now();
    tokio::time::timeout(STEP, fake.shutdown())
        .await
        .expect("shutdown completes");
    assert!(started.elapsed() < STEP);
}

#[tokio::test]
async fn slow_loris_answers_one_byte_at_a_time() {
    let fake = start().await;
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    fake.set_faults(vec![Fault::SlowLoris]);
    raw.send("A1 NOOP").await;
    assert!(
        raw.try_line(Duration::from_millis(400)).await.is_none(),
        "the answer is not complete yet"
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn shutdown_aborts_open_connections_and_frees_the_ports() {
    let fake = start().await;
    let info = fake.connection_info();
    let mut idle = Raw::logged_in(&fake, EMAIL).await;
    let _half = tls_connect(&info, info.imap_port).await; // never speaks
    tokio::time::timeout(STEP, fake.shutdown())
        .await
        .expect("shutdown completes");
    assert!(idle.closes_within(STEP).await, "open connections end");
    assert!(
        tokio::time::timeout(
            Duration::from_secs(2),
            TcpStream::connect(("127.0.0.1", info.imap_port))
        )
        .await
        .map(|r| r.is_err())
        .unwrap_or(true),
        "the IMAP port no longer accepts"
    );
}

#[tokio::test]
async fn dropping_the_handle_also_stops_the_server() {
    let fake = start().await;
    let info = fake.connection_info();
    let mut raw = Raw::logged_in(&fake, EMAIL).await;
    drop(fake);
    assert!(raw.closes_within(STEP).await);
    let _ = info;
}
