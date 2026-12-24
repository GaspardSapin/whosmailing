# whosmailing-app (app/src-tauri)

## Purpose
The desktop shell of WhosMailing, a Tauri 2 application (spec `docs/specs/02-ui.md` (working notes, not published)
sections 4.1 and 5.3, and `docs/specs/03-auth-imap.md` section 10). It serves
the webview, owns a `Session` of the bridge and exposes seventeen commands: three read-only data commands
(`backend_init`, `backend_query_level`, `backend_node_detail`) and six account commands for step 3
(`account_list`, `account_login_start`, `account_login_status`, `account_login_cancel`, `account_folders`,
`account_logout`), plus the two app-password commands of step 9 (spec 09 D7, D8, section 11):
`account_login_app_password({ email, password })`, which returns the `LoginStatus` of a login that goes straight to
`checkingMailbox` (the same slot, `authBusy`, `account_login_status` and `account_login_cancel` as the OAuth login), and
`account_open_app_password_page()`, which opens Google's page from Rust and answers `busy` when called again within 2 s.
The password argument is the shell's `PasswordArg`: it is read into a `Secret` as the argument is deserialized, only a
string is accepted, any other JSON type gives a fixed error that never repeats the value, and `AppPassword::from_secret`
validates it (64 bytes, 16 letters) before the engine is touched. The database path comes from the shell (`--db`, `WHOSMAILING_DB`), never from JavaScript. Kept out of `make ci` (a cold Tauri build takes minutes, Linux
needs GTK packages): it has `make app-lint`, `make app-test`, `make app-build`.

**Layout.** `core.rs` (Tauri-agnostic: `AppState`, source resolution, model loading) is what the three
commands call; `commands.rs` holds the `async` wrappers (`spawn_blocking`, so the main thread never runs the
model); `accounts.rs` (Tauri-agnostic) holds the bodies of the six account commands over `whosmailing-engine`
(the one production site of `EngineConfig::production`, invariant I5); `error.rs` maps `StoreError` to the wire error (`Timeout` is `timeout`, never `corrupt`); `lockdown.rs`
creates the one window with `on_navigation` and `on_new_window` handlers. The data source is chosen by the shell
(`channel.rs` first decides the direct or the Microsoft Store version; the Store one ignores `--db` and `WHOSMAILING_DB`
and uses its own folders and keyring service). Direct:
`--db <path>`, else `WHOSMAILING_DB`, else the demo (`WHOSMAILING_DEMO_COUNT` for its size); a database is opened with
`Store::open_read_only`: the database bytes never change and nothing is created except SQLite's own `-wal` and
`-shm` side files (decision S2-Q1, checked by `tests/qa/qa_shell.rs`). The webview picks only `auto`, `demo` or
`contract`, never a path.

**Accounts (step 3).** The engine is built lazily, on the first `account_*` command, from the same database path
(`--db`, `WHOSMAILING_DB`, else the default database of `Places`, `channel.rs`), on Google's endpoints and the OS keyring. Neither the shell nor
its tests enable `fake-endpoints` (the tests drive `accounts.rs` through the `AccountsEngine` trait with an in-process
fake engine), so the app cannot be pointed at another server; `make check-net` checks the release graph. The system browser is opened by the engine, from Rust (`BrowserMode::Require`): the webview never
receives a token, an authorization URL or a path, and its capability has no `core:*`, event or opener permission.
The UI polls `account_login_status` every 500 ms instead of listening to events. JavaScript argument keys:
`account_login_start({ request: { email } })`, `account_folders({ accountId })`, `account_logout({ accountId })`; step 4 (spec 04 section 10) adds `scan_start({ request: { accountId } })`, `scan_status()` and `scan_cancel()`, each returning a `ScanStatus` (the UI polls `scan_status`), and `backend_init({ config: { source: "account", ... } })` serving the live model of a scan of this process or else the shell's database read-only (`scan.rs`, over the `ScanEngine` trait and an in-process fake engine in the tests);
the other three take none. Errors reject with the serialized `BackendError`, as for the data commands.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `Cargo.toml` | manifest | package `whosmailing-app`; depends on the bridge (feature `parallel`), model, store, `directories` and `tauri` (default features off) |
| `build.rs` | build script | declares the seventeen commands in the app manifest so the Tauri ACL is enforced |
| `tauri.conf.json` | config | `devUrl` `http://127.0.0.1:5173` (the Vite server binds 127.0.0.1); window 1316x804 with `dragDropEnabled: false` and `create: false` (the window is built in `lockdown.rs`); strict CSP (`default-src 'none'`, `connect-src ipc:`), `freezePrototype`, asset protocol off, `bundle` for `make dist` (spec 08 5.1: NSIS per user, no WebView2 download, no updater, no resources, no signing keys; `make app-build` still passes `--no-bundle`) |
| `capabilities/` | ACL | one capability for the window `main`: the three `allow-backend-*`, the eight `allow-account-*`, the three `allow-scan-*` and the three `allow-trash-*` permissions (seventeen), nothing else |
| `permissions/autogenerated/` | ACL | written by `tauri-build` from `build.rs` (committed so a change of the command set shows in review) |
| `icons/` | assets | placeholder icons, to be replaced before step 8 |
| `src/` | source | [`src/`](src/README.md): `main.rs`, `lib.rs`, `core.rs`, `accounts.rs`, `scan.rs`, `trash.rs`, `commands.rs`, `error.rs`, `lockdown.rs` |
| `tests/` | tests | [`tests/`](tests/README.md): `commands.rs`, `accounts.rs`, `scan.rs`, `capabilities.rs`, `qa_shell.rs`, `qa_trash.rs` |
| `gen/` | build output | schemas generated by `tauri-build`; git-ignored |

