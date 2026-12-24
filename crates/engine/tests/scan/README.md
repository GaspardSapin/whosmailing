# `crates/engine/tests/scan`

## Purpose
The step-4 suites of `whosmailing-engine` (spec `docs/specs/04-scan.md` (working notes, not published) section 16, row `engine`, and the
QA suite `qa_step4`) as **one test binary**, `scan`: `main.rs` declares one module per former binary and includes the rig of
`tests/common` once. The grouping only keeps `crates/engine/tests/` under the 15-file volume rule of `make docs`; no test changed.
All offline: the fake Gmail, a plaintext credential directory, a temporary database. Every test ends with `assert_read_only` and
`assert_no_password_login`.

## Contents
| Module | Covers |
|---|---|
| `qa_step4.rs` | QA step 4 (39 tests, 1 `#[ignore]`d defect QA4-3): four cancels at different points then a resume equal an uninterrupted run row by row (also the live model, no chunk committed is fetched again); drops plus a cancel; cancel with no scan, late, twice, before the first chunk; a `UIDVALIDITY` change after a partial scan; the exact throttle boundary (7 survived, the 8th stops), series of 7 separated by completed chunks never stop, a permanent throttle stops in bounded time; `EXISTS` far below (row cap, `percent` never above 100), far above, 10,000,000 and 10,000,001; out-of-range options (0, 11, 255 connections; 0, 1, 49, 10,001 chunk) never panic or hang; the connection cap at 1 and 10; seven sparse or empty UID spaces tile `1..=UIDNEXT-1` once; every poison kind; daily budget edges (limit below one chunk, bytes already used today, a day change mid-run, bytes of failed attempts recorded); status sampled every millisecond (monotone, `percent` at most 99 while running, columns never move) and its JSON keys; busy and `scanBusy`; the lock held for the whole scan and released after cancel and failure; a dropped handle; unknown accounts and logout during a scan; hostile planned chunks; connection recycling, a silent server, `BYE` mid-scan, a grant revoked mid-scan (`authRevoked`), two accounts in one database, the constant mailbox name across languages, status and summary hammered by 8 tasks |
| `scan_e2e.rs` | step 4: 20,000 messages (30,000 sparse UIDs, 6 connections) equal the fake's ground truth row by row (database and live model), usage counter = bytes downloaded, ranges fetched once, connection cap, mailbox digest unchanged; an empty mailbox; the status while running; `scan_summary` and the account list from the database alone (no connection); a cancel is a clean stop |
| `scan_resume.rs` | cancel at 30 % then resume (no committed row lost or repeated, at most one chunk per connection fetched again), a second run downloads nothing, `restart`, cut connections (`DropMidFetch`) lose nothing, a `UIDVALIDITY` change between runs resets (`restarted`) and during a run fails with `imapProtocol`, a larger `UIDNEXT` plans only the tail |
| `scan_throttle.rs` | one throttle backs off (visible in the status), halves the gate and recovers; 8 throttles in a row stop `throttled` with progress saved and the next run completes; `BYE Too many` lowers the target; workers that cannot keep a connection retire and the scan fails with the last error |
| `scan_quota.rs` | a 1 MB limit stops at 90 % (`dailyBudget`), the counter equals the bytes; the same day downloads nothing, the next UTC day (injected clock) resumes with a fresh counter; a cancel still counts the bytes of abandoned attempts |
| `scan_hostile.rs` | a poisoned UID fails its chunk four times (state failed, `chunksFailed`), the next run completes; skipped responses are counted and never stored; `ExistsLie` low fails at the row cap (`imapProtocol`), high only skews the estimate; 40 % hostile headers never panic and regular rows stay exact |
| `scan_refusals.rs` | hidden `\All` / `\Sent` (`scanRefused` + reason, a hidden Trash only warns), a demo database, a mailbox over 10,000,000 messages, a held `<db>.lock` (`busy`, nothing touched, no connection), `scanBusy` for a second scan and for logout, unknown accounts, a revoked grant mid-scan (`authRevoked`, progress saved) |
| `scan_live.rs` | a 5 ms query loop on the live `Arc<RwLock<Model>>` sees monotone totals never below what was committed and never more than one chunk above it; `#[ignore]`d P8 to P10 figures at 100,000 messages |
| `scan_leaks.rs` | invariant I12: sentinel tokens and client secret, and the fake's own answer texts, are absent from every status, report, error, `Debug` text and database file of a normal, failed-chunk, throttled, failed and refused scan |

## Entry points and dependencies
`main.rs`; `whosmailing-engine` (feature `fake-endpoints`), `whosmailing-fake-imap`, `whosmailing-store`, `whosmailing-model`, `rusqlite`, `proptest`
(dev); the rig is `../common/mod.rs`.

## How to test
```sh
cargo test -p whosmailing-engine --test scan
cargo test -p whosmailing-engine --test scan qa_step4::                                  # the QA module only (`make qa-step4`)
cargo test --release -p whosmailing-engine --test scan scan_live::p8 -- --ignored --nocapture   # P8 to P10
```
