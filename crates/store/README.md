# whosmailing-store

SQLite persistence for WhosMailing, using `rusqlite` with bundled SQLite
(spec: `docs/specs/01-core-model.md` (working notes, not published) §5).

## Role

Opens the database (validation, pragmas, default per-user path via `directories`), applies schema
migrations tracked by `user_version`, saves a `whosmailing_model::Model` incrementally (dictionaries by watermark,
batched row upserts) and reloads it, and records scan state, IMAP usage and trash move batches.
Native only (not built for wasm).

## Contents

| Path | Contents |
|---|---|
| [`src/`](src/README.md) | `Store`, `StoreError`, schema/migrations, hardening (`harden.rs`), write path, load path, scan state, trash, usage |
| [`tests/`](tests/README.md) | `roundtrip_100k.rs`, `migrations.rs`, `incremental.rs`, `scan_state.rs`, `scan_resume.rs`, `lock.rs`, `accounts.rs`, `trash/` (one binary `trash`: the journal, the local removal, the step-7 QA), `oom.rs`, `hardening/` (one binary `hardening`: the hostile-file and adversarial suites, see its README), `measure_1m.rs` (ignored) |
| [`benches/`](benches/README.md) | `store.rs`: `store/write_100k`, `store/reload_1m` |

## Public API

- `Store::{open, open_existing, open_read_only, open_in_memory, default_path, schema_version}`
- accounts & mailboxes: `ensure_account` (refuses a 65th account), `ensure_mailbox`, `mailbox_state`, `set_mailbox_state`;
  step 3 accounts API: `list_accounts` (at most 64 rows, strictly increasing ids, else `Corrupt`), `account_by_email`, `account_email`
- rows (data always read from the `&Model`): `persist_rows`, `persist_chunk`, `persist_updates`,
  `delete_messages`, `save_model`, `load_model`
- resume: `plan_chunks`, `pending_chunks`, `reset_mailbox`; step 4: `list_mailboxes`, `chunk_summary`, `mark_chunk_failed`
  (state 2 = failed, by convention), `requeue_failed_chunks`, `checkpoint`; `DbLock::acquire(db_path)` (the `<db>.lock` sidecar:
  `Busy`, `LinkRefused`, `InvalidPath`, `Io`)
- usage: `add_imap_bytes`, `imap_bytes`, `set_quota`
- step 7 trash (spec 07 section 7.4, no schema change; replaces step 1's `create_trash_batch` and `set_trash_state`): `create_trash_plan` (items strictly ascending by `(mailbox, uid)`, one transaction that also supersedes the account's Drafts), `trash_move_digest` and the pure `digest_items` / `confirm_code` / `digest_to_hex` / `digest_from_hex` / `is_confirm_code`, `trash_move_rule_json`, `trash_move_set_classes` (`Gone`, `Protected`, `Failed`), `trash_move_mark_sending` (all or nothing), `trash_move_apply_moved` (one transaction: items `Moved`, `messages` and `attachments` rows deleted, `exists_count` lowered; nothing else), `trash_move_requeue`, `trash_move_counts`, `list_trash_move_batches`, `trash_move_discard_draft`, `trash_move_expire_drafts`, `draft_expired`; types `TrashMoveCounts`, `StateTotal`, `TrashBatchRow`; constants `MAX_TRASH_MOVE_ITEMS` (100,000), `MAX_RULE_JSON_BYTES` (64 KiB), `MAX_LISTED_BATCHES` (50), `DRAFT_LIFETIME_SECS` (24 h)
- additions beyond spec §5.3: `meta`, `set_meta`, `message_count` (under the time budget), `clear_model`, `quota`,
  `set_trash_move_batch_state`, `trash_move_batch_state`, `trash_move_items`
- types: `SaveStats`, `StoreError` (`#[non_exhaustive]`: `Sqlite`, `Io`, `SchemaTooNew`, `Corrupt`,
  `InvalidInput`, `NotFound`, `Timeout { secs, operation }`), `MailboxState`, `TrashMoveItem`, `ItemState`, `BatchState`;
  constants `BATCH_ROWS`, `SCHEMA_VERSION`, `MIGRATIONS`, `APPLICATION_ID`

Demo flow (what `whosmailing demo generate` needs):

