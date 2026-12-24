# whosmailing-engine / tests / trash

The step-7 Trash move against the fake Gmail with its write mode on (`TrashMoveMode::On`), one test binary
(`cargo test -p whosmailing-engine --test trash`; `main.rs` declares the modules, the shared rig is `rig.rs` on top of
`../common`). Spec: `docs/specs/07-trash.md` (working notes, not published) sections 8 and 16. Every test
that opens a write connection ends with the fake's oracle (`rig::finish`: `assert_trash_moves_only`,
`assert_conservation`, `assert_no_other_write`, `assert_no_password_login`); every other one ends with
`finish_read_only` (the log holds no `SELECT` and no `UID MOVE`). The Trash move is never run against a real account.

| File | Content |
|---|---|
| `qa/` | QA's three suites (`qa_step7`, `qa_amend`, `qa_obs`) as a submodule with the same module names, so the `make qa-step7` filters select the same tests; see [`qa/README.md`](qa/README.md) |
| `rig.rs` | the fake with writes on, a complete scan, the plan of the busiest domain, `apply_opts` (10-UID slices), the oracle |
| `dry_run.rs` | a dry run verifies and writes nothing (the Draft stays a Draft, no `SELECT`), repeats, sees deletions and stars made since the plan |
| `e2e.rs` | plan, confirm, move: Trash holds exactly the plan, rows and `exists_count` removed and the sync base untouched, the live model agrees, gone and starred items skipped, a sync afterwards, attachment rows removed, a `Done` batch refused, the batch list |
| `verify.rs` | a wrong `X-GM-MSGID` stops the run before any write; garbled answers are never read as verified |
| `faults.rs` | `MoveDropAfter`, `MoveDropBefore`, `MoveNo`, `MoveBad`, `MovePartial`, `MoveThrottled` (waits, and the give-up stop), extra `EXPUNGE` and bad `COPYUID`: the outcome is the one observed, a refusal stops the run, a rerun finishes |
| `observe.rs` | the fresh view (spec 07 5.4, amendment 2026-12-22): one `NOOP` per slice by default, `ViewNewConnectionOnly`, `ViewDelay` (seen in a later round, or `Failed` and the run stops and the rerun finishes it), cancel between rounds, planned renewals outside the reconnect budget, the second verification on a new connection, `Failed` items found absent on a rerun are `Moved` (also after a sync deleted the rows), a mixed batch, a dry run that does not read them as gone or moved |
| `resume.rs` | a killed run with a `Sending` slice (applied or not), cancel then rerun, a sync that cleans an unobserved move |
| `fallbacks.rs` | refusals before any connection (demo database, no complete scan, empty and oversized plans, wrong code, unknown batch, tampered list, expired Draft), a server without `MOVE`, `UIDVALIDITY` changed before `EXAMINE` and between `EXAMINE` and `SELECT` |
| `confirm.rs` | the confirmation seam (D20, I44): declined, timed out, panicking and cancelled windows write nothing and leave a Draft; a dry run never asks; the facts are the run's; a resumed batch asks again; a star added while the window is open and a draft are not moved; the live model answers while the window is open; rows inserted into the stored items table while the window is open or right after the start never move (S7-1); a long window renews the read connection; a hidden Trash refuses with no write line |
| `amendment.rs` | every field of the record is bound by the digest (S7-7), `unprotectedPlan` for a dry run too (S7-2), a `v` 1 record is `planExpired` (D22), a search over 256 characters is `badRequest` (S7-3) |
