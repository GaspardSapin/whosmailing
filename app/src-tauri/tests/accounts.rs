//! Black-box tests of the account core of the shell (spec `docs/specs/03-auth-imap.md` sections 1, 10.1 and
//! 14), written against `whosmailing_app::accounts` over a fake engine: no webview, no network, no keyring,
//! no database.
//!
//! - every command body forwards the right request to the engine (`AccountRef::Id`, the typed address,
//!   `BrowserMode::Require`) and maps every error to its wire code;
//! - the login handle is kept between commands (status polling, terminal snapshots, replacement);
//! - cancel answers with the settled state and never waits longer than `CANCEL_SETTLE`;
//! - invariants I5 and I9: `EngineConfig::production` has one call site, no `fake-endpoints` feature is
//!   reachable from the shell's normal dependencies, and nothing the webview receives can carry a token,
//!   a URL or a path.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use whosmailing_app::accounts::{
    self, AccountsEngine, AccountsState, CANCEL_SETTLE, LoginControl, MAX_EMAIL_INPUT_BYTES,
    OPEN_PAGE_MIN_INTERVAL, PasswordArg,
};
use whosmailing_auth::{AppPassword, AuthError, ConfigProblem};
use whosmailing_bridge::{
    AccountMethod, BackendError, ConnectedAccount, CredentialState, FolderList, FolderView,
    LoginPhase, LoginRequest, LoginStatus, LogoutResult, SpecialUse,
};
use whosmailing_engine::{AccountRef, BrowserMode, EngineError, LoginOptions};
use whosmailing_net::Secret;
use whosmailing_store::StoreError;

// ----------------------------------------------------------------------------------------------
// The fake engine
// ----------------------------------------------------------------------------------------------

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Everything the fake engine records and everything a test can script.
struct World {
    /// One entry per engine call, in order: `accounts`, `start_login:<email>`, `folders:<id>`, ...
    calls: Mutex<Vec<String>>,
    /// How many times the factory ran.
    built: AtomicU32,
    accounts: Vec<ConnectedAccount>,
    /// The error returned by the next engine call (then cleared).
    next_error: Mutex<Option<EngineError>>,
    /// The options of the last `start_login`.
    last_options: Mutex<Option<LoginOptions>>,
    /// The status every new login starts with.
    first_status: Mutex<LoginStatus>,
    /// How many `cancel` calls the logins received.
    cancels: AtomicU32,
    /// After a cancel, how many `status` calls still answer "not terminal".
    settle_after: AtomicI32,
    /// A login that never notices its cancellation.
    never_settles: AtomicBool,
    /// The text of the password the last `start_app_password_login` received (a test fake, never a real one).
    last_password: Mutex<Option<String>>,
}

impl World {
    fn new(accounts: Vec<ConnectedAccount>) -> Arc<World> {
        Arc::new(World {
            calls: Mutex::new(Vec::new()),
            built: AtomicU32::new(0),
            accounts,
            next_error: Mutex::new(None),
            last_options: Mutex::new(None),
            first_status: Mutex::new(status(LoginPhase::WaitingForBrowser)),
            cancels: AtomicU32::new(0),
            settle_after: AtomicI32::new(0),
            never_settles: AtomicBool::new(false),
            last_password: Mutex::new(None),
        })
    }

    fn record(&self, call: impl Into<String>) {
        lock(&self.calls).push(call.into());
    }

    fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    fn take_error(&self) -> Result<(), EngineError> {
        lock(&self.next_error).take().map_or(Ok(()), Err)
    }

    fn fail_next(&self, e: EngineError) {
        *lock(&self.next_error) = Some(e);
    }
}

struct FakeEngine {
    world: Arc<World>,
}

struct FakeLogin {
    world: Arc<World>,
    status: Mutex<LoginStatus>,
    cancelled: Mutex<bool>,
}

impl LoginControl for FakeLogin {
    fn status(&self) -> LoginStatus {
        let mut current = lock(&self.status);
        if *lock(&self.cancelled) {
            let left = self.world.settle_after.load(Ordering::SeqCst);
            if left > 0 {
                self.world.settle_after.store(left - 1, Ordering::SeqCst);
            } else if !self.world.never_settles.load(Ordering::SeqCst) {
                current.phase = LoginPhase::Cancelled;
                current.error = Some(BackendError::new("authCancelled", "cancelled"));
            }
        }
        current.clone()
    }

