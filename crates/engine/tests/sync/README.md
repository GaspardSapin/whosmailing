# `crates/engine/tests/sync`

## Purpose
The step-5 suites of `whosmailing-engine` (spec `docs/specs/05-sync.md` (working notes, not published) section 16, row `engine`) as
**one test binary**, `sync`: `main.rs` declares one module per suite and includes the rig of `tests/common` once, plus `rig.rs`
(a database that holds a complete scan, `pick`, `assert_db_equals_fake`, `lose_rows`, `invalidate_model_cache`). All offline: the fake
Gmail with its mutation overlay, a plaintext credential directory, a temporary database. Every test ends with `assert_read_only` and
`assert_no_password_login` (`Env::finish`) and compares the database with the fake's ground truth row by row.

## Contents
| Module | Covers |
|---|---|
| `sync_e2e.rs` | mutations of every kind (read marks, star, labels, `\Important`, 15 deletions, 40 arrivals) then a sync: database equals the fake, every counter, the base, `uidnext`, `exists_count`, `last_sync_at`, `last_full_scan_at` untouched, the usage counter equals both runs' bytes; nothing changed is `upToDate` (no FETCH, no SEARCH, under 16 KB); a read-state change only runs no SEARCH; `--verify` reads the UID list; counts after a second sync |
| `sync_changes.rs` | labels added, removed, `\Important`; a change of a message the database lacks is ignored then recovered by the gate; a `SENT` mismatch is counted and never applied; 25 % flagged and 15 % relabeled across 9 windows (small `changes_window`) |
| `sync_deletions.rs` | the count gate finds deletions without a modseq bump; search windows (small `search_window`) and the recovery of lost rows; delete plus recreate; compaction above 5 % bumps the generation once, a handful of tombstones does not |
| `sync_resume.rs` | a cancel in each of the three stages keeps the base and the rerun equals an uninterrupted run; cut connections; a killed tail resumes |
| `sync_fallbacks.rs` | no CONDSTORE (typed error, nothing written), a missing, zero or too high base (`modseqReset`, `CHANGEDSINCE 1`), a changed `UIDVALIDITY` (`Auto` rescans with `restarted`, `SyncOnly` refuses `fullScanNeeded`, nothing written), a `UIDNEXT` regression, `noCompleteScan`, `SyncOnly` on a complete scan |
| `sync_hostile.rs` | empty or truncated `SEARCH` is `SyncInconsistent` and deletes nothing; five malformed answers give the window up; a byte-at-a-time answer is exact; five poisoned changes answers never write a wrong row; unsolicited updates never become rows; `ExistsLie` |
| `sync_reuse.rs` | the same `Arc` model across runs, a reload after another writer, the cache dropped after a failed run |
| `sync_budget.rs` | a small daily limit stops a sync (`dailyBudget`, base unchanged), a throttled changes window recovers, eight rounds stop it (`throttled`) |
| `qa_step5.rs` | QA step 5 (22 tests, `cargo test -p whosmailing-engine --test sync qa_step5::`): a sync equals a fresh `--restart` scan row by row after mixed mutations with hostile label text; a net-zero change counts as 0 updates; a changed then deleted message is removed, not updated; read-state changes keep the `SENT` bit; the totals check at exactly 100 and 101 (and -100 / -101) with the committed flag updates kept, an announced empty mailbox never wipes; search windows at 20,000 / 20,001 / 40,000 UIDs and changes windows at 100,000 / 100,001 with the production constants; an emptied mailbox then arrivals; an expunge that bumps the modseq; monotone status while it runs; a second engine (`busy`), a second start (`scanBusy`) and a logout (`scanBusy`) during a run; a failed tail chunk keeps the base; a `UIDVALIDITY` change after the control `EXAMINE`; a throttled search window; `SyncOnly` refusals download nothing; the 10,000-label cap; the live (and reused) model equals the database after six kinds of run; a revoked grant and an expired token; the 10,000,000 cap at its edge; the bytes of an unchanged sync stay flat |

## Entry points and dependencies
`main.rs`; `whosmailing-engine` (feature `fake-endpoints`), `whosmailing-fake-imap`, `whosmailing-store`, `whosmailing-model`, `whosmailing-bridge`,
`rusqlite` (dev); the rig is `../common/mod.rs` and `rig.rs`.

## How to test
```sh
cargo test -p whosmailing-engine --test sync
```
