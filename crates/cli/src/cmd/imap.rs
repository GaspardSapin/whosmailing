//! `whosmailing imap folders|examine` (spec `docs/specs/03-auth-imap.md` section 9).
//!
//! One connection per command through the engine (CAPABILITY, AUTHENTICATE, LIST or EXAMINE, LOGOUT); nothing
//! here can write to the mailbox. Names and counters come from the server: human output is escaped, JSON is the
//! engine's DTO as is.
//!
//! This file and `cmd/auth/mod.rs` are the only callers of `EngineConfig::production` (invariant I5).

use std::fmt::Write as _;

use serde::Serialize;
use whosmailing_bridge::{ConnectedAccount, ExamineView, FolderList};
use whosmailing_engine::{AccountRef, EngineConfig, MailboxTarget};

use crate::args::{ImapCommand, ImapExamineArgs, ImapFoldersArgs, MailboxArgs};
use crate::cmd::accounts::{
    Selector, account_line, open_engine, render_folders, run_async, select_account,
};
use crate::error::CliError;
use crate::output::{emit, emit_json, fmt_int, sanitize};

/// Runs an `imap` sub-command.
///
/// # Errors
/// Any [`CliError`]: usage (2), store or unknown account (3), authentication (6), network (7), IMAP (8).
pub fn run(cmd: &ImapCommand, json: bool) -> Result<(), CliError> {
    match cmd {
        ImapCommand::Folders(a) => folders(a, json),
        ImapCommand::Examine(a) => examine(a, json),
    }
}

/// JSON of `imap folders`: the account, then the fields of `FolderList`.
#[derive(Debug, Serialize)]
struct FoldersReport {
    account: ConnectedAccount,
    #[serde(flatten)]
    list: FolderList,
}

fn folders(a: &ImapFoldersArgs, json: bool) -> Result<(), CliError> {
    let (engine, db) = open_engine(&a.engine, EngineConfig::production)?;
    let selector = Selector::from_args(&a.account, &db)?;
    let report = run_async(async {
        let account = select_account(&engine, &selector, &db).await?;
        let list = engine
            .folders(AccountRef::Id(account.id))
            .await
            .map_err(|e| CliError::from_engine(&e, &db).for_method(account.method))?;
        Ok(FoldersReport { account, list })
    })?;
    if json {
        return emit_json(&report);
    }
    let mut out = String::new();
    let _ = writeln!(out, "account  {}", account_line(&report.account));
    out.push_str(&render_folders(&report.list));
    emit(&out)
}

/// The engine target of the `MAILBOX` / `--special-use` group (clap guarantees exactly one is set).
fn target_of(m: &MailboxArgs) -> Result<MailboxTarget, CliError> {
    match (&m.mailbox, m.special_use) {
        (Some(name), None) => Ok(MailboxTarget::Name(name.clone())),
        (None, Some(role)) => Ok(MailboxTarget::Special(role.into())),
        _ => Err(CliError::Usage(
            "give a mailbox name or --special-use, not both".to_owned(),
        )),
    }
}

fn examine(a: &ImapExamineArgs, json: bool) -> Result<(), CliError> {
    let (engine, db) = open_engine(&a.engine, EngineConfig::production)?;
    let selector = Selector::from_args(&a.account, &db)?;
    let target = target_of(&a.target)?;
    let view = run_async(async {
        let account = select_account(&engine, &selector, &db).await?;
        engine
            .examine(AccountRef::Id(account.id), target)
            .await
            .map_err(|e| CliError::from_engine(&e, &db).for_method(account.method))
    })?;
    if json {
        return emit_json(&view);
    }
    emit(&render_examine(&view))
}