    fn cancel(&self) {
        self.world.cancels.fetch_add(1, Ordering::SeqCst);
        *lock(&self.cancelled) = true;
    }
}

impl AccountsEngine for FakeEngine {
    type Login = FakeLogin;

    async fn accounts(&self) -> Result<Vec<ConnectedAccount>, EngineError> {
        self.world.record("accounts");
        self.world.take_error()?;
        Ok(self.world.accounts.clone())
    }

    async fn start_login(&self, email: &str, opts: LoginOptions) -> Result<FakeLogin, EngineError> {
        self.world.record(format!("start_login:{email}"));
        *lock(&self.world.last_options) = Some(opts);
        self.world.take_error()?;
        Ok(FakeLogin {
            world: Arc::clone(&self.world),
            status: Mutex::new(lock(&self.world.first_status).clone()),
            cancelled: Mutex::new(false),
        })
    }

    async fn start_app_password_login(
        &self,
        email: &str,
        password: AppPassword,
        opts: LoginOptions,
    ) -> Result<FakeLogin, EngineError> {
        self.world
            .record(format!("start_app_password_login:{email}"));
        *lock(&self.world.last_options) = Some(opts);
        *lock(&self.world.last_password) = Some(password.into_secret().expose().to_owned());
        self.world.take_error()?;
        Ok(FakeLogin {
            world: Arc::clone(&self.world),
            status: Mutex::new(status(LoginPhase::CheckingMailbox)),
            cancelled: Mutex::new(false),
        })
    }

    async fn open_app_password_page(&self) -> Result<(), EngineError> {
        self.world.record("open_app_password_page");
        self.world.take_error()
    }

    async fn folders(&self, account: AccountRef) -> Result<FolderList, EngineError> {
        self.world.record(format!("folders:{account:?}"));
        self.world.take_error()?;
        Ok(folder_list())
    }

    async fn logout(&self, account: AccountRef) -> Result<LogoutResult, EngineError> {
        self.world.record(format!("logout:{account:?}"));
        self.world.take_error()?;
        Ok(LogoutResult {
            revoked: true,
            credentials_deleted: true,
            method: AccountMethod::OAuth,
        })
    }
}

fn status(phase: LoginPhase) -> LoginStatus {
    LoginStatus {
        phase,
        elapsed_secs: 2,
        timeout_secs: 300,
        account: None,
        folders: None,
        error: None,
        replaced: None,
    }
}

fn account(id: u32, email: &str, credentials: CredentialState) -> ConnectedAccount {
    ConnectedAccount {
        id,
        email: email.to_owned(),
        method: AccountMethod::OAuth,
        credentials,
        scan: None,
    }
}

fn folder_list() -> FolderList {
    FolderList {
        folders: vec![FolderView {
            name: "[Gmail]/Tous les messages".to_owned(),
            wire_name: "[Gmail]/Tous les messages".to_owned(),
            delimiter: Some("/".to_owned()),
            special_use: Some(SpecialUse::All),
            is_inbox: false,
            selectable: true,
        }],
        missing_special_use: vec![SpecialUse::Junk],
        dropped: 0,
        capabilities: vec!["AUTH=XOAUTH2".to_owned()],
    }
}

fn five_accounts() -> Vec<ConnectedAccount> {
    (1..=5)
        .map(|i| {
            account(
                i,
                &format!("user{i}@gmail.com"),
                if i % 2 == 0 {
                    CredentialState::Missing
                } else {
                    CredentialState::Present
                },
            )
        })
        .collect()
}

fn harness() -> (Arc<World>, AccountsState<FakeEngine>) {
    let world = World::new(five_accounts());
    let for_factory = Arc::clone(&world);
    let state = AccountsState::new(move || {
        for_factory.built.fetch_add(1, Ordering::SeqCst);
        Ok(FakeEngine {
            world: Arc::clone(&for_factory),
        })
    });
    (world, state)
}

fn request(email: &str) -> LoginRequest {
    LoginRequest {
        email: email.to_owned(),
    }
}

// ----------------------------------------------------------------------------------------------
// account_list
// ----------------------------------------------------------------------------------------------

#[tokio::test]
async fn list_returns_the_accounts_without_a_login_or_network_call() {
    let (world, state) = harness();
    let started = Instant::now();
    let accounts = accounts::list(&state).await.expect("list");
    let elapsed = started.elapsed();
    assert_eq!(accounts, five_accounts());
    assert_eq!(world.calls(), ["accounts"]);
    // Spec 14: `account_list` over five accounts is under 20 ms (the real engine adds the store and
    // the keyring presence check; here only the shell's own overhead counts).
    assert!(elapsed < Duration::from_millis(20), "{elapsed:?}");
}

