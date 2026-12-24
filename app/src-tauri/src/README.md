# `app/src-tauri/src`

Source of `whosmailing-app` (spec `docs/specs/02-ui.md` (working notes, not published) sections 4.1 and 5.3).

## Contents
| File | Contents |
|---|---|
| `main.rs` | binary entry point: hides the console on Windows release builds and calls `whosmailing_app::run()` |
| `lib.rs` | `run()`: builds the Tauri app (state, the seventeen commands, the `main` window) |
| `channel.rs` | spec 10 section 2.3: direct or Store version from the `store-package` marker next to the executable (fails closed), and the only default database, client file, web view folder and keyring service of the shell; the Store version refuses any `WEBVIEW2_USER_DATA_FOLDER` |
| `core.rs` | Tauri-agnostic: `ShellConfig` (`--db`, `WHOSMAILING_DB`, `WHOSMAILING_DEMO_COUNT`), `AppState`, `resolve_source`, `init`, `query_level`, `node_detail` (panics become `internal`) |
| `trash.rs` | Tauri-agnostic (spec 07 section 11.1): `TrashEngine` (a supertrait of `ScanEngine`: `trash_plan`, `trash_batches`, `trash_apply`; the real `Engine` is called with `PlanOptions::default()` and `ApplyOptions::default()`, so the page cannot widen a plan), `plan`, `batches`, `apply` (validates the request before the engine is built; the run goes into the scan slot, progress and stop are `scan_status` and `scan_cancel`) |
| `scan.rs` | Tauri-agnostic: `ScanEngine` (`start_scan(account, run)`; `options_of` maps `ScanRunRequest` to `ScanOptions`, only the mode) / `ScanControl` (implemented by the real `Engine` / `ScanHandle` and by the tests' fake), `ScanSlot` (the handle of the latest scan), `start`, `status`, `cancel`, `account_session` (live `LiveSession` or database read-only for `init(account)`) |
| `accounts.rs` | Tauri-agnostic: the trait `AccountsEngine` (implemented by the real `Engine` and by the tests' fake), `AccountsState` (lazy engine, latest login), `production_state` (the one call of `EngineConfig::production`), and the bodies `list`, `login_start`, `login_app_password` and `open_app_password_page` (spec 09: `PasswordArg`, a `Secret` read from the argument that never echoes a wrong type; the 2 s rule of the page command), `login_status`, `login_cancel`, `folders`, `logout`; engine errors map to the wire (a store error through `error.rs`) |
| `commands.rs` | `backend_init`, `backend_query_level`, `backend_node_detail` (core on `spawn_blocking`) the eight `account_*` commands and the three `scan_*` commands of step 4 (each future runs as its own task; a panic becomes `internal`) |
| `error.rs` | `from_store_error` (`Timeout` is `timeout` with `details.secs`, never `corrupt`), `join_failure`, `log_if_internal` |
| `lockdown.rs` | `is_allowed_navigation` and `create_main_window`: `on_navigation` allows only the app origin (and the dev URL in debug builds), `on_new_window` refuses everything |

## Entry points
- `main.rs`, then `lib.rs::run`.

## Dependencies
See [`../README.md`](../README.md). `core.rs`, `accounts.rs` and `error.rs` do not use `tauri`.

## Tests / usage
Unit tests sit next to the code (`cargo test -p whosmailing-app`); black-box tests are in [`../tests/`](../tests/README.md).

- `confirm.rs`: the native confirmation window (`NativeConfirmer`, `NativeStrings::render_text`, `answer_from`); the only; Its texts are in `locale/<code>.json`, chosen by `NativeConfirmer::in_language` from the request's `UiLanguage` (spec 12).
  `MoveConfirmer` and the only user of `rfd` in the shell (`make check-net`, check 8).
