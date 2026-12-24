# proptest-regressions

## Purpose
Counterexamples that `proptest` once found for the `no_panic.rs` test of `whosmailing-headers`. Before
generating new cases, every run replays the seeds stored here, so a fixed bug stays fixed. The
files are written by `proptest` itself and **must be committed** (they are not ignored by
`.gitignore`). Do not edit them by hand.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `no_panic.txt` | data | one `cc <hash>` seed per past failure of `tests/no_panic.rs` (an address longer than 320 bytes; also pinned as the deterministic test `regression_address_cap_from_proptest`) |

## Entry points
- `no_panic.txt` — read by `proptest` through the test of the same name; nothing to run here.

## Dependencies
- Internal: [`../README.md`](../README.md) (the tests that use it).
- External: `proptest` (see `DEPENDANCE.md`).

## Tests / usage
```sh
cargo test -p whosmailing-headers --test no_panic
```
