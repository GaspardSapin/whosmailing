# crates/store/benches

Criterion benchmarks (`harness = false`, sample size 10, databases in a temp dir, default demo seed).

| Bench | Measures |
|---|---|
| `store/write_100k` | `save_model` of 100k demo rows into a fresh file (includes the WAL checkpoint) |
| `store/reload_1m` | `Store::open` + `load_model` of a 1M-row database |

```sh
cargo bench -p whosmailing-store
```
