# `crates/engine/src/scan`

The scan orchestration of step 4 (spec `docs/specs/04-scan.md` (working notes, not published) section 6): plan the UID
windows, run N read-only IMAP connections over a shuffled work queue, build rows from the fetched headers, hand complete
chunks to one writer thread that appends to the live model and persists them with their done-mark in one transaction.
Same `deny(unwrap, expect, panic, indexing)` rules as the rest of the crate (invariants I8, I11, I12).

**State:** complete. `Engine::{start_scan, scan_status, cancel_scan, scan_summary}`, `ScanOptions` (+ `ScanTimeouts` with a
`reconnect_base`, `ThrottlePolicy`, and an injectable `unix_clock` for the daily budget), `ScanHandle`, `ScanProblem`.
`dto.rs` re-exports the bridge DTOs (`ScanStatus`, `ScanSummary`, `ScanReport`, `ScanPhase`, `ScanStopReason`).

Shape of a run: `start.rs` takes `<db>.lock`, opens the database, looks at the mailbox on one control connection
(`X-GM-EXT-1`, `LIST`, refusals, `EXAMINE`), plans (reset on `restart` or a `UIDVALIDITY` change, requeue failed chunks,
tail only), loads the model with a pre-reserve, then spawns the writer thread, N workers and a driver task. Workers pop a
shuffled chunk, `UID FETCH` it, build the rows and hand the complete chunk to the writer through a bounded channel; the
writer appends to the live model (write lock) and persists the chunk (read lock). The driver decides the end (done, a clean
stop, a failure), tells the writer, joins it and only then releases the lock.

## Contents
| File | Contents |
|---|---|
| `mod.rs` | `ScanOptions`, `ScanTimeouts`, `ThrottlePolicy`, `ScanHandle`, `ScanReport`, `impl Engine` (the four scan methods), the option bounds |
| `problem.rs` | `ScanProblem` (+ `code()`, `refusal_reason()`) |
| `dto.rs` | re-exports of the bridge scan DTOs (`ScanStatus`, `ScanSummary`, `ScanReport`, `ScanPhase`, `ScanStopReason`), so that `scan --json` prints what the UI receives |
| `plan.rs` | `window_for`, `expected_messages`, `range_to_plan`, `windows`, `shuffle` (splitmix64), `random_seed`, `PlanError`, the plan constants; P12 test |
| `queue.rs` | `WorkQueue` (pop, `requeue(chunk, counted)`, `split` (bisection, step 6), `fail`, `complete`, in-flight count, failed list), `Chunk`, `Requeued`, `MAX_ATTEMPTS` = 4 |
| `throttle.rs` | `Backoff` (exponential, equal jitter, give-up after 8 rounds), `ConnectionGate` (AIMD), `Throttle` (both behind one lock), all in virtual time (`now` is an argument) |
| `quota.rs` | `DailyBudget` (90 % of the limit, 400 B per message until 200 messages, `reserve` / `release` / `credit` / `roll_day`), `Reserve`, `day_of` |
| `row.rs` | `ScanRow`, `ScanParty`, `build_row` (flags, party, UTC day, labels from one `FetchedMessage`); P2 and P3 timing test (ignored) |
| `progress.rs` | `ScanShared` (atomic counters, `status(now)`), `RateWindow` (10 s sliding mean) |
| `worker.rs` | one connection: connect + `EXAMINE` + `UIDVALIDITY` check, the chunk loop, budget reservation, throttle and gate, reconnect with backoff, recycling at 45 minutes, retirement after 5 failures in a row |
| `writer.rs` | the writer thread: row/heap/label caps, model append, `persist_chunk`, `mark_chunk_failed`, usage bytes, the final state (`last_full_scan_at` only for a complete scan), UID index, checkpoint |
| `start.rs` | the start sequence of section 6.2 and the driver task |
| `summary.rs` | `summary_of`: the `ScanSummary` of an account from the store (also used by the account list) |
| `mod.rs` | options, `RunShared` (stop reason, first failure), `ScanSlot` (latest scan of the engine), `ScanHandle`, `impl Engine` |

## Entry points
- `Engine::start_scan` -> `ScanHandle::{status, cancel, model, wait}`; `Engine::{scan_status, cancel_scan, scan_summary}`.

## Dependencies
`whosmailing-imap` (`ReadOnlySession::uid_fetch_headers`), `whosmailing-store` (`DbLock`, chunk state, `persist_chunk`),
`whosmailing-model` (the live `Model`), `whosmailing-headers` (row building), `whosmailing-bridge` (DTOs). No new external dependency.

## Tests / usage
`cargo test -p whosmailing-engine --lib` (pure modules); the end-to-end suites against the fake Gmail are the `tests/scan/` binary (`cargo test -p whosmailing-engine --test scan`).
