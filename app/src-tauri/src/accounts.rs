//! Tauri-agnostic bodies of the eight `account_*` commands (spec `docs/specs/03-auth-imap.md` sections
//! 1 (I5, I9), 10.1 and 15.10, and `docs/specs/09-app-password.md` sections 8.1 and 11 for the two
//! app-password commands).
//!
//! The commands in `commands.rs` are thin `async` wrappers; everything they do is here, over the
//! [`AccountsEngine`] trait, so the Rust tests drive it with a fake engine (no webview, no network, no
//! keyring) and the running app drives it with the real [`Engine`].
//!
//! # What the webview gets and never gets (invariant I9)
//! It gets account ids and the DTOs of `whosmailing_bridge::account`. It never sees a token, the
//! authorization URL, a client secret or a path: the engine opens the system browser from Rust
//! (`BrowserMode::Require`) and `LoginStatus` has no URL field. The database path is the shell's
//! (`--db`, `WHOSMAILING_DB`, else the default of this version, `channel.rs`), never a request field.
//!
//! # The app password (spec 09 D7, D8, I62, I63, I70, I71)
//! The password reaches the shell as one command argument, [`PasswordArg`], whose `Deserialize` puts the text
//! into a [`Secret`] as it is read (no plain `String` is ever bound to a name) and whose error for a value that is
//! not a string never repeats the value (serde's default would print an integer or a byte string). The body turns
//! it into an `AppPassword` through `AppPassword::from_secret` (256 bytes at most, 16 letters `a` to `z`), so the
//! shell has no `expose` site of its own, and the engine only ever receives an `AppPassword` (I62). The password
//! is never formatted, logged, stored in the shell state or put in an error: a refusal is the static
//! `appPasswordFormat`.
//!
//! `account_open_app_password_page` opens Google's page from Rust (the URL is a constant of `net`, the page never
//! sees it) and is refused with `busy` when called again within [`OPEN_PAGE_MIN_INTERVAL`].
//!
//! # The one production site (invariant I5)
//! [`production_state`] is the only place of the shell that calls `EngineConfig::production`, which
//! points the engine at Google's endpoints and the OS keyring. There is no `fake-endpoints` feature on
//! the shell, so the running app cannot be pointed anywhere else, even in a debug build.
//!
//! # Threads
//! Commands run on Tauri's async runtime, never on the main thread. The engine runs its keyring and
//! SQLite calls on `spawn_blocking` itself; the two `std` mutexes of [`AccountsState`] are held for a
//! few instructions and never across an `await`.

use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::de::{self, Deserialize, Deserializer, Visitor};
use whosmailing_auth::{AppPassword, KeyringStore};
use whosmailing_bridge::{
    BackendError, ConnectedAccount, FolderList, LoginPhase, LoginRequest, LoginStatus, LogoutResult,
};
use whosmailing_engine::{
    AccountRef, BrowserMode, Engine, EngineConfig, EngineError, LoginHandle, LoginOptions,
};
use whosmailing_net::Secret;

use crate::channel::Places;
use crate::error::from_store_error;

/// Longest address text accepted from the webview (bytes). The engine's parser enforces the real
/// limit (254 bytes after trimming); this only stops a huge string from being copied around.
pub const MAX_EMAIL_INPUT_BYTES: usize = 1024;

/// How soon `account_open_app_password_page` may be called again before it answers `busy` (spec 09 section 11).
pub const OPEN_PAGE_MIN_INTERVAL: Duration = Duration::from_secs(2);

/// The text of the error when the page sends something that is not a string as the password. Static: serde's own
/// message would repeat a number or bytes the page sent, and the password must never be echoed (I63).
const PASSWORD_NOT_A_STRING: &str = "the password is not a string";

/// How long `account_login_cancel` waits for the login to reach a terminal phase before it answers
/// with the latest snapshot (the UI keeps polling, so a slow engine only costs one more poll).
pub const CANCEL_SETTLE: Duration = Duration::from_secs(2);

/// Pause between two snapshots while waiting for a cancel to settle.
const CANCEL_POLL: Duration = Duration::from_millis(25);

/// The control surface of a running login: a cheap snapshot and a cancel.
pub trait LoginControl: Send + Sync + 'static {
    /// A snapshot of the state machine. Never blocks, never holds the authorization URL.
    fn status(&self) -> LoginStatus;
    /// Asks the login to stop. Idempotent.
    fn cancel(&self);
}

