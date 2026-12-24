# `crates/bridge/src`

Source of `whosmailing-bridge` (spec `docs/specs/02-ui.md` (working notes, not published) sections 2, 3 and 5).

## Contents
| File | Contents |
|---|---|
| `lib.rs` | crate docs, re-exports, `VERSION` |
| `account.rs` | step 3 account DTOs (`SpecialUse`, `FolderView`, `FolderList`, `CredentialState` (`present`, `missing`, `rejected`), `AccountMethod` (`oauth`, `appPassword`), `ConnectedAccount` (with `method`), `LoginPhase`, `LoginRequest`, `LoginStatus`, `LogoutResult`, `ExamineView`, `TokenStatusReason`, `TokenStatusView`): serde camelCase, `ts-rs` derives behind feature `ts`, `Option` always serialized, no token, URL, secret or path field (I9); built by `whosmailing-engine`, not by `Session` |
| `dto.rs` | the wire types (`Query`, `NodeView`, `LevelResult`, `NodeDetail`, `BackendInfo`, ...): serde camelCase, `ts-rs` derives behind feature `ts`, `Option` always serialized |
| `source.rs` | `InitConfig`, `InitSource` (`auto`, `demo`, `contract`, `account`), `SourceInfo`, `AccountInfo`; demo parameter validation (count `1..=5_000_000`, seed decimal or `0x` hex); the palette read from `whosmailing_model::color` |
| `display/` | [`display/`](display/README.md): the conversions and the display enrichment, both crate-private |
| `text.rs` | `sanitize_text` (invisible/control char to U+FFFD, the one definition is `whosmailing_headers::is_invisible_or_control`), `clip` (at most N chars, ellipsis included), `sanitize_clip` (clip first, then sanitize: cost bounded by N), `take_chars` |
| `scan.rs` | step 4 scan DTOs (`ScanPhase`, `ScanStopReason`, `ScanRequest`, `ScanStatus`, `ScanSummary`, `ScanReport`): serde camelCase, `ts-rs` behind feature `ts`, integers only, `Option` always serialized, no path, mailbox name or server text (I9, I12, I16) |
| `language.rs` | spec 12: `ui_languages!` and `UiLanguage` (`fr`, `en`), the source of truth for the language codes; `TrashApplyRequest.language` is required |
| `trash.rs` | step 7 Trash move DTOs (`TrashPlanRequest`, `TrashApplyRequest` with `validate`, `TrashPlan`, `TrashRunStatus` (with the end `outcome`), `TrashVerifyReport`, `TrashSummary`, `TrashOutcome`, `TrashBatchView`), the stored `TrashRuleRecord` (`v` 2 written, `v` 1 read for display only; bounded `from_json`; the stage `awaitingConfirmation` and the summary state `declined`, spec 07 amended 2026-12-20), `TrashRefusal` (the reasons of `trashRefused`), `trash_label` and the caps; requests reject unknown fields, no path, UID, mailbox or `includeStarred` (I37, I41) |
| `live.rs` | (not on wasm32) `Queryable` (`info`, `query_level`, `node_detail`; implemented by `Session` and `LiveSession`) and `LiveSession` over `Arc<RwLock<Model>>`: a read lock around every call, a poisoned lock is `internal`, `info()` recomputes the statistics |
| `error.rs` | `BackendError` (`with_detail`, `with_text_detail`), `DetailValue`, `ERROR_CODES` (step-2 codes, the sixteen account codes of step 3, `scanBusy` and `scanRefused` of step 4, then `backendUnavailable` and `desktopOnly`), `From<QueryError>`, `from_panic` |
| `session.rs` | `Session` (`from_config`, `from_model`, `info`, `query_level`, `node_detail`; a `search` over 256 chars is `badRequest`), `Mode` lives in `dto.rs` |
| `fixture.rs` | `contract_model()`: 2,000 integer-only deterministic messages with every hostile and IDN case |
| `api.rs` | `dispatch`, `init` / `init_with`, `envelope_ok` / `envelope_err`, `normalize_response`, `NodeDetailRequest` |

## Entry points
- `lib.rs`.

## Dependencies
See [`../README.md`](../README.md).

## Tests / usage
Unit tests sit in each file (`cargo test -p whosmailing-bridge --lib`); black-box suites are in [`../tests`](../tests/README.md).
`make wasm` for the wasm32 gate.
