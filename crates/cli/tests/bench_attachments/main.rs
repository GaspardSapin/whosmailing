//! `make bench-attachments`: the end-to-end benchmark of the attachments pass, spec `docs/specs/06-attachments.md`
//! section 14 (B5 to B13), on 1,000,000 fake messages. Ignored by default; run it in release with nothing else
//! building:
//!
//! ```sh
//! CARGO_TARGET_DIR=target/bench-attachments cargo test --release -p whosmailing-cli --features fake-endpoints \
//!     --test bench_attachments -- --ignored --nocapture
//! ```
//!
//! The fake Gmail of the 1M measures runs in a **separate process** (this test binary started again in child
//! mode, see [`fake_gmail_child`]) in `GenMode::Fast` with `--attach-percent 20` and `ByeTooMany { over: 15 }`,
//! so neither its memory nor its CPU is counted. A real `whosmailing scan` of every message fills a template
//! database first; every pass then runs on a fresh copy of it in a **second process**, so the model is loaded
//! from the database (the worst case of D14).
//!
//! What is measured:
//! - **B6, B8, B10** `whosmailing attachments --connections 6 --json`, `RUNS` runs: the median `durationMs` (gate
//!   60 s, target 30 s), the largest `peakRssBytes` (gate under 150 MB), `bytesDownloaded / rowsDone` (350 to 550 B).
//! - the rerun of a complete pass (up to date, nothing fetched), a hard kill of a pass at about half its time and
//!   the finishing rerun (exactly the unscanned rows are fetched), and `--rescan` end to end.
//! - **B12** the reset of `--rescan` alone: `Store::reset_attachments` then `Model::reset_attachments` on a copy of
//!   a passed 1M database (model load excluded).
//! - **B5** apply and persist 1,000-row windows (`Model::try_set_attachments` + `Store::persist_updates`) on a
//!   loaded 1M model, 20 % of the rows with a summary.
//! - **B7, B9, B11** an in-process engine (same fake process): `RUNS` pairs of passes without and with a 2 Hz
//!   `query_level` loop on the live model, plus one pass with a stress loop (every 10 ms); a pass cancelled at half
//!   and resumed by a new engine (time before the first committed window, windows fetched twice); an up-to-date
//!   pass on the engine that just finished (model reused) and on a fresh engine (model loaded).
//! - **B13** an in-process fake (10,000 messages, no hostile structure, 1,000-row windows): one `OversizeResponse`
//!   UID, then 8 spread ones; the fake's log counts the requests of each window and the bytes against a clean pass.
//!
//! B1 and B2 are `cargo bench -p whosmailing-imap --bench fetch`; B3 and B4 are crate-private functions with no
//! bench yet: they are listed under `notMeasuredHere`.
//!
//! The result is written to `docs/bench/<date>-attachments-<os>-<arch>.json`. A missed gate (B6 over 60 s, B8 at or
//! over 150 MB, B5 under 60k rows/s, B9 p95 over 400 ms, B13 over 21 requests or 16 MiB for one UID, over
//! `1 + 2 k ceil(log2 W)` requests in a window holding `k`, or a wrong count) or a pass whose counters are wrong
//! fails the test after the file is written (cargo exits 101, like `bench-scan` and `bench-sync`).
//!
//! Knobs (environment): `WHOSMAILING_BENCH_ATTACH_MESSAGES` (default 1,000,000), `WHOSMAILING_BENCH_ATTACH_RUNS`
//! (default 3), `WHOSMAILING_BENCH_ATTACH_NO_RECORD=1` (do not write `docs/bench/`).
//!
//! Built only with the cargo feature `fake-endpoints` (the file is empty without it).

#![cfg(feature = "fake-endpoints")]

#[path = "../support/mod.rs"]
mod support;

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use whosmailing_engine::{
    AccountRef, Engine, EngineConfig, FakeConnection, RunMode, ScanOptions, ScanPhase, ScanStatus,
};
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, FetchKind, FetchRecord, Locale, MessageLayout, MessageMix, Profile,
    StructureMix,
};
use whosmailing_model::{AttachKind, AttachSummary, Model, Query, ReadFilter};

/// The environment variable that turns this test binary into the fake Gmail process; its value is the path of
/// the connection file to write.
const CHILD_ENV: &str = "WHOSMAILING_BENCH_ATTACH_FAKE_OUT";
/// The message count, for the parent and the child.
const MESSAGES_ENV: &str = "WHOSMAILING_BENCH_ATTACH_MESSAGES";
/// The one account of the fake.
const EMAIL: &str = "a@gmail.com";
/// The fake's name of All Mail.
const ALL_MAIL: &str = "[Gmail]/All Mail";
const DEFAULT_MESSAGES: u32 = 1_000_000;
const DEFAULT_RUNS: usize = 3;
/// Connections of the pass (spec 06 B6: the default, 6).
const CONNECTIONS: u8 = 6;
/// Connections of the template scan.
const SCAN_CONNECTIONS: &str = "8";
/// Seed of the fake's layout.
const LAYOUT_SEED: u64 = 4_242;
/// Share of the messages drawn from the attachment recipes.
const ATTACH_PERCENT: u8 = 20;
/// Connections above which the fake answers `BYE Too many` (Gmail's limit).
const FAKE_MAX_CONNECTIONS: u32 = 15;
/// Worker threads of the in-process engine runtime.
const ENGINE_THREADS: usize = 8;
/// Period of the query loop (2 Hz) and of the stress loop.
const QUERY_PERIOD: Duration = Duration::from_millis(500);
const STRESS_PERIOD: Duration = Duration::from_millis(10);
/// Longest a single in-process pass may take.
const PASS_TIMEOUT: Duration = Duration::from_secs(600);

/// B6: target 30 s, gate 60 s.
const B6_TARGET_MS: u64 = 30_000;
const B6_GATE_MS: u64 = 60_000;
/// B8: under 150 MB (decimal), gate and target.
const B8_GATE_BYTES: u64 = 150_000_000;
/// B5: target 100k rows/s, gate 60k.
const B5_TARGET_ROWS_PER_SEC: f64 = 100_000.0;
const B5_GATE_ROWS_PER_SEC: f64 = 60_000.0;
/// Rows applied by the B5 measure (200 windows of 1,000).
const B5_ROWS: u32 = 200_000;
/// B7: before the first window of a resumed pass.
const B7_TARGET_MS: f64 = 1_500.0;
/// B9: p95 target 200 ms, gate 400 ms; slowdown target 10 %.
const B9_TARGET_MS: f64 = 200.0;
const B9_GATE_MS: f64 = 400.0;
const B9_SLOWDOWN_PCT: f64 = 10.0;
/// B10: bytes per message of the fake's default mix.
const B10_MIN: f64 = 350.0;
const B10_MAX: f64 = 550.0;
/// B11: local work of an up-to-date decision on a reused model.
const B11_TARGET_MS: f64 = 100.0;
/// B12: the `--rescan` reset of 1M rows.
const B12_TARGET_MS: f64 = 6_000.0;
/// B13: messages of the in-process fake, rows per window, spread UIDs, and the limits for one UID.
const B13_MESSAGES: u32 = 10_000;
const B13_WINDOW: &str = "1000";
const B13_SPREAD: usize = 8;
const B13_MAX_REQUESTS: usize = 21;
const B13_MAX_EXTRA_BYTES: u64 = 16 * 1024 * 1024;

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn messages_knob() -> u32 {
    u32::try_from(env_u64(MESSAGES_ENV, u64::from(DEFAULT_MESSAGES))).expect("message count")
}