```rust
let mut store = Store::open(&db_path)?;
if store.message_count()? > 0 { store.clear_model()?; }          // only with --force
let acc = store.ensure_account(&cfg.account)?;
let src = store.ensure_mailbox(acc, whosmailing_model::demo::DEMO_MAILBOX, 1)?; // 0 on a fresh DB
store.set_meta("demo_seed", &cfg.seed.to_string())?;
let stats = store.save_model(&model)?;                           // checkpoints the WAL
let model = store.load_model()?;
```

## Behaviour notes

- **Ids:** dictionary ids are pool ids; each pool is persisted above a watermark (`max(id) + 1`,
  read at open). Every write first checks that the model's pools extend the persisted ones (last
  persisted entry identical) and returns `InvalidInput` otherwise — call `clear_model` (or load the
  model from this DB) first. `load_model` rejects id gaps, duplicates, dangling ids, malformed
  label-set blobs and out-of-range values with `Corrupt`.
- **Transactions:** `IMMEDIATE`, ≤ `BATCH_ROWS` = 10,000 rows, cached prepared statements, only bound
  parameters. Watermarks advance only after `COMMIT`.
- **`persist_chunk`:** rows + `scan_chunks` done-mark in one transaction; an unplanned chunk is an
  error and rolls the rows back.
- **Tombstones** are never written (rows flagged `TOMBSTONE` are skipped); deletions go through
  `delete_messages`. Flags are stored without `TOMBSTONE`.
- **Attachments:** written for rows with a non-empty summary; `persist_updates` deletes the summary of
  a row that no longer has one; `load_model` ignores summaries whose message lacks `HAS_ATTACHMENT`.
- **Host -> domain links** learned after the host was persisted (`Dictionaries::intern_host`, first
  non-empty link wins) are written by the next persist call. The store remembers the ids of the
  persisted hosts whose `domain_id` is 0 (read at open with one small scan, kept in the watermarks)
  and compares them with the model on every write transaction: no model-side log is needed, and a
  host that stays unlinked costs one array lookup per write.
- **Display names** that arrive after their address was persisted are written from
  `Dictionaries::addr_name_dirty` (tracked by a log watermark). Do not drain that log between two
  persists of the same model, or the drained names are not written.
- **Mailbox ids** are allocated from 0 upward (`src` of the demo is 0), max 65,535.
- **Open order (QA-2):** a file is validated *before* anything is changed. Order: harden the
  connection, read `application_id` / `user_version` (foreign file -> `Corrupt`, newer schema ->
  `SchemaTooNew`), size check, exact-schema check, `PRAGMA quick_check`; only then `journal_mode =
  WAL`, the other pragmas and the pending migrations. A refused file stays byte-identical
  (`tests/hardening/hardening.rs::refused_files_are_left_byte_identical`).
- **Truncation (QA-4):** SQLite rounds a torn last page up and zero-fills it, silently altering
  cells. `open` requires the file size to be a whole number of pages and at least `page_count *
  page_size` (the second test is skipped while the `-wal` holds frames, which may legitimately extend
  the database). Violations -> `Corrupt`; this also covers stubs of a few bytes that some SQLite
  builds read as an empty database.
- **`PRAGMA quick_check(1)`** runs at open for databases up to 256 MiB. Measured cost: about
  3.3 ms/MiB, +150 ms on the 42.6 MiB 1M-row demo database. **Larger files skip it** on purpose
  (it would add about 0.9 s at 260 MiB and 3.4 s per GiB to every open); this is safe only because
  the reader does not trust the b-trees it walks (G12): the time budget is enforced by a watchdog
  thread (below), `load_model` requires strictly increasing keys and caps the row count by the file
  size, and SQLite still reports malformed pages while loading. Zero padding past 256 MiB therefore
  buys an attacker nothing: a 260 MiB file whose `messages` b-tree is a 5-level shared-page DAG
  (about 10^10 leaf visits) is refused with `Corrupt` in under 0.3 s, where it used to hang.
