# whosmailing-cli / tests / bench_attachments

The 1,000,000-message benchmark of the attachments pass (spec `docs/specs/06-attachments.md` (working notes, not published)
section 14, B5 to B13), one test binary `bench_attachments` (`main.rs`), ignored by default and built only with the cargo feature
`fake-endpoints` (the file is empty without it, so a plain `cargo test -p whosmailing-cli` compiles and skips it).

- **Run**: `make bench-attachments`, that is `CARGO_TARGET_DIR=target/bench-attachments cargo test --release -p whosmailing-cli --features
  fake-endpoints --test bench_attachments -- --ignored --nocapture`, with nothing else building (several minutes).
- **How**: the fake Gmail of the 1M measures runs in a separate process (this binary started again in child mode, `GenMode::Fast`,
  `--attach-percent 20`); `whosmailing scan` fills a template database, then every `whosmailing attachments --json` runs on a fresh copy in a
  second process (model loaded from the database). Measured: B6 (median of 3 passes, 6 connections), B8 (`peakRssBytes`), B10 (bytes per
  message), the up-to-date rerun, a hard kill at half and the exact rerun, B12 (`--rescan` reset alone and end to end), B5 (apply and
  persist 1,000-row windows through the public store and model API), and in process B7 (resume), B9 (queries on the live model) and B11
  (up to date on a reused and on a loaded model). B13 (bisection) uses an in-process fake of 10,000 messages so that its log can be read.
- **Output**: `docs/bench/<date>-attachments-<os>-<arch>.json` (see [`docs/bench/README.md`](../../../../docs/bench/README.md)); a missed
  gate fails the test after the file is written, so the exit code is cargo's 101.
- **Knobs**: `WHOSMAILING_BENCH_ATTACH_MESSAGES` (default 1,000,000), `WHOSMAILING_BENCH_ATTACH_RUNS` (default 3),
  `WHOSMAILING_BENCH_ATTACH_NO_RECORD=1` (do not write `docs/bench/`).
- **Shares** the harness of [`../support/`](../support/README.md) (B13 only).
