# `crates/model/src/demo`

Deterministic demo generator (spec §6).

## Role

Builds a realistic fake mailbox (1,000,000 messages by default) for benchmarks, the CLI and the
browser mode. Bit-identical for the same seed and binary, with or without feature `parallel`
(not guaranteed across targets: libm `exp`/`powf` may differ by 1 ulp).

## Contents

| File | Contents |
|---|---|
| `mod.rs` | `DemoConfig`, `generate`, constants (`DEFAULT_SEED`, `DEFAULT_TODAY`, `DEMO_MAILBOX`), parity test |
| `rng.rs` | SplitMix64 seeding + xoshiro256** sampling; per-chunk RNG `for_chunk(seed, k)` |
| `dist.rs` | Walker/Vose alias table, Zipf–Mandelbrot weights, Irwin–Hall normal, log-normal |
| `catalog.rs` | 48 brands with real hosts, 30,000 personal contacts, 4,000 long-tail domains, pre-interned label sets |
| `rows.rs` | day inverse-CDF (`DayMap`), column chunking, per-chunk row fill (party, flags, sizes, attachments, labels) |

## Entry points

`whosmailing_model::generate(&DemoConfig::default())` → `Model`.

Measured (release, 16 threads): 1M rows in ≈ 79 ms parallel, ≈ 230 ms sequential.
