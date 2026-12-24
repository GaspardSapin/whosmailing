# `crates/engine/tests/trash/qa`

QA's three suites of the Trash move binary (`cargo test -p whosmailing-engine --test trash`), a submodule `qa` of `main.rs`. Module names are unchanged, so `make qa-step7` (`-- qa_step7:: qa_amend::`) still selects the same tests (the filter is a substring of `qa::qa_step7::...`).

| File | Covers |
|---|---|
| `qa_step7.rs` | QA step 7 (`make qa-step7`, filter `qa_step7::`): the plan against the fake's ground truth, exact caps, hostile nodes and queries, superseded and discarded Drafts, every tampering of the stored list, confirm codes of any shape, the 24 h boundary, a second account, overlapping batches, an all-gone batch (no `SELECT`), a lying verifier, a pure dry run, `--include-starred`, one run at a time and `<db>.lock`, a differential check that the database equals Gmail after purge + sync, an attachments pass after a move, the I40 table-by-table diff, a 20,000-message batch in 500-UID slices, a rerun with another slice size, a cancel at four moments. The S7-7 test is un-ignored (the digest v2 covers every field); `include_starred...` now sets `allow_unprotected_starred` (amended D10) |
| `qa_amend.rs` | QA step 7 round 2 (`make qa-step7`, filter `qa_amend::`): a `Gate` double of its own opens and closes the window by hand; no `SELECT`, `MOVE` or new connection while it is open (the oracle is told the instant of the yes with `confirmed_at`); declined, panicking, never-answering, late-yes, zero-timeout and cancelled windows leave the log read-only and the batch a Draft; the facts equal the plan and what moved; deletions, stars and drafts before and during the window shrink the move (S1 and S2) and a message protected in the first pass stays out; a second verification is a fresh read before the `SELECT`; rows edited while the window is open (item deleted, `gm_msgid`, state, record, batch closed or deleted, local rows removed); a resumed batch asks again and a declined resume moves nothing; a declined batch can be confirmed again until it expires; every other start is `scanBusy` while the window is open; cancel racing the yes; unprotected records (refused before any connection, applied by the CLI option, a draft still protected); a hidden Trash is refused before the window. One test is `#[ignore]`d (a confirmed low defect: `movedBytes` after a size edit) |
| `qa_obs.rs` | QA of the observation fix (module `qa_obs`, written from the spec): one `UID MOVE` per UID in a run, stale and delayed views (scaled waits), a cancel in each wait, dropped connections at any command number, a star, a draft and a deletion during the window, and the 0.9.0 outcome (every item `Failed`, all in the Trash) followed by a rerun, a sync then a rerun, and a dry run, then after 3beb081 failed items still in All Mail are verified and asked for by the update run (never moved before the answer) and a declined update moves nothing |

## Dependencies

`../rig.rs` (`crate::rig`) and `../../common`. Nothing else.

## How to test

```sh
cargo test -p whosmailing-engine --test trash -- qa_step7:: qa_amend:: qa_obs::
```
