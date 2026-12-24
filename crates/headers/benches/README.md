# crates/headers/benches

Criterion benchmarks (`harness = false`), run with `cargo bench -p whosmailing-headers`.

| Bench | Measures |
|---|---|
| `headers/from_simple` | `first_address` on `"Apple" <No_Reply@Notifications.Apple.com>` + registrable domain (target ≤ ~2 µs; measured 0.31 µs on 2026-12-03, Windows x86-64, one run: `cargo bench -p whosmailing-headers -- headers/from_simple`) |
| `headers/from_encoded_words` | `first_address` on a B + Q (ISO-8859-1) encoded name |
| `headers/to_list_10` | `parse_address_list` on a folded 10-recipient list with a group, encoded words, IP literal |
| `headers/split_block` | `split_header_block` on a 3-field CRLF block |
| `headers/block_end_to_end` | split + `first_address(From)` + `parse_date(Date)` + PSL (extra, not in spec §8) |
| `headers_hostile/<case>/<fn>/<size>` | SECURITY.md R5-1-scan (spec 04 §13): `first_address` and `parse_address_list` on hostile values of 1, 4, 16 and 64 KiB (`MAX_HEADER_BYTES`), throughput in bytes, so a super-linear pass shows as a falling MiB/s. Cases: `ipv6_empty` (`[IPv6:]` × n), `ipv6_quote_paren` (`@[IPv6:"](` × n), `bracket_starts` (`[A.B.` × n, 13,107 starts at 64 KiB), `ipv6_valid_list` (`a@[IPv6:::1], ` × n). Measured 2026-12-06 (Windows x86-64, one run, `cargo bench -p whosmailing-headers --bench parse -- headers_hostile`): no super-linear case (MiB/s flat from 1 to 64 KiB, or rising for `ipv6_valid_list/parse_address_list`, whose walk stops at `MAX_ADDRESSES`); worst at 64 KiB 0.38 ms (`ipv6_valid_list/parse_address_list`), then 0.24 ms (`ipv6_valid_list/first_address`) and 0.15 ms (`ipv6_empty`) |

`cargo bench -p whosmailing-headers --bench parse -- headers/` runs the typical cases only, `-- headers_hostile` the
hostile ones (about 2 minutes). The fixtures are asserted at startup so a parsing regression fails the bench instead of timing the
wrong thing. Back to the [crate README](../README.md).
