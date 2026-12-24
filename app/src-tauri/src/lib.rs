//! WhosMailing desktop shell (Tauri 2), spec `docs/specs/02-ui.md` sections 4.1 and 5.3.
//!
//! - [`channel`]: direct or Microsoft Store version, decided before anything else, and the only default names (spec
//!   `docs/specs/10-public-release.md` section 2.3).
//! - [`core`]: the Tauri-agnostic state and the bodies of the three data commands (unit-tested, and
//!   driven by `tests/commands.rs` without a webview).
//! - [`accounts`]: the Tauri-agnostic bodies of the six `account_*` commands (spec
//!   `docs/specs/03-auth-imap.md` section 10.1) over `whosmailing-engine`; the one production site of
//!   `EngineConfig::production`.
//! - [`scan`]: the Tauri-agnostic bodies of the three `scan_*` commands and of `backend_init({source:
//!   "account"})` (spec `docs/specs/04-scan.md` section 10), over a `ScanEngine` trait.
//! - [`trash`]: the Tauri-agnostic bodies of the three `trash_*` commands (spec
//!   `docs/specs/07-trash.md` section 11.1) over a `TrashEngine` trait; a run lives in the scan slot.
//! - [`confirm`]: the native confirmation window of a real trash move (spec `docs/specs/07-trash.md`
//!   section 11.5), the only `MoveConfirmer` of the shell and the only user of `rfd`.
//! - [`error`]: `StoreError` to `BackendError` mapping (`Timeout` is `timeout`, never `corrupt`).
//! - `commands`: the fifteen `async` `#[tauri::command]` wrappers.
//! - `lockdown`: the `main` window with `on_navigation` and `on_new_window` handlers.
//!
//! The webview never picks a filesystem path: the database comes from `--db` or `WHOSMAILING_DB`.

use std::sync::Arc;

use tauri::Manager;

pub mod accounts;
pub mod channel;
mod commands;
pub mod confirm;
pub mod core;
pub mod error;
pub mod lockdown;
pub mod scan;
pub mod trash;

/// Builds and runs the application. Returns when the last window is closed.
///
/// # Panics
/// When Tauri cannot start (missing WebView2, invalid configuration): there is nothing to fall
/// back to, and the message names the cause.
///
/// The process exits with code 1, nothing opened or created, when the package marker is not valid (spec 10 I114).
pub fn run() {
    let (channel, places) = match core::detect_channel() {
        Ok(found) => found,
        Err(error) => {
            eprintln!("whosmailing: {error}");
            std::process::exit(1);
        }
    };
    let web_data = places.web_data.clone();
    let config = core::ShellConfig::from_process().for_channel(channel, places);
    let state = Arc::new(core::AppState::new(config));
    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            commands::backend_init,
            commands::backend_query_level,
            commands::backend_node_detail,
            commands::account_list,
            commands::account_login_start,
            commands::account_login_status,
            commands::account_login_cancel,
            commands::account_folders,
            commands::account_logout,
            commands::account_login_app_password,
            commands::account_open_app_password_page,
            commands::scan_start,
            commands::scan_status,
            commands::scan_cancel,
            commands::trash_plan,
            commands::trash_batches,
            commands::trash_apply,
        ])
        .setup(move |app| {
            lockdown::create_main_window(app, web_data)?;
            // The one confirmer of the process (D20, I44): managed state, so a command can take it but the page
            // cannot name it, and its `open` flag is shared by every request (one window at a time).
            let confirmer = Arc::new(confirm::NativeConfirmer::new(
                app.handle().clone(),
                confirm::MAIN_WINDOW_LABEL,
            ));
            app.manage(confirmer);
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running the WhosMailing shell");
}
