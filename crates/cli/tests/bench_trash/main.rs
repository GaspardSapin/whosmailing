//! `make bench-trash`: the benchmark of the Trash move, spec `docs/specs/07-trash.md` section 13 (B1 to B12, B14 and B15),
//! on 1,000,000 fake messages. Ignored by default; run it in release with nothing else building:
//!
//! ```sh
//! CARGO_TARGET_DIR=target/bench-trash cargo test --release -p whosmailing-cli --features fake-endpoints \
//!     --test bench_trash -- --ignored --nocapture
//! ```
//!
//! The fake Gmail runs in a **separate process** (this test binary started again in child mode, see
//! [`fake_gmail_child`]) in `GenMode::Fast`, trash move mode on, fixed tokens, `ByeTooMany { over: 15 }`, so neither
//! its memory nor its CPU is counted. A real move changes the fake (the messages go to its Trash), so **every real
//! move gets a new fake process** built from the same seed (same UIDs, same `UIDVALIDITY`), signed in again on a
//! throwaway database; the planned database is copied fresh for each run. When it stops, the child runs the fake's
//! oracles (`assert_read_only` for the phase without a move, `assert_trash_moves_only` with the planned UIDs for a
//! phase with moves, `assert_no_password_login`) and prints one line of counts (moves, UIDs moved, `SELECT`s, Trash
//! size) that the parent checks.
//!
//! The node: the fake's largest domain holds about 3 % of the mail, so no domain reaches the 100,000 cap. The bench
//! looks at every node of the `label`, `year` and `domain` levels, with the read filter off and on `read`, counts
//! the rows a plan would keep (the rules of `freeze`), and plans the node with the most rows at or under 100,000.
//!
//! What is measured:
//! - **B1** `freeze` is crate-private and `crates/engine` has no bench target: the same work through the public
//!   API (`Model::select_rows` + `node_detail` + one walk with the D10 protections and a ten-row heap) on a loaded
//!   1M model, median of 5; its count must equal the engine's plan. Also the engine's own `trash_plan` end to
//!   end, with a loaded and with a reused model.
//! - **B2, B12** `Store::create_trash_plan` of the batch's items, `digest_batch` over the run's own vector and
//!   `Store::trash_move_digest`, on copies of the planned 1M database.
//! - **B4, B11** a dry run in process (verification only) and `whosmailing trash apply --json` without a code
//!   (end to end, model loaded); the phase's fake must stay read-only (no `SELECT`, no `UID MOVE`).
//! - **B5, B7** `whosmailing trash apply --confirm CODE --json` (`CliConfirm`, instant): `durationMs` and
//!   `peakRssBytes`, `RUNS` runs.
//! - **B5 split, B8, second verification** an in-process real move with an instant `ScriptedConfirmer` whose hook
//!   timestamps the question, a status poll every millisecond (stage changes) and a `query_level` stress loop
//!   (every 10 ms) on the live model.
//! - **B6** the local removal through the public API on a copy of the planned database: per 500-UID slice
//!   `Store::trash_move_apply_moved`, then the model part of `record_moved` (tombstones, the 5 % compaction rule)
//!   timed as the write-lock hold.
//! - **B9** a `whosmailing trash apply --confirm` killed in the middle of its moves, then the same batch resumed in
//!   process by a new engine: call to the first `UID MOVE` (stage `moving`).
//! - **B10** a plan of a one-message node on a reused model.
//! - **B14** (amendment of 2026-12-22) a fake whose view of All Mail lags 3 s behind a move (`Fault::ViewDelay`, set in the
//!   child by `WHOSMAILING_BENCH_TRASH_VIEW_DELAY_MS`), a plan of about 2,000 messages, a real move through the engine with the
//!   default observation waits: every item moved, none failed, one `UID MOVE` per slice, at most 10 s of waiting per slice,
//!   the slices one after the other.
//! - **B15** a rerun that only observes: a copy of the planned database in the state of the first real use (batch aborted,
//!   every item failed, every row local) against a fake that already holds the batch in the Trash; `whosmailing trash
//!   apply --confirm` records every item moved, sends nothing, at most 10 s (target 5 s).
//!
//! B3 is `cargo bench -p whosmailing-imap --bench trash`; B13 is the shell's (`render_text`): both are listed
//! under `notMeasuredHere`.
//!
//! The result is written to `docs/bench/<date>-trash-<os>-<arch>.json`. A missed gate (B1 over 300 ms, B2 over
//! 2 s, B4 over 8 s, B5 over 48 s, B6 over 5 s, B7 at or over 150 MB, B8 p95 over 400 ms, B9 over 6 s, B15 over 10 s, B14 over 10 s of waiting per slice), a wrong count
//! or a failed oracle fails the test after the file is written (cargo exits 101, like `bench-scan`).
//!
//! Knobs (environment): `WHOSMAILING_BENCH_TRASH_MESSAGES` (default 1,000,000), `WHOSMAILING_BENCH_TRASH_RUNS` (CLI moves,
//! default 1), `WHOSMAILING_BENCH_TRASH_NO_RECORD=1` (do not write `docs/bench/`).
//!
//! Built only with the cargo feature `fake-endpoints` (the file is empty without it).

#![cfg(feature = "fake-endpoints")]

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use whosmailing_bridge as wire;
use whosmailing_engine::{
    AccountRef, ApplyOptions, Engine, EngineConfig, FakeConnection, PlanOptions, ScanPhase,
    ScanReport, ScriptedConfirmer,
};
use whosmailing_fake_imap::{FakeAccount, FakeConfig, Locale, MessageLayout, Profile};
use whosmailing_model::{self as m, Flags, Model};
use whosmailing_store::{
    BatchState, DigestRecord, DigestSample, ItemState, Store, TrashMoveItem, digest_batch,
    digest_to_hex,
};

/// The environment variable that turns this test binary into the fake Gmail process; its value is the path of
/// the connection file to write.
const CHILD_ENV: &str = "WHOSMAILING_BENCH_TRASH_FAKE_OUT";
/// The message count, for the parent and the child.
const MESSAGES_ENV: &str = "WHOSMAILING_BENCH_TRASH_MESSAGES";
/// The child's oracle: absent = read-only; a path = the file of UIDs a move may take (one per line).
const ORACLE_ENV: &str = "WHOSMAILING_BENCH_TRASH_ORACLE";
/// The prefix of the child's one line of counts on stdout.
const ORACLE_LINE: &str = "bench-trash-oracle: ";
/// The one account of the fake.
const EMAIL: &str = "a@gmail.com";
const DEFAULT_MESSAGES: u32 = 1_000_000;
const DEFAULT_RUNS: usize = 1;
/// Connections of the template scan.
const SCAN_CONNECTIONS: &str = "8";
/// Seed of the fake's layout (the same in every process).
const LAYOUT_SEED: u64 = 4_242;
/// Fixed tokens, so that a new fake process accepts the refresh token the databases hold.
const ACCESS: &str = "bench-access-token";
const REFRESH: &str = "bench-refresh-token";
/// Connections above which the fake answers `BYE Too many` (Gmail's limit).
const FAKE_MAX_CONNECTIONS: u32 = 15;
/// Worker threads of the in-process engine runtime.
const ENGINE_THREADS: usize = 8;
/// The batch cap (spec 07 D7).
const CAP: u32 = 100_000;
/// UIDs per `UID MOVE` and per verification fetch.
const SLICE: usize = 500;
/// The stress loop of B8.
const STRESS_PERIOD: Duration = Duration::from_millis(10);
/// The status poll of the in-process runs.
const POLL: Duration = Duration::from_millis(1);
/// Longest a single in-process run may take.
const RUN_TIMEOUT: Duration = Duration::from_secs(900);
/// Repetitions of the in-memory measures (B1, B12 vector digest).
const REPS: usize = 5;

/// B1: target 150 ms, gate 300 ms.
const B1_TARGET_MS: f64 = 150.0;
const B1_GATE_MS: f64 = 300.0;
/// B2: plan and digest together target 1 s, gate 2 s; the digest alone 60 ms.
const B2_TARGET_MS: f64 = 1_000.0;
const B2_GATE_MS: f64 = 2_000.0;
const B2_DIGEST_TARGET_MS: f64 = 60.0;
/// B4: target 4 s, gate 8 s.
const B4_TARGET_MS: f64 = 4_000.0;
const B4_GATE_MS: f64 = 8_000.0;
/// B5: target 24 s, gate 48 s.
const B5_TARGET_MS: f64 = 24_000.0;
const B5_GATE_MS: f64 = 48_000.0;
/// B6: target 2.5 s, gate 5 s; a write-lock hold per slice at most 20 ms (target).
const B6_TARGET_MS: f64 = 2_500.0;
const B6_GATE_MS: f64 = 5_000.0;
const B6_HOLD_TARGET_MS: f64 = 20.0;
/// B7: under 150 MB (decimal).
const B7_GATE_BYTES: u64 = 150_000_000;
/// B8: p95 target 200 ms, gate 400 ms.
const B8_TARGET_MS: f64 = 200.0;
const B8_GATE_MS: f64 = 400.0;
/// B9: target 3 s, gate 6 s.
const B9_TARGET_MS: f64 = 3_000.0;
const B9_GATE_MS: f64 = 6_000.0;
/// B10: local work beyond the model.
const B10_TARGET_MS: f64 = 50.0;
/// B11: a dry run end to end.
const B11_TARGET_MS: f64 = 4_500.0;
/// B12: each digest.
const B12_TARGET_MS: f64 = 60.0;
/// B14 (amendment 2026-12-22): a server whose view of All Mail lags by this many milliseconds, a batch of about
/// [`B14_BATCH`] messages; at most 10 s of waiting per slice (the gate), and the slices go one after the other.
const B14_DELAY_MS: u64 = 3_000;
const B14_BATCH: u32 = 2_000;
const B14_WAIT_PER_SLICE_GATE_MS: f64 = 10_000.0;
/// B15: a rerun that observes every item of a 100,000-item batch (all `Failed`, all already in the Trash): target
/// 5 s, gate 10 s.
const B15_TARGET_MS: f64 = 5_000.0;
const B15_GATE_MS: f64 = 10_000.0;
/// The knob that makes the fake child's view of All Mail lag (`Fault::ViewDelay`), in milliseconds.
const VIEW_DELAY_ENV: &str = "WHOSMAILING_BENCH_TRASH_VIEW_DELAY_MS";

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn messages_knob() -> u32 {
    u32::try_from(env_u64(MESSAGES_ENV, u64::from(DEFAULT_MESSAGES))).expect("message count")
}

