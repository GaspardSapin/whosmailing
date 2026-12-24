//! `make bench-sync`: the end-to-end sync benchmark of spec `docs/specs/05-sync.md` section 13 (S1 to S7), on
//! 1,000,000 fake messages. Ignored by default; run it in release with nothing else building:
//!
//! ```sh
//! CARGO_TARGET_DIR=target/bench-sync cargo test --release -p whosmailing-cli --features fake-endpoints \
//!     --test bench_sync -- --ignored --nocapture
//! ```
//!
//! The fake Gmail runs in a **separate process** (this test binary started again in child mode, see
//! [`fake_gmail_child`]) in `GenMode::Fast`, so neither its memory nor its CPU is counted in the syncing process,
//! which is the real `whosmailing sync --json` (`--fake-gmail`). A first fake process (no mutation) serves the sign-in
//! and the full scan that fills a template database. Then, for each scenario, a **new fake process** starts with
//! the same layout seed plus a mutation plan (`MutationPlan`, a seeded recipe: the same plan on the same layout
//! gives the same mutations in any process) and `RUNS` syncs run on fresh copies of the template, so each one
//! loads its model from the database, the worst case of D14.
//!
//! Scenarios: S1 no change, S2 1 % read-state changes, S3 10,000 new messages, S4 1 % deletions (the expunge does
//! not bump the modseq, so the count gate and the search path find them), S5 the three at once, S6 every message
//! changed (the read state of all of them toggles; recorded only, it is the cost of a full flag re-read, not the
//! reset path, which needs a server that lowers its `HIGHESTMODSEQ`). S7 is the peak RSS of every run.
//!
//! The result is written to `docs/bench/<date>-sync-<os>-<arch>.json`. A missed gate (S1 over 4 s or 16 KB, S2
//! over 10 s or 3 MB, S3 over 8 s or 6 MB, S4 over 15 s or 12 MB, S7 at or over 150 MB, or a sync whose counters
//! do not match the plan) fails the test after the file is written (cargo exits 101, like `bench-scan`).
//!
//! Knobs (environment): `WHOSMAILING_BENCH_SYNC_MESSAGES` (default 1,000,000), `WHOSMAILING_BENCH_SYNC_RUNS` (default
//! 3), `WHOSMAILING_BENCH_SYNC_NO_RECORD=1` (do not write `docs/bench/`).

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use whosmailing_engine::{EngineConfig, FakeConnection};

/// The environment variable that turns this test binary into the fake Gmail process; its value is the path of
/// the connection file to write.
const CHILD_ENV: &str = "WHOSMAILING_BENCH_SYNC_FAKE_OUT";
/// The mutation plan the child applies after it started (`MutationPlan` text form); absent = none.
const PLAN_ENV: &str = "WHOSMAILING_BENCH_SYNC_PLAN";
/// The one account of the fake.
const EMAIL: &str = "a@gmail.com";
/// The mailbox the plans mutate.
const ALL_MAIL: &str = "[Gmail]/All Mail";
const DEFAULT_MESSAGES: u32 = 1_000_000;
const DEFAULT_RUNS: usize = 3;
/// Connections of the sync (the tail uses them; the other stages use one).
const CONNECTIONS: &str = "8";
/// Seed of the fake's layout (the same in every process).
const LAYOUT_SEED: u64 = 4_242;
/// Seed of the plans.
const PLAN_SEED: u64 = 7;
/// Fixed tokens, so that a new fake process accepts the refresh token the template database holds.
const ACCESS: &str = "bench-access-token";
const REFRESH: &str = "bench-refresh-token";
/// Gate of S7: under 150 MB (decimal).
const S7_GATE_BYTES: u64 = 150_000_000;

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

// ---------------------------------------------------------------------------------------------------------------
// The fake Gmail process
// ---------------------------------------------------------------------------------------------------------------

