//! `whosmailing trash plan | apply | status | discard` (spec `docs/specs/07-trash.md` section 10): move the mail
//! of one node of the drill-down to Gmail's Trash, and nothing else. Never a permanent deletion.
//!
//! - `plan` is local (no network, no keyring): it freezes the selection into a draft batch and prints the count,
//!   the size, the period, what the protections left out, the ten largest messages, the **confirm code** and the
//!   expiry. `--include-starred` exists here only (the desktop app has no such switch).
//! - `apply` without `--confirm` is a **dry run**: it verifies the frozen list against Gmail read-only, prints what
//!   would move and the code, and writes nothing. With `--confirm CODE` it moves; against Google's servers (no
//!   hidden `--fake-gmail`) it also needs `--real-account` (decision D14, exit 2), checked before anything else.
//!   It runs in the engine's scan slot through the run loop of `cmd/scan.rs` (`drive`): progress lines on stderr,
//!   Ctrl-C is a clean stop, the same command resumes.
//! - `status` and `discard` are local.
//!
//! Exit codes (spec 07 section 10, nothing new): 0 dry run printed, move done with nothing failed, `status`,
//! `discard`; 2 usage (a missing `--real-account`, a malformed code, a bad `--chunk`); 3 store, `busy`, `scanBusy`,
//! `accountNotFound`; 6 authentication; 7 network or TLS; 8 `trashRefused` (any reason) and `imapProtocol`
//! (`verifyMismatch`, `moveRefused`, `uidValidityChanged`); 9 stopped (Ctrl-C, throttling) or a move that finished
//! items Gmail still shows after the move (counted as `failed`; they may already be in the Trash): rerun the same
//! command, it observes them first.
//!
//! This file never calls `EngineConfig::production`: it goes through `cmd/scan.rs` (`engine_for`), which is on the
//! allow-list of invariant I5. Every value printed here is a number or an enum of a DTO, except the account address,
//! the database path and the node label and sample parties (already sanitized by the bridge), which also go through
//! `output::sanitize`.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use whosmailing_bridge as wire;
use whosmailing_bridge::ConnectedAccount;
use whosmailing_engine::{
    AccountRef, ApplyOptions, CliConfirm, EngineError, MoveConfirmer, PlanOptions, TrashProblem,
};
use whosmailing_model::dates::day_from_unix_secs;
use whosmailing_store::{Store, draft_expired};

use crate::args::{
    TrashApplyArgs, TrashArgs, TrashDiscardArgs, TrashMoveCommand, TrashPlanArgs, TrashStatusArgs,
};
use crate::cmd::accounts::{account_line, run_async, run_async_with, select_account};
use crate::cmd::scan::{
    Progress, RERUN, ScanOutput, db_path, drive, engine_for, phase_name, selector_of,
    stop_reason_text, worker_threads,
};
use crate::db;
use crate::error::CliError;
use crate::output::{
    Align, Table, display_path, emit, emit_json, fmt_bytes, fmt_day, fmt_int, sanitize,
};
use crate::resolve::{build_query, resolve_step};
use crate::rss;

/// Seconds in one hour and one minute, for the expiry time of a plan.
const SECS_PER_HOUR: i64 = 3_600;
/// See [`SECS_PER_HOUR`].
const SECS_PER_MINUTE: i64 = 60;
/// Seconds in a day.
const SECS_PER_DAY: i64 = 86_400;
/// The text of the real-account rail (spec 07 D14).
const REAL_ACCOUNT_REFUSAL: &str = "this moves mail in your real Gmail account: add --real-account to confirm that you mean it (Gmail keeps moved mail in its Trash for 30 days)";

/// Runs `trash <sub-command>`.
///
/// # Errors
/// Any [`CliError`]; [`CliError::ScanIncomplete`] (exit 9) when a run stopped or left failed items.
pub fn run(a: &TrashArgs, json: bool) -> Result<(), CliError> {
    match &a.cmd {
        TrashMoveCommand::Plan(p) => plan(a, p, json),
        TrashMoveCommand::Apply(p) => apply(a, p, json),
        TrashMoveCommand::Status(p) => status(a, p, json),
        TrashMoveCommand::Discard(p) => discard(a, p, json),
    }
}

/// Milliseconds of `started` until now, saturating.
fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// `2026-12-19 14:03 UTC` from Unix seconds.
fn fmt_utc(secs: i64) -> String {
    let rest = secs.rem_euclid(SECS_PER_DAY);
    format!(
        "{} {:02}:{:02} UTC",
        fmt_day(day_from_unix_secs(secs)),
        rest / SECS_PER_HOUR,
        (rest % SECS_PER_HOUR) / SECS_PER_MINUTE
    )
}

/// The wire word of a batch state (its camelCase serialization).
fn batch_state_name(s: wire::TrashBatchState) -> &'static str {
    match s {
        wire::TrashBatchState::Draft => "draft",
        wire::TrashBatchState::Confirmed => "confirmed",
        wire::TrashBatchState::Running => "running",
        wire::TrashBatchState::Done => "done",
        wire::TrashBatchState::Aborted => "aborted",
    }
}

/// The wire word of a run stage.
fn stage_name(s: wire::TrashStage) -> &'static str {
    match s {
        wire::TrashStage::Verifying => "verifying",
        wire::TrashStage::AwaitingConfirmation => "awaitingConfirmation",
        wire::TrashStage::Moving => "moving",
        wire::TrashStage::Observing => "observing",
    }
}

// ---------------------------------------------------------------------------------------------------------------
// `plan`
// ---------------------------------------------------------------------------------------------------------------

/// The stdout document of `trash plan --json`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PlanOutput<'a> {
    plan: &'a wire::TrashPlan,
    database: String,
    duration_ms: u64,
}

/// The wire query of the model query the flags built (what `trash_plan` receives from the UI).
fn wire_query(q: &whosmailing_model::Query) -> wire::dto::Query {
    use whosmailing_model as m;
    use wire::dto as d;
    d::Query {
        surface: match q.surface {
            m::Surface::Size => d::Surface::Size,
            m::Surface::Count => d::Surface::Count,
        },
        box_filter: match q.box_filter {
            m::BoxFilter::All => d::BoxFilter::All,
            m::BoxFilter::Received => d::BoxFilter::Received,
            m::BoxFilter::Sent => d::BoxFilter::Sent,
        },
        read: match q.read {
            m::ReadFilter::All => d::ReadFilter::All,
            m::ReadFilter::Unread => d::ReadFilter::Unread,
            m::ReadFilter::Read => d::ReadFilter::Read,
        },
        sources: q.sources.clone(),
        group_by: q.group_by.iter().map(|&a| a.into()).collect(),
        path: q
            .path
            .iter()
            .map(|p| d::PathStep {
                axis: p.axis.into(),
                key: p.key,
            })
            .collect(),
        // A plan names its node: a search text would only narrow the level the node is read from.
        search: None,
        limit: q.limit,
        sort: match q.sort {
            m::SortKey::Surface => d::SortKey::Surface,
            m::SortKey::Count => d::SortKey::Count,
            m::SortKey::Bytes => d::SortKey::Bytes,
            m::SortKey::LastDate => d::SortKey::LastDate,
            m::SortKey::Label => d::SortKey::Label,
        },
        descending: q.descending,
        generation: q.generation,
    }
}

