# `crates/imap/benches`

Criterion benchmarks (`harness = false`) of `whosmailing-imap`, run with `cargo bench -p whosmailing-imap --bench fetch`.

## Contents
| File | Contents |
|---|---|
| `fetch.rs` | P1 of spec `docs/specs/04-scan.md` (working notes, not published) section 13: the FETCH response parser on one core. `fetch/parse_1m` feeds ten commands of 100,000 responses (about 600 bytes each, shaped like Gmail's, about 60 MB in all) in 4 KiB chunks through the same `FetchReader` the session uses; target at least 200 MB/s and 300,000 responses/s, gate 100 MB/s. `fetch/imap_proto_100k` is the spike of decision D3, for the record and not a gate: the `imap-proto` parser that `async-imap` calls, over the same responses already cut apart. Step 5 (spec 05 section 13): `fetch/changes_1m` is S10, ten commands of 100,000 changes responses of about 112 bytes (target at least 300,000 responses/s); `fetch/search_1_5m` is S9, 75 commands of one 20,000-UID line (1.5 million UIDs, 4 KiB pieces; target at least 20 M UIDs/s, gate 5 M). Step 6 (spec 06 section 14): `fetch/structure_1m` is B1, ten commands of 100,000 structure responses of a mixed shape (plain, alternative, mixed with a PDF, related with inline images, a forwarded message; about 450 bytes each, 4 KiB pieces; target at least 100 MB/s and 250,000 responses/s, gate 50 MB/s); `fetch/structure_hostile/*` is B2, a depth bomb, 10,000 and 100,000 parts, a 1 MiB name literal, two 700 KiB literals, 20,000 parameters and 10,000 extension items between two good responses (each at most 5 ms, the scratch never above its 1,024 leaves) |

`trash.rs` is B3 of spec `docs/specs/07-trash.md` section 13: `trash/uidset_encode_100k` (`from_sorted` + `to_text` of the 200 sets of 500 UIDs of a 100,000-message batch; target at least 2 M UIDs/s, measured about 30 M UIDs/s), `trash/uidset_parse_100k` (the same texts parsed back, about 185 M UIDs/s) and `trash/ids_parse_100k` (200 commands of 500 ids responses of about 70 bytes in 4 KiB pieces through the `FetchReader`; target at least 100 MB/s, measured about 420 MiB/s; one run on a shared machine).

The bench reaches the reader through the `fetch_harness` module of the crate (`src/fetch/harness.rs`), which exists only for
tests and benches. A whole `async-imap::uid_fetch` cannot be compared: `clippy.toml` forbids calling it outside `src/raw.rs`.

## Entry points
- `cargo bench -p whosmailing-imap --bench fetch` and `--bench trash` (the first lines of the output report MB/s and responses per second).

## Dependencies
`criterion` (dev-dependency, already in the workspace), `whosmailing-imap`. No network, no file.

## Tests / usage
```sh
cargo bench -p whosmailing-imap --bench fetch
```
Figures are one run on a shared development machine; the end-to-end scan figures are in [`docs/bench/`](../../../docs/bench/README.md).
Back to the [crate README](../README.md).
