//! `CliError`: every failure of a command, mapped to the exit codes of spec §7.
//!
//! | Code | Meaning |
//! |---|---|
//! | 0 | success |
//! | 1 | internal error |
//! | 2 | usage error (clap, invalid argument combination) |
//! | 3 | store error (open, I/O, schema, corrupt, refusing to overwrite) |
//! | 4 | query error (bad axes/path, unknown key or label) |
//! | 5 | `bench --check`: a target was missed |
//! | 6 | authentication (`auth*`, `keyringUnavailable`, `browserUnavailable`, `imapAuthFailed`) |
//! | 7 | network or TLS (`networkUnavailable`, `tlsFailed`) |
//! | 8 | IMAP protocol or mailbox (`imapProtocol`, `mailboxNotFound`, `scanRefused`, `trashRefused`) |
//! | 9 | scan incomplete: progress saved, rerun the same command (`scan`, spec 04 section 9.3) |
//!
//! Codes 6 to 8 come from the engine (spec `docs/specs/03-auth-imap.md` section 9.3): [`CliError::from_engine`]
//! maps an `EngineError` through [`exit_for_code`], one table for the whole range.

use std::path::Path;

use serde::Serialize;
use whosmailing_bridge::AccountMethod;
use whosmailing_engine::{EngineError, ScanProblem};
use whosmailing_imap::ImapError;
use whosmailing_model::{Axis, QueryError};

/// Exit code: success.
pub const EXIT_OK: u8 = 0;
/// Exit code: internal error.
pub const EXIT_INTERNAL: u8 = 1;
/// Exit code: usage error.
pub const EXIT_USAGE: u8 = 2;
/// Exit code: store error.
pub const EXIT_STORE: u8 = 3;
/// Exit code: query error.
pub const EXIT_QUERY: u8 = 4;
/// Exit code: `bench --check` target missed.
pub const EXIT_CHECK: u8 = 5;
/// Exit code: authentication (OAuth, keyring, browser, IMAP credentials).
pub const EXIT_AUTH: u8 = 6;
/// Exit code: network or TLS failure.
pub const EXIT_NETWORK: u8 = 7;
/// Exit code: IMAP protocol error, unknown mailbox or a refused scan.
pub const EXIT_IMAP: u8 = 8;
/// Exit code: the scan stopped or left failed chunks; what was saved is kept and the same command resumes it.
pub const EXIT_SCAN_INCOMPLETE: u8 = 9;

/// Wire codes that exit with [`EXIT_AUTH`] (spec 03 section 9.3).
const AUTH_CODES: [&str; 11] = [
    "authNotConfigured",
    "authBusy",
    "authCancelled",
    "authTimedOut",
    "authDenied",
    "authFailed",
    "authRevoked",
    "keyringUnavailable",
    "browserUnavailable",
    "imapAuthFailed",
    "appPasswordRejected",
];
/// Wire codes that exit with [`EXIT_NETWORK`].
const NETWORK_CODES: [&str; 2] = ["networkUnavailable", "tlsFailed"];
/// Wire codes that exit with [`EXIT_IMAP`].
const IMAP_CODES: [&str; 4] = [
    "imapProtocol",
    "mailboxNotFound",
    "scanRefused",
    "trashRefused",
];
/// Wire codes that exit with [`EXIT_STORE`] besides the store's own (`accountNotFound`, `busy`, `scanBusy`).
const STORE_CODES: [&str; 3] = ["accountNotFound", "busy", "scanBusy"];

/// Exit code of an engine wire code (spec 03 section 9.3, spec 04 section 9.3): 6 authentication, 7 network or TLS,
/// 8 IMAP and `scanRefused`, 3 `accountNotFound`, `busy` and `scanBusy`, 2 `invalidEmail`, 1 for `internal` and for any code this table does not know.
/// Store codes (`sqlite`, `io`, `corrupt`...) never reach it: [`CliError::from_engine`] maps a `StoreError`
/// through `db::store_error` first.
pub fn exit_for_code(code: &str) -> u8 {
    if AUTH_CODES.contains(&code) {
        EXIT_AUTH
    } else if NETWORK_CODES.contains(&code) {
        EXIT_NETWORK
    } else if IMAP_CODES.contains(&code) {
        EXIT_IMAP
    } else if STORE_CODES.contains(&code) {
        EXIT_STORE
    } else if code == "invalidEmail" || code == "appPasswordFormat" {
        EXIT_USAGE
    } else {
        EXIT_INTERNAL
    }
}