## Entry points
- `src/main.rs` calls `whosmailing_app::run()` (`src/lib.rs`).
- `whosmailing_app::core::{init, query_level, node_detail}` and `whosmailing_app::accounts::{list, login_start, login_app_password, open_app_password_page, login_status, login_cancel, folders, logout, PasswordArg}` for the tests.

## Dependencies
- Internal: `whosmailing-bridge`, `whosmailing-model`, `whosmailing-store`, `whosmailing-engine` (accounts), `whosmailing-auth` (`AppPassword`) and `whosmailing-net` (`Secret`), both since step 9.
- External: `tauri` 2.13.0, `tauri-build` 2.8.0 and `tokio` (timer of the cancel wait; already in the tree through Tauri) ([`../../DEPENDANCE.md`](../../DEPENDANCE.md)). Platform needs: Windows 11 has WebView2 and needs the MSVC Build Tools; Linux needs `libwebkit2gtk-4.1-dev` and the GTK 3 development packages ([`../../IMPORT.md`](../../IMPORT.md)).
- The npm side (`../package.json`) provides the `tauri` command (`@tauri-apps/cli`) and the frontend build (`npm run build:tauri`).

## Tests / usage
```sh
cargo build -p whosmailing-app     # debug build (embeds no frontend: tauri.conf.json devUrl)
cargo test -p whosmailing-app      # core, accounts over a fake engine, capabilities, error mapping, lock-down predicate, golden reproduction, real database
make app-lint                   # clippy, warnings are errors
make app-test                   # cargo test -p whosmailing-app
make run                        # tauri dev (opens the window; needs `make ui-install`)
make app-build                  # release executable, no installer: target/release/whosmailing-app.exe on Windows (built, not launched)
```

## Native confirmation window (spec 07 D20, I44)

`src/confirm.rs` holds `NativeConfirmer`, the shell's only `MoveConfirmer` and the only file that names `rfd` 0.18.0.
`trash_apply` takes it from managed state (built once in `run()`), so every real move waits for a modal operating
system window parented to `main`: the first button ("cancel") is the default, only a click on the second is a yes, and
everything else (close box, Esc, no window, a second request while one is open, 10 minutes, an error) is a refusal.
The text comes from the engine's `ConfirmFacts` and `locale/<code>.json` (`fr`, `en`), never from the page: `TrashApplyRequest.language` (a closed enum, spec 12) picks the
file, and `NativeConfirmer::in_language` builds the confirmer of that one run over the shared gate and cool-down. No command, permission or
plugin is added (seventeen permissions since step 9). `examples/confirm_window.rs` shows the window by hand (`--language en`); `ApplyOptions::default()`
makes the engine refuse a batch that does not protect starred mail (`unprotectedPlan`, dry run included).
Tests: `tests/confirm.rs`, the unit tests of `src/confirm.rs`, `tests/qa/qa_trash.rs`.
Platform gate (spec 08 D5): `confirm::NATIVE_CONFIRM_VERIFIED_PLATFORMS` is `["windows"]`. `trash::plan_on` sets `nativeConfirm` from it, and `trash::apply_on` refuses a move (a confirm code) elsewhere with `trashRefused` / `unsupportedPlatform` before the engine is built; a dry run works everywhere. Linux: rfd's GTK 3 async dialog does not return the custom button, so a yes cannot be read there; a stock-button variant is written down behind `cfg(any())` in `src/confirm.rs`, never compiled, until someone has run `confirm_window` on a Linux desktop. A platform is added only by a commit that quotes that run.

