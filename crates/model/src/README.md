# `crates/model/src`

Source of `whosmailing-model` (spec `docs/specs/01-core-model.md` (working notes, not published) §1–3, §6).

## Role

Columnar in-memory model of mailbox metadata plus its query engine and demo generator.
Pure Rust: no I/O, no threads without feature `parallel`, no `Instant` on wasm32.

## Contents

| File / folder | Contents |
|---|---|
| `lib.rs` | crate docs, module tree, public re-exports |
| `model.rs` | `Model` façade: `append`, `push_raw`, `set_flags`, `set_label_set`, `set_attachments`, `reset_attachments` (step 6 `--rescan`), `tombstone`, `compact`, UID lookup; `MessageInput`, `RawRow`, `ModelError`, `IdKind` |
| `columns.rs` | `Columns`: one `Vec` per field (40 B/row), exact reserve, tombstone compaction |
| `flags.rs` | `Flags(u16)` constants and helpers, Gmail system-label mapping |
| `intern.rs` | `StrPool`: arena + `ends` + id-only `HashTable` interner (id 0 = `""`); `try_intern` / `InternError` (fallible, pool unchanged on error) |
| `dict.rs` | `Dictionaries` (5 pools + address/host side tables + display-name dirty log; `push_*` and fallible `try_push_*` for the store reload), `LabelSets`, `PartyInput` |
| `attach.rs` | `AttachKind` (`classify_part`: media type first, extension only for a generic media type, the tables of spec 06 section 7; `classify` is a wrapper), `GENERIC_MEDIA`, `AttachSummary`, sparse `AttachTable` |
| `dates.rs` | day numbers, Hinnant `civil_from_days`/`days_from_civil`, year slots and ranges |
| `color.rs` | `PALETTE` (11 fixed pastels), `palette_index`, `domain_color`, `text_color` (FNV-1a + SplitMix64, `% 11`), `OTHERS_COLOR`, `UNKNOWN_COLOR`, `TILE_INK`, `Color` |
| `uid_index.rs` | `(src, uid) → row` index (identity when rows are sorted) |
| `exec.rs` | `fold_parts`: contiguous parts folded in 65,536-row chunks, rayon or sequential; `Stopwatch` |
| [`query/`](query/README.md) | query API, types, errors, compilation, level/leaf/detail passes, search |
| [`demo/`](demo/README.md) | deterministic 1M-message demo generator |

## Entry points

- `Model::new` / `Model::with_capacity`, then `append` (scan) or `dict_mut().push_*` + `push_raw` (store reload).
- `Model::query_level`, `Model::node_detail`, `Model::select_rows`, `Model::resolve_key`, `Model::stats`.
- `demo::generate(&DemoConfig::default())`.
