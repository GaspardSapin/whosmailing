# whosmailing-cli / src

Source of the `whosmailing` binary (see the [crate README](../README.md) for commands and exit codes).

| File | Contents |
|---|---|
| `main.rs` | parse arguments, run the command under `catch_unwind`, report errors, map exit codes |
| `args.rs` | `clap` derive definitions (demo, query, ..., `auth`, `imap`, the hidden `--fake-gmail`); `parse_seed`; `MAX_COUNT` (50,000,000); the login timeout bounds |
| `error.rs` | `CliError` (usage 2, store 3, query 4, check 5, engine 6/7/8 or 3/2/1, internal 1), `exit_for_code`, `from_engine` and its JSON form |
| `resolve.rs` | `parse_axis`, `parse_label_step` (`axis=label`), `resolve_step` (`Model::resolve_key`), `build_query` |
| `output.rs` | stdout writer (broken pipe tolerated), pretty JSON, `sanitize` / `display_path` (terminal-safe escaping), `Table`, byte/number/date/ms formatting, `LevelResult`/`NodeDetail` renderers |
| `rss.rs` | peak RSS per OS and current RSS; the only module allowed `unsafe` (FFI) |
| `db.rs` | `whosmailing-store` façade: `load` (read-only open), `create_and_save`, `lock_target` (`<db>.lock` replace lock through `whosmailing_store::DbLock`, `busy`), `imap_bytes` (today's download counter for `scan status`), `check_new` / `prepare_new` (`--force`: WhosMailing-only, WAL checkpoint, `.bak` / `.bak.N` rename), `file_sizes`, `From<StoreError>` |
| [`cmd/`](cmd/README.md) | one module per command |
