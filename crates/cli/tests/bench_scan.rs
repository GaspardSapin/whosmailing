//! `make bench-scan`: the end-to-end scan benchmark of spec `docs/specs/04-scan.md` section 13 (P5 to P11), on
//! 1,000,000 fake messages. Ignored by default; run it in release with nothing else building:
//!
//! ```sh
//! CARGO_TARGET_DIR=target/bench-scan cargo test --release -p whosmailing-cli --features fake-endpoints \
//!     --test bench_scan -- --ignored --nocapture
//! ```
//!
//! The fake Gmail runs in a **separate process** (this test binary started again in child mode, see
//! [`fake_gmail_child`]) in `GenMode::Fast` with `ByeTooMany { over: 15 }`, so neither its memory nor its CPU is
//! counted in the scanning process. The scanning process is the real `whosmailing scan --json` (`--fake-gmail`).
//!
//! What is measured:
//! - **P5** `whosmailing scan --connections 8`, `durationMs` of its JSON (whole command: start sequence, scan,
//!   final state, checkpoint), `RUNS` runs on fresh copies of one signed-in database; the median is reported.
//! - **P6** the same with 1 and 4 connections, one run each.
//! - **P7** `peakRssBytes` of the same runs (the maximum over the P5 runs is the one gated).
//! - **P8 to P10** an in-process engine (same fake process): `RUNS` pairs of 1M scans, one without queries and one
//!   with a 2 Hz `query_level` loop on the live model (read lock included in the latency); the slowdown compares
//!   the medians. A 1M scan lasts about 2 s here, so the 2 Hz loop gives few samples: one more scan runs a stress
//!   loop (a query every 10 ms) and the P9 gate applies to the worse p95 of the two.
//! - **P11** an in-process scan cancelled at half, then resumed: time of `start_scan` (control connection,
//!   `load_model` of the half, plan, shuffle) before the first FETCH, and the chunks fetched twice, derived from
//!   the bytes (`bytes(run 1) + bytes(run 2) - bytes(full run)`, divided by the bytes of one chunk).
//!
//! - **I77** (spec 09 section 14): the same fake also accepts app passwords (`FakeConfig::app_passwords`), and a
//!   second template is signed in with `auth login --app-password-stdin` fed the fake's constant
//!   (`FAKE_APP_PASSWORD`). `METHOD_RUNS` pairs of `whosmailing scan --connections 6` (the product default), OAuth and
//!   app password alternated (the first of each pair alternates too), on fresh copies of each template; the medians
//!   are compared (target: within 15 %, recorded, not a gate). After every run the fake child is asked for its
//!   command log since the previous run (connection, verb and SASL mechanism only, never the SASL data): every
//!   connection of an app-password run must authenticate with `PLAIN` and be accepted the first time, and the
//!   overlap of the worker connections' authentications (how many are between their `AUTHENTICATE` and their next
//!   command at the same time) shows whether they serialize; a serialized gate allows at most 2, OAuth workers
//!   (never gated) give the reference of the same session.
//!
//! The result is written to `docs/bench/<date>-scan-<os>-<arch>.json`. A missed gate (P5 over 60 s, P7 at or over
//! 150 MB, P9 p95 over 400 ms) fails the test after the file is written. `cargo test` cannot pass the exit code 5
//! of `whosmailing bench --check` through (cargo exits 101 for any failed test binary), so a failure here is the gate.
//!
//! Knobs (environment): `WHOSMAILING_BENCH_SCAN_MESSAGES` (default 1,000,000), `WHOSMAILING_BENCH_SCAN_RUNS` (default 3),
//! `WHOSMAILING_BENCH_SCAN_ONLY=p5` (only P5 to P7), `WHOSMAILING_BENCH_SCAN_CONNECTIONS` (connections of P5, default 8),
//! `WHOSMAILING_BENCH_SCAN_ARGS` (extra `whosmailing scan` arguments, split on spaces, for profiling runs such as
//! `--chunk 1000`), `WHOSMAILING_BENCH_SCAN_NO_RECORD=1` (do not write `docs/bench/`), `WHOSMAILING_BENCH_SCAN_METHOD_RUNS`
//! (pairs of the I77 comparison, default 5; 0 skips it).

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use whosmailing_engine::{
    AccountRef, Engine, EngineConfig, FakeConnection, ScanOptions, ScanPhase, ScanStatus,
};
use whosmailing_model::{Model, Query, ReadFilter};

/// The environment variable that turns this test binary into the fake Gmail process; its value is the path of
/// the connection file to write.
const CHILD_ENV: &str = "WHOSMAILING_BENCH_SCAN_FAKE_OUT";
/// The one account of the fake.
const EMAIL: &str = "a@gmail.com";
/// Default number of messages.
const DEFAULT_MESSAGES: u32 = 1_000_000;
/// Default number of P5 runs.
const DEFAULT_RUNS: usize = 3;
/// Connections of P5.
const CONNECTIONS: u8 = 8;
/// Seed of the fake's layout.
const LAYOUT_SEED: u64 = 4_242;
/// Connections above which the fake answers `BYE Too many` (Gmail's limit).
const FAKE_MAX_CONNECTIONS: u32 = 15;
/// Period of the query loop (2 Hz, the UI's refresh is slower).
const QUERY_PERIOD: Duration = Duration::from_millis(500);
/// Pause between two queries of the stress loop of P9.
const STRESS_PERIOD: Duration = Duration::from_millis(10);
/// Worker threads of the in-process engine runtime: what the CLI uses on this machine (2 to 8).
const ENGINE_THREADS: usize = 8;
/// Longest a single scan may take before the bench gives up.
const SCAN_TIMEOUT: Duration = Duration::from_secs(600);