fn plan(a: &TrashArgs, p: &TrashPlanArgs, json: bool) -> Result<(), CliError> {
    let started = Instant::now();
    let db = db_path(a.db.as_deref())?;
    let engine = engine_for(&db, a.fake_gmail.as_deref())?;
    let selector = selector_of(a.email.as_deref(), a.account, &db)?;
    // The labels of the flags are resolved against the model of the database, read-only, exactly as `detail` does;
    // the engine then freezes the node from its own load of the same rows.
    let model = db::load(&db)?.model;
    let mut query = build_query(&model, &p.query)?;
    query.search = None;
    let node = resolve_step(&model, &p.node)?;
    let query = wire_query(&query);
    let node = wire::dto::PathStep {
        axis: node.axis.into(),
        key: node.key,
    };
    let opts = PlanOptions {
        include_starred: p.include_starred,
        max_messages: p.max,
        ..PlanOptions::default()
    };
    let (account, plan) = run_async(async {
        let account = select_account(&engine, &selector, &db).await?;
        let request = wire::TrashPlanRequest {
            account_id: account.id,
            query,
            node,
        };
        let plan = engine
            .trash_plan(AccountRef::Id(account.id), request, opts)
            .await
            .map_err(|e| CliError::from_engine(&e, &db))?;
        Ok((account, plan))
    })?;
    if json {
        emit_json(&PlanOutput {
            plan: &plan,
            database: db.to_string_lossy().into_owned(),
            duration_ms: elapsed_ms(started),
        })
    } else {
        emit(&render_plan(&account, &plan, &db))
    }
}

/// The ten-row sample as a table: size, day, sender.
fn render_sample(sample: &[wire::TrashSample], out: &mut String) {
    let mut table = Table::new(&[
        ("SIZE", Align::Right),
        ("DAY", Align::Left),
        ("SENDER", Align::Left),
    ]);
    for row in sample {
        let party = if row.party_is_suspicious {
            format!("{}  (look-alike address)", row.party)
        } else {
            row.party.clone()
        };
        table.row(vec![fmt_bytes(row.size), fmt_day(row.day), party]);
    }
    table.render(out);
}

/// The human rendering of a plan.
fn render_plan(account: &ConnectedAccount, plan: &wire::TrashPlan, db: &Path) -> String {
    let mut out = String::new();
    let mut line = |label: &str, value: String| {
        let _ = writeln!(out, "{label:<11}{value}");
    };
    line("batch", format!("{}  (draft)", plan.batch_id));
    line("account", account_line(account));
    line("database", display_path(db));
    line("selection", sanitize(&plan.label).into_owned());
    line(
        "messages",
        format!(
            "{}  ({})",
            fmt_int(u64::from(plan.count)),
            fmt_bytes(plan.bytes)
        ),
    );
    line(
        "period",
        format!("{} to {}", fmt_day(plan.first_day), fmt_day(plan.last_day)),
    );
    line(
        "left out",
        format!(
            "{} starred, {} drafts, {} sent",
            fmt_int(u64::from(plan.exclusions.starred)),
            fmt_int(u64::from(plan.exclusions.drafts)),
            fmt_int(u64::from(plan.exclusions.sent)),
        ),
    );
    if let Some(days) = plan.stale_days.filter(|d| *d > 0) {
        line(
            "freshness",
            format!(
                "the data is {} days old: `whosmailing sync` first if mail may have changed",
                fmt_int(u64::from(days))
            ),
        );
    }
    line("code", plan.confirm_code.clone());
    line("expires", fmt_utc(plan.expires_at));
    line(
        "next",
        format!(
            "whosmailing trash apply --batch {}   (a dry run: it verifies against Gmail and writes nothing)",
            plan.batch_id
        ),
    );
    if !plan.sample.is_empty() {
        out.push_str("\nlargest messages\n");
        render_sample(&plan.sample, &mut out);
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// `apply`
// ---------------------------------------------------------------------------------------------------------------

/// What a dry run found, as `trash apply --json` prints it (spec 07 section 10): the verification without the
/// code, which sits next to it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct VerifyView<'a> {
    checked: u32,
    verified: u32,
    verified_bytes: u64,
    gone: u32,
    protected: u32,
    sample: &'a [wire::TrashSample],
}

/// The `report` of a dry run.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DryRunReport<'a> {
    mode: &'static str,
    batch_id: i64,
    verify: VerifyView<'a>,
    confirm_code: &'a str,
    /// Present (and `false`) only for a batch planned with `--include-starred`; absent when starred mail is protected.
    #[serde(skip_serializing_if = "Option::is_none")]
    starred_protected: Option<bool>,
}

/// The stdout document of a dry run with `--json`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DryRunOutput<'a> {
    report: DryRunReport<'a>,
    database: String,
    duration_ms: u64,
}

/// The verification report of a finished dry run: the summary's, else the one the status carries.
fn verify_report(report: &wire::ScanReport) -> Option<&wire::TrashVerifyReport> {
    let from_status = report
        .status
        .trash
        .as_ref()
        .and_then(|run| run.outcome.as_ref());
    match report.summary.trash.as_ref().or(from_status) {
        Some(wire::TrashOutcome::Verify(v)) => Some(v),
        _ => None,
    }
}

/// The summary of a finished move: the summary's, else the one the status carries.
fn move_summary(report: &wire::ScanReport) -> Option<&wire::TrashSummary> {
    let from_status = report
        .status
        .trash
        .as_ref()
        .and_then(|run| run.outcome.as_ref());
    match report.summary.trash.as_ref().or(from_status) {
        Some(wire::TrashOutcome::Summary(s)) => Some(s),
        _ => None,
    }
}

