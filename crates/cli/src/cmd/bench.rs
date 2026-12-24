//! `whosmailing bench`: end-to-end benchmark (spec §7–8).
//!
//! The parent process generates the demo and writes it to SQLite, then spawns
//! itself as `__bench-load` so the loaded-state memory figures exclude the
//! generator's memory. The child reloads the database [`RELOAD_RUNS`] times
//! (dropping the previous model first; `reload_ms` = median), records the
//! current RSS, times every query and the detail `--iterations` times (after
//! one untimed warm-up run), records the peak RSS and prints a [`LoadReport`]
//! as JSON on stdout.
//!
//! Output (`--json`), field names fixed by spec §8:
//! `{count, seed, threads, gen_ms, write_ms, write_rows_per_s, db_bytes,
//! reload_ms, rss_loaded_mb, peak_rss_loaded_mb, queries: [{name, p50_ms,
//! max_ms}], detail_ms, targets: {reload_lt_2s, query_lt_200ms, rss_lt_150mb}}`
//! plus `iterations`, `reload_runs`, `reload_runs_ms`, `detail_p50_ms`,
//! `peak_rss_write_mb` and `db_path` (only when the database is kept).
//! Memory is in decimal MB; `detail_ms` is the **max** over the iterations.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use whosmailing_model::{
    Axis, BoxFilter, DemoConfig, Model, PathStep, Query, ReadFilter, generate,
};

use crate::args::{BenchArgs, BenchLoadArgs};
use crate::db;
use crate::error::{CliError, EXIT_STORE};
use crate::output::{self, Align, Table, emit, emit_json, fmt_bytes, fmt_int, fmt_ms};
use crate::rss;

/// Number of reloads in the child; `reload_ms` is their median.
pub const RELOAD_RUNS: u32 = 3;
/// Target: reload time.
pub const TARGET_RELOAD_MS: f64 = 2000.0;
/// Target: max time of every query and of the detail.
pub const TARGET_QUERY_MS: f64 = 200.0;
/// Target: peak RSS with the model loaded (decimal MB).
pub const TARGET_RSS_MB: f64 = 150.0;

/// p50 and max of one timed operation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QueryTiming {
    /// Bench name (same names as the Criterion benches of spec §8).
    pub name: String,
    /// Median, ms.
    pub p50_ms: f64,
    /// Maximum, ms.
    pub max_ms: f64,
}

/// JSON printed by the `__bench-load` child.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoadReport {
    /// Rows loaded.
    pub rows: u32,
    /// Median `load_model` time, ms.
    pub reload_ms: f64,
    /// Every `load_model` time, ms.
    pub reload_runs_ms: Vec<f64>,
    /// Current RSS right after the last reload, MB.
    pub rss_loaded_mb: Option<f64>,
    /// Peak RSS of the child at the end (reloads + queries), MB.
    pub peak_rss_loaded_mb: Option<f64>,
    /// Query timings.
    pub queries: Vec<QueryTiming>,
    /// Detail of the top domain: max, ms.
    pub detail_ms: f64,
    /// Detail of the top domain: median, ms.
    pub detail_p50_ms: f64,
}

/// Pass/fail of the spec §8 targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Targets {
    /// `reload_ms < 2000`.
    pub reload_lt_2s: bool,
    /// Every query `max_ms` and `detail_ms` < 200.
    pub query_lt_200ms: bool,
    /// `peak_rss_loaded_mb < 150` (false when unmeasurable).
    pub rss_lt_150mb: bool,
}

impl Targets {
    /// Names of the missed targets.
    pub fn missed(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        if !self.reload_lt_2s {
            v.push("reload_lt_2s");
        }
        if !self.query_lt_200ms {
            v.push("query_lt_200ms");
        }
        if !self.rss_lt_150mb {
            v.push("rss_lt_150mb");
        }
        v
    }
}

