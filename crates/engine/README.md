# whosmailing-engine

## Purpose
The orchestration shared by the CLI and the desktop shell (spec
`docs/specs/03-auth-imap.md` (working notes, not published) section 7): the account login state machine
(with its rollback: revoke the grant when the mailbox check, the keyring write or the store write fails, delete the
keyring entry when the store write fails), folders, examine, token status and logout. It returns the DTOs of
`whosmailing-bridge` (`ConnectedAccount`, `LoginStatus`, `FolderList`, `ExamineView`, `TokenStatusView`,
`LogoutResult`), so `whosmailing ... --json` prints exactly what the UI receives; every server or database string is
sanitized and clipped on the way (`src/view.rs`). Step 3 holds the accounts module; step 4 adds `scan/` (the read-only scan of All Mail over several
connections, resume, throttling, daily budget); step 5 adds `sync/` and `live_model.rs` (the incremental sync of a complete scan: new mail, CHANGEDSINCE changes, windowed deletions, live-model reuse); step 7 adds `trash/` (plan, read-only verification, the confirmation seam `MoveConfirmer`, the move through `TrashMoveSession` with its journal and observation, local removal; spec 07).

Accounts live in the existing `accounts` table, the Google provider mark in `meta` (`account.<id>.provider`):
no schema migration. The database file is created by a successful login only.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `Cargo.toml` | manifest | feature `fake-endpoints` (test-only, forwards to `whosmailing-net` and `whosmailing-auth`, adds `FakeConnection` and `EngineConfig::fake`); a dev-dependency on the crate itself with that feature, so `cargo test` really runs the fake-endpoints tests |
| `src/` | source | crate source, see its README |
| `tests/` | tests | offline end-to-end suites against the fake Gmail, see its README |

## Entry points
- `EngineConfig::production(db_path)`, `Engine::new` (no I/O). `EngineConfig.client_file` names the OAuth client file (`None`: the default one; the Store version of the shell sets its own).
- `Engine::{start_login, login_status, cancel_login, accounts, folders, examine, token_status, logout}`;
  `LoginHandle::{status, auth_url, cancel, wait}`; `AccountRef`, `MailboxTarget`, `LoginOptions`, `BrowserMode`.
- Step 4: `Engine::{start_scan, scan_status, cancel_scan, scan_summary}` (`Engine::accounts` fills `ConnectedAccount.scan`, `logout` is `scanBusy` during a scan), `ScanOptions` (connections, restart, chunk size, daily limit, seed, `ScanTimeouts`, `ThrottlePolicy`, an injectable `unix_clock`), `ScanHandle::{status, cancel, model, wait}`, `ScanReport`, `ScanProblem`, `system_unix_secs` (`src/scan/`).
- Step 5: `ScanOptions.mode: RunMode` (`Auto`: a sync when a complete scan exists, otherwise a scan; `SyncOnly`: refuse with `scanRefused` instead of a full download), `ScanOptions.verify`; the same `start_scan` / `ScanHandle` run both kinds, `ScanStatus` carries `kind`, `revision` and `sync`, `ScanSummary` `lastSyncAt` (`src/sync/`, `src/live_model.rs`).
- `EngineError::{code, to_backend_error}` (a `StoreError` maps through the step-2 table of `app/src-tauri/src/error.rs`).

## Dependencies
- Internal: `whosmailing-net`, `whosmailing-auth`, `whosmailing-imap`, `whosmailing-store`, `whosmailing-bridge`, `whosmailing-model`, `whosmailing-headers` (step 4); dev: `whosmailing-fake-imap`.
- External: `tokio`, `tokio-util`, `url`, `thiserror`; optional (feature `fake-endpoints`): `serde`, `serde_json`; dev: `tempfile`. Versions in [`../../DEPENDANCE.md`](../../DEPENDANCE.md), usage in [`../../IMPORT.md`](../../IMPORT.md).
- Used by: `crates/cli`, `app/src-tauri`.

## Tests / usage
```sh
cargo test -p whosmailing-engine
cargo test -p whosmailing-engine --test login_e2e -- --ignored   # the 30 s timeout test
cargo clippy -p whosmailing-engine --all-targets --no-deps -- -D warnings
```
