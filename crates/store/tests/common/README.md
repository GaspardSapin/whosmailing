# common

## Purpose
Shared helpers of the `whosmailing-store` integration tests. It is a module (`mod common;`), not a test
binary: it holds no `#[test]`.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `mod.rs` | module | `assert_same_data` (columns, pools, side tables, label sets and attachments compared field by field), `level` and `assert_same_levels` (`query_level` on the 6 axes of two models), `temp_db` (a database path inside a fresh temp directory) |

## Entry points
- `assert_same_data` — the round-trip check behind `roundtrip_100k.rs` and `incremental.rs`.

## Dependencies
- Internal: `whosmailing-model` and `whosmailing-store` public API (see [`../README.md`](../README.md)).
- External: `tempfile` (see `DEPENDANCE.md`).

## Tests / usage
```sh
cargo test -p whosmailing-store
```
