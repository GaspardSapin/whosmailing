//! `BackendError` and the error codes (spec 02-ui.md section 5.1).
//!
//! `message` is English, sanitized, for logs and tests; the UI shows the locale text keyed
//! `error.<code>` and never `message`. `details` carries only `secs` for `timeout` and `authTimedOut`.

use std::any::Any;
use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use whosmailing_model::QueryError;

use crate::text::sanitize_message;

/// Every code a backend can produce, in the order of the spec table (section 5.1). The TypeScript
/// `ERROR_CODES` of `app/src/backend/backend.ts` is this list (a test compares them).
/// `backendUnavailable` and `desktopOnly` are frontend-only; `busy` is the code of a `<db>.lock` held by another
/// run. The sixteen codes between `internal` and `scanBusy` are the account codes of step 3 (spec
/// 03-auth-imap.md section 8.2); `scanBusy` and `scanRefused` are the scan codes of step 4 (spec 04-scan.md
/// section 8.2); `trashRefused` is the step-7 code (spec 07-trash.md section 9, `details.reason`); `appPasswordFormat` and
/// `appPasswordRejected` are the step-9 codes (spec 09-app-password.md section 9).
pub const ERROR_CODES: &[&str] = &[
    "emptyGroupBy",
    "duplicateAxis",
    "messageNotLast",
    "pathTooDeep",
    "pathAxisMismatch",
    "missingGeneration",
    "unknownKey",
    "staleGeneration",
    "sqlite",
    "io",
    "outOfMemory",
    "timeout",
    "schemaTooNew",
    "corrupt",
    "invalidInput",
    "notFound",
    "store",
    "busy",
    "badRequest",
    "notInitialized",
    "unsupported",
    "internal",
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
    "networkUnavailable",
    "tlsFailed",
    "imapProtocol",
    "mailboxNotFound",
    "accountNotFound",
    "invalidEmail",
    "scanBusy",
    "scanRefused",
    "trashRefused",
    "appPasswordFormat",
    "appPasswordRejected",
    "backendUnavailable",
    "desktopOnly",
];

/// A value of `BackendError.details`: a string or a non-negative integer below 2^53.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(untagged)]
pub enum DetailValue {
    /// An integer (for example `secs`).
    Int(u64),
    /// A string.
    Text(String),
}

/// An error as it crosses the wire: `{ code, message, details }`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct BackendError {
    /// One of [`ERROR_CODES`].
    pub code: String,
    /// English text, sanitized and clipped; for logs and tests only.
    pub message: String,
    /// Extra values; only `secs` for `timeout`.
    #[cfg_attr(feature = "ts", ts(type = "Record<string, string | number> | null"))]
    pub details: Option<BTreeMap<String, DetailValue>>,
}

impl BackendError {
    /// An error with a sanitized message and no details.
    pub fn new(code: &str, message: &str) -> Self {
        Self {
            code: code.to_owned(),
            message: sanitize_message(message),
            details: None,
        }
    }

    /// An error with one integer detail (`timeout` carries `secs`).
    pub fn with_detail(code: &str, message: &str, key: &str, value: u64) -> Self {
        let mut e = Self::new(code, message);
        e.details = Some(BTreeMap::from([(key.to_owned(), DetailValue::Int(value))]));
        e
    }

    /// An error with one text detail (`scanRefused` carries `reason`). The key and the value are static
    /// identifiers chosen by the caller, never text from the server; the value is sanitized anyway.
    pub fn with_text_detail(code: &str, message: &str, key: &str, value: &str) -> Self {
        let mut e = Self::new(code, message);
        e.details = Some(BTreeMap::from([(
            key.to_owned(),
            DetailValue::Text(sanitize_message(value)),
        )]));
        e
    }

    /// `timeout` with `details.secs` (never `corrupt`, SECURITY.md G22).
    pub fn timeout(secs: u64) -> Self {
        Self::with_detail(
            "timeout",
            "the database read exceeded its time budget",
            "secs",
            secs,
        )
    }

    /// `badRequest`: malformed JSON, a wrong field type, an unknown op or an out-of-range value.
    pub fn bad_request(message: &str) -> Self {
        Self::new("badRequest", message)
    }

    /// `notInitialized`: a query before `init`.
    pub fn not_initialized() -> Self {
        Self::new("notInitialized", "the data is not loaded yet")
    }

