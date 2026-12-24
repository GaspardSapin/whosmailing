//! `whosmailing scan` and `whosmailing scan status` (spec `docs/specs/04-scan.md` section 9), and the run loop shared with
//! `whosmailing sync` (`cmd/sync.rs`, spec `docs/specs/05-sync.md` section 10).
//!
//! `scan` runs the engine in mode `Auto`: a database with a complete scan is **synced** (new mail, read and label
//! changes, deletions), anything else is scanned as in step 4. `sync` runs `SyncOnly` and is refused (exit 8)
//! rather than ever downloading the whole mailbox. `--verify` makes a sync cross-check the deleted messages even
//! when the counts agree. The human and JSON output follow `report.status.kind`.
//!
//! `scan` reads the Gmail `\All` mailbox of one account through `whosmailing-engine`, read-only, into the
//! database given by `--db` (which it never creates). It resumes a stored scan by default and `--restart`
//! discards it. Progress goes to **stderr** every two seconds (a human line, or one `scanProgress` JSON event with
//! `--json`); stdout stays one document. Ctrl-C asks the engine to stop cleanly: the chunks in flight are
//! persisted and the same command resumes. A second Ctrl-C quits without waiting (everything committed is kept).
//!
//! Exit codes (spec 04 section 9.3, spec 05 section 10): 0 done with no failed chunk and, for a sync, complete; 9
//! stopped, done with failed chunks or a sync with changes it could not read (progress saved, rerun the same
//! command), 3 `busy` / `scanBusy` / `accountNotFound`, 8 `scanRefused`, 6 / 7 for
//! authentication and network, 2 for usage.
//!
//! `scan status` is local: no network, no lock.
//!
//! This file, `cmd/auth/mod.rs` and `cmd/imap.rs` are the only callers of `EngineConfig::production` (invariant I5).
//! Every value printed here is a number or an enum of a DTO, except the account address and the database path,
//! which go through `output::sanitize`.

use std::fmt::Write as _;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tokio::time::{MissedTickBehavior, interval_at};
use whosmailing_bridge as wire;
use whosmailing_bridge::ConnectedAccount;
use whosmailing_engine::{
    AccountRef, Engine, EngineConfig, EngineError, RunMode, ScanHandle, ScanOptions,
};
use whosmailing_model::dates::day_from_unix_secs;

use crate::args::{AccountArgs, AttachmentsArgs, BYTES_PER_MB, ScanArgs, ScanCommand, SyncArgs};
use crate::cmd::accounts::{Selector, account_line, build_config, run_async_with, select_account};
use crate::db;
use crate::error::CliError;
use crate::output::{display_path, emit, emit_json, fmt_bytes, fmt_day, fmt_int};
use crate::rss;

/// Time between two progress lines.
const PROGRESS_EVERY: Duration = Duration::from_secs(2);
/// Fewest and most worker threads of the scan runtime (spec 04 section 9.1).
const MIN_WORKERS: usize = 2;
/// See [`MIN_WORKERS`].
const MAX_WORKERS: usize = 8;
/// Seconds in a minute and in an hour, for the ETA text.
const SECS_PER_MIN: u64 = 60;
/// See [`SECS_PER_MIN`].
const SECS_PER_HOUR: u64 = 3_600;
/// Words of the message of exit code 9, by cause.
pub(crate) const RERUN: &str = "rerun the same command to resume";
/// An attachments pass that ended incomplete with no failed window: the completion check found rows whose local
/// state does not match the database (S6-7).
const ATTACH_MISMATCH: &str =
    "the local attachment data does not match the database (run again with --rescan)";

/// Runs `scan` or `scan status`.
///
/// # Errors
/// Any [`CliError`]; [`CliError::ScanIncomplete`] (exit 9) when the scan stopped or left failed chunks.
pub fn run(a: &ScanArgs, json: bool) -> Result<(), CliError> {
    match a.cmd {
        Some(ScanCommand::Status) => status(a, json),
        None => execute(&RunSpec::of_scan(a), json),
    }
}

/// Everything a `scan` or a `sync` command line says, in one place, so that both run the same loop.
pub(crate) struct RunSpec<'a> {
    /// `--db` (required: clap cannot require a global flag, so a missing one is a usage error here).
    pub db: Option<&'a Path>,
    /// `--email`.
    pub email: Option<&'a str>,
    /// `--account`.
    pub account: Option<u32>,
    /// `--daily-limit-mb`.
    pub daily_limit_mb: u64,
    /// Hidden `--fake-gmail`.
    pub fake_gmail: Option<&'a Path>,
    /// `--connections`.
    pub connections: u8,
    /// `--restart` (always `false` for `sync`).
    pub restart: bool,
    /// `--verify`.
    pub verify: bool,
    /// `--no-progress`.
    pub no_progress: bool,
    /// Hidden `--seed`.
    pub seed: Option<u64>,
    /// Hidden `--chunk`.
    pub chunk: Option<u32>,
    /// `--rescan` (only `attachments` sets it).
    pub rescan: bool,
    /// Hidden `--window` (messages per window of the attachments pass).
    pub window: Option<u32>,
    /// `Auto` for `scan`, `SyncOnly` for `sync`, `Attachments` for `attachments`.
    pub mode: RunMode,
}

impl<'a> RunSpec<'a> {
    /// The flags of `whosmailing scan`: mode `Auto`.
    pub(crate) fn of_scan(a: &'a ScanArgs) -> Self {
        Self {
            db: a.db.as_deref(),
            email: a.email.as_deref(),
            account: a.account,
            daily_limit_mb: a.daily_limit_mb,
            fake_gmail: a.fake_gmail.as_deref(),
            connections: a.connections,
            restart: a.restart,
            verify: a.verify,
            no_progress: a.no_progress,
            seed: a.seed,
            chunk: a.chunk,
            rescan: false,
            window: None,
            mode: RunMode::Auto,
        }
    }

    /// The flags of `whosmailing sync`: mode `SyncOnly`, never a restart.
    pub(crate) fn of_sync(a: &'a SyncArgs) -> Self {
        Self {
            db: a.db.as_deref(),
            email: a.email.as_deref(),
            account: a.account,
            daily_limit_mb: a.daily_limit_mb,
            fake_gmail: a.fake_gmail.as_deref(),
            connections: a.connections,
            restart: false,
            verify: a.verify,
            no_progress: a.no_progress,
            seed: a.seed,
            chunk: a.chunk,
            rescan: false,
            window: None,
            mode: RunMode::SyncOnly,
        }
    }