fn apply(a: &TrashArgs, p: &TrashApplyArgs, json: bool) -> Result<(), CliError> {
    let started = Instant::now();
    // The rail of decision D14 comes before anything is opened: a move against Google's servers needs the flag.
    if p.confirm.is_some() && a.fake_gmail.is_none() && !p.real_account {
        return Err(CliError::Usage(REAL_ACCOUNT_REFUSAL.to_owned()));
    }
    let db = db_path(a.db.as_deref())?;
    let engine = engine_for(&db, a.fake_gmail.as_deref())?;
    let selector = selector_of(a.email.as_deref(), a.account, &db)?;
    let dry_run = p.confirm.is_none();
    // Spec 07 D10, D20: the CLI is where a human typed `--include-starred`, so it may apply such a batch, and
    // `--confirm CODE` (with `--real-account` against production) is its confirmation: `CliConfirm` says yes
    // without a second prompt. This is the one place that constructs it (`make check-net`, check 8).
    let mut opts = ApplyOptions {
        allow_unprotected_starred: true,
        ..ApplyOptions::default()
    };
    let confirmer: Arc<dyn MoveConfirmer> = Arc::new(CliConfirm);
    if let Some(chunk) = p.chunk {
        opts.move_chunk = chunk;
    }
    let progress = match (p.no_progress, json) {
        (true, _) => Progress::Off,
        (false, true) => Progress::Json,
        (false, false) => Progress::Human,
    };
    let (account, report) = run_async_with(worker_threads(), async {
        let account = select_account(&engine, &selector, &db).await?;
        let request = wire::TrashApplyRequest {
            account_id: account.id,
            batch_id: p.batch,
            confirm_code: p.confirm.clone(),
            // The CLI is English and shows no window (spec 12 D12).
            language: wire::UiLanguage::En,
        };
        request.validate().map_err(|e| CliError::Usage(e.message))?;
        let start = engine.trash_apply(AccountRef::Id(account.id), request, opts, confirmer);
        let report = drive(&engine, start, progress, &db)
            .await
            .map_err(|e| e.for_method(account.method))?;
        Ok((account, report))
    })?;
    let duration = started.elapsed();
    let database = db.to_string_lossy().into_owned();
    if dry_run {
        return finish_dry_run(&account, &report, &db, database, elapsed_ms(started), json);
    }
    if json {
        emit_json(&ScanOutput {
            report: &report,
            database,
            peak_rss_bytes: rss::peak_rss_bytes(),
            duration_ms: elapsed_ms(started),
        })?;
    } else {
        emit(&render_move_report(&account, &report, &db, duration))?;
    }
    match incomplete_reason(&report) {
        Some(why) => Err(CliError::ScanIncomplete(format!("{why}; {RERUN}"))),
        None => Ok(()),
    }
}

/// Prints the result of a dry run, or says why there is none (it was stopped).
fn finish_dry_run(
    account: &ConnectedAccount,
    report: &wire::ScanReport,
    db: &Path,
    database: String,
    duration_ms: u64,
    json: bool,
) -> Result<(), CliError> {
    if let Some(why) = incomplete_reason(report) {
        return Err(CliError::ScanIncomplete(format!("{why}; {RERUN}")));
    }
    let (Some(verify), Some(run)) = (verify_report(report), report.status.trash.as_ref()) else {
        return Err(CliError::Internal(anyhow::anyhow!(
            "the engine finished the dry run without a verification report"
        )));
    };
    let unprotected = !starred_protected(db, run.batch_id)?;
    let sent_earlier = if json {
        0
    } else {
        sent_earlier_and_absent(db, run.batch_id, verify.checked)?
    };
    if json {
        emit_json(&DryRunOutput {
            report: DryRunReport {
                mode: "dryRun",
                batch_id: run.batch_id,
                verify: VerifyView {
                    checked: verify.checked,
                    verified: verify.verified,
                    verified_bytes: verify.verified_bytes,
                    gone: verify.gone,
                    protected: verify.protected,
                    sample: &verify.sample,
                },
                confirm_code: &verify.confirm_code,
                starred_protected: unprotected.then_some(false),
            },
            database,
            duration_ms,
        })
    } else {
        emit(&render_dry_run(
            account,
            run.batch_id,
            verify,
            db,
            unprotected,
            sent_earlier,
        ))
    }
}

/// How many items of the batch the dry run left out of its check: the ones sent by an earlier run and absent
/// from All Mail now (`Queued`, `Sending` and `Failed` items minus what the dry run checked). Gmail most
/// likely moved them; a confirmed run records them as moved without sending anything. Read from the store
/// after the run, read-only, for the human text only (no wire DTO carries it, the JSON is unchanged).
fn sent_earlier_and_absent(db: &Path, batch: i64, checked: u32) -> Result<u32, CliError> {
    let store = Store::open_existing(db).map_err(|e| crate::db::store_error(&e, db))?;
    let counts = store
        .trash_move_counts(batch)
        .map_err(|e| crate::db::store_error(&e, db))?;
    let open = [counts.queued, counts.sending, counts.failed]
        .iter()
        .fold(0u32, |n, t| n.saturating_add(t.count));
    Ok(open.saturating_sub(checked))
}

/// Whether the batch's record protects starred mail (`false` only for a batch planned with `--include-starred`).
/// Read from the store after the run, read-only, because no wire DTO of the dry run carries it.
fn starred_protected(db: &Path, batch: i64) -> Result<bool, CliError> {
    let store = Store::open_existing(db).map_err(|e| crate::db::store_error(&e, db))?;
    let (_, _, _, json) = store
        .trash_move_rule_json(batch)
        .map_err(|e| crate::db::store_error(&e, db))?;
    let record = wire::TrashRuleRecord::from_json(&json)
        .map_err(|e| CliError::Internal(anyhow::anyhow!("batch {batch}: {}", e.message)))?;
    Ok(record.protect_starred)
}

/// The human rendering of a dry run: what would move, and the command that moves it.
fn render_dry_run(
    account: &ConnectedAccount,
    batch_id: i64,
    v: &wire::TrashVerifyReport,
    db: &Path,
    starred_unprotected: bool,
    sent_earlier: u32,
) -> String {
    let mut out = String::new();
    let mut line = |label: &str, value: String| {
        let _ = writeln!(out, "{label:<11}{value}");
    };
    line("trash", "dry run: nothing was moved or written".to_owned());
    if starred_unprotected {
        line(
            "warning",
            "starred mail is NOT protected in this batch (planned with --include-starred)"
                .to_owned(),
        );
    }
    line("batch", batch_id.to_string());
    line("account", account_line(account));
    line("database", display_path(db));
    line(
        "checked",
        format!("{} messages against Gmail", fmt_int(u64::from(v.checked))),
    );
    if sent_earlier > 0 {
        line(
            "unchecked",
            format!(
                "{} messages sent earlier and now absent from All Mail: they most likely reached the Trash; a confirmed run records them as moved without sending anything",
                fmt_int(u64::from(sent_earlier))
            ),
        );
    }
    line(
        "would move",
        format!(
            "{} messages  ({}) to Gmail's Trash",
            fmt_int(u64::from(v.verified)),
            fmt_bytes(v.verified_bytes)
        ),
    );
    line(
        "left alone",
        format!(
            "{} no longer in Gmail, {} starred since the plan",
            fmt_int(u64::from(v.gone)),
            fmt_int(u64::from(v.protected))
        ),
    );
    line("code", v.confirm_code.clone());
    line(
        "next",
        format!(
            "run the same command with --confirm {} to move them (a real account also needs --real-account); Gmail keeps them in its Trash for 30 days",
            v.confirm_code
        ),
    );
    if !v.sample.is_empty() {
        out.push_str("\nlargest messages\n");
        render_sample(&v.sample, &mut out);
    }
    out
}

