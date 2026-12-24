# whosmailing-cli / tests / trash_cli

The black-box suites of `whosmailing trash plan | apply | status | discard` (spec
`docs/specs/07-trash.md` (working notes, not published) sections 10 and 16), in one folder so that
`crates/cli/tests/` does not grow a file per suite. The binary is declared in `crates/cli/Cargo.toml` with
`required-features = ["fake-endpoints"]`: plain `cargo test -p whosmailing-cli` skips it. `args.rs` (binary `trash_args`) has no
such requirement: usage errors (a missing `--db`, a malformed code, a bad `--chunk`, `--demo`), the real-account rail
(exit 2 before anything is opened), a missing database (exit 3, nothing created), `--help` (test flags hidden) and, in
a build without the fake, the refusal of `--fake-gmail`; the unit tests of `src/cmd/trash.rs` run there too.

| File | Binary | Content |
|---|---|---|
| `main.rs` | `trash_cli` | the crate root: `mod support` (shared harness, `../support/`), `flow`, `leaks` |
| `args.rs` | `trash_args` | no fake, runs in every build: usage errors, the real-account rail, a missing database, `--help`, the refusal of `--fake-gmail` in a build without the fake |
| `flow.rs` | `trash_cli` | against the fake in trash move mode: plan JSON checked against the fake's ground truth, a plan that needs no network, a dry run that writes nothing (no `SELECT`, no `UID MOVE`), the move (Trash, rows, `exists_count`, a clean next sync), a repeated move, a wrong code, `--max`, `--include-starred`, a partial move (exit 9 then 0), a refused move (exit 8), `status`, `discard`, `busy`; every test ends with the fake's oracles |
| `leaks.rs` | `trash_cli` | the sentinel leak test: no token, secret or peer text on stdout, stderr or in any file left next to the database |

Run: `cargo test -p whosmailing-cli --features fake-endpoints --test trash_cli`. No test uses `--real-account` or a
production endpoint.

`qa.rs` (module `qa`, QA step 7): the JSON shapes of the spec's example key by key, a repeated dry run, a mismatch (exit 8, the Draft stays a Draft), a process killed in the middle of a move and then finished by the same command, two processes racing for one batch, hostile `--node` text and numeric edges (no raw escape in any output, no connection opened by a usage error), an empty `status`, the human move report.

`qa_amend.rs` (module `qa_amend`, QA step 7 round 2): the dry run of a batch planned with `--include-starred` (code, warning, `starredProtected: false`, exit 0), a protected batch has neither, `--confirm` is the whole confirmation and a draft is still protected, the exit codes of the refusals (0, 2, 8), a hidden Trash (`FakeAccount::hide_trash`, the `fake-gmail --profile hidden-trash` profile) is exit 8 with the log read-only.

`s7_12.rs` (module `s7_12`, audit 30 finding S7-12): three slices with the first stuck behind `ViewDelay(60_000)`: exit 9, the reason says how many messages Gmail still shows and how many messages are still to move or to check and never "done" or "failed", the report says "not finished" with a `remaining` line, `trash status` has a WAITING column, one `UID MOVE` only (about 12 s, the default waits).

`qa_obs.rs` (module `qa_obs`, QA of the observation fix, real time with the default waits): the user's story of 2026-12-22 through the real binary (items left `Failed` after a stale view, then (a) a rerun, (b) a sync then a rerun, (c) a dry run that reports 0 verified and 0 gone and a rerun after it), view delays of 0.5, 3, 9 and 15 s (the last gives exit 9 and a rerun that finishes), a process killed in each wait of the observation and the same command finishing, and the stderr reason of the 0.9.0 outcome ("Gmail still shows", never "failed").

`s7_13.rs` (QA-OBS-1): a one-slice batch behind `ViewDelay(60_000)` ends all `Failed`; once the fault is cleared the dry run checks 0 and prints the `unchecked` line, its JSON keys are unchanged, and the confirmed run ends 0 with no second `UID MOVE`.
