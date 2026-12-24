//! `whosmailing demo generate`: generate a demo mailbox and save it to a new
//! database (refuses an existing non-empty file unless `--force`).

use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Instant;

use serde::Serialize;
use whosmailing_model::{DemoConfig, ModelStats, generate};

use crate::args::DemoGenerateArgs;
use crate::db;
use crate::error::CliError;
use crate::output::{emit, emit_json, fmt_bytes, fmt_int, fmt_ms};

/// JSON of `demo generate`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DemoReport {
    /// Database path as given.
    pub path: PathBuf,
    /// Messages generated.
    pub count: u32,
    /// RNG seed.
    pub seed: u64,
    /// Generation time, ms.
    pub gen_ms: f64,
    /// `save_model` time (checkpoint included), ms.
    pub save_ms: f64,
    /// Rows written.
    pub rows_written: u32,
    /// Write transactions.
    pub transactions: u32,
    /// Database file size after the checkpoint.
    pub db_bytes: u64,
    /// Model statistics.
    pub stats: ModelStats,
}

/// Runs `demo generate`.
///
/// # Errors
/// Store errors (exit 3), including an existing non-empty database without `--force`.
pub fn generate_cmd(a: &DemoGenerateArgs, json: bool) -> Result<(), CliError> {
    // One run at a time per target database, from validation to the final save
    // (released on drop, also when the process dies): a second run fails fast
    // with `busy` instead of racing the first one's backup and rename.
    let _lock = db::lock_target(&a.db)?;
    // Check before spending time on generation.
    db::check_new(&a.db, a.force)?;
    crate::cmd::ensure_rows_fit(a.count)?;
    let cfg = DemoConfig {
        seed: a.seed,
        count: a.count,
        ..DemoConfig::default()
    };
    let t = Instant::now();
    let model = generate(&cfg);
    let gen_ms = crate::output::ms(t.elapsed());
    let saved = db::create_and_save(&a.db, &model, &cfg.account, a.seed, a.force)?;
    let (db_bytes, _) = db::file_sizes(&a.db);
    let r = DemoReport {
        path: a.db.clone(),
        count: a.count,
        seed: a.seed,
        gen_ms,
        save_ms: saved.save_ms,
        rows_written: saved.rows,
        transactions: saved.transactions,
        db_bytes,
        stats: model.stats(),
    };
    if json {
        return emit_json(&r);
    }
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Generated {} demo messages (seed {:#x}) in {}",
        fmt_int(u64::from(r.count)),
        r.seed,
        fmt_ms(r.gen_ms)
    );
    let _ = writeln!(
        out,
        "Saved {} rows in {} transactions in {} -> {} ({})",
        fmt_int(u64::from(r.rows_written)),
        r.transactions,
        fmt_ms(r.save_ms),
        crate::output::display_path(&r.path),
        fmt_bytes(r.db_bytes)
    );
    let s = &r.stats;
    let _ = writeln!(
        out,
        "{}, {} unread, {} addresses, {} domains, {} labels",
        fmt_bytes(s.bytes),
        fmt_int(u64::from(s.unread)),
        fmt_int(u64::from(s.addresses)),
        fmt_int(u64::from(s.domains)),
        fmt_int(u64::from(s.labels))
    );
    emit(&out)
}
