//! Error mapping of the shell (spec `docs/specs/02-ui.md` section 5.1).
//!
//! `StoreError` becomes a [`BackendError`] with the same code names as the CLI. The one rule that
//! matters: **`StoreError::Timeout` is `timeout` with `details.secs`, never `corrupt`** (a slow
//! disk is not a damaged database, SECURITY.md G22). Tauri-agnostic: nothing here touches the
//! webview.

use std::fmt::Display;
use std::io::ErrorKind;

use whosmailing_bridge::BackendError;
use whosmailing_store::StoreError;

/// Maps a store error to the wire error. `StoreError` is `#[non_exhaustive]`: any future variant
/// is `store` until it gets its own code.
pub fn from_store_error(e: &StoreError) -> BackendError {
    let text = e.to_string();
    match e {
        StoreError::Sqlite(_) => BackendError::new("sqlite", &text),
        StoreError::Io(io) if io.kind() == ErrorKind::OutOfMemory => {
            BackendError::new("outOfMemory", &text)
        }
        StoreError::Io(_) => BackendError::new("io", &text),
        StoreError::SchemaTooNew { .. } => BackendError::new("schemaTooNew", &text),
        StoreError::Corrupt(_) => BackendError::new("corrupt", &text),
        StoreError::InvalidInput(_) => BackendError::new("invalidInput", &text),
        StoreError::NotFound(_) => BackendError::new("notFound", &text),
        StoreError::Timeout { secs, .. } => {
            BackendError::with_detail("timeout", &text, "secs", *secs)
        }
        _ => BackendError::new("store", &text),
    }
}

/// A background task that did not return (cancelled or failed to join): `internal`.
pub fn join_failure(e: &dyn Display) -> BackendError {
    BackendError::internal(&format!("background task failed: {e}"))
}

/// Logs an `internal` error to stderr (spec 5.1: `internal` is also logged). The message is
/// already sanitized by [`BackendError::new`].
pub fn log_if_internal(e: &BackendError) {
    if e.code == "internal" {
        eprintln!("whosmailing: internal error: {}", e.message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use whosmailing_bridge::{DetailValue, ERROR_CODES};

    fn code(e: &StoreError) -> String {
        from_store_error(e).code
    }

    #[test]
    fn timeout_is_timeout_with_secs_and_never_corrupt() {
        let e = StoreError::Timeout {
            secs: 17,
            operation: "the model",
        };
        let b = from_store_error(&e);
        assert_eq!(b.code, "timeout");
        assert_ne!(b.code, "corrupt");
        let details = b.details.expect("details");
        assert_eq!(details.get("secs"), Some(&DetailValue::Int(17)));
        assert_eq!(details.len(), 1);
        assert!(
            !b.message.to_lowercase().contains("corrupt"),
            "{}",
            b.message
        );
    }

    #[test]
    fn io_out_of_memory_is_a_resource_error() {
        let oom = StoreError::Io(std::io::Error::new(ErrorKind::OutOfMemory, "no memory"));
        assert_eq!(code(&oom), "outOfMemory");
        let other = StoreError::Io(std::io::Error::new(ErrorKind::PermissionDenied, "denied"));
        assert_eq!(code(&other), "io");
    }

    #[test]
    fn each_variant_has_its_code() {
        assert_eq!(
            code(&StoreError::SchemaTooNew {
                found: 9,
                supported: 1
            }),
            "schemaTooNew"
        );
        assert_eq!(code(&StoreError::Corrupt("x".into())), "corrupt");
        assert_eq!(code(&StoreError::InvalidInput("x".into())), "invalidInput");
        assert_eq!(code(&StoreError::NotFound("x".into())), "notFound");
    }

    #[test]
    fn only_timeout_carries_details() {
        let b = from_store_error(&StoreError::Corrupt("x".into()));
        assert!(b.details.is_none());
    }

    #[test]
    fn every_mapped_code_is_a_known_code() {
        for c in [
            "sqlite",
            "io",
            "outOfMemory",
            "timeout",
            "schemaTooNew",
            "corrupt",
            "invalidInput",
            "notFound",
            "store",
            "internal",
        ] {
            assert!(ERROR_CODES.contains(&c), "{c}");
        }
    }

    #[test]
    fn join_failure_is_internal() {
        let b = join_failure(&"cancelled");
        assert_eq!(b.code, "internal");
        assert!(b.message.contains("cancelled"));
    }
}
