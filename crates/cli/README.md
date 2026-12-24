# whosmailing-cli

Command-line interface of WhosMailing; builds the binary `whosmailing`
(specs: `docs/specs/01-core-model.md` (working notes, not published) §7–8 for the demo, query and
benchmark commands, `docs/specs/03-auth-imap.md` §9 for `auth` and `imap`).

## Role

Drives the model, header parser and store from the shell: generates demo databases, runs
aggregation queries and node details (`--json` for machine output), prints store info, debugs the
header parser and runs the end-to-end benchmark (generation, write, reload, query latency, peak RSS).
Since step 3 it also signs in to Gmail accounts (`auth`: OAuth client, login, status, logout) and reads
their mailbox list and one mailbox's counters over IMAP (`imap`), always read-only, through
`whosmailing-engine` (the same orchestration the desktop shell uses, so `--json` prints exactly the DTOs
the UI receives).
Non-interactive; diagnostics on stderr; output in English.

## Contents

| Path | Contents |
|---|---|
| `build.rs` | build script (step 8, spec 08 P1, D10): composes the long `--version` text (version, license, where the source is, the notices file) into `OUT_DIR/long_version.txt`, included by `src/args.rs`. The repository URL is read from `WHOSMAILING_REPOSITORY_URL` **at build time only**: unset or empty gives the neutral text; a value that is not a valid `https://` URL (200 bytes at most, printable ASCII, no userinfo, no query) fails the build with a message that names the rule, never the value. No URL is written in any tracked file (check 9 (f)) |
| `src/main.rs` | entry point, panic → exit 1, error report, exit-code mapping |
| `src/args.rs` | `clap` definitions (every command and flag) |
| `src/error.rs` | `CliError` and the exit codes |
| `src/resolve.rs` | `axis=label` parsing and resolution to `PathStep`, query assembly |
| `src/output.rs` | JSON / human tables, `sanitize` (terminal-safe escaping of every human-output string), byte/number/date formatting, broken-pipe tolerant stdout |
| `src/rss.rs` | peak/current RSS (`windows-sys`, `/proc/self/status`, `libc::getrusage`); the only `unsafe` |
| `src/db.rs` | façade over `whosmailing-store`: read-only load, create + save demo, `--force` validation, per-database `<db>.lock` replace lock (`whosmailing_store::DbLock`), WAL checkpoint and `.bak` rename, file sizes, `StoreError` → exit 3 |
| `src/cmd/` | `demo`, `query`, `detail`, `info`, `headers`, `bench` (+ hidden `__bench-load`), `auth`, `imap`, `scan`, `sync`, `attachments` (+ `accounts`, their shared plumbing); `trash` |
| `tests/cli_smoke.rs` | runs `CARGO_BIN_EXE_whosmailing` on a 20k demo in a temp dir whose name has a space |
| `tests/qa_step8.rs` | QA step 8 (spec 08 P1, P8, D6, D10, I55), black box: `auth client --import FILE` never prints the secret (human and `--json`, success and every failure), refuses a `web` client, a flat file, a BOM, UTF-16, duplicate keys, a directory or device, a file over 64 KiB, leaves the old `oauth-client.json` byte-identical and no temporary file after any failure, private permissions, paths with spaces and accents, two imports at once; the long `--version` and `-V`; the build script's refusal of an invalid `WHOSMAILING_REPOSITORY_URL`; the setup hint of a missing client. The user's real config folder is never read (`--config-dir` is a temporary folder) |
| `tests/auth_cli.rs` | `auth` / `imap` checks that need neither the fake Gmail nor the network: usage errors, `auth client` on the environment and `auth client --import` (step 8; the secret is never printed), invalid addresses, missing databases, refusal of `--fake-gmail` by a build without the feature |
| `tests/scan_cli.rs` | step 4: usage errors and bounds of the `scan` flags (exit 2), a missing database (exit 3, nothing created), hidden flags, refusal of `--fake-gmail` by a default build; with `fake-endpoints`, the scan against the fake Gmail (report, status, resume, `--restart`, exit 8 and 9, `busy`, Ctrl-C) |
| `tests/sync/` | step 5: the `sync_cli` binary (`cli.rs`, `mutations.rs`, `leaks.rs`: flags, refusals, real changes on the fake, hostile answers, exit codes 0, 8 and 9, the sentinel leak test) and the ignored 1M benchmark `bench_sync` (`bench.rs`, `make bench-sync`, writes `docs/bench/<date>-sync-<os>-<arch>.json`) |
| `tests/auth_imap.rs` | (feature `fake-endpoints`) the `auth` and `imap` commands against the fake Gmail: login, status, folders, examine, logout, ambiguity, errors and exit codes 2/3/6/7/8, Ctrl-C (Unix) |
| `tests/auth_leaks.rs` | (feature `fake-endpoints`) the sentinel leak test: sentinel tokens and client secret never reach stdout, stderr, the database, its side files or any `Debug` / `Display` text |
| `tests/support/` | the harness of the two suites above (fake Gmail in process, child process with a captured stderr, the simulated browser) |
| `tests/hardening.rs` | security hardening: `--force` safety, escaped human output, count cap, read-only commands, private bench temp dir |