/// The structure mix of every fake of this file: the default shares, `--attach-percent 20`, no hostile structure
/// (`GenMode::Fast` ignores it anyway; B13 must count only its own oversized rows).
fn mix() -> MessageMix {
    MessageMix {
        structure: StructureMix {
            attach_percent: ATTACH_PERCENT,
            hostile_percent: 0,
            ..StructureMix::default()
        },
        ..MessageMix::default()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The fake Gmail process
// ---------------------------------------------------------------------------------------------------------------

/// Child mode: when [`CHILD_ENV`] is set, serves a fake Gmail of [`MESSAGES_ENV`] messages until stdin closes.
/// Without it, does nothing (so that `--ignored` runs of the bench cost nothing here).
#[test]
#[ignore = "child process of the attachments benchmark"]
fn fake_gmail_child() {
    use whosmailing_fake_imap::{FakeGmail, Fault, GenMode};
    let Some(out) = std::env::var_os(CHILD_ENV) else {
        return;
    };
    let messages = messages_knob();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async move {
        let built = Instant::now();
        let layout = MessageLayout::new(messages, messages + messages / 2 + 1)
            .seed(LAYOUT_SEED)
            .mix(mix())
            .gen_mode(GenMode::Fast)
            .build();
        eprintln!(
            "fake-gmail child: {messages} messages built in {} ms",
            built.elapsed().as_millis()
        );
        let account = FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
            .with_scan_mailbox(Arc::new(layout));
        let fake = FakeGmail::start(FakeConfig::default().locale(Locale::En).account(account))
            .await
            .expect("start the fake Gmail");
        fake.set_faults(vec![Fault::ByeTooMany {
            over: FAKE_MAX_CONNECTIONS,
        }]);
        fake.write_connection_file(Path::new(&out))
            .expect("connection file");
        // Serve until the parent closes stdin (or dies).
        tokio::task::spawn_blocking(|| {
            let mut sink = Vec::new();
            let _ = std::io::stdin().read_to_end(&mut sink);
        })
        .await
        .expect("stdin watcher");
        fake.shutdown().await;
    });
}

/// The fake Gmail child; stopped on drop.
struct FakeProcess {
    child: Child,
}

impl FakeProcess {
    fn start(conn: &Path, messages: u32) -> FakeProcess {
        let _ = std::fs::remove_file(conn);
        let exe = std::env::current_exe().expect("test binary path");
        let child = Command::new(exe)
            .args([
                "fake_gmail_child",
                "--exact",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CHILD_ENV, conn)
            .env(MESSAGES_ENV, messages.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn the fake Gmail process");
        let deadline = Instant::now() + Duration::from_secs(180);
        while !conn.exists() {
            assert!(
                Instant::now() < deadline,
                "the fake Gmail did not start in time"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        FakeProcess { child }
    }
}

impl Drop for FakeProcess {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The CLI side
// ---------------------------------------------------------------------------------------------------------------

struct Paths {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    conn: PathBuf,
    template: PathBuf,
}

impl Paths {
    fn new() -> Paths {
        // Under target/ (same drive as the build), not the system temp: the database files are about 200 MB.
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        std::fs::create_dir_all(&base).expect("target dir");
        let tmp = tempfile::Builder::new()
            .prefix("bench-attachments-")
            .tempdir_in(&base)
            .expect("tempdir");
        let dir = tmp.path().join("dir with space");
        std::fs::create_dir_all(&dir).expect("create dir");
        Paths {
            conn: dir.join("fake gmail.json"),
            template: dir.join("scanned.db"),
            dir,
            _tmp: tmp,
        }
    }

    fn credentials_dir(&self) -> PathBuf {
        let mut name = self.conn.as_os_str().to_owned();
        name.push(".credentials");
        PathBuf::from(name)
    }

    /// A fresh copy of `from` (checkpointed: the main file holds everything) named `name`.
    fn copy_of(&self, from: &Path, name: &str) -> PathBuf {
        let db = self.dir.join(name);
        remove_db(&db);
        std::fs::copy(from, &db).expect("copy a database");
        db
    }

    fn fresh_db(&self, name: &str) -> PathBuf {
        self.copy_of(&self.template, name)
    }
}

/// Removes a database and its side files.
fn remove_db(db: &Path) {
    for suffix in ["", "-wal", "-shm", ".lock"] {
        let mut p = db.as_os_str().to_owned();
        p.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(p));
    }
}

/// Folds the WAL into the main file, so that copying the main file alone copies everything.
fn checkpoint(db: &Path) {
    let mut store = whosmailing_store::Store::open_existing(db).expect("open a database");
    store.checkpoint().expect("checkpoint");
}

fn whosmailing(paths: &Paths, db: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_whosmailing"));
    cmd.args(args)
        .arg("--db")
        .arg(db)
        .arg("--fake-gmail")
        .arg(&paths.conn)
        .env_remove("WHOSMAILING_GOOGLE_CLIENT_ID")
        .env_remove("WHOSMAILING_GOOGLE_CLIENT_SECRET");
    cmd
}

/// `auth login` into the template database, playing the browser.
fn login(paths: &Paths) {
    let mut child = whosmailing(
        paths,
        &paths.template,
        &["auth", "login", "--email", EMAIL, "--no-browser", "--json"],
    )
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .expect("spawn auth login");
    let stderr = child.stderr.take().expect("piped stderr");
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    let url = loop {
        let line = rx
            .recv_timeout(Duration::from_secs(60))
            .expect("auth login printed no authorization URL");
        if let Ok(v) = serde_json::from_str::<Value>(line.trim())
            && v["event"] == "authUrl"
            && let Some(url) = v["url"].as_str()
        {
            break url.to_owned();
        }
    };
    let conn = FakeConnection::from_file(&paths.conn).expect("read the connection file");
    let endpoints =
        EngineConfig::fake(&conn, &paths.credentials_dir(), paths.template.clone()).endpoints;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let url = url::Url::parse(&url).expect("authorization URL");
    rt.block_on(whosmailing_auth::testing::simulate_consent(
        &url, &endpoints,
    ))
    .expect("simulated consent");
    let status = child.wait().expect("wait for auth login");
    let _ = reader.join();
    assert!(status.success(), "auth login failed: {status:?}");
}

/// The full scan that fills the template.
fn scan_template(paths: &Paths, messages: u32) -> u64 {
    let out = whosmailing(
        paths,
        &paths.template,
        &[
            "scan",
            "--connections",
            SCAN_CONNECTIONS,
            "--json",
            "--no-progress",
        ],
    )
    .stdin(Stdio::null())
    .output()
    .expect("spawn whosmailing scan");
    let v = json_of(&out, "the template scan");
    assert_eq!(v["report"]["status"]["kind"], "scan", "{v}");
    assert_eq!(
        v["report"]["status"]["messagesDone"].as_u64(),
        Some(u64::from(messages)),
        "{v}"
    );
    checkpoint(&paths.template);
    v["durationMs"].as_u64().unwrap_or(0)
}

/// Stdout of a command that must exit 0, as JSON.
fn json_of(out: &Output, what: &str) -> Value {
    assert!(
        out.status.success(),
        "{what} failed ({:?}): {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{what}: stdout is not JSON: {e}"))
}

/// One `whosmailing attachments` run.
struct PassRun {
    duration_ms: u64,
    wall_ms: u64,
    peak_rss_bytes: u64,
    bytes: u64,
    /// `report.status.attachments`.
    attach: Value,
}

impl PassRun {
    fn counter(&self, key: &str) -> u64 {
        self.attach[key].as_u64().unwrap_or(u64::MAX)
    }
}

fn cli_pass(paths: &Paths, db: &Path, label: &str, extra: &[&str]) -> PassRun {
    let conns = CONNECTIONS.to_string();
    let mut args = vec![
        "attachments",
        "--connections",
        &conns,
        "--json",
        "--no-progress",
    ];
    args.extend_from_slice(extra);
    let started = Instant::now();
    let out = whosmailing(paths, db, &args)
        .stdin(Stdio::null())
        .output()
        .expect("spawn whosmailing attachments");
    let wall_ms = millis(started.elapsed());
    let v = json_of(&out, label);
    assert_eq!(v["report"]["status"]["phase"], "done", "{v}");
    assert_eq!(v["report"]["status"]["kind"], "attachments", "{v}");
    let r = PassRun {
        duration_ms: v["durationMs"].as_u64().expect("durationMs"),
        wall_ms,
        peak_rss_bytes: v["peakRssBytes"].as_u64().unwrap_or(0),
        bytes: v["report"]["status"]["bytesDownloaded"]
            .as_u64()
            .unwrap_or(0),
        attach: v["report"]["status"]["attachments"].clone(),
    };
    println!(
        "pass  {label:<12}: {} ms (wall {} ms), {:.1} MB downloaded, peak RSS {:.1} MB, {}",
        r.duration_ms,
        r.wall_ms,
        r.bytes as f64 / 1e6,
        r.peak_rss_bytes as f64 / 1e6,
        r.attach
    );
    r
}

/// `scanned` of `attachments status --json` (local, no network).
fn scanned_rows(paths: &Paths, db: &Path) -> u64 {
    let out = whosmailing(paths, db, &["attachments", "status", "--json"])
        .stdin(Stdio::null())
        .output()
        .expect("spawn attachments status");
    json_of(&out, "attachments status")["scanned"]
        .as_u64()
        .expect("scanned")
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

fn ms_f(d: Duration) -> f64 {
    d.as_secs_f64() * 1_000.0
}

fn tenth(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// Per second, from a count and milliseconds.
fn rate(count: u64, ms: u64) -> f64 {
    if ms == 0 {
        0.0
    } else {
        count as f64 * 1_000.0 / ms as f64
    }
}

fn median(mut v: Vec<u64>) -> u64 {
    v.sort_unstable();
    v.get(v.len() / 2).copied().unwrap_or(0)
}

/// A full pass of every row must report exactly this.
fn full_pass_ok(r: &PassRun, messages: u64) -> bool {
    r.attach["complete"] == true
        && r.attach["upToDate"] == false
        && r.counter("rowsTotal") == messages
        && r.counter("rowsDone") == messages
        && r.counter("windowsFailed") == 0
        && r.counter("unreadable") == 0
        && r.counter("absent") == 0
}

// ---------------------------------------------------------------------------------------------------------------
// Direct store and model measures (B5, B12)
// ---------------------------------------------------------------------------------------------------------------

/// B12: `Store::reset_attachments` then `Model::reset_attachments` on `db` (a passed copy); the model load is
/// excluded. Returns (store ms, model ms, rows reset by the store).
fn rescan_reset(db: &Path) -> (f64, f64, u64) {
    let mut store = whosmailing_store::Store::open_existing(db).expect("open the passed copy");
    let mut model = store.load_model().expect("load the passed model");
    let mailbox = *model.columns().src().first().expect("a row");
    let t = Instant::now();
    let rows = store.reset_attachments(mailbox).expect("store reset");
    let store_ms = ms_f(t.elapsed());
    let t = Instant::now();
    model.reset_attachments();
    let model_ms = ms_f(t.elapsed());
    (store_ms, model_ms, rows)
}

/// What a pass pays to the store whatever it fetches, on `db` (a passed 1M copy): `Store::open_existing` (the
/// start sequence), `Store::open_read_only` (the fingerprint of the model cache after the run) and
/// `load_model` (the start without a reusable model). Each open runs the open-time validation of `SECURITY.md`.
/// Returns (open ms, open read-only ms, load ms).
fn store_costs(db: &Path) -> (f64, f64, f64) {
    let t = Instant::now();
    let store = whosmailing_store::Store::open_existing(db).expect("open the passed copy");
    let open_ms = ms_f(t.elapsed());
    let t = Instant::now();
    let model = store.load_model().expect("load the passed model");
    let load_ms = ms_f(t.elapsed());
    drop((store, model));
    let t = Instant::now();
    let ro = whosmailing_store::Store::open_read_only(db).expect("open read-only");
    let open_ro_ms = ms_f(t.elapsed());
    drop(ro);
    (open_ms, open_ro_ms, load_ms)
}

/// B5: 1,000-row windows applied to a loaded model and persisted, one window at a time as the writer does.
/// Returns (rows, ms).
fn apply_and_persist(db: &Path) -> (u32, f64) {
    let mut store = whosmailing_store::Store::open_existing(db).expect("open the template copy");
    let mut model = store.load_model().expect("load the model");
    let total = model.len().min(B5_ROWS);
    let mut rows: Vec<u32> = Vec::with_capacity(1_000);
    let t = Instant::now();
    let mut lo = 0u32;
    while lo < total {
        let hi = (lo + 1_000).min(total);
        rows.clear();
        for row in lo..hi {
            let mut s = AttachSummary::default();
            if row % 5 == 0 {
                s.add(AttachKind::Pdf, 120_000);
                if row % 15 == 0 {
                    s.add(AttachKind::Image, 40_000);
                }
            }
            model.try_set_attachments(row, s).expect("apply a row");
            rows.push(row);
        }
        store
            .persist_updates(&model, &rows)
            .expect("persist a window");
        lo = hi;
    }
    (total, ms_f(t.elapsed()))
}

// ---------------------------------------------------------------------------------------------------------------
// The in-process side (B7, B9, B11)
// ---------------------------------------------------------------------------------------------------------------

fn engine_for(paths: &Paths, db: &Path) -> Engine {
    let conn = FakeConnection::from_file(&paths.conn).expect("read the connection file");
    Engine::new(EngineConfig::fake(
        &conn,
        &paths.credentials_dir(),
        db.to_path_buf(),
    ))
}

fn pass_opts(seed: u64) -> ScanOptions {
    ScanOptions {
        connections: CONNECTIONS,
        seed: Some(seed),
        mode: RunMode::Attachments,
        ..ScanOptions::default()
    }
}

/// The query shapes of the loop, in turn: the first screen (200 tiles), a search, unread only.
fn query_shapes() -> Vec<Query> {
    let base = Query {
        limit: 200,
        ..Query::default()
    };
    vec![
        base.clone(),
        Query {
            search: Some("mail".to_owned()),
            ..base.clone()
        },
        Query {
            read: ReadFilter::Unread,
            ..base
        },
    ]
}

/// Queries the live model, pausing `period` between two queries, until `stop`; the latencies include the read
/// lock.
fn query_loop(
    model: Arc<RwLock<Model>>,
    stop: Arc<AtomicBool>,
    period: Duration,
) -> std::thread::JoinHandle<Vec<Duration>> {
    std::thread::spawn(move || {
        let shapes = query_shapes();
        let mut out = Vec::new();
        let mut i = 0usize;
        while !stop.load(Ordering::Relaxed) {
            let q = &shapes[i % shapes.len()];
            i += 1;
            let started = Instant::now();
            let level = model.read().expect("model lock").query_level(q);
            out.push(started.elapsed());
            assert!(level.is_ok(), "query failed: {level:?}");
            std::thread::sleep(period);
        }
        out
    })
}

fn percentile_ms(samples: &[Duration], pct: usize) -> f64 {
    let mut l: Vec<Duration> = samples.to_vec();
    l.sort();
    let idx = (l.len() * pct / 100).min(l.len().saturating_sub(1));
    ms_f(l.get(idx).copied().unwrap_or_default())
}

fn is_terminal(phase: ScanPhase) -> bool {
    matches!(
        phase,
        ScanPhase::Done | ScanPhase::Stopped | ScanPhase::Failed
    )
}

struct EngineRun {
    /// `start_scan` call to its return (control connection, model, decision, plan).
    start_ms: f64,
    /// `start_scan` return to the first window committed by this run.
    first_commit_ms: f64,
    /// `start_scan` call to the end of `wait`.
    total_ms: f64,
    status: ScanStatus,
    queries: Vec<Duration>,
}

/// One in-process pass, with a query loop of that period when `queries` is set; `cancel_at` cancels it once that
/// many rows are committed.
async fn engine_pass(
    engine: &Engine,
    opts: ScanOptions,
    queries: Option<Duration>,
    cancel_at: Option<u64>,
) -> EngineRun {
    let started = Instant::now();
    let handle = engine
        .start_scan(AccountRef::Email(EMAIL.to_owned()), opts)
        .await
        .expect("start_scan");
    let start_ms = ms_f(started.elapsed());
    let stop = Arc::new(AtomicBool::new(false));
    let reader = queries.map(|period| query_loop(handle.model(), Arc::clone(&stop), period));
    let t = Instant::now();
    while handle.status().messages_done == 0 && !is_terminal(handle.status().phase) {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let first_commit_ms = ms_f(t.elapsed());
    if let Some(at) = cancel_at {
        while handle.status().messages_done < at && !is_terminal(handle.status().phase) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        handle.cancel();
    }
    let report = tokio::time::timeout(PASS_TIMEOUT, handle.wait())
        .await
        .expect("the pass ended in time")
        .expect("the pass did not fail");
    let total_ms = ms_f(started.elapsed());
    stop.store(true, Ordering::Relaxed);
    let queries = reader
        .map(|r| r.join().expect("query loop"))
        .unwrap_or_default();
    EngineRun {
        start_ms,
        first_commit_ms,
        total_ms,
        status: report.status,
        queries,
    }
}

/// What the in-process part measured.
struct Live {
    quiet: Vec<EngineRun>,
    busy: Vec<EngineRun>,
    stress: EngineRun,
    cancelled: EngineRun,
    resumed: EngineRun,
    reused_up_to_date: EngineRun,
    loaded_up_to_date: EngineRun,
}

fn in_process(paths: &Paths, passed: &Path, runs: usize) -> Live {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(ENGINE_THREADS)
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let mut quiet = Vec::new();
        let mut busy = Vec::new();
        let mut reused_up_to_date = None;
        // Alternated, so that a drift of the machine load touches both sides alike.
        for i in 0..runs {
            let db = paths.fresh_db("quiet.db");
            let engine = engine_for(paths, &db);
            quiet.push(engine_pass(&engine, pass_opts(1), None, None).await);
            if i == 0 {
                // B11: the same engine again, the model of the pass it just ran is reused.
                reused_up_to_date = Some(engine_pass(&engine, pass_opts(1), None, None).await);
            }
            drop(engine);
            remove_db(&db);
            let db = paths.fresh_db("busy.db");
            busy.push(
                engine_pass(
                    &engine_for(paths, &db),
                    pass_opts(1),
                    Some(QUERY_PERIOD),
                    None,
                )
                .await,
            );
            remove_db(&db);
        }
        let db = paths.fresh_db("stress.db");
        let stress = engine_pass(
            &engine_for(paths, &db),
            pass_opts(1),
            Some(STRESS_PERIOD),
            None,
        )
        .await;
        remove_db(&db);
        // B7: cancelled at half, resumed by a new engine (a new process would do the same).
        let db = paths.fresh_db("half.db");
        let half = quiet[0].status.messages_total.unwrap_or(0) / 2;
        let cancelled = engine_pass(&engine_for(paths, &db), pass_opts(2), None, Some(half)).await;
        let resumed = engine_pass(&engine_for(paths, &db), pass_opts(3), None, None).await;
        remove_db(&db);
        // B11, the other side: an up-to-date pass that loads its model.
        let db = paths.copy_of(passed, "uptodate.db");
        let loaded_up_to_date =
            engine_pass(&engine_for(paths, &db), pass_opts(4), None, None).await;
        remove_db(&db);
        Live {
            quiet,
            busy,
            stress,
            cancelled,
            resumed,
            reused_up_to_date: reused_up_to_date.expect("one quiet run"),
            loaded_up_to_date,
        }
    })
}

// ---------------------------------------------------------------------------------------------------------------
// B13: the bisection, against an in-process fake whose log can be read
// ---------------------------------------------------------------------------------------------------------------

/// `ceil(log2 n)`.
fn log2_ceil(n: u32) -> u32 {
    32 - (n.max(1) - 1).leading_zeros()
}

/// One pass of the B13 rig: the structure fetches it caused and its report.
struct BisectRun {
    fetches: Vec<FetchRecord>,
    fake_bytes: u64,
    attach: Value,
    client_bytes: u64,
    scanned: u64,
}

fn bisect_pass(h: &support::Harness, template: &Path, name: &str) -> BisectRun {
    let db = h.dir.join(name);
    remove_db(&db);
    std::fs::copy(template, &db).expect("copy the B13 template");
    let before = h.gmail().fetch_log().len();
    let out = h
        .command(
            &[
                "attachments",
                "--window",
                B13_WINDOW,
                "--seed",
                "7",
                "--json",
                "--no-progress",
            ],
            false,
        )
        .arg("--db")
        .arg(&db)
        .stdin(Stdio::null())
        .output()
        .expect("spawn whosmailing attachments");
    let v = json_of(&out, name);
    let fetches: Vec<FetchRecord> = h
        .gmail()
        .fetch_log()
        .into_iter()
        .skip(before)
        .filter(|f| f.kind == FetchKind::Structure)
        .collect();
    let status = h
        .command(&["attachments", "status", "--json"], false)
        .arg("--db")
        .arg(&db)
        .stdin(Stdio::null())
        .output()
        .expect("spawn attachments status");
    let scanned = json_of(&status, "attachments status")["scanned"]
        .as_u64()
        .expect("scanned");
    remove_db(&db);
    BisectRun {
        fake_bytes: fetches.iter().map(|f| f.bytes).sum(),
        fetches,
        attach: v["report"]["status"]["attachments"].clone(),
        client_bytes: v["report"]["status"]["bytesDownloaded"]
            .as_u64()
            .unwrap_or(0),
        scanned,
    }
}

/// B13: returns the JSON section and pushes the missed gates.
fn bisection(missed: &mut Vec<String>) -> Value {
    use whosmailing_fake_imap::{Fault, StructurePoison};
    let n = B13_MESSAGES;
    let account = FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard).with_scan_layout(
        MessageLayout::new(n, n + n / 2)
            .seed(LAYOUT_SEED)
            .mix(mix()),
    );
    let h = support::Harness::start(FakeConfig::default().locale(Locale::En).account(account));
    let o = h.login(EMAIL, &["--json"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    json_of(
        &h.run(&["scan", "--seed", "7", "--no-progress", "--json"]),
        "the B13 scan",
    );
    checkpoint(&h.db);
    let digest = h.gmail().mailbox_digest(ALL_MAIL).expect("digest");
    let uids = h.gmail().existing_uids(ALL_MAIL);
    let rows_in = |lo: u32, hi: u32| uids.iter().filter(|&&u| lo <= u && u <= hi).count() as u32;

    let clean = bisect_pass(&h, &h.db, "clean.db");
    let windows: Vec<(u32, u32)> = clean.fetches.iter().map(|f| (f.lo, f.hi)).collect();
    let window_of = |uid: u32| {
        *windows
            .iter()
            .find(|&&(lo, hi)| lo <= uid && uid <= hi)
            .expect("every UID is in one window of the clean pass")
    };
    let in_window = |run: &BisectRun, (lo, hi): (u32, u32)| {
        run.fetches
            .iter()
            .filter(|f| lo <= f.lo && f.hi <= hi)
            .count()
    };
    let poison = |bad: &[u32]| {
        h.gmail().set_faults(
            bad.iter()
                .map(|&uid| Fault::PoisonStructureUid {
                    uid,
                    kind: StructurePoison::OversizeResponse,
                })
                .collect(),
        );
    };
    let counts_ok = |run: &BisectRun, k: u64| {
        run.attach["oversized"].as_u64() == Some(k)
            && run.attach["unreadable"].as_u64() == Some(k)
            && run.attach["windowsFailed"].as_u64() == Some(0)
            && run.attach["absent"].as_u64() == Some(0)
            && run.attach["complete"] == true
            && run.attach["rowsDone"].as_u64() == Some(u64::from(n))
            && run.scanned == u64::from(n)
    };

    // One oversized UID in the middle of the mailbox.
    let one = uids[uids.len() / 2];
    poison(&[one]);
    let single = bisect_pass(&h, &h.db, "one.db");
    let win = window_of(one);
    let w_rows = rows_in(win.0, win.1);
    let single_requests = in_window(&single, win);
    let single_extra_client = single.client_bytes.saturating_sub(clean.client_bytes);
    let single_extra_fake = single.fake_bytes.saturating_sub(clean.fake_bytes);
    if single_requests > B13_MAX_REQUESTS {
        missed.push(format!(
            "B13: {single_requests} requests for one oversized UID in a {w_rows}-row window (at most {B13_MAX_REQUESTS})"
        ));
    }
    if single_extra_client > B13_MAX_EXTRA_BYTES {
        missed.push(format!(
            "B13: {single_extra_client} B downloaded beyond a clean pass for one oversized UID (at most {B13_MAX_EXTRA_BYTES})"
        ));
    }
    if !counts_ok(&single, 1) {
        missed.push(format!(
            "B13: one oversized UID, wrong counters: {}",
            single.attach
        ));
    }

    // Eight spread UIDs.
    let spread: Vec<u32> = (0..B13_SPREAD)
        .map(|i| uids[(2 * i + 1) * uids.len() / (2 * B13_SPREAD)])
        .collect();
    poison(&spread);
    let many = bisect_pass(&h, &h.db, "spread.db");
    let mut per_window: Vec<Value> = Vec::new();
    let mut seen: Vec<(u32, u32)> = Vec::new();
    for &uid in &spread {
        let w = window_of(uid);
        if seen.contains(&w) {
            continue;
        }
        seen.push(w);
        let k = spread.iter().filter(|&&u| w.0 <= u && u <= w.1).count() as u32;
        let rows = rows_in(w.0, w.1);
        let bound = 1 + 2 * k * log2_ceil(rows);
        let requests = in_window(&many, w);
        if requests > bound as usize {
            missed.push(format!(
                "B13: {requests} requests in a {rows}-row window holding {k} oversized UIDs (at most {bound})"
            ));
        }
        per_window
            .push(json!({ "rows": rows, "oversized": k, "requests": requests, "bound": bound }));
    }
    if !counts_ok(&many, B13_SPREAD as u64) {
        missed.push(format!(
            "B13: {B13_SPREAD} spread UIDs, wrong counters: {}",
            many.attach
        ));
    }
    h.gmail().set_faults(Vec::new());
    h.gmail().assert_read_only();
    h.gmail().assert_no_password_login();
    h.gmail().assert_no_body_bytes();
    h.gmail().assert_mailbox_digest_unchanged(ALL_MAIL, digest);

    println!(
        "B13: one oversized UID: {single_requests} requests in its {w_rows}-row window, {:.2} MiB downloaded beyond a clean pass ({:.2} MiB written by the fake); {B13_SPREAD} spread UIDs: {} requests in all against {} for a clean pass",
        single_extra_client as f64 / 1_048_576.0,
        single_extra_fake as f64 / 1_048_576.0,
        many.fetches.len(),
        clean.fetches.len()
    );
    json!({
        "messages": n,
        "windowRows": B13_WINDOW.parse::<u32>().unwrap_or(0),
        "cleanPass": { "requests": clean.fetches.len(), "bytesDownloaded": clean.client_bytes, "fakeBytes": clean.fake_bytes },
        "oneUid": {
            "windowRows": w_rows,
            "requestsInWindow": single_requests,
            "requestsTotal": single.fetches.len(),
            "maxRequests": B13_MAX_REQUESTS,
            "extraBytesDownloaded": single_extra_client,
            "extraBytesWrittenByFake": single_extra_fake,
            "maxExtraBytes": B13_MAX_EXTRA_BYTES,
            "attachments": single.attach,
        },
        "spread": {
            "oversizedUids": B13_SPREAD,
            "requestsTotal": many.fetches.len(),
            "extraBytesDownloaded": many.client_bytes.saturating_sub(clean.client_bytes),
            "windows": per_window,
            "attachments": many.attach,
        },
    })
}

// ---------------------------------------------------------------------------------------------------------------
// The bench
// ---------------------------------------------------------------------------------------------------------------

/// `YYYY-MM-DD` of today: the local date of `date +%Y-%m-%d`, else the UTC date.
fn today() -> String {
    let local = Command::new("date")
        .arg("+%Y-%m-%d")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| s.len() == 10 && s.bytes().all(|b| b.is_ascii_digit() || b == b'-'));
    local.unwrap_or_else(|| {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
        let (y, m, d) = whosmailing_model::dates::civil_from_days(secs.div_euclid(86_400));
        format!("{y:04}-{m:02}-{d:02}")
    })
}

fn machine() -> Value {
    json!({
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "logicalCpus": std::thread::available_parallelism().map_or(0, std::num::NonZeroUsize::get),
    })
}

#[test]
#[ignore = "1M-message attachments benchmark (minutes, release): make bench-attachments"]
#[allow(clippy::too_many_lines)]
fn bench_attachments() {
    let messages = messages_knob();
    let m = u64::from(messages);
    let runs = usize::try_from(env_u64(
        "WHOSMAILING_BENCH_ATTACH_RUNS",
        DEFAULT_RUNS as u64,
    ))
    .unwrap_or(DEFAULT_RUNS)
    .max(1);
    let record = std::env::var_os("WHOSMAILING_BENCH_ATTACH_NO_RECORD").is_none();
    let date = today();
    let paths = Paths::new();
    let mut missed: Vec<String> = Vec::new();

    let fake = FakeProcess::start(&paths.conn, messages);
    login(&paths);
    let template_ms = scan_template(&paths, messages);
    println!("template scan of {messages} messages: {template_ms} ms");

    // B6, B8, B10: `runs` full passes on fresh copies; the last database is kept, passed.
    let passed = paths.dir.join("passed.db");
    let mut b6: Vec<PassRun> = Vec::new();
    for run in 0..runs {
        let db = paths.fresh_db(&format!("pass-{run}.db"));
        let seed = (run + 1).to_string();
        let r = cli_pass(
            &paths,
            &db,
            &format!("full {}", run + 1),
            &["--seed", &seed],
        );
        if !full_pass_ok(&r, m) {
            missed.push(format!(
                "B6 run {}: counters of a full pass are wrong: {}",
                run + 1,
                r.attach
            ));
        }
        b6.push(r);
        if run + 1 == runs {
            checkpoint(&db);
            remove_db(&passed);
            std::fs::rename(&db, &passed).expect("keep the passed database");
            remove_db(&db);
        } else {
            remove_db(&db);
        }
    }
    let b6_ms = median(b6.iter().map(|r| r.duration_ms).collect());
    let b6_min = b6.iter().map(|r| r.duration_ms).min().unwrap_or(0);
    let b6_max = b6.iter().map(|r| r.duration_ms).max().unwrap_or(0);
    let b8_bytes = b6.iter().map(|r| r.peak_rss_bytes).max().unwrap_or(0);
    let downloaded = b6.first().map_or(0, |r| r.bytes);
    let b10 = downloaded as f64 / m.max(1) as f64;
    let with_attachments = b6.first().map_or(0, |r| r.counter("withAttachments"));
    let parts = b6.first().map_or(0, |r| r.counter("parts"));
    if b6_ms > B6_GATE_MS {
        missed.push(format!("B6 {b6_ms} ms > gate {B6_GATE_MS} ms"));
    }
    if b8_bytes >= B8_GATE_BYTES {
        missed.push(format!("B8 {b8_bytes} B >= gate {B8_GATE_BYTES} B"));
    }

    // The rerun of a complete pass: up to date, no structure fetched.
    let again_db = paths.copy_of(&passed, "again.db");
    let again = cli_pass(&paths, &again_db, "up to date", &[]);
    remove_db(&again_db);
    if again.attach["upToDate"] != true || again.counter("rowsDone") != 0 {
        missed.push(format!(
            "rerun of a complete pass is not up to date: {}",
            again.attach
        ));
    }

    // A hard kill at about half the pass, then the finishing rerun.
    let kill_db = paths.fresh_db("killed.db");
    let kill_after = Duration::from_millis(median(b6.iter().map(|r| r.wall_ms).collect()) / 2);
    let conns = CONNECTIONS.to_string();
    let mut child = whosmailing(
        &paths,
        &kill_db,
        &[
            "attachments",
            "--connections",
            &conns,
            "--json",
            "--no-progress",
        ],
    )
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .expect("spawn the pass to kill");
    std::thread::sleep(kill_after);
    let exited_before_kill = matches!(child.try_wait(), Ok(Some(_)));
    let _ = child.kill();
    let _ = child.wait();
    let scanned_at_kill = scanned_rows(&paths, &kill_db);
    let resumed_cli = cli_pass(&paths, &kill_db, "after kill", &[]);
    let scanned_after = scanned_rows(&paths, &kill_db);
    remove_db(&kill_db);
    let killed_mid_pass = !exited_before_kill && scanned_at_kill > 0 && scanned_at_kill < m;
    let resume_exact = resumed_cli.counter("rowsTotal") == m - scanned_at_kill
        && resumed_cli.counter("rowsDone") == m - scanned_at_kill
        && resumed_cli.attach["complete"] == true
        && scanned_after == m;
    if !resume_exact {
        missed.push(format!(
            "rerun after a kill at {scanned_at_kill} scanned rows is not exact: {} (scanned after: {scanned_after})",
            resumed_cli.attach
        ));
    }

    // B12: the reset alone, then `--rescan` end to end.
    let reset_db = paths.copy_of(&passed, "reset.db");
    let (open_ms, open_ro_ms, load_ms) = store_costs(&reset_db);
    let (reset_store_ms, reset_model_ms, reset_rows) = rescan_reset(&reset_db);
    remove_db(&reset_db);
    let rescan_db = paths.copy_of(&passed, "rescan.db");
    let rescan = cli_pass(&paths, &rescan_db, "--rescan", &["--rescan"]);
    remove_db(&rescan_db);
    if rescan.attach["rescan"] != true || !full_pass_ok(&rescan, m) {
        missed.push(format!("--rescan is not a full pass: {}", rescan.attach));
    }

    // B5: apply and persist.
    let apply_db = paths.fresh_db("apply.db");
    let (b5_rows, b5_ms) = apply_and_persist(&apply_db);
    remove_db(&apply_db);
    let b5_rate = f64::from(b5_rows) * 1_000.0 / b5_ms.max(1e-9);
    if b5_rate < B5_GATE_ROWS_PER_SEC {
        missed.push(format!(
            "B5 {b5_rate:.0} rows/s < gate {B5_GATE_ROWS_PER_SEC} rows/s"
        ));
    }

    // B7, B9, B11: in process, against the same fake process.
    let live = in_process(&paths, &passed, runs);
    drop(fake);
    remove_db(&passed);

    let slow_queries: Vec<Duration> = live.busy.iter().flat_map(|r| r.queries.clone()).collect();
    let p95_2hz = percentile_ms(&slow_queries, 95);
    let p95_stress = percentile_ms(&live.stress.queries, 95);
    let b9_p95 = p95_2hz.max(p95_stress);
    let ms_of = |runs: &[EngineRun], f: fn(&EngineRun) -> f64| {
        median(runs.iter().map(|r| f(r).round() as u64).collect()) as f64
    };
    let quiet_ms = ms_of(&live.quiet, |r| r.total_ms);
    let busy_ms = ms_of(&live.busy, |r| r.total_ms);
    let slowdown = (busy_ms / quiet_ms.max(1.0) - 1.0) * 100.0;
    if b9_p95 > B9_GATE_MS {
        missed.push(format!("B9 p95 {b9_p95:.1} ms > gate {B9_GATE_MS} ms"));
    }
    for r in live
        .quiet
        .iter()
        .chain(&live.busy)
        .chain([&live.stress, &live.resumed])
    {
        let a = r.status.attachments.as_ref().expect("attachments status");
        if r.status.phase != ScanPhase::Done || !a.complete {
            missed.push(format!(
                "an in-process pass did not complete: {:?}",
                r.status.phase
            ));
        }
    }
    let full_bytes = live.quiet[0].status.bytes_downloaded;
    let window_bytes = full_bytes as f64 / f64::from(live.quiet[0].status.chunks_total.max(1));
    let extra = (live.cancelled.status.bytes_downloaded + live.resumed.status.bytes_downloaded)
        as f64
        - full_bytes as f64;
    let refetched = (extra / window_bytes).max(0.0);
    let resumed_rows = live.resumed.status.messages_done;
    let cancelled_rows = live.cancelled.status.messages_done;
    if cancelled_rows + resumed_rows != m {
        missed.push(format!(
            "B7: {cancelled_rows} rows before the cancel and {resumed_rows} after do not add up to {m}"
        ));
    }
    let up = |r: &EngineRun| r.status.attachments.as_ref().is_some_and(|a| a.up_to_date);
    if !up(&live.reused_up_to_date) || !up(&live.loaded_up_to_date) {
        missed.push("B11: an up-to-date pass was not up to date".to_owned());
    }

    let b13 = bisection(&mut missed);

    println!(
        "B6: median {b6_ms} ms over {runs} runs (min {b6_min}, max {b6_max}), {:.0} rows/s",
        rate(m, b6_ms)
    );
    println!("B8: peak RSS {:.1} MB", b8_bytes as f64 / 1e6);
    println!("B10: {b10:.0} B per message ({downloaded} B)");
    println!("B5: {b5_rows} rows applied and persisted in {b5_ms:.0} ms, {b5_rate:.0} rows/s");
    println!(
        "B7: resume after a cancel at {cancelled_rows} rows: start sequence {:.0} ms, first window {:.0} ms later, about {refetched:.1} windows fetched twice",
        live.resumed.start_ms, live.resumed.first_commit_ms
    );
    println!(
        "B9: {} queries at 2 Hz: p95 {p95_2hz:.1} ms; stress loop {} queries: p95 {p95_stress:.1} ms; pass {quiet_ms:.0} ms quiet, {busy_ms:.0} ms with queries ({slowdown:+.1} %)",
        slow_queries.len(),
        live.stress.queries.len()
    );
    println!(
        "B11: up to date on the reused model {:.0} ms (start {:.0} ms), on a loaded model {:.0} ms (start {:.0} ms)",
        live.reused_up_to_date.total_ms,
        live.reused_up_to_date.start_ms,
        live.loaded_up_to_date.total_ms,
        live.loaded_up_to_date.start_ms
    );
    println!(
        "store costs of any pass on 1M rows: Store::open_existing {open_ms:.0} ms, Store::open_read_only {open_ro_ms:.0} ms, load_model {load_ms:.0} ms"
    );
    println!(
        "B12: reset of {reset_rows} rows: store {reset_store_ms:.0} ms, model {reset_model_ms:.1} ms; --rescan end to end {} ms",
        rescan.duration_ms
    );

    let run_json = |r: &PassRun| {
        json!({
            "durationMs": r.duration_ms,
            "wallMs": r.wall_ms,
            "peakRssBytes": r.peak_rss_bytes,
            "bytesDownloaded": r.bytes,
            "attachments": r.attach,
        })
    };
    let b11_local = live.reused_up_to_date.start_ms;
    let report = json!({
        "bench": "attachments",
        "spec": "docs/specs/06-attachments.md section 14",
        "command": "make bench-attachments",
        "date": date,
        "machine": machine(),
        "messages": messages,
        "connections": CONNECTIONS,
        "fake": "separate process, GenMode::Fast (pool of 8,192), --attach-percent 20, no hostile structure, loopback TLS, ByeTooMany over 15",
        "model": "loaded from the database at every CLI run (a second process after the scan)",
        "templateScanMs": template_ms,
        "b6": {
            "medianMs": b6_ms,
            "minMs": b6_min,
            "maxMs": b6_max,
            "rowsPerSec": rate(m, b6_ms).round(),
            "targetMs": B6_TARGET_MS,
            "gateMs": B6_GATE_MS,
            "runs": b6.iter().map(run_json).collect::<Vec<_>>(),
        },
        "b8": { "peakRssBytes": b8_bytes, "gateBytes": B8_GATE_BYTES },
        "b10": {
            "bytesDownloaded": downloaded,
            "bytesPerMessage": b10.round(),
            "range": [B10_MIN, B10_MAX],
            "withAttachments": with_attachments,
            "parts": parts,
            "runningEstimate": "not measured here (internal to the engine's budget)",
        },
        "upToDateRerun": run_json(&again),
        "killAndRerun": {
            "killedAfterMs": millis(kill_after),
            "killedMidPass": killed_mid_pass,
            "scannedAtKill": scanned_at_kill,
            "rerun": run_json(&resumed_cli),
            "scannedAfterRerun": scanned_after,
            "exact": resume_exact,
        },
        "b5": {
            "rows": b5_rows,
            "ms": b5_ms.round(),
            "rowsPerSec": b5_rate.round(),
            "targetRowsPerSec": B5_TARGET_ROWS_PER_SEC,
            "gateRowsPerSec": B5_GATE_ROWS_PER_SEC,
            "how": "loaded 1M model, 1,000-row windows, Model::try_set_attachments + Store::persist_updates, 20 % of rows with a summary",
        },
        "b7": {
            "cancelledAtRows": cancelled_rows,
            "resumeStartSequenceMs": live.resumed.start_ms.round(),
            "firstWindowAfterStartMs": live.resumed.first_commit_ms.round(),
            "windowsFetchedTwice": tenth(refetched),
            "connections": CONNECTIONS,
            "targetMs": B7_TARGET_MS,
        },
        "b9": {
            "shapes": "domain level limit 200; search \"mail\"; unread only (in turn)",
            "loop2Hz": {
                "queries": slow_queries.len(),
                "p50Ms": tenth(percentile_ms(&slow_queries, 50)),
                "p95Ms": tenth(p95_2hz),
                "maxMs": tenth(percentile_ms(&slow_queries, 100)),
            },
            "stressEvery10ms": {
                "queries": live.stress.queries.len(),
                "p50Ms": tenth(percentile_ms(&live.stress.queries, 50)),
                "p95Ms": tenth(p95_stress),
                "maxMs": tenth(percentile_ms(&live.stress.queries, 100)),
                "passMs": live.stress.total_ms.round(),
            },
            "quietMs": quiet_ms,
            "withQueriesMs": busy_ms,
            "quietRunsMs": live.quiet.iter().map(|r| r.total_ms.round()).collect::<Vec<_>>(),
            "withQueriesRunsMs": live.busy.iter().map(|r| r.total_ms.round()).collect::<Vec<_>>(),
            "slowdownPct": tenth(slowdown),
        },
        "b11": {
            "reusedModel": {
                "startMs": tenth(live.reused_up_to_date.start_ms),
                "totalMs": tenth(live.reused_up_to_date.total_ms),
            },
            "loadedModel": {
                "startMs": tenth(live.loaded_up_to_date.start_ms),
                "totalMs": tenth(live.loaded_up_to_date.total_ms),
            },
            "note": "startMs includes the control connection (TLS, XOAUTH2, EXAMINE) on loopback, so it bounds the local work from above",
            "storeCosts1M": {
                "openExistingMs": open_ms.round(),
                "openReadOnlyMs": open_ro_ms.round(),
                "loadModelMs": load_ms.round(),
                "note": "a reused-model up-to-date pass still opens the store at its start and read-only at its end (cache fingerprint); each open runs the open-time validation of SECURITY.md",
            },
            "targetMs": B11_TARGET_MS,
        },
        "b12": {
            "rowsReset": reset_rows,
            "storeMs": reset_store_ms.round(),
            "modelMs": tenth(reset_model_ms),
            "totalMs": (reset_store_ms + reset_model_ms).round(),
            "targetMs": B12_TARGET_MS,
            "rescanEndToEnd": run_json(&rescan),
        },
        "b13": b13,
        "notMeasuredHere": {
            "b1": "cargo bench -p whosmailing-imap --bench fetch (structure_1m)",
            "b2": "cargo bench -p whosmailing-imap --bench fetch (structure_hostile) and its release test",
            "b3": "summarize is crate-private and crates/engine has no bench target yet",
            "b4": "unscanned_uids and plan_windows are crate-private and crates/engine has no bench target yet",
        },
        "targets": {
            "b5_ge_100k_rows_per_sec": b5_rate >= B5_TARGET_ROWS_PER_SEC,
            "b5_gate_ge_60k_rows_per_sec": b5_rate >= B5_GATE_ROWS_PER_SEC,
            "b6_le_30s": b6_ms <= B6_TARGET_MS,
            "b6_gate_le_60s": b6_ms <= B6_GATE_MS,
            "b7_le_1_5s": live.resumed.start_ms <= B7_TARGET_MS,
            "b7_refetch_le_connections": refetched <= f64::from(CONNECTIONS) + 0.5,
            "b8_lt_150mb": b8_bytes < B8_GATE_BYTES,
            "b9_p95_le_200ms": b9_p95 <= B9_TARGET_MS,
            "b9_gate_le_400ms": b9_p95 <= B9_GATE_MS,
            "b9_slowdown_le_10pct": slowdown <= B9_SLOWDOWN_PCT,
            "b10_350_to_550_b": (B10_MIN..=B10_MAX).contains(&b10),
            "b11_le_100ms": b11_local <= B11_TARGET_MS,
            "b12_le_6s": reset_store_ms + reset_model_ms <= B12_TARGET_MS,
        },
        "missedGates": missed,
    });
    let text = serde_json::to_string_pretty(&report).expect("report JSON") + "\n";
    println!("{text}");
    if record {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/bench");
        let file = dir.join(format!(
            "{date}-attachments-{}-{}.json",
            std::env::consts::OS,
            std::env::consts::ARCH
        ));
        std::fs::write(&file, text).expect("write the bench file");
        println!(
            "recorded docs/bench/{}",
            file.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        );
    }
    assert!(missed.is_empty(), "gated targets missed: {missed:?}");
}
