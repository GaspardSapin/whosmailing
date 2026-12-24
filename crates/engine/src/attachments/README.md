# `crates/engine/src/attachments`

The attachments pass of step 6 (spec `docs/specs/06-attachments.md` (working notes, not published) section 8):
an opt-in run of the existing scan entry point (`RunMode::Attachments`) that asks Gmail for the MIME **structure** of every
live row without `ATTACH_SCANNED` (`UID FETCH lo:hi (UID BODYSTRUCTURE)`, nothing else), turns it into an `AttachSummary` per
row and commits it one window at a time. It never writes the sync base or the scan state (invariant I27), never stores a text
from the peer (I28), and shares the workers' policies of step 4 (throttle, daily budget, `<db>.lock`, cancel).
Same `deny(unwrap, expect, panic, indexing)` rules as the rest of the crate.

**State: built.** The pure parts (`decide.rs`, `plan.rs`, `policy.rs`) and the run itself are written and
tested: `Engine::start_scan` with `RunMode::Attachments` runs the pass end to end against the fake Gmail. The run reuses
the step-4 machinery instead of copying it: `scan/worker.rs` dispatches a popped window to `fetch_structure` when
`WorkerCtx::attach` is set, `scan/writer.rs` has `RunKind::Attachments` and the messages `Attachments` / `AttachCommit`,
`scan/start.rs` calls `prepare` and the driver sends `AttachCommit`.

## Contents
| File | Contents |
|---|---|
| `mod.rs` | `AttachWork` (the sorted worklist shared by the workers: a window's expected UIDs are two binary searches, the oversized-row count, the windows that descend from a bisection), `RowResult`, `AttachBatch`, the constants (`MAX_OVERSIZED_ROWS` 256, `MAX_WINDOW_SPLITS` 3,584 (256 x (13 halvings of a 5,000-row window + 1 narrowing)), `ATTACH_BYTES_PER_MESSAGE` 500, `RETRY_RESERVE_BYTES` 1.25 MiB) |
| `decide.rs` | pure: `AttachDecideInput` to `AttachDecision` (`Run { rows }`, `UpToDate`, `Refuse(ScanProblem)`); `NoCompleteScan` is judged before `FullScanNeeded` |
| `plan.rs` | pure: `live_counts`, `unscanned_uids`, `plan_windows` (row cap, UID-span cap, gap split of 256) |
| `policy.rs` | pure: `is_attachment`, `decoded_bytes`, `clamp_to_size`, `summarize` |
| `prepare.rs` | the blocking start: mailbox (never created), early refusals before the model is loaded, reuse or load, decision, `--rescan` reset (store, then model; the model is reloaded when the database holds another mailbox), worklist, shuffled windows |
| `worker.rs` | `impl Worker`: `fetch_structure` (the only caller of `uid_fetch_structure`, invariant I31), the hand-over of a window, `too_large` (bisection D21: halves cut on the window's expected UIDs (each half's range is its own first and last expected UID), a one-row window recorded oversized only when its range is exactly `uid:uid` (a wider one is narrowed and refetched first), the cap of 256) |
| `apply.rs` | the writer's side of a window: UID index, `Model::try_set_attachments` with the summary clamped to the row's size (I30), `Store::persist_updates` in one transaction (I29) |

## Entry points
`Engine::start_scan` with `ScanOptions { mode: RunMode::Attachments, rescan_attachments, attach_window_rows, attach_window_uids, .. }`;
`ScanStatus.kind == Attachments` and `ScanStatus.attachments` (filled while it runs), `ScanSummary.attachments_done_at`.
A pass ends `Done` (`attachments.complete` true when no window failed), `Stopped` (cancel, daily budget, throttle), or fails.

## Dependencies
`whosmailing-imap` (`uid_fetch_structure`, `LeafPart`), `whosmailing-model` (`AttachKind::classify_part`, `Model::reset_attachments`),
`whosmailing-store` (`persist_updates`), the parent crate (`scan::{WorkerCtx, WriterMsg, ...}`). No new external dependency.

## Tests / usage
`cargo test -p whosmailing-engine --lib attachments::` (unit tests next to the code) and
`cargo test -p whosmailing-engine --test attachments` (end to end against the fake, `tests/attachments/`: `e2e`, `bisect`, `hostile`, `budget`, `fallbacks`, `rescan`, `resume`, `sync_interplay`).
