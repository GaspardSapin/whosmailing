//! `whosmailing-engine`: the orchestration shared by the CLI and the desktop shell (spec
//! `docs/specs/03-auth-imap.md` section 7). Step 3 holds the accounts module: login, folders, examine,
//! token status, logout. Step 4 adds `scan/` (start, cancel, status and summary of the scan of All Mail);
//! `sync/` and `trash/` arrive in steps 5 to 7.
//!
//! The engine returns the DTOs of `whosmailing-bridge`, so `whosmailing ... --json` prints exactly what the UI
//! receives, and every string that comes from a server or a database is sanitized on the way (`view.rs`).
//!
//! Entry points: [`Engine::new`] (no I/O), [`Engine::start_login`] (a [`LoginHandle`] to poll, cancel or wait
//! on), [`Engine::accounts`], [`Engine::folders`], [`Engine::examine`], [`Engine::token_status`],
//! [`Engine::logout`]. Every blocking call (the keyring, SQLite) runs in `spawn_blocking`.

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

mod accounts;
mod attachments;
mod config;
mod credentials;
mod error;
mod examine;
mod folders;
mod live_model;
mod login;
mod login_password;
mod logout;
mod scan;
mod status;
mod sync;
mod trash;
mod view;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use whosmailing_auth::{AuthError, ConfigProblem, OAuthClient, TokenProvider};
use whosmailing_bridge::{
    ConnectedAccount, ExamineView, FolderList, LoginStatus, LogoutResult, TokenStatusView,
};

pub use accounts::AccountRef;
pub use config::EngineConfig;
#[cfg(feature = "fake-endpoints")]
pub use config::FakeConnection;
pub use credentials::AuthMethod;
pub use error::EngineError;
pub use folders::MailboxTarget;
pub use login::{BrowserMode, LoginHandle, LoginOptions};
pub use scan::{
    DEFAULT_ATTACH_WINDOW_ROWS, DEFAULT_CHUNK_MESSAGES, DEFAULT_CONNECTIONS,
    DEFAULT_DAILY_LIMIT_BYTES, MAX_ATTACH_WINDOW_ROWS, MAX_CHUNK_MESSAGES, MAX_CONNECTIONS,
    MIN_ATTACH_WINDOW_ROWS, MIN_CHUNK_MESSAGES, MIN_CONNECTIONS, RunMode, ScanHandle, ScanOptions,
    ScanPhase, ScanProblem, ScanReport, ScanStatus, ScanStopReason, ScanSummary, ScanTimeouts,
    ThrottlePolicy, system_unix_secs,
};
pub use trash::{
    ApplyOptions, CliConfirm, ConfirmAnswer, ConfirmFacts, ConfirmSample, LeftOut,
    MAX_BATCH_MESSAGES, MoveConfirmer, ObservePolicy, PlanOptions, TrashProblem,
};
#[cfg(feature = "fake-endpoints")]
pub use trash::{Script, ScriptedConfirmer};

/// The engine: one configuration, one active login at a time. Cheap to clone behind an `Arc`; `Send + Sync`.
pub struct Engine {
    shared: Arc<Shared>,
}

/// What the engine's operations share.
pub(crate) struct Shared {
    pub(crate) config: EngineConfig,
    /// The token provider, built on first use (it needs the OAuth client, which is resolved lazily).
    tokens: tokio::sync::Mutex<Option<Arc<TokenProvider>>>,
    /// What the credential seam remembers: the method of each address and the gate of each app password.
    pub(crate) seam: credentials::Seam,
    /// The latest login, kept to refuse a second one while it runs and to keep a terminal state readable.
    login: Mutex<Option<Arc<login::LoginShared>>>,
    /// The latest scan (step 4).
    pub(crate) scans: scan::ScanSlot,
    /// The live model of the last run, reused while the database is what that run left (spec 05 D14).
    pub(crate) live_models: live_model::LiveModelCache,
}

impl Shared {
    /// The login slot, tolerating a poisoned lock (the slot is always consistent).
    pub(crate) fn login(&self) -> MutexGuard<'_, Option<Arc<login::LoginShared>>> {
        self.login.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The OAuth client: the configured one, else the environment, else the config file.
    ///
    /// Errors: `Auth(NotConfigured(..))`.
    pub(crate) async fn oauth_client(&self) -> Result<OAuthClient, EngineError> {
        self.oauth_client_with(|name| {
            std::env::var_os(name).map(|value| value.to_string_lossy().into_owned())
        })
        .await
    }