/// Gate of P5 (spec 04 section 13: target 30 s, gate 60 s).
const P5_GATE_MS: u64 = 60_000;
/// Target of P5.
const P5_TARGET_MS: u64 = 30_000;
/// Gate and target of P7: under 150 MB (decimal).
const P7_GATE_BYTES: u64 = 150_000_000;
/// Gate of P9 (target 200 ms).
const P9_GATE_MS: f64 = 400.0;
/// Target of P9.
const P9_TARGET_MS: f64 = 200.0;
/// Target of P10 (slowdown in percent).
const P10_TARGET_PCT: f64 = 10.0;
/// Target of P11 (time before the first FETCH of a resumed 1M scan).
const P11_TARGET_MS: f64 = 1_500.0;
/// Connections of the I77 comparison: the product default.
const METHOD_CONNECTIONS: u8 = 6;
/// Default pairs of the I77 comparison.
const DEFAULT_METHOD_RUNS: usize = 5;
/// I77: the app-password median within 15 % of the OAuth one (recorded, not a gate).
const I77_TARGET_PCT: f64 = 15.0;
/// What the parent writes to the child's stdin to get the command log since the last request.
const DUMP_REQUEST: &str = "dump";
/// The prefix of the child's answer (one JSON line on stdout; libtest may print `test ... ` before it on the
/// same line).
const LOG_MARK: &str = "bench-scan-log: ";

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

// ---------------------------------------------------------------------------------------------------------------
// The fake Gmail process
// ---------------------------------------------------------------------------------------------------------------

/// Child mode: when [`CHILD_ENV`] is set, serves a fake Gmail with `WHOSMAILING_BENCH_SCAN_MESSAGES` messages until
/// stdin closes, answering every [`DUMP_REQUEST`] line with the command log since the previous one. Without it,
/// does nothing (so that `--ignored` runs of the bench cost nothing here). The fake accepts OAuth and, since step
/// 9, the app password `FAKE_APP_PASSWORD` of the account (`AUTH=PLAIN` announced before login).
#[test]
#[ignore = "child process of the scan benchmark"]
fn fake_gmail_child() {
    use whosmailing_fake_imap::{
        FakeAccount, FakeConfig, FakeGmail, Fault, GenMode, Locale, MessageLayout, Profile,
    };
    let Some(out) = std::env::var_os(CHILD_ENV) else {
        return;
    };
    let messages = u32::try_from(env_u64(
        "WHOSMAILING_BENCH_SCAN_MESSAGES",
        u64::from(DEFAULT_MESSAGES),
    ))
    .expect("message count");
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async move {
        let built = Instant::now();
        let layout = MessageLayout::new(messages, messages + messages / 2 + 1)
            .seed(LAYOUT_SEED)
            .gen_mode(GenMode::Fast)
            .build();
        eprintln!(
            "fake-gmail child: {messages} messages built in {} ms",
            built.elapsed().as_millis()
        );
        let account = FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
            .with_scan_mailbox(Arc::new(layout));
        let fake = FakeGmail::start(
            FakeConfig::default()
                .locale(Locale::En)
                .app_passwords(true)
                .account(account),
        )
        .await
        .expect("start the fake Gmail");
        fake.set_faults(vec![Fault::ByeTooMany {
            over: FAKE_MAX_CONNECTIONS,
        }]);
        fake.write_connection_file(Path::new(&out))
            .expect("connection file");
        // Serve until the parent closes stdin (or dies); a `dump` line asks for the log since the last one.
        let (tx, rx) = mpsc::channel::<()>();
        let reader = std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if line.trim() == DUMP_REQUEST && tx.send(()).is_err() {
                    break;
                }
            }
        });
        let (mut seen_commands, mut seen_plain) = (0usize, 0usize);
        loop {
            match rx.try_recv() {
                Ok(()) => {
                    let commands = fake.commands();
                    let new: Vec<Value> = commands
                        .iter()
                        .skip(seen_commands)
                        .map(|c| json!([c.conn, c.verb, mechanism_of(&c.verb, &c.line)]))
                        .collect();
                    seen_commands = commands.len();
                    let plain = fake.plain_attempts();
                    let fresh = plain.get(seen_plain..).unwrap_or_default();
                    let accepted = fresh
                        .iter()
                        .filter(|a| a.outcome == whosmailing_fake_imap::AuthOutcome::Accepted)
                        .count();
                    seen_plain = plain.len();
                    println!(
                        "{LOG_MARK}{}",
                        json!({
                            "commands": new,
                            "plainAccepted": accepted,
                            "plainOther": fresh.len() - accepted,
                        })
                    );
                    let _ = std::io::stdout().flush();
                }
                Err(mpsc::TryRecvError::Empty) => {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
        let _ = reader.join();
        fake.shutdown().await;
    });
}

