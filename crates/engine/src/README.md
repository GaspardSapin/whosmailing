# `crates/engine/src`

Source of `whosmailing-engine` (spec `docs/specs/03-auth-imap.md` (working notes, not published) section 7).
Crate-level `deny(clippy::unwrap_used, expect_used, panic, indexing_slicing)` outside tests (invariant I8).
Blocking calls (the keyring, SQLite, the browser) run in `spawn_blocking`.

## Contents
| File | Contents |
|---|---|
| `lib.rs` | crate docs, `Engine` (`new`, `start_login`, `login_status`, `cancel_login`, `accounts`, `folders`, `examine`, `token_status`, `logout`), the shared state (lazy `TokenProvider`, the one login slot), the `spawn_blocking` helpers |
| `config.rs` | `EngineConfig` (`production`, `fake` under feature `fake-endpoints`), `FakeConnection::from_file` (loopback only, parses the fake's `ConnectionInfo`) |
| `accounts.rs` | `AccountRef`; the registry over the store: list (Google mark only), resolve an id or address, credential state, record an account |
| `login.rs` | `LoginOptions`, `BrowserMode`, `LoginHandle`, the state machine and its rollback (revoke the grant on any failure after the exchange, delete the entry when the store write fails) |
| `folders.rs` | `MailboxTarget`; the IMAP connection (through the credential seam); `folders` |
| `credentials.rs` | step 9, the one credential seam (spec 09 D5, I66, I68): the method of an address, the stored credential read back and re-parsed, `acquire` / `authenticate` (one retry for an OAuth token, none for an app password), `refused` (what a mid-session refusal means), the per-account `AppPasswordGate` (`Unknown` serializes connections, `Good` is concurrent, `Rejected` fails with no packet), `credential_state_for`; `tests/credential_seam_scan.rs` keeps it the only place |
| `login_password.rs` | step 9, the app-password login: check (`AUTHENTICATE PLAIN`, `LIST`, `LOGOUT`), keyring write, account row and method mark, then the old credential of a method switch; each step undone if a later one fails |
| `examine.rs` | `examine`: the target is resolved against `LIST`, an unlisted name is never sent |
| `logout.rs` | revoke (OAuth only), then delete the credentials of the account's method whatever the outcome; the row stays |
| `scan/` | step 4: `start_scan`, `ScanOptions`, `ScanHandle`, `ScanProblem`, the start sequence, workers, writer thread and the pure parts `plan`, `queue`, `throttle`, `quota`, `row`, `progress`, `summary`; see its README |
| `attachments/` | step 6: the attachments pass (pure `decide`, `plan`, `policy`; `prepare`, `worker`, `apply`) (`RunMode::Attachments`); see its README |
| `trash/` | step 7: the Trash move (plan, dry run, move to Trash): `Engine::{trash_plan, trash_batches, trash_apply}`, the pure decisions, the verification, the write connection, observation and local removal; see its README |
| `sync/` | step 5: the decision, the pure parts (`windows`, `diff`, `update`) and the stages (`conn`, `changes`, `deletions`, `recover`, `run_stages`); see its README |
| `live_model.rs` | step 5, D14: `LiveModelCache` and `Fingerprint`, the rule that reuses the live model of the last run (reused by `scan/start.rs`, stored by the driver after the last write) |
| `status.rs` | `token_status`: one forced refresh, no IMAP (OAuth); one gated authentication for an app password, never Google's token endpoint |
| `view.rs` | domain types to bridge DTOs, `sanitize_clip` on every server string |
| `error.rs` | `EngineError` (+ `code()`, `to_backend_error()`; `Scan(ScanProblem)` and `DatabaseBusy` since step 4), the step-2 store-error table |

## Entry points
- `lib.rs`.

## Dependencies
See [`../README.md`](../README.md).

## Tests / usage
Unit tests sit in each file (`cargo test -p whosmailing-engine --lib`).