/// The human progress line of a Trash move run:
/// `trash   moving   400 moved of 1,220 verified   9 gone   5 protected   0 failed   3 moves   0 reconnects`.
/// A dry run says so and has no move counters. Before the run has a status only the phase shows.
pub(crate) fn render_progress(s: &wire::ScanStatus, run: &wire::TrashRunStatus) -> String {
    let name = if run.dry_run {
        "trash (dry run)"
    } else {
        "trash"
    };
    match s.phase {
        wire::ScanPhase::Scanning | wire::ScanPhase::Finishing => {
            let mut line = format!(
                "{name}   {}   {} / {} verified   {} gone   {} protected",
                stage_name(run.stage),
                fmt_int(u64::from(run.verified)),
                fmt_int(u64::from(run.items_total)),
                fmt_int(u64::from(run.gone)),
                fmt_int(u64::from(run.protected)),
            );
            if !run.dry_run {
                let _ = write!(
                    line,
                    "   {} moved   {} failed   {} moves   {} reconnects",
                    fmt_int(u64::from(run.moved)),
                    fmt_int(u64::from(run.failed)),
                    fmt_int(u64::from(run.moves_sent)),
                    fmt_int(u64::from(run.reconnects)),
                );
            }
            if let Some(wait) = s.throttled_for_secs {
                let _ = write!(
                    line,
                    "   throttled, {} left",
                    crate::cmd::scan::fmt_duration_secs(wait)
                );
            }
            line
        }
        other => format!("{name}   {}", phase_name(other)),
    }
}

/// The final human report of a move: what moved, what was left alone, what failed.
fn render_move_report(
    account: &ConnectedAccount,
    report: &wire::ScanReport,
    db: &Path,
    duration: std::time::Duration,
) -> String {
    let s = &report.status;
    let mut out = String::new();
    let mut line = |label: &str, value: String| {
        let _ = writeln!(out, "{label:<11}{value}");
    };
    let phase = match s.stop_reason {
        Some(reason) if s.phase == wire::ScanPhase::Stopped => {
            format!("stopped: {}", stop_reason_text(reason))
        }
        _ => phase_name(s.phase).to_owned(),
    };
    // A run that ended with the batch not finished is not "done": say so.
    let phase = match move_summary(report) {
        Some(sum)
            if s.phase == wire::ScanPhase::Done && sum.state != wire::TrashSummaryState::Done =>
        {
            "not finished".to_owned()
        }
        _ => phase,
    };
    line("trash", phase);
    line("account", account_line(account));
    line("database", display_path(db));
    if let Some(sum) = move_summary(report) {
        line("batch", sum.batch_id.to_string());
        line(
            "moved",
            format!(
                "{} messages  ({}) to Gmail's Trash",
                fmt_int(u64::from(sum.moved)),
                fmt_bytes(sum.moved_bytes)
            ),
        );
        line(
            "left alone",
            format!(
                "{} no longer in Gmail, {} starred since the plan",
                fmt_int(u64::from(sum.gone)),
                fmt_int(u64::from(sum.protected))
            ),
        );
        line("failed", fmt_int(u64::from(sum.failed)));
        let waiting = still_to_move_or_check(report);
        if waiting > 0 {
            line(
                "remaining",
                format!(
                    "{} messages still to move or to check",
                    fmt_int(u64::from(waiting))
                ),
            );
        }
        if let Some(at) = sum.moved_at {
            line("moved at", fmt_utc(at));
        }
    } else if let Some(run) = &s.trash {
        line("batch", run.batch_id.to_string());
        line(
            "moved",
            format!("{} messages so far", fmt_int(u64::from(run.moved))),
        );
        line(
            "left alone",
            format!(
                "{} no longer in Gmail, {} starred since the plan",
                fmt_int(u64::from(run.gone)),
                fmt_int(u64::from(run.protected))
            ),
        );
        line("failed", fmt_int(u64::from(run.failed)));
    }
    line("duration", format!("{:.1} s", duration.as_secs_f64()));
    line(
        "note",
        "the messages are in Gmail's Trash for 30 days; WhosMailing cannot restore them: do it in Gmail"
            .to_owned(),
    );
    out
}

/// Messages of the batch still to move or to check: the planned items minus the ones already settled (moved,
/// gone, protected, still shown). It includes messages sent whose outcome is not known yet (a run stopped during
/// the observation), because the report carries no `Sending` count. From what the report already carries; 0 when
/// it carries no count.
fn still_to_move_or_check(report: &wire::ScanReport) -> u32 {
    let (Some(sum), Some(run)) = (move_summary(report), report.status.trash.as_ref()) else {
        return 0;
    };
    let settled = [sum.moved, sum.gone, sum.protected, sum.failed]
        .iter()
        .fold(0u32, |n, v| n.saturating_add(*v));
    run.items_total.saturating_sub(settled)
}

