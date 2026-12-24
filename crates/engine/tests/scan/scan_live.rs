//! The live model during a scan (spec 04 sections 6.7, 8.3 and 13, P8 to P10): queries over the shared
//! `Arc<RwLock<Model>>` return consistent totals while the writer appends.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use crate::common::*;
use whosmailing_engine::{AccountRef, ScanPhase};
use whosmailing_model::{Model, Query};

/// One answer of the query loop.
struct Sample {
    /// Rows committed (status) before the query.
    before: u64,
    /// Rows the query counted.
    counted: u64,
    /// Rows committed after the query.
    after: u64,
    latency: Duration,
}

/// Queries the live model every `period` until `stop`, the way the shell does (read lock around each call).
fn query_loop(
    model: Arc<RwLock<Model>>,
    engine_status: impl Fn() -> u64 + Send + 'static,
    stop: Arc<AtomicBool>,
    period: Duration,
) -> std::thread::JoinHandle<Vec<Sample>> {
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let q = Query {
            limit: 20,
            ..Query::default()
        };
        while !stop.load(Ordering::Relaxed) {
            let before = engine_status();
            let started = Instant::now();
            let level = model.read().unwrap().query_level(&q).expect("query");
            let latency = started.elapsed();
            let after = engine_status();
            out.push(Sample {
                before,
                counted: u64::from(level.totals.count),
                after,
                latency,
            });
            std::thread::sleep(period);
        }
        out
    })
}

fn p95(samples: &[Sample]) -> Duration {
    let mut l: Vec<Duration> = samples.iter().map(|s| s.latency).collect();
    l.sort();
    l.get((l.len() * 95 / 100).min(l.len().saturating_sub(1)))
        .copied()
        .unwrap_or_default()
}

#[tokio::test]
async fn a_query_loop_sees_consistent_monotone_totals_while_the_scan_runs() {
    let env = scan_env(20_000, 30_000, 31).await;
    let mut o = opts();
    o.connections = 6;
    o.chunk_messages = 100;
    let handle = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let engine = Arc::new(env.engine);
    let reader = {
        let engine = Arc::clone(&engine);
        query_loop(
            handle.model(),
            move || engine.scan_status().messages_done,
            Arc::clone(&stop),
            Duration::from_millis(5),
        )
    };
    let report = handle.wait().await.unwrap();
    stop.store(true, Ordering::Relaxed);
    let samples = reader.join().unwrap();

    assert_eq!(report.status.phase, ScanPhase::Done);
    assert!(samples.len() > 5, "{} samples", samples.len());
    let mut last = 0;
    for s in &samples {
        assert!(
            s.counted >= s.before,
            "never below what was committed: {} < {}",
            s.counted,
            s.before
        );
        // The model is ahead of the progress by at most the chunk being persisted (one chunk of at most ~150).
        assert!(
            s.counted <= s.after + 200,
            "{} > {} + one chunk",
            s.counted,
            s.after
        );
        assert!(s.counted >= last, "monotone");
        last = s.counted;
    }
    assert_eq!(report.status.messages_done, 20_000);
    // The model the handle holds is the final one.
    env.fake.assert_read_only();
    env.fake.assert_no_password_login();
}

/// P8 to P10 at 100,000 messages. Run in release:
/// `cargo test --release -p whosmailing-engine --test scan scan_live::p8 -- --ignored --nocapture`.
#[tokio::test]
#[ignore = "timing figures for docs/specs/04-scan.md P8 to P10"]
async fn p8_p9_p10_live_query_latency_and_slowdown() {
    const MESSAGES: u32 = 100_000;
    let mut o = opts();
    o.connections = 6;
    o.chunk_messages = 5_000;

    // Without the query loop.
    let quiet = scan_env(MESSAGES, MESSAGES * 3 / 2, 41).await;
    let started = Instant::now();
    let report = scan(&quiet, o.clone()).await.unwrap();
    let quiet_time = started.elapsed();
    assert_eq!(report.status.messages_done, u64::from(MESSAGES));
    quiet.finish().await;

    // With a 2 Hz query loop.
    let env = scan_env(MESSAGES, MESSAGES * 3 / 2, 41).await;
    let started = Instant::now();
    let handle = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
    let first_commit = {
        let t = Instant::now();
        while handle.status().messages_done == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        t.elapsed()
    };
    let t3 = {
        let t = Instant::now();
        let q = Query::default();
        let _ = handle.model().read().unwrap().query_level(&q).unwrap();
        t.elapsed()
    };
    let stop = Arc::new(AtomicBool::new(false));
    let engine = Arc::new(env.engine);
    let reader = {
        let engine = Arc::clone(&engine);
        query_loop(
            handle.model(),
            move || engine.scan_status().messages_done,
            Arc::clone(&stop),
            Duration::from_millis(500),
        )
    };
    handle.wait().await.unwrap();
    let busy_time = started.elapsed();
    stop.store(true, Ordering::Relaxed);
    let samples = reader.join().unwrap();
    println!(
        "P8: first chunk committed {first_commit:?} after the start sequence; first query {t3:?}"
    );
    println!("P9: {} queries, p95 {:?}", samples.len(), p95(&samples));
    println!(
        "P10: scan {quiet_time:?} without the loop, {busy_time:?} with it ({:+.1} %)",
        (busy_time.as_secs_f64() / quiet_time.as_secs_f64() - 1.0) * 100.0
    );
}