/// Full `bench` report.
#[derive(Clone, Debug, Serialize)]
pub struct BenchReport {
    /// Demo messages.
    pub count: u32,
    /// RNG seed.
    pub seed: u64,
    /// Worker threads available to rayon.
    pub threads: usize,
    /// Timed iterations per query.
    pub iterations: u32,
    /// Demo generation, ms.
    pub gen_ms: f64,
    /// Create + `save_model` (checkpoint included), ms.
    pub write_ms: f64,
    /// Rows written per second.
    pub write_rows_per_s: f64,
    /// Database file size after the checkpoint.
    pub db_bytes: u64,
    /// Median reload, ms.
    pub reload_ms: f64,
    /// Number of reloads.
    pub reload_runs: u32,
    /// Every reload, ms.
    pub reload_runs_ms: Vec<f64>,
    /// Current RSS after reload (child), MB.
    pub rss_loaded_mb: Option<f64>,
    /// Peak RSS of the child, MB.
    pub peak_rss_loaded_mb: Option<f64>,
    /// Peak RSS of the parent after generation + write, MB.
    pub peak_rss_write_mb: Option<f64>,
    /// Query timings.
    pub queries: Vec<QueryTiming>,
    /// Detail max, ms.
    pub detail_ms: f64,
    /// Detail median, ms.
    pub detail_p50_ms: f64,
    /// Targets.
    pub targets: Targets,
    /// Database path when it is kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub db_path: Option<PathBuf>,
}

