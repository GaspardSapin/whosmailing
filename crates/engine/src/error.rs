//! `EngineError`: what the engine reports, and its mapping to the wire error.

use whosmailing_auth::AuthError;
use whosmailing_bridge::BackendError;
use whosmailing_imap::ImapError;
use whosmailing_store::StoreError;

use crate::scan::ScanProblem;
use crate::trash::TrashProblem;

/// A failure of an engine operation.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum EngineError {
    /// OAuth, keyring or token failure.
    #[error("authentication: {0}")]
    Auth(#[from] AuthError),
    /// IMAP failure.
    #[error("imap: {0}")]
    Imap(#[from] ImapError),
    /// Database failure.
    #[error("store: {0}")]
    Store(#[from] StoreError),
    /// Unknown account id or address.
    #[error("unknown account")]
    AccountNotFound,
    /// The typed address is not valid.
    #[error("invalid e-mail address")]
    InvalidEmail,
    /// A scan refusal or failure (spec 04 section 6.1).
    #[error("scan: {0}")]
    Scan(#[from] ScanProblem),
    /// A Trash move refusal or failure (spec 07 section 8.2): `scanBusy`, `busy`, `trashRefused`,
    /// `imapProtocol` or `internal`.
    #[error("trash: {0}")]
    Trash(#[from] TrashProblem),
    /// The selection of a plan was rejected by the model (an unknown key, a stale generation, a bad path): the
    /// wire code is the `QueryError`'s.
    #[error("query: {0}")]
    Query(#[from] whosmailing_model::QueryError),
    /// A request the engine refuses before any work (wire code `badRequest`); the text is static.
    #[error("bad request: {0}")]
    BadRequest(&'static str),
    /// `<db>.lock` is held by another run (wire code `busy`).
    #[error("the database is in use by another run")]
    DatabaseBusy,
    /// The typed app password is not 16 lowercase letters (spec 09 D2, wire code `appPasswordFormat`). Checked
    /// before any network, keyring or database access; the text never holds a character of the input.
    #[error("the app password has the wrong shape")]
    AppPasswordFormat(#[from] whosmailing_auth::AppPasswordError),
    /// Gmail refused the app password, or the stored one is missing or unreadable (spec 09 D5, D13, wire code
    /// `appPasswordRejected`). One attempt was made; the text of Gmail's answer is never kept.
    #[error("the app password was refused or is not available")]
    AppPasswordRejected,
    /// An internal failure (a bug, or a phase 0 stub); the text is static.
    #[error("internal: {0}")]
    Internal(&'static str),
}

impl EngineError {
    /// The stable wire code (spec 03 section 8.2): the code of the inner error, `accountNotFound`,
    /// `invalidEmail` or `internal`. A store error maps through the table of step 2 (`store_code`).
    pub fn code(&self) -> &'static str {
        match self {
            EngineError::Auth(e) => e.code(),
            EngineError::Imap(e) => e.code(),
            EngineError::Store(e) => store_code(e),
            EngineError::AccountNotFound => "accountNotFound",
            EngineError::InvalidEmail => "invalidEmail",
            EngineError::Scan(problem) => problem.code(),
            EngineError::Trash(problem) => problem.code(),
            EngineError::Query(e) => e.code(),
            EngineError::BadRequest(_) => "badRequest",
            EngineError::AppPasswordFormat(_) => "appPasswordFormat",
            EngineError::AppPasswordRejected => "appPasswordRejected",
            EngineError::DatabaseBusy => "busy",
            EngineError::Internal(_) => "internal",
        }
    }

    /// The wire error: the code, a sanitized English message, and `details.secs` for `authTimedOut`.
    pub fn to_backend_error(&self) -> BackendError {
        let text = self.to_string();
        match self {
            EngineError::Auth(AuthError::TimedOut { secs }) => {
                BackendError::with_detail(self.code(), &text, "secs", u64::from(*secs))
            }
            // The one rule that matters (SECURITY.md G22): a time budget is `timeout`, never `corrupt`.
            EngineError::Store(StoreError::Timeout { secs, .. }) => {
                BackendError::with_detail("timeout", &text, "secs", *secs)
            }
            EngineError::Scan(problem) => match problem.refusal_reason() {
                Some(reason) => {
                    BackendError::with_text_detail(self.code(), &text, "reason", reason)
                }
                None => BackendError::new(self.code(), &text),
            },
            EngineError::Trash(problem) => match problem.refusal_reason() {
                Some(reason) => {
                    BackendError::with_text_detail(self.code(), &text, "reason", reason)
                }
                None => BackendError::new(self.code(), &text),
            },
            _ => BackendError::new(self.code(), &text),
        }
    }
}

/// The wire code of a store error: the table of `app/src-tauri/src/error.rs` (step 2), which this crate cannot
/// depend on. `StoreError` is `#[non_exhaustive]`: any future variant is `store` until it gets its own code.
fn store_code(e: &StoreError) -> &'static str {
    match e {
        StoreError::Sqlite(_) => "sqlite",
        StoreError::Io(io) if io.kind() == std::io::ErrorKind::OutOfMemory => "outOfMemory",
        StoreError::Io(_) => "io",
        StoreError::SchemaTooNew { .. } => "schemaTooNew",
        StoreError::Corrupt(_) => "corrupt",
        StoreError::InvalidInput(_) => "invalidInput",
        StoreError::NotFound(_) => "notFound",
        StoreError::Timeout { .. } => "timeout",
        _ => "store",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use whosmailing_auth::ConfigProblem;

    #[test]
    fn codes_come_from_the_inner_errors() {
        assert_eq!(
            EngineError::Auth(AuthError::NotConfigured(ConfigProblem::Missing)).code(),
            "authNotConfigured"
        );
        assert_eq!(
            EngineError::Imap(ImapError::AuthRejected).code(),
            "imapAuthFailed"
        );
        assert_eq!(EngineError::AccountNotFound.code(), "accountNotFound");
        assert_eq!(EngineError::InvalidEmail.code(), "invalidEmail");
        assert_eq!(EngineError::Internal("x").code(), "internal");
    }

    #[test]
    fn trash_problems_map_to_the_wire_codes_with_their_reason() {
        use crate::trash::TrashProblem;
        let refused = EngineError::Trash(TrashProblem::PlanTooLarge).to_backend_error();
        assert_eq!(refused.code, "trashRefused");
        assert!(whosmailing_bridge::ERROR_CODES.contains(&refused.code.as_str()));
        let details = refused.details.expect("details");
        assert_eq!(
            details.get("reason"),
            Some(&whosmailing_bridge::DetailValue::Text(
                "planTooLarge".into()
            ))
        );
        for (problem, code) in [
            (TrashProblem::Busy, "scanBusy"),
            (TrashProblem::LockHeld, "busy"),
            (TrashProblem::VerifyMismatch, "imapProtocol"),
            (TrashProblem::ModelMismatch, "internal"),
        ] {
            let wire = EngineError::Trash(problem).to_backend_error();
            assert_eq!(wire.code, code);
            assert!(wire.details.is_none());
        }
    }

    #[test]
    fn store_errors_follow_the_step_2_table() {
        let io = |kind| StoreError::Io(std::io::Error::new(kind, "x"));
        let cases = [
            (StoreError::Corrupt("x".into()), "corrupt"),
            (StoreError::InvalidInput("x".into()), "invalidInput"),
            (StoreError::NotFound("x".into()), "notFound"),
            (
                StoreError::SchemaTooNew {
                    found: 9,
                    supported: 1,
                },
                "schemaTooNew",
            ),
            (io(std::io::ErrorKind::OutOfMemory), "outOfMemory"),
            (io(std::io::ErrorKind::PermissionDenied), "io"),
        ];
        for (error, code) in cases {
            let wire = EngineError::Store(error).to_backend_error();
            assert_eq!(wire.code, code);
            assert!(whosmailing_bridge::ERROR_CODES.contains(&code), "{code}");
            assert!(wire.details.is_none());
        }
    }

    #[test]
    fn a_store_timeout_is_timeout_with_secs_never_corrupt() {
        let error = EngineError::Store(StoreError::Timeout {
            secs: 17,
            operation: "the account list",
        });
        let wire = error.to_backend_error();
        assert_eq!(wire.code, "timeout");
        let details = wire.details.expect("details");
        assert_eq!(
            details.get("secs"),
            Some(&whosmailing_bridge::DetailValue::Int(17))
        );
    }

    #[test]
    fn every_code_the_engine_produces_is_a_known_code() {
        use whosmailing_net::NetError;
        let all = [
            EngineError::Auth(AuthError::Busy),
            EngineError::Auth(AuthError::Revoked),
            EngineError::AppPasswordRejected,
            EngineError::AppPasswordFormat(whosmailing_auth::AppPasswordError::WrongLength),
            EngineError::Auth(AuthError::Network(NetError::Dns)),
            EngineError::Imap(ImapError::No),
            EngineError::Imap(ImapError::Refused("x")),
            EngineError::AccountNotFound,
            EngineError::InvalidEmail,
            EngineError::Internal("x"),
        ];
        for error in all {
            assert!(
                whosmailing_bridge::ERROR_CODES.contains(&error.code()),
                "{}",
                error.code()
            );
        }
    }

    #[test]
    fn the_app_password_codes_are_distinct_from_the_oauth_ones_and_hold_no_input() {
        let rejected = EngineError::AppPasswordRejected.to_backend_error();
        assert_eq!(rejected.code, "appPasswordRejected");
        let format = EngineError::from(whosmailing_auth::AppPasswordError::NotLowercaseLetters)
            .to_backend_error();
        assert_eq!(format.code, "appPasswordFormat");
        assert_ne!(
            rejected.code,
            EngineError::Imap(ImapError::AuthRejected).code()
        );
        assert!(rejected.details.is_none() && format.details.is_none());
    }

    #[test]
    fn timed_out_carries_its_seconds() {
        let wire = EngineError::Auth(AuthError::TimedOut { secs: 300 }).to_backend_error();
        assert_eq!(wire.code, "authTimedOut");
        assert!(wire.details.is_some());
    }
}