/// A short next step for the codes where one helps, appended to the message. No URL: the CLI source holds no
/// network literal (invariant I1).
fn hint(code: &str) -> Option<&'static str> {
    match code {
        "authNotConfigured" => Some(
            "see GOOGLE-SETUP.md (in docs/ of the source, beside the program in a package), then check it with `whosmailing auth client`",
        ),
        "authRevoked" => Some(
            "the sign-in expired or was revoked (Google expires it after 7 days for an app in Testing mode): run `whosmailing auth login` again",
        ),
        "appPasswordRejected" => Some(
            "Gmail refused this app password. WhosMailing will not try again until a new one is entered, to avoid locking the account: create a new app password in your Google account (see GOOGLE-SETUP.md), then run `whosmailing auth login --email ADDRESS --app-password-stdin` again",
        ),
        "appPasswordFormat" => Some(
            "an app password is 16 lowercase letters, shown by Google in four groups of four; never type your real Google password here",
        ),
        "authDenied" => Some("the address must be a test user of your OAuth client"),
        "keyringUnavailable" => Some(
            "this system has no usable credential store (a headless Linux or WSL has none); WhosMailing never keeps a token in a file",
        ),
        "imapAuthFailed" => Some(
            "check that the address is the Google account you picked and that IMAP access is enabled",
        ),
        "tlsFailed" => Some(
            "a proxy or an antivirus may be intercepting the connection; WhosMailing never skips the certificate check",
        ),
        "accountNotFound" => {
            Some("run `whosmailing auth status` to list the accounts, or `whosmailing auth login`")
        }
        "busy" => Some("another whosmailing run is using this database: wait for it to finish"),
        _ => None,
    }
}

/// The next step for a refused scan, by the `details.reason` of `scanRefused` (spec 04 section 8.2).
fn refusal_hint(reason: &str) -> Option<&'static str> {
    match reason {
        "allMailHidden" | "sentHidden" => Some(
            "Gmail hides a folder the scan needs from IMAP: turn it on in the Gmail settings, tab Labels, column IMAP, then run the scan again",
        ),
        "demoDatabase" => {
            Some("this database holds demo data: use another --db for a real account")
        }
        "mailboxTooLarge" => Some(
            "the mailbox is above the limits of one scan (10,000,000 messages or 200,000 chunks)",
        ),
        "noCompleteScan" => Some(
            "this database has no complete scan to bring up to date: run `whosmailing scan` first",
        ),
        "fullScanNeeded" => Some(
            "Gmail renumbered this mailbox, so a sync cannot continue the stored scan: run `whosmailing scan` (it starts a full scan again)",
        ),
        _ => None,
    }
}

/// The next step for a refused Trash move plan or move, by the `details.reason` of `trashRefused` (spec 07
/// section 9).
fn trash_hint(reason: &str) -> Option<&'static str> {
    match reason {
        "demoDatabase" => {
            Some("this database holds demo data: use another --db for a real account")
        }
        "noCompleteScan" => {
            Some("run `whosmailing scan` first: the Trash move works on a complete scan")
        }
        "fullScanNeeded" => Some(
            "Gmail renumbered the mailbox since the plan: run `whosmailing scan`, then plan again",
        ),
        "planEmpty" => Some(
            "nothing is left to move after the protections (starred mail, drafts and, unless --box sent, sent mail)",
        ),
        "planTooLarge" => Some("narrow the selection (a sender, a year) or lower the node"),
        "planExpired" => Some("a plan lasts 24 hours: run `whosmailing trash plan` again"),
        "planChanged" => Some("the stored batch does not match its digest: plan again"),
        "confirmMismatch" => Some(
            "the code is not this batch's: copy it from `whosmailing trash plan` or from the dry run",
        ),
        "batchNotFound" => Some("list the batches with `whosmailing trash status`"),
        "alreadyDone" => Some("this batch was already moved to Gmail's Trash"),
        "allMailHidden" | "trashHidden" => Some(
            "Gmail hides a folder the Trash move needs from IMAP: turn it on in the Gmail settings, tab Labels, column IMAP",
        ),
        "moveUnsupported" => Some("this server cannot move messages; nothing was changed"),
        _ => None,
    }
}

