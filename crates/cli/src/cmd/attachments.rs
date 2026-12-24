//! `whosmailing attachments` and `whosmailing attachments status` (spec `docs/specs/06-attachments.md` section 11).
//!
//! `attachments` runs the same engine entry point and the same run loop as `scan` and `sync` (`cmd/scan.rs`), with
//! mode `Attachments`: the opt-in, resumable pass that reads the structure of the messages (never their content).
//! A database with no complete scan, or whose `UIDVALIDITY` or `UIDNEXT` went back, or a demo database, is refused
//! with exit 8 (`scanRefused`) instead of ever scanning or syncing. Output, progress, Ctrl-C and exit codes are those
//! of `scan` (0 done and complete or up to date, 9 stopped or windows given up, 8 refused), with
//! `report.status.kind == "attachments"`.
//!
//! `attachments status` is local: no network, no lock, no engine, no keyring. It opens the database read-only, counts
//! the rows of the account's All Mail from `messages` (`Store::attachment_row_counts`), adds the per-kind split from
//! the loaded model and the date of the last complete pass (`Store::attachments_done_at`). Every number is an
//! integer; the account address goes through `output::sanitize`.

use std::fmt::Write as _;
use std::path::Path;

use serde::Serialize;
use whosmailing_model::dates::day_from_unix_secs;
use whosmailing_model::{AttachKind, AttachStat, Flags};
use whosmailing_store::{Store, StoreError};

use crate::args::{AccountArgs, AttachmentsArgs, AttachmentsCommand};
use crate::cmd::accounts::Selector;
use crate::cmd::scan::{RunSpec, execute};
use crate::db;
use crate::error::CliError;
use crate::output::{emit, emit_json, fmt_bytes, fmt_day, fmt_int, sanitize};

/// `mailboxes.name` of the scanned mailbox (the engine's constant of the same value, spec 04 D13).
const ALL_MAIL_NAME: &str = "[Gmail]/All Mail";

/// Runs `attachments` or `attachments status`.
///
/// # Errors
/// Any [`CliError`]; [`CliError::ScanIncomplete`] (exit 9) when the pass stopped or gave a window up.
pub fn run(a: &AttachmentsArgs, json: bool) -> Result<(), CliError> {
    match a.cmd {
        Some(AttachmentsCommand::Status) => status(a, json),
        None => execute(&RunSpec::of_attachments(a), json),
    }
}

/// The per-kind split of the stdout document of `attachments status --json`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
struct SplitOutput {
    pdf: AttachStat,
    images: AttachStat,
    archives: AttachStat,
    other: AttachStat,
}

/// The stdout document of `attachments status --json` (a CLI-local shape, not a bridge DTO).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusOutput {
    account_id: u32,
    #[serde(skip)]
    email: String,
    messages: u64,
    scanned: u64,
    unscanned: u64,
    with_attachments: u64,
    split: SplitOutput,
    done_at: Option<i64>,
}

/// `attachments status`: local, read-only.
///
/// # Errors
/// Usage (2) without `--db` or with a bad `--email`; `accountNotFound` (3); store errors (3).
fn status(a: &AttachmentsArgs, json: bool) -> Result<(), CliError> {
    let db_path =
        a.db.as_deref()
            .ok_or_else(|| CliError::Usage("--db <PATH> is required".to_owned()))?;
    let selector = Selector::from_args(
        &AccountArgs {
            email: a.email.clone(),
            account: a.account,
        },
        db_path,
    )?;
    let out = read_status(db_path, &selector)?;
    if json {
        emit_json(&out)
    } else {
        emit(&render_status(&out))
    }
}

