//! `whosmailing-auth`: OAuth for Gmail (spec `docs/specs/03-auth-imap.md` section 5).
//!
//! Installed-app flow, PKCE S256, loopback redirect on `127.0.0.1`, scope `https://mail.google.com/`; the refresh
//! token lives only in the OS keyring, the access token only in zeroized memory.
//!
//! The pieces: [`AccountEmail`] (the typed address), [`OAuthClient`] (client id and secret from the environment
//! or a file), [`LoginFlow`] and [`PendingLogin`] (the installed-app flow with PKCE and a loopback listener),
//! [`TokenProvider`] (access-token cache, refresh, revocation), [`CredentialStore`] with [`KeyringStore`] and
//! [`MemoryStore`], [`open_in_browser`], and the typed [`AuthError`]. Since step 9 also [`AppPassword`] (the
//! strict shape of a Google app password) and the second keyring prefix (`KeyringStore::for_app_passwords`).

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

mod app_password;
mod browser;
mod client;
mod email;
mod error;
mod flow;
mod http;
mod keyring_store;
mod loopback;
mod store;
mod tokens;

#[cfg(feature = "fake-endpoints")]
pub mod testing;

pub use app_password::{APP_PASSWORD_LETTERS, AppPassword, AppPasswordError, MAX_TYPED_BYTES};
pub use browser::{open_app_passwords_page, open_in_browser};
pub use client::{
    CLIENT_FILE_NAME, ClientSource, ENV_CLIENT_ID, ENV_CLIENT_SECRET, ImportError, ImportReport,
    OAuthClient, import_client_file,
};
pub use email::{AccountEmail, EmailError};
pub use error::{AuthError, ConfigProblem, KeyringProblem, RedirectProblem, TokenProblem};
pub use flow::{AccessToken, Grant, LoginFlow, PendingLogin};
pub use keyring_store::{KEYRING_SERVICE, KeyringStore};
pub use store::{CredentialStore, MemoryStore};
pub use tokens::{RevokeOutcome, TokenProvider};