## Commands

Global flag: `--json` (any position) — machine output on stdout; errors become
`{"error": {"code", "message", "exitCode"}}` on stderr (usage errors detected by `clap`, exit 2,
stay plain text, escaped like all human output: control, bidi and zero-width characters of echoed
arguments become `\u{..}`, line breaks are kept; `--help`/`--version` print on stdout, exit 0). Paths are plain arguments (quote them in a
shell when they contain spaces).

| Command | Flags | Output (`--json`) |
|---|---|---|
| `demo generate` | `--db PATH` (required), `--count N` (1..=50,000,000, default 1,000,000), `--seed S` (decimal or `0x…`, default `0x4D41494C5343414E`), `--force` | `{path, count, seed, genMs, saveMs, rowsWritten, transactions, dbBytes, stats}` |
| `query` | source + query flags | `LevelResult` |
| `detail` | source + query flags + `--node AXIS=LABEL` (axis = current level) | `NodeDetail` |
| `info` | `--db PATH` | `{path, schemaVersion, dbBytes, walBytes, loadMs, stats}` (`stats` = `ModelStats`) |
| `headers parse` | `--field from\|to\|date`, `--value RAW` | from/to: `[{name, local, domain, addr, registrable}]`; date: `{unixSecs, day, utc}` (nulls when unparsable) |
| `bench` | `--count N` (1..=50,000,000, default 1,000,000), `--seed S`, `--db PATH`, `--keep`, `--iterations K` (default 20), `--check` | see below |
| `auth client` | none | `{source: "env"\|"file"\|"none", path, clientIdSuffix}` |
| `auth login` | `--email ADDR` (required), `--db PATH`, `--no-browser`, `--timeout SECS` (30..=900, default 300), `--app-password-stdin`, `--app-password-prompt` (see below) | `{account, folders: FolderList, database, createdDatabase, clientSource}` |
| `auth status` | `--email ADDR`, `--db PATH`, `--check` | `{database, accounts: [{account, token: TokenStatusView\|null}]}` |
| `auth logout` | `--email ADDR` (required), `--db PATH` | `{email, revoked, credentialsDeleted}` |
| `imap folders` | `--email ADDR` or `--account ID`, `--db PATH` | `{account, folders, missingSpecialUse, dropped, capabilities}` |
| `imap examine` | `MAILBOX` or `--special-use all\|archive\|drafts\|flagged\|important\|junk\|sent\|trash`, `--email`/`--account`, `--db` | `ExamineView` |
| `scan` | `--db PATH` (required), `--email ADDR` or `--account ID` (optional when the database has one account), `--connections N` (1..=10, default 6), `--restart`, `--verify` (for the sync a complete database gets), `--daily-limit-mb N` (default 2,500; the scan stops at 90 %), `--no-progress`; hidden `--seed N`, `--chunk N`, `--fake-gmail FILE` | `{report: ScanReport, database, peakRssBytes, durationMs}` |
| `sync` | `--db PATH` (required), `--email`/`--account`, `--connections N`, `--daily-limit-mb N`, `--verify`, `--no-progress`; hidden `--seed N`, `--chunk N`, `--fake-gmail FILE`; no `--restart` | same document, `report.status.kind == "sync"` and `report.status.sync` filled |
| `attachments` | `--db PATH` (required), `--email`/`--account`, `--connections N` (1..=10, default 6), `--daily-limit-mb N`, `--rescan`, `--no-progress`; hidden `--seed N`, `--window N`, `--fake-gmail FILE`; no `--restart`, no `--verify` | same document, `report.status.kind == "attachments"` and `report.status.attachments` filled (step 6, spec 06 section 11; exit codes as `scan`: 0 done or up to date, 8 refused, 9 stopped or windows given up) |
| `trash plan` | `--db PATH` (required), `--email`/`--account`, the query flags of `detail` (`--group-by`, `--path`, `--box`, `--read`), `--node AXIS=LABEL` (required), `--max N` (1..=100,000, default 100,000), `--include-starred` (CLI only) | local (no network, no keyring): freezes the node into a draft batch; prints count, size, period, what the protections left out, the ten largest messages, the confirm code and the expiry; `--json` = `{plan, database, durationMs}` (step 7, spec 07 section 10) |
| `trash apply` | `--db PATH`, `--batch N` (required), `--confirm CODE` (12 lower-case hex), `--real-account`, `--no-progress`; hidden `--seed`, `--chunk 1..=500`, `--fake-gmail FILE` | **without `--confirm`: a dry run** (read-only verification, writes nothing, prints what would move and the code); with it, the move to Gmail's Trash; against Google's servers `--confirm` also needs `--real-account` (exit 2 otherwise, before anything is opened). Resumable, Ctrl-C is a clean stop. Exit codes: 0 done or dry run printed, 2 usage, 3 store, `busy`, `scanBusy`, 6, 7, 8 `trashRefused` or `imapProtocol`, 9 stopped, or Gmail still shows some messages in All Mail after the move (they may already be in the Trash; the `failed` counter counts them; rerun the same command: it observes them first, so it is safe). After such a slice no other is sent: the report says "not finished" (never "done"), prints `remaining N messages still to move or to check`, and `trash status` has a WAITING column that includes messages sent whose outcome is not known yet). A dry run on a batch whose items were sent earlier and are now absent (they reached the Trash while the run saw them as still there) checks none of them and prints `unchecked N messages sent earlier and now absent from All Mail: they most likely reached the Trash; a confirmed run records them as moved without sending anything` (human text only, JSON unchanged) |
| `trash status` / `trash discard` | `--db PATH`, `--email`/`--account`; `status --batch N` (optional), `discard --batch N` (required) | local: the batches with their counts; a draft that was never confirmed becomes `aborted` (anything else is refused with exit 8) |
| `attachments status` | `--db PATH` (required), `--email`/`--account` | local, no network, no lock, no keyring: rows, scanned, unscanned, with attachments, the four-kind split and the date of the last complete pass; `--json` is a CLI-local document |
| `scan status` | `--db PATH` (required), `--email`/`--account` | `{account, summary: ScanSummary\|null, bytesToday, dailyLimitBytes}` |
| `__bench-load` (hidden) | `--db PATH`, `--iterations K` | child report (internal) |

