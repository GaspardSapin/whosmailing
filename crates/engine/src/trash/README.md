# `crates/engine/src/trash`

The Trash move run of step 7 (spec `docs/specs/07-trash.md` (working notes, not published) section 8): a **local**
plan that freezes the user's selection into a `Draft` batch, a **dry run** that verifies it against Gmail on a read-only
connection, and, with the confirm code, the move of the verified mail to Gmail Trash (`UID MOVE` only, never an
`EXPUNGE`). It runs in the scan slot (`ScanKind::Trash`), under `<db>.lock`, with the step-4 throttle and cancel.
Same `deny(unwrap, expect, panic, indexing)` rules as the rest of the crate.

**State: complete for the engine (waves 1 and 2).** `Engine::trash_plan`, `trash_batches` and `trash_apply`
exist; the run is tested against the fake in `tests/trash/`.

## Contents
| File | Contents |
|---|---|
| `mod.rs` | `PlanOptions`, `ApplyOptions` (with their `Default`s), `MAX_BATCH_MESSAGES` (100,000), `DEFAULT_MOVE_CHUNK` (500), `DEFAULT_RECONNECTS` (3), `SAMPLE_ROWS`, `Engine::trash_apply` |
| `api.rs` | `Engine::trash_plan` (local: select the node's rows under one read lock, `freeze`, the rule record with its digest, one store transaction) and `Engine::trash_batches` |
| `problem.rs` | `TrashProblem` (`Copy`, static text): `code()` (`scanBusy`, `busy`, `trashRefused`, `imapProtocol`, `internal`) and `refusal_reason()`; carried by `EngineError::Trash` |
| `decide.rs` | pure `decide_plan` and `decide_apply` (the tables of spec 07 section 8.2, row by row in the module documentation): `PlanDecision`, `ApplyDecision` (`DryRun`, `Move { from }`, `Refuse`), `MoveFrom`, `BatchFacts` |
| `plan.rs` | pure `freeze`: rows to items ascending by UID, the D10 exclusions (counted once each, plus rows with an unknown `X-GM-MSGID`), the cap, the ten-largest sample |
| `run.rs` | the start sequence (`<db>.lock`, decision, model, read connection) and the driver task: resume, verify, confirm, the move loop, the end (batch state, outcome, cache, report) |
| `conn.rs` | `Link`: the read-only connection (`MOVE` capability, `\All` and `\Trash` roles, `EXAMINE`, `UIDVALIDITY`), the throttle backoff, the reconnect budget, `Stop` |
| `verify.rs` | pure `classify` (`Verified`, `Gone`, `Protected`, `Mismatch`), `fetch_ids` (the one `uid_fetch_ids` call, with its retries) and `verify_items` |
| `observe.rs` | the outcome of a move by read-only observation (absent from All Mail: moved), never by the `MOVE` answer; `settle` = `NOOP` then up to four rounds, the later ones on new read-only connections after waits of 1, 3 and 6 s (`ObservePolicy`, a test knob in `ApplyOptions`), a UID absent in any round is moved, never a second `MOVE`; `observe` = one fetch (the resume path, on the run's own fresh connection) (spec 07 5.4, D8, D15) |
| `confirm.rs` | the confirmation seam (spec 8.5): `MoveConfirmer`, `ConfirmFacts` (built by the engine from the run's own list and the digest-bound record), `CliConfirm`, `ScriptedConfirmer` (behind `fake-endpoints`) |
| `mover.rs` | the write connection (`TrashMoveSession`) and the `MoveAuthorization`: the only file that names them |
| `remove.rs` | local removal of an observed slice: `trash_move_apply_moved` (one transaction), model tombstones, compaction, revision |
| `progress.rs` | `TrashCounters` (atomics) behind `ScanStatus.trash` and the terminal `outcome` |

## Entry points
`Engine::trash_plan` (local), `Engine::trash_batches` (local), `Engine::trash_apply` (the run, a `ScanHandle`).

## Rules
- `mover.rs` is the only non-test file of the project outside `crates/imap` that names `TrashMoveSession` or
  `MoveAuthorization::new`; `uid_fetch_ids` is called only from `verify.rs` and `observe.rs` (`make check-net`, check 7).
- No connection exists before the batch is confirmed and verified (invariant I37).

## Dependencies
`whosmailing-imap`, `whosmailing-store`, `whosmailing-model`, `whosmailing-bridge` (the DTOs and `TrashRuleRecord`), the parent
crate's `scan` module. No new external dependency.

## Tests / usage
`cargo test -p whosmailing-engine --lib trash` (the pure parts) and `cargo test -p whosmailing-engine --test trash` (`tests/trash/`, the run against the fake).