    /// The flags of `whosmailing attachments`: mode `Attachments`, never a restart or a verify.
    pub(crate) fn of_attachments(a: &'a AttachmentsArgs) -> Self {
        Self {
            db: a.db.as_deref(),
            email: a.email.as_deref(),
            account: a.account,
            daily_limit_mb: a.daily_limit_mb,
            fake_gmail: a.fake_gmail.as_deref(),
            connections: a.connections,
            restart: false,
            verify: false,
            no_progress: a.no_progress,
            seed: a.seed,
            chunk: None,
            rescan: a.rescan,
            window: a.window,
            mode: RunMode::Attachments,
        }
    }
}

/// The engine of a command that is not `scan` itself (the Trash move): the fake Gmail when `--fake-gmail` is given and
/// allowed, else the production configuration. `EngineConfig::production` is called here and nowhere else in
/// `cmd/trash.rs` (invariant I5: this file is on the allow-list).
///
/// # Errors
/// Exit 2 when `--fake-gmail` is refused or its file is unusable.
pub(crate) fn engine_for(db: &Path, fake: Option<&Path>) -> Result<Engine, CliError> {
    build_config(db.to_path_buf(), fake, EngineConfig::production).map(Engine::new)
}

/// The database of the command. `--db` is required, but clap cannot require a global flag, so a missing one is a
/// usage error here (exit 2) and nothing has been touched.
pub(crate) fn db_path(db: Option<&Path>) -> Result<PathBuf, CliError> {
    db.map(Path::to_path_buf)
        .ok_or_else(|| CliError::Usage("--db <PATH> is required".to_owned()))
}

/// The account selector of the flags.
pub(crate) fn selector_of(
    email: Option<&str>,
    account: Option<u32>,
    db: &Path,
) -> Result<Selector, CliError> {
    Selector::from_args(
        &AccountArgs {
            email: email.map(str::to_owned),
            account,
        },
        db,
    )
}

/// The daily limit in bytes (the clap range keeps the product below 2^63).
fn daily_limit_bytes(daily_limit_mb: u64) -> u64 {
    daily_limit_mb.saturating_mul(BYTES_PER_MB)
}

/// The engine options of the flags; what the flags do not name keeps its default.
fn options_of(a: &RunSpec<'_>) -> ScanOptions {
    let mut opts = ScanOptions {
        connections: a.connections,
        restart: a.restart,
        daily_limit_bytes: daily_limit_bytes(a.daily_limit_mb),
        seed: a.seed,
        mode: a.mode,
        verify: a.verify,
        rescan_attachments: a.rescan,
        ..ScanOptions::default()
    };
    if let Some(chunk) = a.chunk {
        opts.chunk_messages = chunk;
    }
    if let Some(window) = a.window {
        opts.attach_window_rows = window;
    }
    opts
}

/// Worker threads of the scan runtime: the cores of the machine, between 2 and 8.
pub(crate) fn worker_threads() -> usize {
    std::thread::available_parallelism()
        .map_or(MIN_WORKERS, std::num::NonZeroUsize::get)
        .clamp(MIN_WORKERS, MAX_WORKERS)
}

/// UTC day number of now (the key of the daily download counter).
fn today() -> u32 {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    day_from_unix_secs(secs)
}

// ---------------------------------------------------------------------------------------------------------------
// `scan`
// ---------------------------------------------------------------------------------------------------------------

/// What to print while the scan runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Progress {
    /// Nothing (`--no-progress`).
    Off,
    /// One human line per tick.
    Human,
    /// One `scanProgress` JSON event per tick.
    Json,
}

/// The stdout document of a finished `scan` with `--json` (spec 04 section 9.2).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScanOutput<'a> {
    pub(crate) report: &'a wire::ScanReport,
    pub(crate) database: String,
    pub(crate) peak_rss_bytes: Option<u64>,
    pub(crate) duration_ms: u64,
}

/// Runs one `scan` or `sync` command line to its end and prints the report.
///
/// # Errors
/// Any [`CliError`]; [`CliError::ScanIncomplete`] (exit 9) when the run stopped or left something undone.
pub(crate) fn execute(a: &RunSpec<'_>, json: bool) -> Result<(), CliError> {
    let started = Instant::now();
    let db = db_path(a.db)?;
    let cfg = build_config(db.clone(), a.fake_gmail, EngineConfig::production)?;
    let engine = Engine::new(cfg);
    let selector = selector_of(a.email, a.account, &db)?;
    let opts = options_of(a);
    let progress = match (a.no_progress, json) {
        (true, _) => Progress::Off,
        (false, true) => Progress::Json,
        (false, false) => Progress::Human,
    };
    let (account, report) = run_async_with(worker_threads(), async {
        let account = select_account(&engine, &selector, &db).await?;
        let start = engine.start_scan(AccountRef::Id(account.id), opts);
        let report = drive(&engine, start, progress, &db)
            .await
            .map_err(|e| e.for_method(account.method))?;
        Ok((account, report))
    })?;
    let duration = started.elapsed();
    if json {
        emit_json(&ScanOutput {
            report: &report,
            database: db.to_string_lossy().into_owned(),
            peak_rss_bytes: rss::peak_rss_bytes(),
            duration_ms: u64::try_from(duration.as_millis()).unwrap_or(u64::MAX),
        })?;
    } else {
        emit(&render_report(&account, &report, &db, duration))?;
    }
    match incomplete_reason(&report) {
        Some(why) => Err(CliError::ScanIncomplete(format!("{why}; {RERUN}"))),
        None => Ok(()),
    }
}

/// Why a finished scan exits with 9 (`None` = exit 0): it stopped, or it is done but chunks failed.
fn incomplete_reason(report: &wire::ScanReport) -> Option<String> {
    let failed = report
        .status
        .chunks_failed
        .max(report.summary.chunks_failed);
    let kind = kind_name(report.status.kind);
    // A sync is complete when every stage ended well and the base advanced; one that found nothing is complete.
    let gaps = match (report.status.sync, report.status.attachments) {
        (Some(sync), _) if !sync.complete && !sync.up_to_date => Some(sync.changes_skipped),
        // An attachments pass is complete when every window ended well; one that found nothing to do is complete.
        (_, Some(pass)) if !pass.complete && !pass.up_to_date => Some(pass.windows_failed),
        _ => None,
    };
    match (report.status.phase, report.status.stop_reason) {
        (wire::ScanPhase::Done, _) if failed == 0 && gaps.is_none() => None,
        (wire::ScanPhase::Done, _) if failed > 0 => Some(format!(
            "{kind} done but {failed} chunks failed (they are retried on the next run)"
        )),
        (wire::ScanPhase::Done, _)
            if report.status.kind == wire::ScanKind::Attachments && gaps == Some(0) =>
        {
            Some(format!("{kind} done but {ATTACH_MISMATCH}"))
        }
        (wire::ScanPhase::Done, _) if report.status.kind == wire::ScanKind::Attachments => {
            Some(format!(
                "{kind} done but {} windows could not be read (they are retried on the next run)",
                fmt_int(gaps.unwrap_or(0))
            ))
        }
        (wire::ScanPhase::Done, _) => Some(format!(
            "{kind} done but {} changes could not be read (the sync base was not advanced)",
            fmt_int(gaps.unwrap_or(0))
        )),
        (_, Some(reason)) => Some(format!("{kind} stopped: {}", stop_reason_text(reason))),
        (phase, None) => Some(format!("{kind} ended in phase {}", phase_name(phase))),
    }
}