/// The whole message of `authRevoked` for an account that signs in with an app password: nothing expires after some
/// days there, and `auth login` alone would start the Google sign-in.
const APP_PASSWORD_GONE: &str = "the app password of this account is missing on this computer or no longer valid: run `whosmailing auth login --email ADDRESS --app-password-prompt` to sign in again";

/// Next step when the server has no `CONDSTORE` or no `HIGHESTMODSEQ` (spec 05 D9): no sync is possible.
const CONDSTORE_HINT: &str = "this server cannot report changes since the last sync; `whosmailing scan --restart` is the only way to refresh the database";
/// Next step after the totals check of a sync failed (spec 05 D10): nothing was deleted.
const INCONSISTENT_HINT: &str = "nothing was deleted locally; rerun `whosmailing sync`, or `whosmailing scan --restart` if it persists";

/// A command failure.
#[derive(Debug)]
pub enum CliError {
    /// Invalid argument combination detected after parsing (exit 2).
    Usage(String),
    /// Database could not be opened, read, written or is in an unexpected state (exit 3).
    Store {
        /// Stable machine code (`notFound`, `exists`, `sqlite`, `io`, `schemaTooNew`, `corrupt`, …).
        code: &'static str,
        /// Human-readable message.
        message: String,
    },
    /// The model rejected the query (exit 4).
    Query(QueryError),
    /// An `axis=label` argument names a label that does not exist (exit 4).
    UnknownLabel {
        /// Axis of the label.
        axis: Axis,
        /// Label as given on the command line.
        label: String,
    },
    /// `bench --check`: at least one target was missed (exit 5).
    CheckFailed(String),
    /// A failure reported by the engine: authentication (6), network or TLS (7), IMAP (8), unknown account (3),
    /// invalid address (2) or internal (1). Built by [`CliError::from_engine`].
    Engine {
        /// Stable wire code of spec 03 section 8.2 (`authFailed`, `tlsFailed`, ...).
        code: &'static str,
        /// Exit code, from [`exit_for_code`].
        exit: u8,
        /// Human-readable message, with a hint where one helps.
        message: String,
    },
    /// A scan that did not finish but saved its progress (exit 9): stopped by the user, the daily budget or
    /// throttling, or done with failed chunks. The report was already printed; the message says what to do.
    ScanIncomplete(String),
    /// Anything else (exit 1).
    Internal(anyhow::Error),
}

impl CliError {
    /// Builds a [`CliError::Store`].
    pub fn store(code: &'static str, message: impl Into<String>) -> Self {
        Self::Store {
            code,
            message: message.into(),
        }
    }

    /// `accountNotFound` (exit 3): no account matches what the user typed, or the database holds none.
    pub fn account_not_found(message: impl Into<String>) -> Self {
        Self::Engine {
            code: "accountNotFound",
            exit: EXIT_STORE,
            message: message.into(),
        }
    }

    /// Maps an engine failure to a [`CliError`]. A `StoreError` goes through `db::store_error` (exit 3, the codes
    /// of `info` and `query`, naming `db`); every other error keeps the engine's wire code, its sanitized English
    /// message and the exit code of [`exit_for_code`].
    pub fn from_engine(e: &EngineError, db: &Path) -> Self {
        if let EngineError::Store(se) = e {
            return crate::db::store_error(se, db);
        }
        let code = e.code();
        let text = e.to_backend_error().message;
        let refusal = match e {
            EngineError::Scan(problem) => problem.refusal_reason().and_then(refusal_hint),
            EngineError::Trash(problem) => problem.refusal_reason().and_then(trash_hint),
            _ => None,
        };
        let condstore_missing = matches!(
            e,
            EngineError::Imap(ImapError::MissingCapability("CONDSTORE"))
        );
        let inconsistent = matches!(e, EngineError::Scan(ScanProblem::SyncInconsistent));
        let refusal = refusal
            .or_else(|| condstore_missing.then_some(CONDSTORE_HINT))
            .or_else(|| inconsistent.then_some(INCONSISTENT_HINT));
        let message = match refusal.or_else(|| hint(code)) {
            Some(h) => format!("{text}; {h}"),
            None => text,
        };
        Self::Engine {
            code,
            exit: exit_for_code(code),
            message,
        }
    }