impl LoginControl for LoginHandle {
    fn status(&self) -> LoginStatus {
        LoginHandle::status(self)
    }

    fn cancel(&self) {
        LoginHandle::cancel(self);
    }
}

/// The part of the engine the shell uses. [`Engine`] implements it; the tests implement it with a
/// fake. Every future is `Send` because Tauri spawns the command on a multi-threaded runtime.
pub trait AccountsEngine: Send + Sync + 'static {
    /// The handle of a running login.
    type Login: LoginControl;

    /// The accounts of the store with the state of their credentials. Local only, no network.
    fn accounts(&self) -> impl Future<Output = Result<Vec<ConnectedAccount>, EngineError>> + Send;

    /// Starts a login for the typed address; returns once the browser step is reached.
    fn start_login(
        &self,
        email: &str,
        opts: LoginOptions,
    ) -> impl Future<Output = Result<Self::Login, EngineError>> + Send;

    /// Starts a login with an app password (spec 09 section 8.1); the engine takes the validated type, never a
    /// string (I62). Returns once the mailbox check is under way.
    fn start_app_password_login(
        &self,
        email: &str,
        password: AppPassword,
        opts: LoginOptions,
    ) -> impl Future<Output = Result<Self::Login, EngineError>> + Send;

    /// Opens Google's app-passwords page in the browser; nothing else.
    fn open_app_password_page(&self) -> impl Future<Output = Result<(), EngineError>> + Send;

    /// Connects to IMAP, lists the mailboxes and logs out.
    fn folders(
        &self,
        account: AccountRef,
    ) -> impl Future<Output = Result<FolderList, EngineError>> + Send;

    /// Revokes the grant and deletes the credentials of the account.
    fn logout(
        &self,
        account: AccountRef,
    ) -> impl Future<Output = Result<LogoutResult, EngineError>> + Send;
}

impl AccountsEngine for Engine {
    type Login = LoginHandle;

    async fn accounts(&self) -> Result<Vec<ConnectedAccount>, EngineError> {
        Engine::accounts(self).await
    }

    async fn start_login(
        &self,
        email: &str,
        opts: LoginOptions,
    ) -> Result<LoginHandle, EngineError> {
        Engine::start_login(self, email, opts).await
    }

    async fn start_app_password_login(
        &self,
        email: &str,
        password: AppPassword,
        opts: LoginOptions,
    ) -> Result<LoginHandle, EngineError> {
        Engine::start_app_password_login(self, email, password, opts).await
    }

    async fn open_app_password_page(&self) -> Result<(), EngineError> {
        Engine::open_app_password_page(self).await
    }

    async fn folders(&self, account: AccountRef) -> Result<FolderList, EngineError> {
        Engine::folders(self, account).await
    }

    async fn logout(&self, account: AccountRef) -> Result<LogoutResult, EngineError> {
        Engine::logout(self, account).await
    }
}

/// Builds an engine on first use (it does no I/O, but the database path may be unavailable).
type EngineFactory<E> = Box<dyn Fn() -> Result<E, BackendError> + Send + Sync>;

/// The account side of the shell state: the lazily built engine and the latest login.
pub struct AccountsState<E: AccountsEngine> {
    factory: EngineFactory<E>,
    engine: Mutex<Option<Arc<E>>>,
    login: Mutex<Option<E::Login>>,
    /// The starts in flight and the cancel asked for while they run (see [`StartGuard`]).
    pending: Mutex<Pending>,
    /// When the last `account_open_app_password_page` was accepted (the 2 s rule).
    last_page_open: Mutex<Option<Instant>>,
}

/// Bookkeeping that lets a cancel reach a login whose handle the shell does not hold yet.
#[derive(Default)]
struct Pending {
    /// `login_start` calls between their entry and the moment their handle is in the slot.
    in_flight: u32,
    /// A cancel arrived while `in_flight > 0`: the start that finishes applies it to its own login.
    cancel_requested: bool,
}

/// One `login_start` in flight. Dropping it without [`StartGuard::finish`] (an error, or the task
/// being dropped) only decrements the counter.
struct StartGuard<'a> {
    pending: Option<&'a Mutex<Pending>>,
}