/// The SASL mechanism of a logged `AUTHENTICATE` line (`PLAIN`, `XOAUTH2`, else `other`); empty for any other
/// verb. Only the mechanism word is kept: the SASL data is elided by the fake and never read here.
fn mechanism_of(verb: &str, line: &str) -> &'static str {
    if verb != "AUTHENTICATE" {
        return "";
    }
    let word = line
        .split_whitespace()
        .skip_while(|w| !w.eq_ignore_ascii_case("AUTHENTICATE"))
        .nth(1)
        .unwrap_or_default();
    if word.eq_ignore_ascii_case("PLAIN") {
        "PLAIN"
    } else if word.eq_ignore_ascii_case("XOAUTH2") {
        "XOAUTH2"
    } else {
        "other"
    }
}

/// The fake Gmail child; killed on drop.
struct FakeProcess {
    child: Child,
    /// Its stdout, where the answers to [`FakeProcess::dump`] arrive.
    out: BufReader<ChildStdout>,
}

impl FakeProcess {
    fn start(conn: &Path, messages: u32) -> FakeProcess {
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
            .env("WHOSMAILING_BENCH_SCAN_MESSAGES", messages.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn the fake Gmail process");
        let mut child = child;
        let out = BufReader::new(child.stdout.take().expect("piped stdout"));
        let deadline = Instant::now() + Duration::from_secs(120);
        while !conn.exists() {
            assert!(
                Instant::now() < deadline,
                "the fake Gmail did not start in time"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        FakeProcess { child, out }
    }

    /// The commands the fake logged since the previous call (`(connection, verb, mechanism)`), and its accepted
    /// and other `AUTHENTICATE PLAIN` attempts over the same span.
    fn dump(&mut self) -> WireLog {
        let stdin = self.child.stdin.as_mut().expect("the child's stdin");
        writeln!(stdin, "{DUMP_REQUEST}").expect("ask the fake for its log");
        stdin.flush().expect("flush the request");
        let mut line = String::new();
        loop {
            line.clear();
            let n = self
                .out
                .read_line(&mut line)
                .expect("read the fake's answer");
            assert!(n > 0, "the fake closed its stdout");
            if let Some((_, rest)) = line.split_once(LOG_MARK) {
                let v: Value = serde_json::from_str(rest.trim()).expect("the fake's log JSON");
                let commands = v["commands"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|c| {
                                (
                                    u32::try_from(c[0].as_u64().unwrap_or(0)).unwrap_or(0),
                                    c[1].as_str().unwrap_or_default().to_owned(),
                                    c[2].as_str().unwrap_or_default().to_owned(),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                return WireLog {
                    commands,
                    plain_accepted: v["plainAccepted"].as_u64().unwrap_or(0),
                    plain_other: v["plainOther"].as_u64().unwrap_or(u64::MAX),
                };
            }
        }
    }
}

/// What the fake logged over one span.
struct WireLog {
    commands: Vec<(u32, String, String)>,
    plain_accepted: u64,
    plain_other: u64,
}

/// What the log of one scan says about its connections.
struct WireFacts {
    /// Connections that sent anything.
    connections: usize,
    /// Connections that fetched (the workers).
    workers: usize,
    /// `AUTHENTICATE` lines by mechanism.
    mechanisms: BTreeMap<String, usize>,
    /// The most worker connections between their `AUTHENTICATE` and their next command at the same time.
    max_overlap: usize,
    /// Worker `AUTHENTICATE`s received before the first command a worker sent after its own.
    auth_burst: usize,
}

/// Reads the connections of one scan out of its log.
fn wire_facts(log: &WireLog) -> WireFacts {
    let cmds = &log.commands;
    let connections: BTreeSet<u32> = cmds.iter().map(|c| c.0).collect();
    let workers: BTreeSet<u32> = cmds
        .iter()
        .filter(|c| c.1 == "UID FETCH")
        .map(|c| c.0)
        .collect();
    let mut mechanisms: BTreeMap<String, usize> = BTreeMap::new();
    for c in cmds.iter().filter(|c| c.1 == "AUTHENTICATE") {
        *mechanisms.entry(c.2.clone()).or_default() += 1;
    }
    // For each worker: the index of its AUTHENTICATE and of its next command.
    let spans: Vec<(usize, usize)> = workers
        .iter()
        .filter_map(|&w| {
            let a = cmds
                .iter()
                .position(|c| c.0 == w && c.1 == "AUTHENTICATE")?;
            let n = cmds
                .iter()
                .enumerate()
                .skip(a + 1)
                .find(|(_, c)| c.0 == w)
                .map_or(cmds.len(), |(i, _)| i);
            Some((a, n))
        })
        .collect();
    let max_overlap = spans
        .iter()
        .map(|&(a, n)| spans.iter().filter(|&&(b, _)| a <= b && b < n).count())
        .max()
        .unwrap_or(0);
    let first_after = spans.iter().map(|s| s.1).min().unwrap_or(0);
    let auth_burst = spans.iter().filter(|s| s.0 < first_after).count();
    WireFacts {
        connections: connections.len(),
        workers: workers.len(),
        mechanisms,
        max_overlap,
        auth_burst,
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
    /// The same account signed in with the app password.
    template_app: PathBuf,
}

impl Paths {
    fn new() -> Paths {
        // Under target/ (same drive as the build), not the system temp: the database files are about 200 MB.
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        std::fs::create_dir_all(&base).expect("target dir");
        let tmp = tempfile::Builder::new()
            .prefix("bench-scan-")
            .tempdir_in(&base)
            .expect("tempdir");
        let dir = tmp.path().join("dir with space");
        std::fs::create_dir_all(&dir).expect("create dir");
        Paths {
            conn: dir.join("fake gmail.json"),
            template: dir.join("signed in.db"),
            template_app: dir.join("signed in with an app password.db"),
            dir,
            _tmp: tmp,
        }
    }

    fn credentials_dir(&self) -> PathBuf {
        let mut name = self.conn.as_os_str().to_owned();
        name.push(".credentials");
        PathBuf::from(name)
    }

    /// A fresh copy of the signed-in database.
    fn fresh_db(&self, name: &str) -> PathBuf {
        self.fresh_copy(&self.template, name)
    }

    /// A fresh copy of `template`.
    fn fresh_copy(&self, template: &Path, name: &str) -> PathBuf {
        let db = self.dir.join(name);
        remove_db(&db);
        std::fs::copy(template, &db).expect("copy the template database");
        db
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

/// `auth login` into the template database, playing the browser; then a checkpoint so that copying the main
/// file alone copies everything.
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
    let mut store =
        whosmailing_store::Store::open_existing(&paths.template).expect("open the template");
    store.checkpoint().expect("checkpoint the template");
}

/// `auth login --app-password-stdin` into the app-password template, fed the fake's constant through a pipe
/// (never an argument, never the environment); then a checkpoint.
fn login_app_password(paths: &Paths) {
    let mut child = whosmailing(
        paths,
        &paths.template_app,
        &[
            "auth",
            "login",
            "--email",
            EMAIL,
            "--app-password-stdin",
            "--json",
        ],
    )
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .expect("spawn auth login --app-password-stdin");
    {
        let mut stdin = child.stdin.take().expect("piped stdin");
        writeln!(stdin, "{}", whosmailing_fake_imap::FAKE_APP_PASSWORD).expect("feed the password");
    }
    let out = child.wait_with_output().expect("wait for auth login");
    assert!(
        out.status.success(),
        "auth login --app-password-stdin failed ({:?}): {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(&out.stdout).expect("login JSON");
    assert_eq!(v["account"]["method"], "appPassword", "{v}");
    let mut store =
        whosmailing_store::Store::open_existing(&paths.template_app).expect("open the template");
    store.checkpoint().expect("checkpoint the template");
}

/// One `whosmailing scan` run: the JSON document it printed, and the wall time seen from here.
struct CliRun {
    connections: u8,
    duration_ms: u64,
    wall_ms: u64,
    peak_rss_bytes: u64,
    messages: u64,
    bytes: u64,
}

fn cli_scan(paths: &Paths, connections: u8, run: usize, messages: u32) -> CliRun {
    cli_scan_from(paths, &paths.template, "", connections, run, messages)
}

/// [`cli_scan`] on a copy of `template`; `label` names the run in the output.
fn cli_scan_from(
    paths: &Paths,
    template: &Path,
    label: &str,
    connections: u8,
    run: usize,
    messages: u32,
) -> CliRun {
    let db = paths.fresh_copy(template, &format!("run {label}{connections}-{run}.db"));
    let conns = connections.to_string();
    let seed = (run as u64 + 1).to_string();
    let extra = std::env::var("WHOSMAILING_BENCH_SCAN_ARGS").unwrap_or_default();
    let started = Instant::now();
    let out = whosmailing(
        paths,
        &db,
        &[
            "scan",
            "--connections",
            &conns,
            "--seed",
            &seed,
            "--json",
            "--no-progress",
        ],
    )
    .args(extra.split_whitespace())
    .stdin(Stdio::null())
    .output()
    .expect("spawn whosmailing scan");
    let wall_ms = millis(started.elapsed());
    assert!(
        out.status.success(),
        "scan failed ({:?}): {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(&out.stdout).expect("scan JSON");
    assert_eq!(v["report"]["status"]["phase"], "done", "{v}");
    let done = v["report"]["status"]["messagesDone"].as_u64().unwrap_or(0);
    assert_eq!(done, u64::from(messages), "{v}");
    let r = CliRun {
        connections,
        duration_ms: v["durationMs"].as_u64().expect("durationMs"),
        wall_ms,
        peak_rss_bytes: v["peakRssBytes"].as_u64().unwrap_or(0),
        messages: done,
        bytes: v["report"]["status"]["bytesDownloaded"]
            .as_u64()
            .unwrap_or(0),
    };
    remove_db(&db);
    println!(
        "scan {label} {} conn  run {}: {} ms (wall {} ms), {:.0} msg/s, {:.1} MB/s, peak RSS {:.1} MB",
        r.connections,
        run + 1,
        r.duration_ms,
        r.wall_ms,
        rate(r.messages, r.duration_ms),
        rate(r.bytes, r.duration_ms) / 1e6,
        r.peak_rss_bytes as f64 / 1e6
    );
    r
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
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

fn cli_runs_json(runs: &[CliRun]) -> Value {
    Value::Array(
        runs.iter()
            .map(|r| {
                json!({
                    "connections": r.connections,
                    "durationMs": r.duration_ms,
                    "wallMs": r.wall_ms,
                    "msgsPerSec": rate(r.messages, r.duration_ms).round(),
                    "mbPerSec": (rate(r.bytes, r.duration_ms) / 1e4).round() / 100.0,
                    "peakRssBytes": r.peak_rss_bytes,
                    "bytesDownloaded": r.bytes,
                })
            })
            .collect(),
    )
}

// ---------------------------------------------------------------------------------------------------------------
// The in-process side (P8 to P11)
// ---------------------------------------------------------------------------------------------------------------

fn engine_for(paths: &Paths, db: &Path) -> Engine {
    let conn = FakeConnection::from_file(&paths.conn).expect("read the connection file");
    Engine::new(EngineConfig::fake(
        &conn,
        &paths.credentials_dir(),
        db.to_path_buf(),
    ))
}

fn engine_opts(seed: u64) -> ScanOptions {
    ScanOptions {
        connections: CONNECTIONS,
        seed: Some(seed),
        ..ScanOptions::default()
    }
}

/// The query shapes of the loop, in turn: the first screen (domain level, 200 tiles), a search, unread only.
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

/// Queries the live model, pausing `period` between two queries, until `stop`; returns the latencies (read lock
/// included).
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
    l.get(idx).copied().unwrap_or_default().as_secs_f64() * 1_000.0
}

struct EngineRun {
    /// `start_scan` call to its return (start sequence).
    start_ms: f64,
    /// `start_scan` return to the first chunk committed by this run.
    first_commit_ms: f64,
    /// `start_scan` call to the end of `wait`.
    total_ms: f64,
    status: ScanStatus,
    queries: Vec<Duration>,
}

/// One in-process scan, with a query loop of that period when `queries` is set; `cancel_at` cancels it once that
/// many messages are committed.
async fn engine_scan(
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
    let start_ms = started.elapsed().as_secs_f64() * 1_000.0;
    let stop = Arc::new(AtomicBool::new(false));
    let reader = queries.map(|period| query_loop(handle.model(), Arc::clone(&stop), period));
    // A resumed scan starts with the rows of its done chunks: wait for the first chunk of this run.
    let initial = handle.status().messages_done;
    let t = Instant::now();
    while handle.status().messages_done == initial && !is_terminal(handle.status().phase) {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let first_commit_ms = t.elapsed().as_secs_f64() * 1_000.0;
    if let Some(at) = cancel_at {
        while handle.status().messages_done < at && !is_terminal(handle.status().phase) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        handle.cancel();
    }
    let report = tokio::time::timeout(SCAN_TIMEOUT, handle.wait())
        .await
        .expect("the scan ended in time")
        .expect("the scan did not fail");
    let total_ms = started.elapsed().as_secs_f64() * 1_000.0;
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

fn is_terminal(phase: ScanPhase) -> bool {
    matches!(
        phase,
        ScanPhase::Done | ScanPhase::Stopped | ScanPhase::Failed
    )
}

// ---------------------------------------------------------------------------------------------------------------
// The bench
// ---------------------------------------------------------------------------------------------------------------

/// `YYYY-MM-DD` of today: the local date of `date +%Y-%m-%d`, the convention of the Makefile's `BENCH_DATE` (the
/// standard library has no time zone), else the UTC date when `date` is missing (a plain PowerShell `cargo test`).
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
#[ignore = "1M-message scan benchmark (minutes, release): make bench-scan"]
fn bench_scan() {
    let messages = u32::try_from(env_u64(
        "WHOSMAILING_BENCH_SCAN_MESSAGES",
        u64::from(DEFAULT_MESSAGES),
    ))
    .expect("message count");
    let runs = usize::try_from(env_u64("WHOSMAILING_BENCH_SCAN_RUNS", DEFAULT_RUNS as u64))
        .unwrap_or(DEFAULT_RUNS)
        .max(1);
    let only_p5 = std::env::var("WHOSMAILING_BENCH_SCAN_ONLY").is_ok_and(|v| v == "p5");
    let record = std::env::var_os("WHOSMAILING_BENCH_SCAN_NO_RECORD").is_none();

    let p5_connections = u8::try_from(env_u64(
        "WHOSMAILING_BENCH_SCAN_CONNECTIONS",
        u64::from(CONNECTIONS),
    ))
    .unwrap_or(CONNECTIONS);

    let method_runs = usize::try_from(env_u64(
        "WHOSMAILING_BENCH_SCAN_METHOD_RUNS",
        DEFAULT_METHOD_RUNS as u64,
    ))
    .unwrap_or(DEFAULT_METHOD_RUNS);

    let date = today();
    let paths = Paths::new();
    let mut fake = FakeProcess::start(&paths.conn, messages);
    login(&paths);

    // P5 and P7: 8 connections, `runs` runs.
    let p5: Vec<CliRun> = (0..runs)
        .map(|run| cli_scan(&paths, p5_connections, run, messages))
        .collect();
    let p5_ms = median(p5.iter().map(|r| r.duration_ms).collect());
    let p5_min = p5.iter().map(|r| r.duration_ms).min().unwrap_or(0);
    let p5_max = p5.iter().map(|r| r.duration_ms).max().unwrap_or(0);
    let p7_bytes = p5.iter().map(|r| r.peak_rss_bytes).max().unwrap_or(0);

    // P6: 1 and 4 connections.
    let p6: Vec<CliRun> = if only_p5 {
        Vec::new()
    } else {
        [1u8, 4]
            .iter()
            .map(|&c| cli_scan(&paths, c, 0, messages))
            .collect()
    };

    // I77: OAuth and app password, alternated, same fake, 6 connections.
    let mut methods: Vec<(&'static str, CliRun, WireFacts, WireLog)> = Vec::new();
    if method_runs > 0 {
        login_app_password(&paths);
        let _ = fake.dump();
        for pair in 0..method_runs {
            let order: [&'static str; 2] = if pair % 2 == 0 {
                ["oauth", "appPassword"]
            } else {
                ["appPassword", "oauth"]
            };
            for method in order {
                let template = if method == "oauth" {
                    &paths.template
                } else {
                    &paths.template_app
                };
                let r = cli_scan_from(&paths, template, method, METHOD_CONNECTIONS, pair, messages);
                let log = fake.dump();
                let facts = wire_facts(&log);
                println!(
                    "      {method}: {} connections ({} workers), AUTHENTICATE {:?}, worker authentications overlapping at most {}, {} before the first worker's next command",
                    facts.connections,
                    facts.workers,
                    facts.mechanisms,
                    facts.max_overlap,
                    facts.auth_burst
                );
                methods.push((method, r, facts, log));
            }
        }
    }

    // P8 to P11, in process.
    let live = (!only_p5).then(|| {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(ENGINE_THREADS)
            .enable_all()
            .build()
            .expect("runtime");
        rt.block_on(async {
            let once = |name: &'static str, queries: Option<Duration>| {
                let db = paths.fresh_db(name);
                let engine = engine_for(&paths, &db);
                async move {
                    let run = engine_scan(&engine, engine_opts(1), queries, None).await;
                    remove_db(&db);
                    run
                }
            };
            // Alternated, so that a drift of the machine load touches both sides alike.
            let mut quiet = Vec::new();
            let mut busy = Vec::new();
            for _ in 0..runs {
                quiet.push(once("quiet.db", None).await);
                busy.push(once("busy.db", Some(QUERY_PERIOD)).await);
            }
            let stress = once("stress.db", Some(STRESS_PERIOD)).await;
            // P11: cancel at half, resume with a new engine (a new process would do the same).
            let half_db = paths.fresh_db("half.db");
            let first = engine_scan(
                &engine_for(&paths, &half_db),
                engine_opts(2),
                None,
                Some(u64::from(messages / 2)),
            )
            .await;
            let resumed =
                engine_scan(&engine_for(&paths, &half_db), engine_opts(3), None, None).await;
            remove_db(&half_db);
            (quiet, busy, stress, first, resumed)
        })
    });

    let mut report = json!({
        "bench": "scan",
        "spec": "docs/specs/04-scan.md section 13",
        "command": "make bench-scan",
        "date": date,
        "machine": machine(),
        "messages": messages,
        "connections": p5_connections,
        "fake": "separate process, GenMode::Fast, loopback TLS, ByeTooMany over 15",
        "durationMs": p5_ms,
        "durationMsMin": p5_min,
        "durationMsMax": p5_max,
        "msgsPerSec": rate(u64::from(messages), p5_ms).round(),
        "mbPerSec": p5.first().map_or(0.0, |r| (rate(r.bytes, p5_ms) / 1e4).round() / 100.0),
        "peakRssBytes": p7_bytes,
        "runs": cli_runs_json(&p5),
        "p6": cli_runs_json(&p6),
    });
    let mut missed: Vec<String> = Vec::new();
    if p5_ms > P5_GATE_MS {
        missed.push(format!("P5 {p5_ms} ms > gate {P5_GATE_MS} ms"));
    }
    if p7_bytes >= P7_GATE_BYTES {
        missed.push(format!("P7 {p7_bytes} B >= gate {P7_GATE_BYTES} B"));
    }
    let mut targets = json!({
        "p5_le_30s": p5_ms <= P5_TARGET_MS,
        "p5_gate_le_60s": p5_ms <= P5_GATE_MS,
        "p7_lt_150mb": p7_bytes < P7_GATE_BYTES,
    });
    println!(
        "P5: median {p5_ms} ms over {runs} runs (min {p5_min}, max {p5_max}), {:.0} msg/s",
        rate(u64::from(messages), p5_ms)
    );
    println!("P7: peak RSS {:.1} MB", p7_bytes as f64 / 1e6);

    if let Some((quiet, busy, stress, first, resumed)) = &live {
        let slow_queries: Vec<Duration> = busy.iter().flat_map(|r| r.queries.clone()).collect();
        let p95_2hz = percentile_ms(&slow_queries, 95);
        let p95_stress = percentile_ms(&stress.queries, 95);
        let p95 = p95_2hz.max(p95_stress);
        let ms = |runs: &[EngineRun], f: fn(&EngineRun) -> f64| {
            median(runs.iter().map(|r| f(r).round() as u64).collect()) as f64
        };
        let quiet_ms = ms(quiet, |r| r.total_ms);
        let busy_ms = ms(busy, |r| r.total_ms);
        let slowdown = (busy_ms / quiet_ms - 1.0) * 100.0;
        let start_ms = ms(busy, |r| r.start_ms);
        let first_commit_ms = ms(busy, |r| r.first_commit_ms);
        let reference = &quiet[0];
        let full_bytes = reference.status.bytes_downloaded;
        let chunk_bytes = full_bytes as f64 / f64::from(reference.status.chunks_total.max(1));
        let extra = (first.status.bytes_downloaded + resumed.status.bytes_downloaded) as f64
            - full_bytes as f64;
        let refetched = (extra / chunk_bytes).max(0.0);
        assert_eq!(resumed.status.phase, ScanPhase::Done);
        assert!(resumed.status.resumed);
        println!(
            "P8: start sequence {start_ms:.0} ms, first chunk committed {first_commit_ms:.0} ms after it (medians)"
        );
        println!(
            "P9: {} queries at 2 Hz: p50 {:.1} ms, p95 {p95_2hz:.1} ms, max {:.1} ms; stress loop {} queries: p50 {:.1} ms, p95 {p95_stress:.1} ms, max {:.1} ms",
            slow_queries.len(),
            percentile_ms(&slow_queries, 50),
            percentile_ms(&slow_queries, 100),
            stress.queries.len(),
            percentile_ms(&stress.queries, 50),
            percentile_ms(&stress.queries, 100),
        );
        println!(
            "P10: in-process scan, median of {runs}: {quiet_ms:.0} ms without queries, {busy_ms:.0} ms with them ({slowdown:+.1} %); stress run {:.0} ms",
            stress.total_ms
        );
        println!(
            "P11: resume of a scan cancelled at {} messages: start sequence {:.0} ms, first chunk {:.0} ms later, about {refetched:.1} chunks fetched twice",
            first.status.messages_done, resumed.start_ms, resumed.first_commit_ms
        );
        if p95 > P9_GATE_MS {
            missed.push(format!("P9 p95 {p95:.1} ms > gate {P9_GATE_MS} ms"));
        }
        let tenth = |v: f64| (v * 10.0).round() / 10.0;
        report["p8"] = json!({
            "startSequenceMs": start_ms,
            "firstChunkAfterStartMs": first_commit_ms,
        });
        report["queryP95Ms"] = json!(tenth(p95));
        report["p9"] = json!({
            "shapes": "domain level limit 200; search \"mail\"; unread only (in turn)",
            "loop2Hz": {
                "queries": slow_queries.len(),
                "p50Ms": tenth(percentile_ms(&slow_queries, 50)),
                "p95Ms": tenth(p95_2hz),
                "maxMs": tenth(percentile_ms(&slow_queries, 100)),
            },
            "stressEvery10ms": {
                "queries": stress.queries.len(),
                "p50Ms": tenth(percentile_ms(&stress.queries, 50)),
                "p95Ms": tenth(p95_stress),
                "maxMs": tenth(percentile_ms(&stress.queries, 100)),
                "scanMs": stress.total_ms.round(),
            },
        });
        report["p10"] = json!({
            "runs": runs,
            "quietMs": quiet_ms,
            "withQueriesMs": busy_ms,
            "quietRunsMs": quiet.iter().map(|r| r.total_ms.round()).collect::<Vec<_>>(),
            "withQueriesRunsMs": busy.iter().map(|r| r.total_ms.round()).collect::<Vec<_>>(),
            "slowdownPct": tenth(slowdown),
        });
        report["p11"] = json!({
            "cancelledAtMessages": first.status.messages_done,
            "resumeStartSequenceMs": resumed.start_ms.round(),
            "firstChunkAfterStartMs": resumed.first_commit_ms.round(),
            "chunksFetchedTwice": (refetched * 10.0).round() / 10.0,
            "connections": CONNECTIONS,
        });
        targets["p8_first_chunk_le_2s"] = json!(first_commit_ms <= 2_000.0);
        targets["p9_p95_le_200ms"] = json!(p95 <= P9_TARGET_MS);
        targets["p9_gate_le_400ms"] = json!(p95 <= P9_GATE_MS);
        targets["p10_le_10pct"] = json!(slowdown <= P10_TARGET_PCT);
        targets["p11_le_1_5s"] = json!(resumed.start_ms <= P11_TARGET_MS);
        targets["p11_refetch_le_connections"] = json!(refetched <= f64::from(CONNECTIONS) + 0.5);
    }
    if !methods.is_empty() {
        let of = |m: &str| -> Vec<&(&'static str, CliRun, WireFacts, WireLog)> {
            methods.iter().filter(|x| x.0 == m).collect()
        };
        let (oauth, app) = (of("oauth"), of("appPassword"));
        let median_of =
            |v: &[&(&'static str, CliRun, WireFacts, WireLog)],
             f: fn(&(&'static str, CliRun, WireFacts, WireLog)) -> u64| {
                median(v.iter().map(|x| f(x)).collect())
            };
        let oauth_ms = median_of(&oauth, |x| x.1.duration_ms);
        let app_ms = median_of(&app, |x| x.1.duration_ms);
        let delta_pct = (app_ms as f64 / oauth_ms.max(1) as f64 - 1.0) * 100.0;
        let oauth_overlap = median_of(&oauth, |x| x.2.max_overlap as u64);
        let app_overlap = median_of(&app, |x| x.2.max_overlap as u64);
        // Correctness of the comparison: each run used its method only, every PLAIN accepted the first time.
        for (m, r, f, log) in &methods {
            let plain = f.mechanisms.get("PLAIN").copied().unwrap_or(0);
            let xoauth = f.mechanisms.get("XOAUTH2").copied().unwrap_or(0);
            let ok = if *m == "oauth" {
                plain == 0 && xoauth == f.connections && log.plain_accepted == 0
            } else {
                xoauth == 0
                    && plain == f.connections
                    && log.plain_accepted == plain as u64
                    && log.plain_other == 0
            };
            if !ok || f.workers != usize::from(r.connections) {
                missed.push(format!(
                    "I77 {m}: the log does not show one accepted authentication of that method per connection ({} connections, {} workers, {:?}, PLAIN accepted {}, other {})",
                    f.connections, f.workers, f.mechanisms, log.plain_accepted, log.plain_other
                ));
            }
        }
        // A gate that serializes never lets more than 2 worker authentications overlap, so one app-password run
        // above 2 proves they start together; none above 2 while OAuth (never gated) shows more suggests a
        // serialization; neither above 2 says nothing on this machine.
        let oauth_max = oauth.iter().map(|x| x.2.max_overlap).max().unwrap_or(0);
        let app_max = app.iter().map(|x| x.2.max_overlap).max().unwrap_or(0);
        let verdict = if app_max > 2 {
            "concurrent"
        } else if oauth_max > 2 {
            "serialized"
        } else {
            "inconclusive"
        };
        println!(
            "I77: {METHOD_CONNECTIONS} connections, {} pairs: OAuth median {oauth_ms} ms, app password median {app_ms} ms ({delta_pct:+.1} %); worker authentications overlapping (median of the runs' maximum): OAuth {oauth_overlap}, app password {app_overlap}; largest OAuth {oauth_max}, app password {app_max} ({verdict})",
            oauth.len()
        );
        let side = |v: &[&(&'static str, CliRun, WireFacts, WireLog)], ms: u64| {
            json!({
                "medianMs": ms,
                "minMs": v.iter().map(|x| x.1.duration_ms).min(),
                "maxMs": v.iter().map(|x| x.1.duration_ms).max(),
                "peakRssBytes": v.iter().map(|x| x.1.peak_rss_bytes).max(),
                "runs": v.iter().map(|x| json!({
                    "durationMs": x.1.duration_ms,
                    "wallMs": x.1.wall_ms,
                    "peakRssBytes": x.1.peak_rss_bytes,
                    "bytesDownloaded": x.1.bytes,
                    "connectionsOpened": x.2.connections,
                    "workers": x.2.workers,
                    "authenticate": x.2.mechanisms,
                    "workerAuthMaxOverlap": x.2.max_overlap,
                    "workerAuthBurst": x.2.auth_burst,
                })).collect::<Vec<_>>(),
            })
        };
        report["authMethods"] = json!({
            "spec": "docs/specs/09-app-password.md I77 and section 14",
            "connections": METHOD_CONNECTIONS,
            "pairs": oauth.len(),
            "order": "alternated, and the first of each pair alternates",
            "oauth": side(&oauth, oauth_ms),
            "appPassword": side(&app, app_ms),
            "appPasswordVsOauthPct": (delta_pct * 10.0).round() / 10.0,
            "targetPct": I77_TARGET_PCT,
            "workerAuthMaxOverlapMedian": { "oauth": oauth_overlap, "appPassword": app_overlap },
            "workerAuthMaxOverlapMax": { "oauth": oauth_max, "appPassword": app_max },
            "workerStart": verdict,
            "how": "from the fake's command log of each run (connection, verb, SASL mechanism; never the SASL data): a worker is a connection that fetched; its authentication spans its AUTHENTICATE to its next command; the overlap is the most worker authentications in progress at once (a gate that serializes allows at most 2: the next AUTHENTICATE and the previous connection's next command both follow the same OK); one app-password run above 2 proves a concurrent start (workerStart: concurrent); OAuth workers are never gated and give the reference",
        });
        targets["i77_app_password_within_15pct"] = json!(delta_pct <= I77_TARGET_PCT);
        targets["i77_workers_not_serialized"] = json!(verdict == "concurrent");
    }
    report["targets"] = targets;
    report["missedGates"] = json!(missed);

    let text = serde_json::to_string_pretty(&report).expect("report JSON") + "\n";
    println!("{text}");
    if record {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/bench");
        let file = dir.join(format!(
            "{date}-scan-{}-{}.json",
            std::env::consts::OS,
            std::env::consts::ARCH
        ));
        std::fs::write(&file, text).expect("write the bench file");
        println!("recorded {}", file.display());
    }
    assert!(missed.is_empty(), "gated targets missed: {missed:?}");
}
