# Benchmarks

The product was called MailScan until 0.10.0 (renamed WhosMailing, spec 11): recorded results keep the old name; the
commands to run today use the new one.

The benchmark tables of steps 1 to 7, moved from the old `README.md` in step 8 (spec 08 D15) without change. Raw result files are in [`bench/`](bench/README.md); how to run each benchmark is in `DEVELOPMENT.md` (working notes, not published). Figures come from one run on a shared development machine.

## Benchmarks

Command: `cargo run --release -p whosmailing-cli -- bench --count 1000000 --json --check`
(`make bench-1m`). Raw results, one file per day:
[`docs/bench/2026-12-03-windows-x86_64.json`](bench/2026-12-03-windows-x86_64.json) (latest, after the
IPv6 header redesign of rounds 9-10) and
[`docs/bench/2026-12-02-windows-x86_64.json`](bench/2026-12-02-windows-x86_64.json) (step 1 baseline); the step-2 wasm result is in the subsection below.

**Machine** (both runs): a Windows 11 x86-64 PC, 8 cores / 16 threads, Rust 1.99.1, release profile (fat LTO),
16 rayon threads. **Each figure comes from one run on a shared development machine** that also runs
other work, so read the figures as an order of magnitude. The 2026-12-03 run is 10 to 30 % slower than
the 2026-12-02 one; between the two, the store and the model gained their hardening (time-budgeted and
size-capped reads, dictionary checks) and the header parser was rewritten, so one run each cannot tell
that cost from machine noise. Every target is still met by a wide margin. Step 3 changed no hot path (it added the
accounts API of the store and new crates), so no benchmark was re-run for it and the recorded files are unchanged.
Step 4 added the scan, measured in its own subsection below; it did not re-run `make bench-1m`.

| Measure (1,000,000 demo messages) | 2026-12-03 | 2026-12-02 | Target |
|---|---|---|---|
| Generate the demo in memory | 38 ms | 34 ms | n/a |
| Write to SQLite (100 transactions + checkpoint) | 882 ms (1.13 M rows/s), database 44.7 MB | 777 ms (1.29 M rows/s), database 44.7 MB | n/a |
| Reload from SQLite (`open` + `load_model`, median of 3) | **244 ms** | 223 ms | < 2 s |
| Peak RSS with the model loaded (generator excluded) | **96 MB** (61.9 MB after load, 83 MB peak while writing) | 93 MB (59.7 MB after load, 78 MB peak while writing) | < 150 MB |
| Slowest query or detail, max of 20 iterations | **9.1 ms** (`level/sender`) | 7.8 ms (`level/sender`) | < 200 ms |

Per-axis query latency, 20 iterations after one warm-up (p50 / max, milliseconds):

| Query | p50 (12-03) | max (12-03) | p50 (12-02) | max (12-02) |
|---|---|---|---|---|
| `level/domain` | 1.481 | 1.721 | 1.130 | 1.288 |
| `level/sender` | 8.313 | 9.117 | 7.278 | 7.804 |
| `level/subdomain` | 1.468 | 1.759 | 1.188 | 1.479 |
| `level/year` | 1.184 | 1.332 | 1.033 | 1.180 |
| `level/label` | 2.176 | 3.310 | 1.565 | 2.113 |
| `level/message_top_domain` | 1.246 | 1.703 | 0.853 | 0.976 |
| `drill/domain_sender` | 4.810 | 6.005 | 3.861 | 5.097 |
| `filter/unread_sent_domain` | 0.644 | 0.750 | 0.438 | 0.602 |
| `search/sender_gmail` | 6.272 | 8.781 | 5.701 | 6.219 |
| `detail/top_domain` | 3.445 | 4.035 | 2.863 | 3.425 |

All three targets of the requirements are met on both days, with the memory-mapped snapshot that the
spec kept in reserve not needed. Header parsing, the part that the IPv6 redesign touched, is measured by
the Criterion micro-benchmark `headers/from_simple`: about 0.31 µs per `first_address` + registrable
domain on 2026-12-03 (target about 2 µs; `cargo bench -p whosmailing-headers -- headers/from_simple`).
Criterion micro-benchmarks (`make bench`, about 5 minutes) and their figures are in the crate READMEs
([`crates/model`](../crates/model/README.md), [`crates/store`](../crates/store/README.md),
[`crates/headers`](../crates/headers/benches/README.md)). Only Windows x86-64 has a recorded result so far;
add a file for another machine with `make bench-1m`.