/// Reads the status of the selected account from the database at `path`, opened read-only.
fn read_status(path: &Path, selector: &Selector) -> Result<StatusOutput, CliError> {
    if !path.is_file() {
        return Err(CliError::store(
            "notFound",
            format!("database not found: {}", crate::output::display_path(path)),
        ));
    }
    let on_store = |e: StoreError| db::store_error(&e, path);
    let store = Store::open_read_only(path).map_err(on_store)?;
    let accounts = store.list_accounts().map_err(on_store)?;
    let account = match selector {
        Selector::Email(email) => accounts
            .iter()
            .find(|r| r.email.eq_ignore_ascii_case(email))
            .ok_or_else(|| CliError::account_not_found("no account with that address"))?,
        Selector::Id(id) => accounts
            .iter()
            .find(|r| r.id == *id)
            .ok_or_else(|| CliError::account_not_found("no account with that id"))?,
        Selector::Only => match accounts.as_slice() {
            [only] => only,
            [] => {
                return Err(CliError::account_not_found(
                    "this database holds no account; run `whosmailing auth login --email ADDRESS`",
                ));
            }
            _ => {
                return Err(CliError::Usage(
                    "this database holds several accounts: pass --email ADDRESS or --account ID"
                        .to_owned(),
                ));
            }
        },
    };
    let mailbox = store
        .list_mailboxes()
        .map_err(on_store)?
        .into_iter()
        .find(|m| m.account_id == account.id && m.name == ALL_MAIL_NAME)
        .map(|m| m.id);
    let mut out = StatusOutput {
        account_id: account.id,
        email: account.email.clone(),
        messages: 0,
        scanned: 0,
        unscanned: 0,
        with_attachments: 0,
        split: SplitOutput::default(),
        done_at: None,
    };
    let Some(mailbox) = mailbox else {
        return Ok(out);
    };
    let counts = store.attachment_row_counts(mailbox).map_err(on_store)?;
    out.messages = counts.rows;
    out.scanned = counts.scanned;
    out.unscanned = counts.rows.saturating_sub(counts.scanned);
    out.with_attachments = counts.with_attachments;
    out.done_at = store.attachments_done_at(mailbox).map_err(on_store)?;
    if counts.with_attachments > 0 {
        let model = store.load_model().map_err(on_store)?;
        out.split = split_of(&model, mailbox);
    }
    Ok(out)
}

/// Sums the per-kind attachment parts and bytes of the rows of `mailbox` that carry attachments.
fn split_of(model: &whosmailing_model::Model, mailbox: u16) -> SplitOutput {
    let cols = model.columns();
    let mut kinds = [AttachStat::default(); 4];
    for (row, summary) in model.attachment_table().iter() {
        let i = row as usize;
        let in_mailbox = cols.src().get(i) == Some(&mailbox);
        let has = cols
            .flags()
            .get(i)
            .is_some_and(|f| f & Flags::HAS_ATTACHMENT != 0);
        if !(in_mailbox && has) {
            continue;
        }
        for k in AttachKind::ALL {
            let stat = &mut kinds[k.index()];
            stat.count = stat
                .count
                .saturating_add(u32::from(summary.count[k.index()]));
            stat.bytes = stat
                .bytes
                .saturating_add(u64::from(summary.bytes[k.index()]));
        }
    }
    let [pdf, images, archives, other] = kinds;
    SplitOutput {
        pdf,
        images,
        archives,
        other,
    }
}

