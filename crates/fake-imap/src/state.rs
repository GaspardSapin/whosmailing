//! State shared by the listeners and the `FakeGmail` handle.

use std::sync::atomic::{AtomicU32, AtomicU64};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::config::{FakeMailbox, TrashMoveMode};
use crate::faults::Behavior;
use crate::log::{CommandLog, LoggedRequest, MAX_LOG_ENTRIES};
use crate::tokens::TokenBook;
use crate::trash::mailbox::TrashStore;

/// An account of the running fake.
#[derive(Debug)]
pub(crate) struct Account {
    pub email: String,
    pub mailboxes: Vec<FakeMailbox>,
    /// What `UID MOVE` took out of All Mail (spec 07 section 12). Lock order: this before a scan mailbox's overlay.
    pub trash: Mutex<TrashStore>,
    /// The app password `AUTHENTICATE PLAIN` accepts (always set; `FAKE_APP_PASSWORD` by default).
    pub app_password: String,
}

/// Everything the connection handlers share (read-mostly; the mutable parts sit behind mutexes that are never
/// held across an `.await`).
#[derive(Debug)]
pub(crate) struct Shared {
    pub client_id: String,
    pub client_secret: String,
    pub consent_account: Option<String>,
    pub examine_reports_modseq: bool,
    pub expunge_bumps_modseq: bool,
    /// Whether `SELECT` and `UID MOVE` are served.
    pub trash_move: TrashMoveMode,
    /// Whether `AUTHENTICATE PLAIN` is accepted and announced.
    pub app_passwords: bool,
    pub accounts: Vec<Account>,
    pub tokens: Mutex<TokenBook>,
    pub behavior: Mutex<Behavior>,
    pub commands: Mutex<CommandLog>,
    pub requests: Mutex<Vec<LoggedRequest>>,
    /// Number of IMAP connections accepted so far (also the id of the last one).
    pub connections: AtomicU32,
    /// IMAP connections open right now (past the greeting checks).
    pub open_connections: AtomicU32,
    /// The most IMAP connections that were ever open at once.
    pub max_open_connections: AtomicU32,
    /// Plaintext bytes the IMAP side wrote to clients.
    pub bytes_sent: AtomicU64,
}

/// Locks a mutex, ignoring poisoning (a panicking handler must not hide the log from the test that follows).
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    /// The account with this address (ASCII case-insensitive).
    pub(crate) fn account(&self, email: &str) -> Option<&Account> {
        self.accounts
            .iter()
            .find(|a| a.email.eq_ignore_ascii_case(email))
    }

    /// Records an HTTP request (bounded: the oldest entries stay, later ones are dropped).
    pub(crate) fn log_request(&self, entry: LoggedRequest) {
        let mut log = lock(&self.requests);
        if log.len() < MAX_LOG_ENTRIES {
            log.push(entry);
        }
    }
}