    /// [`Shared::oauth_client`] with the lookup of the variables given by the caller, used when `client_file` is set.
    async fn oauth_client_with(
        &self,
        env: fn(&str) -> Option<String>,
    ) -> Result<OAuthClient, EngineError> {
        if let Some(client) = &self.config.client {
            return Ok(client.clone());
        }
        if !self.config.resolve_client {
            return Err(AuthError::NotConfigured(ConfigProblem::Missing).into());
        }
        let (client, _source) = match self.config.client_file.clone() {
            None => blocking_auth(OAuthClient::resolve_default).await?,
            // The same resolution (the environment wins), with this file instead of the default one.
            Some(file) => blocking_auth(move || OAuthClient::resolve(&env, Some(&file))).await?,
        };
        Ok(client)
    }

    /// The token provider, created on first use. A failure (no client configured) is not cached: fixing the
    /// configuration makes the next call work.
    ///
    /// Errors: `Auth(NotConfigured(..) | Internal(..))`.
    pub(crate) async fn provider(&self) -> Result<Arc<TokenProvider>, EngineError> {
        let mut slot = self.tokens.lock().await;
        if let Some(provider) = slot.as_ref() {
            return Ok(Arc::clone(provider));
        }
        let client = self.oauth_client().await?;
        let provider = Arc::new(TokenProvider::new(
            client,
            self.config.endpoints.clone(),
            Arc::clone(&self.config.credentials),
        )?);
        *slot = Some(Arc::clone(&provider));
        Ok(provider)
    }
}

/// Runs a blocking closure (SQLite) off the async threads.
///
/// Errors: the closure's, or `Internal` when the task could not be joined.
pub(crate) async fn blocking<T, F>(f: F) -> Result<T, EngineError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, EngineError> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| EngineError::Internal("a background task failed"))?
}

/// Runs a blocking closure that fails with an `AuthError` (the keyring, the browser) off the async threads.
pub(crate) async fn blocking_auth<T, F>(f: F) -> Result<T, EngineError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, AuthError> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| EngineError::Internal("a background task failed"))?
        .map_err(EngineError::from)
}

impl Engine {
    /// Builds the engine. No I/O.
    pub fn new(cfg: EngineConfig) -> Engine {
        Engine {
            shared: Arc::new(Shared {
                config: cfg,
                tokens: tokio::sync::Mutex::new(None),
                seam: credentials::Seam::default(),
                login: Mutex::new(None),
                scans: scan::ScanSlot::default(),
                live_models: live_model::LiveModelCache::default(),
            }),
        }
    }

    /// Starts a login for the typed address and returns its handle, in phase `waitingForBrowser`.
    ///
    /// The `starting` step runs here: the address is validated, the OAuth client resolved, the loopback listener
    /// bound and the browser opened per `opts.browser`. The rest (consent, mailbox check, save) runs in the
    /// background; poll [`LoginHandle::status`], [`LoginHandle::cancel`] it or [`LoginHandle::wait`] for it. The
    /// timeout is clamped to 30..=900 s. The database is created at the end of a successful login only.
    ///
    /// Errors: `InvalidEmail`, `Auth(Busy)` (a login is running), `Auth(NotConfigured(..))`,
    /// `Auth(Redirect(BindFailed))`, `Auth(BrowserUnavailable)` (`BrowserMode::Require` only).
    pub async fn start_login(
        &self,
        email: &str,
        opts: LoginOptions,
    ) -> Result<LoginHandle, EngineError> {
        login::start(&self.shared, email, opts).await
    }

    /// Starts an app-password login (spec 09 D1, D2, D7) and returns its handle, in phase `checkingMailbox`.
    ///
    /// `password` is an [`whosmailing_auth::AppPassword`]: its format was checked before this call, so a bad value
    /// never reaches the network, the keyring or the database. The check (one `AUTHENTICATE PLAIN` connection,
    /// `LIST`, `LOGOUT`), the keyring write, the account row and the method mark run in the background; poll
    /// [`LoginHandle::status`], [`LoginHandle::cancel`] it (honoured until the keyring write) or
    /// [`LoginHandle::wait`] for it. The deadline is 90 s at most. No OAuth client is needed. When the address
    /// has an account with the other method, it is replaced after the new credential worked (spec 09 D4).
    ///
    /// Errors: `InvalidEmail`, `Auth(Busy)` (a login is running), `Scan(Busy)` (a run holds this account); in
    /// the handle: `AppPasswordRejected` (one attempt was made), `Auth(Keyring(..))`, `Imap(..)`, `Store(..)`.
    pub async fn start_app_password_login(
        &self,
        email: &str,
        password: whosmailing_auth::AppPassword,
        opts: LoginOptions,
    ) -> Result<LoginHandle, EngineError> {
        login_password::start(&self.shared, email, password, opts).await
    }

    /// Opens Google's app-passwords page in the user's browser (the exact address of `endpoints.rs`, compared
    /// before it is opened). WhosMailing never connects to it; with fake endpoints nothing is launched.
    ///
    /// Errors: `Auth(BrowserUnavailable)`.
    pub async fn open_app_password_page(&self) -> Result<(), EngineError> {
        let endpoints = self.shared.config.endpoints.clone();
        blocking_auth(move || whosmailing_auth::open_app_passwords_page(&endpoints)).await
    }