#[tokio::test]
async fn the_engine_is_built_once_and_only_when_a_command_needs_it() {
    let (world, state) = harness();
    assert_eq!(world.built.load(Ordering::SeqCst), 0, "lazy");
    // A snapshot of "no login" never needs the engine.
    assert_eq!(accounts::login_status(&state).phase, LoginPhase::Idle);
    assert_eq!(world.built.load(Ordering::SeqCst), 0);
    accounts::list(&state).await.expect("list");
    accounts::list(&state).await.expect("list again");
    accounts::folders(&state, 1).await.expect("folders");
    assert_eq!(world.built.load(Ordering::SeqCst), 1, "shared");
}

#[tokio::test]
async fn a_failing_factory_is_reported_and_retried() {
    let attempts = Arc::new(AtomicU32::new(0));
    let counter = Arc::clone(&attempts);
    let world = World::new(Vec::new());
    let state = AccountsState::new(move || {
        if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            Err(BackendError::new("io", "no data directory"))
        } else {
            Ok(FakeEngine {
                world: Arc::clone(&world),
            })
        }
    });
    assert_eq!(accounts::list(&state).await.unwrap_err().code, "io");
    assert!(
        accounts::list(&state).await.is_ok(),
        "the next call retries"
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn list_maps_a_store_timeout_to_timeout_never_corrupt() {
    let (world, state) = harness();
    world.fail_next(EngineError::Store(StoreError::Timeout {
        secs: 11,
        operation: "the accounts",
    }));
    let e = accounts::list(&state).await.unwrap_err();
    assert_eq!(e.code, "timeout");
    assert!(e.details.is_some(), "details.secs");
    world.fail_next(EngineError::Store(StoreError::Corrupt("x".to_owned())));
    assert_eq!(accounts::list(&state).await.unwrap_err().code, "corrupt");
}

// ----------------------------------------------------------------------------------------------
// account_login_start
// ----------------------------------------------------------------------------------------------

#[tokio::test]
async fn login_start_opens_the_browser_from_rust_and_returns_the_browser_step() {
    let (world, state) = harness();
    let got = accounts::login_start(&state, request("Me@Gmail.com"))
        .await
        .expect("start");
    assert_eq!(got.phase, LoginPhase::WaitingForBrowser);
    assert_eq!(
        world.calls(),
        ["start_login:Me@Gmail.com"],
        "typed text as is"
    );
    let opts = lock(&world.last_options).expect("options");
    assert_eq!(
        opts.browser,
        BrowserMode::Require,
        "the shell opens the system browser from Rust and fails when it cannot"
    );
    assert_eq!(opts.timeout, LoginOptions::default().timeout);
}

#[tokio::test]
async fn login_start_errors_before_the_browser_step_are_the_commands_error() {
    let cases: [(EngineError, &str); 7] = [
        (
            EngineError::Auth(AuthError::NotConfigured(ConfigProblem::Missing)),
            "authNotConfigured",
        ),
        (EngineError::Auth(AuthError::Busy), "authBusy"),
        (
            EngineError::Auth(AuthError::BrowserUnavailable),
            "browserUnavailable",
        ),
        (EngineError::InvalidEmail, "invalidEmail"),
        (
            EngineError::Store(StoreError::InvalidInput("x".to_owned())),
            "invalidInput",
        ),
        (
            EngineError::Store(StoreError::Timeout {
                secs: 3,
                operation: "the database",
            }),
            "timeout",
        ),
        (EngineError::Internal("boom"), "internal"),
    ];
    for (error, code) in cases {
        let (world, state) = harness();
        world.fail_next(error);
        let e = accounts::login_start(&state, request("me@gmail.com"))
            .await
            .unwrap_err();
        assert_eq!(e.code, code);
        assert_eq!(
            accounts::login_status(&state).phase,
            LoginPhase::Idle,
            "{code}: a failed start leaves no login behind"
        );
    }
}

#[tokio::test]
async fn login_start_timeout_error_carries_its_seconds() {
    let (world, state) = harness();
    world.fail_next(EngineError::Auth(AuthError::TimedOut { secs: 300 }));
    let e = accounts::login_start(&state, request("me@gmail.com"))
        .await
        .unwrap_err();
    assert_eq!(e.code, "authTimedOut");
    assert!(e.details.is_some());
}

#[tokio::test]
async fn an_oversize_address_never_reaches_the_engine() {
    let (world, state) = harness();
    let huge = format!("{}@gmail.com", "a".repeat(MAX_EMAIL_INPUT_BYTES));
    let e = accounts::login_start(&state, request(&huge))
        .await
        .unwrap_err();
    assert_eq!(e.code, "invalidEmail");
    assert!(world.calls().is_empty());
    assert_eq!(world.built.load(Ordering::SeqCst), 0, "not even built");
    // The longest accepted text is passed through (the engine's parser decides).
    let edge = "a".repeat(MAX_EMAIL_INPUT_BYTES);
    accounts::login_start(&state, request(&edge))
        .await
        .expect("forwarded");
    assert_eq!(world.calls().len(), 1);
}

// ----------------------------------------------------------------------------------------------
// account_login_status
// ----------------------------------------------------------------------------------------------

#[tokio::test]
async fn status_is_idle_before_any_login_and_follows_the_handle_after() {
    let (world, state) = harness();
    let idle = accounts::login_status(&state);
    assert_eq!(idle.phase, LoginPhase::Idle);
    assert_eq!(idle.timeout_secs, 300);
    assert!(idle.account.is_none() && idle.folders.is_none() && idle.error.is_none());

    accounts::login_start(&state, request("me@gmail.com"))
        .await
        .expect("start");
    assert_eq!(
        accounts::login_status(&state).phase,
        LoginPhase::WaitingForBrowser
    );
    assert_eq!(world.calls().len(), 1, "polling never calls the engine");
}

#[tokio::test]
async fn a_new_login_replaces_the_previous_terminal_one() {
    let (world, state) = harness();
    let mut done = status(LoginPhase::Done);
    done.account = Some(account(1, "me@gmail.com", CredentialState::Present));
    done.folders = Some(folder_list());
    *lock(&world.first_status) = done.clone();
    let first = accounts::login_start(&state, request("me@gmail.com"))
        .await
        .expect("start");
    assert_eq!(first, done);
    // A terminal snapshot stays readable, as often as the UI asks.
    for _ in 0..3 {
        assert_eq!(accounts::login_status(&state), done);
    }
    *lock(&world.first_status) = status(LoginPhase::Starting);
    accounts::login_start(&state, request("other@gmail.com"))
        .await
        .expect("second start");
    assert_eq!(accounts::login_status(&state).phase, LoginPhase::Starting);
}

#[tokio::test]
async fn a_refused_second_start_keeps_the_running_login_readable() {
    let (world, state) = harness();
    accounts::login_start(&state, request("me@gmail.com"))
        .await
        .expect("start");
    world.fail_next(EngineError::Auth(AuthError::Busy));
    let e = accounts::login_start(&state, request("other@gmail.com"))
        .await
        .unwrap_err();
    assert_eq!(e.code, "authBusy");
    assert_eq!(
        accounts::login_status(&state).phase,
        LoginPhase::WaitingForBrowser,
        "the dialog keeps showing the running login"
    );
}

// ----------------------------------------------------------------------------------------------
// account_login_cancel
// ----------------------------------------------------------------------------------------------

#[tokio::test]
async fn cancel_without_a_login_is_idle_and_touches_nothing() {
    let (world, state) = harness();
    let got = accounts::login_cancel(&state).await;
    assert_eq!(got.phase, LoginPhase::Idle);
    assert_eq!(world.cancels.load(Ordering::SeqCst), 0);
    assert!(world.calls().is_empty());
}

#[tokio::test]
async fn cancel_returns_the_settled_state() {
    let (world, state) = harness();
    accounts::login_start(&state, request("me@gmail.com"))
        .await
        .expect("start");
    // The login needs a few polls to notice the cancellation.
    world.settle_after.store(3, Ordering::SeqCst);
    let got = accounts::login_cancel(&state).await;
    assert_eq!(got.phase, LoginPhase::Cancelled);
    assert_eq!(got.error.expect("error").code, "authCancelled");
    assert_eq!(world.cancels.load(Ordering::SeqCst), 1);
    // And it stays readable.
    assert_eq!(accounts::login_status(&state).phase, LoginPhase::Cancelled);
    // Cancelling again is harmless.
    assert_eq!(
        accounts::login_cancel(&state).await.phase,
        LoginPhase::Cancelled
    );
}

#[tokio::test]
async fn cancel_never_waits_longer_than_the_settle_bound() {
    let (world, state) = harness();
    accounts::login_start(&state, request("me@gmail.com"))
        .await
        .expect("start");
    world.never_settles.store(true, Ordering::SeqCst);
    let started = Instant::now();
    let got = accounts::login_cancel(&state).await;
    let waited = started.elapsed();
    assert_eq!(got.phase, LoginPhase::WaitingForBrowser, "latest snapshot");
    assert!(waited >= CANCEL_SETTLE, "{waited:?}");
    assert!(
        waited < CANCEL_SETTLE + Duration::from_secs(2),
        "{waited:?}"
    );
}

// ----------------------------------------------------------------------------------------------
// account_folders, account_logout
// ----------------------------------------------------------------------------------------------

#[tokio::test]
async fn folders_and_logout_address_the_account_by_id_only() {
    let (world, state) = harness();
    let list = accounts::folders(&state, 42).await.expect("folders");
    assert_eq!(list, folder_list());
    let out = accounts::logout(&state, 7).await.expect("logout");
    assert_eq!(
        out,
        LogoutResult {
            revoked: true,
            credentials_deleted: true,
            method: AccountMethod::OAuth,
        }
    );
    assert_eq!(world.calls(), ["folders:Id(42)", "logout:Id(7)"]);
}

#[tokio::test]
async fn folders_and_logout_errors_map_to_wire_codes() {
    let (world, state) = harness();
    world.fail_next(EngineError::AccountNotFound);
    assert_eq!(
        accounts::folders(&state, 9).await.unwrap_err().code,
        "accountNotFound"
    );
    world.fail_next(EngineError::Auth(AuthError::Revoked));
    assert_eq!(
        accounts::folders(&state, 1).await.unwrap_err().code,
        "authRevoked"
    );
    world.fail_next(EngineError::AccountNotFound);
    assert_eq!(
        accounts::logout(&state, 9).await.unwrap_err().code,
        "accountNotFound"
    );
    world.fail_next(EngineError::Store(StoreError::Corrupt("x".to_owned())));
    assert_eq!(
        accounts::logout(&state, 1).await.unwrap_err().code,
        "corrupt"
    );
}

#[tokio::test]
async fn the_engine_error_message_is_sanitized() {
    let (world, state) = harness();
    world.fail_next(EngineError::Internal("bad\u{202e}thing"));
    let e = accounts::logout(&state, 1).await.unwrap_err();
    assert_eq!(e.code, "internal");
    assert!(!e.message.contains('\u{202e}'), "{e:?}");
}

// ----------------------------------------------------------------------------------------------
// Invariant I9: what the webview receives
// ----------------------------------------------------------------------------------------------

#[tokio::test]
async fn nothing_serialized_for_the_webview_can_carry_a_token_a_url_or_a_path() {
    let (world, state) = harness();
    let mut done = status(LoginPhase::Done);
    done.account = Some(account(1, "me@gmail.com", CredentialState::Present));
    done.folders = Some(folder_list());
    done.error = Some(BackendError::new("authFailed", "failed"));
    *lock(&world.first_status) = done;

    let started = accounts::login_start(&state, request("me@gmail.com"))
        .await
        .expect("start");
    let outputs = [
        serde_json::to_string(&accounts::list(&state).await.expect("list")),
        serde_json::to_string(&started),
        serde_json::to_string(&accounts::login_status(&state)),
        serde_json::to_string(&accounts::login_cancel(&state).await),
        serde_json::to_string(&accounts::folders(&state, 1).await.expect("folders")),
        serde_json::to_string(&accounts::logout(&state, 1).await.expect("logout")),
    ];
    for json in outputs {
        let json = json.expect("json").to_ascii_lowercase();
        for forbidden in [
            "token",
            "secret",
            "password",
            "http:",
            "https:",
            "\"url\"",
            "authurl",
            "\"path\"",
            "verifier",
            "code_challenge",
            // Escaped: `make check-net` bans the literal token prefix outside the sentinel tests.
            "ya29\u{2e}",
            "1//",
        ] {
            assert!(!json.contains(forbidden), "{forbidden} in {json}");
        }
    }
}

// ----------------------------------------------------------------------------------------------
// Invariants I1, I5: sources and manifest
// ----------------------------------------------------------------------------------------------

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read_dir").flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn engine_config_production_has_one_call_site_in_the_shell() {
    let mut files = Vec::new();
    rust_files(&manifest_dir().join("src"), &mut files);
    files.push(manifest_dir().join("build.rs"));
    let mut sites = Vec::new();
    for file in files {
        let text = fs::read_to_string(&file).expect("source");
        // Only code counts: the part before a unit-test module, doc and line comments removed.
        let code = text.split("#[cfg(test)]").next().unwrap_or_default();
        let hits = code
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .filter(|l| l.contains("EngineConfig::production("))
            .count();
        if hits > 0 {
            sites.push((file.file_name().expect("name").to_owned(), hits));
        }
    }
    assert_eq!(
        sites,
        [(std::ffi::OsString::from("accounts.rs"), 1)],
        "invariant I5: only `accounts.rs` builds the production engine config, once"
    );
}