/// Why a finished Trash move run exits with 9 (`None` = exit 0): it stopped, or it is done but items failed or the
/// batch is left aborted. A dry run that is done is complete.
fn incomplete_reason(report: &wire::ScanReport) -> Option<String> {
    let s = &report.status;
    let failed = move_summary(report)
        .map(|m| (m.failed, m.state == wire::TrashSummaryState::Aborted))
        .or_else(|| s.trash.as_ref().map(|r| (r.failed, false)));
    match (s.phase, s.stop_reason) {
        (wire::ScanPhase::Done, _) => match failed {
            Some((n, _)) if n > 0 => {
                let waiting = still_to_move_or_check(report);
                let rest = if waiting > 0 {
                    format!(
                        "; {} more messages still to move or to check (no slice is sent after one that Gmail still shows)",
                        fmt_int(u64::from(waiting))
                    )
                } else {
                    String::new()
                };
                Some(format!(
                    "trash move is not finished: Gmail still shows {} messages in All Mail; they may already be in the Trash{rest} (run the same command again: it checks first, so it is safe)",
                    fmt_int(u64::from(n))
                ))
            }
            Some((_, true)) => {
                let waiting = still_to_move_or_check(report);
                Some(format!(
                    "trash move is not finished: the batch is left aborted ({} messages still to move or to check)",
                    fmt_int(u64::from(waiting))
                ))
            }
            _ => None,
        },
        (_, Some(reason)) => Some(format!("trash move stopped: {}", stop_reason_text(reason))),
        (phase, None) => Some(format!("trash move ended in phase {}", phase_name(phase))),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// `status`
// ---------------------------------------------------------------------------------------------------------------

/// The stdout document of `trash status --json`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusOutput<'a> {
    account: &'a ConnectedAccount,
    batches: &'a [wire::TrashBatchView],
    database: String,
}

/// The batches of the account, newest first, optionally only `batch`.
///
/// # Errors
/// The engine's errors; `trashRefused` (`batchNotFound`) when `batch` is not one of the account's.
async fn list_batches(
    engine: &whosmailing_engine::Engine,
    account: &ConnectedAccount,
    batch: Option<i64>,
    db: &Path,
) -> Result<Vec<wire::TrashBatchView>, CliError> {
    let all = engine
        .trash_batches(AccountRef::Id(account.id))
        .await
        .map_err(|e| CliError::from_engine(&e, db))?;
    let Some(id) = batch else {
        return Ok(all);
    };
    let found: Vec<_> = all.into_iter().filter(|b| b.id == id).collect();
    if found.is_empty() {
        Err(CliError::from_engine(
            &EngineError::Trash(TrashProblem::BatchNotFound),
            db,
        ))
    } else {
        Ok(found)
    }
}

fn status(a: &TrashArgs, p: &TrashStatusArgs, json: bool) -> Result<(), CliError> {
    let db = db_path(a.db.as_deref())?;
    let engine = engine_for(&db, a.fake_gmail.as_deref())?;
    let selector = selector_of(a.email.as_deref(), a.account, &db)?;
    let (account, batches) = run_async(async {
        let account = select_account(&engine, &selector, &db).await?;
        let batches = list_batches(&engine, &account, p.batch, &db).await?;
        Ok((account, batches))
    })?;
    if json {
        emit_json(&StatusOutput {
            account: &account,
            batches: &batches,
            database: db.to_string_lossy().into_owned(),
        })
    } else {
        emit(&render_status(&account, &batches, unix_now()))
    }
}

/// Items of a batch still to move or to check at `now` (Unix seconds): its count minus what is settled. It includes
/// messages sent whose outcome is not known yet (`Sending`). A `Draft` waits with all of it. A batch that can never
/// move waits with nothing: a `Draft` older than 24 hours (`planExpired`), or an `Aborted` batch that was never
/// confirmed (discarded, or replaced by a newer plan). An `Aborted` batch that was confirmed is resumable and counts.
fn waiting_of(b: &wire::TrashBatchView, now: i64) -> u32 {
    let dead = match b.state {
        wire::TrashBatchState::Draft => draft_expired(b.created_at, now),
        wire::TrashBatchState::Aborted => b.confirmed_at.is_none(),
        _ => false,
    };
    if dead {
        return 0;
    }
    [b.moved, b.gone, b.protected, b.failed]
        .iter()
        .fold(b.count, |n, v| n.saturating_sub(*v))
}

/// The human rendering of `status`: the account, then one row per batch.
fn render_status(account: &ConnectedAccount, batches: &[wire::TrashBatchView], now: i64) -> String {
    let mut out = format!("account   {}\n", account_line(account));
    if batches.is_empty() {
        out.push_str("batches   none\n");
        return out;
    }
    let mut table = Table::new(&[
        ("BATCH", Align::Right),
        ("STATE", Align::Left),
        ("MESSAGES", Align::Right),
        ("SIZE", Align::Right),
        ("MOVED", Align::Right),
        ("GONE", Align::Right),
        ("PROTECTED", Align::Right),
        ("FAILED", Align::Right),
        ("WAITING", Align::Right),
        ("PLANNED", Align::Left),
        ("SELECTION", Align::Left),
    ]);
    for b in batches {
        table.row(vec![
            b.id.to_string(),
            batch_state_name(b.state).to_owned(),
            fmt_int(u64::from(b.count)),
            fmt_bytes(b.bytes),
            fmt_int(u64::from(b.moved)),
            fmt_int(u64::from(b.gone)),
            fmt_int(u64::from(b.protected)),
            fmt_int(u64::from(b.failed)),
            fmt_int(u64::from(waiting_of(b, now))),
            fmt_utc(b.created_at),
            b.label.clone(),
        ]);
    }
    table.render(&mut out);
    out
}

/// The current time, Unix seconds (0 for a clock set before 1970: no batch reads as expired then).
fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------------------------------------------
// `discard`
// ---------------------------------------------------------------------------------------------------------------

/// The stdout document of `trash discard --json`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DiscardOutput {
    batch_id: i64,
    items_cancelled: u32,
    database: String,
}