### Step 2: the UI engine on 1,000,000 messages

Command: `make bench-wasm` (`node app/scripts/bench-wasm.mjs`, after `make wasm-pkg`). Raw result:
[`docs/bench/2026-12-04-wasm-node-windows-x86_64.json`](bench/2026-12-04-wasm-node-windows-x86_64.json).
It times the real wasm engine in Node 24.19.0 (no browser, no DOM) on the same machine as above, 20 iterations
per query after two warm-up runs, at the UI limit of 200 nodes. **One run on a shared development machine**,
like every figure in this file; the QA runs of the same day gave the ranges in the last column.

| Measure (1,000,000 demo messages) | Recorded run (2026-12-04) | QA runs, same day |
|---|---|---|
| Initialization in wasm (generate the demo and build the model; 3 runs, the median is kept) | **242 ms** (462, 199, 242 ms) | 242 to 306 ms |
| Level query or drill, p50 over the 10 recorded shapes | 1.9 to 12.7 ms | 1.6 to 12.6 ms |
| Slowest query or detail, max of 20 iterations | **17.2 ms** (`search/sender_gmail`) | n/a |
| Engine file `mailscan_wasm_bg.wasm` | **2.09 MB** (2,088,158 bytes; target < 4 MB) | n/a |
| Wasm linear memory after init | 63.4 MB | n/a |
| Largest level JSON (200 nodes) | 59.5 KB (target < 80 KB) | n/a |

Desktop core: the Tauri shell runs the same `Session` natively (with `rayon`). The QA test
`cargo test -p whosmailing-app --release --test qa_shell level_changes -- --nocapture` (the first run builds the
shell in release, about 2 minutes) prints the timings of 6 query shapes on 1,000,000 messages. Run on
2026-12-04: initialization 55 ms, level-change p50 from 1.1 ms (`year`) to 9.5 ms (`sender`), slowest max
10.6 ms; the QA run of the same day printed 60 ms and 1.4 to 9.9 ms. These figures are printed by the test, not
recorded in a JSON file, and the test asserts a 200 ms budget in release builds only.

JavaScript bundle of the web build (`npm run build --prefix app`, Vite sizes in kB = 1,000 bytes): the main chunk
is 331 kB, **103.9 kB gzip** (the QA run of the same day measured 103.6 kB), the
worker chunk 6.5 kB, the wasm file 2.09 MB (762 kB gzip), the CSS 24.9 kB (5.5 kB gzip), and the fonts are separate
files.

**Not measured yet:** the end-to-end time from a click to the painted treemap inside a webview (JSON
parse, layout, Canvas paint, WebView2 scheduling). The figures above stop at the engine; the UI adds work
on top of them that nobody has timed.

### Step 4: the scan of 1,000,000 messages

Command: `make bench-scan` (`crates/cli/tests/bench_scan.rs`, spec 04 section 13). Raw result:
[`docs/bench/2026-12-08-scan-windows-x86_64.json`](bench/2026-12-08-scan-windows-x86_64.json) (the 2026-12-07 file, with chunks of 5,000 to 10,000 messages, is kept: 1.94 s, 116.6 MB). It runs
`mailscan scan` against the **fake Gmail**, in a separate process, on loopback with TLS, `GenMode::Fast`, on the same
machine as above and over a 3-run median. **One run on a shared development machine**, like every figure in this file.
It measures our code (parser, queue, writer, model, SQLite), not Gmail: real Gmail will be slower (network, its own
limits). The scan was run on one real Gmail account (one user); a mailbox near 1,000,000 messages has not been scanned for real.

| Measure (1,000,000 fake messages) | Recorded run (2026-12-08, chunks of 1,000 messages) | Target |
|---|---|---|
| Scan, 8 connections (median of 3; min to max) | **2.47 s** (2.40 to 2.66 s), about 405,000 msg/s, 149 MB/s | < 30 s (gate 60 s) |
| Scan, 1 connection / 4 connections | 4.09 s / 2.50 s | n/a |
| Peak RSS, 8 connections (1 connection) | **89.2 MB** (82.0 MB) | < 150 MB |
| First chunk in the model after start | 17 ms | < 2 s |
| Live query, p95, 3 shapes in turn at 2 Hz during the scan | 1.6 ms | < 200 ms (gate 400 ms) |
| Live query, p95 / max, stress loop every 10 ms | 1.1 ms / 19.4 ms | n/a |
| Scan time with the 2 Hz query loop compared with without | 0.2 % | <= 10 % |
| Resume of a half scan (cancelled at 516,870 messages): before the first FETCH | 327 ms (no chunk fetched twice) | <= 1.5 s |

