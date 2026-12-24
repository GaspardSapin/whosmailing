# crates/store/tests

Integration tests of `whosmailing-store` (spec §11 "store").

| File | Covers |
|---|---|
| `common/mod.rs` | helpers: field-by-field model comparison, `query_level` on the 6 axes, temp DB paths |
| `roundtrip_100k.rs` | 100k demo rows: save → reopen → load gives identical columns, pools, side tables, label sets, attachments, `Model::eq`, `query_level` (6 axes + drill), `node_detail`, `stats`; WAL truncated after `save_model` |
| `migrations.rs` | creation from empty (pragmas, `application_id`, 15 tables), reopen idempotence and watermarks, `SchemaTooNew`, foreign/garbage files, 18 corruption cases (id gaps, duplicates, dangling ids, out-of-range and mistyped values, bad label-set blobs) → `Corrupt` |
| `incremental.rs` | two batches + late display name == one-shot save; `persist_updates` (flags, labels, attachments added/removed); delete + tombstone + compact == reload |
| `scan_state.rs` | accounts, mailbox ids from 0, `MailboxState` round trip, chunk planning/resume/reset, unplanned `persist_chunk` rolls back, IMAP usage (saturating), quota |
| `lock.rs` | step 4: `DbLock` (the sidecar, `Busy` without waiting, per-database, parent directories, existing bytes kept, a directory at the lock path, a colon on Windows, a second process getting `Busy` and the lock released when the holder is killed; Unix only, compiled out on Windows: symlink / dangling symlink / FIFO refused, 0600 and 0700 modes, read-only file) |
| `scan_resume.rs` | step 4: `list_mailboxes`, `chunk_summary`, `mark_chunk_failed`, `requeue_failed_chunks` (counts, bounds, hostile out-of-range values and unknown states are `Corrupt`, idempotence, a done chunk is never downgraded), the failed-chunk round trip, `uidvalidity` change plus `reset_mailbox`, proptest: plan then persist in any order gives the same database; `#[ignore]`d P4 timing |
| `accounts.rs` | step 3 accounts API (spec 03 section 7): `list_accounts` order, lookups, the 64-account bound on `ensure_account`, a file with more rows or out-of-order rows is `Corrupt`, read-only open |
| `trash/` | step 7 (spec 07 section 7), **one test binary** `trash` (`main.rs` declares `journal`, `apply` and `qa_step7`, see its [README](trash/README.md)): the batch and item journal (22 tests: lifecycle, `create_trash_plan`, digest, counts, Draft expiry, forged rows), the byte-level diff of `trash_move_apply_moved` (invariant I40, 7 tests) and the QA suite of `make qa-step7` |
| `oom.rs` | forced `SQLITE_NOMEM` (`PRAGMA hard_heap_limit`, own binary because the limit is process-wide and lower-only): `set_meta` and `meta` fail with `Io(OutOfMemory)`, not `Sqlite` |
| `hardening/` | one test binary, `hardening` (`main.rs` declares the modules): the hostile-file, hardening and adversarial suites, see [`hardening/README.md`](hardening/README.md) |
| `measure_1m.rs` | `#[ignore]`d 1M measurement (save, reload, DB size) |
| `sync_state.rs` | step 5 (spec 05 sections 8.1 to 8.3), 8 tests: the sync columns (`highest_modseq` up to `2^53 - 1`, `uidnext`, `exists_count`, `last_sync_at`, `max_uid`) round trip and survive a reopen with `last_full_scan_at` untouched, an absent base stays absent; `persist_updates` updates rows in place and a batch holding a bad row writes nothing, a no-op update is harmless; a tombstone is not a deletion until `delete_messages`, which is idempotent, ignores unknown keys, removes exactly its keys across several 10,000-key transactions and touches neither `scan_chunks`, mailbox state, meta nor accounts; a forged negative `exists_count` is still `Corrupt` |
| `qa_step4.rs` | QA step 4 (17 tests): a proptest drives plan, persist, fail, requeue and reset against a naive oracle (`chunk_summary`, `pending_chunks`, idempotent requeue, an unplanned persist writes nothing); `bytes` at `i64::MAX` and two such chunks summing past it; the top of the UID space; reversed and re-planned chunks; `imap_usage` saturation and the extremes of day; `reset_mailbox` leaves another mailbox alone; extreme `MailboxState` values round trip; `checkpoint` truncates the WAL and repeats; a read-only handle refuses every scan write and leaves the file byte-identical; `open_existing` creates neither file nor directory (the lock creates its parent); nine hostile chunk rows and seven hostile mailbox rows never panic, are never promoted to pending; 16 threads racing for `DbLock` give one winner and 15 `Busy`; 1,000 acquire / drop cycles on a path with spaces and accents; odd lock paths inside a temp dir; the lock file stays empty and is never deleted |
| `qa_step5/` | QA step 5 (7 tests, one binary `qa_step5`, see its README): 18 forged sync columns are `Corrupt` or read sanely, never a panic; a base above `i64::MAX` is refused or reads back; `delete_messages` with empty, duplicate and foreign keys and 80,000 keys (linear); `persist_updates` edge cases and idempotence; a tombstone is never persisted; 200 state rewrites leave the scan time and chunks alone |
| `compat_0_10.rs` | spec 11 I97: a database written by 0.10.0 ([`fixtures/`](fixtures/README.md)) opens read-only and read-write with no write and no migration; the account and the Draft batch are read and the confirm code is recomputed identically |
| `qa_rename.rs` | QA of spec 11 (D3): the default database path ends with `whosmailing.db` under the new folders (computed only, nothing opened or created) |
| `qa_step6.rs` | QA step 6 (10 tests, `make qa-step6`): `reset_attachments` clears exactly the two bits and the mailbox's `attachments` rows (a byte-level diff of every other column and table, idempotent, `NotFound` for an unknown mailbox, another mailbox untouched), the I27 diff of 1,500 rows written by `persist_updates` windows, a bad row writes nothing of the window, the `rev` and `done_at` hints under 17 hostile values and the limits (saturation, per-mailbox keys, read-only), the row counts for any flag pattern, 11 forged `attachments` rows (`Corrupt` or ignored, never a wrong entry) and forged flags |


The `persist_chunk` crash simulation (transaction dropped by a panic just before `COMMIT`, then the
file reopened) is a unit test in `src/write.rs` because it uses a crate-private fault-injection hook.

```sh
cargo test -p whosmailing-store
cargo test -p whosmailing-store --test hardening qa_round4:: -- --ignored   # the 75 s stalls (one module of the binary)
cargo test --release -p whosmailing-store --test measure_1m -- --ignored --nocapture
```

`trash/qa_step7.rs` (QA step 7, module `qa_step7::` of the binary `trash`): the digest against an independent SHA-256 of the bytes of spec 07 section 7.3 (proptest), hex parsers, the 24 h boundary, exact plan caps, hostile ids, a random walk over every journal operation checked against the transition table and "a row is deleted exactly when its item becomes `Moved`", four connections racing on one batch, a read-only handle, bounded keys, and every field of the digest-v2 record (24 flips, two samples). `a_done_batch_cannot_be_reopened_by_the_state_setter` was an ignored confirmed defect and runs since the fix.