/// The wire name of a run kind, used as the first word of every human line.
fn kind_name(k: wire::ScanKind) -> &'static str {
    match k {
        wire::ScanKind::Scan => "scan",
        wire::ScanKind::Sync => "sync",
        wire::ScanKind::Attachments => "attachments",
        wire::ScanKind::Trash => "trash",
    }
}

/// Plain words of a sync stage.
fn stage_name(s: wire::SyncStage) -> &'static str {
    match s {
        wire::SyncStage::NewMessages => "new mail",
        wire::SyncStage::Changes => "changes",
        wire::SyncStage::Deletions => "deletions",
    }
}

/// The wait on Ctrl-C, re-armed after each press.
type CtrlC = Pin<Box<dyn std::future::Future<Output = std::io::Result<()>> + Send>>;

fn ctrl_c() -> CtrlC {
    Box::pin(tokio::signal::ctrl_c())
}

/// Starts the run (`start` is the engine's start future: a scan, a sync, an attachments pass or a Trash move
/// run), then prints progress and watches Ctrl-C until it ends.
///
/// A first Ctrl-C asks the engine to stop cleanly and keeps waiting; a second one returns at once with
/// [`CliError::ScanIncomplete`]: everything committed is kept (invariant I14), nothing is lost.
pub(crate) async fn drive(
    engine: &Engine,
    start: impl Future<Output = Result<ScanHandle, EngineError>>,
    progress: Progress,
    db: &Path,
) -> Result<wire::ScanReport, CliError> {
    let mut sigint = ctrl_c();
    tokio::pin!(start);
    let handle: ScanHandle = tokio::select! {
        started = &mut start => started.map_err(|e| CliError::from_engine(&e, db))?,
        _ = &mut sigint => {
            // The engine keeps the database lock until planning is done, even though this future is dropped;
            // with `--restart` the stored scan may already be discarded, so say only that the file is consistent.
            return Err(CliError::ScanIncomplete(
                "the start was interrupted; the database is consistent. Run the same command again to resume.".to_owned(),
            ));
        }
    };
    let wait = handle.wait();
    tokio::pin!(wait);
    let mut ticker = interval_at(tokio::time::Instant::now() + PROGRESS_EVERY, PROGRESS_EVERY);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut presses = 0_u8;
    loop {
        tokio::select! {
            result = &mut wait => {
                let report = result.map_err(|e| CliError::from_engine(&e, db))?;
                return Ok(report);
            }
            _ = ticker.tick(), if progress != Progress::Off => {
                print_progress(&engine.scan_status(), progress);
            }
            _ = &mut sigint => {
                presses = presses.saturating_add(1);
                if presses >= 2 {
                    return Err(CliError::ScanIncomplete(format!(
                        "interrupted twice, quit without waiting: the chunks already saved are kept; {RERUN}"
                    )));
                }
                engine.cancel_scan();
                if progress == Progress::Human {
                    eprintln!(
                        "stopping: saving the chunks in flight (Ctrl-C again quits at once; {RERUN})"
                    );
                }
                sigint = ctrl_c();
            }
        }
    }
}

/// Writes one progress line or event on stderr.
fn print_progress(status: &wire::ScanStatus, mode: Progress) {
    match mode {
        Progress::Off => {}
        Progress::Human => eprintln!("{}", render_progress(status)),
        Progress::Json => {
            #[derive(Serialize)]
            struct Event<'a> {
                event: &'static str,
                status: &'a wire::ScanStatus,
            }
            let event = Event {
                event: "scanProgress",
                status,
            };
            if let Ok(line) = serde_json::to_string(&event) {
                eprintln!("{line}");
            }
        }
    }
}

/// The wire name of a phase (its camelCase serialization).
pub(crate) fn phase_name(p: wire::ScanPhase) -> &'static str {
    match p {
        wire::ScanPhase::Idle => "idle",
        wire::ScanPhase::Connecting => "connecting",
        wire::ScanPhase::Planning => "planning",
        wire::ScanPhase::Scanning => "scanning",
        wire::ScanPhase::Finishing => "finishing",
        wire::ScanPhase::Done => "done",
        wire::ScanPhase::Stopped => "stopped",
        wire::ScanPhase::Failed => "failed",
    }
}

/// Plain-words reason of a clean stop.
pub(crate) fn stop_reason_text(r: wire::ScanStopReason) -> &'static str {
    match r {
        wire::ScanStopReason::Cancelled => "cancelled",
        wire::ScanStopReason::DailyBudget => {
            "90 % of the daily download budget was reached (try again tomorrow)"
        }
        wire::ScanStopReason::Throttled => {
            "Gmail throttled the connections too many times in a row"
        }
    }
}

/// `3 min 05 s`, `1 h 02 min`, `31 s`.
pub(crate) fn fmt_duration_secs(secs: u64) -> String {
    if secs >= SECS_PER_HOUR {
        format!(
            "{} h {:02} min",
            secs / SECS_PER_HOUR,
            (secs % SECS_PER_HOUR) / SECS_PER_MIN
        )
    } else if secs >= SECS_PER_MIN {
        format!("{} min {:02} s", secs / SECS_PER_MIN, secs % SECS_PER_MIN)
    } else {
        format!("{secs} s")
    }
}

/// The human progress line (spec 04 section 9.1):
/// `scan   42 % (estimate)   420,000 / 1,000,000   18,400 msg/s   ETA 31 s   6 conn   512.0 MB today`.
/// Before the first chunk only the phase is shown. The percent is an estimate while the scan runs, hence the
/// word.
pub(crate) fn render_progress(s: &wire::ScanStatus) -> String {
    if let (wire::ScanKind::Sync, Some(sync)) = (s.kind, s.sync) {
        return render_sync_progress(s, &sync);
    }
    if let (wire::ScanKind::Attachments, Some(pass)) = (s.kind, s.attachments) {
        return render_attachments_progress(s, &pass);
    }
    if let (wire::ScanKind::Trash, Some(run)) = (s.kind, &s.trash) {
        return crate::cmd::trash::render_progress(s, run);
    }
    match s.phase {
        wire::ScanPhase::Scanning | wire::ScanPhase::Finishing => {
            let total = s.messages_total.map_or_else(|| "?".to_owned(), fmt_int);
            let eta = s.eta_secs.map_or_else(|| "-".to_owned(), fmt_duration_secs);
            let mut line = format!(
                "scan   {} % (estimate)   {} / {}   {} msg/s   ETA {}   {} conn   {} today",
                s.percent,
                fmt_int(s.messages_done),
                total,
                fmt_int(s.messages_per_sec),
                eta,
                s.connections_active,
                fmt_bytes(s.bytes_today),
            );
            if let Some(wait) = s.throttled_for_secs {
                let _ = write!(line, "   throttled, {} left", fmt_duration_secs(wait));
            }
            line
        }
        other => format!("scan   {}", phase_name(other)),
    }
}

