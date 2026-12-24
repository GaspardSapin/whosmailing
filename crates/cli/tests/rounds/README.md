# whosmailing-cli / tests / rounds

The four oldest QA suites of the CLI, black-box tests of `demo generate`, `info`, `query`, `detail`, `bench` and the
`<db>.lock` replace lock. They lived in `tests/` as `qa_regress.rs`, `qa_round3.rs`, `qa_round4.rs` and `qa_round5.rs`;
they were moved here only to keep `tests/` under its file limit. Nothing in them changed.

Each file is still **its own test target under its old name** (a `[[test]]` entry with a `path` in `crates/cli/Cargo.toml`,
because Cargo does not discover files in a sub-folder):

```
cargo test -p whosmailing-cli --test qa_regress
cargo test -p whosmailing-cli --test qa_round3
cargo test -p whosmailing-cli --test qa_round4
cargo test -p whosmailing-cli --test qa_round5
```

Test counts (`-- --list`), identical before and after the move: 13, 8, 8, 11 (40 in all). No fake endpoint, no network, no
keyring, so plain `cargo test -p whosmailing-cli` runs them. One test is `#[ignore]`d: `qa_round4` `e04` (260 MiB, about 150 s,
`-- --ignored`). The old row of `qa_round5` below still names two ignored symlink defects; they no longer are (11 tests run).

Dependencies: `env!("CARGO_BIN_EXE_whosmailing")` only; no shared helper.

## Contents

### `qa_regress`

QA-3 regression of the fix commits: `--force` with a non-empty `.bak` directory (nothing changes), a `.bak` symlink (link and target untouched, backup goes to `.bak.1`), a read-only `.bak`, a 4-step chain of backups (generations kept as `.bak`, `.bak.1`, `.bak.2`, `.bak.3`, each loadable and byte-identical), `--force` on a `.bak`, on a database open elsewhere, and on crashed-writer files (never-checkpointed: fails closed); every human sub-command (`info`, `query` on 6 axes, `detail`, `demo generate`, `bench`, `headers parse` from/to/date) and 9 human + JSON error paths with hostile database strings AND hostile file names; odd spellings of out-of-range counts; `bench --db` on existing files / directories. The two former `#[ignore]` tests (`--force` WAL rows kept in the `.bak`, escaped clap usage errors) now run and pass
### `qa_round3`

QA-4 round-3 suite (8 tests). `--force` backup chain: a real 13-generation chain keeps every generation byte for byte in `.bak`, `.bak.1` .. `.bak.12` (`c01`); with `.bak` and `.bak.1`..`.bak.99` taken the old database lands in `.bak.100`, the next `--force` is `forceRefused` (exit 3, message names the cap, JSON and human) and changes nothing (`c02`); freed slots are refilled lowest first (`c03`); a directory, a stray `-wal` / `-shm`, a foreign file or a dangling link holding a slot is skipped and left alone (`c04`). IDN grouping end to end: 3 domains x 4..8 spellings plus a Cyrillic look-alike and an IP literal built with `whosmailing-headers` give exactly one model node per registrable domain, by sender and by host (`g01`), survive the store and the `query` binary (JSON, human, exit 4 for the Unicode label) (`g02`), and coexist with a generated 3,000-row demo model (`g03`). Windows only: `info`, `query`, `detail`, `demo generate [--force]` and `bench` on NTFS stream paths exit 3 and change nothing (`n01`). `StoreError::Timeout` cannot be provoked from the CLI (no command calls `Store::message_count`); see the store suite
### `qa_round4`

QA-5 round-4 suite (8 tests, 1 `#[ignore]`d). `c01` FOUR concurrent `--force` runs, 12 trials (all OSes; losers of the `<db>.lock` replace lock exit 3 `busy`, which is accepted): the original survives in exactly one non-empty `.bak*`, no placeholder, nothing outside the `race.db*` family, no exit 1, at least one run wins, the database left at the path is loadable and written by one of the runs (`hardening.rs` races two runs and checks only exit codes); `c02` `--force` on an absent path creates no backup, on a directory refuses untouched; `c03` `--force` on a damaged database (a page short, 100 bytes short, a garbage page) is exit 3, byte-identical, with no reservation left behind; `e01`..`e03` forged `messages` keys (swapped cells, repeated uid; patched at byte level with a minimal sqlite_schema walker, the test crate has no `rusqlite`) -> `info` / `query` / `detail`, human and JSON, exit 3 `corrupt`, empty stdout, file untouched, and `--force` backs the forged file up byte for byte; `e04` (`#[ignore]`, 260 MiB, about 150 s: two 75 s runs, JSON then human) a real stall: a shared-page `hosts` DAG makes the open-time read of unlinked hosts run until the 75 s budget, `info --json` exits 3 with code `timeout` and a message naming the database path, "the dictionary watermarks" and "75 s"; `j01` error JSON has exactly `code` / `message` / `exitCode`, and the reachable store failures (`notFound`, `corrupt`, `schemaTooNew`, `exists`, `forceRefused`, directory) never use the reserved `timeout` / `outOfMemory` codes. `outOfMemory` cannot be provoked from the binary on Windows (unit test in `src/db.rs`); on Linux `ulimit -v 160000` on `info --json` of a 1,000,000-row database gives exit 3 / `outOfMemory` (message names the database; other limits give `sqlite: out of memory`, code `sqlite`, or succeed).
### `qa_round5`

QA-6 round-5 suite of the `<db>.lock` replace lock (`2dbe58e`; 12 tests, 11 on Windows where `k10` is Unix-only; 2 `#[ignore]`d confirmed defects). `k01` a directory at `<db>.lock` (with / without an existing database, with / without `--force`, human and JSON): exit 3 `io`, nothing created inside, next to it or elsewhere, database byte-identical, no `.bak`; `k02` a read-only file there: exit 3 `io`, file and database untouched; `k03` a symlink to an existing file never changes the target or the link; `k05` a `<db>.lock` that already holds 5,000 bytes keeps them (no truncation) through create, `exists` and `--force`, and the directory holds exactly `db`, `db.bak`, `db.lock`; `k06a` / `k06b` a 3M-row generator is killed (as soon as its file exists, and while saving, over 8 MiB) after a probe run proved it holds the lock (`busy`): the rerun is never `busy` (at creation the half-made file is refused by `--force` as `forceRefused`, removed by hand, then the rerun works; while saving `--force` succeeds and the killed file becomes the `.bak`); `k07` the lock is per database and `info` / `query` never wait for it; `k08` a database named `x.db.lock` cannot dislodge the holder of `x.db`; `k09` relative path with no parent, unicode + space paths, parent created, parent that is a file; `k10` (Unix) lock `0600`, new parent `0700`. Defects (`-- --ignored`): `k03b` a symlinked `<db>.lock` is followed and the run exits 0 (expected: clean `io` error), `k04` a dangling `<db>.lock` symlink is followed and CREATES its target outside the database directory. Symlink tests need a privilege on Windows and skip themselves there; run them on Linux.
