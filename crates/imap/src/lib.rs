//! `whosmailing-imap`: the read-only IMAP session of step 3 (spec `docs/specs/03-auth-imap.md` section 6).
//!
//! Implicit TLS on 993, `AUTHENTICATE XOAUTH2` (or `AUTHENTICATE PLAIN` for an app password, spec 09), `LIST` with SPECIAL-USE roles, `EXAMINE` and its counters. The
//! session has no write method (invariant I4): four layers enforce it (types, `clippy.toml`, the wire guard,
//! the fake server's command log).
//!
//! Layers of the read-only rule (spec section 6.3): the types (`ReadOnlySession`, `ReadOnlyCommand` have no write
//! variant), `clippy.toml` (`src/raw.rs` is the one file allowed to call a forbidden method), the wire guard
//! (`wire.rs`: `WriteGuard`, `ResponseFramer`, `GuardedStream`) and the command log of the fake server.

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

mod capability;
mod command;
mod connect;
mod error;
mod fetch;
mod mailbox;
mod options;
mod plain;
mod raw;
mod session;
mod status;
#[cfg(test)]
mod testing;
mod trash;
mod wire;
mod xoauth2;

pub use capability::Capabilities;
pub use error::ImapError;
pub use fetch::{
    CHANGES_WINDOW_UIDS, ChangedMessage, Disposition, FetchFlags, FetchSummary, FetchedMessage,
    IdRecord, InlineStr, InternalDate, LeafPart, MAX_SET_BYTES, MAX_SET_UIDS, MAX_STRUCTURE_BYTES,
    MAX_STRUCTURE_DEPTH, MAX_STRUCTURE_PARTS, MAX_UID_RANGE_WIDTH, NO_OWNER, SEARCH_WINDOW_UIDS,
    STRUCTURE_WINDOW_UIDS, SearchSummary, Structure, StructuredMessage, TransferEncoding, UidRange,
    UidSet, UidSetError, UnreadableReason,
};
/// Support for the black-box tests and the benchmark of the FETCH reader: an in-memory transcript run through
/// the same reader as the session. Not part of the API.
#[doc(hidden)]
pub mod fetch_harness {
    pub use crate::fetch::harness::*;
}
/// Support for the black-box tests of the Trash move's response readers: an in-memory transcript of a `SELECT` or
/// `UID MOVE` answer run through the same reader as the session. Not part of the API.
#[doc(hidden)]
pub mod trash_harness {
    pub use crate::trash::harness::*;
}
pub use mailbox::{MailboxInfo, MailboxList, MailboxName, SpecialUse};
pub use options::{AuthMechanism, ConnectOptions, ImapCredentials, Limits, Timeouts, Xoauth2};
pub use session::ReadOnlySession;
pub use status::MailboxStatus;
pub use trash::{
    AuthorizationError, CopyUid, MAX_AUTHORIZED_UIDS, MAX_EXPUNGE_LINES, MOVE_TIMEOUT,
    MoveAuthorization, MoveOutcome, SelectedAll, TrashMoveSession, TrashTargets,
};
