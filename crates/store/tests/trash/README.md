# crates/store/tests/trash

## Purpose
Integration tests of the Trash move journal of `whosmailing-store` (step 7, spec 07 section 7), built as **one test
binary**, `trash` (`main.rs` declares the modules), so that `tests/` stays under the folder-size limit.

## Contents
| File | Covers |
|---|---|
| `main.rs` | the binary: the shared `common` helpers (`../common/mod.rs`) and the three modules |
| `journal.rs` | 22 tests: the batch and item lifecycle, the states 4 to 6, `create_trash_plan` (bad input writes nothing, the 100,000 cap, supersedes the account's Drafts only, atomic), the digest, counts and the 50-batch list, Draft expiry at 24 h, discard, all-or-nothing `trash_move_mark_sending`, final states never change, forged rows are `Corrupt` |
| `apply.rs` | 7 tests (invariant I40): a byte-level diff of every table around `trash_move_apply_moved`, replay and `Gone` / `Protected` items change nothing, `exists_count` floors at 0, a Draft or unknown batch refuses, the database reopens and loads |
| `qa_step7.rs` | QA step 7: the digest against an independent SHA-256 (proptest), hex parsers, the 24 h boundary, plan caps, hostile ids, a random walk over every journal operation against the transition table, four connections racing on one batch, a read-only handle, the digest-v2 record field by field |

## Entry points
`cargo test -p whosmailing-store --test trash`; `make qa-step7` runs the `qa_step7::` module with the other crates.

## Dependencies
`whosmailing-store`, `whosmailing-model` (demo data), `rusqlite`, `proptest`, `sha2` (dev-dependencies already declared).

## Tests / usage
```sh
cargo test -p whosmailing-store --test trash
cargo test -p whosmailing-store --test trash qa_step7::
```