impl<'a> StartGuard<'a> {
    fn begin(pending: &'a Mutex<Pending>) -> Self {
        lock(pending).in_flight += 1;
        Self {
            pending: Some(pending),
        }
    }

    /// Leaves the in-flight set and tells whether a cancel arrived meanwhile. Called after the handle is in
    /// the slot: a cancel that comes later finds the handle there and cancels it itself.
    fn finish(mut self) -> bool {
        self.pending.take().is_some_and(leave)
    }
}

impl Drop for StartGuard<'_> {
    fn drop(&mut self) {
        if let Some(pending) = self.pending.take() {
            leave(pending);
        }
    }
}

/// Decrements the counter; returns the pending cancel and clears it with the last start.
fn leave(pending: &Mutex<Pending>) -> bool {
    let mut p = lock(pending);
    p.in_flight = p.in_flight.saturating_sub(1);
    let cancel = p.cancel_requested;
    if p.in_flight == 0 {
        p.cancel_requested = false;
    }
    cancel
}

impl<E: AccountsEngine> AccountsState<E> {
    /// A state whose engine is built by `factory` on the first command that needs it.
    pub fn new(factory: impl Fn() -> Result<E, BackendError> + Send + Sync + 'static) -> Self {
        Self {
            factory: Box::new(factory),
            engine: Mutex::new(None),
            login: Mutex::new(None),
            pending: Mutex::new(Pending::default()),
            last_page_open: Mutex::new(None),
        }
    }

    /// The engine, built on first use and then shared.
    ///
    /// # Errors
    /// The factory's error (`io` when there is no database location), returned again on the next call.
    pub fn engine(&self) -> Result<Arc<E>, BackendError> {
        let mut slot = lock(&self.engine);
        if let Some(engine) = slot.as_ref() {
            return Ok(Arc::clone(engine));
        }
        let engine = Arc::new((self.factory)()?);
        *slot = Some(Arc::clone(&engine));
        Ok(engine)
    }

