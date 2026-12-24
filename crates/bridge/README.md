# whosmailing-bridge

## Purpose
The contract between the Rust core and the UI of step 2 (spec
`docs/specs/02-ui.md` (working notes, not published) sections 3 and 5): the wire DTOs (camelCase JSON), the
`Session` that wraps a `Model`, the display enrichment (suspicious host, impersonation, sanitizing), the
error codes and `dispatch`, shared by the two backends `crates/wasm` (browser) and `app/src-tauri`
(desktop). Pure and wasm-compatible: no filesystem, no threads, no `std::time::Instant` on wasm32.

Since step 3 it also holds the **account DTOs** (`src/account.rs`, spec `docs/specs/03-auth-imap.md`
section 8.1): `ConnectedAccount`, `LoginRequest`, `LoginStatus`, `FolderList`, `ExamineView`, `TokenStatusView`,
`LogoutResult` and their enums. They are plain serde data and **no field holds a token, an authorization URL, a client
secret or a path** (invariant I9). `whosmailing-engine` builds them, the CLI prints them as `--json` and the six
`account_*` commands of the Tauri shell return them; `dispatch` and `Session` do not use them. Sixteen account error
codes were appended to `ERROR_CODES`, followed by the frontend-only `backendUnavailable` and `desktopOnly`.

Since step 4 it holds the **scan DTOs** (`src/scan.rs`, spec `docs/specs/04-scan.md`
section 8.1): `ScanStatus`, `ScanPhase`, `ScanStopReason`, `ScanSummary`, `ScanReport`, `ScanRequest` (step 5 added `ScanKind`, `SyncStage`, `SyncStatus`, `ScanStatus.{kind, sync, revision}` and `ScanSummary.lastSyncAt`, spec 05 section 9; step 6 added `ScanKind::Attachments`, `AttachmentsStatus`, `ScanRunRequest`, `ScanRequest.run` (default `auto`, a closed enum), `ScanStatus.attachments` and `ScanSummary.attachmentsDoneAt`, spec 06 section 10; no golden changes) (numbers and enums
only, no float, no path, mailbox name or server text: I12, I16). `ConnectedAccount` gained `scan: ScanSummary | null`,
`InitSource` gained `account` (the wasm engine answers `unsupported`), `ERROR_CODES` gained `scanBusy` and `scanRefused`
(before `backendUnavailable`) and `BackendError::with_text_detail` carries the `reason` of a refusal. `src/live.rs` (not
built on wasm32) holds the `Queryable` trait (`Session` and `LiveSession` implement it) and `LiveSession`, which answers
queries over the `Arc<RwLock<Model>>` that a running scan keeps growing.

Why a crate of its own: the wire has its own DTOs (display fields, `ts-rs` derives) so the frozen step-1
`whosmailing-model` API is not touched, and the two glue crates cannot drift apart.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `Cargo.toml` | manifest | features `parallel` (forwards to `whosmailing-model/parallel`, enabled by the Tauri shell only) and `ts` (optional `ts-rs`, used only by `make types`); no default feature; `serde_json` with `float_roundtrip` |
| `src/` | source | crate source, see its README |
| `tests/` | tests | golden contract test, properties, TypeScript export, error-code parity, see its README |

## Entry points
- `Session::from_config(&InitConfig, Mode)` / `Session::from_model(...)`, then `query_level`, `node_detail`.
- `dispatch(Option<&Session>, op, payload) -> String` (JSON envelope), `init` / `init_with`, `normalize_response`.
- `ERROR_CODES`, `BackendError`, `VERSION`.
- The account DTOs (`account.rs`) and the scan DTOs (`scan.rs`), re-exported at the crate root.
- `Queryable`, `LiveSession::new(model, source, accounts, mode)` (native only).

## Dependencies
- Internal: `whosmailing-model` (`default-features = false`), `whosmailing-headers`.
- External: `serde`, `serde_json`, `ts-rs` (optional), `proptest` (dev); versions in [`../../DEPENDANCE.md`](../../DEPENDANCE.md), usage in [`../../IMPORT.md`](../../IMPORT.md).
- Used by: `crates/wasm`, `app/src-tauri`, and, for the account DTOs, `crates/engine` and `crates/cli`.

## Tests / usage
```sh
cargo test -p whosmailing-bridge                                      # unit, golden, properties, error-code parity
UPDATE_GOLDEN=1 cargo test -p whosmailing-bridge --test golden        # rewrite tests/golden/<group>.json (review the diff!)
cargo clippy -p whosmailing-bridge --all-targets -- -D warnings
make wasm                                                          # also builds it for wasm32-unknown-unknown
make types                                                         # regenerate app/src/backend/generated
make types-check                                                   # fail when the committed TypeScript differs
```