/// Child mode: when [`CHILD_ENV`] is set, serves a fake Gmail with `WHOSMAILING_BENCH_SYNC_MESSAGES` messages (and
/// the plan of [`PLAN_ENV`] applied) until stdin closes. Without it, does nothing.
#[test]
#[ignore = "child process of the sync benchmark"]
fn fake_gmail_child() {
    use whosmailing_fake_imap::{
        FakeAccount, FakeConfig, FakeGmail, Fault, GenMode, Locale, MessageLayout, MutationPlan,
        Profile,
    };
    let Some(out) = std::env::var_os(CHILD_ENV) else {
        return;
    };
    let messages = u32::try_from(env_u64(
        "WHOSMAILING_BENCH_SYNC_MESSAGES",
        u64::from(DEFAULT_MESSAGES),
    ))
    .expect("message count");
    let plan: Option<MutationPlan> = std::env::var(PLAN_ENV)
        .ok()
        .map(|text| text.parse().expect("a valid mutation plan"));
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
                .fixed_tokens(ACCESS, REFRESH)
                .account(account),
        )
        .await
        .expect("start the fake Gmail");
        fake.set_faults(vec![Fault::ByeTooMany { over: 15 }]);
        let report = plan.map(|plan| {
            fake.mutate_plan(EMAIL, ALL_MAIL, &plan)
                .expect("apply the mutation plan")
        });
        eprintln!(
            "fake-gmail child: {messages} messages built in {} ms, plan {report:?}",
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
        fake.shutdown().await;
    });
}

/// The fake Gmail child; killed on drop.
struct FakeProcess {
    child: Child,
}