// ---------------------------------------------------------------------------------------------------------------
// The fake Gmail process
// ---------------------------------------------------------------------------------------------------------------

/// Child mode: when [`CHILD_ENV`] is set, serves a fake Gmail of [`MESSAGES_ENV`] messages in trash move mode until
/// stdin closes, then runs the oracle of [`ORACLE_ENV`] and prints its counts. Without it, does nothing.
#[test]
#[ignore = "child process of the trash move benchmark"]
fn fake_gmail_child() {
    use whosmailing_fake_imap::{FakeGmail, Fault, GenMode, TrashAllowed, TrashMoveMode};
    let Some(out) = std::env::var_os(CHILD_ENV) else {
        return;
    };
    let messages = messages_knob();
    let oracle = std::env::var_os(ORACLE_ENV).map(PathBuf::from);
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
        let account = FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
            .with_scan_mailbox(Arc::new(layout));
        let fake = FakeGmail::start(
            FakeConfig::default()
                .locale(Locale::En)
                .trash_move(TrashMoveMode::On)
                .fixed_tokens(ACCESS, REFRESH)
                .account(account),
        )
        .await
        .expect("start the fake Gmail");
        let mut faults = vec![Fault::ByeTooMany {
            over: FAKE_MAX_CONNECTIONS,
        }];
        if let Some(ms) = std::env::var(VIEW_DELAY_ENV)
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            faults.push(Fault::ViewDelay(ms));
        }
        fake.set_faults(faults);
        eprintln!(
            "fake-gmail child: {messages} messages built in {} ms",
            built.elapsed().as_millis()
        );
        fake.write_connection_file(Path::new(&out))
            .expect("connection file");
        // Serve until the parent closes stdin (or dies).
        tokio::task::spawn_blocking(|| {
            let mut sink = Vec::new();
            let _ = std::io::stdin().read_to_end(&mut sink);
        })
        .await
        .expect("stdin watcher");
        // The oracles: a failure panics, the child exits non-zero and the parent records it.
        match &oracle {
            None => fake.assert_read_only(),
            Some(path) => {
                let text = std::fs::read_to_string(path).expect("the allowed UIDs");
                let uids: Vec<u32> = text.lines().filter_map(|l| l.trim().parse().ok()).collect();
                fake.assert_trash_moves_only(&TrashAllowed::new(uids));
            }
        }
        fake.assert_no_password_login();
        let moves = fake.move_records();
        let counts = json!({
            "moves": moves.len(),
            "movedUids": moves.iter().map(|r| r.moved.len()).sum::<usize>(),
            "largestSet": moves.iter().map(|r| r.uids.len()).max().unwrap_or(0),
            "selects": fake.select_records().len(),
            "trash": fake.trash_messages(EMAIL).len(),
            "noops": fake.commands_with_verb("NOOP").len(),
            "examines": fake.commands_with_verb("EXAMINE").len(),
        });
        println!("{ORACLE_LINE}{counts}");
        fake.shutdown().await;
    });
}

/// The fake Gmail child; [`FakeProcess::finish`] stops it and reads its oracle, drop only stops it.
struct FakeProcess {
    child: Option<Child>,
}

impl FakeProcess {
    /// Starts a fake that writes `conn` once it serves; `oracle` is the file of UIDs a move may take (`None`: the
    /// phase must stay read-only).
    fn start(conn: &Path, messages: u32, oracle: Option<&Path>) -> FakeProcess {
        FakeProcess::start_lagging(conn, messages, oracle, None)
    }

