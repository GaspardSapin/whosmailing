# whosmailing-model

Pure, wasm-compatible core of WhosMailing (spec: `docs/specs/01-core-model.md` (working notes, not published) §1–3, §6).

## Role

Keeps mailbox metadata in memory as a struct of arrays (one `Vec` per field) with interned strings,
and answers the aggregation queries behind the treemap: group-by on an axis, drill-down paths,
top-N with an "Others" bucket, node detail and search. Hosts the deterministic demo generator.
No I/O, no threads on wasm.

## Features

| Feature | Default | Effect |
|---|---|---|
| `parallel` | yes | fold row chunks with `rayon`; sequential when off (wasm). Results are identical. |
| `serde` | yes | `Serialize`/`Deserialize` (camelCase fields, lowercase variants) on public query types; `Color` as `"#rrggbb"`; `QueryError` as `{ code, message }` |

## Contents

| Path | Contents |
|---|---|
| [`src/`](src/README.md) | `Model`, columns, flags, interning, dictionaries, attachments, dates, colors, UID index, execution |
| [`src/query/`](src/query/README.md) | query API, types, errors, filter compile, level, leaf, detail, search |
| [`src/demo/`](src/demo/README.md) | `generate`, `DemoConfig`, RNG, distributions, catalog, parallel row fill |
| [`tests/`](tests/README.md) | `query_level.rs`, `query_detail.rs`, `mutations.rs`, `demo_props.rs`, `intern.rs` (+ `common/` fixture) |
| [`benches/`](benches/README.md) | `aggregate.rs`, `demo.rs`, `intern.rs` (Criterion, `harness = false`) |

## Public API (frozen for step 1)

- Model: `Model::{new, with_capacity, reserve, try_with_capacity, try_reserve, try_reserve_exact,
  try_set_attachments, dict, dict_mut, columns, attachment_table, len, is_empty,
  generation, append, push_raw, set_flags, set_label_set, set_attachments, attachments, tombstone,
  tombstones, build_uid_index, drop_uid_index, has_uid_index, find_row, compact, heap_bytes}`;
  `MessageInput`, `RawRow`, `PartyInput`, `ModelError` (`RowOutOfRange`, `UnknownId`, `PoolFull`,
  `OutOfMemory`), `IdKind`.
- Fallible reload of untrusted data (store G6/G19): `StrPool::try_intern`, `LabelSets::try_intern_sorted`,
  `Dictionaries::{try_push_name, try_push_domain, try_push_label, try_push_host, try_push_address,
  try_push_label_set}`, `Columns::{try_reserve, try_reserve_exact}`, `InternError`. A pool that would pass
  4 GiB of text or 2^32 entries is `Full`, a refused allocation is `OutOfMemory`; the pool is left
  unchanged. `intern` / `push_*` keep their panics for trusted data.
- Queries: `Model::{query_level, node_detail, select_rows, resolve_key, stats}`; `Query`, `PathStep`,
  `Surface`, `BoxFilter`, `ReadFilter`, `Axis`, `SortKey`, `Node`, `Totals`, `OthersBucket`,
  `LevelResult`, `NodeDetail`, `YearBucket`, `AttachStat`, `AttachmentSplit`, `ModelStats`,
  `QueryError`, `query::{MAX_LIMIT, TOP_SENDERS}`.
- Storage types: `Columns`, `Flags`, `StrPool`, `InternError`, `LabelSets`, `Dictionaries`, `INBOX_LABEL`,
  `AttachKind`, `AttachSummary`, `AttachTable`.
- Utilities: `Color`, `PALETTE`, `palette_index`, `domain_color`, `text_color`, `OTHERS_COLOR`, `UNKNOWN_COLOR`,
  `TILE_INK`, `TILE_INK_SECONDARY_ALPHA`, `dates::*`,
  `CHUNK_ROWS`, `SCRATCH_BUDGET`.
- Colors: deviation from spec 01 §3, which is replaced by the fixed 11-color pastel palette of
  `docs/specs/02-ui.md` §6 (`palette_index(text) = splitmix(fnv1a(lowercase)) % 11`; no HSL).
- Demo: `generate`, `DemoConfig`, `demo::{DEFAULT_SEED, DEFAULT_TODAY, DEMO_MAILBOX}`.

## Measurements (release, 16 threads, Windows, default 1M demo)

| Benchmark | parallel | sequential (`--no-default-features`) |
|---|---|---|
| `demo/generate_1m` | 79 ms | 230 ms |
| `level/domain` | 1.5 ms | 6.0 ms |
| `level/sender` | 15.4 ms | 21.9 ms |
| `level/subdomain` | 1.5 ms | 5.7 ms |
| `level/year` | 1.2 ms | 7.2 ms |
| `level/label` | 2.3 ms | 22.2 ms |
| `level/message_top_domain` | 1.0 ms | 9.5 ms |
| `drill/domain_sender` | 4.8 ms | 5.4 ms |
| `filter/unread_sent_domain` | 0.3 ms | 0.7 ms |
| `search/sender_gmail` | 12.7 ms | 13.4 ms |
| `detail/top_domain` | 5.3 ms | 22.3 ms |
| `intern/addresses_200k` | 14.3 ms | 18.3 ms |
| `intern/label_sets_1m_lookups` | 64 ms | 51 ms |

Memory at 1M demo rows: 51.8 MB heap = 40.0 MB columns + 5.2 MB dictionaries + 6.5 MB attachment
table (186,572 entries) ≈ 52 B/message. Aggregation scratch is transient and capped at 32 MiB.

## How to test

```sh
cargo test -p whosmailing-model
cargo test -p whosmailing-model --no-default-features          # sequential path
cargo clippy -p whosmailing-model --all-targets -- -D warnings
cargo build -p whosmailing-model --target wasm32-unknown-unknown --no-default-features
cargo bench -p whosmailing-model                                # add --no-default-features for the wasm proxy
```