#[test]
fn no_fake_endpoint_reaches_the_shell_through_normal_dependencies() {
    let text = fs::read_to_string(manifest_dir().join("Cargo.toml")).expect("Cargo.toml");
    let mut section = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line.to_owned();
            continue;
        }
        if line.contains("fake-endpoints") || line.contains("fake-imap") {
            assert!(
                section == "[dev-dependencies]",
                "`{line}` under {section}: the fake server is a dev-dependency of the tests only (I1, I5)"
            );
        }
    }
    let mut files = Vec::new();
    rust_files(&manifest_dir().join("src"), &mut files);
    for file in files {
        let text = fs::read_to_string(&file).expect("source");
        // Comments may explain the rule; code may not use the feature or the crate.
        let code: Vec<&str> = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect();
        assert!(
            !code
                .iter()
                .any(|l| l.contains("fake-endpoints") || l.contains("whosmailing_fake_imap")),
            "{}: no fake endpoint in the shell sources",
            file.display()
        );
    }
}

// ----------------------------------------------------------------------------------------------
// Spec 09: the two app-password commands
// ----------------------------------------------------------------------------------------------

/// An obvious fake, never a real app password.
const FAKE_PASSWORD: &str = "abcdefghijklmnop";

fn password(text: &str) -> PasswordArg {
    PasswordArg::from_secret(Secret::new(text))
}

