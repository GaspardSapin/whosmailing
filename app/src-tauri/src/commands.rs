//! The seventeen `#[tauri::command]` wrappers: the three data commands (spec `docs/specs/02-ui.md` section 4.1),
//! the six `account_*` commands (spec `docs/specs/03-auth-imap.md` section 10.1), the two app-password commands
//! (spec `docs/specs/09-app-password.md` section 11), the three `scan_*` commands
//! (spec `docs/specs/04-scan.md` section 10) and the three `trash_*` commands (spec
//! `docs/specs/07-trash.md` section 11.1).
//!
//! Each command is `async`. The data commands run the model on `spawn_blocking`: a synchronous command
//! would run on the main thread and freeze the window for the length of a pass. The account commands
//! are futures run as their own task on Tauri's runtime (the engine puts its keyring and SQLite calls on
//! `spawn_blocking` itself). A failing command rejects with the serialized [`BackendError`]
//! (`{ code, message, details }`).
//!
//! JavaScript argument keys (Tauri maps `snake_case` parameters to `camelCase`): `account_login_start`
//! takes `{ request: { email } }`, `account_folders` and `account_logout` take `{ accountId }`,
//! `account_login_app_password` takes `{ email, password }` (two strings) and returns a `LoginStatus`, and the
//! password is read into a `Secret` as the argument is deserialized and never echoed (spec 09 I63);
//! `account_open_app_password_page` and the others of this family take nothing. `scan_start` takes
//! `{ request: { accountId } }`; `scan_status` and `scan_cancel`
//! take nothing and all three return a `ScanStatus`. `trash_plan` and `trash_apply` take `{ request }`,
//! `trash_batches` takes `{ accountId }`; `trash_apply` returns a `ScanStatus` (progress and stop go through
//! `scan_status` and `scan_cancel`). None of them takes or returns a path, a URL or a token.

use std::future::Future;
use std::sync::Arc;

use tauri::State;
use whosmailing_bridge::{
    BackendError, BackendInfo, ConnectedAccount, FolderList, InitConfig, LevelResult, LoginRequest,
    LoginStatus, LogoutResult, NodeDetail, PathStep, Query, ScanRequest, ScanStatus,
    TrashApplyRequest, TrashBatchView, TrashPlan, TrashPlanRequest,
};
use whosmailing_engine::MoveConfirmer;

use crate::accounts;
use crate::confirm::{CURRENT_PLATFORM, NativeConfirmer};
use crate::core::{self, AppState};
use crate::error;
use crate::scan;
use crate::trash;

/// Runs `f` off the main thread. A task that does not return becomes `internal`; every `internal`
/// error is logged.
async fn blocking<T, F>(f: F) -> Result<T, BackendError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, BackendError> + Send + 'static,
{
    let result = match tauri::async_runtime::spawn_blocking(f).await {
        Ok(r) => r,
        Err(e) => Err(error::join_failure(&e)),
    };
    if let Err(e) = &result {
        error::log_if_internal(e);
    }
    result
}

/// Runs an account future as its own task. A task that panics or is cancelled becomes `internal`
/// (the invoke promise must always settle); every `internal` error is logged.
async fn task<T, F>(fut: F) -> Result<T, BackendError>
where
    T: Send + 'static,
    F: Future<Output = Result<T, BackendError>> + Send + 'static,
{
    let result = match tauri::async_runtime::spawn(fut).await {
        Ok(r) => r,
        Err(e) => Err(error::join_failure(&e)),
    };
    if let Err(e) = &result {
        error::log_if_internal(e);
    }
    result
}

/// `backend_init`: loads the data (demo, contract or the database chosen by the shell).
#[tauri::command]
pub async fn backend_init(
    state: State<'_, Arc<AppState>>,
    config: InitConfig,
) -> Result<BackendInfo, BackendError> {
    let state = Arc::clone(state.inner());
    blocking(move || core::init(&state, config)).await
}

/// `backend_query_level`: one level of the drill-down.
#[tauri::command]
pub async fn backend_query_level(
    state: State<'_, Arc<AppState>>,
    query: Query,
) -> Result<LevelResult, BackendError> {
    let state = Arc::clone(state.inner());
    blocking(move || core::query_level(&state, &query)).await
}

/// `backend_node_detail`: detail of one node.
#[tauri::command]
pub async fn backend_node_detail(
    state: State<'_, Arc<AppState>>,
    query: Query,
    node: PathStep,
) -> Result<NodeDetail, BackendError> {
    let state = Arc::clone(state.inner());
    blocking(move || core::node_detail(&state, &query, &node)).await
}