    /// The status of the latest login (`idle` when none was started in this process). Terminal states stay
    /// readable until the next `start_login`.
    pub fn login_status(&self) -> LoginStatus {
        match self.shared.login().as_ref() {
            Some(login) => login.status(),
            None => LoginStatus {
                phase: whosmailing_bridge::LoginPhase::Idle,
                elapsed_secs: 0,
                timeout_secs: 0,
                account: None,
                folders: None,
                error: None,
                replaced: None,
            },
        }
    }

    /// Cancels the running login, if any. Idempotent.
    pub fn cancel_login(&self) {
        if let Some(login) = self.shared.login().as_ref() {
            login.cancel();
        }
    }

    /// The Google accounts of the database with the state of their credentials. Store and keyring only: no
    /// network. An absent database is an empty list.
    ///
    /// Errors: `Store(..)`.
    pub async fn accounts(&self) -> Result<Vec<ConnectedAccount>, EngineError> {
        self.shared.list_accounts().await
    }

    /// Lists the mailboxes of an account (one connection: `LIST`, then `LOGOUT`).
    ///
    /// Errors: `AccountNotFound`, `InvalidEmail`, `Auth(..)`, `Imap(..)`, `Store(..)`.
    pub async fn folders(&self, account: AccountRef) -> Result<FolderList, EngineError> {
        self.shared.folders(account).await
    }

    /// `EXAMINE`s one mailbox of an account. The mailbox must appear in the `LIST` result.
    ///
    /// Errors: as [`Engine::folders`], plus `Imap(No)` (`mailboxNotFound`) for an unlisted name or role.
    pub async fn examine(
        &self,
        account: AccountRef,
        target: MailboxTarget,
    ) -> Result<ExamineView, EngineError> {
        self.shared.examine(account, target).await
    }

    /// One refresh of the access token, no IMAP: is the stored authorization still good?
    ///
    /// Errors: `AccountNotFound`, `InvalidEmail`, `Auth(NotConfigured(..))`, `Store(..)`. A refused or
    /// unreachable refresh is a successful answer with `valid: false`.
    pub async fn token_status(&self, account: AccountRef) -> Result<TokenStatusView, EngineError> {
        self.shared.token_status(account).await
    }

    /// Revokes the grant at Google and deletes the local credentials, whatever the revocation's outcome. The
    /// `accounts` row and any scanned data stay.
    ///
    /// Errors: `AccountNotFound`, `InvalidEmail`, `Auth(Keyring(..))`, `Store(..)`.
    pub async fn logout(&self, account: AccountRef) -> Result<LogoutResult, EngineError> {
        self.shared.logout(account).await
    }
}

#[cfg(test)] // the marker the source scans of `whosmailing-net` know
#[cfg(feature = "fake-endpoints")]
mod client_file_tests {
    use super::*;

    /// A fake configuration (loopback endpoints, credential files in `dir`) that resolves its client from a file.
    fn config(dir: &std::path::Path, client_file: std::path::PathBuf) -> EngineConfig {
        let connection = dir.join("fake.json");
        std::fs::write(
            &connection,
            r#"{"imapHost":"127.0.0.1","imapPort":4993,"oauthBaseUrl":"https://127.0.0.1:5555","caPem":"-----BEGIN CERTIFICATE-----\nAQIDBA==\n-----END CERTIFICATE-----\n","clientId":"fake-id","clientSecret":"fake-secret"}"#,
        )
        .expect("connection file");
        let connection = FakeConnection::from_file(&connection).expect("fake connection");
        let mut config = EngineConfig::fake(&connection, dir, dir.join("unused.db"));
        config.client = None;
        config.resolve_client = true;
        config.client_file = Some(client_file);
        config
    }

    #[tokio::test]
    async fn a_given_client_file_replaces_the_default_one() {
        // No variable, whatever this machine has set: they would win over any file.
        let no_env: fn(&str) -> Option<String> = |_| None;
        let dir = tempfile::tempdir().expect("folder");

        let file = dir.path().join("client.json");
        std::fs::write(
            &file,
            r#"{"client_id":"from-the-given-file.apps.googleusercontent.com","client_secret":"not-a-secret"}"#,
        )
        .expect("client file");
        let engine = Engine::new(config(dir.path(), file));
        let client = engine
            .shared
            .oauth_client_with(no_env)
            .await
            .expect("client");
        assert_eq!(client.id, "from-the-given-file.apps.googleusercontent.com");

        let engine = Engine::new(config(dir.path(), dir.path().join("absent.json")));
        assert!(matches!(
            engine.shared.oauth_client_with(no_env).await,
            Err(EngineError::Auth(AuthError::NotConfigured(
                ConfigProblem::Missing
            )))
        ));
    }
}
