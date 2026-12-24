# `crates/model/src/query`

Aggregation / query API (spec §2).

## Role

Turns a `Query` (filters, ordered `group_by`, drill-down `path`, search, top-N) into a validated
`RowFilter`, runs one pass over the columns (two for a detail) and returns at most 500 nodes plus an
"Others" bucket and distinct-row totals. Never panics on bad input: every rejection is a `QueryError`.

## Contents

| File | Contents |
|---|---|
| `mod.rs` | `impl Model`: `query_level`, `node_detail`, `select_rows`, `resolve_key`, `stats`; parity unit test |
| `types.rs` | `Surface`, `BoxFilter`, `ReadFilter`, `Axis`, `SortKey`, `PathStep`, `Query`, `Node`, `Totals`, `OthersBucket`, `LevelResult`, `YearBucket`, `AttachStat`, `AttachmentSplit`, `NodeDetail`, `ModelStats` |
| `error.rs` | `QueryError` (serializes as `{ code, message }`) |
| `filter.rs` | validation (`group_by` shape, path axes, keys, generation) and `RowFilter` compilation (flag mask, sources, path equality, year range, label-set mask) |
| `search.rs` | needle → `Vec<bool>` over the current axis' key space; ASCII fast path |
| `level.rs` | dense `Acc` accumulators (24 B), group fold (Label = multi-membership), top-N + Others, node materialization and colors |
| `leaf.rs` | Message axis: bounded candidate buffers per part, merged, best `limit` rows |
| `detail.rs` | level totals for `share_of_level`, node pass (per-year, attachments, top-5 senders) |

## Entry points

`Model::query_level(&Query)`, `Model::node_detail(&Query, PathStep)`,
`Model::select_rows(&Query, Option<PathStep>)`.
