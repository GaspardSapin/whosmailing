# `crates/store/tests/qa_step5`

## Purpose
QA step 5 of the store (spec `docs/specs/05-sync.md` (working notes, not published) sections 8.1 to 8.3, invariants I18 to I20), one test binary. `main.rs` holds seven tests: hostile `mailboxes` rows forged with `rusqlite` (every sync column), the `u64` base written through an `i64` column, `delete_messages` and `persist_updates` at their limits (duplicate, foreign and huge key lists, time linear by ratio, idempotence, tombstones), and 200 rewrites of the mailbox state.

## Contents
| File | Role |
|---|---|
| `main.rs` | the tests; it includes `../common/mod.rs` |

## Entry points
`cargo test -p whosmailing-store --test qa_step5` (part of `make qa-step5`).

## Dependencies
The crate's dev-dependencies, `rusqlite`; `../common`.

## How to test
As above; the tests are offline and take a few seconds.