    /// [`FakeProcess::start`] with a view of All Mail that lags `view_delay_ms` behind a move (B14).
    fn start_lagging(
        conn: &Path,
        messages: u32,
        oracle: Option<&Path>,
        view_delay_ms: Option<u64>,
    ) -> FakeProcess {
        let _ = std::fs::remove_file(conn);
        let exe = std::env::current_exe().expect("test binary path");
        let mut cmd = Command::new(exe);
        cmd.args([
            "fake_gmail_child",
            "--exact",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_ENV, conn)
        .env(MESSAGES_ENV, messages.to_string())
        .env_remove(ORACLE_ENV)
        .env_remove(VIEW_DELAY_ENV)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
        if let Some(path) = oracle {
            cmd.env(ORACLE_ENV, path);
        }
        if let Some(ms) = view_delay_ms {
            cmd.env(VIEW_DELAY_ENV, ms.to_string());
        }
        let child = cmd.spawn().expect("spawn the fake Gmail process");
        let deadline = Instant::now() + Duration::from_secs(180);
        while !conn.exists() {
            assert!(
                Instant::now() < deadline,
                "the fake Gmail did not start in time"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        FakeProcess { child: Some(child) }
    }

    /// Stops the fake and returns its counts, or why its oracle failed.
    fn finish(mut self) -> Result<Value, String> {
        let Some(mut child) = self.child.take() else {
            return Err("the fake was already stopped".to_owned());
        };
        drop(child.stdin.take());
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout);
        if !out.status.success() {
            return Err(format!(
                "the fake's oracle failed ({:?}); see its stderr above",
                out.status
            ));
        }
        // libtest prints `test fake_gmail_child ... ` without a newline first: the marker may be mid-line.
        text.lines()
            .find_map(|l| l.split_once(ORACLE_LINE).map(|(_, rest)| rest))
            .and_then(|l| serde_json::from_str(l).ok())
            .ok_or_else(|| "the fake printed no counts".to_owned())
    }
}

impl Drop for FakeProcess {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        drop(child.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Files and the CLI
// ---------------------------------------------------------------------------------------------------------------

struct Paths {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    conn: PathBuf,
    template: PathBuf,
    planned: PathBuf,
    allowed: PathBuf,
}

impl Paths {
    fn new() -> Paths {
        // Under target/ (same drive as the build), not the system temp: the database files are about 200 MB.
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        std::fs::create_dir_all(&base).expect("target dir");
        let tmp = tempfile::Builder::new()
            .prefix("bench-trash-")
            .tempdir_in(&base)
            .expect("tempdir");
        let dir = tmp.path().join("dir with space");
        std::fs::create_dir_all(&dir).expect("create dir");
        Paths {
            conn: dir.join("fake gmail.json"),
            template: dir.join("scanned.db"),
            planned: dir.join("planned.db"),
            allowed: dir.join("allowed uids.txt"),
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
    let mut store = Store::open_existing(db).expect("open a database");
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

/// `auth login` into `db`, playing the browser. A new fake process knows no grant, so each phase signs in again
/// (on a throwaway database; the fixed refresh token is the same).
fn login(paths: &Paths, db: &Path) {
    let mut child = whosmailing(
        paths,
        db,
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
    let endpoints = EngineConfig::fake(&conn, &paths.credentials_dir(), db.to_path_buf()).endpoints;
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

/// Starts a new fake for a phase with moves and signs in to it.
fn fresh_fake(paths: &Paths, messages: u32, phase: &str) -> FakeProcess {
    let fake = FakeProcess::start(&paths.conn, messages, Some(&paths.allowed));
    let throwaway = paths.dir.join(format!("login-{phase}.db"));
    login(paths, &throwaway);
    remove_db(&throwaway);
    fake
}

/// [`fresh_fake`] whose oracle is `allowed` (a file of UIDs) and whose view lags `view_delay_ms` behind a move.
fn fresh_fake_with(
    paths: &Paths,
    messages: u32,
    phase: &str,
    allowed: &Path,
    view_delay_ms: Option<u64>,
) -> FakeProcess {
    let fake = FakeProcess::start_lagging(&paths.conn, messages, Some(allowed), view_delay_ms);
    let throwaway = paths.dir.join(format!("login-{phase}.db"));
    login(paths, &throwaway);
    remove_db(&throwaway);
    fake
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

fn ms_f(d: Duration) -> f64 {
    d.as_secs_f64() * 1_000.0
}

fn tenth(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn median_f(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

fn percentile_ms(samples: &[Duration], pct: usize) -> f64 {
    let mut l: Vec<Duration> = samples.to_vec();
    l.sort();
    let idx = (l.len() * pct / 100).min(l.len().saturating_sub(1));
    ms_f(l.get(idx).copied().unwrap_or_default())
}

// ---------------------------------------------------------------------------------------------------------------
// The node, and B1
// ---------------------------------------------------------------------------------------------------------------

/// The node the bench plans.
#[derive(Clone, Debug)]
struct Pick {
    group_by: m::Axis,
    read: m::ReadFilter,
    node: m::PathStep,
    label: String,
    /// Rows of the node, protections included.
    rows: u32,
    /// Rows a plan keeps.
    eligible: u32,
}

/// The work of `freeze` (crate-private in the engine) through the public model API: one walk over the rows
/// `select_rows` returned, the protections of D10 (rows of another mailbox and excluded rows skipped, starred,
/// drafts, sent and unknown `X-GM-MSGID` left out), the items up to the cap and a heap of the ten largest.
/// Output: (eligible rows, their bytes, the items).
fn freeze_replica(model: &Model, rows: &[u32], mailbox: u16) -> (u32, u64, Vec<TrashMoveItem>) {
    let cols = model.columns();
    let mut items = Vec::with_capacity(rows.len().min(CAP as usize));
    let mut best: BinaryHeap<Reverse<(u32, Reverse<u32>)>> = BinaryHeap::with_capacity(11);
    let (mut eligible, mut bytes) = (0u32, 0u64);
    for &row in rows {
        let at = row as usize;
        let (Some(&src), Some(&bits), Some(&uid), Some(&gm), Some(&size)) = (
            cols.src().get(at),
            cols.flags().get(at),
            cols.uid().get(at),
            cols.gm_msgid().get(at),
            cols.size().get(at),
        ) else {
            continue;
        };
        let f = Flags(bits);
        if src != mailbox
            || f.intersects(Flags::EXCLUDED)
            || f.contains(Flags::FLAGGED)
            || f.contains(Flags::DRAFT)
            || f.contains(Flags::SENT)
            || gm == 0
        {
            continue;
        }
        eligible += 1;
        bytes += u64::from(size);
        if items.len() < CAP as usize {
            items.push(TrashMoveItem {
                mailbox,
                uid,
                gm_msgid: gm,
                size,
            });
        }
        best.push(Reverse((size, Reverse(uid))));
        if best.len() > 10 {
            best.pop();
        }
    }
    items.sort_unstable_by_key(|i| i.uid);
    (eligible, bytes, items)
}

fn level_query(axis: m::Axis, read: m::ReadFilter) -> m::Query {
    m::Query {
        group_by: vec![axis],
        read,
        limit: 500,
        ..m::Query::default()
    }
}

/// Every node of the label, year and domain levels (read filter off and `read`) that could hold the cap; the one
/// with the most rows a plan keeps, at most the cap.
fn choose_node(model: &Model, mailbox: u16) -> (Pick, Vec<Value>) {
    let mut seen = Vec::new();
    let mut best: Option<Pick> = None;
    // Nodes that could come near the cap (a smaller mailbox of the knob looks at its largest nodes).
    let floor = (CAP / 2).min(model.len() / 10);
    for read in [m::ReadFilter::All, m::ReadFilter::Read] {
        for axis in [m::Axis::Label, m::Axis::Year, m::Axis::Domain] {
            let q = level_query(axis, read);
            let level = model.query_level(&q).expect("a level");
            for n in level.nodes.iter().filter(|n| n.count >= floor) {
                let node = m::PathStep { axis, key: n.key };
                let rows = model.select_rows(&q, Some(node)).expect("rows");
                let (eligible, _, _) = freeze_replica(model, &rows, mailbox);
                seen.push(json!({
                    "groupBy": format!("{axis:?}"),
                    "read": format!("{read:?}"),
                    "label": n.label,
                    "rows": n.count,
                    "eligible": eligible,
                }));
                let better = best.as_ref().is_none_or(|b| eligible > b.eligible);
                if eligible <= CAP && better {
                    best = Some(Pick {
                        group_by: axis,
                        read,
                        node,
                        label: n.label.clone(),
                        rows: n.count,
                        eligible,
                    });
                }
            }
        }
    }
    (best.expect("a node at or under the cap"), seen)
}

/// B14: the node whose plan keeps the number of messages nearest to [`B14_BATCH`], between 501 (two slices) and 5,000.
fn choose_node_near(model: &Model, mailbox: u16) -> Option<Pick> {
    let mut best: Option<(u32, Pick)> = None;
    for axis in [m::Axis::Domain, m::Axis::Label, m::Axis::Year] {
        let q = level_query(axis, m::ReadFilter::All);
        let level = model.query_level(&q).expect("a level");
        for n in level
            .nodes
            .iter()
            .filter(|n| (400..=8_000).contains(&n.count))
        {
            let node = m::PathStep { axis, key: n.key };
            let rows = model.select_rows(&q, Some(node)).expect("rows");
            let (eligible, _, _) = freeze_replica(model, &rows, mailbox);
            if !(501..=5_000).contains(&eligible) {
                continue;
            }
            let distance = eligible.abs_diff(B14_BATCH);
            if best.as_ref().is_none_or(|(d, _)| distance < *d) {
                best = Some((
                    distance,
                    Pick {
                        group_by: axis,
                        read: m::ReadFilter::All,
                        node,
                        label: n.label.clone(),
                        rows: n.count,
                        eligible,
                    },
                ));
            }
        }
    }
    best.map(|(_, pick)| pick)
}

/// B14 and B15 (amendment of 2026-12-22, spec 07 section 13). Pushes what it missed into `missed`; returns the two
/// blocks of the report.
///
/// - **B14**, a delayed view: a fake whose All Mail view lags 3 s behind a move, a plan of about 2,000 messages (a few
///   slices), a real move through the engine with the default observation waits. Every item must end `Moved` and none
///   `Failed`; the fake's log must hold one `UID MOVE` per slice and no more (never a second `MOVE`); a slice waits at
///   most 10 s; and the slices go one after the other (a run cannot be shorter than slices times the delay, because a
///   slice is observed before the next one is moved).
/// - **B15**, a rerun that only observes: a copy of the planned database put in the state of the first real use (the
///   batch `Aborted`, every item `Failed`, every row still local) against a fake that already holds the batch in the
///   Trash; `whosmailing trash apply --confirm` must record every item `Moved` without sending anything, in at most
///   10 s (target 5 s).
#[allow(clippy::too_many_lines)]
fn phase_e(
    paths: &Paths,
    messages: u32,
    account: u32,
    mailbox: u16,
    plan: &wire::TrashPlan,
    rt: &tokio::runtime::Runtime,
    missed: &mut Vec<String>,
) -> (Value, Value) {
    // ---- B14.
    let b14 = (|| -> Value {
        let model = Store::open_existing(&paths.template)
            .expect("open the template")
            .load_model()
            .expect("load the template model");
        let Some(pick) = choose_node_near(&model, mailbox) else {
            missed.push("B14: no node plans between 501 and 5,000 messages".to_owned());
            return json!({ "error": "no node of a few thousand messages" });
        };
        drop(model);
        let db = paths.copy_of(&paths.template, "b14.db");
        let query = wire_query(&[pick.group_by], &[], pick.read, None);
        let planned = rt.block_on(async {
            let engine = engine_for(paths, &db);
            plan_in(&engine, account, query, pick.node).await.0
        });
        let slices = planned.count.div_ceil(SLICE as u32);
        let items = Store::open_read_only(&db)
            .expect("open the b14 database")
            .trash_move_items(planned.batch_id)
            .expect("the items");
        let allowed = paths.dir.join("b14 allowed uids.txt");
        let text: String = items.iter().map(|(i, _)| format!("{}\n", i.uid)).collect();
        std::fs::write(&allowed, text).expect("write the allowed UIDs");
        let fake = fresh_fake_with(paths, messages, "b14", &allowed, Some(B14_DELAY_MS));
        let live = rt.block_on(async {
            let engine = engine_for(paths, &db);
            timed_apply(
                &engine,
                account,
                planned.batch_id,
                Some(&planned.confirm_code),
                None,
            )
            .await
        });
        remove_db(&db);
        let fake_res = fake.finish();
        let summary = move_summary(&live.report);
        if !summary.is_some_and(|s| s.moved == planned.count && s.failed == 0 && s.gone == 0) {
            missed.push(format!("B14: not every item ended moved: {summary:?}"));
        }
        if let Err(e) = fake_moved_ok(&fake_res, planned.count) {
            missed.push(format!("B14: {e}"));
        }
        let counts = fake_res.as_ref().ok();
        let n = |k: &str| counts.and_then(|v| v[k].as_u64()).unwrap_or(u64::MAX);
        if n("moves") != u64::from(slices) {
            missed.push(format!(
                "B14: {} UID MOVE commands for {slices} slices (a second MOVE was sent)",
                n("moves")
            ));
        }
        // At most four rounds per slice: the read connection, the run's renewal before the second verification and
        // three observation connections per slice.
        if n("examines") > 3 + 3 * u64::from(slices) {
            missed.push(format!(
                "B14: {} EXAMINEs for {slices} slices (more than 4 rounds per slice)",
                n("examines")
            ));
        }
        let per_slice_ms = live.total_ms / f64::from(slices);
        if per_slice_ms > B14_WAIT_PER_SLICE_GATE_MS + 1_000.0 {
            missed.push(format!(
                "B14: {per_slice_ms:.0} ms per slice, more than the {B14_WAIT_PER_SLICE_GATE_MS} ms of waiting plus the work"
            ));
        }
        // Sequential slices: each one pays the delay before the next one is moved.
        let floor_ms = f64::from(slices) * B14_DELAY_MS as f64 - 1_000.0;
        if live.total_ms < floor_ms {
            missed.push(format!(
                "B14: the run took {:.0} ms, under {floor_ms:.0} ms: a slice was moved before the previous one was observed",
                live.total_ms
            ));
        }
        println!(
            "B14: {} messages in {slices} slices, view delay {B14_DELAY_MS} ms: {:.0} ms in all ({per_slice_ms:.0} ms per slice), summary {summary:?}, fake {fake_res:?}",
            planned.count, live.total_ms
        );
        json!({
            "delayMs": B14_DELAY_MS,
            "node": { "groupBy": format!("{:?}", pick.group_by), "label": pick.label, "rows": pick.rows, "planned": planned.count },
            "slices": slices,
            "totalMs": live.total_ms.round(),
            "perSliceMs": per_slice_ms.round(),
            "summary": summary.map_or(Value::Null, |s| json!({ "moved": s.moved, "failed": s.failed, "gone": s.gone })),
            "fake": fake_res.as_ref().map_or_else(|e| json!({ "error": e }), Clone::clone),
            "gate": "every item moved, none failed, one UID MOVE per slice, at most 4 rounds and 10 s of waiting per slice, slices one after the other",
        })
    })();

    // ---- B15.
    let b15: Value = {
        let fake = fresh_fake_with(paths, messages, "b15", &paths.allowed, None);
        // Gmail moves the whole batch (the move of copy A); copy B is the database of the first real use.
        let db_a = paths.copy_of(&paths.planned, "b15-a.db");
        let first = rt.block_on(async {
            let engine = engine_for(paths, &db_a);
            timed_apply(
                &engine,
                account,
                plan.batch_id,
                Some(&plan.confirm_code),
                None,
            )
            .await
        });
        remove_db(&db_a);
        let first_summary = move_summary(&first.report);
        if !first_summary.is_some_and(|s| s.moved == plan.count && s.failed == 0) {
            missed.push(format!(
                "B15: the set-up move was not clean: {first_summary:?}"
            ));
        }
        let db_b = paths.copy_of(&paths.planned, "b15-b.db");
        {
            let mut store = Store::open_existing(&db_b).expect("open copy B");
            let keys: Vec<(u16, u32)> = store
                .trash_move_items(plan.batch_id)
                .expect("the items")
                .iter()
                .map(|(i, _)| (i.mailbox, i.uid))
                .collect();
            store
                .set_trash_move_batch_state(plan.batch_id, BatchState::Confirmed)
                .expect("confirm");
            store
                .set_trash_move_batch_state(plan.batch_id, BatchState::Running)
                .expect("run");
            store
                .trash_move_set_classes(plan.batch_id, &keys, ItemState::Failed)
                .expect("every item failed");
            store
                .set_trash_move_batch_state(plan.batch_id, BatchState::Aborted)
                .expect("abort");
        }
        checkpoint(&db_b);
        let b = plan.batch_id.to_string();
        let out = whosmailing(
            paths,
            &db_b,
            &[
                "trash",
                "apply",
                "--batch",
                &b,
                "--confirm",
                &plan.confirm_code,
                "--json",
                "--no-progress",
            ],
        )
        .stdin(Stdio::null())
        .output()
        .expect("spawn trash apply (the rerun)");
        let v = json_of(&out, "B15 rerun");
        remove_db(&db_b);
        let fake_res = fake.finish();
        let ms = v["durationMs"].as_u64().map_or(f64::NAN, |d| d as f64);
        let s = &v["report"]["summary"]["trash"];
        if s["state"] != "done"
            || s["moved"].as_u64() != Some(u64::from(plan.count))
            || s["failed"] != 0
            || s["gone"] != 0
        {
            missed.push(format!(
                "B15: the rerun did not record every item moved: {s}"
            ));
        }
        if v["report"]["status"]["trash"]["movesSent"].as_u64() != Some(0) {
            missed.push(format!(
                "B15: the rerun sent a MOVE: {}",
                v["report"]["status"]["trash"]
            ));
        }
        if let Err(e) = fake_moved_ok(&fake_res, plan.count) {
            missed.push(format!("B15: {e}"));
        }
        let slices = u64::from(plan.count.div_ceil(SLICE as u32));
        if fake_res.as_ref().ok().and_then(|f| f["moves"].as_u64()) != Some(slices) {
            missed.push(format!(
                "B15: the fake saw a MOVE beyond the {slices} of the set-up move: {fake_res:?}"
            ));
        }
        if ms.is_nan() || ms > B15_GATE_MS {
            missed.push(format!("B15 {ms:.1} ms > gate {B15_GATE_MS} ms"));
        }
        println!(
            "B15: rerun of {} failed items already in the Trash: {ms:.0} ms, summary {s}, fake {fake_res:?}",
            plan.count
        );
        json!({
            "items": plan.count,
            "rerunMs": ms,
            "targetMs": B15_TARGET_MS,
            "gateMs": B15_GATE_MS,
            "le5s": ms <= B15_TARGET_MS,
            "summary": s.clone(),
            "movesSentByTheRerun": v["report"]["status"]["trash"]["movesSent"].clone(),
            "fake": fake_res.as_ref().map_or_else(|e| json!({ "error": e }), Clone::clone),
            "how": "a copy of the planned database set to the first real use (batch aborted, every item failed, every row local) against a fake that already holds the whole batch in the Trash; whosmailing trash apply --confirm in a new process",
        })
    };
    (b14, b15)
}

/// B1: `select_rows` + `node_detail` + the walk, on the loaded model. Returns (median total ms, median
/// `select_rows` ms, eligible).
fn b1_freeze(model: &Model, pick: &Pick, mailbox: u16) -> (f64, f64, u32) {
    let q = level_query(pick.group_by, pick.read);
    let mut totals = Vec::new();
    let mut selects = Vec::new();
    let mut eligible = 0;
    for _ in 0..REPS {
        let t = Instant::now();
        let rows = model.select_rows(&q, Some(pick.node)).expect("rows");
        selects.push(ms_f(t.elapsed()));
        let detail = model.node_detail(&q, pick.node).expect("detail");
        std::hint::black_box(&detail);
        let (n, _, items) = freeze_replica(model, &rows, mailbox);
        std::hint::black_box(&items);
        totals.push(ms_f(t.elapsed()));
        eligible = n;
    }
    (median_f(totals), median_f(selects), eligible)
}

// ---------------------------------------------------------------------------------------------------------------
// The in-process side
// ---------------------------------------------------------------------------------------------------------------

fn engine_for(paths: &Paths, db: &Path) -> Engine {
    let conn = FakeConnection::from_file(&paths.conn).expect("read the connection file");
    Engine::new(EngineConfig::fake(
        &conn,
        &paths.credentials_dir(),
        db.to_path_buf(),
    ))
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(ENGINE_THREADS)
        .enable_all()
        .build()
        .expect("runtime")
}

fn wire_read(read: m::ReadFilter) -> wire::ReadFilter {
    match read {
        m::ReadFilter::All => wire::ReadFilter::All,
        m::ReadFilter::Unread => wire::ReadFilter::Unread,
        m::ReadFilter::Read => wire::ReadFilter::Read,
    }
}

/// The wire query of a level.
fn wire_query(
    group_by: &[m::Axis],
    path: &[m::PathStep],
    read: m::ReadFilter,
    generation: Option<u64>,
) -> wire::Query {
    wire::Query {
        surface: wire::Surface::Size,
        box_filter: wire::BoxFilter::All,
        read: wire_read(read),
        sources: vec![],
        group_by: group_by.iter().map(|&a| a.into()).collect(),
        path: path
            .iter()
            .map(|p| wire::PathStep {
                axis: p.axis.into(),
                key: p.key,
            })
            .collect(),
        search: None,
        limit: 50,
        sort: wire::SortKey::Surface,
        descending: true,
        generation,
    }
}

/// `Engine::trash_plan`, timed.
async fn plan_in(
    engine: &Engine,
    account: u32,
    query: wire::Query,
    node: m::PathStep,
) -> (wire::TrashPlan, f64) {
    let t = Instant::now();
    let plan = engine
        .trash_plan(
            AccountRef::Id(account),
            wire::TrashPlanRequest {
                account_id: account,
                query,
                node: wire::PathStep {
                    axis: node.axis.into(),
                    key: node.key,
                },
            },
            PlanOptions::default(),
        )
        .await
        .expect("a plan");
    (plan, ms_f(t.elapsed()))
}

/// The query shapes of the B8 loop, in turn: the first screen (200 tiles), a search, unread only.
fn query_shapes() -> Vec<m::Query> {
    let base = m::Query {
        limit: 200,
        ..m::Query::default()
    };
    vec![
        base.clone(),
        m::Query {
            search: Some("mail".to_owned()),
            ..base.clone()
        },
        m::Query {
            read: m::ReadFilter::Unread,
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

fn is_terminal(phase: ScanPhase) -> bool {
    matches!(
        phase,
        ScanPhase::Done | ScanPhase::Stopped | ScanPhase::Failed
    )
}

/// One in-process run, with its stage changes.
struct Timeline {
    /// `trash_apply` call to its return (lock, database, items, digest, model, read connection).
    start_ms: f64,
    /// Return to the confirmer's question (S1 done), for a real run.
    asked_ms: Option<f64>,
    /// Return to the first `moving` stage after the question (S2 and the commit done).
    moving_ms: Option<f64>,
    /// Return to the end of `wait`.
    after_start_ms: f64,
    /// Call to the end of `wait`.
    total_ms: f64,
    /// `count` of the facts the confirmer was shown (|S1|).
    shown: Option<u32>,
    report: ScanReport,
    queries: Vec<Duration>,
    model: Arc<RwLock<Model>>,
}

/// Runs batch `batch` in process (a dry run without `code`), a query loop of that period when `queries` is set.
async fn timed_apply(
    engine: &Engine,
    account: u32,
    batch: i64,
    code: Option<&str>,
    queries: Option<Duration>,
) -> Timeline {
    let asked: Arc<Mutex<Option<(Instant, u32)>>> = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&asked);
    let confirmer = Arc::new(ScriptedConfirmer::always_confirming().on_ask(move |facts| {
        if let Ok(mut s) = slot.lock() {
            s.get_or_insert((Instant::now(), facts.count));
        }
    }));
    let started = Instant::now();
    let handle = engine
        .trash_apply(
            AccountRef::Id(account),
            wire::TrashApplyRequest {
                account_id: account,
                batch_id: batch,
                confirm_code: code.map(str::to_owned),
                language: wire::UiLanguage::En,
            },
            ApplyOptions::default(),
            confirmer,
        )
        .await
        .expect("trash_apply");
    let returned = Instant::now();
    let start_ms = ms_f(returned - started);
    let model = handle.model();
    let stop = Arc::new(AtomicBool::new(false));
    let reader = queries.map(|period| query_loop(Arc::clone(&model), Arc::clone(&stop), period));
    let mut moving_at: Option<Instant> = None;
    let deadline = Instant::now() + RUN_TIMEOUT;
    loop {
        let status = handle.status();
        if is_terminal(status.phase) {
            break;
        }
        let asked_yet = asked.lock().ok().and_then(|s| *s).is_some();
        if moving_at.is_none()
            && asked_yet
            && status
                .trash
                .as_ref()
                .is_some_and(|p| p.stage == wire::TrashStage::Moving)
        {
            moving_at = Some(Instant::now());
        }
        assert!(Instant::now() < deadline, "the run did not end in time");
        tokio::time::sleep(POLL).await;
    }
    let report = tokio::time::timeout(RUN_TIMEOUT, handle.wait())
        .await
        .expect("the run ended in time")
        .expect("the run did not fail");
    let total_ms = ms_f(started.elapsed());
    stop.store(true, Ordering::Relaxed);
    let queries = reader
        .map(|r| r.join().expect("query loop"))
        .unwrap_or_default();
    let asked = asked.lock().ok().and_then(|s| *s);
    Timeline {
        start_ms,
        asked_ms: asked.map(|(at, _)| ms_f(at - returned)),
        moving_ms: moving_at.map(|at| ms_f(at - returned)),
        after_start_ms: ms_f(returned.elapsed()),
        total_ms,
        shown: asked.map(|(_, n)| n),
        report,
        queries,
        model,
    }
}

fn move_summary(report: &ScanReport) -> Option<wire::TrashSummary> {
    match &report.summary.trash {
        Some(wire::TrashOutcome::Summary(s)) => Some(*s),
        _ => None,
    }
}

fn verify_report(report: &ScanReport) -> Option<wire::TrashVerifyReport> {
    match &report.summary.trash {
        Some(wire::TrashOutcome::Verify(v)) => Some(v.clone()),
        _ => None,
    }
}

/// A one-message node of the live model: the first eligible message of the busiest sender of the busiest domain.
fn one_message_node(model: &Model, mailbox: u16) -> (Vec<m::PathStep>, m::PathStep, u64) {
    let axes = vec![m::Axis::Domain, m::Axis::Sender, m::Axis::Message];
    let mut q = m::Query {
        group_by: axes,
        limit: 500,
        ..m::Query::default()
    };
    let domain = model.query_level(&q).expect("domains").nodes[0].key;
    q.path = vec![m::PathStep {
        axis: m::Axis::Domain,
        key: domain,
    }];
    let sender = model.query_level(&q).expect("senders").nodes[0].key;
    q.path.push(m::PathStep {
        axis: m::Axis::Sender,
        key: sender,
    });
    let level = model.query_level(&q).expect("messages");
    let row = level
        .nodes
        .iter()
        .map(|n| n.key)
        .find(|&row| freeze_replica(model, &[row], mailbox).0 == 1)
        .expect("an eligible message");
    (
        q.path.clone(),
        m::PathStep {
            axis: m::Axis::Message,
            key: row,
        },
        level.generation,
    )
}

// ---------------------------------------------------------------------------------------------------------------
// Store and model measures (B2, B6, B12)
// ---------------------------------------------------------------------------------------------------------------

fn axis_code(axis: wire::Axis) -> u8 {
    match axis {
        wire::Axis::Domain => 0,
        wire::Axis::Sender => 1,
        wire::Axis::Message => 2,
        wire::Axis::Year => 3,
        wire::Axis::Label => 4,
        wire::Axis::Subdomain => 5,
    }
}

/// The fields of the record the digest covers (the engine's `digest_record`, crate-private).
fn digest_record(r: &wire::TrashRuleRecord) -> DigestRecord {
    DigestRecord {
        account_id: r.account_id,
        mailbox: r.mailbox,
        uidvalidity: r.uidvalidity,
        count: r.count,
        bytes: r.bytes,
        first_day: r.first_day,
        last_day: r.last_day,
        last_sync_at: r.last_sync_at,
        axis: axis_code(r.axis),
        protect_starred: r.protect_starred,
        protect_drafts: r.protect_drafts,
        starred: r.exclusions.starred,
        drafts: r.exclusions.drafts,
        sent: r.exclusions.sent,
        label: r.label.clone(),
        sample: r
            .sample
            .iter()
            .map(|s| DigestSample {
                size: s.size,
                day: s.day,
                suspicious: s.party_is_suspicious,
                party: s.party.clone(),
            })
            .collect(),
    }
}

/// What every plan and run pays to open the planned 1M database: `Store::open_existing` (start sequence and plan)
/// and `Store::open_read_only` (the cache fingerprint), each with the open-time validation of `SECURITY.md`.
fn store_open_costs(paths: &Paths) -> (f64, f64) {
    let db = paths.copy_of(&paths.planned, "open.db");
    let t = Instant::now();
    let store = Store::open_existing(&db).expect("open the planned copy");
    let open_ms = ms_f(t.elapsed());
    drop(store);
    let t = Instant::now();
    let ro = Store::open_read_only(&db).expect("open read-only");
    let open_ro_ms = ms_f(t.elapsed());
    drop(ro);
    remove_db(&db);
    (open_ms, open_ro_ms)
}

/// What the store measures found.
struct StoreFigures {
    items_read_ms: f64,
    vector_digest_ms: f64,
    store_digest_ms: f64,
    digest_matches: bool,
    create_ms: f64,
    create_digest_ms: f64,
}

/// B2 and B12 on copies of the planned database.
fn store_measures(paths: &Paths, batch: i64) -> StoreFigures {
    let db = paths.copy_of(&paths.planned, "digest.db");
    let store = Store::open_existing(&db).expect("open the planned copy");
    let (account, _, _, json) = store.trash_move_rule_json(batch).expect("the record");
    let record = wire::TrashRuleRecord::from_json(&json).expect("a valid record");
    let drec = digest_record(&record);
    let t = Instant::now();
    let items = store.trash_move_items(batch).expect("the items");
    let items_read_ms = ms_f(t.elapsed());
    let open: Vec<TrashMoveItem> = items
        .iter()
        .filter(|(_, s)| *s != ItemState::Cancelled)
        .map(|(i, _)| *i)
        .collect();
    let mut vector = Vec::new();
    let mut digest = [0u8; 32];
    for _ in 0..REPS {
        let t = Instant::now();
        digest = digest_batch(&drec, &open);
        vector.push(ms_f(t.elapsed()));
    }
    let t = Instant::now();
    let stored = store.trash_move_digest(batch, &drec).expect("store digest");
    let store_digest_ms = ms_f(t.elapsed());
    let digest_matches = digest_to_hex(&digest) == record.digest && stored == digest;
    drop(store);
    remove_db(&db);

    // B2: a new plan of the same items in one transaction, then its digest.
    let db = paths.copy_of(&paths.planned, "create.db");
    let mut store = Store::open_existing(&db).expect("open the planned copy");
    let t = Instant::now();
    let new_batch = store
        .create_trash_plan(account, &json, &open)
        .expect("create a plan");
    let create_ms = ms_f(t.elapsed());
    let t = Instant::now();
    let again = store
        .trash_move_digest(new_batch, &drec)
        .expect("digest of the new plan");
    let create_digest_ms = ms_f(t.elapsed());
    assert_eq!(
        again, digest,
        "the same items and record give the same digest"
    );
    drop(store);
    remove_db(&db);
    StoreFigures {
        items_read_ms,
        vector_digest_ms: median_f(vector),
        store_digest_ms,
        digest_matches,
        create_ms,
        create_digest_ms,
    }
}

/// What B6 found.
struct Removal {
    slices: usize,
    rows: u32,
    deleted: u32,
    index_ms: f64,
    store_ms: f64,
    model_ms: f64,
    hold_max_ms: f64,
    hold_p95_ms: f64,
    compactions: u32,
    compaction_max_ms: f64,
}

/// B6: what `record_moved` does for every slice of the batch, through the public API, on a copy of the planned
/// database: `Store::trash_move_apply_moved`, then under one "write lock" the tombstones and the compaction rule
/// (`tombstones * 20 > rows`). The UID index is built once first (the run builds it before the question).
fn local_removal(paths: &Paths, batch: i64, mailbox: u16) -> Removal {
    let db = paths.copy_of(&paths.planned, "removal.db");
    let mut store = Store::open_existing(&db).expect("open the planned copy");
    let mut model = store.load_model().expect("load the model");
    let uids: Vec<u32> = store
        .trash_move_items(batch)
        .expect("items")
        .iter()
        .filter(|(_, s)| *s == ItemState::Queued)
        .map(|(i, _)| i.uid)
        .collect();
    store
        .set_trash_move_batch_state(batch, BatchState::Confirmed)
        .expect("confirmed");
    store
        .set_trash_move_batch_state(batch, BatchState::Running)
        .expect("running");
    let t = Instant::now();
    model.build_uid_index();
    let index_ms = ms_f(t.elapsed());
    let (mut store_ms, mut model_ms, mut deleted) = (0.0, 0.0, 0u32);
    let mut holds: Vec<Duration> = Vec::new();
    let (mut compactions, mut compaction_max_ms) = (0u32, 0.0f64);
    for slice in uids.chunks(SLICE) {
        let keys: Vec<(u16, u32)> = slice.iter().map(|&u| (mailbox, u)).collect();
        let t = Instant::now();
        deleted += store
            .trash_move_apply_moved(batch, &keys)
            .expect("apply moved");
        store_ms += ms_f(t.elapsed());
        let t = Instant::now();
        for &uid in slice {
            if let Some(row) = model.find_row(mailbox, uid) {
                let live = model
                    .columns()
                    .flags_of(row)
                    .is_some_and(|f| !f.contains(Flags::TOMBSTONE));
                if live {
                    model.tombstone(row).expect("tombstone");
                }
            }
        }
        if u64::from(model.tombstones()) * 20 > u64::from(model.len()) {
            let c = Instant::now();
            model.compact();
            compactions += 1;
            compaction_max_ms = compaction_max_ms.max(ms_f(c.elapsed()));
        }
        let hold = t.elapsed();
        model_ms += ms_f(hold);
        holds.push(hold);
    }
    drop(store);
    remove_db(&db);
    Removal {
        slices: holds.len(),
        rows: u32::try_from(uids.len()).unwrap_or(u32::MAX),
        deleted,
        index_ms,
        store_ms,
        model_ms,
        hold_max_ms: percentile_ms(&holds, 100),
        hold_p95_ms: percentile_ms(&holds, 95),
        compactions,
        compaction_max_ms,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// CLI runs (B5, B7, B9 kill, B11)
// ---------------------------------------------------------------------------------------------------------------

/// One `whosmailing trash apply --confirm` run.
struct CliMove {
    duration_ms: u64,
    peak_rss_bytes: u64,
    bytes: u64,
    summary: Value,
    status: Value,
    fake: Result<Value, String>,
}

fn cli_move(paths: &Paths, messages: u32, run: usize, batch: i64, code: &str) -> CliMove {
    let fake = fresh_fake(paths, messages, &format!("cli-{run}"));
    let db = paths.copy_of(&paths.planned, &format!("move-{run}.db"));
    let b = batch.to_string();
    let out = whosmailing(
        paths,
        &db,
        &[
            "trash",
            "apply",
            "--batch",
            &b,
            "--confirm",
            code,
            "--json",
            "--no-progress",
        ],
    )
    .stdin(Stdio::null())
    .output()
    .expect("spawn trash apply");
    let v = json_of(&out, "trash apply --confirm");
    remove_db(&db);
    let r = CliMove {
        duration_ms: v["durationMs"].as_u64().unwrap_or(0),
        peak_rss_bytes: v["peakRssBytes"].as_u64().unwrap_or(0),
        bytes: v["report"]["status"]["bytesDownloaded"]
            .as_u64()
            .unwrap_or(0),
        summary: v["report"]["summary"]["trash"].clone(),
        status: v["report"]["status"]["trash"].clone(),
        fake: fake.finish(),
    };
    println!(
        "B5 CLI run {}: {} ms, peak RSS {:.1} MB, {:.1} MB downloaded, summary {}, fake {:?}",
        run + 1,
        r.duration_ms,
        r.peak_rss_bytes as f64 / 1e6,
        r.bytes as f64 / 1e6,
        r.summary,
        r.fake
    );
    r
}

/// `whosmailing trash apply --json` without a code, on a copy of the planned database.
fn cli_dry_run(paths: &Paths, batch: i64) -> Value {
    let db = paths.copy_of(&paths.planned, "dry.db");
    let b = batch.to_string();
    let out = whosmailing(
        paths,
        &db,
        &["trash", "apply", "--batch", &b, "--json", "--no-progress"],
    )
    .stdin(Stdio::null())
    .output()
    .expect("spawn trash apply (dry run)");
    let v = json_of(&out, "trash apply (dry run)");
    remove_db(&db);
    v
}

/// What the kill left.
struct Killed {
    moved_at_kill_event: u64,
    moved: u32,
    sending: u32,
    queued: u32,
    failed: u32,
    exited_before_kill: bool,
}

/// Starts `whosmailing trash apply --confirm` with JSON progress on `db` and kills it once the progress says at
/// least `half` items moved or `after` elapsed, whichever comes first (the progress lines come every 2 s, too
/// coarse alone for a move of a few seconds).
fn kill_mid_move(
    paths: &Paths,
    db: &Path,
    batch: i64,
    code: &str,
    half: u64,
    after: Duration,
) -> Killed {
    let b = batch.to_string();
    let mut child = whosmailing(
        paths,
        db,
        &["trash", "apply", "--batch", &b, "--confirm", code, "--json"],
    )
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::piped())
    .spawn()
    .expect("spawn the move to kill");
    let stderr = child.stderr.take().expect("piped stderr");
    let (tx, rx) = mpsc::channel::<u64>();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(line.trim())
                && let Some(moved) = v["status"]["trash"]["moved"].as_u64()
            {
                let _ = tx.send(moved);
            }
        }
    });
    let started = Instant::now();
    let deadline = started + RUN_TIMEOUT;
    let mut seen = 0;
    let mut exited_before_kill = false;
    while seen < half && started.elapsed() < after {
        match rx.recv_timeout(Duration::from_millis(5)) {
            Ok(moved) => seen = moved,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                exited_before_kill = true;
                break;
            }
        }
        assert!(
            Instant::now() < deadline,
            "the move to kill never got half way"
        );
    }
    exited_before_kill |= matches!(child.try_wait(), Ok(Some(_)));
    let _ = child.kill();
    let _ = child.wait();
    let _ = reader.join();
    let store = Store::open_read_only(db).expect("open the killed database");
    let c = store.trash_move_counts(batch).expect("counts");
    Killed {
        moved_at_kill_event: seen,
        moved: c.moved.count,
        sending: c.sending.count,
        queued: c.queued.count,
        failed: c.failed.count,
        exited_before_kill,
    }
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
        let (y, mo, d) = whosmailing_model::dates::civil_from_days(secs.div_euclid(86_400));
        format!("{y:04}-{mo:02}-{d:02}")
    })
}

fn machine() -> Value {
    json!({
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "logicalCpus": std::thread::available_parallelism().map_or(0, std::num::NonZeroUsize::get),
    })
}

/// The counts a fake that served one complete move of `count` UIDs must report.
fn fake_moved_ok(fake: &Result<Value, String>, count: u32) -> Result<(), String> {
    let v = fake.as_ref().map_err(Clone::clone)?;
    let n = |k: &str| v[k].as_u64().unwrap_or(u64::MAX);
    let ok = n("movedUids") == u64::from(count)
        && n("trash") == u64::from(count)
        && n("largestSet") <= SLICE as u64;
    if ok {
        Ok(())
    } else {
        Err(format!("the fake's counts are wrong: {v}"))
    }
}

#[test]
#[ignore = "1M-message trash move benchmark (minutes, release): make bench-trash"]
#[allow(clippy::too_many_lines)]
fn bench_trash() {
    let messages = messages_knob();
    let runs = usize::try_from(env_u64("WHOSMAILING_BENCH_TRASH_RUNS", DEFAULT_RUNS as u64))
        .unwrap_or(DEFAULT_RUNS)
        .max(1);
    let record = std::env::var_os("WHOSMAILING_BENCH_TRASH_NO_RECORD").is_none();
    let date = today();
    let paths = Paths::new();
    let mut missed: Vec<String> = Vec::new();
    let rt = runtime();

    // ---- Phase A: the template, the node, the plans and the dry runs, against a fake that must stay read-only.
    let base = FakeProcess::start(&paths.conn, messages, None);
    login(&paths, &paths.template);
    let template_ms = scan_template(&paths, messages);
    println!("template scan of {messages} messages: {template_ms} ms");

    let (account, mailbox, pick, candidates, b1) = {
        let store = Store::open_existing(&paths.template).expect("open the template");
        let account = store
            .account_by_email(EMAIL)
            .expect("accounts")
            .expect("the account");
        let model = store.load_model().expect("load the template model");
        let mailbox = *model.columns().src().first().expect("a row");
        let (pick, candidates) = choose_node(&model, mailbox);
        let b1 = b1_freeze(&model, &pick, mailbox);
        (account, mailbox, pick, candidates, b1)
    };
    let (b1_ms, b1_select_ms, b1_eligible) = b1;
    println!(
        "node: {:?} {:?} {:?} ({} rows, {} eligible); B1 {b1_ms:.1} ms (select_rows {b1_select_ms:.1} ms)",
        pick.group_by, pick.read, pick.label, pick.rows, pick.eligible
    );

    std::fs::copy(&paths.template, &paths.planned).expect("copy the template");
    let query = wire_query(&[pick.group_by], &[], pick.read, None);
    let (plan_loaded, plan_reused, dry_in, b10_plan, b10_ms, b10_repeat_ms) = rt.block_on(async {
        let engine = engine_for(&paths, &paths.planned);
        // A plan on a fresh engine (model loaded), its dry run (which leaves the model to the cache), a
        // one-message plan and the same plan again on the reused model: that last batch is the one moved.
        let (first, loaded_ms) = plan_in(&engine, account, query.clone(), pick.node).await;
        let dry = timed_apply(&engine, account, first.batch_id, None, None).await;
        let (path, node, generation) = {
            let live = dry.model.read().expect("model lock");
            one_message_node(&live, mailbox)
        };
        let axes = [m::Axis::Domain, m::Axis::Sender, m::Axis::Message];
        let one_query = wire_query(&axes, &path, m::ReadFilter::All, Some(generation));
        // The first one-message plan supersedes the big draft (its items become `Cancelled`); the second one only
        // a one-item draft: the difference is the cost of cancelling the earlier draft.
        let (one, one_ms) = plan_in(&engine, account, one_query.clone(), node).await;
        let (_, repeat_ms) = plan_in(&engine, account, one_query, node).await;
        let (plan, reused_ms) = plan_in(&engine, account, query.clone(), pick.node).await;
        (
            (first, loaded_ms),
            (plan, reused_ms),
            dry,
            one,
            one_ms,
            repeat_ms,
        )
    });
    let (plan, plan_reused_ms) = plan_reused;
    let plan_loaded_ms = plan_loaded.1;
    checkpoint(&paths.planned);
    println!(
        "plan of {} messages ({} bytes): {plan_loaded_ms:.0} ms on a loaded model, {plan_reused_ms:.0} ms on a reused one; one-message plan {b10_ms:.0} ms (after a one-message draft {b10_repeat_ms:.0} ms)",
        plan.count, plan.bytes
    );
    if plan.count != pick.eligible || b1_eligible != plan.count || plan_loaded.0.count != plan.count
    {
        missed.push(format!(
            "B1: the replica of freeze keeps {b1_eligible} rows, the engine planned {} (and {} on the loaded model)",
            plan.count, plan_loaded.0.count
        ));
    }
    if b10_plan.count != 1 {
        missed.push(format!(
            "B10: the one-message node planned {} messages",
            b10_plan.count
        ));
    }
    let dry_verify = verify_report(&dry_in.report);
    let dry_ok = dry_verify
        .as_ref()
        .is_some_and(|v| v.verified == plan_loaded.0.count && v.gone == 0 && v.protected == 0)
        && dry_in.report.status.phase == ScanPhase::Done;
    if !dry_ok {
        missed.push(format!(
            "B4: the in-process dry run did not verify every item: {dry_verify:?}"
        ));
    }

    // The UIDs any move of this bench may take: the oracle of the fakes of the next phases.
    let items = Store::open_read_only(&paths.planned)
        .expect("open the planned database")
        .trash_move_items(plan.batch_id)
        .expect("the items");
    let uids: Vec<u32> = items.iter().map(|(i, _)| i.uid).collect();
    let text: String = uids.iter().map(|u| format!("{u}\n")).collect();
    std::fs::write(&paths.allowed, text).expect("write the allowed UIDs");

    // B11: the dry run end to end through the CLI (a new process, model loaded).
    let dry_cli = cli_dry_run(&paths, plan.batch_id);
    let b11_ms = dry_cli["durationMs"].as_u64().unwrap_or(u64::MAX) as f64;
    if dry_cli["report"]["verify"]["verified"].as_u64() != Some(u64::from(plan.count)) {
        missed.push(format!(
            "B11: the CLI dry run did not verify every item: {dry_cli}"
        ));
    }
    let phase_a = base.finish();
    if let Err(e) = &phase_a {
        missed.push(format!("phase without a move: {e}"));
    } else if let Ok(v) = &phase_a
        && (v["selects"] != 0 || v["moves"] != 0)
    {
        missed.push(format!("B11: a dry run selected or moved: {v}"));
    }
    println!(
        "B4 in process: start {:.0} ms, verification and report {:.0} ms; B11 CLI dry run {b11_ms:.0} ms; fake {phase_a:?}",
        dry_in.start_ms, dry_in.after_start_ms
    );

    // B2, B12, B6: store and model, no network.
    let (open_ms, open_ro_ms) = store_open_costs(&paths);
    let sf = store_measures(&paths, plan.batch_id);
    if !sf.digest_matches {
        missed.push("B12: the digest of the run's vector is not the record's".to_owned());
    }
    let rm = local_removal(&paths, plan.batch_id, mailbox);
    if rm.deleted != plan.count {
        missed.push(format!(
            "B6: {} rows deleted for {} items",
            rm.deleted, plan.count
        ));
    }
    let b2_ms = sf.create_ms + sf.create_digest_ms;
    let b6_ms = rm.store_ms + rm.model_ms;
    println!(
        "B2: create_trash_plan {:.0} ms + trash_move_digest {:.1} ms; B12: vector digest {:.1} ms, store digest {:.1} ms (items read {:.0} ms)",
        sf.create_ms,
        sf.create_digest_ms,
        sf.vector_digest_ms,
        sf.store_digest_ms,
        sf.items_read_ms
    );
    println!(
        "B6: {} slices, store {:.0} ms, model {:.0} ms (index {:.0} ms), hold max {:.1} ms p95 {:.1} ms, {} compactions (max {:.1} ms)",
        rm.slices,
        rm.store_ms,
        rm.model_ms,
        rm.index_ms,
        rm.hold_max_ms,
        rm.hold_p95_ms,
        rm.compactions,
        rm.compaction_max_ms
    );

    // ---- Phase B: B5 and B7 through the CLI, a new fake per run.
    let cli_runs: Vec<CliMove> = (0..runs)
        .map(|run| cli_move(&paths, messages, run, plan.batch_id, &plan.confirm_code))
        .collect();
    for (i, r) in cli_runs.iter().enumerate() {
        if r.summary["state"] != "done"
            || r.summary["moved"].as_u64() != Some(u64::from(plan.count))
            || r.summary["failed"] != 0
        {
            missed.push(format!(
                "B5 CLI run {}: not a clean move: {}",
                i + 1,
                r.summary
            ));
        }
        if let Err(e) = fake_moved_ok(&r.fake, plan.count) {
            missed.push(format!("B5 CLI run {}: {e}", i + 1));
        }
    }
    let b5_cli_ms = median_f(cli_runs.iter().map(|r| r.duration_ms as f64).collect());
    let b7_bytes = cli_runs.iter().map(|r| r.peak_rss_bytes).max().unwrap_or(0);

    // ---- Phase C: the move in process, with the stage timeline and the B8 stress loop.
    let fake = fresh_fake(&paths, messages, "in-process");
    let db = paths.copy_of(&paths.planned, "in-process.db");
    let live = rt.block_on(async {
        let engine = engine_for(&paths, &db);
        timed_apply(
            &engine,
            account,
            plan.batch_id,
            Some(&plan.confirm_code),
            Some(STRESS_PERIOD),
        )
        .await
    });
    remove_db(&db);
    let fake_c = fake.finish();
    let live_summary = move_summary(&live.report);
    if !live_summary.is_some_and(|s| s.moved == plan.count && s.failed == 0) {
        missed.push(format!("B5 in process: not a clean move: {live_summary:?}"));
    }
    if let Err(e) = fake_moved_ok(&fake_c, plan.count) {
        missed.push(format!("B5 in process: {e}"));
    }
    if live.shown != Some(plan.count) {
        missed.push(format!(
            "the confirmer was shown {:?} messages, not {}",
            live.shown, plan.count
        ));
    }
    let first_verify_ms = live.asked_ms.unwrap_or(f64::NAN);
    let second_verify_ms = match (live.asked_ms, live.moving_ms) {
        (Some(a), Some(mv)) => mv - a,
        _ => f64::NAN,
    };
    let moving_ms = live
        .moving_ms
        .map_or(f64::NAN, |mv| live.after_start_ms - mv);
    let b8_p95 = percentile_ms(&live.queries, 95);
    println!(
        "B5 in process: total {:.0} ms = start {:.0} + first verification {first_verify_ms:.0} + second verification and commit {second_verify_ms:.0} + moves {moving_ms:.0}; B8 {} queries p95 {b8_p95:.1} ms max {:.1} ms",
        live.total_ms,
        live.start_ms,
        live.queries.len(),
        percentile_ms(&live.queries, 100)
    );

    // ---- Phase D: B9, a CLI move killed half way, resumed in process by a new engine.
    let fake = fresh_fake(&paths, messages, "resume");
    let db = paths.copy_of(&paths.planned, "killed.db");
    // 70 % of the CLI move's own duration lands in its moves (the start, the model load and the verifications
    // come first, the summary and the checkpoint last).
    let kill_after = Duration::from_millis((b5_cli_ms * 0.7) as u64);
    let killed = kill_mid_move(
        &paths,
        &db,
        plan.batch_id,
        &plan.confirm_code,
        u64::from(plan.count / 2),
        kill_after,
    );
    let finished_before_kill = killed.moved >= plan.count;
    let resumed = (!finished_before_kill).then(|| {
        rt.block_on(async {
            let engine = engine_for(&paths, &db);
            timed_apply(
                &engine,
                account,
                plan.batch_id,
                Some(&plan.confirm_code),
                None,
            )
            .await
        })
    });
    remove_db(&db);
    let fake_d = fake.finish();
    let resume_start_ms = resumed.as_ref().map_or(f64::NAN, |r| r.start_ms);
    let resume_moving_ms = resumed
        .as_ref()
        .and_then(|r| r.moving_ms)
        .unwrap_or(f64::NAN);
    let resume_total_ms = resumed.as_ref().map_or(f64::NAN, |r| r.total_ms);
    let b9_ms = resume_start_ms + resume_moving_ms;
    let resumed_summary = resumed.as_ref().and_then(|r| move_summary(&r.report));
    let killed_mid = !killed.exited_before_kill && killed.moved > 0 && killed.moved < plan.count;
    if !killed_mid {
        missed.push(format!(
            "B9: the kill did not land mid-move ({} moved after {} ms, exited before: {})",
            killed.moved,
            kill_after.as_millis(),
            killed.exited_before_kill
        ));
    }
    if let Some(r) = &resumed
        && (!resumed_summary.is_some_and(|s| s.moved == plan.count && s.failed == 0)
            || r.report.status.phase != ScanPhase::Done)
    {
        missed.push(format!(
            "B9: the resumed move did not finish the batch: {resumed_summary:?}"
        ));
    }
    if let Err(e) = fake_moved_ok(&fake_d, plan.count) {
        missed.push(format!("B9: {e}"));
    }
    if killed.sending as usize > SLICE {
        missed.push(format!(
            "B9: {} items were left sending (more than one slice)",
            killed.sending
        ));
    }
    println!(
        "B9: killed after {} ms at {} moved ({} sending, {} queued, {} failed); resume: start {resume_start_ms:.0} ms, first UID MOVE {resume_moving_ms:.0} ms after, {b9_ms:.0} ms in all",
        kill_after.as_millis(),
        killed.moved,
        killed.sending,
        killed.queued,
        killed.failed,
    );

    // ---- Phase E: B14 (a delayed view) and B15 (a rerun that only observes).
    let (b14_block, b15_block) =
        phase_e(&paths, messages, account, mailbox, &plan, &rt, &mut missed);

    // ---- Gates.
    let gate = |missed: &mut Vec<String>, name: &str, got: f64, gate: f64| {
        if got.is_nan() || got > gate {
            missed.push(format!("{name} {got:.1} ms > gate {gate} ms"));
        }
    };
    gate(&mut missed, "B1", b1_ms, B1_GATE_MS);
    gate(&mut missed, "B2", b2_ms, B2_GATE_MS);
    gate(
        &mut missed,
        "B4 (first verification)",
        first_verify_ms,
        B4_GATE_MS,
    );
    gate(
        &mut missed,
        "B4 (second verification)",
        second_verify_ms,
        B4_GATE_MS,
    );
    gate(
        &mut missed,
        "B4 (dry run)",
        dry_in.after_start_ms,
        B4_GATE_MS,
    );
    gate(&mut missed, "B5 (CLI)", b5_cli_ms, B5_GATE_MS);
    gate(&mut missed, "B5 (in process)", live.total_ms, B5_GATE_MS);
    gate(&mut missed, "B6", b6_ms, B6_GATE_MS);
    gate(&mut missed, "B8 p95", b8_p95, B8_GATE_MS);
    gate(&mut missed, "B9", b9_ms, B9_GATE_MS);
    if b7_bytes >= B7_GATE_BYTES {
        missed.push(format!("B7 {b7_bytes} B >= gate {B7_GATE_BYTES} B"));
    }

    let cli_json = |r: &CliMove| {
        json!({
            "durationMs": r.duration_ms,
            "peakRssBytes": r.peak_rss_bytes,
            "bytesDownloaded": r.bytes,
            "summary": r.summary,
            "status": r.status,
            "fake": r.fake.as_ref().map_or_else(|e| json!({ "error": e }), Clone::clone),
        })
    };
    let fake_json = |f: &Result<Value, String>| {
        f.as_ref()
            .map_or_else(|e| json!({ "error": e }), Clone::clone)
    };
    let verify_bytes = dry_in.report.status.bytes_downloaded;
    let report = json!({
        "bench": "trash",
        "spec": "docs/specs/07-trash.md section 13",
        "command": "make bench-trash",
        "date": date,
        "machine": machine(),
        "messages": messages,
        "fake": "separate process, GenMode::Fast (pool of 8,192), trash move mode on, loopback TLS, ByeTooMany over 15; a new process (same seed) for every real move",
        "templateScanMs": template_ms,
        "node": {
            "groupBy": format!("{:?}", pick.group_by),
            "read": format!("{:?}", pick.read),
            "label": pick.label,
            "rows": pick.rows,
            "planned": plan.count,
            "plannedBytes": plan.bytes,
            "slices": plan.count.div_ceil(SLICE as u32),
            "why": "no domain of the Fast fake reaches 100,000 messages (the largest holds about 3 %): the node with the most plannable rows at or under the cap among the label, year and domain levels, read filter off or on read",
            "candidates": candidates,
        },
        "b1": {
            "medianMs": tenth(b1_ms),
            "selectRowsMs": tenth(b1_select_ms),
            "targetMs": B1_TARGET_MS,
            "gateMs": B1_GATE_MS,
            "how": "loaded 1M model: Model::select_rows + node_detail + one walk with the D10 protections and a ten-row heap (the work of freeze, which is crate-private; crates/engine has no bench target); median of 5; its count equals the engine's plan",
            "enginePlanLoadedModelMs": plan_loaded_ms.round(),
            "enginePlanReusedModelMs": plan_reused_ms.round(),
            "enginePlanNote": "Engine::trash_plan end to end: Store::open_existing (open-time validation), fingerprint, select, freeze, create_trash_plan, digest; the loaded figure includes load_model",
        },
        "b2": {
            "createPlanMs": sf.create_ms.round(),
            "digestMs": tenth(sf.create_digest_ms),
            "totalMs": b2_ms.round(),
            "targetMs": B2_TARGET_MS,
            "gateMs": B2_GATE_MS,
            "digestTargetMs": B2_DIGEST_TARGET_MS,
        },
        "b4": {
            "dryRunInProcess": {
                "startMs": dry_in.start_ms.round(),
                "verificationAndReportMs": dry_in.after_start_ms.round(),
                "totalMs": dry_in.total_ms.round(),
                "bytesDownloaded": verify_bytes,
            },
            "firstVerificationMs": first_verify_ms.round(),
            "secondVerificationAndCommitMs": second_verify_ms.round(),
            "targetMs": B4_TARGET_MS,
            "gateMs": B4_GATE_MS,
            "note": "firstVerificationMs: start returned to the confirmer's question (includes the UID index build of sent_among); secondVerificationAndCommitMs: the question to the first moving stage (the second verification, the database digest, the batch state and the classes)",
        },
        "secondVerification": {
            "ms": second_verify_ms.round(),
            "shareOfMoveRun": tenth(100.0 * second_verify_ms / live.total_ms),
            "againstB4TargetPct": tenth(100.0 * second_verify_ms / B4_TARGET_MS),
            "bytesDownloaded": verify_bytes,
            "note": "the amendment's second verification reads the same ids again (about the dry run's bytesDownloaded); B5's target was raised from 20 s to 24 s for it",
        },
        "b5": {
            "cliMedianMs": b5_cli_ms.round(),
            "cliRuns": cli_runs.iter().map(cli_json).collect::<Vec<_>>(),
            "inProcess": {
                "totalMs": live.total_ms.round(),
                "startMs": live.start_ms.round(),
                "firstVerificationMs": first_verify_ms.round(),
                "secondVerificationAndCommitMs": second_verify_ms.round(),
                "movesObservationsRemovalsMs": moving_ms.round(),
                "bytesDownloaded": live.report.status.bytes_downloaded,
                "summary": live_summary.map(|s| json!({ "moved": s.moved, "movedBytes": s.moved_bytes, "gone": s.gone, "protected": s.protected, "failed": s.failed })),
                "fake": fake_json(&fake_c),
                "confirmer": "ScriptedConfirmer::always_confirming, instant",
            },
            "targetMs": B5_TARGET_MS,
            "gateMs": B5_GATE_MS,
        },
        "b6": {
            "slices": rm.slices,
            "rows": rm.rows,
            "rowsDeleted": rm.deleted,
            "storeMs": rm.store_ms.round(),
            "modelMs": rm.model_ms.round(),
            "totalMs": b6_ms.round(),
            "uidIndexBuildMs": tenth(rm.index_ms),
            "writeLockHoldMaxMs": tenth(rm.hold_max_ms),
            "writeLockHoldP95Ms": tenth(rm.hold_p95_ms),
            "compactions": rm.compactions,
            "compactionMaxMs": tenth(rm.compaction_max_ms),
            "targetMs": B6_TARGET_MS,
            "gateMs": B6_GATE_MS,
            "holdTargetMs": B6_HOLD_TARGET_MS,
            "how": "the steps of record_moved through the public API on a copy of the planned 1M database: per 500-UID slice Store::trash_move_apply_moved, then tombstones and the 5 % compaction rule timed as the write-lock hold",
        },
        "b7": {
            "peakRssBytes": b7_bytes,
            "gateBytes": B7_GATE_BYTES,
            "how": "peakRssBytes of whosmailing trash apply --confirm (CliConfirm answers at once, so no time is spent waiting for a window)",
        },
        "b8": {
            "loop": "query_level every 10 ms during the in-process move: domain level limit 200; search \"mail\"; unread only (in turn)",
            "queries": live.queries.len(),
            "p50Ms": tenth(percentile_ms(&live.queries, 50)),
            "p95Ms": tenth(b8_p95),
            "maxMs": tenth(percentile_ms(&live.queries, 100)),
            "targetMs": B8_TARGET_MS,
            "gateMs": B8_GATE_MS,
        },
        "b9": {
            "killedAtMovedEvent": killed.moved_at_kill_event,
            "movedAtKill": killed.moved,
            "sendingAtKill": killed.sending,
            "queuedAtKill": killed.queued,
            "failedAtKill": killed.failed,
            "killedAfterMs": kill_after.as_millis(),
            "resumeStartMs": resume_start_ms.round(),
            "firstMoveAfterStartMs": resume_moving_ms.round(),
            "totalToFirstMoveMs": b9_ms.round(),
            "resumeTotalMs": resume_total_ms.round(),
            "atMostOneSliceResent": killed.sending as usize <= SLICE,
            "fake": fake_json(&fake_d),
            "targetMs": B9_TARGET_MS,
            "gateMs": B9_GATE_MS,
            "how": "whosmailing trash apply --confirm killed at 70 % of the CLI move's duration (or once its progress said half the batch moved); a new engine (fresh model load, as a new process) resumes: trash_apply call to the first moving stage, which includes observing the sending slice and the two verifications of what is left; process start-up itself is not counted",
        },
        "b10": {
            "planMs": tenth(b10_ms),
            "planAfterOneMessageDraftMs": tenth(b10_repeat_ms),
            "storeOpenExistingMs": open_ms.round(),
            "storeOpenReadOnlyMs": open_ro_ms.round(),
            "targetMs": B10_TARGET_MS,
            "note": "Engine::trash_plan of a one-message node on a reused model: includes Store::open_existing with its open-time validation (SECURITY.md), the fingerprint read and create_trash_plan, which cancels the account's earlier draft (planMs: after the draft of the planned node; planAfterOneMessageDraftMs: after a one-item draft)",
        },
        "b11": {
            "cliDryRunMs": b11_ms,
            "targetMs": B11_TARGET_MS,
            "noSelectNoMove": phase_a.as_ref().is_ok_and(|v| v["selects"] == 0 && v["moves"] == 0),
            "fake": fake_json(&phase_a),
            "how": "whosmailing trash apply --json without a code (new process, model loaded); the fake of this phase ends with assert_read_only",
        },
        "b12": {
            "vectorDigestMs": tenth(sf.vector_digest_ms),
            "storeDigestMs": tenth(sf.store_digest_ms),
            "itemsReadMs": tenth(sf.items_read_ms),
            "targetMs": B12_TARGET_MS,
        },
        "b14": b14_block,
        "b15": b15_block,
        "notMeasuredHere": {
            "b3": "cargo bench -p whosmailing-imap --bench trash (crates/imap/benches/README.md)",
            "b13": "render_text and the decision-to-window latency belong to the shell (app/src-tauri), not to this bench",
            "realGmail": "spec 07 section 18: never on the real account",
        },
        "targets": {
            "b1_le_150ms": b1_ms <= B1_TARGET_MS,
            "b2_le_1s": b2_ms <= B2_TARGET_MS,
            "b2_digest_le_60ms": sf.create_digest_ms <= B2_DIGEST_TARGET_MS,
            "b4_le_4s": first_verify_ms <= B4_TARGET_MS && second_verify_ms <= B4_TARGET_MS,
            "b5_le_24s": b5_cli_ms <= B5_TARGET_MS,
            "b6_le_2_5s": b6_ms <= B6_TARGET_MS,
            "b6_hold_le_20ms": rm.hold_max_ms <= B6_HOLD_TARGET_MS,
            "b7_lt_150mb": b7_bytes < B7_GATE_BYTES,
            "b8_p95_le_200ms": b8_p95 <= B8_TARGET_MS,
            "b9_le_3s": b9_ms <= B9_TARGET_MS,
            "b10_le_50ms": b10_ms <= B10_TARGET_MS,
            "b11_le_4_5s": b11_ms <= B11_TARGET_MS,
            "b12_le_60ms": sf.vector_digest_ms <= B12_TARGET_MS && sf.store_digest_ms <= B12_TARGET_MS,
        },
        "missedGates": missed,
    });
    let text = serde_json::to_string_pretty(&report).expect("report JSON") + "\n";
    println!("{text}");
    if record {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/bench");
        let file = dir.join(format!(
            "{date}-trash-{}-{}.json",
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
