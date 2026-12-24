//! The login state machine (spec 03 section 7), with its rollback.
//!
//! ```text
//! idle -> starting -> waitingForBrowser -> exchangingCode -> checkingMailbox -> done
//!                 \________________\_______________\_______________\--> failed | cancelled
//! ```
//!
//! `start_login` runs the `starting` step itself (address, OAuth client, loopback listener, browser), so a
//! failure there is the call's error; the rest runs in a task the [`LoginHandle`] observes. `exchangingCode`
//! happens inside `PendingLogin::complete` and is not observable from outside it, so the phase goes from
//! `waitingForBrowser` straight to `checkingMailbox` (the shell polls every 500 ms and could not show it).
//!
//! Once Google has issued a grant, **every later failure revokes it** (best effort), so no orphan grant is left:
//! a mailbox check that fails (including a typed address that is not the account the user picked), a keyring
//! write that fails, a store write that fails (which also deletes the keyring entry just written).

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use url::Url;
use whosmailing_auth::{
    AccessToken, AccountEmail, AuthError, LoginFlow, PendingLogin, TokenProvider,
};
use whosmailing_bridge::{
    AccountMethod, BackendError, ConnectedAccount, CredentialState, FolderList, LoginPhase,
    LoginStatus, ReplacedAccess,
};
use whosmailing_net::Secret;

use crate::accounts::MethodMark;
use crate::error::EngineError;
use crate::view::{connected_account, folder_list};
use crate::{Shared, blocking_auth};

/// Default login timeout.
const DEFAULT_LOGIN_TIMEOUT: Duration = Duration::from_secs(300);
/// Smallest accepted login timeout.
const MIN_LOGIN_TIMEOUT: Duration = Duration::from_secs(30);
/// Largest accepted login timeout.
const MAX_LOGIN_TIMEOUT: Duration = Duration::from_secs(900);

/// What to do about the browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserMode {
    /// Do not open it (CLI `--no-browser`; the URL is printed instead).
    Skip,
    /// Try to open it and continue when that fails.
    Try,
    /// Open it; failure is `browserUnavailable` (the shell).
    Require,
}

/// Options of `Engine::start_login`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoginOptions {
    /// The browser policy.
    pub browser: BrowserMode,
    /// How long to wait for the redirect (30 to 900 s, 300 s by default; a value outside is clamped).
    pub timeout: Duration,
}

impl LoginOptions {
    /// Smallest accepted `timeout` (30 s).
    pub const MIN_TIMEOUT: Duration = MIN_LOGIN_TIMEOUT;
    /// Largest accepted `timeout` (900 s).
    pub const MAX_TIMEOUT: Duration = MAX_LOGIN_TIMEOUT;
}

impl Default for LoginOptions {
    fn default() -> LoginOptions {
        LoginOptions {
            browser: BrowserMode::Try,
            timeout: DEFAULT_LOGIN_TIMEOUT,
        }
    }
}

/// What the login task writes and the handle reads.
struct LoginState {
    phase: LoginPhase,
    ended: Option<Instant>,
    account: Option<ConnectedAccount>,
    folders: Option<FolderList>,
    error: Option<BackendError>,
    replaced: Option<ReplacedAccess>,
    failure: Option<EngineError>,
    url: Option<Url>,
}

/// One login: its state, its cancellation and its clock. Shared by the handle, the task and the engine (which
/// keeps the last one to refuse a second login while it runs).
pub(crate) struct LoginShared {
    state: Mutex<LoginState>,
    cancel: CancellationToken,
    started: Instant,
    timeout_secs: u32,
}

impl fmt::Debug for LoginShared {
    /// Prints the phase only: the state holds the authorization URL, which carries the OAuth `state`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginShared")
            .field("phase", &self.lock().phase)
            .finish_non_exhaustive()
    }
}

impl LoginShared {
    pub(crate) fn new(timeout: Duration) -> LoginShared {
        LoginShared {
            state: Mutex::new(LoginState {
                phase: LoginPhase::Starting,
                ended: None,
                account: None,
                folders: None,
                error: None,
                replaced: None,
                failure: None,
                url: None,
            }),
            cancel: CancellationToken::new(),
            started: Instant::now(),
            timeout_secs: u32::try_from(timeout.as_secs()).unwrap_or(u32::MAX),
        }
    }

    fn lock(&self) -> MutexGuard<'_, LoginState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the login reached `done`, `failed` or `cancelled`.
    pub(crate) fn is_terminal(&self) -> bool {
        is_terminal(self.lock().phase)
    }