- **Hostile files (SEC-a):** the schema must contain exactly the objects of the migrations (compared
  by type, name, table and whitespace-normalised SQL against the migrations replayed in a private
  in-memory database): no view, trigger, extra table/index or altered definition (`Corrupt`; a
  `sqlite_stat1` left by `ANALYZE` is refused too). Only ASCII whitespace (space, tab, LF, FF, CR:
  what SQLite's tokenizer treats as a separator) is collapsed, and any non-ASCII character in a
  schema SQL text is `Corrupt` (G13: U+00A0 is an identifier character to SQLite, so folding it hid a
  `NOT<U+00A0>NULL` column). Every connection also gets `SQLITE_DBCONFIG_DEFENSIVE`, `TRUSTED_SCHEMA`
  off, views and triggers disabled, and `SQLITE_LIMIT_LENGTH` = 1 MiB. `load_model` rejects
  names/labels above 1,048,570 bytes and addresses, hosts and domains above 4 KiB (`Corrupt`); the write path
  refuses the same values (`InvalidInput`) so a database never holds what it cannot reload.
  **BUG-5:** `SQLITE_LIMIT_LENGTH` applies to the whole *record* of a row, not to the bound text: a
  `names` / `labels` row costs 6 bytes of record around the value (rowid-alias NULL, header size byte,
  a 4-byte serial type from 1,048,570 bytes on), so the cap is 1 MiB - 6 = 1,048,570 on both sides
  (`harden::MAX_TEXT_BYTES`; a name of 1,048,571..=1,048,576 bytes used to pass the check and fail with a
  raw `Sqlite(TooBig)`). A label set (4 bytes per member) is capped at 262,142 members for the same
  reason. Free texts the store binds for its caller (account email, mailbox name, `meta` key + value,
  special-use attribute: 4 KiB; the trash `rule_json` has its own 64 KiB cap, read back too) are `InvalidInput` above their cap,
  before anything is written. The unit test `value_limits_match_sqlite` checks every constant against
  SQLite itself, so a SQLite upgrade that changes the record layout fails a test, not a write.
- **Time budget and watchdog (G12):** every read of an untrusted file runs under a wall-clock budget
  (10 s + 1 s per 4 MiB of database): `identify`, the size check, schema verification, `quick_check`,
  the watermark reads, `load_model` and `message_count`. Two mechanisms enforce it. The progress
  handler (every 1000 VM instructions) stops loops of VM instructions. A per-connection **watchdog
  thread**, started with the connection and joined when the `Store` drops, calls
  `InterruptHandle::interrupt()` when the deadline passes (and again every 50 ms until the guard is
  dropped), which also stops operations that run inside one VM instruction and never consult the
  progress handler: `count(*)` (`OP_Count`) on shared pages ran for more than 150 s before. An
  interrupted pass returns `Corrupt` ("time budget exceeded"). If the thread cannot start, the open
  fails (`Io`).
- **Row bounds (G12):** `load_model` no longer runs `count(*)`. `Model::with_capacity` gets a hint
  of `min(file bytes / 32, 50,000,000)` rows (a real row takes about 35 bytes on disk; only a hint,
  the columns grow normally past it). Message rows must have strictly increasing `(mailbox_id, uid)`
  (`ORDER BY` follows the b-tree, so a duplicate or out-of-order key means damaged or shared pages)
  and there may be at most `file bytes / 10` of them: the smallest possible `messages` cell is 10
  bytes (length byte, header-size byte, eight one-byte serial types, no body) plus a 2-byte cell
  pointer, so `/ 10` never refuses a real file. The same strict order is required of the
  `attachments` rows and of the ids of hosts without a domain read at open.
- **Cumulative payload cap (G19):** `load_model` charges the length of every dictionary text and
  label-set blob against `db_bytes + wal size` (`harden::payload_cap`, `load.rs::Payload`) and fails
  with `Corrupt` ("values read exceed the N bytes of the database file") once the sum passes it. A
  legitimate file stores each value once inside its pages, so honest data is far below the cap; rows
  that share one overflow chain (each row yields up to 1 MiB from a few pages) are not. Reproduced
  with a 260 MiB file of 20,000 `names` rows over one 1 MiB chain: before, 12.25 GiB commit then a
  panic ("arena exceeds 4 GiB"); now `info` exits 3 in about 0.5 s with a peak working set of about
  496 MiB (the 260 MiB of values read before the cap trips, plus the arena's last doubling). The model
  side uses `StrPool::try_intern` / `Dictionaries::try_push_*`, so a full pool is `Corrupt`, never a
  panic.
- **Fallible allocation (G6):** the up-front row hint is reserved with `Model::try_reserve_exact` **after** the
  dictionaries are loaded (G19-opt: the hint is committed memory, and a file the dictionaries or the payload
  cap refuse never pays for it; peak commit of the G19 repro 1,098 -> 773 MiB; a failure just starts empty), rows grow through `Model::try_reserve` every 65,536 rows (never past the
  file-size row bound), and attachments, label-set members and the pools grow through `try_reserve`.
  A failed allocation is `Io` (`OutOfMemory`), not `Corrupt`; nothing aborts.
- **One snapshot (QA-1):** `load_model` reads the dictionaries, rows and attachments inside one
  deferred read transaction, so a writer on another handle cannot produce a mixed state.
- **Paths (SEC-b):** `open` makes the path absolute before SQLite sees it. The bundled SQLite is built
  with `SQLITE_USE_URI`, so a *relative* `file:x.db?mode=memory` used to be a URI (in-memory
  database, or `nolock=1`); now it is a plain file name. `":memory:"` as a path is a file name too
  (use `open_in_memory`).
- **Read-only open (SEC-c, G18):** `Store::open_read_only(path)` uses `SQLITE_OPEN_READ_ONLY` and never
  creates, migrates or switches the journal mode; same validation as `open`. A missing file ->
  `NotFound`; an empty/uninitialised file or an older schema -> `Corrupt`; a newer one ->
  `SchemaTooNew`; bad magic -> the `SQLITE_NOTADB` error SQLite gives. The 100-byte header is read by
  the store itself first (`harden::check_header_read_only`), so a refused foreign file no longer gets
  a `-shm` / `-wal` next to it, and a stray `-wal` beside a 0-byte file is not deleted. Exception: with
  a non-empty `-wal` the live `application_id` / `user_version` may exist only in its frames, so only
  the size and the magic are checked and SQLite decides. A healthy WAL database may still get its
  `-shm`/`-wal` (the main file is untouched).
- **`open_existing` (never creates):** `Store::open_existing(path)` is `open` for a database that must already
  exist: the same path handling, validation, hardening, pragmas and migrations, read-write, but it creates no
  directory, no file and passes no `SQLITE_OPEN_CREATE`. A missing file or directory -> `NotFound` (nothing is
  left behind); an existing empty file is initialised like `open` does. For callers that act on a database some
  other run owns (checkpointing the old file during `demo generate --force`) and must never create or adopt a
  file of their own. Tests: `tests/hardening/hardening.rs::open_existing_*`.
- **Out of memory (`SQLITE_NOMEM`):** SQLite running out of memory is `StoreError::Io` of kind
  `OutOfMemory` on every path (`From<rusqlite::Error> for StoreError`, so each `?`, plus `harden::map_hostile` /
  `hostile`), the same representation as the store's own failed allocations; `StoreError::Sqlite` never holds
  `ErrorCode::OutOfMemory`. Tests: unit `harden::tests::sqlite_nomem_maps_to_io_out_of_memory_everywhere`, and
  `tests/oom.rs`, which forces a real `NOMEM` with `PRAGMA hard_heap_limit` (process-wide and lower-only, hence
  its own test binary with one test).
- **NTFS streams (G17, Windows):** after making the path absolute, `open` and `open_read_only`
  refuse (`InvalidInput`) a `:` in any component after the drive prefix, so `file:plain.db` can no
  longer become the hidden alternate data stream `plain.db` of a 0-byte file `file`. Nothing is
  created. No effect elsewhere, where `:` is an ordinary name character.
- **Permissions and symlinks (SEC-d, G8, Unix):** missing directories are created with mode 0700, the
  database file with 0600 (SQLite copies the mode to `-wal`/`-shm`). An existing database and its
  `-wal`/`-shm` that are wider than 0600 are tightened to 0600 on read-write `open` (best effort: no
  error, no panic if it fails; regular files only, never through a symlink); `open_read_only` keeps
  every mode. **Directories:** only WhosMailing's own default data directory (the parent of
  `Store::default_path()`) is tightened to 0700. Any other existing directory keeps its mode, because it
  is the user's choice and may be `~/Documents`; so a database placed in a shared or world-readable
  directory of the user's own picking is protected by its 0600 file mode alone (limitation). `SQLITE_OPEN_NOFOLLOW` refuses a symlink as the database file (a dangling link is
  not followed to create its target); symlinked *directories* are resolved first, because SQLite
  refuses a symlink in any path component (macOS `/var`). No-op on Windows, which inherits the
  parent ACL.