    fn login_slot(&self) -> MutexGuard<'_, Option<E::Login>> {
        lock(&self.login)
    }

    /// Records a cancel for the starts in flight; tells whether there are any.
    fn request_cancel_of_starts(&self) -> bool {
        let mut p = lock(&self.pending);
        if p.in_flight > 0 {
            p.cancel_requested = true;
        }
        p.in_flight > 0
    }

    fn start_in_flight(&self) -> bool {
        lock(&self.pending).in_flight > 0
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The account state of the running app. `db` is the database of the command line or environment; without one, and for
/// the client file and the keyring service, the names are those of `places` (spec 10 section 2.3). Nothing is opened or
/// created before the first `account_*` command.
///
/// The engine it builds fails with `io` when there is no database path at all.
pub fn production_state(db: Option<PathBuf>, places: Places) -> AccountsState<Engine> {
    AccountsState::new(move || {
        let path = db
            .clone()
            .or_else(|| places.default_db.clone())
            .ok_or_else(|| BackendError::new("io", "no data directory for the account database"))?;
        Ok(Engine::new(engine_config(path, &places)))
    })
}

/// The one `EngineConfig::production` of the shell (I5), with the keyring service and client file of this version.
fn engine_config(db_path: PathBuf, places: &Places) -> EngineConfig {
    let mut config = EngineConfig::production(db_path);
    config.credentials = Arc::new(KeyringStore::with_service(places.keyring_service));
    config.app_passwords = Arc::new(KeyringStore::for_app_passwords_with_service(
        places.keyring_service,
    ));
    config.client_file = places.client_file.clone();
    config
}

/// The wire form of an engine error. A store error goes through the step-2 table of `error.rs`
/// (`Timeout` is `timeout`, never `corrupt`); every other variant maps itself.
pub fn to_wire(e: &EngineError) -> BackendError {
    match e {
        EngineError::Store(s) => from_store_error(s),
        other => other.to_backend_error(),
    }
}

/// The options of every shell login: the browser is opened from Rust and its failure is an error.
fn shell_login_options() -> LoginOptions {
    LoginOptions {
        browser: BrowserMode::Require,
        ..LoginOptions::default()
    }
}

/// The snapshot reported while no login has ever started (the timeout is the default one).
pub fn idle_status() -> LoginStatus {
    LoginStatus {
        phase: LoginPhase::Idle,
        elapsed_secs: 0,
        timeout_secs: u32::try_from(LoginOptions::default().timeout.as_secs()).unwrap_or(u32::MAX),
        account: None,
        folders: None,
        error: None,
        replaced: None,
    }
}

/// Whether the login can no longer change by itself.
pub fn is_terminal(phase: LoginPhase) -> bool {
    matches!(
        phase,
        LoginPhase::Idle | LoginPhase::Done | LoginPhase::Failed | LoginPhase::Cancelled
    )
}

/// `account_list`: the accounts of the store with their credential state. Local only.
///
/// # Errors
/// The store codes of spec 5.1, or `io` when there is no database location.
pub async fn list<E: AccountsEngine>(
    state: &AccountsState<E>,
) -> Result<Vec<ConnectedAccount>, BackendError> {
    let engine = state.engine()?;
    engine.accounts().await.map_err(|e| to_wire(&e))
}

/// `account_login_start`: validates the address, binds the loopback listener, opens the system browser
/// from Rust and returns the snapshot at the browser step. The handle is kept for
/// [`login_status`] and [`login_cancel`]. A [`login_cancel`] that arrives while this call is still
/// running (before the handle exists) is applied to the login as soon as it is created.
///
/// # Errors
/// `invalidEmail` (also for an input over [`MAX_EMAIL_INPUT_BYTES`]), `authBusy` while a login runs,
/// `authNotConfigured`, `browserUnavailable`, `keyringUnavailable`, the store codes.
pub async fn login_start<E: AccountsEngine>(
    state: &AccountsState<E>,
    request: LoginRequest,
) -> Result<LoginStatus, BackendError> {
    if request.email.len() > MAX_EMAIL_INPUT_BYTES {
        return Err(EngineError::InvalidEmail.to_backend_error());
    }
    // Registered before anything can fail or wait, so no cancel slips between the command and the handle.
    let guard = StartGuard::begin(&state.pending);
    let engine = state.engine()?;
    let handle = engine
        .start_login(&request.email, shell_login_options())
        .await
        .map_err(|e| to_wire(&e))?;
    Ok(install_login(state, guard, handle))
}

/// Puts the new login in the slot, applies a cancel that arrived while it started, and returns its snapshot.
fn install_login<E: AccountsEngine>(
    state: &AccountsState<E>,
    guard: StartGuard<'_>,
    handle: E::Login,
) -> LoginStatus {
    *state.login_slot() = Some(handle);
    // Only now: a cancel from here on finds the handle in the slot, an earlier one left its mark.
    if guard.finish()
        && let Some(handle) = state.login_slot().as_ref()
    {
        handle.cancel();
    }
    login_status(state)
}

/// The password argument of `account_login_app_password`: a [`Secret`] filled while the argument is read.
///
/// It accepts a string and nothing else. For any other JSON type the error is the static
/// [`PASSWORD_NOT_A_STRING`], never serde's default text, which repeats the value (`invalid type: integer
/// \`5\``). `Debug` is the redacted one of `Secret`; there is no `Display`, `Serialize` or `Clone`.
pub struct PasswordArg(Secret);

impl fmt::Debug for PasswordArg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PasswordArg(<redacted>)")
    }
}

impl PasswordArg {
    /// Wraps text that is already in a `Secret` (tests and the engine seam).
    pub fn from_secret(secret: Secret) -> Self {
        Self(secret)
    }
}

/// The visitor of [`PasswordArg`]: strings are moved into a `Secret`, every other type is a static error.
struct PasswordVisitor;

impl PasswordVisitor {
    fn refuse<E: de::Error>() -> E {
        E::custom(PASSWORD_NOT_A_STRING)
    }
}