    /// `unsupported`: a function that does not exist at this step.
    pub fn unsupported() -> Self {
        Self::new("unsupported", "not available at this step")
    }

    /// `internal`: an unexpected failure (also logged by the caller).
    pub fn internal(message: &str) -> Self {
        Self::new("internal", message)
    }

    /// Maps a caught panic payload to `internal`. The payload text (a `&str` or `String`) goes into
    /// the sanitized message.
    pub fn from_panic(payload: Box<dyn Any + Send>) -> Self {
        let text = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown panic".to_owned());
        Self::internal(&format!("panic: {text}"))
    }
}

impl From<QueryError> for BackendError {
    /// The code is `QueryError::code()`, the message its `Display` text.
    fn from(e: QueryError) -> Self {
        Self::new(e.code(), &e.to_string())
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for BackendError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_error_codes_map_one_to_one() {
        use whosmailing_model::Axis;
        let all = [
            QueryError::EmptyGroupBy,
            QueryError::DuplicateAxis(Axis::Domain),
            QueryError::MessageNotLast,
            QueryError::PathTooDeep,
            QueryError::PathAxisMismatch {
                depth: 1,
                expected: Axis::Sender,
                got: Axis::Year,
            },
            QueryError::UnknownKey {
                axis: Axis::Domain,
                key: 7,
            },
            QueryError::StaleGeneration {
                expected: 1,
                current: 2,
            },
            QueryError::MissingGeneration,
        ];
        for e in all {
            let code = e.code();
            let b = BackendError::from(e);
            assert_eq!(b.code, code);
            assert!(
                ERROR_CODES.contains(&code),
                "{code} missing from ERROR_CODES"
            );
            assert!(b.details.is_none());
        }
    }

    #[test]
    fn codes_are_unique() {
        let mut v = ERROR_CODES.to_vec();
        v.sort_unstable();
        v.dedup();
        assert_eq!(v.len(), ERROR_CODES.len());
    }

    #[test]
    fn timeout_carries_secs_and_is_not_corrupt() {
        let e = BackendError::timeout(12);
        assert_eq!(e.code, "timeout");
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"code":"timeout","message":"the database read exceeded its time budget","details":{"secs":12}}"#
        );
    }

    #[test]
    fn text_detail_carries_a_sanitized_string() {
        let e = BackendError::with_text_detail(
            "scanRefused",
            "the scan was refused",
            "reason",
            "allMailHidden",
        );
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"code":"scanRefused","message":"the scan was refused","details":{"reason":"allMailHidden"}}"#
        );
        let hostile = BackendError::with_text_detail("scanRefused", "x", "reason", "a\u{202E}b");
        assert_eq!(
            hostile.details.unwrap().get("reason"),
            Some(&DetailValue::Text("a\u{FFFD}b".to_owned()))
        );
    }

    #[test]
    fn scan_codes_sit_between_invalid_email_and_backend_unavailable() {
        let pos = |c: &str| ERROR_CODES.iter().position(|x| *x == c).unwrap();
        assert_eq!(pos("scanBusy"), pos("invalidEmail") + 1);
        assert_eq!(pos("scanRefused"), pos("scanBusy") + 1);
        assert_eq!(pos("trashRefused"), pos("scanRefused") + 1);
        assert_eq!(pos("appPasswordFormat"), pos("trashRefused") + 1);
        assert_eq!(pos("appPasswordRejected"), pos("appPasswordFormat") + 1);
        assert_eq!(pos("backendUnavailable"), pos("appPasswordRejected") + 1);
        assert_eq!(ERROR_CODES.last(), Some(&"desktopOnly"));
    }

    #[test]
    fn message_is_sanitized() {
        let e = BackendError::new("internal", "bad\u{202E}\u{0}x");
        assert_eq!(e.message, "bad\u{FFFD}\u{FFFD}x");
    }

    #[test]
    fn panic_payloads_map_to_internal() {
        let a = BackendError::from_panic(Box::new("boom"));
        assert_eq!(
            (a.code.as_str(), a.message.as_str()),
            ("internal", "panic: boom")
        );
        let b = BackendError::from_panic(Box::new(String::from("bang")));
        assert_eq!(b.message, "panic: bang");
        let c = BackendError::from_panic(Box::new(42_u8));
        assert_eq!(c.message, "panic: unknown panic");
    }
}
