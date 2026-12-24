//! Throttling, the connection gate and the reconnect policy (spec 04 sections 6.4 and 6.5), in real time with
//! millisecond bases (`ThrottlePolicy` and `ScanTimeouts::reconnect_base` are options of the scan).

use std::time::Duration;

use crate::common::*;
use whosmailing_engine::{AccountRef, ScanPhase, ScanStopReason};
use whosmailing_fake_imap::{Fault, FetchStatus};

#[tokio::test]
async fn one_throttle_backs_off_halves_the_connections_and_recovers() {
    let env = scan_env(3_000, 4_500, 3).await;
    env.fake.set_faults(vec![Fault::Throttled {
        after_fetches: 3,
        count: 1,
    }]);
    let mut o = opts();
    o.connections = 4;
    o.throttle.base = Duration::from_millis(400);
    o.throttle.cap = Duration::from_millis(400);
    let handle = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();

    // While the backoff runs the status says so, and the gate is halved.
    let mut seen_wait = false;
    let mut seen_half = false;
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while handle.status().phase == ScanPhase::Scanning && std::time::Instant::now() < deadline {
        let st = handle.status();
        seen_wait |= st.throttled_for_secs.is_some();
        seen_half |= st.connections_target == 2;
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let report = handle.wait().await.unwrap();
    assert!(seen_wait, "the backoff was visible in the status");
    assert!(seen_half, "the connection target was halved");
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(
        report.status.chunks_failed, 0,
        "a throttle is not a failed attempt"
    );
    assert_eq!(report.status.messages_done, 3_000);
    // 60 chunks: 10 completions give a connection back, so the gate is whole again at the end.
    assert_eq!(report.status.connections_target, 4);
    let throttled = env
        .fake
        .fetch_log()
        .iter()
        .filter(|f| f.status == FetchStatus::Throttled)
        .count();
    assert_eq!(throttled, 1);
    assert_rows_match(&env, &reload(&env), &env.fake.existing_uids(FAKE_ALL_MAIL));
    env.finish().await;
}

#[tokio::test]
async fn eight_throttles_in_a_row_stop_the_scan_with_its_progress_saved() {
    let env = scan_env(3_000, 4_500, 4).await;
    env.fake.set_faults(vec![Fault::Throttled {
        after_fetches: 5,
        count: 10_000,
    }]);
    let report = scan(&env, opts())
        .await
        .expect("a throttle stop is not an error");
    let st = &report.status;
    assert_eq!(st.phase, ScanPhase::Stopped);
    assert_eq!(st.stop_reason, Some(ScanStopReason::Throttled));
    assert_eq!(st.chunks_failed, 0);
    assert!(
        st.messages_done > 0 && st.messages_done < 3_000,
        "{}",
        st.messages_done
    );
    assert!(!report.summary.complete);
    assert_eq!(
        u64::from(reload(&env).len()),
        st.messages_done,
        "what was committed is saved"
    );

    // The next run, with the fault gone, resumes and completes.
    env.fake.set_faults(Vec::new());
    let report = scan(&env, opts()).await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert!(report.status.resumed);
    assert_eq!(report.status.messages_done, 3_000);
    assert_rows_match(&env, &reload(&env), &env.fake.existing_uids(FAKE_ALL_MAIL));
    env.finish().await;
}

#[tokio::test]
async fn too_many_connections_lowers_the_target_for_the_run() {
    let env = scan_env(2_000, 3_000, 5).await;
    env.fake.set_faults(vec![Fault::ByeTooMany { over: 2 }]);
    let mut o = opts();
    o.connections = 4;
    let report = scan(&env, o)
        .await
        .expect("the scan finishes on fewer connections");
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(report.status.messages_done, 2_000);
    assert!(env.fake.max_concurrent_connections() <= 2);
    assert!(
        report.status.connections_target <= 3,
        "{}",
        report.status.connections_target
    );
    env.finish().await;
}

#[tokio::test]
async fn workers_that_cannot_keep_a_connection_retire_and_the_scan_fails_with_the_last_error() {
    let env = scan_env(1_000, 1_500, 6).await;
    // How many commands a worker connection sends before its first UID FETCH: learnt from a first, clean scan.
    scan(&env, opts()).await.unwrap();
    let commands = env.fake.commands();
    let worker = commands
        .iter()
        .find(|c| c.verb == "UID FETCH")
        .map(|c| c.conn)
        .expect("a worker fetched");
    let before_fetch = commands
        .iter()
        .filter(|c| c.conn == worker)
        .take_while(|c| c.verb != "UID FETCH")
        .count();
    // Close every connection on the command that would be its first UID FETCH (the control connection has
    // fewer commands before its LOGOUT and is not hit).
    env.fake
        .set_faults(vec![Fault::DropAfter(u32::try_from(before_fetch).unwrap())]);
    let mut o = opts();
    o.restart = true;
    let started = std::time::Instant::now();
    let error = scan(&env, o)
        .await
        .expect_err("every connection dies on its first FETCH");
    assert!(started.elapsed() < Duration::from_secs(30));
    assert_eq!(error.code(), "networkUnavailable", "{error:?}");
    let status = env.engine.scan_status();
    assert_eq!(status.phase, ScanPhase::Failed);
    assert_eq!(
        status.error.map(|e| e.code),
        Some("networkUnavailable".to_owned())
    );
    // Nothing partial was stored.
    assert_eq!(reload(&env).len(), 0);
    env.fake.set_faults(Vec::new());
    env.finish().await;
}
