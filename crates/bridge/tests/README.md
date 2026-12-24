# `crates/bridge/tests`

## Purpose
Black-box tests of `whosmailing-bridge` written from the spec (`docs/specs/02-ui.md` sections 13.2 and 13.5).

## Contents
| Entry | Purpose |
|---|---|
| `golden.rs` | runs every case of `golden/cases.json` through `dispatch` / `init` on the contract `Session` and compares with `golden/<group>.json` (one object per group, case name to response); `UPDATE_GOLDEN=1` rewrites; checks that no golden file is orphaned |
| `golden/` | the golden set (see its README); also read by `app/src/backend/contract.headless.test.ts` and `app/src-tauri/tests/commands.rs` |
| `props.rs` | proptest: sanitized text has no invisible char, `clip` bounds, `dispatch` never panics on arbitrary text or mutated queries |
| `error_codes.rs` | `ERROR_CODES` equals the list in `app/src/backend/backend.ts` (account codes included) |
| `qa_step2.rs` | QA of step 2: a hand-built model with hand-computed filters, axes, sorts, Others, detail; wire edge cases; hostile text; generated queries with invariants; the cross-layer digest |
| `ts_export.rs` | feature `ts`: exports the root types with their dependencies (`make types`), the account DTOs of step 3 and the scan DTOs of step 4 included |

## Entry points
- `cargo test -p whosmailing-bridge`.

## Dependencies
`whosmailing-bridge`, `proptest`, `serde_json`; `ts-rs` for `ts_export.rs`.

## Tests / usage
```sh
cargo test -p whosmailing-bridge
cargo test -p whosmailing-bridge --features ts export_bindings   # what `make types` runs (with TS_RS_EXPORT_DIR)
```
