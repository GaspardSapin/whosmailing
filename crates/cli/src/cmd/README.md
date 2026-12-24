# whosmailing-cli / src / cmd

One module per sub-command; `mod.rs` dispatches and loads the model source
(`--db PATH` through the read-only `db::load`, or `--demo COUNT` generated in memory after
`ensure_rows_fit`, the fallible-allocation preflight shared with `demo generate` and `bench`).

| File | Command |
|---|---|
| `demo.rs` | `demo generate`: generate, `create_and_save`, report |
| `query.rs` | `query`: `Model::query_level` |
| `detail.rs` | `detail`: `Model::node_detail` |
| `info.rs` | `info`: schema version, `ModelStats`, file sizes, load time |
| `headers.rs` | `headers parse`: `parse_address_list` / `parse_date` |
| `bench.rs` | `bench` (parent: generate + write, spawns the child) and hidden `__bench-load` (reload, RSS, query timings) |
| `auth/password_input.rs` | where an app password enters the CLI: one bounded stdin line or the hidden prompt, and the pre-clap guard that refuses a password written as an argument |
| `auth/mod.rs` | `auth client`, `login`, `status`, `logout` over `whosmailing-engine` (one of the two callers of `EngineConfig::production`) |
| `imap.rs` | `imap folders`, `imap examine` (the other caller of `EngineConfig::production`) |
| `scan.rs` | `scan` and `scan status` (spec 04 section 9): flags to `ScanOptions`, progress lines on stderr every 2 s, Ctrl-C (clean stop; a second press quits), the human and `--json` reports, exit 9; the third caller of `EngineConfig::production` |
| `sync.rs` | `sync` (spec 05 section 10): `scan.rs`'s run loop in mode `SyncOnly` |
| `trash.rs` | `trash plan | apply | status | discard` (spec 07 section 10): `plan` and `status` are local, `discard` takes `<db>.lock`, `apply` runs the engine's Trash move through `scan.rs`'s `drive` loop (a dry run without `--confirm`; a move against the production endpoints also needs `--real-account`, refused with exit 2 before anything is opened); never calls `EngineConfig::production` (it uses `scan::engine_for`) |
| `attachments.rs` | `attachments` and `attachments status` (spec 06 section 11): `scan.rs`'s run loop in mode `Attachments`; `status` is local (read-only store, no engine) |
| `accounts.rs` | shared by `auth`, `imap` and `scan`: database path, the `--fake-gmail` gate (`check_fake_allowed`), engine configuration, the per-command runtime, the account selector, the human folder table |

`auth/mod.rs`, `imap.rs` and `scan.rs` are the only files that name `EngineConfig::production` (invariant I5, scanned by `crates/net/tests/network_surface.rs`); `accounts.rs` receives the constructor as a function argument.