/// Worker threads rayon will use (`RAYON_NUM_THREADS`, else available parallelism).
fn rayon_threads() -> usize {
    std::env::var("RAYON_NUM_THREADS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from))
}

/// Runs `bench`.
///
/// # Errors
/// Store errors (3), child failure (1 or 3), missed target with `--check` (5).
pub fn run(a: &BenchArgs, json: bool) -> Result<(), CliError> {
    let threads = rayon_threads();
    crate::cmd::ensure_rows_fit(a.count)?;
    // Without `--db`: a private temporary directory (random name, created
    // exclusively, mode 0700 on Unix), removed on drop unless `--keep`.
    let (db_path, mut guard) = match &a.db {
        Some(p) => {
            db::prepare_new(p, false)?;
            (p.clone(), None)
        }
        None => {
            let dir = tempfile::Builder::new()
                .prefix("whosmailing-bench-")
                .tempdir()
                .map_err(|e| {
                    CliError::store("io", format!("cannot create a temporary directory: {e}"))
                })?;
            (dir.path().join("bench.db"), Some(dir))
        }
    };

    let cfg = DemoConfig {
        seed: a.seed,
        count: a.count,
        ..DemoConfig::default()
    };
    let t = Instant::now();
    let model = generate(&cfg);
    let gen_ms = ms_since(t);

    let t = Instant::now();
    let saved = db::create_and_save(&db_path, &model, &cfg.account, a.seed, false)?;
    let write_ms = ms_since(t);
    drop(model);
    let peak_rss_write_mb = rss::peak_rss_bytes().map(rss::to_mb);
    let (db_bytes, _) = db::file_sizes(&db_path);

    let child = spawn_load(&db_path, a.iterations)?;

    let max_query = child
        .queries
        .iter()
        .map(|q| q.max_ms)
        .fold(child.detail_ms, f64::max);
    let targets = Targets {
        reload_lt_2s: child.reload_ms < TARGET_RELOAD_MS,
        query_lt_200ms: max_query < TARGET_QUERY_MS,
        rss_lt_150mb: child
            .peak_rss_loaded_mb
            .is_some_and(|mb| mb < TARGET_RSS_MB),
    };
    let keep = a.db.is_some() || a.keep;
    if a.keep {
        // Disarm the removal: the directory stays and its path is reported.
        if let Some(dir) = guard.take() {
            let _ = dir.keep();
        }
    }
    let report = BenchReport {
        count: a.count,
        seed: a.seed,
        threads,
        iterations: a.iterations,
        gen_ms,
        write_ms,
        write_rows_per_s: if write_ms > 0.0 {
            (f64::from(saved.rows) / (write_ms / 1000.0)).round()
        } else {
            0.0
        },
        db_bytes,
        reload_ms: child.reload_ms,
        reload_runs: RELOAD_RUNS,
        reload_runs_ms: child.reload_runs_ms,
        rss_loaded_mb: child.rss_loaded_mb,
        peak_rss_loaded_mb: child.peak_rss_loaded_mb,
        peak_rss_write_mb,
        queries: child.queries,
        detail_ms: child.detail_ms,
        detail_p50_ms: child.detail_p50_ms,
        targets,
        db_path: keep.then_some(db_path),
    };
    if json {
        emit_json(&report)?;
    } else {
        emit(&render(&report))?;
    }
    drop(guard);
    let missed = report.targets.missed();
    if a.check && !missed.is_empty() {
        return Err(CliError::CheckFailed(format!(
            "benchmark targets missed: {}",
            missed.join(", ")
        )));
    }
    Ok(())
}

/// Spawns `whosmailing __bench-load` and parses its JSON report.
fn spawn_load(db_path: &Path, iterations: u32) -> Result<LoadReport, CliError> {
    let exe = std::env::current_exe()?;
    let out = Command::new(exe)
        .arg("__bench-load")
        .arg("--db")
        .arg(db_path)
        .arg("--iterations")
        .arg(iterations.to_string())
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()?;
    if !out.status.success() {
        let msg = format!("benchmark child process failed ({})", out.status);
        return Err(if out.status.code() == Some(i32::from(EXIT_STORE)) {
            CliError::store("childFailed", msg)
        } else {
            CliError::Internal(anyhow::anyhow!(msg))
        });
    }
    serde_json::from_slice(&out.stdout).map_err(|e| {
        CliError::Internal(anyhow::anyhow!(
            "invalid report from the child process: {e}"
        ))
    })
}

/// Runs the hidden `__bench-load` child: always prints a [`LoadReport`] as JSON.
///
/// # Errors
/// Store errors (3); query errors (4) would mean a model bug.
pub fn run_load(a: &BenchLoadArgs) -> Result<(), CliError> {
    let mut model: Option<Model> = None;
    let mut runs = Vec::with_capacity(RELOAD_RUNS as usize);
    for _ in 0..RELOAD_RUNS {
        drop(model.take());
        let l = db::load(&a.db)?;
        runs.push(l.load_ms);
        model = Some(l.model);
    }
    let rss_loaded_mb = rss::current_rss_bytes().map(rss::to_mb);
    let Some(model) = model else {
        return Err(CliError::Internal(anyhow::anyhow!("no reload performed")));
    };

    let (queries, detail_q, top) = bench_queries(&model)?;
    let mut timings = Vec::with_capacity(queries.len());
    for (name, q) in &queries {
        let samples = time_n(a.iterations, || model.query_level(q).map(drop))?;
        timings.push(QueryTiming {
            name: (*name).to_owned(),
            p50_ms: median(&samples),
            max_ms: max(&samples),
        });
    }
    let detail = time_n(a.iterations, || model.node_detail(&detail_q, top).map(drop))?;
    let peak_rss_loaded_mb = rss::peak_rss_bytes().map(rss::to_mb);

    emit_json(&LoadReport {
        rows: model.len(),
        reload_ms: median(&runs),
        reload_runs_ms: runs,
        rss_loaded_mb,
        peak_rss_loaded_mb,
        queries: timings,
        detail_ms: max(&detail),
        detail_p50_ms: median(&detail),
    })
}

fn q(group_by: &[Axis]) -> Query {
    Query {
        group_by: group_by.to_vec(),
        ..Query::default()
    }
}

/// The timed queries (same set and names as `crates/model/benches/aggregate.rs`),
/// the detail query and the top-domain step.
#[allow(clippy::type_complexity)]
fn bench_queries(m: &Model) -> Result<(Vec<(&'static str, Query)>, Query, PathStep), CliError> {
    let top = m
        .query_level(&q(&[Axis::Domain]))?
        .nodes
        .first()
        .map(|n| n.key)
        .ok_or_else(|| CliError::Internal(anyhow::anyhow!("empty model: no top domain")))?;
    let top_step = PathStep {
        axis: Axis::Domain,
        key: top,
    };
    let list = vec![
        ("level/domain", q(&[Axis::Domain])),
        ("level/sender", q(&[Axis::Sender])),
        ("level/subdomain", q(&[Axis::Subdomain])),
        ("level/year", q(&[Axis::Year])),
        ("level/label", q(&[Axis::Label])),
        (
            "level/message_top_domain",
            Query {
                path: vec![top_step],
                generation: Some(m.generation()),
                ..q(&[Axis::Domain, Axis::Message])
            },
        ),
        (
            "drill/domain_sender",
            Query {
                path: vec![top_step],
                ..q(&[Axis::Domain, Axis::Sender, Axis::Message])
            },
        ),
        (
            "filter/unread_sent_domain",
            Query {
                box_filter: BoxFilter::Sent,
                read: ReadFilter::Unread,
                ..q(&[Axis::Domain])
            },
        ),
        (
            "search/sender_gmail",
            Query {
                search: Some("gmail".to_owned()),
                ..q(&[Axis::Sender])
            },
        ),
    ];
    Ok((
        list,
        q(&[Axis::Domain, Axis::Sender, Axis::Message]),
        top_step,
    ))
}

fn ms_since(t: Instant) -> f64 {
    output::ms(t.elapsed())
}

/// One untimed warm-up, then `n` timed runs (ms).
fn time_n<E>(n: u32, mut f: impl FnMut() -> Result<(), E>) -> Result<Vec<f64>, CliError>
where
    CliError: From<E>,
{
    f()?;
    let mut v = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let t = Instant::now();
        f()?;
        v.push(ms_since(t));
    }
    Ok(v)
}

/// Median (lower middle for an even count); 0 for an empty slice.
fn median(v: &[f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    s[(s.len() - 1) / 2]
}

fn max(v: &[f64]) -> f64 {
    v.iter().copied().fold(0.0, f64::max)
}

fn fmt_mb(v: Option<f64>) -> String {
    v.map_or_else(|| "n/a".to_owned(), |mb| format!("{mb:.1} MB"))
}

fn pass(ok: bool) -> &'static str {
    if ok { "ok" } else { "MISSED" }
}

/// Human rendering of a [`BenchReport`].
fn render(r: &BenchReport) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{} messages, seed {:#x}, {} threads, {} iterations",
        fmt_int(u64::from(r.count)),
        r.seed,
        r.threads,
        r.iterations
    );
    let _ = writeln!(out, "generate      {}", fmt_ms(r.gen_ms));
    let _ = writeln!(
        out,
        "write         {} ({} rows/s), db {}",
        fmt_ms(r.write_ms),
        fmt_int(r.write_rows_per_s as u64),
        fmt_bytes(r.db_bytes)
    );
    let _ = writeln!(
        out,
        "reload        {} (median of {})  [{}]",
        fmt_ms(r.reload_ms),
        r.reload_runs,
        pass(r.targets.reload_lt_2s)
    );
    let _ = writeln!(
        out,
        "rss loaded    {}, peak {}  [{}]; peak during write {}",
        fmt_mb(r.rss_loaded_mb),
        fmt_mb(r.peak_rss_loaded_mb),
        pass(r.targets.rss_lt_150mb),
        fmt_mb(r.peak_rss_write_mb)
    );
    let mut t = Table::new(&[
        ("query", Align::Left),
        ("p50", Align::Right),
        ("max", Align::Right),
    ]);
    for qt in &r.queries {
        t.row(vec![qt.name.clone(), fmt_ms(qt.p50_ms), fmt_ms(qt.max_ms)]);
    }
    t.row(vec![
        "detail/top_domain".to_owned(),
        fmt_ms(r.detail_p50_ms),
        fmt_ms(r.detail_ms),
    ]);
    out.push('\n');
    t.render(&mut out);
    let _ = writeln!(
        out,
        "\nqueries < 200 ms  [{}]",
        pass(r.targets.query_lt_200ms)
    );
    if let Some(p) = &r.db_path {
        let _ = writeln!(out, "database kept at {}", output::display_path(p));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn median_and_max() {
        assert_eq!(median(&[]), 0.0);
        assert_eq!(median(&[3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(&[4.0, 1.0, 3.0, 2.0]), 2.0);
        assert_eq!(max(&[1.0, 5.0, 2.0]), 5.0);
    }

    #[test]
    fn missed_targets() {
        let t = Targets {
            reload_lt_2s: true,
            query_lt_200ms: false,
            rss_lt_150mb: false,
        };
        assert_eq!(t.missed(), vec!["query_lt_200ms", "rss_lt_150mb"]);
    }

    #[test]
    fn bench_queries_run_on_small_demo() {
        let m = generate(&DemoConfig {
            count: 3_000,
            ..DemoConfig::default()
        });
        let (list, detail, top) = bench_queries(&m).unwrap();
        assert_eq!(list.len(), 9);
        for (name, q) in &list {
            assert!(m.query_level(q).is_ok(), "{name}");
        }
        assert!(m.node_detail(&detail, top).is_ok());
    }
}
