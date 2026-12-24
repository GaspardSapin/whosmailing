# common

## Purpose
Shared fixture of the `whosmailing-model` integration tests. It is a module (`mod common;`), not a test
binary: it holds no `#[test]`.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `mod.rs` | module | the hand-built 50-row model with known answers (the table in its header says which rows belong to which sender, year, flags and labels), the `ALICE` / `NEWS` / `BOB` / `CAROL` parties, `fixture()`, and the helpers `key`, `q`, `summary`, `row` used to assert query results |

## Entry points
- `fixture()` — builds the 50-row `Model` that `query_level.rs`, `query_detail.rs` and `mutations.rs` assert against.

## Dependencies
- Internal: `whosmailing-model` public API only (see [`../README.md`](../README.md)).
- External: none of its own.

## Tests / usage
```sh
cargo test -p whosmailing-model
```
