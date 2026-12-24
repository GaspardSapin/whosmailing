# `app/src-tauri/tests/qa`

## Purpose
The QA suites of the desktop shell, written from the specs (steps 2 to 9). They were moved out of `tests/` only to
keep that folder under the 15-file rule of `make docs`; nothing else changed. Cargo does not discover files in a
subfolder, so every suite is a `[[test]]` entry of `../../Cargo.toml` with its original target name:
`cargo test -p whosmailing-app --test qa_shell` and the `make qa-stepN` targets work as before.

## Contents
| File | Contents |
|---|---|
| `qa_step8.rs` | QA step 8 (spec 08 D5, I44, I52): the platform gate of the desktop Trash: off the `NATIVE_CONFIRM_VERIFIED_PLATFORMS` list no request that carries a confirm code reaches the engine (the engine is not even built, no confirmer is handed over, a run already in the scan slot keeps running), the platform name is matched exactly, the dry run and the plan work everywhere and say `nativeConfirm: false`, the webview has no other door to a move |
| `qa_accounts.rs` | QA step 3: the account core under concurrency over an engine model with a real busy slot: 16 simultaneous starts give one login and 15 `authBusy` (10 rounds), cancel and poll storms, 20 start/cancel cycles, a deaf login answers within the settle bound, the address forwarded byte for byte and capped in bytes, extreme account ids, a factory that fails then works; a cancel during a start in flight cancels that login (fixed in `abf2f5f`; the test is active) |
| `qa_scan.rs` | QA step 4 (14 tests): 16 simultaneous `scan_start` over an engine that runs one scan at a time give one scan and 15 `scanBusy` (10 rounds, status and cancel storms, the slot follows the winner); extreme account ids; a failing engine factory; the idle snapshot keys; the `ScanRequest` wire shape (one unsigned integer, no path can reach the engine); `init(account)` on a garbage file, an empty file, a directory, a hostile address and file name (sanitized, no path on the wire), a WAL database (main file byte-identical after five loads); a poisoned live lock is `internal`, never a panic; a live session answers exactly like a fixed one on the same model, with the 256-character search cap on both; queries during 10,000 appends never deadlock; the other sources after a failed account init |
| `qa_sync.rs` | QA step 5 (7 tests, `make qa-step5`): the exact camelCase keys of `ScanStatus.sync` and the stage names, the defaults of the new fields (a scan, no sync, revision 0), hostile `kind`, `revision`, `stage` and counters are errors, a full sync status holds only enum names (I23), seventeen commands and permissions and none for sync, the lock-down unchanged (CSP, no fake feature in the shell), a live session consistent while a writer applies read-state updates, tombstones and a compaction (readers retry on `staleGeneration`, the final totals equal a fixed session) |
| `qa_trash.rs` | step 7, spec 07 sections 11.1 and 16 (11 tests): over an in-process fake engine, `trash_plan` forwards exactly the account, the `Query` and the `PathStep`; a dry run has no code and a move forwards it untouched; the run lives in the scan slot (`scan_status`, `scan_cancel`); a malformed batch id or code is refused before the engine is built; a refused start leaves the running handle alone; every refusal has its wire code and `details.reason`; unknown fields (`includeStarred`, `limit`, `path`, `mailbox`, `uids`...) are rejected; the shell calls the engine with the default options; no fake endpoint, no plugin |
| `qa_attachments.rs` | QA step 6 (9 tests, `make qa-step6`): the closed `run` enum on the wire (38 refused requests, no `rescan`, window, limit, path or mailbox field), the shell sets the mode and nothing else on `ScanOptions`, the exact camelCase keys and types of `AttachmentsStatus`, `attachmentsDoneAt` and hostile wire values, only enum names in an attachments status (I28), seventeen commands and permissions and none for the pass, the lock-down files, a live session that never shows an impossible split while a writer applies attachment batches |
| `qa_shell.rs` | QA of step 2: the cross-layer digest on the parallel core (constant `0xfbbb73b93168a8d8`, shared with the bridge QA suite and the wasm test), database round trip, hostile sources and environment, reload concurrency, the decision S2-Q1 (opening a WAL database may leave SQLite's own `-wal` and `-shm` and nothing else), and the 1M timings (budgets asserted in release builds only) |
| `qa_app_password.rs` | QA step 9 (spec 09 sections 11 and 15): the two app-password commands over the in-process fake engine: bad and oversized arguments, a password that is not a string is never echoed, the 2 s rule of the page command, `authBusy`, the DTO keys. |
| `qa_confirm.rs` | step 7 (spec 07 section 14): the native confirmation window's answer mapping, text, cool-down and one-window rule, over its presenter seam. |

## Entry points
`cargo test -p whosmailing-app --test qa_<name>`; every file locates the shell with `env!("CARGO_MANIFEST_DIR")`, so no
path depends on the folder.

## Dependencies
The shell crate and its dev setup (`../../Cargo.toml`); no support module is shared between the suites.

## Tests / usage
`make qa-step3` to `make qa-step9` run the relevant ones; `make ci-app` runs all.