Source flags (exactly one): `--db PATH` (an existing database; never created, never modified) or
`--demo COUNT` (1..=50,000,000; in-memory demo, default seed, no database).

**Count cap.** `--count` (`demo generate`, `bench`) and `--demo` accept `1..=50,000,000` (a
`clap` range; anything above is a usage error, exit 2). The model columns take 40 B per row, so the
cap bounds them to 2 GB. Before generating, the CLI also reserves that amount once with a fallible
allocation (`try_reserve_exact`) and releases it; if the machine cannot provide it the command fails
with a usage error (exit 2, "need about N of memory") instead of an allocator abort.

Query flags: `--surface size|count` (size), `--box all|received|sent` (all),
`--read all|unread|read` (all), `--group-by AXIS,...` (`domain,sender,message`; axes `domain sender
message year label subdomain`), `--path AXIS=LABEL` (repeatable, drill order), `--search TEXT`,
`--limit 1..500` (50), `--sort surface|count|bytes|last|label` (surface), `--asc`.
Labels resolve with `Model::resolve_key`: Year = `2019`, Message = row id, Label = exact then
ASCII-case-insensitive, other axes exact after lowercasing; an empty label is the
"unknown"/"no label" group (key 0).

`demo generate` refuses an existing non-empty file (exit 3, code `exists`). `--force` replaces it
only when it is a WhosMailing database: it must start with the 16 bytes `SQLite format 3\0` and have
`application_id` `0x4D53434E` (`"MSCN"`, big-endian u32 at byte 68). The old file is **renamed to
a backup name** (`<name>.bak` when free; the name is reserved atomically with `create_new` before the rename, so two runs never pick the same one, and a run that finds the database gone refuses with `notFound` instead of creating an empty one). Before the rename the old database is opened with `Store::open_existing` (which validates it
again and never creates a file) and closed, so SQLite checkpoints its WAL into the main file: the `.bak` holds every committed
row. If a non-empty `-wal` survives (database held open elsewhere), `-wal`/`-shm` are renamed to
`<name>.bak-wal`/`<name>.bak-shm` with the main file (rolled back on failure), otherwise stale side
files are removed. The backup name is the first free one among `<name>.bak`, `<name>.bak.1` ..
`<name>.bak.100`: an existing backup of any kind (WhosMailing database, foreign file, link) is **never
deleted or replaced**, its name is just taken (all 101 taken: exit 3, `forceRefused`). A `.bak`
directory (`io`) or a write-protected foreign `.bak` (`forceRefused`) refuses. Nothing is deleted
by `--force`. An empty or missing file needs no `--force` and is not backed
up. `--force` is refused (exit 3, code `forceRefused`, nothing touched) for a file that is not a
SQLite database or has another `application_id`, a name ending in `-wal`, `-shm` or `-journal`
(any case), a symlink (or Windows reparse point), or a file too short to hold the header. A
directory is refused with code `io`. It records account `demo@gmail.com`, mailbox
`[Gmail]/All Mail` (id 0) and `meta.demo_seed`.