    /// Rewords a failure for the sign-in method of the account it happened on. Inputs: the error and the method
    /// recorded for the account. Output: the same error, except that `authRevoked` on an app-password account says
    /// that the password is missing or no longer valid (the code and the exit code do not change).
    #[must_use]
    pub fn for_method(mut self, method: AccountMethod) -> Self {
        if let (
            AccountMethod::AppPassword,
            Self::Engine {
                code: "authRevoked",
                message,
                ..
            },
        ) = (method, &mut self)
        {
            APP_PASSWORD_GONE.clone_into(message);
        }
        self
    }

    /// Process exit code (spec §7).
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Engine { exit, .. } => *exit,
            Self::Usage(_) => EXIT_USAGE,
            Self::Store { .. } => EXIT_STORE,
            Self::Query(_) | Self::UnknownLabel { .. } => EXIT_QUERY,
            Self::CheckFailed(_) => EXIT_CHECK,
            Self::ScanIncomplete(_) => EXIT_SCAN_INCOMPLETE,
            Self::Internal(_) => EXIT_INTERNAL,
        }
    }

    /// Stable machine code (camelCase).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Usage(_) => "usage",
            Self::Store { code, .. } | Self::Engine { code, .. } => code,
            Self::Query(e) => e.code(),
            Self::UnknownLabel { .. } => "unknownLabel",
            Self::CheckFailed(_) => "targetMissed",
            Self::ScanIncomplete(_) => "scanIncomplete",
            Self::Internal(_) => "internal",
        }
    }

    /// Human-readable message.
    pub fn message(&self) -> String {
        match self {
            Self::Usage(m) | Self::CheckFailed(m) | Self::ScanIncomplete(m) => m.clone(),
            Self::Store { message, .. } | Self::Engine { message, .. } => message.clone(),
            Self::Query(e) => e.to_string(),
            Self::UnknownLabel { axis, label } => {
                format!("no {axis} named `{label}` in this database")
            }
            Self::Internal(e) => format!("{e:#}"),
        }
    }

    /// JSON body written on stderr with `--json`:
    /// `{"error": {"code", "message", "exitCode"}}`.
    pub fn to_json(&self) -> String {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Body<'a> {
            code: &'a str,
            message: String,
            exit_code: u8,
        }
        #[derive(Serialize)]
        struct Wrapper<'a> {
            error: Body<'a>,
        }
        let w = Wrapper {
            error: Body {
                code: self.code(),
                message: self.message(),
                exit_code: self.exit_code(),
            },
        };
        serde_json::to_string(&w).unwrap_or_else(|_| {
            format!(
                "{{\"error\":{{\"code\":\"internal\",\"message\":\"\",\"exitCode\":{}}}}}",
                self.exit_code()
            )
        })
    }
}

impl From<QueryError> for CliError {
    fn from(e: QueryError) -> Self {
        Self::Query(e)
    }
}

impl From<anyhow::Error> for CliError {
    fn from(e: anyhow::Error) -> Self {
        Self::Internal(e)
    }
}

impl From<std::io::Error> for CliError {
    /// Plain I/O errors outside the store (stdout, child process) are internal.
    fn from(e: std::io::Error) -> Self {
        Self::Internal(e.into())
    }
}

