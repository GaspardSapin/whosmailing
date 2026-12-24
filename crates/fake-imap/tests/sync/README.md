# `crates/fake-imap/tests/sync`

## Purpose
The step-5 suites of the fake Gmail (spec `docs/specs/05-sync.md` (working notes, not published) section 12) as **one test
binary**, `sync`: `main.rs` declares one module per suite and includes `tests/common` once. Real TLS sockets on `127.0.0.1`, one fake per
test, offline. Tests may panic freely.

## Contents
| Module | Covers |
|---|---|
| `mutations.rs` | the overlay through `FakeGmail::mutate` / `mutate_plan`: read state, stars, labels, no-op changes, deletes, appends, `UIDVALIDITY`, `HIGHESTMODSEQ`, atomic batches, lookup errors, the seeded plan and its text form, ground-truth helpers (12 tests) |
| `changes_fetch.rs` | `CHANGEDSINCE`: exact answers, windows, implicit CONDSTORE, 35 refused shapes failing the oracle, overlay counters in `EXAMINE` and `STATUS`, log kinds and bytes (9) |
| `search.rs` | `UID SEARCH UID lo:hi`: answers, windows, 29 refused criteria failing the oracle, unexamined connections (8) |
| `sync_faults.rs` | `NoCondstore`, `SearchPoison`, `ChangesPoison`, `UnsolicitedUpdates`, older faults on the new commands, the digest assertion (11) |
| `sync_scale.rs` | a plan over 1,000,000 messages, changes and deletions found exactly by windows (1) |
| `qa_step5.rs` | QA step 5 (7): a model-based test comparing every answer with an independent model of Gmail's CONDSTORE, plan determinism across two fake instances and exact shares, shares covering the whole mailbox, an emptied mailbox then appends, the oracle failing on ten `UID SEARCH` and fifteen changes `FETCH` deviations, the two exact lines at their edges |

## Entry points
`cargo test -p whosmailing-fake-imap --test sync` (`make qa-step5` runs `--test sync qa_step5::`).

## Dependencies
The crate's dev-dependencies; `../common`.

## How to test
As above; a few seconds.