fn password_from_json(json: &str) -> Result<PasswordArg, serde_json::Error> {
    serde_json::from_str(json)
}

#[tokio::test]
async fn an_app_password_login_reaches_the_engine_with_the_typed_address_and_the_clean_password() {
    let (world, state) = harness();
    let out = accounts::login_app_password(
        &state,
        "me@gmail.com".to_owned(),
        password("abcd efgh\tijkl\u{a0}mnop"),
    )
    .await
    .expect("login");
    assert_eq!(out.phase, LoginPhase::CheckingMailbox);
    assert_eq!(world.calls(), ["start_app_password_login:me@gmail.com"]);
    assert_eq!(lock(&world.last_password).as_deref(), Some(FAKE_PASSWORD));
    assert_eq!(
        lock(&world.last_options).as_ref().map(|o| o.browser),
        Some(BrowserMode::Require)
    );
    // The login is in the same slot as an OAuth one: status and cancel are reused.
    assert_eq!(
        accounts::login_status(&state).phase,
        LoginPhase::CheckingMailbox
    );
    assert_eq!(
        accounts::login_cancel(&state).await.phase,
        LoginPhase::Cancelled
    );
}

#[tokio::test]
async fn a_bad_password_is_refused_before_the_engine_is_built_or_called() {
    let (world, state) = harness();
    let too_long = "a".repeat(10_000);
    for bad in [
        "",
        "abcdefghijklmno",
        "abcdefghijklmnopq",
        "ABCDEFGHIJKLMNOP",
        "abcdefghijklmn1p",
        "abcdefghijklmnoé",
        too_long.as_str(),
    ] {
        let err = accounts::login_app_password(&state, "me@gmail.com".to_owned(), password(bad))
            .await
            .expect_err(bad);
        assert_eq!(err.code, "appPasswordFormat", "{bad:?}");
        let shown = format!("{err:?} {}", err.message);
        assert!(
            bad.is_empty() || !shown.contains(bad),
            "the input is echoed"
        );
    }
    assert_eq!(world.built.load(Ordering::SeqCst), 0);
    assert!(world.calls().is_empty());
}

