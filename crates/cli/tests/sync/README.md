# whosmailing-cli / tests / sync

The black-box suites of `whosmailing sync` and of `whosmailing scan` on a complete database (spec
`docs/specs/05-sync.md` (working notes, not published) sections 10, 13 and 16), grouped in one folder so that
`crates/cli/tests/` does not grow a file per suite. Both binaries are declared in `crates/cli/Cargo.toml` with
`required-features = ["fake-endpoints"]`: plain `cargo test -p whosmailing-cli` skips them.

| File | Binary | Content |
|---|---|---|
| `main.rs` | `sync_cli` | the crate root: `mod support` (shared harness, `../support/`), `cli`, `mutations`, `leaks` |
| `cli.rs` | `sync_cli` | usage errors and flag ranges, no `--restart`, a missing database (exit 3, nothing created), `--help`; against the fake: refusal of a never-scanned database (exit 8), an up-to-date sync, `scan` syncing a complete database, `--verify`, the human report, `busy` |
| `mutations.rs` | `sync_cli` | real changes made on the fake between two runs (read marks, labels, new mail, deletions, all at once), exit 9 on unreadable changes, every hostile `SEARCH` answer, no `CONDSTORE`, a changed `UIDVALIDITY`, the daily budget, Ctrl-C (Unix); every test ends with the fake's read-only oracles |
| `leaks.rs` | `sync_cli` | the sentinel leak test of a sync (invariant I23): tokens built with `concat!`, a hostile label text, no secret or peer text in any output or file |
| `bench.rs` | `bench_sync` | the 1,000,000-message benchmark: the fake Gmail in a separate process per scenario (a mutation plan applied at start), the real `whosmailing sync --json` on fresh copies of one scanned database; ignored by default, run it with `make bench-sync` |
| `qa_step5.rs` | `sync_cli` | QA step 5 (11 tests, `--test sync_cli qa_step5::`): the exact key set of every level of the `--json` envelope, a scan report with `sync: null`, refusals that download nothing (`noCompleteScan`, `fullScanNeeded`, exit 8), a lying `EXISTS` (exit 8, nothing deleted, the rerun finishes), `--restart` accepted by `scan` and refused by `sync`, an up-to-date run under 16 KB for any flags, a failed tail chunk (exit 9 then 0), a hard kill mid-run (base unchanged, lock free, exact rerun), progress lines, the human report without control characters, `scan status` after a sync |

Run: `cargo test -p whosmailing-cli --features fake-endpoints --test sync_cli`, or `make bench-sync` (release, own
`CARGO_TARGET_DIR=target/bench-sync`, writes `docs/bench/<date>-sync-<os>-<arch>.json`). Knobs of the benchmark:
`WHOSMAILING_BENCH_SYNC_MESSAGES`, `WHOSMAILING_BENCH_SYNC_RUNS`, `WHOSMAILING_BENCH_SYNC_NO_RECORD=1`.