/// `account_list`: the accounts of the store with the state of their credentials. Local only.
#[tauri::command]
pub async fn account_list(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<ConnectedAccount>, BackendError> {
    let state = Arc::clone(state.inner());
    task(async move { accounts::list(state.accounts()).await }).await
}

/// `account_login_start`: starts the OAuth login and opens the system browser from Rust. Returns the
/// snapshot at the browser step.
#[tauri::command]
pub async fn account_login_start(
    state: State<'_, Arc<AppState>>,
    request: LoginRequest,
) -> Result<LoginStatus, BackendError> {
    let state = Arc::clone(state.inner());
    task(async move { accounts::login_start(state.accounts(), request).await }).await
}

/// `account_login_app_password`: starts a login with a Google app password. Returns the snapshot
/// (`checkingMailbox`); the UI then polls `account_login_status` and may call `account_login_cancel`.
///
/// The password is a [`accounts::PasswordArg`]: a `Secret` from the first moment, validated before anything else,
/// never formatted and never in an error (spec 09 D7, I63).
#[tauri::command]
pub async fn account_login_app_password(
    state: State<'_, Arc<AppState>>,
    email: String,
    password: accounts::PasswordArg,
) -> Result<LoginStatus, BackendError> {
    let state = Arc::clone(state.inner());
    task(async move { accounts::login_app_password(state.accounts(), email, password).await }).await
}

/// `account_open_app_password_page`: opens Google's app-passwords page in the browser from Rust. Takes no
/// argument; the URL is a constant of the network crate (spec 09 D8, I71).
#[tauri::command]
pub async fn account_open_app_password_page(
    state: State<'_, Arc<AppState>>,
) -> Result<(), BackendError> {
    let state = Arc::clone(state.inner());
    task(async move { accounts::open_app_password_page(state.accounts()).await }).await
}

/// `account_login_status`: a snapshot of the one login (the UI polls it).
#[tauri::command]
pub async fn account_login_status(
    state: State<'_, Arc<AppState>>,
) -> Result<LoginStatus, BackendError> {
    let state = Arc::clone(state.inner());
    task(async move { Ok(accounts::login_status(state.accounts())) }).await
}

/// `account_login_cancel`: cancels the running login and returns its new state.
#[tauri::command]
pub async fn account_login_cancel(
    state: State<'_, Arc<AppState>>,
) -> Result<LoginStatus, BackendError> {
    let state = Arc::clone(state.inner());
    task(async move { Ok(accounts::login_cancel(state.accounts()).await) }).await
}

/// `account_folders`: connects to IMAP, lists the mailboxes, logs out.
#[tauri::command]
pub async fn account_folders(
    state: State<'_, Arc<AppState>>,
    account_id: u32,
) -> Result<FolderList, BackendError> {
    let state = Arc::clone(state.inner());
    task(async move { accounts::folders(state.accounts(), account_id).await }).await
}

/// `account_logout`: revokes the grant and deletes the credentials of this computer.
#[tauri::command]
pub async fn account_logout(
    state: State<'_, Arc<AppState>>,
    account_id: u32,
) -> Result<LogoutResult, BackendError> {
    let state = Arc::clone(state.inner());
    task(async move { accounts::logout(state.accounts(), account_id).await }).await
}

/// `scan_start`: starts the read-only scan of one account with the default options. Returns the snapshot once
/// the start sequence is done (phase `scanning`), or rejects with `scanBusy`, `scanRefused`, `busy` or an
/// authentication, network or store code.
#[tauri::command]
pub async fn scan_start(
    state: State<'_, Arc<AppState>>,
    request: ScanRequest,
) -> Result<ScanStatus, BackendError> {
    let state = Arc::clone(state.inner());
    task(async move { scan::start(state.accounts(), state.scan(), request).await }).await
}

/// `scan_status`: the snapshot of the latest scan of this process (`idle` when none). The UI polls it.
#[tauri::command]
pub async fn scan_status(state: State<'_, Arc<AppState>>) -> Result<ScanStatus, BackendError> {
    let state = Arc::clone(state.inner());
    task(async move { Ok(scan::status(state.scan())) }).await
}

/// `scan_cancel`: asks the running scan to stop cleanly and returns the snapshot.
#[tauri::command]
pub async fn scan_cancel(state: State<'_, Arc<AppState>>) -> Result<ScanStatus, BackendError> {
    let state = Arc::clone(state.inner());
    task(async move { Ok(scan::cancel(state.scan())) }).await
}

/// `trash_plan`: freezes the node of the current view into a draft batch with the default protections (starred
/// mail left out, 100,000 messages at most) and returns the plan. Local: nothing is sent to Gmail. Rejects with
/// `scanBusy`, `trashRefused` or a store code.
#[tauri::command]
pub async fn trash_plan(
    state: State<'_, Arc<AppState>>,
    request: TrashPlanRequest,
) -> Result<TrashPlan, BackendError> {
    let state = Arc::clone(state.inner());
    task(async move { trash::plan_on(CURRENT_PLATFORM, state.accounts(), request).await }).await
}

/// `trash_batches`: the batches of one account, newest first. Local, read-only.
#[tauri::command]
pub async fn trash_batches(
    state: State<'_, Arc<AppState>>,
    account_id: u32,
) -> Result<Vec<TrashBatchView>, BackendError> {
    let state = Arc::clone(state.inner());
    task(async move { trash::batches_on(CURRENT_PLATFORM, state.accounts(), account_id).await })
        .await
}

/// `trash_apply`: starts the run of one batch (a dry run without a confirm code, the move with one) and returns
/// the snapshot once the start sequence is done. The request is validated before the engine is built; progress and
/// stop go through `scan_status` and `scan_cancel`. A real move waits for the native confirmation window (spec 07
/// D20): the page sees the stage `awaitingConfirmation` and, if the user declines, `stopped` / `cancelled`.
#[tauri::command]
pub async fn trash_apply(
    state: State<'_, Arc<AppState>>,
    confirmer: State<'_, Arc<NativeConfirmer>>,
    request: TrashApplyRequest,
) -> Result<ScanStatus, BackendError> {
    let state = Arc::clone(state.inner());
    // The confirmer is managed state built in `run()`: the page can name neither it nor its text (I44). It only
    // picks, from the closed list of the request, the language of the texts compiled into the binary (spec 12 D7).
    let confirmer: Arc<dyn MoveConfirmer> = Arc::new(confirmer.in_language(request.language));
    task(async move {
        trash::apply_on(
            CURRENT_PLATFORM,
            state.accounts(),
            state.scan(),
            request,
            confirmer,
        )
        .await
    })
    .await
}