    /// Asks the login to stop.
    pub(crate) fn cancel(&self) {
        self.cancel.cancel();
    }

    /// The token that ends the login when its user cancels it.
    pub(crate) fn cancel_token(&self) -> &CancellationToken {
        &self.cancel
    }

    pub(crate) fn set_phase(&self, phase: LoginPhase) {
        let mut state = self.lock();
        if !is_terminal(state.phase) {
            state.phase = phase;
        }
    }

    fn set_waiting(&self, url: Url) {
        let mut state = self.lock();
        state.url = Some(url);
        state.phase = LoginPhase::WaitingForBrowser;
    }

    pub(crate) fn finish_ok(&self, done: Done) {
        let (account, folders, replaced) = done;
        let mut state = self.lock();
        state.replaced = replaced;
        state.phase = LoginPhase::Done;
        state.ended = Some(Instant::now());
        state.account = Some(account);
        state.folders = Some(folders);
        state.url = None;
    }

    /// Ends the login with `error` and keeps the error for `LoginHandle::wait`.
    pub(crate) fn finish_err(&self, error: EngineError) {
        self.end_with(&error);
        self.lock().failure = Some(error);
    }

    /// Ends the login with `error`, as its terminal phase and its wire form (the error itself is the caller's).
    pub(crate) fn end_with(&self, error: &EngineError) {
        let mut state = self.lock();
        state.phase = if matches!(error, EngineError::Auth(AuthError::Cancelled)) {
            LoginPhase::Cancelled
        } else {
            LoginPhase::Failed
        };
        state.ended = Some(Instant::now());
        state.error = Some(error.to_backend_error());
        state.url = None;
    }

    /// A snapshot of the state machine.
    pub(crate) fn status(&self) -> LoginStatus {
        let state = self.lock();
        let end = state.ended.unwrap_or_else(Instant::now);
        let elapsed = end.saturating_duration_since(self.started).as_secs();
        LoginStatus {
            phase: state.phase,
            elapsed_secs: u32::try_from(elapsed).unwrap_or(u32::MAX),
            timeout_secs: self.timeout_secs,
            account: state.account.clone(),
            folders: state.folders.clone(),
            error: state.error.clone(),
            replaced: state.replaced,
        }
    }
}

fn is_terminal(phase: LoginPhase) -> bool {
    matches!(
        phase,
        LoginPhase::Done | LoginPhase::Failed | LoginPhase::Cancelled
    )
}

/// Ends the login as failed if the task that owns it unwinds (a panic) before it reached a terminal state, so
/// that the engine never stays `authBusy` forever.
pub(crate) struct TerminalGuard(pub(crate) Arc<LoginShared>);

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        if !self.0.is_terminal() {
            self.0
                .finish_err(EngineError::Internal("the login task stopped unexpectedly"));
        }
    }
}

/// The running login.
#[derive(Debug)]
pub struct LoginHandle {
    shared: Arc<LoginShared>,
    task: Option<JoinHandle<()>>,
}

impl LoginHandle {
    /// A handle on a login that runs in `task`.
    pub(crate) fn new(shared: Arc<LoginShared>, task: JoinHandle<()>) -> LoginHandle {
        LoginHandle {
            shared,
            task: Some(task),
        }
    }

    /// A snapshot of the state machine. Cheap, never blocks, never holds the authorization URL.
    pub fn status(&self) -> LoginStatus {
        self.shared.status()
    }

    /// The authorization URL, from phase `waitingForBrowser` until the login ends. For the CLI only, never for
    /// the webview.
    pub fn auth_url(&self) -> Option<Url> {
        self.shared.lock().url.clone()
    }

    /// Cancels the login. Idempotent. A login that already saved the account is not undone.
    pub fn cancel(&self) {
        self.shared.cancel();
    }

    /// Waits for the end of the login.
    ///
    /// Output: the final `done` status (with the account and the folders). Errors: the `EngineError` that ended
    /// it (`Auth(Cancelled)` after a cancellation, `Auth(Denied | TimedOut | ..)`, `Imap(AuthRejected)` for an
    /// address that is not the chosen Google account, `Store(..)`...).
    pub async fn wait(mut self) -> Result<LoginStatus, EngineError> {
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
        let mut state = self.shared.lock();
        if let Some(failure) = state.failure.take() {
            return Err(failure);
        }
        drop(state);
        let status = self.shared.status();
        if status.phase == LoginPhase::Done {
            Ok(status)
        } else {
            // The error was already handed out by an earlier `wait` or never set: report the terminal state.
            Err(EngineError::Internal("the login did not complete"))
        }
    }
}