- **Reparse points (G10, Windows):** `open` and `open_read_only` refuse (`InvalidInput`) a path whose final
  component is a symlink, junction or any reparse point (`symlink_metadata`, `FILE_ATTRIBUTE_REPARSE_POINT`),
  because SQLite's Windows VFS ignores `SQLITE_OPEN_NOFOLLOW`. A not-yet-existing path is fine.
  Directories earlier in the path may be links. A OneDrive "files on demand" placeholder is also a
  reparse point and is refused until it is hydrated to a plain file.
- **Reads outside open/load (F6):** `meta`, `message_count`, `mailbox_state`, `pending_chunks`,
  `trash_move_batch_state`, `trash_move_items`, step 7's `trash_move_digest`, `trash_move_rule_json`, `trash_move_counts` and `list_trash_move_batches`, `imap_bytes` and `quota` run under the same time budget
  (`Store::read_guard`) and map errors through `harden::map_hostile` (`Timeout` / `Corrupt`), so a damaged
  file cannot hang them. The two list reads require strictly increasing keys (`uid_lo` for `pending_chunks`;
  `(mailbox, uid)` for `purgatory_items`: a repeated or out-of-order key is `Corrupt`, so a replaying b-tree
  can never list an item twice), cap the rows at `database bytes / 10` and grow the result through
  `Vec::try_reserve` in chunks of 65,536 (`harden::push_bounded`; `Io(OutOfMemory)` on failure). Writes stay
  unarmed. Tests: `tests/hardening/guarded_reads.rs`, unit test `every_public_read_runs_under_the_budget`.