Every target and gate was met (`targets` in the JSON, `missedGates` empty). The fake keeps a pool of 8,192 distinct
messages, so the dictionaries of the model stay small: a real mailbox costs more memory and slower queries than
shown here. The FETCH parser alone (P1) is the Criterion bench `cargo bench -p whosmailing-imap --bench fetch`
([`crates/imap/benches`](../crates/imap/benches/README.md)); the header-parser hostile-input benches are in
[`crates/headers`](../crates/headers/benches/README.md).

**Re-run of 2026-12-22 with the app-password comparison (step 9, spec 09 I77 and section 14).** Raw result:
[`docs/bench/2026-12-22-scan-windows-x86_64.json`](bench/2026-12-22-scan-windows-x86_64.json). Same command, which now also
signs a second database in with `auth login --app-password-stdin` (the fake's constant through a pipe; the fake accepts both
methods for the same account, so both run against the **same fake process in the same session**) and scans 1,000,000 messages
with 6 connections (the product default) 5 times with each method, alternated, the first of each pair alternating too. After
every run the fake's command log (connection, verb and SASL mechanism only, never the SASL data) is read back. **One run on a
shared development machine; the fake only, no real app password was used.**

| Measure (1,000,000 fake messages) | 2026-12-22 | Target |
|---|---|---|
| Scan, 8 connections, OAuth (median of 3; min to max) | **1.67 s** (1.66 to 1.69 s), about 598,000 msg/s, 220 MB/s | < 30 s (gate 60 s) |
| Scan, 1 connection / 4 connections | 2.97 s / 1.60 s | n/a |
| Peak RSS, 8 connections (1 connection) | **90.3 MB** (82.5 MB) | < 150 MB |
| First chunk in the model after start | 11 ms | < 2 s |
| Live query, p95 at 2 Hz / stress loop p95 and max | 1.0 ms / 1.1 ms and 28.2 ms | < 200 ms (gate 400 ms) |
| Scan time with the 2 Hz query loop compared with without | +2.4 % | <= 10 % |
| Resume of a half scan (cancelled at 518,906 messages): before the first FETCH | 304 ms (0.6 chunk fetched twice) | <= 1.5 s |
| **I77** scan, 6 connections, OAuth (median of 5; min to max) | **1.687 s** (1.658 to 1.703 s), peak RSS 87.2 MB | reference |
| **I77** scan, 6 connections, app password (median of 5; min to max) | **1.695 s** (1.655 to 1.731 s), peak RSS 86.6 MB | within 15 % of OAuth |
| **I77** app password compared with OAuth | **+0.5 %** | <= 15 % (recorded, not a gate) |
| **I77** worker connections authenticating at the same time (largest per run; median over the runs) | OAuth 3 to 4 (median 4), app password 1 to 4 (median 3) | a gate that serializes allows at most 2 |

