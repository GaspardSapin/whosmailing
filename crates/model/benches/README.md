# `crates/model/benches`

Criterion benchmarks (spec §8), `harness = false`, on the default 1M-row demo.

## Contents

| File | Benchmarks |
|---|---|
| `aggregate.rs` | `level/{domain,sender,subdomain,year,label,message_top_domain}`, `drill/domain_sender`, `filter/unread_sent_domain`, `search/sender_gmail`, `detail/top_domain` |
| `demo.rs` | `demo/generate_1m` (sample size 10) |
| `intern.rs` | `intern/addresses_200k`, `intern/label_sets_1m_lookups` |

## How to run

```sh
cargo bench -p whosmailing-model
cargo bench -p whosmailing-model --no-default-features         # sequential = wasm proxy
cargo bench -p whosmailing-model --bench aggregate -- level/    # filter by name
```

The lib target has `bench = false`, so Criterion options (`-- --measurement-time 3`) reach the
bench binaries only.