impl FakeProcess {
    /// Starts a fake that writes `conn` once it serves (an older file is removed first, so that the file is the
    /// proof the new process is ready).
    fn start(conn: &Path, messages: u32, plan: Option<&str>) -> FakeProcess {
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
        .env("WHOSMAILING_BENCH_SYNC_MESSAGES", messages.to_string())
        .env_remove(PLAN_ENV)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit());
        if let Some(plan) = plan {
            cmd.env(PLAN_ENV, plan);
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
            .prefix("bench-sync-")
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

    /// A fresh copy of the scanned database.
    fn fresh_db(&self, name: &str) -> PathBuf {
        let db = self.dir.join(name);
        remove_db(&db);
        std::fs::copy(&self.template, &db).expect("copy the template database");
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

/// `auth login` into the database `db`, playing the browser. A new fake process knows no grant, so each scenario
/// signs in once more (into a throwaway database: the fixed tokens make the credential store entry the same).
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

/// The full scan that fills the template, then a checkpoint so that copying the main file alone copies all.
fn scan_template(paths: &Paths, messages: u32) {
    let out = whosmailing(
        paths,
        &paths.template,
        &[
            "scan",
            "--connections",
            CONNECTIONS,
            "--json",
            "--no-progress",
        ],
    )
    .stdin(Stdio::null())
    .output()
    .expect("spawn whosmailing scan");
    assert!(
        out.status.success(),
        "the template scan failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(&out.stdout).expect("scan JSON");
    assert_eq!(v["report"]["status"]["kind"], "scan", "{v}");
    assert_eq!(
        v["report"]["status"]["messagesDone"].as_u64(),
        Some(u64::from(messages)),
        "{v}"
    );
    let mut store =
        whosmailing_store::Store::open_existing(&paths.template).expect("open the template");
    store.checkpoint().expect("checkpoint the template");
}

/// One `whosmailing sync` run.
struct Run {
    duration_ms: u64,
    wall_ms: u64,
    peak_rss_bytes: u64,
    bytes: u64,
    sync: Value,
}

fn cli_sync(paths: &Paths, scenario: &str, run: usize) -> Run {
    let db = paths.fresh_db(&format!("{scenario}-{run}.db"));
    let started = Instant::now();
    let out = whosmailing(
        paths,
        &db,
        &[
            "sync",
            "--connections",
            CONNECTIONS,
            "--seed",
            &(run + 1).to_string(),
            "--json",
            "--no-progress",
        ],
    )
    .stdin(Stdio::null())
    .output()
    .expect("spawn whosmailing sync");
    let wall_ms = millis(started.elapsed());
    assert!(
        out.status.success(),
        "sync failed ({:?}): {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(&out.stdout).expect("sync JSON");
    assert_eq!(v["report"]["status"]["phase"], "done", "{v}");
    assert_eq!(v["report"]["status"]["kind"], "sync", "{v}");
    let r = Run {
        duration_ms: v["durationMs"].as_u64().expect("durationMs"),
        wall_ms,
        peak_rss_bytes: v["peakRssBytes"].as_u64().unwrap_or(0),
        bytes: v["report"]["status"]["bytesDownloaded"]
            .as_u64()
            .unwrap_or(0),
        sync: v["report"]["status"]["sync"].clone(),
    };
    remove_db(&db);
    println!(
        "sync  {scenario:<8} run {}: {} ms (wall {} ms), {:.2} MB downloaded, peak RSS {:.1} MB, {}",
        run + 1,
        r.duration_ms,
        r.wall_ms,
        r.bytes as f64 / 1e6,
        r.peak_rss_bytes as f64 / 1e6,
        r.sync
    );
    r
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

fn median(mut v: Vec<u64>) -> u64 {
    v.sort_unstable();
    v.get(v.len() / 2).copied().unwrap_or(0)
}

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

// ---------------------------------------------------------------------------------------------------------------
// The scenarios
// ---------------------------------------------------------------------------------------------------------------

/// What a scenario changes, the counters its sync must report, and its limits.
struct Scenario {
    /// Key in the JSON file.
    name: &'static str,
    /// The measure of the spec (`S1` ..).
    id: &'static str,
    /// `MutationPlan` text, `None` for no mutation.
    plan: Option<String>,
    /// Expected share of the mailbox read as `updated` (basis points), `0` for none.
    updated_bp: u64,
    /// Expected share removed (basis points).
    removed_bp: u64,
    /// Expected new messages.
    new_messages: u64,
    /// Gate on the duration in milliseconds, `None` = recorded only.
    gate_ms: Option<u64>,
    /// Target of the spec in milliseconds.
    target_ms: u64,
    /// Gate on the bytes downloaded, `None` = recorded only.
    gate_bytes: Option<u64>,
}

fn scenarios() -> Vec<Scenario> {
    let plan = |keys: &str| Some(format!("seed={PLAN_SEED},{keys}"));
    vec![
        Scenario {
            name: "noChange",
            id: "S1",
            plan: None,
            updated_bp: 0,
            removed_bp: 0,
            new_messages: 0,
            gate_ms: Some(4_000),
            target_ms: 2_000,
            gate_bytes: Some(16 * 1024),
        },
        Scenario {
            name: "flags1pct",
            id: "S2",
            plan: plan("flag_bp=100"),
            updated_bp: 100,
            removed_bp: 0,
            new_messages: 0,
            gate_ms: Some(10_000),
            target_ms: 4_000,
            gate_bytes: Some(3_000_000),
        },
        Scenario {
            name: "new10k",
            id: "S3",
            plan: Some("append=10000".to_owned()),
            updated_bp: 0,
            removed_bp: 0,
            new_messages: 10_000,
            gate_ms: Some(8_000),
            target_ms: 3_000,
            gate_bytes: Some(6_000_000),
        },
        Scenario {
            name: "deletes1pct",
            id: "S4",
            plan: plan("delete_bp=100"),
            updated_bp: 0,
            removed_bp: 100,
            new_messages: 0,
            gate_ms: Some(15_000),
            target_ms: 6_000,
            gate_bytes: Some(12_000_000),
        },
        Scenario {
            name: "allThree",
            id: "S5",
            plan: plan("flag_bp=100,delete_bp=100,append=10000"),
            updated_bp: 100,
            removed_bp: 100,
            new_messages: 10_000,
            gate_ms: None,
            target_ms: 9_000,
            gate_bytes: None,
        },
        Scenario {
            name: "everyMessageChanged",
            id: "S6",
            plan: plan("flag_bp=10000"),
            updated_bp: 10_000,
            removed_bp: 0,
            new_messages: 0,
            gate_ms: None,
            target_ms: 12_000,
            gate_bytes: None,
        },
    ]
}

/// `got` is within 5 % of `expected` (or equal when `expected` is small).
fn near(got: u64, expected: u64) -> bool {
    got.abs_diff(expected) <= expected / 20
}

#[test]
#[ignore = "1M-message sync benchmark (minutes, release): make bench-sync"]
fn bench_sync() {
    let messages = u32::try_from(env_u64(
        "WHOSMAILING_BENCH_SYNC_MESSAGES",
        u64::from(DEFAULT_MESSAGES),
    ))
    .expect("message count");
    let runs = usize::try_from(env_u64("WHOSMAILING_BENCH_SYNC_RUNS", DEFAULT_RUNS as u64))
        .unwrap_or(DEFAULT_RUNS)
        .max(1);
    let record = std::env::var_os("WHOSMAILING_BENCH_SYNC_NO_RECORD").is_none();
    let date = today();
    let paths = Paths::new();

    // The template: sign in and scan everything once, against an unmodified fake.
    {
        let _base = FakeProcess::start(&paths.conn, messages, None);
        login(&paths, &paths.template);
        let started = Instant::now();
        scan_template(&paths, messages);
        println!(
            "template scan of {messages} messages: {} ms",
            started.elapsed().as_millis()
        );
    }

    let mut missed: Vec<String> = Vec::new();
    let mut results = serde_json::Map::new();
    let mut worst_rss = 0_u64;
    for sc in scenarios() {
        let _fake = FakeProcess::start(&paths.conn, messages, sc.plan.as_deref());
        let throwaway = paths.dir.join(format!("login-{}.db", sc.name));
        login(&paths, &throwaway);
        remove_db(&throwaway);
        let list: Vec<Run> = (0..runs).map(|r| cli_sync(&paths, sc.name, r)).collect();
        let ms = median(list.iter().map(|r| r.duration_ms).collect());
        let bytes = list.iter().map(|r| r.bytes).max().unwrap_or(0);
        let rss = list.iter().map(|r| r.peak_rss_bytes).max().unwrap_or(0);
        worst_rss = worst_rss.max(rss);

        // The counters must match the plan, or the timing measures something else.
        let m = u64::from(messages);
        for r in &list {
            let s = &r.sync;
            let counter = |k: &str| s[k].as_u64().unwrap_or(u64::MAX);
            let ok = s["complete"] == true
                && counter("newMessages") == sc.new_messages
                && near(counter("updated"), m * sc.updated_bp / 10_000)
                && near(counter("removed"), m * sc.removed_bp / 10_000)
                && (s["upToDate"] == true) == sc.plan.is_none();
            if !ok {
                missed.push(format!(
                    "{} {}: counters do not match the plan: {s}",
                    sc.id, sc.name
                ));
            }
        }
        if let Some(gate) = sc.gate_ms
            && ms > gate
        {
            missed.push(format!(
                "{} {}: {ms} ms over the {gate} ms gate",
                sc.id, sc.name
            ));
        }
        if let Some(gate) = sc.gate_bytes
            && bytes > gate
        {
            missed.push(format!(
                "{} {}: {bytes} B over the {gate} B gate",
                sc.id, sc.name
            ));
        }
        results.insert(
            sc.name.to_owned(),
            json!({
                "measure": sc.id,
                "plan": sc.plan,
                "medianMs": ms,
                "targetMs": sc.target_ms,
                "gateMs": sc.gate_ms,
                "bytesDownloaded": bytes,
                "gateBytes": sc.gate_bytes,
                "peakRssBytes": rss,
                "runsMs": list.iter().map(|r| r.duration_ms).collect::<Vec<_>>(),
                "wallMs": list.iter().map(|r| r.wall_ms).collect::<Vec<_>>(),
                "sync": list.first().map(|r| r.sync.clone()),
                "withinTarget": ms <= sc.target_ms,
            }),
        );
    }
    if worst_rss >= S7_GATE_BYTES {
        missed.push(format!(
            "S7: peak RSS {worst_rss} B at or over {S7_GATE_BYTES} B"
        ));
    }

    let report = json!({
        "bench": "sync",
        "command": "make bench-sync",
        "date": date,
        "messages": messages,
        "runs": runs,
        "connections": CONNECTIONS.parse::<u8>().unwrap_or(0),
        "fake": "separate process per scenario, GenMode::Fast, loopback TLS, mutation plan applied at start",
        "model": "loaded from the database at every run (a second CLI process)",
        "machine": machine(),
        "scenarios": results,
        "s7": { "peakRssBytes": worst_rss, "gateBytes": S7_GATE_BYTES, "ok": worst_rss < S7_GATE_BYTES },
        "missedGates": missed,
    });
    let text = serde_json::to_string_pretty(&report).expect("report JSON") + "\n";
    println!("{text}");
    if record {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/bench");
        let file = dir.join(format!(
            "{date}-sync-{}-{}.json",
            std::env::consts::OS,
            std::env::consts::ARCH
        ));
        std::fs::write(&file, text).expect("write the bench file");
        println!("recorded {}", file.display());
    }
    assert!(missed.is_empty(), "gated targets missed: {missed:?}");
}