/// Starts a login (see [`crate::Engine::start_login`]).
pub(crate) async fn start(
    shared: &Arc<Shared>,
    email: &str,
    opts: LoginOptions,
) -> Result<LoginHandle, EngineError> {
    let email = AccountEmail::parse(email).map_err(|_| EngineError::InvalidEmail)?;
    let timeout = opts.timeout.clamp(MIN_LOGIN_TIMEOUT, MAX_LOGIN_TIMEOUT);
    let login = Arc::new(LoginShared::new(timeout));
    claim_slot(shared, &login)?;

    // The `starting` step: a failure here is the call's error, and the login ends failed so the slot is free.
    let started = async {
        let pending = begin(shared, &email, opts.browser, &login).await?;
        let provider = shared.provider().await?;
        Ok::<_, EngineError>((pending, provider))
    }
    .await;
    let (pending, provider) = match started {
        Ok(started) => started,
        Err(error) => {
            login.end_with(&error);
            return Err(error);
        }
    };

    let task = tokio::spawn({
        let shared = Arc::clone(shared);
        let login = Arc::clone(&login);
        async move {
            let _guard = TerminalGuard(Arc::clone(&login));
            match run(&shared, &login, pending, &provider, &email, timeout).await {
                Ok(done) => login.finish_ok(done),
                Err(error) => login.finish_err(error),
            }
        }
    });
    Ok(LoginHandle {
        shared: login,
        task: Some(task),
    })
}

/// What a finished login hands to its state: the account, the folders, what became of a replaced access.
pub(crate) type Done = (ConnectedAccount, FolderList, Option<ReplacedAccess>);

/// Installs `login` as the latest login unless one is still running.
///
/// Errors: `Auth(Busy)`.
pub(crate) fn claim_slot(shared: &Shared, login: &Arc<LoginShared>) -> Result<(), EngineError> {
    let mut slot = shared.login();
    if slot.as_ref().is_some_and(|current| !current.is_terminal()) {
        return Err(EngineError::Auth(AuthError::Busy));
    }
    *slot = Some(Arc::clone(login));
    Ok(())
}

/// The `starting` step: OAuth client, loopback listener and URL, browser.
async fn begin(
    shared: &Arc<Shared>,
    email: &AccountEmail,
    browser: BrowserMode,
    login: &Arc<LoginShared>,
) -> Result<PendingLogin, EngineError> {
    let client = shared.oauth_client().await?;
    let flow = LoginFlow::new(client, shared.config.endpoints.clone())?;
    let pending = flow.begin(email).await?;
    let url = pending.auth_url().clone();
    match browser {
        BrowserMode::Skip => {}
        BrowserMode::Try | BrowserMode::Require => {
            let endpoints = shared.config.endpoints.clone();
            let target = url.clone();
            let opened =
                blocking_auth(move || whosmailing_auth::open_in_browser(&target, &endpoints)).await;
            if browser == BrowserMode::Require {
                opened?;
            }
        }
    }
    login.set_waiting(url);
    Ok(pending)
}

/// The rest of the login: consent, mailbox check, save, with the rollback.
async fn run(
    shared: &Arc<Shared>,
    login: &Arc<LoginShared>,
    pending: PendingLogin,
    provider: &Arc<TokenProvider>,
    email: &AccountEmail,
    timeout: Duration,
) -> Result<Done, EngineError> {
    let grant = pending.complete(timeout, &login.cancel).await?;
    login.set_phase(LoginPhase::CheckingMailbox);
    let refresh = grant.refresh_token;
    provider.seed(email, grant.access_token.clone());

    // From here on the grant exists at Google: every failure revokes it.
    let folders = tokio::select! {
        biased;
        () = login.cancel.cancelled() => Err(EngineError::Auth(AuthError::Cancelled)),
        checked = check_mailbox(shared, email, &grant.access_token) => checked,
    };
    let folders = match folders {
        Ok(folders) => folders,
        Err(error) => return Err(rollback(shared, provider, email, &refresh, false, error).await),
    };

    // A method switch needs the account idle (spec 09 D4): checked before anything is written.
    if let Err(error) = shared.refuse_while_running(email).await {
        return Err(rollback(shared, provider, email, &refresh, false, error).await);
    }
    let saved = {
        let (store, account, token) = (
            Arc::clone(&shared.config.credentials),
            email.clone(),
            refresh.clone(),
        );
        blocking_auth(move || store.set(&account, &token)).await
    };
    if let Err(error) = saved {
        return Err(rollback(shared, provider, email, &refresh, false, error).await);
    }
    let recorded = match shared.record_account(email, AccountMethod::OAuth).await {
        Ok(recorded) => recorded,
        Err(error) => {
            // The entry just written must not outlive an account that was not saved.
            return Err(rollback(shared, provider, email, &refresh, true, error).await);
        }
    };
    // The new credential works, is written and is the account's method: only now is the old one removed.
    let replaced = if recorded.previous == Some(MethodMark::AppPassword) {
        Some(ReplacedAccess {
            method: AccountMethod::AppPassword,
            removed_here: shared.delete_app_password(email).await,
            revoked_at_google: false,
        })
    } else {
        None
    };
    shared.credentials_changed(email);
    let account = connected_account(
        recorded.id,
        email.as_str(),
        AccountMethod::OAuth,
        CredentialState::Present,
    );
    Ok((account, folders, replaced))
}