- **Time budget (G22):** an exceeded budget is `StoreError::Timeout { secs, operation }` ("reading
  <operation> from the database took longer than N s", the budget rounded up to whole seconds;
  `operation` is a `&'static str` noun phrase such as "the model", "the pending scan chunks" or "the
  message count", passed to `Budget::arm`), no longer `Corrupt`: slow storage (network share, cloud
  placeholder) is not proof of corruption.
  `Budget::arm` returns a guard that restores the deadline it replaced (progress handler and
  watchdog), so an inner guard no longer disarms the outer pass; the reported `secs` is the budget
  armed last on the thread (the outer one again once an inner guard drops).
- `u64` values (`gm_msgid`, `highest_modseq`) are bit-cast to `i64`; byte counters reject values
  above `i64::MAX` and `add_imap_bytes` saturates.

## Measurements (release, Windows, 16 threads, default 1M demo)

| Measure | Value |
|---|---|
| `save_model` 1M rows (100 tx + checkpoint) | 2.88 s (≈ 348k rows/s) |
| DB file after save | 44.7 MB (42.6 MiB, 44.7 B/row) |
| reload 1M (`open` + `load_model`), 5 runs | best 567 ms, median 635 ms, worst 730 ms |
| reload 1M after hardening (schema + size + `quick_check` + one-transaction load), same session as the figures in parentheses | best 392 ms, median 394 ms, worst 399 ms (before: best 271, median 281, worst 346) |
| reload 1M after G12 (no `count(*)`, watchdog thread, key-order check; `measure_1m`, two runs) | best 364 / 365 ms, median 367 / 366 ms, worst 367 ms (baseline of the same day: 390 / 394 / 399 ms) |
| reload target < 2 s | met → no memory-mapped snapshot (spec §5.3) |
| Criterion `store/write_100k` | 429 ms [394–466] |
| Criterion `store/reload_1m` | 682 ms [628–745] |

## How to test

The Unix-only tests (`tests/hardening/hardening.rs`, module `unix`) do not run on Windows; run them on Linux or
macOS (they passed under WSL Ubuntu).

```sh
cargo test -p whosmailing-store
cargo clippy -p whosmailing-store --all-targets -- -D warnings
cargo bench -p whosmailing-store
cargo test --release -p whosmailing-store --test measure_1m -- --ignored --nocapture
```
