# `crates/engine/src/sync`

The incremental part of a run of step 5 (spec `docs/specs/05-sync.md` (working notes, not published) section 7): new
mail through the step-4 pipeline, flag and label changes through CONDSTORE `CHANGEDSINCE`, deletions through windowed
`UID SEARCH`, a commit of the sync base last. Same `deny(unwrap, expect, panic, indexing)` rules as the rest of the crate.

`scan/start.rs` calls `decide` (after loading or reusing the model), plans the tail with the step-4 pipeline, and its driver
calls `run_stages` once the workers are done. Every mutation goes through the writer thread (`scan/writer.rs`: `Updates`,
`Removals`, `Recovered`, `SyncCommit`, `Flush`); the base is written by the one final `UPDATE` of `finish_inner` (I19).

## Contents
| File | Contents |
|---|---|
| `mod.rs` | `SyncRun`, `run_stages` (changes then deletions on one connection), `attempt` (three tries per window), `send`, re-exports |
| `decide.rs` | pure: `DecideInput`, `Decision`, `SyncPlan`, `Since`, `decide` (the table of spec 7.1, row by row), `needs_full_rescan` |
| `windows.rs` | pure: `changes_windows` (100,000 UIDs), `search_windows` (20,000 UIDs), the byte reservations of spec 7.7, `recovery_ranges` |
| `diff.rs` | pure: `live_count` / `live_uids`, `local_window`, `diff_window` (sorted merge), `totals_agree` (D10), `tombstone_uids` (D7), `compaction_due` |
| `update.rs` | pure: `RowUpdate` (from a `ChangedMessage`, `overlay` for repeats), `merge_flags`, `Merged` (a `SENT` mismatch is counted, never applied) |
| `conn.rs` | `SyncConn`: the one sync connection (`EXAMINE`, `UIDVALIDITY` check, throttle wait, budget reservation, reconnect, recycle), `Cmd`, `Outcome` |
| `changes.rs` | stage 2: `CHANGEDSINCE` windows to `Updates`; a skipped response or a given-up window makes the run incomplete |
| `deletions.rs` | stage 3: flush, count gate, `UID SEARCH` windows, totals check (`SyncInconsistent`), `Removals`, then recovery |
| `recover.rs` | stage 3b: header fetch of the UIDs Gmail lists and the database lacks, to `Recovered` |

## Entry points
`decide`, `run_stages`; `live_count` is also used by `scan/start.rs` (reserve sizing) and by the writer (`exists_count`).

## Dependencies
`whosmailing-imap` (`ReadOnlySession`, `ChangedMessage`, `UidRange`, the window constants), `whosmailing-store`, `whosmailing-model`,
`whosmailing-bridge` (`SyncStage`), the parent crate (`scan::{WorkerCtx, WriterMsg, ...}`). No new external dependency.

## Tests / usage
`cargo test -p whosmailing-engine --lib sync::` (unit tests and proptests next to the code) and
`cargo test -p whosmailing-engine --test sync` (end to end against the fake, `tests/sync/`).