#[tokio::test]
async fn an_oversized_address_is_refused_before_the_password_and_the_engine() {
    let (world, state) = harness();
    let email = "a".repeat(MAX_EMAIL_INPUT_BYTES + 1);
    let err = accounts::login_app_password(&state, email, password(FAKE_PASSWORD))
        .await
        .expect_err("oversized");
    assert_eq!(err.code, "invalidEmail");
    assert_eq!(world.built.load(Ordering::SeqCst), 0);
    assert!(world.calls().is_empty());
}

#[tokio::test]
async fn an_app_password_login_shares_the_busy_rule_and_maps_engine_errors() {
    let (world, state) = harness();
    world.fail_next(EngineError::Auth(AuthError::Busy));
    let busy =
        accounts::login_app_password(&state, "a@gmail.com".to_owned(), password(FAKE_PASSWORD))
            .await
            .expect_err("busy");
    assert_eq!(busy.code, "authBusy");
    for (error, code) in [
        (EngineError::AppPasswordRejected, "appPasswordRejected"),
        (
            EngineError::AppPasswordFormat(whosmailing_auth::AppPasswordError::WrongLength),
            "appPasswordFormat",
        ),
        (EngineError::InvalidEmail, "invalidEmail"),
    ] {
        world.fail_next(error);
        let err =
            accounts::login_app_password(&state, "a@gmail.com".to_owned(), password(FAKE_PASSWORD))
                .await
                .expect_err(code);
        assert_eq!(err.code, code);
    }
    // After a failure the next start works: nothing is left claimed.
    accounts::login_app_password(&state, "a@gmail.com".to_owned(), password(FAKE_PASSWORD))
        .await
        .expect("login");
}