/// Connects with the first access token, lists the mailboxes, logs out.
async fn check_mailbox(
    shared: &Arc<Shared>,
    email: &AccountEmail,
    token: &AccessToken,
) -> Result<FolderList, EngineError> {
    let mut session = shared
        .connect_new_login(email, &token.secret, AccountMethod::OAuth)
        .await?;
    let listed = session.list_mailboxes().await;
    let capabilities = session.capabilities().clone();
    let _ = session.logout().await;
    Ok(folder_list(&listed?, &capabilities))
}

/// Undoes what a failed login did: revokes the grant, forgets the cached token and, when asked, deletes the
/// keyring entry just written. Best effort on every step; returns the error that caused the rollback.
async fn rollback(
    shared: &Shared,
    provider: &Arc<TokenProvider>,
    email: &AccountEmail,
    refresh: &Secret,
    delete_entry: bool,
    cause: EngineError,
) -> EngineError {
    let _ = provider.revoke(refresh).await;
    provider.invalidate(email);
    if delete_entry {
        let (store, account) = (Arc::clone(&shared.config.credentials), email.clone());
        let _ = blocking_auth(move || store.delete(&account)).await;
    }
    cause
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_of_a_login_never_shows_the_authorization_url() {
        let shared = LoginShared::new(Duration::from_secs(60));
        shared.set_waiting(
            Url::parse("https://accounts.example/auth?state=SECRETSTATE&code_challenge=C").unwrap(),
        );
        let printed = format!("{shared:?}");
        assert!(printed.contains("WaitingForBrowser"), "{printed}");
        assert!(
            !printed.contains("SECRETSTATE") && !printed.contains("accounts.example"),
            "{printed}"
        );
        // The wire status has no URL field at all.
        let status = format!("{:?}", shared.status());
        assert!(!status.contains("SECRETSTATE"), "{status}");
    }

    #[test]
    fn a_terminal_state_is_final_and_keeps_its_error() {
        let shared = LoginShared::new(Duration::from_secs(60));
        shared.finish_err(EngineError::Auth(AuthError::Denied));
        assert!(shared.is_terminal());
        shared.set_phase(LoginPhase::CheckingMailbox);
        assert_eq!(
            shared.status().phase,
            LoginPhase::Failed,
            "a late phase change is ignored"
        );
        assert_eq!(shared.status().error.unwrap().code, "authDenied");
        let cancelled = LoginShared::new(Duration::from_secs(60));
        cancelled.finish_err(EngineError::Auth(AuthError::Cancelled));
        assert_eq!(cancelled.status().phase, LoginPhase::Cancelled);
    }

    #[test]
    fn a_panicking_task_leaves_a_failed_login_not_a_busy_one() {
        let shared = Arc::new(LoginShared::new(Duration::from_secs(60)));
        let guard = TerminalGuard(Arc::clone(&shared));
        assert!(!shared.is_terminal());
        drop(guard);
        let status = shared.status();
        assert_eq!(status.phase, LoginPhase::Failed);
        assert_eq!(status.error.unwrap().code, "internal");
    }

    #[test]
    fn default_timeout_is_inside_the_accepted_range() {
        let opts = LoginOptions::default();
        assert!((LoginOptions::MIN_TIMEOUT..=LoginOptions::MAX_TIMEOUT).contains(&opts.timeout));
        assert_eq!(opts.timeout, Duration::from_secs(300));
    }
}
