# `crates/model/tests`

Integration tests of `whosmailing-model` (public API only).

## Contents

| File | Covers |
|---|---|
| `common/mod.rs` | shared hand-built 50-row fixture (table in its header) and helpers |
| `query_level.rs` | known answers per axis, filters, sources, drill paths, Message order, Others, limit clamp, sort keys, search, errors, `resolve_key`, `stats`, serde shapes; proptest vs a naive reference (totals, groups, `select_rows`, top-N prefix, Σ nodes + others = totals) |
| `query_detail.rs` | `node_detail`: share of level, per-year histogram, top senders, attachment split, Message nodes, generation errors, empty node |
| `attach_classify.rs` | step 6: every row of the kind tables of spec 06 section 7, MIME first, the generic-media fallback to the extension, case and parameters, non-ASCII input, proptest (total, case-insensitive), the `classify` wrapper, `Model::reset_attachments` |
| `qa_step6.rs` | QA step 6 (9 tests): the kind tables of spec 06 section 7 re-typed from the spec as a naive reference oracle, every table row by media type and by extension for every generic media type, the examples of the spec, the `classify` wrapper (last dot only), look-alikes and Unicode, 2,000-case proptests (reference equality, total, ASCII-case-insensitive), the saturation of `AttachSummary`, `reset_attachments` on tombstones |
| `mutations.rs` | flags, labels, attachments, tombstones, `compact` + generation, `select_rows`, `append` normalization, display-name dirty log, store-reload round trip via `push_raw`, UID index |
| `demo_props.rs` | 1M demo: count, structure, unread 14–16 %, sent 9–11 %, years 2011–2026 growing, ≥ 80,000 senders, top sender ≤ 5 %, determinism |
| `intern.rs` | `StrPool`, `LabelSets`, `Dictionaries` through the public API; proptests |
| `qa_model.rs` | QA-2 adversarial: empty model on every axis, unknown/stale/missing-generation keys, limit 0/1/499/500/501 (groups and leaf), Σ nodes + Others = totals on 5 axes × surfaces × sorts × limits × filters, Size vs Count ranking and shares, all Box×Read combos (excluded/tombstoned rows), sent-mail party = first `To`, tombstone → query/detail/`select_rows`, `compact` remap + stale Message keys, Label multi-membership and the "no label" group, literal/unicode/regex-like search, sizes near `u32::MAX`, pre-1970 and post-2149 dates, failed mutations leave the model unchanged, long/unicode strings, 1-thread vs N-thread rayon parity (feature `parallel`) |

## How to run

```sh
cargo test -p whosmailing-model                          # parallel path
cargo test -p whosmailing-model --no-default-features    # sequential path (wasm proxy)
```