/// Human rendering of `attachments status`.
fn render_status(o: &StatusOutput) -> String {
    let mut out = String::new();
    let mut line = |label: &str, value: String| {
        let _ = writeln!(out, "{label:<18}{value}");
    };
    line(
        "account",
        format!("{}  (id {})", sanitize(&o.email), o.account_id),
    );
    line("messages", fmt_int(o.messages));
    line("scanned", fmt_int(o.scanned));
    line("unscanned", fmt_int(o.unscanned));
    line("with attachments", fmt_int(o.with_attachments));
    for (label, stat) in [
        ("pdf", o.split.pdf),
        ("images", o.split.images),
        ("archives", o.split.archives),
        ("other", o.split.other),
    ] {
        line(
            label,
            format!(
                "{} parts, {}",
                fmt_int(u64::from(stat.count)),
                fmt_bytes(stat.bytes)
            ),
        );
    }
    line(
        "last complete",
        o.done_at.map_or_else(
            || "never".to_owned(),
            |t| format!("{} UTC", fmt_day(day_from_unix_secs(t))),
        ),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser as _;
    use whosmailing_engine::RunMode;

    fn parse(extra: &[&str]) -> AttachmentsArgs {
        let mut argv = vec!["whosmailing", "attachments", "--db", "dir with space/x.db"];
        argv.extend_from_slice(extra);
        let cli = crate::args::Cli::try_parse_from(argv).unwrap();
        let crate::args::Command::Attachments(a) = cli.command else {
            panic!("not an attachments command");
        };
        a
    }

    #[test]
    fn the_run_uses_mode_attachments_and_never_restarts_or_verifies() {
        let a = parse(&["--connections", "2", "--rescan", "--window", "100"]);
        let spec = RunSpec::of_attachments(&a);
        assert_eq!(spec.mode, RunMode::Attachments);
        assert!(spec.rescan && !spec.restart && !spec.verify);
        assert_eq!(spec.connections, 2);
        assert_eq!(spec.window, Some(100));
    }

    #[test]
    fn scan_and_sync_never_rescan() {
        let cli =
            crate::args::Cli::try_parse_from(["whosmailing", "scan", "--db", "x.db"]).unwrap();
        let crate::args::Command::Scan(a) = cli.command else {
            panic!("not a scan command");
        };
        let spec = RunSpec::of_scan(&a);
        assert!(!spec.rescan && spec.window.is_none());
    }

    fn status_args(extra: &[&str]) -> AttachmentsArgs {
        let mut argv = vec!["whosmailing", "attachments", "status"];
        argv.extend_from_slice(extra);
        let cli = crate::args::Cli::try_parse_from(argv).unwrap();
        let crate::args::Command::Attachments(a) = cli.command else {
            panic!("not an attachments command");
        };
        a
    }

    fn demo_db(dir: &std::path::Path) -> std::path::PathBuf {
        let path = dir.join("with space.db");
        let model = whosmailing_model::generate(&whosmailing_model::DemoConfig {
            count: 2_000,
            ..whosmailing_model::DemoConfig::default()
        });
        db::create_and_save(&path, &model, "demo@gmail.com", 1, false).unwrap();
        path
    }

    #[test]
    fn status_without_db_is_a_usage_error() {
        let a = status_args(&[]);
        assert_eq!(run(&a, false).unwrap_err().exit_code(), 2);
    }

    #[test]
    fn status_reads_counts_and_split_from_a_database_without_the_network() {
        let dir = tempfile::tempdir().unwrap();
        let path = demo_db(dir.path());
        let out = read_status(&path, &Selector::Only).unwrap();
        assert_eq!(out.messages, 2_000);
        assert_eq!(out.scanned + out.unscanned, out.messages);
        assert!(out.with_attachments <= out.scanned);
        let parts = out.split.pdf.count
            + out.split.images.count
            + out.split.archives.count
            + out.split.other.count;
        assert!(parts >= u32::try_from(out.with_attachments).unwrap());
        assert_eq!(out.done_at, None);
        let by_email = read_status(&path, &Selector::Email("demo@gmail.com".to_owned())).unwrap();
        assert_eq!(by_email, out);
        assert_eq!(
            read_status(&path, &Selector::Id(99))
                .unwrap_err()
                .exit_code(),
            3
        );
        assert_eq!(
            read_status(&dir.path().join("missing.db"), &Selector::Only)
                .unwrap_err()
                .exit_code(),
            3
        );
    }

    #[test]
    fn status_json_has_the_documented_keys_and_no_address() {
        let out = StatusOutput {
            account_id: 1,
            email: "me@gmail.com".to_owned(),
            messages: 12_500,
            scanned: 12_500,
            unscanned: 0,
            with_attachments: 2_500,
            split: SplitOutput {
                pdf: AttachStat {
                    count: 1_203,
                    bytes: 981_234_567,
                },
                ..SplitOutput::default()
            },
            done_at: Some(1_797_100_000),
        };
        let v = serde_json::to_value(&out).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "accountId": 1, "messages": 12_500, "scanned": 12_500, "unscanned": 0,
                "withAttachments": 2_500,
                "split": {
                    "pdf": {"count": 1_203, "bytes": 981_234_567},
                    "images": {"count": 0, "bytes": 0},
                    "archives": {"count": 0, "bytes": 0},
                    "other": {"count": 0, "bytes": 0}
                },
                "doneAt": 1_797_100_000
            })
        );
    }

    #[test]
    fn status_human_rendering_escapes_the_address_and_says_never() {
        let out = StatusOutput {
            account_id: 2,
            email: "a\u{1b}[31m@gmail.com".to_owned(),
            messages: 1_000,
            scanned: 250,
            unscanned: 750,
            with_attachments: 10,
            split: SplitOutput::default(),
            done_at: None,
        };
        let text = render_status(&out);
        assert!(!text.contains('\u{1b}'), "{text}");
        assert!(text.contains("unscanned         750"), "{text}");
        assert!(text.contains("last complete     never"), "{text}");
        let done = StatusOutput {
            done_at: Some(1_797_100_000),
            ..out
        };
        assert!(render_status(&done).contains(" UTC"));
    }
}
