//! `whosmailing-fake-imap`: a fake Gmail for offline tests (spec `docs/specs/03-auth-imap.md` section 11).
//!
//! A TLS IMAP server speaking the Gmail dialect (XOAUTH2, SPECIAL-USE, localized folder names, `EXAMINE`),
//! fake OAuth endpoints (authorize with PKCE checks, token, revoke), a command log that proves a client stayed
//! read-only, and fault injection. It has no dependency on any other WhosMailing crate, binds `127.0.0.1` only,
//! and generates a fresh test CA at every start: no key is ever committed or exported.
//!
//! ```no_run
//! # async fn demo() -> std::io::Result<()> {
//! use whosmailing_fake_imap::{FakeAccount, FakeConfig, FakeGmail, Locale, Profile};
//!
//! let config = FakeConfig::default()
//!     .locale(Locale::Fr)
//!     .account(FakeAccount::with_profile("a@gmail.com", Locale::Fr, Profile::Standard));
//! let fake = FakeGmail::start(config).await?;
//! let info = fake.connection_info(); // imap host:port, OAuth base URL, CA certificate, client id and secret
//! let token = fake.issue_access_token("a@gmail.com"); // for IMAP tests that skip OAuth
//! // ... run the client under test against `info` ...
//! fake.assert_read_only();
//! fake.assert_no_password_login();
//! fake.shutdown().await;
//! # let _ = (info, token);
//! # Ok(())
//! # }
//! ```

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

mod config;
mod faults;
mod http;
mod imap;
mod layout;
mod log;
mod mailstore;
mod mutate;
mod oauth;
mod server;
mod state;
mod structure;
mod tls;
mod tokens;
mod trash;

use trash::oracle;

pub use config::{
    ChangesPoison, Consent, DEFAULT_ACCOUNT, FAKE_APP_PASSWORD, FakeAccount, FakeConfig,
    FakeMailbox, Fault, GreetingFault, IdsPoison, Locale, PoisonKind, Profile, SearchPoison,
    StructurePoison, TokenFault, TrashMoveMode,
};
pub use layout::{
    FAST_POOL_SIZE, GenMode, MAX_UID_NEXT, MessageLayout, MessageMix, ScanMailbox, UidRange, UidSet,
};
pub use log::{
    AuthOutcome, AuthRecord, CommandClass, FetchKind, FetchRecord, FetchStatus, LogMark,
    LoggedCommand, LoggedRequest, MoveAnswer, MoveRecord, SearchRecord, SelectRecord, TrashAllowed,
};
pub use mailstore::{
    GeneratedMessage, HostileKind, generate_message, generate_with, gmail_mailboxes,
};
pub use mutate::{
    FakeError, MailboxChanges, MailboxCounters, Mutation, MutationPlan, MutationReport,
};
pub use oauth::{AUTH_PATH, MAIL_SCOPE, REVOKE_PATH, TOKEN_PATH};
pub use server::{CommandBytes, ConnectionInfo, FakeGmail};
pub use structure::{ExpectedKind, ExpectedPart, StructureMix, StructureRecipe};
pub use trash::mailbox::TrashedMessage;
pub use trash::oracle::{ConservationReport, Snapshot};