**Concurrent runs and the lock file.** `demo generate` serializes the whole replace-and-write
sequence (validation, backup rename, generation, final save) per target database with an exclusive
OS advisory lock on the sidecar file `<db>.lock` (`File::try_lock`, so it works the same on Windows
and Linux). The lock is never waited for: a run that finds it held exits 3 with code `busy` ("another
whosmailing run is replacing `<db>`") and touches nothing, so with several simultaneous `--force` runs
one wins and the others fail fast; the original database is kept exactly once in `<db>.bak*`. The OS
releases the lock when the run ends, also when it crashes, so a dead run never blocks the next one.
`<db>.lock` is created next to the database (empty) and is **never deleted**: it is an expected side
file like `<db>-wal` and `<db>-shm`, so list `*.lock` next to your db files in ignore rules and
cleanup scripts. A symbolic link or reparse point at `<db>.lock` is never followed: the run exits 3
(`io`) and nothing is created or opened outside the database directory (Unix `O_NOFOLLOW`; Windows
`FILE_FLAG_OPEN_REPARSE_POINT` plus a check of the opened handle). On Windows a `:` in a path component (NTFS alternate data stream) is refused
(`invalidInput`) before the lock file is created.

### `bench`

The parent generates the demo and writes it (create + `save_model` + checkpoint), drops the model,
then runs itself as `__bench-load`, so the loaded-state memory excludes the generator. The child
reloads 3 times (previous model dropped first; `reload_ms` = median), samples the current RSS,
times each query and the detail `--iterations` times after one untimed warm-up, then reads the
peak RSS. Queries mirror the Criterion bench names (`level/domain`, `level/sender`,
`level/subdomain`, `level/year`, `level/label`, `level/message_top_domain`,
`drill/domain_sender`, `filter/unread_sent_domain`, `search/sender_gmail`) plus
`detail/top_domain`.

JSON fields (spec §8): `count, seed, threads, gen_ms, write_ms, write_rows_per_s, db_bytes,
reload_ms, rss_loaded_mb, peak_rss_loaded_mb, queries[{name, p50_ms, max_ms}], detail_ms,
targets{reload_lt_2s, query_lt_200ms, rss_lt_150mb}`, plus `iterations, reload_runs,
reload_runs_ms, detail_p50_ms, peak_rss_write_mb, db_path` (only when the DB is kept).
Units: ms rounded to µs, decimal MB (10^6 B). `detail_ms` is the **max** (the target is on max);
`p50` is the lower median. `rss_lt_150mb` is `false` when the peak cannot be measured.

Database: `--db PATH` must not exist (or be empty) and is kept; without it a private temporary
directory is used (`tempfile::Builder`, prefix `whosmailing-bench-` plus a random suffix, created
exclusively, mode 0700 on Unix) and removed on exit unless `--keep`.

## `auth` and `imap` (step 3)

Spec: `docs/specs/03-auth-imap.md` §9. Everything is read-only on the
Gmail account (`EXAMINE`, never `SELECT`; no message is fetched). Setup of the OAuth client: the "Google
Cloud OAuth setup" section of the root `README.md`.

- **`auth client`** shows which OAuth client resolves: the environment (`WHOSMAILING_GOOGLE_CLIENT_ID` and
  `WHOSMAILING_GOOGLE_CLIENT_SECRET`, both or neither), else `oauth-client.json` in the WhosMailing config
  folder, else `source: "none"` (exit 0, with the expected file path in the human output). It prints the last
  32 characters of the client id (`...apps.googleusercontent.com`), never the secret. Only one variable set,
  a `web` client, an oversize or malformed file is `authNotConfigured` (exit 6).
- **`auth login --app-password-stdin` / `--app-password-prompt`** (spec 09) sign in with a Google app password
  instead of the browser: no OAuth client is needed (`clientSource` is `none`). `--app-password-stdin` reads one line
  of at most 256 bytes from a pipe or file (a terminal on stdin is refused, exit 2); `--app-password-prompt` is a
  hidden prompt and needs a terminal (`rpassword`, this crate only). The two exclude each other and `--no-browser`.
  The password is never an argument and never an environment variable: `main.rs` refuses `--app-password...` and a
  16-letter argument before clap can echo it. A bad shape is `appPasswordFormat` (exit 2, nothing read or written);
  a refusal by Gmail is `appPasswordRejected` (exit 6, one attempt only). `auth status` shows a METHOD column and
  sends nothing without `--check`; `auth logout` of an app-password account deletes the local copy and prints a note
  that only Google's App passwords page can remove it.
- **`auth login`** opens the consent page in the default browser (`--no-browser` only prints the URL), waits
  for the loopback redirect, checks the mailbox with a read-only IMAP session and saves the refresh token in the
  OS keyring and the account in the database. The URL goes to **stderr** (a sentence, or
  `{"event":"authUrl","url":"..."}` with `--json`), so stdout stays one document. Ctrl-C cancels (exit 6,
  `authCancelled`). It is the only command that creates the database (default path: the per-user data
  directory); `createdDatabase` says whether this run did. A login whose address differs from the Google
  account picked in the browser fails `imapAuthFailed` and saves nothing.
- **`auth status`** lists the accounts of the database and whether their credentials exist (local only);
  `--check` refreshes each token once (one HTTPS round trip per account) and reports `valid` with its
  remaining seconds, or `revoked` / `unreachable`. A missing database is an empty list, never created.
- **`auth logout`** revokes the grant at Google, then deletes the local credentials whatever the answer
  (`revoked: false` prints the hint to remove WhosMailing by hand in the Google account settings). The account row
  and its data stay.
- **`imap folders`** and **`imap examine`** open one connection (CAPABILITY, AUTHENTICATE XOAUTH2, LIST or
  EXAMINE, LOGOUT). `--email` / `--account` may be omitted when the database holds exactly one account
  (several: exit 2; none or an unknown one: exit 3 `accountNotFound`). `examine` takes a mailbox name exactly as
  `imap folders` lists it, or `--special-use` (works in any language of the account); a name that is not listed
  is `mailboxNotFound`, it is never sent to the server. `highestModSeq` is `null` when the server does not
  report it.
- **Human output** goes through `output::sanitize`, mailbox names included (they come from the server).
  `imap folders` prints a `ROLE  NAME` table, then `missing special-use folders: ...` when Gmail hides one
  (an incomplete mailbox: a later scan must not start on it).

**Hidden test flag `--fake-gmail FILE`** (every `auth` and `imap` command, absent from `--help`): the
`ConnectionInfo` JSON written by `fake-gmail` (`make fake-gmail`). It points the engine at the fake server and
its OAuth endpoints and keeps credentials in plaintext files in `<FILE>.credentials/`. It exists only in a build
with the cargo feature `fake-endpoints` (never a default feature; `make check-net` proves the release graph of
`whosmailing-cli` has neither the feature nor `rcgen` nor `whosmailing-fake-imap`); any other build refuses the flag
with exit 2. Run it with `make cli-fake ARGS="auth login --email a@gmail.com --no-browser --fake-gmail
target/fake-gmail.json --db target/fake.db"`. `EngineConfig::production` is called only by `cmd/auth/mod.rs` and
`cmd/imap.rs` (invariant I5), through `cmd::accounts::build_config`.

## `sync` (step 5)

Spec: `docs/specs/05-sync.md` §10. `whosmailing sync --db PATH` brings a **completely
scanned** database back in line with Gmail, read-only: new mail, changed read states and labels, messages that left
All Mail (deleted rows are local only, nothing is ever written to Gmail). It is `scan` with the engine mode
`SyncOnly`: a database with no complete scan, or whose `UIDVALIDITY` changed, is **refused with exit 8**
(`scanRefused`, reason `noCompleteScan` or `fullScanNeeded`, with the next step in the message) and the whole
mailbox is never downloaded. `whosmailing scan` uses mode `Auto`: on a database with a complete scan it syncs, otherwise
it scans as in step 4. `--verify` checks the whole message list against Gmail even when the counts agree.

- **Progress** (stderr, every 2 s): `sync   changes   62 %   +120 new   312 changed   0 removed   1 conn   4.0 MB today`;
  `--json` prints the same `scanProgress` events as `scan` (status with `kind`, `sync`, `revision`). The final human
  report starts with `sync`, then lists the counts, the result (`complete`, `up to date`, or how many changes could
  not be read), duration, bytes, skipped, chunks.
- **Exit codes** are those of `scan`: 0 done and complete (an up-to-date sync too); **9** stopped, done with failed
  chunks, or done with changes that could not be read (the sync base did not advance, rerun the same command);
  **8** refusals, a totals check that failed (`SyncInconsistent`, nothing was deleted) and a server without
  `CONDSTORE` (use `scan --restart`); 6, 7, 3 as before.
- `scan status` also shows `last sync` (`summary.lastSyncAt`).
- Code: `src/cmd/sync.rs` (the flags), `src/cmd/scan.rs` (the run loop shared by both, `RunSpec`).

## `attachments` (step 6)

Spec: `docs/specs/06-attachments.md` §11. `whosmailing attachments --db PATH` is the
opt-in pass that reads the structure of the messages of a **completely scanned** database to find their attachments
(never their content, read-only). It is `scan` with the engine mode `Attachments` (`RunSpec::of_attachments`): same
run loop, progress every 2 s, Ctrl-C, envelope and exit codes (0 done and complete or up to date, **9** stopped or a
window given up, **8** refusals: no complete scan, a `UIDVALIDITY` or `UIDNEXT` that went back, a demo database; it
never scans or syncs). `--rescan` forgets the stored attachment data first. The hidden `--window N` sets the messages
per window (50..=5,000) and `--seed N` the window order, for tests.

- **Progress** (stderr): `attachments   62 %   620,000/1,000,000 messages   14,210 with attachments   0 unreadable   6 conn   212.0 MB today`.
- `scan status --json` has `summary.attachmentsDoneAt`; `detail` prints `attachments: N of S scanned messages (T in this
  node)` so that a partial split shows in a terminal.
- `attachments status` (`StatusOutput` in `src/cmd/attachments.rs`) opens the database read-only (no engine, no keyring, no
  lock): `Store::attachment_row_counts` for rows, scanned and with attachments, the model for the split, `Store::attachments_done_at`
  for `doneAt`; `--json` is `{accountId, messages, scanned, unscanned, withAttachments, split{pdf,images,archives,other}, doneAt}`.
  `scan status` prints `attachments read <day> UTC` when `summary.attachmentsDoneAt` is set.
- Code: `src/cmd/attachments.rs` (the status and the flags), `src/cmd/scan.rs` (the shared loop and renderers).

## `scan` (step 4)

Spec: `docs/specs/04-scan.md` §9. `whosmailing scan --db PATH` reads the Gmail
`\All` mailbox of one account over several read-only IMAP connections (`EXAMINE`, `UID FETCH ... BODY.PEEK`) into the
database, which it never creates (`auth login` does). It **resumes by default**; `--restart` discards the stored scan
of the mailbox. The engine holds `<db>.lock` for the whole scan: a second run, or a `demo generate`, exits 3 `busy`.

- **Progress** goes to stderr every 2 s unless `--no-progress`: `scan   42 % (estimate)   420,000 / 1,000,000
  18,400 msg/s   ETA 31 s   6 conn   512.0 MB today`, or with `--json` one `{"event":"scanProgress","status":...}`
  line. Stdout stays one document: the final report (human: phase, messages, duration, rate, bytes, skipped, chunks,
  stop reason; `--json`: `{report, database, peakRssBytes, durationMs}`).
- **Ctrl-C** stops cleanly: the chunks in flight are saved and the same command resumes. A second Ctrl-C quits at
  once; everything committed is kept.
- **Exit codes** (spec 04 §9.3): 0 done with no failed chunk; **9** stopped (cancelled, daily budget, throttled) or
  done with failed chunks, progress saved, rerun the same command (the report is on stdout, the reason on stderr);
  3 `busy` / `scanBusy` / `accountNotFound` / store errors; **8** `scanRefused` (Gmail hides All Mail or Sent from
  IMAP, the database holds demo data, the mailbox is too large) and other IMAP errors; 6 authentication; 7 network
  or TLS; 2 usage (a missing `--db` included).
- **`scan status`** is local: no network, no lock. It prints what the database holds (never scanned, complete, or
  incomplete with the pending and failed chunks) and today's download against the daily limit.
- The worker threads of the runtime follow the machine (2 to 8). `--fake-gmail` follows the `auth` rule (exit 2
  unless the build has the feature `fake-endpoints`); `EngineConfig::production` is also called by `cmd/scan.rs`.

## Safety of the output

Human (non-JSON) output never reaches the terminal raw: every string taken from a database, a
header, an argument or a path goes through `output::sanitize`, which replaces C0 controls (newline
and tab included), DEL, C1 controls, bidi marks/embeddings/overrides/isolates, zero-width
characters, the BOM and the other invisible format characters by their Rust escape (ESC becomes
`\u{1b}`). The class is `whosmailing_headers::is_invisible_or_control` (the single shared definition,
G21) plus one small local range, the ideographic variation selectors U+E0100..=U+E01EF (the shared class keeps them for display names; a terminal gets nothing from them). The emoji variation selectors are kept. Ordinary Unicode (accents, CJK, emoji) is kept. This covers every table cell
(`Table::row`), node labels and sublabels, paths and the human error line on stderr. `--json`
output (stdout and stderr) is escaped by `serde_json` and carries the original values.

## Read-only commands

`query`, `detail`, `info` and `__bench-load` open the database with `Store::open_read_only`: no
migration, no switch to WAL, no write. An empty file or a database with another `application_id`
or a different schema version is an error (exit 3) and is left untouched.

## Exit codes

| Code | Meaning | Examples |
|---|---|---|
| 0 | success | also `--help`, `--version` |
| 1 | internal error | panic, child process crash, stdout I/O error |
| 2 | usage error | unknown flag/axis, `--limit 0`, `--count`/`--demo` above 50,000,000, missing `--db`/`--demo`, `invalidEmail`, several accounts and no `--email`, `--fake-gmail` in a build without the feature |
| 3 | store error | `accountNotFound`, `busy` (another run holds `<db>.lock`, a `demo generate` or a scan: retry once it has finished), `scanBusy`, DB not found, not a database, schema too new, corrupt, refusing to overwrite (`exists`, `forceRefused`), `timeout` (a pass over the DB exceeded its time budget: slow storage, not proof of corruption; the message names the DB), `outOfMemory` (an I/O error of kind out-of-memory; the message names the DB) |
| 4 | query error | unknown label, duplicate axis, path/axis mismatch, path too deep |
| 5 | `bench --check` | a target was missed (report still printed) |
| 6 | authentication | `authNotConfigured`, `authBusy`, `authCancelled` (Ctrl-C), `authTimedOut`, `authDenied`, `authFailed`, `authRevoked`, `keyringUnavailable`, `browserUnavailable`, `imapAuthFailed` |
| 7 | network or TLS | `networkUnavailable`, `tlsFailed` |
| 8 | IMAP protocol or mailbox | `imapProtocol`, `mailboxNotFound`, `scanRefused` |
| 9 | scan incomplete, progress saved | `scan` stopped (cancelled, daily budget, throttled) or done with failed chunks: rerun the same command |

## Peak RSS

`src/rss.rs`: Windows `GetProcessMemoryInfo` → `PeakWorkingSetSize`; Linux `/proc/self/status`
`VmHWM`; macOS `getrusage(RUSAGE_SELF).ru_maxrss` (bytes); other targets `None`. Current RSS:
`memory-stats` `physical_mem`. Each `unsafe` block is allowed locally and has a `SAFETY` comment.

## How to test

```sh
cargo build -p whosmailing-cli
cargo test -p whosmailing-cli
cargo test -p whosmailing-cli --features fake-endpoints   # also runs auth_imap.rs and auth_leaks.rs (fake Gmail)
cargo clippy -p whosmailing-cli --all-targets --all-features -- -D warnings
cargo run -p whosmailing-cli -- --help
cargo run --release -p whosmailing-cli -- bench --count 1000000 --json
```

`trash apply` hands the engine `ApplyOptions { allow_unprotected_starred: true, .. }` and `CliConfirm` (spec 07 D10, D20): `--confirm CODE` (with `--real-account` against production) is the confirmation, there is no second prompt, and a batch planned with `--include-starred` can be applied here. Its dry run prints "starred mail is NOT protected in this batch" for such a batch (JSON: `starredProtected: false`, present only then). `CliConfirm` is constructed only in `src/cmd/trash.rs` (`make check-net`, check 8).
