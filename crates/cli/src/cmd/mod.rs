//! Command implementations, one module per sub-command, and the shared model
//! source (`--db PATH` or `--demo COUNT`).

pub mod accounts;
pub mod attachments;
pub mod auth;
pub mod bench;
pub mod demo;
pub mod detail;
pub mod headers;
pub mod imap;
pub mod info;
pub mod query;
pub mod scan;
pub mod sync;
pub mod trash;

use whosmailing_model::{DemoConfig, Model, generate};

use crate::args::{Cli, Command, DemoCommand, HeadersCommand, SourceArgs};
use crate::db;
use crate::error::CliError;

/// Runs the parsed command line.
///
/// # Errors
/// Any [`CliError`]; the caller maps it to an exit code.
pub fn run(cli: &Cli) -> Result<(), CliError> {
    let json = cli.json;
    match &cli.command {
        Command::Demo {
            cmd: DemoCommand::Generate(a),
        } => demo::generate_cmd(a, json),
        Command::Query(a) => query::run(a, json),
        Command::Detail(a) => detail::run(a, json),
        Command::Info(a) => info::run(a, json),
        Command::Headers {
            cmd: HeadersCommand::Parse(a),
        } => headers::parse_cmd(a, json),
        Command::Bench(a) => bench::run(a, json),
        Command::BenchLoad(a) => bench::run_load(a),
        Command::Auth { cmd } => auth::run(cmd, json),
        Command::Imap { cmd } => imap::run(cmd, json),
        Command::Scan(a) => scan::run(a, json),
        Command::Sync(a) => sync::run(a, json),
        Command::Attachments(a) => attachments::run(a, json),
        Command::Trash(a) => trash::run(a, json),
    }
}

/// Bytes the model columns take per row (`uid` 4, `gm_msgid` 8, `src` 2,
/// `flags` 2, `size` 4, `day` 4, `sender` 4, `domain` 4, `host` 4, `labels` 4).
const COLUMN_BYTES_PER_ROW: usize = 40;

/// Checks, before any generation, that the model columns of `count` rows can be
/// allocated: a fallible reservation of their total size is made and released
/// at once, so an out-of-memory condition becomes a usage error (exit 2)
/// instead of an allocator abort. `count` is capped by `clap` at
/// [`crate::args::MAX_COUNT`] (so at most 2 GB here).
///
/// # Errors
/// [`CliError::Usage`] when the memory cannot be reserved.
pub fn ensure_rows_fit(count: u32) -> Result<(), CliError> {
    let fail = || {
        CliError::Usage(format!(
            "{count} messages need about {} of memory, which is not available; use a smaller count",
            crate::output::fmt_bytes(
                (u64::from(count)).saturating_mul(COLUMN_BYTES_PER_ROW as u64)
            )
        ))
    };
    let bytes = usize::try_from(count)
        .ok()
        .and_then(|n| n.checked_mul(COLUMN_BYTES_PER_ROW))
        .ok_or_else(fail)?;
    let mut probe: Vec<u8> = Vec::new();
    probe.try_reserve_exact(bytes).map_err(|_| fail())
}

/// Loads the model named by `--db` or generates the `--demo` one (default seed).
///
/// # Errors
/// Store errors (exit 3); a usage error if neither source is given (clap
/// already enforces exactly one).
pub fn load_source(src: &SourceArgs) -> Result<Model, CliError> {
    match (&src.db, src.demo) {
        (_, Some(count)) => {
            ensure_rows_fit(count)?;
            Ok(generate(&DemoConfig {
                count,
                ..DemoConfig::default()
            }))
        }
        (Some(path), None) => Ok(db::load(path)?.model),
        (None, None) => Err(CliError::Usage(
            "one of --db <PATH> or --demo <COUNT> is required".to_owned(),
        )),
    }
}