/// The human progress line of a sync (spec 05 section 10):
/// `sync   changes   62 %   +120 new   312 changed   0 removed   1 conn   4.0 MB today`.
/// Before the control connection answered only the phase is shown.
fn render_sync_progress(s: &wire::ScanStatus, sync: &wire::SyncStatus) -> String {
    match s.phase {
        wire::ScanPhase::Scanning | wire::ScanPhase::Finishing => {
            let mut line = format!(
                "sync   {}   {} %   +{} new   {} changed   {} removed   {} conn   {} today",
                stage_name(sync.stage),
                s.percent,
                fmt_int(sync.new_messages),
                fmt_int(sync.updated),
                fmt_int(sync.removed),
                s.connections_active,
                fmt_bytes(s.bytes_today),
            );
            if let Some(wait) = s.throttled_for_secs {
                let _ = write!(line, "   throttled, {} left", fmt_duration_secs(wait));
            }
            line
        }
        other => format!("sync   {}", phase_name(other)),
    }
}

/// The human progress line of an attachments pass (spec 06 section 11):
/// `attachments   62 %   620,000/1,000,000 messages   14,210 with attachments   0 unreadable   6 conn   212.0 MB today`.
/// The percent is exact (the rows to read are known). Before the control connection answered only the phase shows.
fn render_attachments_progress(s: &wire::ScanStatus, pass: &wire::AttachmentsStatus) -> String {
    match s.phase {
        wire::ScanPhase::Scanning | wire::ScanPhase::Finishing => {
            let mut line = format!(
                "attachments   {} %   {}/{} messages   {} with attachments   {} unreadable   {} conn   {} today",
                s.percent,
                fmt_int(pass.rows_done),
                fmt_int(pass.rows_total),
                fmt_int(pass.with_attachments),
                fmt_int(pass.unreadable),
                s.connections_active,
                fmt_bytes(s.bytes_today),
            );
            if let Some(wait) = s.throttled_for_secs {
                let _ = write!(line, "   throttled, {} left", fmt_duration_secs(wait));
            }
            line
        }
        other => format!("attachments   {}", phase_name(other)),
    }
}

/// The final human report: phase, messages, duration, rate, bytes, skipped, failed chunks, stop reason.
fn render_report(
    account: &ConnectedAccount,
    report: &wire::ScanReport,
    db: &Path,
    duration: Duration,
) -> String {
    let s = &report.status;
    let mut out = String::new();
    // The label column fits the longest label, `attachments` (11 characters), plus one space.
    let width = if s.kind == wire::ScanKind::Attachments {
        12
    } else {
        10
    };
    let mut line = |label: &str, value: String| {
        let _ = writeln!(out, "{label:<width$}{value}");
    };
    let phase = match s.stop_reason {
        Some(reason) if s.phase == wire::ScanPhase::Stopped => {
            format!("stopped: {}", stop_reason_text(reason))
        }
        _ => phase_name(s.phase).to_owned(),
    };
    line(kind_name(s.kind), phase);
    line("account", account_line(account));
    line("database", display_path(db));
    if let (wire::ScanKind::Attachments, Some(pass)) = (s.kind, s.attachments) {
        line(
            "messages",
            attachments_messages(&pass, report.summary.messages),
        );
        line("found", attachments_found(&pass));
        line("result", attachments_result(s.phase, &pass));
        line("duration", format!("{:.1} s", duration.as_secs_f64()));
        line(
            "download",
            format!(
                "{} this run, {} today of {}",
                fmt_bytes(s.bytes_downloaded),
                fmt_bytes(s.bytes_today),
                fmt_bytes(s.daily_limit_bytes)
            ),
        );
        return out;
    }
    // The final percent is exact for a finished scan and the saved progress for a stopped one: no "estimate".
    let sync = match (s.kind, s.sync) {
        (wire::ScanKind::Sync, Some(sync)) => Some(sync),
        _ => None,
    };
    let messages = match (sync, s.phase, s.messages_total) {
        (Some(_), _, _) => format!("{} in the database", fmt_int(report.summary.messages)),
        (None, wire::ScanPhase::Done, _) => format!("{}  (100 %)", fmt_int(s.messages_done)),
        (None, _, Some(total)) => format!(
            "{} of about {}  ({} % saved)",
            fmt_int(s.messages_done),
            fmt_int(total),
            s.percent
        ),
        (None, _, None) => fmt_int(s.messages_done),
    };
    line("messages", messages);
    if let Some(sync) = sync {
        line("changes", sync_counts(&sync));
        line("result", sync_result(s.phase, &sync));
    }
    let secs = duration.as_secs_f64();
    // A sync has no meaningful message rate: most of its work is not messages.
    let rate = if sync.is_some() || s.resumed || secs <= 0.0 {
        "n/a".to_owned()
    } else {
        format!("{} msg/s", fmt_int(rounded_rate(s.messages_done, secs)))
    };
    line("duration", format!("{secs:.1} s"));
    line("rate", rate);
    line(
        "download",
        format!(
            "{} this run, {} today of {}",
            fmt_bytes(s.bytes_downloaded),
            fmt_bytes(s.bytes_today),
            fmt_bytes(s.daily_limit_bytes)
        ),
    );
    line(
        "skipped",
        format!(
            "{} messages, {} labels dropped",
            fmt_int(s.skipped_messages),
            fmt_int(s.dropped_labels)
        ),
    );
    line(
        "chunks",
        format!(
            "{} of {} done, {} failed, {} pending",
            fmt_int(u64::from(s.chunks_done)),
            fmt_int(u64::from(s.chunks_total)),
            fmt_int(u64::from(report.summary.chunks_failed.max(s.chunks_failed))),
            fmt_int(u64::from(report.summary.chunks_pending)),
        ),
    );
    if s.restarted {
        line(
            "note",
            "the stored scan was discarded and started again".to_owned(),
        );
    }
    if sync.is_some_and(|x| x.modseq_reset) {
        line(
            "note",
            "Gmail reset its change log: every read state and label was read again".to_owned(),
        );
    }
    out
}