impl From<serde_json::Error> for CliError {
    fn from(e: serde_json::Error) -> Self {
        Self::Internal(e.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_match_spec() {
        assert_eq!(CliError::Usage(String::new()).exit_code(), 2);
        assert_eq!(CliError::store("io", "x").exit_code(), 3);
        assert_eq!(CliError::Query(QueryError::EmptyGroupBy).exit_code(), 4);
        let unknown = CliError::UnknownLabel {
            axis: Axis::Domain,
            label: "x".into(),
        };
        assert_eq!(unknown.exit_code(), 4);
        assert_eq!(CliError::CheckFailed(String::new()).exit_code(), 5);
        assert_eq!(CliError::Internal(anyhow::anyhow!("x")).exit_code(), 1);
        let incomplete = CliError::ScanIncomplete("x".into());
        assert_eq!(
            (incomplete.exit_code(), incomplete.code()),
            (9, "scanIncomplete")
        );
    }

    #[test]
    fn sync_failures_exit_8_and_say_what_to_do() {
        let db = Path::new("x.db");
        let c = CliError::from_engine(
            &EngineError::Imap(ImapError::MissingCapability("CONDSTORE")),
            db,
        );
        assert_eq!((c.exit_code(), c.code()), (8, "imapProtocol"));
        assert!(c.message().contains("scan --restart"), "{}", c.message());
        let c = CliError::from_engine(&EngineError::Scan(ScanProblem::SyncInconsistent), db);
        assert_eq!((c.exit_code(), c.code()), (8, "imapProtocol"));
        assert!(
            c.message().contains("nothing was deleted"),
            "{}",
            c.message()
        );
        for problem in [ScanProblem::NoCompleteScan, ScanProblem::FullScanNeeded] {
            let c = CliError::from_engine(&EngineError::Scan(problem), db);
            assert_eq!((c.exit_code(), c.code()), (8, "scanRefused"));
        }
    }

    #[test]
    fn a_revoked_sign_in_is_worded_for_the_method_of_the_account() {
        let revoked = || {
            let e = EngineError::Auth(whosmailing_auth::AuthError::Revoked);
            CliError::from_engine(&e, Path::new("x.db"))
        };
        let google = revoked().for_method(AccountMethod::OAuth);
        assert!(google.message().contains("7 days"), "{}", google.message());
        let password = revoked().for_method(AccountMethod::AppPassword);
        let text = password.message();
        assert!(text.contains("--app-password-prompt"), "{text}");
        assert!(text.contains("missing on this computer"), "{text}");
        assert!(
            !text.contains("7 days") && !text.contains("Testing"),
            "{text}"
        );
        assert_eq!((password.exit_code(), password.code()), (6, "authRevoked"));
        // Any other failure is left as it is.
        let other = CliError::from_engine(&EngineError::AccountNotFound, Path::new("x.db"));
        let before = other.message();
        assert_eq!(
            other.for_method(AccountMethod::AppPassword).message(),
            before
        );
    }

    #[test]
    fn scan_codes_map_to_the_exit_codes_of_spec_04() {
        assert_eq!(exit_for_code("scanBusy"), 3);
        assert_eq!(exit_for_code("busy"), 3);
        assert_eq!(exit_for_code("scanRefused"), 8);
        // A refused scan keeps its code and says what to do about it.
        for (problem, word) in [
            (ScanProblem::AllMailHidden, "IMAP"),
            (ScanProblem::SentHidden, "IMAP"),
            (ScanProblem::DemoDatabase, "demo data"),
            (ScanProblem::MailboxTooLarge, "limits"),
            (ScanProblem::NoCompleteScan, "whosmailing scan"),
            (ScanProblem::FullScanNeeded, "full scan"),
        ] {
            let c = CliError::from_engine(&EngineError::Scan(problem), Path::new("x.db"));
            assert_eq!((c.code(), c.exit_code()), ("scanRefused", 8));
            assert!(c.message().contains(word), "{}", c.message());
        }
        let busy = CliError::from_engine(&EngineError::Scan(ScanProblem::Busy), Path::new("x.db"));
        assert_eq!((busy.code(), busy.exit_code()), ("scanBusy", 3));
        let locked = CliError::from_engine(&EngineError::DatabaseBusy, Path::new("x.db"));
        assert_eq!((locked.code(), locked.exit_code()), ("busy", 3));
        let moved = CliError::from_engine(
            &EngineError::Scan(ScanProblem::UidValidityChanged),
            Path::new("x.db"),
        );
        assert_eq!((moved.code(), moved.exit_code()), ("imapProtocol", 8));
    }

    #[test]
    fn trash_problems_map_to_the_exit_codes_of_spec_07() {
        use whosmailing_engine::TrashProblem as P;
        let db = Path::new("x.db");
        for p in [
            P::DemoDatabase,
            P::NoCompleteScan,
            P::FullScanNeeded,
            P::PlanEmpty,
            P::PlanTooLarge,
            P::PlanExpired,
            P::PlanChanged,
            P::ConfirmMismatch,
            P::BatchNotFound,
            P::AlreadyDone,
            P::AllMailHidden,
            P::TrashHidden,
            P::MoveUnsupported,
        ] {
            let c = CliError::from_engine(&EngineError::Trash(p), db);
            assert_eq!((c.code(), c.exit_code()), ("trashRefused", 8), "{p:?}");
            // Every refusal says what to do next, never a text from the server.
            assert!(c.message().contains(';'), "{p:?}: {}", c.message());
        }
        for p in [P::UidValidityChanged, P::VerifyMismatch, P::MoveRefused] {
            let c = CliError::from_engine(&EngineError::Trash(p), db);
            assert_eq!((c.code(), c.exit_code()), ("imapProtocol", 8), "{p:?}");
        }
        let busy = CliError::from_engine(&EngineError::Trash(P::Busy), db);
        assert_eq!((busy.code(), busy.exit_code()), ("scanBusy", 3));
        let locked = CliError::from_engine(&EngineError::Trash(P::LockHeld), db);
        assert_eq!((locked.code(), locked.exit_code()), ("busy", 3));
    }

    #[test]
    fn engine_codes_map_to_the_exit_codes_of_the_spec() {
        for code in AUTH_CODES {
            assert_eq!(exit_for_code(code), 6, "{code}");
        }
        for code in ["networkUnavailable", "tlsFailed"] {
            assert_eq!(exit_for_code(code), 7, "{code}");
        }
        for code in [
            "imapProtocol",
            "mailboxNotFound",
            "scanRefused",
            "trashRefused",
        ] {
            assert_eq!(exit_for_code(code), 8, "{code}");
        }
        for code in ["accountNotFound", "busy"] {
            assert_eq!(exit_for_code(code), 3, "{code}");
        }
        assert_eq!(exit_for_code("invalidEmail"), 2);
        assert_eq!(exit_for_code("internal"), 1);
        assert_eq!(exit_for_code("someFutureCode"), 1);
    }

    #[test]
    fn engine_errors_keep_their_wire_code() {
        use whosmailing_auth::{AuthError, ConfigProblem};
        let e = EngineError::Auth(AuthError::NotConfigured(ConfigProblem::Missing));
        let c = CliError::from_engine(&e, Path::new("x.db"));
        assert_eq!(c.code(), "authNotConfigured");
        assert_eq!(c.exit_code(), 6);
        assert!(c.message().contains("GOOGLE-SETUP.md"), "{}", c.message());
        let c = CliError::from_engine(&EngineError::InvalidEmail, Path::new("x.db"));
        assert_eq!((c.code(), c.exit_code()), ("invalidEmail", 2));
        let c = CliError::from_engine(&EngineError::AccountNotFound, Path::new("x.db"));
        assert_eq!((c.code(), c.exit_code()), ("accountNotFound", 3));
    }

    #[test]
    fn a_store_error_inside_the_engine_is_exit_3_with_the_store_codes() {
        let e = EngineError::Store(whosmailing_store::StoreError::NotFound("x".into()));
        let c = CliError::from_engine(&e, Path::new("x.db"));
        assert_eq!((c.code(), c.exit_code()), ("notFound", 3));
    }

    #[test]
    fn json_error_shape() {
        let e = CliError::Query(QueryError::PathTooDeep);
        let v: serde_json::Value = serde_json::from_str(&e.to_json()).unwrap();
        assert_eq!(v["error"]["code"], "pathTooDeep");
        assert_eq!(v["error"]["exitCode"], 4);
        assert!(v["error"]["message"].as_str().unwrap().contains("deeper"));
    }
}
