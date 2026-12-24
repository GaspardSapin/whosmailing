//! `whosmailing info`: schema version, `ModelStats` and file sizes of a database.

use std::fmt::Write as _;
use std::path::PathBuf;

use serde::Serialize;
use whosmailing_model::ModelStats;

use crate::args::InfoArgs;
use crate::db;
use crate::error::CliError;
use crate::output::{emit, emit_json, fmt_bytes, fmt_int, fmt_ms};

/// JSON of `info`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InfoReport {
    /// Database path as given.
    pub path: PathBuf,
    /// `PRAGMA user_version`.
    pub schema_version: u32,
    /// Size of the database file.
    pub db_bytes: u64,
    /// Size of its `-wal` file (0 when absent).
    pub wal_bytes: u64,
    /// Time to load the model, in milliseconds.
    pub load_ms: f64,
    /// Model statistics.
    pub stats: ModelStats,
}

/// Runs `info`.
///
/// # Errors
/// Store errors (exit 3).
pub fn run(a: &InfoArgs, json: bool) -> Result<(), CliError> {
    let loaded = db::load(&a.db)?;
    let (db_bytes, wal_bytes) = db::file_sizes(&a.db);
    let r = InfoReport {
        path: a.db.clone(),
        schema_version: loaded.schema_version,
        db_bytes,
        wal_bytes,
        load_ms: loaded.load_ms,
        stats: loaded.model.stats(),
    };
    if json {
        return emit_json(&r);
    }
    let s = &r.stats;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Database      {}",
        crate::output::display_path(&r.path)
    );
    let _ = writeln!(out, "Schema        v{}", r.schema_version);
    let _ = writeln!(
        out,
        "File size     {} (WAL {})",
        fmt_bytes(r.db_bytes),
        fmt_bytes(r.wal_bytes)
    );
    let _ = writeln!(out, "Load time     {}", fmt_ms(r.load_ms));
    let _ = writeln!(
        out,
        "Messages      {} live of {} rows, {}, {} unread",
        fmt_int(u64::from(s.live_rows)),
        fmt_int(u64::from(s.rows)),
        fmt_bytes(s.bytes),
        fmt_int(u64::from(s.unread))
    );
    let _ = writeln!(
        out,
        "Dictionaries  {} addresses, {} domains, {} hosts, {} labels, {} label sets",
        fmt_int(u64::from(s.addresses)),
        fmt_int(u64::from(s.domains)),
        fmt_int(u64::from(s.hosts)),
        fmt_int(u64::from(s.labels)),
        fmt_int(u64::from(s.label_sets))
    );
    let _ = writeln!(
        out,
        "Mailboxes     {} with messages; generation {}",
        s.sources, s.generation
    );
    emit(&out)
}