/// `12,500 of 12,500 read (12,500 in the database)`.
fn attachments_messages(pass: &wire::AttachmentsStatus, in_database: u64) -> String {
    format!(
        "{} of {} read ({} in the database)",
        fmt_int(pass.rows_done),
        fmt_int(pass.rows_total),
        fmt_int(in_database)
    )
}

/// `2,500 with attachments, 4,000 parts, 0 unreadable (0 oversized), 0 absent, 0 windows split`.
fn attachments_found(pass: &wire::AttachmentsStatus) -> String {
    format!(
        "{} with attachments, {} parts, {} unreadable ({} oversized), {} absent, {} windows split",
        fmt_int(pass.with_attachments),
        fmt_int(pass.parts),
        fmt_int(pass.unreadable),
        fmt_int(pass.oversized),
        fmt_int(pass.absent),
        fmt_int(pass.windows_split),
    )
}

/// One phrase for the end of a pass: up to date, complete, or what is missing.
fn attachments_result(phase: wire::ScanPhase, pass: &wire::AttachmentsStatus) -> String {
    if pass.up_to_date {
        "up to date: every message was already read".to_owned()
    } else if pass.complete {
        "complete".to_owned()
    } else if phase == wire::ScanPhase::Done && pass.windows_failed == 0 {
        format!("incomplete: {ATTACH_MISMATCH}")
    } else if phase == wire::ScanPhase::Done {
        format!(
            "incomplete: {} windows could not be read (rerun the same command)",
            fmt_int(pass.windows_failed)
        )
    } else {
        format!("not finished ({RERUN})")
    }
}

/// `120 new, 312 updated, 0 removed, 0 recovered`.
fn sync_counts(sync: &wire::SyncStatus) -> String {
    format!(
        "{} new, {} updated, {} removed, {} recovered",
        fmt_int(sync.new_messages),
        fmt_int(sync.updated),
        fmt_int(sync.removed),
        fmt_int(sync.recovered),
    )
}

/// One phrase for the end of a sync: up to date, complete, or what is missing.
fn sync_result(phase: wire::ScanPhase, sync: &wire::SyncStatus) -> String {
    if sync.up_to_date {
        "up to date: nothing had changed".to_owned()
    } else if sync.complete {
        "complete".to_owned()
    } else if phase == wire::ScanPhase::Done {
        format!(
            "incomplete: {} changes could not be read (rerun the same command)",
            fmt_int(sync.changes_skipped)
        )
    } else {
        format!("not finished ({RERUN})")
    }
}

/// Messages per second, rounded; `secs` is positive and finite.
fn rounded_rate(messages: u64, secs: f64) -> u64 {
    let rate = (messages as f64 / secs).round();
    if rate.is_finite() && rate >= 0.0 {
        rate as u64
    } else {
        0
    }
}

// ---------------------------------------------------------------------------------------------------------------
// `scan status`
// ---------------------------------------------------------------------------------------------------------------

/// The stdout document of `scan status --json`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusOutput {
    account: ConnectedAccount,
    summary: Option<wire::ScanSummary>,
    bytes_today: u64,
    daily_limit_bytes: u64,
}

fn status(a: &ScanArgs, json: bool) -> Result<(), CliError> {
    let db = db_path(a.db.as_deref())?;
    let cfg = build_config(
        db.clone(),
        a.fake_gmail.as_deref(),
        EngineConfig::production,
    )?;
    let engine = Engine::new(cfg);
    let selector = selector_of(a.email.as_deref(), a.account, &db)?;
    let (account, summary) = run_async_with(MIN_WORKERS, async {
        let account = select_account(&engine, &selector, &db).await?;
        let summary = engine
            .scan_summary(AccountRef::Id(account.id))
            .await
            .map_err(|e| CliError::from_engine(&e, &db))?;
        Ok((account, summary))
    })?;
    let out = StatusOutput {
        bytes_today: db::imap_bytes(&db, account.id, today())?,
        daily_limit_bytes: daily_limit_bytes(a.daily_limit_mb),
        summary,
        account,
    };
    if json {
        emit_json(&out)
    } else {
        emit(&render_status(&out))
    }
}