/// Human rendering of an [`ExamineView`].
fn render_examine(v: &ExamineView) -> String {
    let yes_no = |b: bool| if b { "yes" } else { "no" };
    let mut out = String::new();
    let mut line = |label: &str, value: String| {
        let _ = writeln!(out, "{label:<14}{value}");
    };
    line("account", account_line(&v.account));
    line("mailbox", sanitize(&v.mailbox.name).into_owned());
    line("read-only", yes_no(v.read_only).to_owned());
    line("exists", fmt_int(u64::from(v.exists)));
    line("recent", fmt_int(u64::from(v.recent)));
    line("uidvalidity", v.uid_validity.to_string());
    line("uidnext", v.uid_next.to_string());
    line(
        "highestmodseq",
        v.highest_modseq
            .map_or_else(|| "not reported".to_owned(), |n| n.to_string()),
    );
    let caps: Vec<String> = v
        .capabilities
        .iter()
        .map(|c| sanitize(c).into_owned())
        .collect();
    line("capabilities", caps.join(" "));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::SpecialUseArg;
    use whosmailing_bridge::{CredentialState, FolderView, SpecialUse};

    fn view() -> ExamineView {
        ExamineView {
            account: ConnectedAccount {
                id: 1,
                email: "me@gmail.com".to_owned(),
                method: whosmailing_bridge::AccountMethod::OAuth,
                credentials: CredentialState::Present,
                scan: None,
            },
            mailbox: FolderView {
                name: "[Gmail]/All\u{1b}[2J".to_owned(),
                wire_name: "[Gmail]/All".to_owned(),
                delimiter: Some("/".to_owned()),
                special_use: Some(SpecialUse::All),
                is_inbox: false,
                selectable: true,
            },
            read_only: true,
            exists: 1234,
            recent: 0,
            uid_validity: 7,
            uid_next: 1235,
            highest_modseq: None,
            capabilities: vec!["IMAP4REV1".to_owned(), "CONDSTORE".to_owned()],
        }
    }

    #[test]
    fn examine_text_lists_the_counters_and_escapes_the_name() {
        let text = render_examine(&view());
        assert!(text.contains("read-only     yes"), "{text}");
        assert!(text.contains("exists        1,234"), "{text}");
        assert!(text.contains("uidvalidity   7"), "{text}");
        assert!(text.contains("highestmodseq not reported"), "{text}");
        assert!(text.contains("\\u{1b}"), "{text}");
        assert!(!text.contains('\u{1b}'));
    }

    #[test]
    fn highestmodseq_is_printed_when_present() {
        let mut v = view();
        v.highest_modseq = Some(98_765);
        assert!(render_examine(&v).contains("highestmodseq 98765"));
    }

    #[test]
    fn target_comes_from_exactly_one_flag() {
        let by_name = MailboxArgs {
            mailbox: Some("INBOX".to_owned()),
            special_use: None,
        };
        assert_eq!(
            target_of(&by_name).unwrap(),
            MailboxTarget::Name("INBOX".to_owned())
        );
        let by_role = MailboxArgs {
            mailbox: None,
            special_use: Some(SpecialUseArg::Trash),
        };
        assert_eq!(
            target_of(&by_role).unwrap(),
            MailboxTarget::Special(whosmailing_imap::SpecialUse::Trash)
        );
        let both = MailboxArgs {
            mailbox: Some("x".to_owned()),
            special_use: Some(SpecialUseArg::All),
        };
        assert_eq!(target_of(&both).unwrap_err().exit_code(), 2);
    }

    #[test]
    fn folders_report_flattens_the_list_after_the_account() {
        let report = FoldersReport {
            account: view().account,
            list: FolderList {
                folders: vec![],
                missing_special_use: vec![],
                dropped: 0,
                capabilities: vec![],
            },
        };
        assert_eq!(
            serde_json::to_string(&report).unwrap(),
            r#"{"account":{"id":1,"email":"me@gmail.com","method":"oauth","credentials":"present","scan":null},"folders":[],"missingSpecialUse":[],"dropped":0,"capabilities":[]}"#
        );
    }
}