Every gate and target was met (`missedGates` empty, `targets.i77_app_password_within_15pct` and
`targets.i77_workers_not_serialized` true). Each run opened 7 connections (the preparatory connection, then 6 workers); in every
app-password run all 7 authenticated with `PLAIN`, each accepted at the first attempt (7 attempts, no refusal, no retry), and in
every OAuth run all 7 with `XOAUTH2`. **The workers do not serialize after the preparatory connection:** in 3 of the 5
app-password runs 3 or 4 worker authentications were in progress at once (between a worker's `AUTHENTICATE` and its next
command), which a gate that lets one connection at a time through cannot produce (it allows at most 2: the next `AUTHENTICATE`
and the previous connection's next command both follow the same `OK`); OAuth workers, never gated, showed 3 to 4. The overlap
is noisy because an authentication on loopback lasts well under a millisecond, so a run that shows 1 or 2 proves nothing either
way. The 8-connection scan is faster than the 2026-12-08 figure (1.67 s against 2.47 s); the cause was not investigated
(machine load and the code of steps 5 to 9 both differ), so read it as an order of magnitude, not as an improvement. The `Fast` fake's caveat holds, and real
Gmail with an app password is unmeasured (spec 09 section 19).

### Step 5: the sync of 1,000,000 messages

Command: `make bench-sync` (`crates/cli/tests/sync/bench.rs`, spec 05 section 13). Raw result:
[`docs/bench/2026-12-13-sync-windows-x86_64.json`](bench/2026-12-13-sync-windows-x86_64.json). It runs the real
`mailscan sync --json` on a fresh copy of one scanned database of 1,000,000 messages (the model is loaded from the
database at every run, a second CLI process) against the **fake Gmail** after a mutation plan, 8 connections, on loopback
with TLS, `GenMode::Fast`, same machine as above, median of 3. **One run on a shared development machine.** It
measures our code, not Gmail; the fake's small dictionaries flatter memory.

| Scenario (1,000,000 fake messages) | Median | Downloaded | Target |
|---|---|---|---|
| S1 nothing changed | 1.08 s | 1.7 KB | < 2 s, gates 4 s and 16 KB |
| S2 1 % read-state changes (10,000) | 1.32 s | 1.0 MB | < 4 s, gates 10 s and 3 MB |
| S3 10,000 new messages | 1.13 s | 3.7 MB | < 3 s, gates 8 s and 6 MB |
| S4 1 % deletions (10,000) | 1.30 s | 7.2 MB | < 6 s, gates 15 s and 12 MB |
| S5 all three at once | 1.77 s | 12.0 MB | < 9 s |
| S6 every message changed | 3.63 s | 103 MB | < 12 s |
| S7 peak RSS, worst scenario (S6) | 108 MB | | < 150 MB (gate) |

Every target and gate was met (`missedGates` empty). A missed gate fails the test, so the exit code is cargo's 101.

### Step 6: the attachments pass over 1,000,000 messages

Command: `make bench-attachments` (`crates/cli/tests/bench_attachments/main.rs`, spec 06 section 14). Raw result:
[`docs/bench/2026-12-14-attachments-windows-x86_64.json`](bench/2026-12-14-attachments-windows-x86_64.json). It runs the
real `mailscan attachments --json` on fresh copies of one scanned database of 1,000,000 messages against the **fake
Gmail** (separate process, `GenMode::Fast`, 20 % of messages with attachments, loopback TLS), 6 connections, same machine as
above. **Figures come from one run on a shared development machine**; they measure our code, not Gmail, and the fake's
small dictionaries flatter memory.

| Measure (1,000,000 fake messages) | Result | Target |
|---|---|---|
| B6 full pass, median of 3 | 4.03 s (3.87 to 4.03 s, about 248k rows/s) | < 30 s, gate 60 s |
| B8 peak RSS | 99.5 MB (123.8 MB for `--rescan`) | gate 150 MB |
| B10 downloaded | 453 B per message (283,031 messages with attachments, 680,092 parts) | 350 to 550 B |
| B5 apply and persist | 371k rows/s | > 100k rows/s, gate 60k |
| B7 resume after a cancel | 715 ms before the first window, nothing fetched twice | < 1.5 s |
| B9 live queries during the pass | p95 6.2 ms at 2 Hz, slowdown 1.1 % | p95 under 200 ms, slowdown under 10 % |
| B12 `--rescan` reset | 685 ms (store), 0.1 ms (model); 5.14 s end to end | < 6 s |
| B13 one oversized UID | 21 requests and 13.1 MiB extra in its window (8 spread UIDs: 21 requests per window) | at most 21 requests, 16 MiB |
| B11 up-to-date rerun, reused model | **514 ms** before the start returns | < 100 ms: **missed** |

Every gate was met (`missedGates` empty). B11 is a target, not a gate, and it was missed: each store open costs about 230
to 240 ms on 1,000,000 rows (the open-time validation of `SECURITY.md`) and the start opens it twice. Nothing was changed
for it. An up-to-date rerun downloads nothing (1.41 s end to end).

### Step 7: moving mail to Trash over 1,000,000 messages

The feature was called Purgatory until 0.10.0: the raw result files and the dated commands below keep that word.

Command: `make bench-trash` (`crates/cli/tests/bench_trash/main.rs`, spec 07 section 13). Raw result:
[`docs/bench/2026-12-21-purgatory-windows-x86_64.json`](bench/2026-12-21-purgatory-windows-x86_64.json). It plans a node of
a scanned 1,000,000-message database (98,541 messages planned, 198 slices of at most 500) and runs `mailscan purgatory apply`
against the **fake Gmail in purgatory mode** (separate process, `GenMode::Fast`, loopback TLS; a new fake for every real move),
same machine as above. **Figures come from one run on a shared development machine** (two earlier runs the same day gave the same
picture); they measure our code, not Gmail, and the fake's small dictionaries flatter memory. Nothing here was run against a real account.

| Measure (98,541 of 1,000,000 fake messages) | Result | Target |
|---|---|---|
| B1 selection and protections (the work of `freeze`) | 7.0 ms (engine plan end to end 1.00 s loaded, 685 ms on a reused model) | < 150 ms, gate 300 ms |
| B2 `create_purgatory_plan` + digest | 331 ms + 43.6 ms | < 1 s, gate 2 s |
| B4 verification (18 MB read each) | 227 ms; second verification and commit 236 ms; dry run 1.35 s | < 4 s, gate 8 s |
| B5 `mailscan purgatory apply --confirm` | 2.93 s end to end (198 moves; 3.45 s in process) | < 24 s, gate 48 s |
| B6 local removal | 1.06 s (store 961 ms, model 94 ms), longest write-lock hold 16.5 ms | < 2.5 s, hold < 20 ms |
| B7 peak RSS of the CLI move | 92.4 MB | gate 150 MB |
| B8 live queries during the move | p95 2.2 ms (max 11.9 ms) | p95 under 200 ms |
| B9 a CLI move killed at 49,500 moved, then resumed | 1.28 s to the first `UID MOVE` | < 3 s, gate 6 s |
| B11 CLI dry run | 1.29 s, no `SELECT` and no `UID MOVE` in the fake's log | < 4.5 s |
| B12 digest | 3.2 ms (vector), 35.8 ms (from the store) | < 60 ms |
| B10 plan of a one-message node, reused model | **641 ms** | < 50 ms: **missed** |

Every gate was met (`missedGates` empty). B10 is a target, not a gate, and it was missed: `Store::open_existing` alone costs
about 280 ms on 1,000,000 rows (the open-time validation of `SECURITY.md`) and the plan opens it, reads the fingerprint and
cancels the account's earlier draft. Nothing was changed for it.

**Version 0.9.1 (2026-12-22, commit `e316901`, fake data, Windows 11 x86-64).** The observation of a move now reads a fresh
view (one more `NOOP` per slice, new connections when a slice is still shown). Same command, same node and same machine; raw
result [`docs/bench/2026-12-22-purgatory-windows-x86_64.json`](bench/2026-12-22-purgatory-windows-x86_64.json) (`missedGates`
empty). **One run on a shared development machine**, so differences of a few hundred milliseconds are noise.

| Measure | 2026-12-21 (0.9.0 code) | 2026-12-22 (0.9.1) | Target |
|---|---|---|---|
| B5 move of 98,541 messages, `mailscan purgatory apply --confirm` end to end | 2,932 ms | **2,991 ms** | < 24 s, gate 48 s |
| B5 the same in process | 3,452 ms | **2,804 ms** | |
| B7 peak RSS of the CLI move | 92.4 MB | **92.4 MB** | gate 150 MB |
| B6 local removal | 1.06 s | 917 ms (longest write-lock hold 10.7 ms) | < 2.5 s, hold < 20 ms |
| B10 plan of a one-message node, reused model | 641 ms | **526 ms: still missed** | < 50 ms |
| B14 every view 3 s late, 1,977 messages in 4 slices | not measured | **17.1 s** (4.3 s per slice), 0 failed, 4 `UID MOVE` | at most 10 s of waiting per slice |
| B15 98,541 failed items already in the Trash, rerun | not measured | **1.9 s**, 0 `UID MOVE` sent, all 98,541 recorded moved | < 5 s (gate 10 s) |

B14 and B15 are the two scenarios added for the first real move: B14 shows a late view costing waiting time but no failure and
no second move; B15 is a batch already in the Trash, at the size of the cap, finished without sending anything. B10 is still
missed for the reason above. Not run on GitHub Actions, WSL or macOS for 0.9.1.
