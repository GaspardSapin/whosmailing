# whosmailing-cli / tests / bench_trash

The 1,000,000-message benchmark of the Trash move (spec `docs/specs/07-trash.md` (working notes, not published)
section 13, B1 to B12, and since the amendment of 2026-12-22 B14 and B15), one test binary `bench_trash` (`main.rs`), ignored by default and built only with the cargo feature
`fake-endpoints` (the file is empty without it, so a plain `cargo test -p whosmailing-cli` compiles and skips it).

- **Run**: `make bench-trash`, that is `CARGO_TARGET_DIR=target/bench-trash cargo test --release -p whosmailing-cli --features
  fake-endpoints --test bench_trash -- --ignored --nocapture`, with nothing else building (several minutes, about 2 GB of scratch
  databases under `target/bench-trash-*`, removed at the end).
- **How**: the fake Gmail runs in a separate process (this binary started again in child mode, `GenMode::Fast`, trash move mode on, fixed
  tokens). `whosmailing scan` fills a template database; the bench picks the node with the most plannable rows at or under 100,000 (no
  domain of the Fast fake is that large: the candidates are the label, year and domain levels, read filter off or `read`) and plans it
  in process. A real move changes the fake, so **each real move gets a new fake process** (same seed) and a fresh copy of the planned
  database. When a fake stops it runs the oracles (`assert_read_only` for the phase without a move, `assert_trash_moves_only` with the
  planned UIDs otherwise, `assert_no_password_login`) and prints its counts (moves, UIDs moved, `SELECT`s, Trash size).
- **Measured**: B1 (the work of `freeze` through the public model API, its count checked against the engine's plan; the engine's
  plan end to end on a loaded and a reused model), B2 and B12 (store calls on copies of the planned database), B4 (an in-process dry
  run, and both verifications of a real run), B5 and B7 (`whosmailing trash apply --confirm --json`: `durationMs`, `peakRssBytes`;
  `CliConfirm` answers at once), the split of an in-process move (start, first verification, second verification and commit, moves)
  with an instant `ScriptedConfirmer` and B8 (a `query_level` loop every 10 ms on the live model meanwhile), B6 (the steps of
  `record_moved` per 500-UID slice through the public API: store time, write-lock hold, compactions), B9 (a CLI move killed half way,
  resumed by a new in-process engine: call to the first `UID MOVE`), B10 (a one-message plan on a reused model) and B11 (the CLI dry
  run end to end; its fake must log no `SELECT` and no `UID MOVE`).
- **B14 and B15** (amendment of 2026-12-22, added by QA, never run by QA): B14 starts a fake whose view of All Mail lags 3 s behind a
  move (`WHOSMAILING_BENCH_TRASH_VIEW_DELAY_MS`, read by the child) and moves a plan of about 2,000 messages (the node nearest to it among
  501 to 5,000): every item moved, none failed, one `UID MOVE` per slice, at most 10 s of waiting per slice, the slices one after
  the other (the run lasts at least slices x 3 s). B15 puts a copy of the planned database in the state of the first real use (batch
  aborted, every item failed, every row local; through `Store::set_trash_move_batch_state` and `trash_move_set_classes`) against a fake
  that already holds the whole batch in its Trash and times `whosmailing trash apply --confirm`: every item moved, `movesSent` 0,
  target 5 s, gate 10 s. Both add a block (`b14`, `b15`) to the result file. They have a few minutes of their own.
- **Not here**: B3 (`cargo bench -p whosmailing-imap --bench trash`), B13 (the shell's `render_text`).
- **Output**: `docs/bench/<date>-trash-<os>-<arch>.json` (see [`docs/bench/README.md`](../../../../docs/bench/README.md)); a missed
  gate, a wrong count or a failed oracle fails the test after the file is written, so the exit code is cargo's 101.
- **Knobs**: `WHOSMAILING_BENCH_TRASH_MESSAGES` (default 1,000,000), `WHOSMAILING_BENCH_TRASH_RUNS` (CLI moves, default 1),
  `WHOSMAILING_BENCH_TRASH_NO_RECORD=1` (do not write `docs/bench/`).
- **Never** the real account or a production endpoint: every command passes `--fake-gmail`.