impl<'de> Visitor<'de> for PasswordVisitor {
    type Value = PasswordArg;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a string")
    }

    fn visit_string<E: de::Error>(self, v: String) -> Result<PasswordArg, E> {
        Ok(PasswordArg(Secret::new(v)))
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<PasswordArg, E> {
        Ok(PasswordArg(Secret::new(v)))
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<PasswordArg, E> {
        Err(Self::refuse())
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> Result<PasswordArg, E> {
        Err(Self::refuse())
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> Result<PasswordArg, E> {
        Err(Self::refuse())
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> Result<PasswordArg, E> {
        Err(Self::refuse())
    }

    fn visit_bytes<E: de::Error>(self, _: &[u8]) -> Result<PasswordArg, E> {
        Err(Self::refuse())
    }

    fn visit_byte_buf<E: de::Error>(self, _: Vec<u8>) -> Result<PasswordArg, E> {
        Err(Self::refuse())
    }

    fn visit_unit<E: de::Error>(self) -> Result<PasswordArg, E> {
        Err(Self::refuse())
    }

    fn visit_none<E: de::Error>(self) -> Result<PasswordArg, E> {
        Err(Self::refuse())
    }

    fn visit_seq<A: de::SeqAccess<'de>>(self, _: A) -> Result<PasswordArg, A::Error> {
        Err(Self::refuse())
    }

    fn visit_map<A: de::MapAccess<'de>>(self, _: A) -> Result<PasswordArg, A::Error> {
        Err(Self::refuse())
    }
}

impl<'de> Deserialize<'de> for PasswordArg {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // `deserialize_any`, not `deserialize_string`: serde_json's string entry points report a wrong type
        // themselves (`invalid type: integer `5``) without calling the visitor, which would echo the value.
        deserializer.deserialize_any(PasswordVisitor)
    }
}

/// `account_login_app_password`: validates the address and the password, starts the app-password login and
/// returns the snapshot (`checkingMailbox`). The login uses the same slot, `authBusy` rule, status and cancel as
/// [`login_start`]; there is no browser step.
///
/// The password is a [`Secret`] from the moment it is read. It is turned into an `AppPassword` first (256 bytes at
/// most, exactly 16 letters), so a wrong shape is refused before the engine, the keyring or the database is
/// touched, and nothing about the text is in the error.
///
/// # Errors
/// `invalidEmail` (also over [`MAX_EMAIL_INPUT_BYTES`]), `appPasswordFormat`, `authBusy`, `appPasswordRejected`,
/// `imapAuthFailed`, `networkUnavailable`, `tlsFailed`, `keyringUnavailable`, the store codes.
pub async fn login_app_password<E: AccountsEngine>(
    state: &AccountsState<E>,
    email: String,
    password: PasswordArg,
) -> Result<LoginStatus, BackendError> {
    let PasswordArg(secret) = password;
    if email.len() > MAX_EMAIL_INPUT_BYTES {
        return Err(EngineError::InvalidEmail.to_backend_error());
    }
    let password =
        AppPassword::from_secret(&secret).map_err(|e| EngineError::from(e).to_backend_error())?;
    drop(secret);
    let guard = StartGuard::begin(&state.pending);
    let engine = state.engine()?;
    let handle = engine
        .start_app_password_login(&email, password, shell_login_options())
        .await
        .map_err(|e| to_wire(&e))?;
    Ok(install_login(state, guard, handle))
}

/// `account_open_app_password_page`: opens Google's app-passwords page in the browser, from Rust.
///
/// # Errors
/// `busy` when called again within [`OPEN_PAGE_MIN_INTERVAL`] of the last accepted call, `browserUnavailable`
/// when no browser could be started.
pub async fn open_app_password_page<E: AccountsEngine>(
    state: &AccountsState<E>,
) -> Result<(), BackendError> {
    open_app_password_page_at(state, Instant::now()).await
}

/// [`open_app_password_page`] with the clock given, so a test can step over the 2 s rule.
pub async fn open_app_password_page_at<E: AccountsEngine>(
    state: &AccountsState<E>,
    now: Instant,
) -> Result<(), BackendError> {
    {
        let mut last = lock(&state.last_page_open);
        if last.is_some_and(|at| now.saturating_duration_since(at) < OPEN_PAGE_MIN_INTERVAL) {
            return Err(BackendError::new(
                "busy",
                "the app-passwords page was just opened",
            ));
        }
        *last = Some(now);
    }
    let engine = state.engine()?;
    engine
        .open_app_password_page()
        .await
        .map_err(|e| to_wire(&e))
}

/// `account_login_status`: a snapshot of the one login (`idle` when none ever started). Terminal
/// snapshots stay readable until the next [`login_start`].
pub fn login_status<E: AccountsEngine>(state: &AccountsState<E>) -> LoginStatus {
    state
        .login_slot()
        .as_ref()
        .map_or_else(idle_status, LoginControl::status)
}

/// `account_login_cancel`: cancels the running login and answers with its new state, waiting up to
/// [`CANCEL_SETTLE`] (in total) for a terminal phase. With no login (or a finished one) it only reports
/// the state.
///
/// A cancel that arrives while `account_login_start` is still running, before the shell holds the
/// handle, is remembered: the start applies it to the login it creates, and this call waits (inside the
/// same bound) for that start to finish so that its answer is the settled state.
pub async fn login_cancel<E: AccountsEngine>(state: &AccountsState<E>) -> LoginStatus {
    let started = Instant::now();
    state.request_cancel_of_starts();
    if let Some(handle) = state.login_slot().as_ref() {
        handle.cancel();
    }
    while state.start_in_flight() && started.elapsed() < CANCEL_SETTLE {
        tokio::time::sleep(CANCEL_POLL).await;
    }
    let mut status = login_status(state);
    while !is_terminal(status.phase) && started.elapsed() < CANCEL_SETTLE {
        tokio::time::sleep(CANCEL_POLL).await;
        status = login_status(state);
    }
    status
}

/// `account_folders`: connects to IMAP, lists the mailboxes, logs out.
///
/// # Errors
/// `accountNotFound`, `authRevoked`, `imapAuthFailed`, `networkUnavailable`, `tlsFailed`,
/// `imapProtocol`, `keyringUnavailable`, the store codes.
pub async fn folders<E: AccountsEngine>(
    state: &AccountsState<E>,
    account_id: u32,
) -> Result<FolderList, BackendError> {
    let engine = state.engine()?;
    engine
        .folders(AccountRef::Id(account_id))
        .await
        .map_err(|e| to_wire(&e))
}

/// `account_logout`: revokes the grant at Google and deletes the credentials of this computer. Local
/// deletion happens whatever the revocation outcome (`revoked: false` says Google was not reached).
///
/// # Errors
/// `accountNotFound`, `keyringUnavailable`, the store codes.
pub async fn logout<E: AccountsEngine>(
    state: &AccountsState<E>,
    account_id: u32,
) -> Result<LogoutResult, BackendError> {
    let engine = state.engine()?;
    engine
        .logout(AccountRef::Id(account_id))
        .await
        .map_err(|e| to_wire(&e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_is_terminal_and_waiting_is_not() {
        assert!(is_terminal(LoginPhase::Idle));
        assert!(is_terminal(LoginPhase::Done));
        assert!(is_terminal(LoginPhase::Failed));
        assert!(is_terminal(LoginPhase::Cancelled));
        for p in [
            LoginPhase::Starting,
            LoginPhase::WaitingForBrowser,
            LoginPhase::ExchangingCode,
            LoginPhase::CheckingMailbox,
        ] {
            assert!(!is_terminal(p), "{p:?}");
        }
    }

    #[test]
    fn a_cancel_mark_does_not_outlive_the_starts_in_flight() {
        let pending = Mutex::new(Pending::default());
        // A start that fails (or is dropped) clears the mark with the last start.
        let failed = StartGuard::begin(&pending);
        lock(&pending).cancel_requested = true;
        drop(failed);
        assert_eq!(lock(&pending).in_flight, 0);
        assert!(!lock(&pending).cancel_requested);
        // The next start is not cancelled by it.
        assert!(!StartGuard::begin(&pending).finish());
        // Two starts: the mark is kept until the last one leaves, and the first one applies it.
        let first = StartGuard::begin(&pending);
        let second = StartGuard::begin(&pending);
        lock(&pending).cancel_requested = true;
        assert!(first.finish());
        assert!(second.finish());
        assert!(!lock(&pending).cancel_requested);
    }

    #[test]
    fn shell_logins_require_the_browser() {
        let opts = shell_login_options();
        assert_eq!(opts.browser, BrowserMode::Require);
        assert_eq!(opts.timeout, LoginOptions::default().timeout);
    }

    #[test]
    fn a_store_timeout_is_timeout_never_corrupt() {
        let e = EngineError::Store(whosmailing_store::StoreError::Timeout {
            secs: 12,
            operation: "the accounts",
        });
        let wire = to_wire(&e);
        assert_eq!(wire.code, "timeout");
        assert!(wire.details.is_some());
    }

    #[test]
    fn engine_errors_keep_their_own_code() {
        assert_eq!(
            to_wire(&EngineError::InvalidEmail).code,
            "invalidEmail".to_owned()
        );
        assert_eq!(
            to_wire(&EngineError::AccountNotFound).code,
            "accountNotFound".to_owned()
        );
    }
}