#[test]
fn the_password_argument_takes_a_string_and_never_echoes_anything_else() {
    let ok = password_from_json("\"abcd efgh\"").expect("string");
    assert_eq!(format!("{ok:?}"), "PasswordArg(<redacted>)");
    for bad in [
        "5",
        "-5",
        "1.5",
        "true",
        "null",
        "[\"sentinelpassword\"]",
        "{\"p\":\"sentinelpassword\"}",
    ] {
        let err = password_from_json(bad).expect_err(bad).to_string();
        assert!(err.contains("the password is not a string"), "{bad}: {err}");
        assert!(!err.contains("sentinelpassword"), "{bad}: {err}");
    }
    // Tauri decodes the arguments from a `serde_json::Value`: the same static error, no value.
    for bad in [
        serde_json::json!(123_456_789),
        serde_json::json!(true),
        serde_json::json!(["sentinelpassword"]),
        serde_json::json!({"sentinelpassword": 1}),
    ] {
        let err = serde_json::from_value::<PasswordArg>(bad)
            .expect_err("not a string")
            .to_string();
        assert!(err.contains("the password is not a string"), "{err}");
        assert!(
            !err.contains("123456789") && !err.contains("sentinelpassword"),
            "{err}"
        );
    }
    assert!(serde_json::from_value::<PasswordArg>(serde_json::json!("abcdefghijklmnop")).is_ok());
    // The number itself is not repeated either.
    let err = password_from_json("123456789")
        .expect_err("number")
        .to_string();
    assert!(!err.contains("123456789"), "{err}");
}

#[tokio::test]
async fn the_app_password_page_opens_once_and_is_refused_within_two_seconds() {
    let (world, state) = harness();
    let t0 = Instant::now();
    accounts::open_app_password_page_at(&state, t0)
        .await
        .expect("first");
    let again = accounts::open_app_password_page_at(&state, t0 + Duration::from_millis(1_999))
        .await
        .expect_err("too soon");
    assert_eq!(again.code, "busy");
    accounts::open_app_password_page_at(&state, t0 + OPEN_PAGE_MIN_INTERVAL)
        .await
        .expect("after the interval");
    assert_eq!(
        world.calls(),
        ["open_app_password_page", "open_app_password_page"]
    );
    assert_eq!(OPEN_PAGE_MIN_INTERVAL, Duration::from_secs(2));
}

#[tokio::test]
async fn a_failed_page_open_is_browser_unavailable() {
    let (world, state) = harness();
    world.fail_next(EngineError::Auth(AuthError::BrowserUnavailable));
    let err = accounts::open_app_password_page(&state)
        .await
        .expect_err("no browser");
    assert_eq!(err.code, "browserUnavailable");
}