/// Human rendering of `scan status`.
fn render_status(o: &StatusOutput) -> String {
    let mut out = String::new();
    let mut line = |label: &str, value: String| {
        let _ = writeln!(out, "{label:<10}{value}");
    };
    line("account", account_line(&o.account));
    let scan = match &o.summary {
        None => "never scanned".to_owned(),
        Some(s) if s.complete => {
            let when = s.last_scan_at.map_or_else(String::new, |t| {
                format!(", last scan {} UTC", fmt_day(day_from_unix_secs(t)))
            });
            let synced = s.last_sync_at.map_or_else(String::new, |t| {
                format!(", last sync {} UTC", fmt_day(day_from_unix_secs(t)))
            });
            let attachments = s.attachments_done_at.map_or_else(String::new, |t| {
                format!(", attachments read {} UTC", fmt_day(day_from_unix_secs(t)))
            });
            format!(
                "complete, {} messages{when}{synced}{attachments}",
                fmt_int(s.messages)
            )
        }
        Some(s) => format!(
            "incomplete, {} messages saved, {} chunks pending, {} failed ({RERUN})",
            fmt_int(s.messages),
            fmt_int(u64::from(s.chunks_pending)),
            fmt_int(u64::from(s.chunks_failed)),
        ),
    };
    line("scan", scan);
    line(
        "today",
        format!(
            "{} of {} downloaded (UTC day)",
            fmt_bytes(o.bytes_today),
            fmt_bytes(o.daily_limit_bytes)
        ),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use whosmailing_bridge::CredentialState;

    fn account() -> ConnectedAccount {
        ConnectedAccount {
            id: 1,
            email: "me@gmail.com".to_owned(),
            method: whosmailing_bridge::AccountMethod::OAuth,
            credentials: CredentialState::Present,
            scan: None,
        }
    }

    fn running() -> wire::ScanStatus {
        wire::ScanStatus {
            phase: wire::ScanPhase::Scanning,
            account_id: Some(1),
            messages_total: Some(1_000_000),
            messages_done: 420_000,
            percent: 42,
            messages_per_sec: 18_400,
            eta_secs: Some(31),
            connections_active: 6,
            connections_target: 6,
            bytes_today: 512_000_000,
            ..wire::ScanStatus::default()
        }
    }

    fn done() -> wire::ScanReport {
        wire::ScanReport {
            status: wire::ScanStatus {
                phase: wire::ScanPhase::Done,
                account_id: Some(1),
                messages_total: Some(12_000),
                messages_done: 12_000,
                percent: 100,
                chunks_total: 4,
                chunks_done: 4,
                bytes_downloaded: 9_210_044,
                bytes_today: 9_210_044,
                daily_limit_bytes: 2_500_000_000,
                ..wire::ScanStatus::default()
            },
            summary: wire::ScanSummary {
                messages: 12_000,
                complete: true,
                last_scan_at: Some(1_796_461_800),
                last_sync_at: None,
                attachments_done_at: None,
                chunks_pending: 0,
                chunks_failed: 0,
                trash: None,
            },
        }
    }

    #[test]
    fn the_progress_line_is_the_one_of_the_spec_with_the_estimate_wording() {
        assert_eq!(
            render_progress(&running()),
            "scan   42 % (estimate)   420,000 / 1,000,000   18,400 msg/s   ETA 31 s   6 conn   512.0 MB today"
        );
    }

    #[test]
    fn the_progress_line_copes_with_unknown_totals_eta_and_a_backoff() {
        let mut s = running();
        s.messages_total = None;
        s.eta_secs = None;
        s.throttled_for_secs = Some(125);
        let line = render_progress(&s);
        assert!(line.contains("420,000 / ?"), "{line}");
        assert!(line.contains("ETA -"), "{line}");
        assert!(line.ends_with("throttled, 2 min 05 s left"), "{line}");
        let mut early = running();
        early.phase = wire::ScanPhase::Planning;
        assert_eq!(render_progress(&early), "scan   planning");
    }

    #[test]
    fn durations_read_in_the_largest_unit() {
        assert_eq!(fmt_duration_secs(0), "0 s");
        assert_eq!(fmt_duration_secs(59), "59 s");
        assert_eq!(fmt_duration_secs(60), "1 min 00 s");
        assert_eq!(fmt_duration_secs(3_599), "59 min 59 s");
        assert_eq!(fmt_duration_secs(3_725), "1 h 02 min");
    }

    #[test]
    fn a_done_scan_with_no_failed_chunk_exits_0() {
        assert_eq!(incomplete_reason(&done()), None);
    }

    #[test]
    fn a_done_scan_with_failed_chunks_or_a_stop_exits_9() {
        let mut failed = done();
        failed.summary.chunks_failed = 2;
        let why = incomplete_reason(&failed).unwrap();
        assert!(why.contains("2 chunks failed"), "{why}");
        for (reason, word) in [
            (wire::ScanStopReason::Cancelled, "cancelled"),
            (wire::ScanStopReason::DailyBudget, "daily download budget"),
            (wire::ScanStopReason::Throttled, "throttled"),
        ] {
            let mut stopped = done();
            stopped.status.phase = wire::ScanPhase::Stopped;
            stopped.status.stop_reason = Some(reason);
            let why = incomplete_reason(&stopped).unwrap();
            assert!(why.contains(word), "{why}");
        }
        let mut odd = done();
        odd.status.phase = wire::ScanPhase::Finishing;
        assert!(incomplete_reason(&odd).unwrap().contains("finishing"));
        let err = CliError::ScanIncomplete(format!("x; {RERUN}"));
        assert_eq!(err.exit_code(), 9);
    }

    #[test]
    fn the_final_report_lists_the_fields_of_the_spec() {
        let text = render_report(
            &account(),
            &done(),
            Path::new("a b/real.db"),
            Duration::from_secs(58),
        );
        for needle in [
            "scan      done",
            "account   me@gmail.com  (id 1)",
            "database  a b/real.db",
            "messages  12,000  (100 %)",
            "duration  58.0 s",
            "rate      207 msg/s",
            "9.2 MB this run, 9.2 MB today of 2.5 GB",
            "skipped   0 messages, 0 labels dropped",
            "chunks    4 of 4 done, 0 failed, 0 pending",
        ] {
            assert!(text.contains(needle), "{needle:?} missing from\n{text}");
        }
        assert!(!text.contains("estimate"), "{text}");
    }

    #[test]
    fn a_stopped_report_shows_the_saved_progress_and_the_reason() {
        let mut r = done();
        r.status.phase = wire::ScanPhase::Stopped;
        r.status.stop_reason = Some(wire::ScanStopReason::Cancelled);
        r.status.messages_done = 5_000;
        r.status.percent = 42;
        r.status.resumed = true;
        r.summary.complete = false;
        r.summary.chunks_pending = 3;
        let text = render_report(&account(), &r, Path::new("x.db"), Duration::from_secs(5));
        assert!(text.contains("scan      stopped: cancelled"), "{text}");
        assert!(
            text.contains("5,000 of about 12,000  (42 % saved)"),
            "{text}"
        );
        assert!(text.contains("rate      n/a"), "{text}");
        assert!(text.contains("3 pending"), "{text}");
    }

    #[test]
    fn hostile_text_in_the_account_and_the_path_is_escaped() {
        let mut a = account();
        a.email = "x\u{1b}[2J@gmail.com".to_owned();
        let text = render_report(
            &a,
            &done(),
            Path::new("db\u{202e}.db"),
            Duration::from_secs(1),
        );
        assert!(
            !text.contains('\u{1b}') && !text.contains('\u{202e}'),
            "{text:?}"
        );
    }

    #[test]
    fn the_json_document_has_the_keys_of_the_spec() {
        let report = done();
        let doc = ScanOutput {
            report: &report,
            database: "target/real.db".to_owned(),
            peak_rss_bytes: Some(41_234_432),
            duration_ms: 58_112,
        };
        let v = serde_json::to_value(&doc).unwrap();
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["database", "durationMs", "peakRssBytes", "report"]);
        assert_eq!(v["report"]["status"]["phase"], "done");
        assert_eq!(v["report"]["summary"]["complete"], true);
    }

    #[test]
    fn the_status_document_and_text() {
        let never = StatusOutput {
            account: account(),
            summary: None,
            bytes_today: 0,
            daily_limit_bytes: 2_500_000_000,
        };
        let v = serde_json::to_value(&never).unwrap();
        assert_eq!(v["summary"], serde_json::Value::Null);
        assert_eq!(v["bytesToday"], 0);
        assert_eq!(v["dailyLimitBytes"], 2_500_000_000_u64);
        let text = render_status(&never);
        assert!(text.contains("scan      never scanned"), "{text}");
        assert!(text.contains("0 B of 2.5 GB downloaded"), "{text}");

        let partial = StatusOutput {
            summary: Some(wire::ScanSummary {
                messages: 5_000,
                complete: false,
                last_scan_at: None,
                last_sync_at: None,
                attachments_done_at: None,
                chunks_pending: 3,
                chunks_failed: 1,
                trash: None,
            }),
            ..never
        };
        let text = render_status(&partial);
        assert!(
            text.contains("incomplete, 5,000 messages saved, 3 chunks pending, 1 failed"),
            "{text}"
        );
        let complete = StatusOutput {
            summary: Some(done().summary),
            ..partial
        };
        let text = render_status(&complete);
        assert!(
            text.contains("complete, 12,000 messages, last scan 2026-12-"),
            "{text}"
        );
    }

    #[test]
    fn the_status_text_has_real_newlines_and_dates_in_utc() {
        let o = StatusOutput {
            account: account(),
            summary: Some(wire::ScanSummary {
                messages: 1,
                complete: true,
                // 2026-12-06 23:30:00 UTC is already 2026-12-07 in Paris: the label must say UTC.
                last_scan_at: Some(1_796_599_800),
                last_sync_at: None,
                attachments_done_at: None,
                chunks_pending: 0,
                chunks_failed: 0,
                trash: None,
            }),
            bytes_today: 0,
            daily_limit_bytes: 2_500_000_000,
        };
        let text = render_status(&o);
        assert_eq!(text.lines().count(), 3, "{text:?}");
        assert!(!text.contains("\\u{"), "{text:?}");
        assert!(text.contains("last scan 2026-12-06 UTC"), "{text}");
        assert!(text.contains("downloaded (UTC day)"), "{text}");
    }

    #[test]
    fn options_follow_the_flags_and_keep_the_other_defaults() {
        use clap::Parser as _;
        let cli = crate::args::Cli::try_parse_from([
            "whosmailing",
            "scan",
            "--db",
            "x.db",
            "--connections",
            "3",
            "--restart",
            "--daily-limit-mb",
            "100",
            "--chunk",
            "50",
            "--seed",
            "0x10",
        ])
        .unwrap();
        let crate::args::Command::Scan(a) = cli.command else {
            panic!("not a scan command");
        };
        let o = options_of(&RunSpec::of_scan(&a));
        assert_eq!((o.connections, o.restart, o.chunk_messages), (3, true, 50));
        assert_eq!((o.daily_limit_bytes, o.seed), (100_000_000, Some(16)));
        assert_eq!(o.timeouts, whosmailing_engine::ScanTimeouts::default());
        assert_eq!(o.throttle, whosmailing_engine::ThrottlePolicy::default());
    }

    fn sync_report() -> wire::ScanReport {
        let mut r = done();
        r.status.kind = wire::ScanKind::Sync;
        r.status.messages_done = 1;
        r.status.revision = 4;
        r.status.sync = Some(wire::SyncStatus {
            stage: wire::SyncStage::Deletions,
            new_messages: 1,
            updated: 3,
            removed: 1,
            complete: true,
            ..wire::SyncStatus::default()
        });
        r.summary.last_sync_at = Some(1_797_100_000);
        r
    }

    #[test]
    fn the_sync_progress_line_is_the_one_of_the_spec() {
        let mut s = running();
        s.kind = wire::ScanKind::Sync;
        s.percent = 62;
        s.connections_active = 1;
        s.bytes_today = 4_000_000;
        s.sync = Some(wire::SyncStatus {
            stage: wire::SyncStage::Changes,
            new_messages: 120,
            updated: 312,
            ..wire::SyncStatus::default()
        });
        assert_eq!(
            render_progress(&s),
            "sync   changes   62 %   +120 new   312 changed   0 removed   1 conn   4.0 MB today"
        );
        s.phase = wire::ScanPhase::Planning;
        assert_eq!(render_progress(&s), "sync   planning");
        // A sync status without counters (never produced by the engine) still prints something sane.
        let mut odd = running();
        odd.kind = wire::ScanKind::Sync;
        assert!(render_progress(&odd).starts_with("scan   "));
    }

    #[test]
    fn the_sync_report_lists_kind_counts_and_result() {
        let text = render_report(
            &account(),
            &sync_report(),
            Path::new("a b/real.db"),
            Duration::from_secs(4),
        );
        for needle in [
            "sync      done",
            "messages  12,000 in the database",
            "changes   1 new, 3 updated, 1 removed, 0 recovered",
            "result    complete",
            "rate      n/a",
        ] {
            assert!(text.contains(needle), "{needle:?} missing from\n{text}");
        }
        let mut up = sync_report();
        up.status.sync = Some(wire::SyncStatus {
            up_to_date: true,
            complete: true,
            ..wire::SyncStatus::default()
        });
        let text = render_report(&account(), &up, Path::new("x.db"), Duration::from_secs(1));
        assert!(text.contains("up to date: nothing had changed"), "{text}");
        let mut reset = sync_report();
        if let Some(sync) = reset.status.sync.as_mut() {
            sync.modseq_reset = true;
        }
        let text = render_report(
            &account(),
            &reset,
            Path::new("x.db"),
            Duration::from_secs(1),
        );
        assert!(text.contains("reset its change log"), "{text}");
    }

    #[test]
    fn a_sync_exits_0_when_complete_or_up_to_date_and_9_otherwise() {
        assert_eq!(incomplete_reason(&sync_report()), None);
        let mut up = sync_report();
        up.status.sync = Some(wire::SyncStatus {
            up_to_date: true,
            complete: false,
            ..wire::SyncStatus::default()
        });
        assert_eq!(incomplete_reason(&up), None);
        let mut gaps = sync_report();
        if let Some(sync) = gaps.status.sync.as_mut() {
            sync.complete = false;
            sync.changes_skipped = 2;
        }
        let why = incomplete_reason(&gaps).unwrap();
        assert!(
            why.starts_with("sync done but 2 changes could not be read"),
            "{why}"
        );
        let mut stopped = sync_report();
        stopped.status.phase = wire::ScanPhase::Stopped;
        stopped.status.stop_reason = Some(wire::ScanStopReason::DailyBudget);
        let why = incomplete_reason(&stopped).unwrap();
        assert!(why.starts_with("sync stopped"), "{why}");
        let mut failed = sync_report();
        failed.summary.chunks_failed = 1;
        assert!(
            incomplete_reason(&failed)
                .unwrap()
                .contains("1 chunks failed")
        );
    }

    fn attachments_report() -> wire::ScanReport {
        let mut r = done();
        r.status.kind = wire::ScanKind::Attachments;
        r.status.messages_total = Some(12_500);
        r.status.messages_done = 12_500;
        r.status.attachments = Some(wire::AttachmentsStatus {
            rows_total: 12_500,
            rows_done: 12_500,
            with_attachments: 2_500,
            parts: 4_000,
            complete: true,
            ..wire::AttachmentsStatus::default()
        });
        r.summary.messages = 12_500;
        r
    }

    #[test]
    fn the_attachments_progress_line_is_the_one_of_the_spec() {
        let mut s = running();
        s.kind = wire::ScanKind::Attachments;
        s.percent = 62;
        s.bytes_today = 212_000_000;
        s.attachments = Some(wire::AttachmentsStatus {
            rows_total: 1_000_000,
            rows_done: 620_000,
            with_attachments: 14_210,
            ..wire::AttachmentsStatus::default()
        });
        assert_eq!(
            render_progress(&s),
            format!(
                "attachments   62 %   {}/{} messages   {} with attachments   0 unreadable   6 conn   {} today",
                fmt_int(620_000),
                fmt_int(1_000_000),
                fmt_int(14_210),
                fmt_bytes(212_000_000)
            )
        );
        s.phase = wire::ScanPhase::Planning;
        assert_eq!(render_progress(&s), "attachments   planning");
        s.phase = wire::ScanPhase::Scanning;
        s.throttled_for_secs = Some(5);
        assert!(render_progress(&s).ends_with("throttled, 5 s left"));
    }

    #[test]
    fn an_attachments_run_exits_0_when_complete_or_up_to_date_and_9_otherwise() {
        assert_eq!(incomplete_reason(&attachments_report()), None);
        let mut up = attachments_report();
        up.status.attachments = Some(wire::AttachmentsStatus {
            up_to_date: true,
            ..wire::AttachmentsStatus::default()
        });
        assert_eq!(incomplete_reason(&up), None);
        let mut gaps = attachments_report();
        if let Some(pass) = gaps.status.attachments.as_mut() {
            pass.complete = false;
            pass.windows_failed = 2;
        }
        let why = incomplete_reason(&gaps).unwrap();
        assert!(
            why.starts_with("attachments done but 2 windows could not be read"),
            "{why}"
        );
        let mut stopped = attachments_report();
        stopped.status.phase = wire::ScanPhase::Stopped;
        stopped.status.stop_reason = Some(wire::ScanStopReason::Cancelled);
        assert!(
            incomplete_reason(&stopped)
                .unwrap()
                .starts_with("attachments stopped")
        );
    }

    /// S6-7: an incomplete pass with no failed window and no stop (the completion check found local data that
    /// does not match the database) exits 9, says so, and never says "up to date".
    #[test]
    fn an_attachments_mismatch_exits_9_and_names_the_rescan() {
        let mut r = attachments_report();
        r.status.attachments = Some(wire::AttachmentsStatus {
            up_to_date: false,
            complete: false,
            ..wire::AttachmentsStatus::default()
        });
        let why = incomplete_reason(&r).unwrap();
        assert!(why.contains("does not match the database"), "{why}");
        assert!(why.contains("--rescan"), "{why}");
        assert!(!why.contains("0 windows"), "{why}");
        let text = render_report(&account(), &r, Path::new("x.db"), Duration::from_secs(1));
        assert!(text.contains("does not match the database"), "{text}");
        assert!(!text.contains("up to date"), "{text}");
    }

    #[test]
    fn the_attachments_report_lists_kind_counts_and_result() {
        let text = render_report(
            &account(),
            &attachments_report(),
            Path::new("target/real.db"),
            Duration::from_secs(9),
        );
        assert!(text.starts_with("attachments done\n"), "{text}");
        for want in [
            "messages    12,500 of 12,500 read (12,500 in the database)",
            "found       2,500 with attachments, 4,000 parts, 0 unreadable (0 oversized), 0 absent, 0 windows split",
            "result      complete",
        ] {
            assert!(text.contains(want), "{want} not in {text}");
        }
        let mut gaps = attachments_report();
        if let Some(pass) = gaps.status.attachments.as_mut() {
            pass.complete = false;
            pass.windows_failed = 1;
        }
        let text = render_report(&account(), &gaps, Path::new("x.db"), Duration::from_secs(1));
        assert!(
            text.contains("incomplete: 1 windows could not be read"),
            "{text}"
        );
    }

    #[test]
    fn the_attachments_json_report_has_the_envelope_of_scan() {
        let json = serde_json::to_value(ScanOutput {
            report: &attachments_report(),
            database: "target/real.db".to_owned(),
            peak_rss_bytes: Some(1),
            duration_ms: 2,
        })
        .unwrap();
        assert_eq!(json["report"]["status"]["kind"], "attachments");
        assert_eq!(
            json["report"]["status"]["attachments"]["withAttachments"],
            2_500
        );
        assert!(json["report"]["summary"]["attachmentsDoneAt"].is_null());
        for key in ["database", "peakRssBytes", "durationMs"] {
            assert!(json.get(key).is_some(), "{key}");
        }
    }

    #[test]
    fn options_carry_rescan_and_window_for_the_pass_only() {
        let cli = <crate::args::Cli as clap::Parser>::try_parse_from([
            "whosmailing",
            "attachments",
            "--db",
            "x.db",
            "--rescan",
            "--window",
            "200",
        ])
        .unwrap();
        let crate::args::Command::Attachments(a) = cli.command else {
            panic!("not an attachments command");
        };
        let o = options_of(&RunSpec::of_attachments(&a));
        assert_eq!(o.mode, RunMode::Attachments);
        assert!(o.rescan_attachments && !o.restart && !o.verify);
        assert_eq!(o.attach_window_rows, 200);
        let d = options_of(&RunSpec::of_scan(&crate::args::ScanArgs {
            cmd: None,
            email: None,
            account: None,
            db: None,
            daily_limit_mb: crate::args::DEFAULT_DAILY_LIMIT_MB,
            fake_gmail: None,
            connections: 6,
            restart: false,
            verify: false,
            no_progress: false,
            seed: None,
            chunk: None,
        }));
        assert!(!d.rescan_attachments);
        assert_eq!(
            d.attach_window_rows,
            ScanOptions::default().attach_window_rows
        );
    }

    #[test]
    fn the_status_line_shows_the_last_sync() {
        let o = StatusOutput {
            account: account(),
            summary: Some(sync_report().summary),
            bytes_today: 0,
            daily_limit_bytes: 2_500_000_000,
        };
        let text = render_status(&o);
        assert!(text.contains(", last sync 2026-12-"), "{text}");
        assert!(text.contains("UTC"), "{text}");
        let v = serde_json::to_value(&o).unwrap();
        assert_eq!(v["summary"]["lastSyncAt"], 1_797_100_000_i64);
    }

    #[test]
    fn the_status_line_shows_when_the_attachments_were_read() {
        let mut summary = done().summary;
        let mut o = StatusOutput {
            account: account(),
            summary: Some(summary.clone()),
            bytes_today: 0,
            daily_limit_bytes: 2_500_000_000,
        };
        assert!(!render_status(&o).contains("attachments"));
        summary.attachments_done_at = Some(1_797_200_000);
        o.summary = Some(summary);
        assert!(
            render_status(&o).contains(", attachments read 2026-12-"),
            "{}",
            render_status(&o)
        );
        let v = serde_json::to_value(&o).unwrap();
        assert_eq!(v["summary"]["attachmentsDoneAt"], 1_797_200_000_i64);
    }

    #[test]
    fn the_worker_count_is_between_two_and_eight() {
        assert!((MIN_WORKERS..=MAX_WORKERS).contains(&worker_threads()));
    }
}