fn discard(a: &TrashArgs, p: &TrashDiscardArgs, json: bool) -> Result<(), CliError> {
    let db = db_path(a.db.as_deref())?;
    let engine = engine_for(&db, a.fake_gmail.as_deref())?;
    let selector = selector_of(a.email.as_deref(), a.account, &db)?;
    // The batch must belong to the account and be a draft; the store checks the state again under its own
    // transaction, so a race with `apply` cannot discard a confirmed batch.
    let batch = run_async(async {
        let account = select_account(&engine, &selector, &db).await?;
        let found = list_batches(&engine, &account, Some(p.batch), &db).await?;
        found
            .into_iter()
            .next()
            .ok_or_else(|| CliError::account_not_found("no such batch"))
    })?;
    if batch.state != wire::TrashBatchState::Draft {
        return Err(CliError::Engine {
            code: "trashRefused",
            exit: crate::error::EXIT_IMAP,
            message: format!(
                "batch {} is {}: only a draft can be discarded; an interrupted move is resumed with `trash apply`",
                batch.id,
                batch_state_name(batch.state)
            ),
        });
    }
    let cancelled = {
        let _lock = db::lock_target(&db).map_err(|e| match e {
            CliError::Store { code: "busy", .. } => CliError::store(
                "busy",
                format!("another whosmailing run is using {}", display_path(&db)),
            ),
            other => other,
        })?;
        let mut store = Store::open_existing(&db).map_err(|e| crate::db::store_error(&e, &db))?;
        store
            .trash_move_discard_draft(batch.id)
            .map_err(|e| crate::db::store_error(&e, &db))?
    };
    if json {
        emit_json(&DiscardOutput {
            batch_id: batch.id,
            items_cancelled: cancelled,
            database: db.to_string_lossy().into_owned(),
        })
    } else {
        emit(&format!(
            "batch {} discarded: {} messages released, nothing was sent to Gmail\n",
            batch.id,
            fmt_int(u64::from(cancelled))
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser as _;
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

    fn sample() -> Vec<wire::TrashSample> {
        vec![
            wire::TrashSample::new(9_500_000, 20_000, "news@example.com", false),
            wire::TrashSample::new(1_200, 19_000, "x\u{1b}[2J@evil.test", true),
        ]
    }

    fn plan_dto() -> wire::TrashPlan {
        wire::TrashPlan {
            batch_id: 7,
            label: "example.com".to_owned(),
            count: 1_234,
            bytes: 958_201_344,
            first_day: 18_000,
            last_day: 20_000,
            exclusions: wire::TrashExclusions {
                starred: 3,
                drafts: 0,
                sent: 12,
            },
            sample: sample(),
            confirm_code: "3f9a1c07d2be".to_owned(),
            expires_at: 1_797_300_000,
            stale_days: Some(9),
            needs_typed_count: true,
            native_confirm: true,
        }
    }

    fn verify() -> wire::TrashVerifyReport {
        wire::TrashVerifyReport {
            checked: 1_234,
            verified: 1_220,
            verified_bytes: 958_201_344,
            gone: 9,
            protected: 5,
            sample: sample(),
            confirm_code: "3f9a1c07d2be".to_owned(),
        }
    }

    fn run_status(dry_run: bool) -> wire::TrashRunStatus {
        wire::TrashRunStatus {
            batch_id: 7,
            dry_run,
            stage: wire::TrashStage::Moving,
            items_total: 1_234,
            verified: 1_220,
            gone: 9,
            protected: 5,
            moved: 400,
            failed: 0,
            moves_sent: 1,
            reconnects: 0,
            outcome: None,
        }
    }

    fn summary(state: wire::TrashSummaryState, failed: u32) -> wire::TrashSummary {
        wire::TrashSummary {
            batch_id: 7,
            state,
            moved: 1_220,
            moved_bytes: 958_201_344,
            gone: 9,
            protected: 5,
            failed,
            moved_at: Some(1_797_300_000),
        }
    }

    fn report(phase: wire::ScanPhase, outcome: Option<wire::TrashOutcome>) -> wire::ScanReport {
        let mut run = run_status(false);
        run.outcome = outcome.clone();
        wire::ScanReport {
            status: wire::ScanStatus {
                phase,
                kind: wire::ScanKind::Trash,
                account_id: Some(1),
                trash: Some(run),
                ..wire::ScanStatus::default()
            },
            summary: wire::ScanSummary {
                trash: outcome,
                ..wire::ScanSummary::default()
            },
        }
    }

    fn parse(args: &[&str]) -> Result<crate::args::TrashArgs, clap::Error> {
        let mut argv = vec!["whosmailing", "trash"];
        argv.extend_from_slice(args);
        crate::args::Cli::try_parse_from(argv).map(|cli| match cli.command {
            crate::args::Command::Trash(a) => a,
            other => panic!("not a trash move command: {other:?}"),
        })
    }

    #[test]
    fn the_plan_text_has_the_fields_of_the_spec_and_no_control_character() {
        let text = render_plan(&account(), &plan_dto(), Path::new("a b/real.db"));
        for needle in [
            "batch      7  (draft)",
            "database   a b/real.db",
            "selection  example.com",
            "messages   1,234  (958.2 MB)",
            "left out   3 starred, 0 drafts, 12 sent",
            "9 days old",
            "code       3f9a1c07d2be",
            "expires    2026-12-",
            "UTC",
            "whosmailing trash apply --batch 7",
            "largest messages",
            "(look-alike address)",
        ] {
            assert!(text.contains(needle), "{needle:?} missing from\n{text}");
        }
        assert!(
            !text.contains('\u{1b}'),
            "an escape sequence reached the output: {text:?}"
        );
    }

    #[test]
    fn a_hostile_label_and_path_are_escaped() {
        let mut plan = plan_dto();
        plan.label = "evil\u{1b}[2J\u{202e}.test".to_owned();
        let text = render_plan(&account(), &plan, Path::new("db\u{202e}.db"));
        assert!(
            !text.contains('\u{1b}') && !text.contains('\u{202e}'),
            "{text:?}"
        );
    }

    #[test]
    fn the_plan_document_has_the_keys_of_the_spec() {
        let plan = plan_dto();
        let doc = PlanOutput {
            plan: &plan,
            database: "target/fake.db".to_owned(),
            duration_ms: 12,
        };
        let v = serde_json::to_value(&doc).unwrap();
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["database", "durationMs", "plan"]);
        assert_eq!(v["plan"]["confirmCode"], "3f9a1c07d2be");
        assert_eq!(v["plan"]["batchId"], 7);
    }

    #[test]
    fn the_dry_run_document_is_the_example_of_the_spec() {
        let v = verify();
        let doc = DryRunOutput {
            report: DryRunReport {
                mode: "dryRun",
                batch_id: 7,
                verify: VerifyView {
                    checked: v.checked,
                    verified: v.verified,
                    verified_bytes: v.verified_bytes,
                    gone: v.gone,
                    protected: v.protected,
                    sample: &[],
                },
                confirm_code: &v.confirm_code,
                starred_protected: None,
            },
            database: "target/fake.db".to_owned(),
            duration_ms: 412,
        };
        assert_eq!(
            serde_json::to_string(&doc).unwrap(),
            r#"{"report":{"mode":"dryRun","batchId":7,"verify":{"checked":1234,"verified":1220,"verifiedBytes":958201344,"gone":9,"protected":5,"sample":[]},"confirmCode":"3f9a1c07d2be"},"database":"target/fake.db","durationMs":412}"#
        );
    }

    #[test]
    fn an_unprotected_batch_says_so_in_text_and_json() {
        let v = verify();
        let text = render_dry_run(&account(), 7, &v, Path::new("x.db"), true, 0);
        assert!(
            text.contains("starred mail is NOT protected in this batch"),
            "{text}"
        );
        let protected = render_dry_run(&account(), 7, &v, Path::new("x.db"), false, 0);
        assert!(!protected.contains("NOT protected"), "{protected}");
        let report = DryRunReport {
            mode: "dryRun",
            batch_id: 7,
            verify: VerifyView {
                checked: 1,
                verified: 1,
                verified_bytes: 1,
                gone: 0,
                protected: 0,
                sample: &[],
            },
            confirm_code: "3f9a1c07d2be",
            starred_protected: Some(false),
        };
        assert!(
            serde_json::to_string(&report)
                .unwrap()
                .contains(r#""starredProtected":false"#)
        );
    }

    #[test]
    fn a_dry_run_that_left_out_items_sent_earlier_says_how_many_and_what_a_confirmed_run_does() {
        let text = render_dry_run(&account(), 7, &verify(), Path::new("x.db"), false, 120);
        for needle in [
            "unchecked  120 messages sent earlier and now absent from All Mail",
            "most likely reached the Trash",
            "records them as moved without sending anything",
        ] {
            assert!(text.contains(needle), "{needle}\n{text}");
        }
        let none = render_dry_run(&account(), 7, &verify(), Path::new("x.db"), false, 0);
        assert!(!none.contains("unchecked"), "{none}");
    }

    #[test]
    fn the_awaiting_stage_has_a_wire_word() {
        assert_eq!(
            stage_name(wire::TrashStage::AwaitingConfirmation),
            "awaitingConfirmation"
        );
    }

    #[test]
    fn the_dry_run_text_says_nothing_was_written_and_gives_the_next_step() {
        let text = render_dry_run(&account(), 7, &verify(), Path::new("x.db"), false, 0);
        for needle in [
            "dry run: nothing was moved or written",
            "would move 1,220 messages  (958.2 MB) to Gmail's Trash",
            "9 no longer in Gmail, 5 starred since the plan",
            "--confirm 3f9a1c07d2be",
            "--real-account",
            "30 days",
        ] {
            assert!(text.contains(needle), "{needle:?} missing from\n{text}");
        }
        assert!(!text.contains('\u{1b}'), "{text:?}");
    }

    #[test]
    fn the_progress_line_names_the_stage_and_the_counters() {
        let s = wire::ScanStatus {
            phase: wire::ScanPhase::Scanning,
            kind: wire::ScanKind::Trash,
            ..wire::ScanStatus::default()
        };
        assert_eq!(
            render_progress(&s, &run_status(false)),
            "trash   moving   1,220 / 1,234 verified   9 gone   5 protected   400 moved   0 failed   1 moves   0 reconnects"
        );
        assert_eq!(
            render_progress(&s, &run_status(true)),
            "trash (dry run)   moving   1,220 / 1,234 verified   9 gone   5 protected"
        );
        let early = wire::ScanStatus {
            phase: wire::ScanPhase::Connecting,
            ..s
        };
        assert_eq!(
            render_progress(&early, &run_status(false)),
            "trash   connecting"
        );
    }

    #[test]
    fn the_shared_progress_dispatch_reaches_the_trash_line() {
        let s = wire::ScanStatus {
            phase: wire::ScanPhase::Scanning,
            kind: wire::ScanKind::Trash,
            trash: Some(run_status(false)),
            ..wire::ScanStatus::default()
        };
        assert!(
            crate::cmd::scan::render_progress(&s).starts_with("trash   moving"),
            "{}",
            crate::cmd::scan::render_progress(&s)
        );
    }

    #[test]
    fn exit_9_when_stopped_or_something_failed_and_0_when_done_clean() {
        let clean = report(
            wire::ScanPhase::Done,
            Some(wire::TrashOutcome::Summary(summary(
                wire::TrashSummaryState::Done,
                0,
            ))),
        );
        assert_eq!(incomplete_reason(&clean), None);
        let failed = report(
            wire::ScanPhase::Done,
            Some(wire::TrashOutcome::Summary(summary(
                wire::TrashSummaryState::Aborted,
                4,
            ))),
        );
        let why = incomplete_reason(&failed).unwrap();
        assert!(
            why.contains("Gmail still shows 4 messages in All Mail"),
            "{why}"
        );
        assert!(why.contains("may already be in the Trash"), "{why}");
        assert!(why.contains("it checks first"), "{why}");
        assert!(!why.contains("failed"), "{why}");
        let aborted = report(
            wire::ScanPhase::Done,
            Some(wire::TrashOutcome::Summary(summary(
                wire::TrashSummaryState::Aborted,
                0,
            ))),
        );
        assert!(incomplete_reason(&aborted).unwrap().contains("aborted"));
        for (reason, word) in [
            (wire::ScanStopReason::Cancelled, "cancelled"),
            (wire::ScanStopReason::Throttled, "throttled"),
            (wire::ScanStopReason::DailyBudget, "daily download budget"),
        ] {
            let mut stopped = report(wire::ScanPhase::Stopped, None);
            stopped.status.stop_reason = Some(reason);
            let why = incomplete_reason(&stopped).unwrap();
            assert!(why.contains(word), "{why}");
        }
        let odd = report(wire::ScanPhase::Finishing, None);
        assert!(incomplete_reason(&odd).unwrap().contains("finishing"));
        // A finished dry run is complete.
        let dry = report(
            wire::ScanPhase::Done,
            Some(wire::TrashOutcome::Verify(verify())),
        );
        assert_eq!(incomplete_reason(&dry), None);
        assert_eq!(
            CliError::ScanIncomplete(format!("x; {RERUN}")).exit_code(),
            9
        );
    }

    #[test]
    fn the_move_report_lists_what_moved_and_where_to_restore_it() {
        let r = report(
            wire::ScanPhase::Done,
            Some(wire::TrashOutcome::Summary(summary(
                wire::TrashSummaryState::Done,
                0,
            ))),
        );
        let text = render_move_report(
            &account(),
            &r,
            Path::new("a b/real.db"),
            std::time::Duration::from_secs(2),
        );
        for needle in [
            "trash      done",
            "moved      1,220 messages  (958.2 MB) to Gmail's Trash",
            "left alone 9 no longer in Gmail, 5 starred since the plan",
            "failed     0",
            "30 days",
            "do it in Gmail",
        ] {
            assert!(text.contains(needle), "{needle:?} missing from\n{text}");
        }
    }

    /// A report of a run that moved nothing of 1,234 planned items: one slice of 500 is still shown by Gmail.
    fn stuck_first_slice() -> wire::ScanReport {
        let sum = wire::TrashSummary {
            moved: 0,
            gone: 0,
            protected: 0,
            ..summary(wire::TrashSummaryState::Aborted, 500)
        };
        report(
            wire::ScanPhase::Done,
            Some(wire::TrashOutcome::Summary(sum)),
        )
    }

    #[test]
    fn a_stuck_slice_says_how_many_are_still_to_move_or_check_and_never_says_done() {
        let r = stuck_first_slice();
        assert_eq!(still_to_move_or_check(&r), 734);
        let why = incomplete_reason(&r).unwrap();
        assert!(
            why.contains("Gmail still shows 500 messages in All Mail"),
            "{why}"
        );
        assert!(
            why.contains("734 more messages still to move or to check"),
            "{why}"
        );
        assert!(why.contains("may already be in the Trash"), "{why}");
        assert!(why.contains("it checks first"), "{why}");
        for word in ["done", "failed"] {
            assert!(!why.contains(word), "{why}");
        }
        let text = render_move_report(
            &account(),
            &r,
            Path::new("a.db"),
            std::time::Duration::from_secs(2),
        );
        assert!(text.contains("trash      not finished"), "{text}");
        assert!(
            text.contains("remaining  734 messages still to move or to check"),
            "{text}"
        );
        assert!(!text.contains("trash      done"), "{text}");
        // A clean run has no such line, and a stopped batch with no failed item still counts what is left.
        let clean = report(
            wire::ScanPhase::Done,
            Some(wire::TrashOutcome::Summary(summary(
                wire::TrashSummaryState::Done,
                0,
            ))),
        );
        assert_eq!(still_to_move_or_check(&clean), 0);
        let render = render_move_report(
            &account(),
            &clean,
            Path::new("a.db"),
            std::time::Duration::ZERO,
        );
        assert!(!render.contains("remaining"), "{render}");
    }

    #[test]
    fn an_aborted_batch_counts_what_is_still_to_move_or_check_without_calling_it_unattempted() {
        let mut sum = summary(wire::TrashSummaryState::Aborted, 0);
        sum.moved = 100;
        let r = report(
            wire::ScanPhase::Done,
            Some(wire::TrashOutcome::Summary(sum)),
        );
        let why = incomplete_reason(&r).unwrap();
        assert!(why.contains("the batch is left aborted"), "{why}");
        assert!(why.contains("messages still to move or to check"), "{why}");
        assert!(!why.contains("attempted"), "{why}");
    }

    #[test]
    fn the_status_table_shows_what_still_waits() {
        let batch = wire::TrashBatchView {
            id: 7,
            state: wire::TrashBatchState::Aborted,
            label: "x".to_owned(),
            count: 1_234,
            bytes: 5_000,
            created_at: 1_797_200_000,
            confirmed_at: Some(1_797_200_100),
            moved: 0,
            gone: 0,
            protected: 0,
            failed: 500,
            native_confirm: true,
        };
        let now = batch.created_at + 60;
        assert_eq!(waiting_of(&batch, now), 734);
        // Discarded or replaced (never confirmed): it will never move.
        let discarded = wire::TrashBatchView {
            confirmed_at: None,
            failed: 0,
            ..batch.clone()
        };
        assert_eq!(waiting_of(&discarded, now), 0);
        let draft = wire::TrashBatchView {
            state: wire::TrashBatchState::Draft,
            ..discarded.clone()
        };
        let day = whosmailing_store::DRAFT_LIFETIME_SECS;
        assert_eq!(waiting_of(&draft, draft.created_at + day), 1_234);
        assert_eq!(waiting_of(&draft, draft.created_at + day + 1), 0);
        let shown = render_status(&account(), &[discarded], now);
        let row = shown.lines().last().expect("the batch row");
        assert!(row.contains("aborted") && row.contains("  0  "), "{row}");
        let text = render_status(&account(), &[batch], now);
        assert!(text.contains("WAITING"), "{text}");
        assert!(text.contains("734"), "{text}");
    }

    #[test]
    fn the_status_table_lists_the_batches_and_is_escaped() {
        let batches = vec![wire::TrashBatchView {
            id: 7,
            state: wire::TrashBatchState::Aborted,
            label: "ev\u{1b}il".to_owned(),
            count: 10,
            bytes: 5_000,
            created_at: 1_797_200_000,
            confirmed_at: Some(1_797_200_100),
            moved: 4,
            gone: 1,
            protected: 2,
            failed: 3,
            native_confirm: true,
        }];
        let text = render_status(&account(), &batches, 1_797_200_200);
        assert!(text.contains("aborted"), "{text}");
        assert!(text.contains("PROTECTED"), "{text}");
        assert!(!text.contains('\u{1b}'), "{text:?}");
        let none = render_status(&account(), &[], 0);
        assert!(none.contains("batches   none"), "{none}");
    }

    #[test]
    fn a_move_needs_a_well_formed_code_and_the_real_account_flag_needs_a_code() {
        assert!(parse(&["apply", "--batch", "1"]).is_ok());
        assert!(parse(&["apply", "--batch", "1", "--confirm", "3f9a1c07d2be"]).is_ok());
        for bad in [
            "",
            "3F9A1C07D2BE",
            "3f9a1c07d2b",
            "3f9a1c07d2bez",
            "zzzzzzzzzzzz",
        ] {
            assert!(
                parse(&["apply", "--batch", "1", "--confirm", bad]).is_err(),
                "{bad:?}"
            );
        }
        assert!(parse(&["apply", "--batch", "1", "--real-account"]).is_err());
        assert!(parse(&["apply", "--batch", "0"]).is_err());
        assert!(parse(&["apply", "--batch", "1", "--chunk", "0"]).is_err());
        assert!(parse(&["apply", "--batch", "1", "--chunk", "501"]).is_err());
        assert!(parse(&["apply"]).is_err(), "--batch is required");
    }

    #[test]
    fn plan_takes_the_query_flags_of_detail_and_refuses_demo_data() {
        let a = parse(&[
            "plan",
            "--db",
            "dir with space/x.db",
            "--group-by",
            "domain,sender",
            "--node",
            "domain=example.com",
            "--max",
            "500",
            "--include-starred",
        ])
        .unwrap();
        let TrashMoveCommand::Plan(p) = a.cmd else {
            panic!("not a plan");
        };
        assert_eq!((p.max, p.include_starred), (500, true));
        assert!(parse(&["plan", "--demo", "10", "--node", "domain=a.com"]).is_err());
        assert!(parse(&["plan", "--node", "domain=a.com", "--max", "100001"]).is_err());
        assert!(parse(&["plan", "--node", "domain=a.com", "--max", "0"]).is_err());
        assert!(parse(&["plan"]).is_err(), "--node is required");
        // The default and the cap are the engine's batch cap.
        let d = parse(&["plan", "--node", "domain=a.com"]).unwrap();
        let TrashMoveCommand::Plan(p) = d.cmd else {
            panic!("not a plan");
        };
        assert_eq!(p.max, whosmailing_engine::MAX_BATCH_MESSAGES);
    }

    #[test]
    fn the_global_flags_come_after_the_sub_command() {
        let a = parse(&[
            "status",
            "--db",
            "x.db",
            "--email",
            "me@gmail.com",
            "--fake-gmail",
            "f.json",
        ])
        .unwrap();
        assert_eq!(a.db.as_deref(), Some(Path::new("x.db")));
        assert_eq!(a.email.as_deref(), Some("me@gmail.com"));
        assert!(a.fake_gmail.is_some());
        assert!(
            parse(&["discard", "--db", "x.db"]).is_err(),
            "--batch is required"
        );
    }

    #[test]
    fn the_rail_refuses_a_confirmed_move_without_the_flag_before_touching_anything() {
        // No database exists at this path: the refusal must come first (exit 2, not a store error).
        let a = parse(&[
            "apply",
            "--db",
            "does not exist/x.db",
            "--batch",
            "1",
            "--confirm",
            "3f9a1c07d2be",
        ])
        .unwrap();
        let TrashMoveCommand::Apply(p) = &a.cmd else {
            panic!("not an apply");
        };
        let err = apply(&a, p, false).unwrap_err();
        assert_eq!(err.exit_code(), 2);
        assert!(
            err.message().contains("--real-account"),
            "{}",
            err.message()
        );
        // A dry run has no rail: it reaches the next step, which fails on the missing database or account.
        let dry = parse(&["apply", "--db", "does not exist/x.db", "--batch", "1"]).unwrap();
        let TrashMoveCommand::Apply(p) = &dry.cmd else {
            panic!("not an apply");
        };
        assert_ne!(apply(&dry, p, false).unwrap_err().exit_code(), 2);
    }

    #[test]
    fn utc_times_are_in_utc() {
        assert_eq!(fmt_utc(0), "1970-01-01 00:00 UTC");
        assert_eq!(fmt_utc(86_400 + 3_600 * 14 + 180), "1970-01-02 14:03 UTC");
    }
}