The window names the account and, when the batch holds sent mail, says how many (S7-9); a yes under 1 s after the window
appears is a refusal (`MIN_DISPLAY`), and after any window that did not end in a yes (refusal, timeout, abort, a window that could not be shown) no window opens for 3 s (`COOLDOWN`), counted from the moment it really closes: one cool-down for the whole process, not per account (S7-10, S7-11).

## The browser engine stays quiet (spec 08 I47)
On Windows the webview is WebView2 (Chromium), which by default contacts Microsoft by itself (configuration, component
updates, error reporting, proxy auto-detection: seen in a Chromium net log of the packaged app). `src/lockdown.rs`
passes `WEBVIEW2_BROWSER_ARGS` to the one window builder (`additional_browser_args`):

`--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --disable-background-networking --disable-component-update --disable-domain-reliability --no-pings --no-proxy-server --webrtc-ip-handling-policy=disable_non_proxied_udp --host-resolver-rules="MAP * ~NOTFOUND , EXCLUDE localhost , EXCLUDE *.localhost , EXCLUDE 127.0.0.1"`

The WebRTC flag closes a hole the CSP and the resolver rule do not cover (WebRTC sends UDP by itself). The first attempt, `--force-webrtc-ip-handling-policy`, is a name that appears in no WebView2 binary and so did nothing; the auditor's earlier probe ran without any WebRTC flag. The shipped flag is measured by `examples/webrtc_probe.rs` (Windows, run by hand: `cargo run -p whosmailing-app --example webrtc_probe`, `--all` adds a variant that removes `RTCPeerConnection` with an initialization script): a real WebView2 window on an isolated profile loads a loopback page that creates an `RTCPeerConnection` limited to one TURN server at `127.0.0.2` over UDP (relay policy, no STUN, nothing off loopback) while a UDP socket there counts datagrams for 8 s. Run on 2026-12-22 (the WebView2 of December 2026), twice: **without** the flag (positive control) 10 datagrams, the page reached `gathering`; **with the shipped arguments** 0 datagrams, the page reached `gathering=complete`; with the removal script 0 (`RTCPeerConnection` undefined). Proven: on that runtime, with a relay-only configuration towards a loopback TURN server, the flag stops the UDP. Not proven: other ICE configurations (host or server-reflexive candidates, TCP relays), other WebView2 versions, and that no other transport leaves. The first flag is wry's own default, which this call replaces. The last one maps every host except loopback to "not
found", so a flag a future WebView2 ignores still reaches no host; the app origin (`tauri.localhost`, `ipc.localhost`)
and the dev server on `127.0.0.1:5173` are excluded from it. The page never needs a host: sign-in opens the system
browser, IMAP and OAuth run in Rust. Any other window or webview must be built through `lockdown::apply_browser_args`
(`tests/lockdown_browser.rs` scans the sources and the configuration). Limits: Windows only (WebKitGTK and WKWebView
were never observed); the environment variable `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` lets the local user add flags;
crash dumps: WebView2 may upload them to Microsoft depending on the Windows diagnostic setting, and the setting that stops it (`IsCustomCrashReportingEnabled`) cannot be set through wry without `unsafe` COM code and two new direct dependencies, so it is not set (documented risk, not mitigated). Measured on the packaged app on 2026-12-22 (the WebView2 of December 2026): the `crashpad-handler` process does start, its command line has no `--url` upload address, and neither `--disable-breakpad` nor `--disable-crash-reporter` changes that or stops it, so an upload looks unlikely but is not disproven; Windows' own error reporting is not covered; the evidence is the net log of one run, repeated on a real build by the orchestrator and by `smoke_dist.py`.
