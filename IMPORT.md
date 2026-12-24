# External imports

The product and the workspace crates were called MailScan / `mailscan-*` until the rename of 2026-12-23 (spec 11); dated
entries that record a run before it were obtained under the old names.

One entry per external dependency (library, project, model, third-party API).
Complements `DEPENDANCE.md`: this file answers "where is it used and on which machines does it run".
Any support that was not verified is written `unverified` — never marked supported out of optimism.

Legend: yes = supported and exercised · limited = supported under conditions · no = incompatible ·
unverified = not tested · n/a = not applicable (not compiled for that target, or no GPU code).

What was actually exercised: Windows 11 x86-64 (host `x86_64-pc-windows-msvc`: build, tests, benches,
CLI, the UI of step 2) and Linux x86-64 under WSL Ubuntu, at step 1 only (format, clippy, all tests including
the Unix-only store tests, the sequential model tests and the wasm32 gate of the four step-1 crates). The step-2
crates (`bridge`, `wasm`, `whosmailing-app`) and the whole of `app/` were never run on Linux: a Linux cell of the
shared crates (`serde`, `serde_json`, `proptest`, `thiserror`, `tempfile`, `directories`, `anyhow`) means the step-1 use (the "Step 3" files they now list ran on Windows only), and the section "Step 2" below says
`unverified`. The step-3 packages (section "Step 3" below) were built and tested on Windows 11 x86-64 only, against a fake
Gmail, never against Google; every Linux, macOS and ARM64 cell of theirs is `unverified`. Step 4 (the scan) added no package; the scan code and its benchmark ran on Windows 11 x86-64 only, against the fake Gmail, so every Linux, macOS and ARM64 cell for a step-4 file is `unverified`. Step 8 ran the test suites once on macOS (Apple Silicon, GitHub, fake data) and on Linux (WSL and GitHub), see the evidence block below; nothing else was run on macOS, Windows ARM64, Linux ARM64 or any GPU. WhosMailing has no GPU code at all, so the GPU columns say n/a. `model` and `headers` also build for
`wasm32-unknown-unknown` (`make wasm`); `store` and `cli` do not target wasm.

**Linux and macOS evidence of step 8 (recorded 2026-12-22, commit `befc08b`, version 0.9.0, fake data only, never Google; there was no new run on GitHub Actions, WSL or macOS for 0.9.1).** WSL Ubuntu 26.04
x86-64 (2026-12-21): 3,158 workspace tests, 369 more with the fake Gmail in a separate command. GitHub run 50934118191, all
four jobs success: `ubuntu-24.04` workspace 3,723 tests passed, 0 failed, 20 ignored; shell 222 passed and a `.deb` built; UI
success; `macos-15` arm64 4,008 tests passed, 0 failed, 20 ignored, and a `.dmg` built (the first macOS result ever). This
evidence is per project, not per package: it does not turn a cell below into `yes` (a cell says what that package's own use
was exercised), so every cell below that was `unverified` stays so until a dated, per-package note says otherwise. Not covered
by any of these runs: an app window, a keyring (no Secret Service in WSL or in CI), real Gmail, performance, and any install of
the `.deb` or `.dmg`. Windows 11 x86-64 ran the full check the same day.

Versions are in `DEPENDANCE.md`; each package is listed once, as declared in the root `Cargo.toml`.
The workspace crates (`whosmailing-*`) are not imports. Transitive crates are not listed either (see
`DEPENDANCE.md` for the ICU4X crates behind `idna`, license Unicode-3.0).

---

### rayon
- **License**: MIT OR Apache-2.0
- **Used for**: work-stealing parallel fold of row chunks (aggregation, demo row fill)
- **Used in**: `crates/model/src/exec.rs`, `crates/model/src/demo/mod.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux yes
- **Notes**: Optional (feature `parallel`, default on). Not used on wasm: the sequential path gives identical results (`make test-nodefault`).

---

### serde
- **License**: MIT OR Apache-2.0
- **Used for**: `Serialize` / `Deserialize` of query types, `Color`, flags, CLI output and the wire DTOs of the UI bridge
- **Used in**: `crates/bridge/src/api.rs`, `crates/bridge/src/dto.rs`, `crates/bridge/src/error.rs`, `crates/bridge/src/session.rs`, `crates/bridge/src/source.rs`, `crates/model/src/attach.rs`, `crates/model/src/color.rs`, `crates/model/src/flags.rs`, `crates/model/src/model.rs`, `crates/model/src/demo/mod.rs`, `crates/model/src/query/error.rs`, `crates/model/src/query/types.rs`, `crates/headers/src/lib.rs`, `crates/cli/src/error.rs`, `crates/cli/src/output.rs`, `crates/cli/src/cmd/bench.rs`, `crates/cli/src/cmd/demo.rs`, `crates/cli/src/cmd/headers.rs`, `crates/cli/src/cmd/info.rs`; Step 3: `crates/bridge/src/account.rs` (the account DTOs), `crates/auth/src/client.rs` and `tokens.rs` (client file, token endpoint answers), `crates/engine/src/config.rs` (the fake's connection file, feature `fake-endpoints`), `crates/fake-imap/src/server.rs`, `crates/cli/src/cmd/auth/mod.rs`, `crates/cli/src/cmd/imap.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux yes
- **Notes**: Optional in model and headers (feature `serde`), a normal dependency of `whosmailing-bridge`. Pure Rust; builds for wasm32 (`make wasm`).

---

### serde_json
- **License**: MIT OR Apache-2.0
- **Used for**: `--json` output and error JSON of the CLI; the JSON envelope, payload parsing and normalized golden responses of the UI bridge; JSON shape assertions in tests
- **Used in**: `crates/bridge/src/api.rs`, `crates/bridge/src/error.rs`, `crates/bridge/src/session.rs`, `crates/bridge/tests/golden.rs`, `crates/bridge/tests/props.rs`, `crates/bridge/tests/qa_step2.rs`, `app/src-tauri/tests/commands.rs`, `app/src-tauri/tests/qa/qa_shell.rs`, `crates/cli/src/error.rs`, `crates/cli/src/output.rs`, `crates/cli/src/cmd/bench.rs`, `crates/cli/src/cmd/headers.rs`, `crates/cli/tests/cli_smoke.rs`, `crates/cli/tests/hardening.rs`, `crates/cli/tests/qa_cli.rs`, `crates/cli/tests/qa_regress.rs`, `crates/cli/tests/qa_round3.rs`, `crates/cli/tests/qa_round4.rs`, `crates/cli/tests/qa_round5.rs`, `crates/model/tests/qa_model.rs`, `crates/model/tests/query_level.rs`; Step 4: `crates/store/tests/qa_step4.rs`, `crates/store/tests/scan_resume.rs`, `crates/engine/src/scan/plan.rs`; Step 3: `crates/bridge/src/account.rs`, `crates/auth/src/{client,flow,http,tokens}.rs`, `crates/engine/src/config.rs`, `crates/fake-imap/src/{oauth,server}.rs` and `src/bin/fake_gmail.rs`, `crates/cli/src/cmd/{accounts,imap}.rs`, `crates/cli/src/cmd/auth/mod.rs`, the black-box tests of `engine`, `fake-imap`, `cli` and `app/src-tauri/tests/accounts.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux yes
- **Notes**: Dev-dependency of model (tests only). The bridge enables the feature `float_roundtrip`: `normalize_response` re-parses `f64` fields (`shareOfLevel`) and must not move the last digit, so the golden files are identical on native and wasm builds. Used without features by `whosmailing-app` and the CLI. Builds for wasm32 (`make wasm`); the real wasm engine in Node reproduces the golden files (`contract.headless.test.ts`).

---

### hashbrown
- **License**: MIT OR Apache-2.0
- **Used for**: hash tables of the string pools, dictionaries and detail aggregation
- **Used in**: `crates/model/src/intern.rs`, `crates/model/src/dict.rs`, `crates/model/src/attach.rs`, `crates/model/src/query/detail.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux yes
- **Notes**: Pulls `foldhash` (Zlib) as hasher. Pure Rust; builds for wasm32 (`make wasm`).

---

### thiserror
- **License**: MIT OR Apache-2.0
- **Used for**: error enums (`ModelError`, `QueryError`, `StoreError`)
- **Used in**: `crates/model/src/intern.rs`, `crates/model/src/model.rs`, `crates/model/src/query/error.rs`, `crates/store/src/lib.rs`; Step 3: `crates/net/src/error.rs`, `crates/auth/src/{email,error,http}.rs`, `crates/imap/src/error.rs`, `crates/engine/src/error.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux yes
- **Notes**: Procedural macro only. Builds for wasm32 (`make wasm`).

---

### mail-parser
- **License**: Apache-2.0 OR MIT (+ `encoding_rs`: (Apache-2.0 OR MIT) AND BSD-3-Clause)
- **Used for**: RFC 5322 address lists, RFC 2047 encoded words, legacy charsets (`full_encoding`), `Date` header
- **Used in**: `crates/headers/src/address.rs`, `crates/headers/src/date.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux yes
- **Notes**: Always called through `whosmailing-headers`; our wrapper adds salvage, sanitization and the no-panic guarantee. Builds for wasm32 (`make wasm`).

---

### psl
- **License**: MIT/Apache-2.0 (crate code); list data: MPL-2.0 (verified 2026-12-02 against the crate files and the upstream `publicsuffix/list` LICENSE and file header). Attribution obligation: see the license alerts of `DEPENDANCE.md`
- **Used for**: registrable domain (`notifications.apple.com` -> `apple.com`) from the compiled-in Public Suffix List
- **Used in**: `crates/headers/src/domain.rs`, `crates/headers/tests/domain_cases.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux yes
- **Notes**: The list is compiled in: no network or file at run time; updating it means bumping the crate. Builds for wasm32 (`make wasm`). `cargo deny` sees this crate as MIT/Apache-2.0 only (the crate strips the list header), so `.cargo/deny.toml` cannot flag the MPL-2.0 data: the notice duty is tracked in `DEPENDANCE.md`.

---

### idna
- **License**: MIT OR Apache-2.0 (transitive ICU4X crates: Unicode-3.0, see `DEPENDANCE.md`)
- **Used for**: UTS 46 mapping of a host to its canonical ASCII (Punycode) form and back to Unicode: `Address.domain` grouping, `display_host`, validity of `xn--` labels
- **Used in**: `crates/headers/src/domain.rs`, `crates/headers/src/spoof.rs`, `crates/headers/tests/idna_cases.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux yes
- **Notes**: Always called through `whosmailing-headers` (`canonical_host`, `display_host`); callers never see `idna`. Non-transitional processing, `UseSTD3ASCIIRules=false`, hyphen and DNS length checks off. ASCII hosts without an `xn--` label skip it. Pure Rust, tables compiled in (no network or file at run time); builds for wasm32 (`make wasm`). The ICU4X data crates add to build time and binary size.

---

### unicode-security
- **License**: MIT/Apache-2.0 (transitive `unicode-script`: MIT OR Apache-2.0; `unicode-normalization` is also a direct dependency, see its entry)
- **Used for**: UTS 39 restriction level (mixed-script detection) and confusable skeleton of host labels, behind `is_suspicious_host`
- **Used in**: `crates/headers/src/spoof.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux yes
- **Notes**: Flags only: a suspicious host is never rewritten, merged or rejected. Not detected: ASCII look-alikes (`paypa1.com`) and non-ASCII local parts. Unicode tables are compiled in, so the data version follows the crate version. Builds for wasm32 (`make wasm`).

---

### unicode-normalization
- **License**: (MIT OR Apache-2.0) AND Unicode-3.0 (the Unicode-3.0 notice duty is tracked in the license alerts of `DEPENDANCE.md`)
- **Used for**: NFKC fold of a display name (compatibility forms such as full-width or mathematical letters become the ASCII address they imitate) before `name_impersonates_address` looks for another address inside it
- **Used in**: `crates/headers/src/spoof.rs`, `crates/headers/tests/qa/qa_round5.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux yes
- **Notes**: Direct dependency of `whosmailing-headers` (`default-features = false`) since 2026-12-03; the same version was already in the tree through `unicode-security`. Tables compiled in; folds, never rewrites a stored name. Builds for wasm32 (`make wasm`).

---

### rusqlite
- **License**: MIT (bundled SQLite: public domain)
- **Used for**: SQLite persistence: schema, migrations, batched writes, reload, read-only open, watchdog interrupt
- **Used in**: (step 4 adds `crates/engine/tests/scan/scan_hostile.rs` and `crates/engine/tests/scan/scan_refusals.rs`, dev-dependency of `whosmailing-engine`: a second connection that holds the write lock or forges a row) `crates/store/src/db.rs`, `crates/store/src/harden.rs`, `crates/store/src/lib.rs`, `crates/store/src/load.rs`, `crates/store/src/trash.rs`, `crates/store/src/scan_state.rs`, `crates/store/src/schema.rs`, `crates/store/src/usage.rs`, `crates/store/src/write.rs`, `crates/store/tests/hardening/guarded_reads.rs`, `crates/store/tests/hardening/hardening.rs`, `crates/store/tests/migrations.rs`, `crates/store/tests/oom.rs`, `crates/store/tests/hardening/qa_regress.rs`, `crates/store/tests/hardening/qa_round3.rs`, `crates/store/tests/hardening/qa_round4.rs`, `crates/store/tests/hardening/qa_store.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux yes
- **Notes**: `bundled` compiles SQLite from C (`libsqlite3-sys`), so a C toolchain is required: MSVC on Windows (used), a C compiler on Linux (used under WSL), unverified on macOS. The store enables the features `limits` and `hooks`. Native only: not built for wasm32.

---

### directories
- **License**: MIT OR Apache-2.0
- **Used for**: default per-user database location
- **Used in**: `crates/store/src/db.rs`, `crates/store/tests/scan_state.rs`; Step 3: `crates/auth/src/client.rs` (the config folder that holds `oauth-client.json`); Step 10: `app/src-tauri/src/channel.rs` (the Store version's folders)
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux yes
- **Notes**: Windows known folders, XDG on Linux, `~/Library` on macOS; only the Windows and Linux paths were run.

---

### clap
- **License**: MIT OR Apache-2.0
- **Used for**: CLI parsing (`derive`), usage errors, `--help`
- **Used in**: `crates/cli/src/args.rs`, `crates/cli/src/main.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux yes
- **Notes**: cli only.

---

### anyhow
- **License**: MIT OR Apache-2.0
- **Used for**: error context at the CLI edge
- **Used in**: `crates/cli/src/error.rs`, `crates/cli/src/cmd/bench.rs`; Step 3: `crates/cli/src/cmd/accounts.rs`, `crates/cli/src/cmd/auth/mod.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux yes
- **Notes**: cli only.

---

### memory-stats
- **License**: MIT OR Apache-2.0
- **Used for**: current resident set size in `whosmailing bench`
- **Used in**: `crates/cli/src/rss.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux yes
- **Notes**: Returns `None` on unsupported targets; only Windows and Linux were run.

---

### windows-sys
- **License**: MIT OR Apache-2.0
- **Used for**: peak working set (`GetProcessMemoryInfo` -> `PeakWorkingSetSize`)
- **Used in**: `crates/cli/src/rss.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS n/a (not compiled) · Linux n/a (not compiled)
- **Notes**: Compiled only on `cfg(windows)`; features `Win32_System_ProcessStatus`, `Win32_System_Threading`.

---

### libc
- **License**: MIT OR Apache-2.0
- **Used for**: the `<db>.lock` file of `demo generate` (`O_NOFOLLOW`, `O_NONBLOCK` and the `ELOOP` error code on Unix, so a symlink or a FIFO planted at that path is refused and never followed or blocked on); peak RSS through `getrusage(RUSAGE_SELF).ru_maxrss` on macOS
- **Used in**: `crates/cli/src/db.rs`, `crates/cli/src/rss.rs`; `crates/store/src/lock.rs` (step 4: the `<db>.lock` code lives there since spec 04 A5, so a scan and `demo generate` share one lock)
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows n/a (not compiled) · macOS unverified (neither the lock file nor the `getrusage` path was ever built or run there) · Linux yes (lock file code built and its tests run under WSL Ubuntu)
- **Notes**: Declared under `[target.'cfg(unix)'.dependencies]` of `crates/cli` (macOS only before 2026-12-03) and, since 2026-12-05 (step 4 phase 0), of `crates/store` (same version, no new package). On Linux peak RSS is read from `/proc/self/status` (`VmHWM`) with std only, so `libc` serves the lock file there. The only `unsafe` in the repository stays in `rss.rs`; `db.rs` and `lock.rs` use `libc` constants, no FFI call. The store's Unix lock tests (`crates/store/tests/lock.rs`) were not run on Linux or macOS after the move (Windows only): the Linux and macOS cells stay as written.

---

### tempfile
- **License**: MIT OR Apache-2.0
- **Used for**: private temporary directory of `whosmailing bench` (random name, mode 0700 on Unix); temporary databases in tests and benches
- **Used in**: `crates/cli/src/cmd/bench.rs`, `crates/store/benches/store.rs`, `crates/store/src/harden.rs (test module)`, `crates/store/src/write.rs (test module)`, `crates/store/tests/common/mod.rs`, `crates/store/tests/hardening/guarded_reads.rs`, `crates/store/tests/hardening/hardening.rs`, `crates/store/tests/hardening/qa_regress.rs`, `crates/store/tests/hardening/qa_round3.rs`, `crates/store/tests/hardening/qa_round4.rs`, `crates/store/tests/hardening/qa_store.rs`, `crates/cli/tests/cli_smoke.rs`, `crates/cli/tests/hardening.rs`, `crates/cli/tests/qa_cli.rs`, `crates/cli/tests/qa_regress.rs`, `crates/cli/tests/qa_round3.rs`, `crates/cli/tests/qa_round4.rs`, `crates/cli/tests/qa_round5.rs`; Step 3 (tests and the fake credential directory): `crates/auth/src/testing.rs`, `crates/auth/tests/{client_config,qa_step3,tokens}.rs`, `crates/engine/src/config.rs` (tests), `crates/engine/tests/{qa_step3,common/mod}.rs`, `crates/cli/tests/{auth_cli,support/mod}.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux yes
- **Notes**: Normal dependency of cli, dev-dependency of store.

---

### criterion
- **License**: Apache-2.0 OR MIT
- **Used for**: Criterion micro-benchmarks (`make bench`)
- **Used in**: `crates/model/benches/aggregate.rs`, `crates/model/benches/demo.rs`, `crates/model/benches/intern.rs`, `crates/headers/benches/parse.rs`, `crates/store/benches/store.rs`; step 4: `crates/imap/benches/fetch.rs` (the FETCH parser, P1 of spec 04)
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux yes
- **Notes**: Dev-dependency, `default-features = false` with `cargo_bench_support`.

---

### proptest
- **License**: MIT OR Apache-2.0
- **Used for**: property tests: no-panic of the header parser, query results against a naive reference, interning, sanitizing and `dispatch` of the UI bridge
- **Used in**: `crates/bridge/tests/props.rs`, `crates/headers/tests/no_panic.rs`, `crates/model/tests/intern.rs`, `crates/model/tests/query_level.rs`; Step 3: `crates/auth/src/{email,loopback}.rs`, `crates/auth/tests/qa_step3.rs`, `crates/imap/src/{command,wire}.rs`, `crates/imap/src/mailbox/modutf7.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux yes
- **Notes**: Dev-dependency (also of `whosmailing-bridge`). Failing cases are stored in `crates/headers/tests/proptest-regressions/` and committed.

---

## Step 2 (UI on demo data, added 2026-12-03, closed 2026-12-04)

Added by Phase 0 of `docs/specs/02-ui.md`: four Rust crates and the npm side of `app/`; all of it is now used. What was
exercised, on Windows 11 x86-64 only (Node 24.19.0, npm 12.0.2, Rust 1.99.1), on 2026-12-04: `make ci-all` exits 0
(the Tauri shell is built, linted and tested through `whosmailing_app::core`, without a webview), `make test-ui` (36 test
files and 353 tests: jsdom components and the real wasm engine in Node), `npm run build --prefix app`, the Vite dev
server in modes `web` and `mock` answering over HTTP, and the 1M timings of the wasm engine and of the shell
(`README.md`, Benchmarks). Not
exercised by any automated test: a real browser rendering the page, and the desktop window (`make run`,
`make app-build`). WSL Ubuntu was not used for step 2, so every Linux cell is `unverified`; macOS and ARM64 were never
tested. "x86-64 yes" below means built and run on the x86-64 Windows machine, no more.

---

### tauri
- **License**: Apache-2.0 OR MIT
- **Used for**: desktop shell: webview window, IPC commands, ACL (spec 02-ui.md sections 4.1, 5.3)
- **Used in**: `app/src-tauri/src/lib.rs`, `app/src-tauri/src/commands.rs`, `app/src-tauri/src/lockdown.rs`, `app/src-tauri/tauri.conf.json`, `app/src-tauri/capabilities/default.json`
- **Hardware**: x86-64 yes (builds, clippy, tests) · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (no GPU code of ours; the OS webview composites) · AMD/ROCm n/a (no GPU code of ours; the OS webview composites)
- **OS**: Windows yes (`make ci-app` passes, `make app-build` produces `target/release/whosmailing-app.exe`; the window itself was never launched by a test or by the documentation pass) · macOS unverified · Linux unverified
- **Notes**: Platform needs: Windows: WebView2 runtime (present on Windows 11) and the MSVC Build Tools; Linux: `libwebkit2gtk-4.1-dev` and the GTK 3 development packages (and a display to run); macOS: nothing extra. Not part of `make ci` (cold build takes minutes: 3 min 19 s observed in debug). `default-features = false` with `wry`, `common-controls-v6`, `x11`, `dbus`. The debug build embeds no frontend (devUrl); a release build needs `app/dist` (`npm run build:tauri`). The dev server URL is navigable only when Tauri's `cfg!(dev)` is true.

---

### tauri-build
- **License**: Apache-2.0 OR MIT
- **Used for**: build script of `whosmailing-app`: app manifest of the three commands, ACL permissions, Windows resource
- **Used in**: `app/src-tauri/build.rs`
- **Hardware**: x86-64 yes (builds) · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes (the build script ran: `gen/schemas` and `permissions/autogenerated` written) · macOS unverified · Linux unverified
- **Notes**: Needs `icons/icon.ico` on Windows (placeholder committed). Writes `app/src-tauri/gen/` (git-ignored) and `permissions/autogenerated/` (committed).

---

### wasm-bindgen
- **License**: MIT OR Apache-2.0
- **Used for**: exports of the browser engine (`init`, `call`, `version`); the `wasm-bindgen` CLI (a tool, see DEPENDANCE.md) packages the `.wasm`
- **Used in**: `crates/wasm/src/lib.rs`
- **Hardware**: x86-64 yes (wasm32 target, host-independent; built and run on x86-64 only) · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a · AMD/ROCm n/a
- **OS**: Windows yes (`make wasm`, `make wasm-pkg`; the engine runs in Node 24 under vitest and in `make bench-wasm`) · macOS unverified · Linux unverified
- **Notes**: Exact pin `=0.2.130`: the CLI, `Makefile`, `Cargo.toml` and `Cargo.lock` must agree (`scripts/check_wasm_bindgen.py`, run by `make wasm-pkg`). The browser must allow `'wasm-unsafe-eval'` (CSP of the web build). Panics abort on wasm32. `make wasm-pkg` prints a warning about the missing `target_features` section (`strip = "symbols"` of the release profile): harmless. The engine was not loaded in a real browser by an automated test; only in Node.

---

### ts-rs
- **License**: MIT
- **Used for**: TypeScript types generated from the bridge DTOs (`make types`, feature `ts`)
- **Used in**: `crates/bridge/src/dto.rs`, `crates/bridge/src/api.rs`, `crates/bridge/src/display/convert.rs`, `crates/bridge/src/error.rs`, `crates/bridge/src/session.rs`, `crates/bridge/src/source.rs`, `crates/bridge/src/language.rs` (derives behind `cfg_attr(feature = "ts")`), `crates/bridge/tests/ts_export.rs`
- **Hardware**: x86-64 yes (built and run by `make types-check`, part of `make ci`) · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes (`TS_RS_EXPORT_DIR` is given a native path through `cygpath -m` under Git Bash) · macOS unverified · Linux unverified
- **Notes**: Optional, never in the wasm or Tauri builds. Generated types keep `u64` as `number` (`#[ts(type = "number")]`, spec 02-ui.md section 14.7). Output: the single file `app/src/backend/generated/bindings.ts`.

---

### react, react-dom
- **License**: MIT
- **Used for**: UI components and DOM renderer
- **Used in**: `app/src/main.tsx` (root), `app/src/App.tsx`, `app/src/components/`, `app/src/treemap/TreemapView.tsx`, `app/src/list/ListView.tsx`, `app/src/debug/DebugPanel.tsx`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a · AMD/ROCm n/a
- **OS**: Windows yes (`vite build` bundles it: main chunk 331 kB, 103.9 kB gzip; components tested in jsdom; not rendered by an automated test in a real browser) · macOS unverified · Linux unverified
- **Notes**: npm, exact `19.3.1`. React StrictMode runs effects twice in development (spec 14.13).

---

### zustand
- **License**: MIT
- **Used for**: view, level, backend, hover and toast stores
- **Used in**: `app/src/state/stores/*.ts`, `app/src/state/stores/{scan,trash}/store.ts`, `app/src/state/flow/loop/loop.ts`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes (store tests in jsdom) · macOS unverified · Linux unverified
- **Notes**: npm, exact `5.1.0`. Vanilla stores (`createStore`) with React hooks.

---

### @tanstack/react-virtual
- **License**: MIT
- **Used for**: virtualized rows of the list view
- **Used in**: `app/src/list/ListView.tsx`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes (jsdom tests; ESLint reports one `react-hooks/incompatible-library` warning on `useVirtualizer`, known and not an error) · macOS unverified · Linux unverified
- **Notes**: npm, exact `3.14.32`.

---

### d3-hierarchy
- **License**: ISC
- **Used for**: squarified treemap layout (`d3-hierarchy` only, no other d3 module)
- **Used in**: `app/src/treemap/layout.ts`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes (layout tests, random and degenerate inputs) · macOS unverified · Linux unverified
- **Notes**: npm, exact `3.1.3`.

---

### @tauri-apps/api
- **License**: Apache-2.0 OR MIT
- **Used for**: `invoke` of the three backend commands from the webview
- **Used in**: `app/src/backend/tauri.ts` (dynamic import), `app/src/backend/index.ts`
- **Hardware**: x86-64 yes (against a fake `invoke` in `tauri.test.ts`; never against the real shell) · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes (typecheck, fake-`invoke` tests) · macOS unverified · Linux unverified
- **Notes**: npm, exact `2.13.0`, equal to the `tauri` crate minor. Loaded only by the `tauri` build (dynamic import by `__BACKEND__`).

---

### @fontsource-variable/inter, @fontsource/jetbrains-mono
- **License**: OFL-1.1 (font license)
- **Used for**: bundled UI fonts, never loaded from a network (CSP `font-src 'self'`)
- **Used in**: `app/src/main.tsx`, `app/src/styles/`
- **Hardware**: x86-64 yes (bundled by `vite build`, as separate font files) · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes (build) · macOS unverified · Linux unverified
- **Notes**: npm, exact `5.3.0` each. OFL-1.1 is allowed by `check_npm_licenses.py` for `@fontsource*` only; the license text must ship with the fonts (third-party notices file, step 8). Canvas does not trigger font loading: the faces are loaded explicitly (spec 14.6); how they look in a real webview was not checked by a test.

---

### vite
- **License**: MIT
- **Used for**: dev server (127.0.0.1:5173) and bundler, modes `web` / `tauri` / `mock`
- **Used in**: `app/vite.config.ts`, `app/vitest.config.ts`, `app/package.json` scripts
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes (`vite build` in modes web and tauri: CSP meta present in web, absent in tauri; dev server in modes web and mock answered HTTP 200) · macOS unverified · Linux unverified
- **Notes**: npm, exact `8.4.1`. The dev server applies no CSP (spec 14.15). Vite 8 refuses a second dev server of the same project ("Found another Vite dev process"; `--bypass-lock` overrides) and `strictPort` makes `make dev` fail when port 5173 is taken.

---

### @vitejs/plugin-react
- **License**: MIT
- **Used for**: React transform and fast refresh
- **Used in**: `app/vite.config.ts`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes (build and dev server) · macOS unverified · Linux unverified
- **Notes**: npm, exact `6.3.1`. Fast refresh (dev) injects an inline preamble script: irrelevant in production (CSP `script-src 'self'`), to watch in `make run` (the dev server is served without the shell CSP) and visible in the dev page served by Vite.

---

### typescript
- **License**: Apache-2.0
- **Used for**: type checking (`tsc --noEmit`)
- **Used in**: `app/tsconfig.json`, `app/package.json` scripts, `app/src/`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes (`make ui-check` passes) · macOS unverified · Linux unverified
- **Notes**: npm, exact `6.0.3`; `typescript-eslint` 8.74.0 supports `<6.1.0`, so not 7.x.

---

### vitest
- **License**: MIT
- **Used for**: unit (jsdom) and headless (Node, real wasm engine) test projects
- **Used in**: `app/vitest.config.ts`, every `app/src/**/*.test.ts(x)`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes (`make test-ui`: 36 files, 353 tests passed, 2 skipped by `skipIf(wasmPackageExists())`) · macOS unverified · Linux unverified
- **Notes**: npm, exact `5.1.2`. `vitest run` exits 1 when a project finds no test file.

---

### jsdom
- **License**: MIT
- **Used for**: DOM for the `unit` project
- **Used in**: `app/vitest.config.ts` (environment `jsdom`)
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux unverified
- **Notes**: npm, exact `31.0.1`. No layout engine: canvas painting and real pixel sizes are tested through pure functions, not through jsdom.

---

### @testing-library/react, @testing-library/dom, @testing-library/jest-dom
- **License**: MIT
- **Used for**: component tests and DOM matchers
- **Used in**: `app/src/test/setup.ts`, `app/src/components/**/*.test.tsx`, `app/src/list/ListView.test.tsx`, `app/src/treemap/TreemapView.test.tsx`, `app/src/test/qa/*.test.tsx`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux unverified
- **Notes**: npm, exact `16.3.3`, `10.4.2`, `8.0.0`.

---

### @tauri-apps/cli
- **License**: Apache-2.0 OR MIT
- **Used for**: the `tauri` command (`make run`, `make app-build`)
- **Used in**: `app/package.json` script `tauri`, `Makefile`
- **Hardware**: x86-64 limited (`tauri --version` ran; `tauri dev` and `tauri build` were not run by the documentation pass) · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a · AMD/ROCm n/a
- **OS**: Windows: prints `tauri-cli 2.13.0` · macOS unverified · Linux unverified
- **Notes**: npm, exact `2.13.0`: a prebuilt binary per platform (optional dependency), no `cargo install tauri-cli`.

---

### eslint, typescript-eslint, eslint-plugin-react-hooks
- **License**: MIT
- **Used for**: lint: hooks rules, HTML-injection and network bans
- **Used in**: `app/eslint.config.js`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes (`npm run lint` passes with 0 errors and 1 warning: `useVirtualizer` is not memoizable) · macOS unverified · Linux unverified
- **Notes**: npm, exact `10.16.0`, `8.74.0`, `7.1.1`. `eslint-plugin-react-hooks` pulls `caniuse-lite` (CC-BY-4.0, development only): see License alerts of `DEPENDANCE.md`.

---

### prettier
- **License**: MIT
- **Used for**: format check (`prettier --check .`)
- **Used in**: `app/.prettierrc`, `app/.prettierignore`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux unverified
- **Notes**: npm, exact `3.10.2`. Markdown, the lockfile, `src-tauri` and generated code are ignored.

---

### @types/react, @types/react-dom, @types/d3-hierarchy, @types/node
- **License**: MIT
- **Used for**: type declarations
- **Used in**: `app/tsconfig.json` (`types`: `vite/client`, `node`)
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux unverified
- **Notes**: npm, exact `19.3.3`, `19.3.0`, `3.1.7`, `24.19.4`. `@types/node` matches Node 24 and is also visible to `src` code (one tsconfig).

---

## Step 3 (OAuth, IMAP over TLS, fake Gmail; `docs/specs/03-auth-imap.md`, written 2026-12-04, checked against the code 2026-12-05)

Re-checked on 2026-12-05 against the code of step 3 (`Cargo.lock`, `cargo metadata --offline`, a search of the `use`
paths of the crates). "Used in" lists the real files (sources first, then the tests that name the package). Every cell
below holds for the **fake Gmail only**: no test and no documented command ever reached Google. What ran on Windows 11
x86-64 (host `x86_64-pc-windows-msvc`, MSVC): the five new crates, the CLI, the engine and the Tauri shell built and
tested (`make ci`, `make qa-step3`, the shell suites), one real Windows keyring round trip (`make test-keyring`), and
the CLI driven by hand against `make fake-gmail`. **Not run anywhere**: a real Google account, a real browser opened
by `open`, the Unix-only CLI test (Ctrl-C), Linux (WSL has no Secret Service; the step-3 crates were not built there),
macOS, ARM64. A cell says `yes` only for what ran on Windows x86-64; every other OS or CPU is `unverified`. Nothing
here needs a GPU, so the GPU columns say `n/a`. Build prerequisites: a C compiler for `aws-lc-sys` (MSVC on Windows;
Linux and macOS unverified), `libdbus-1-dev` and `pkg-config` on Linux for `keyring`. WSL Ubuntu has no Secret
Service, so the real-keyring path cannot be exercised there (`keyringUnavailable`).

---

### tokio
- **License**: MIT
- **Used for**: async runtime of the step-3 crates: sockets, timers, channels, `spawn_blocking` for keyring and SQLite calls, Ctrl-C
- **Used in**: `crates/auth/src/flow.rs`, `crates/auth/src/loopback.rs`, `crates/auth/src/tokens.rs`, `crates/imap/src/connect.rs`, `crates/imap/src/session.rs`, `crates/imap/src/wire.rs`, `crates/imap/src/raw.rs`, `crates/engine/src/lib.rs`, `crates/engine/src/login.rs`, `crates/engine/src/accounts.rs`, `crates/fake-imap/src/server.rs`, `crates/fake-imap/src/http.rs`, `crates/fake-imap/src/oauth.rs`, `crates/fake-imap/src/imap/mod.rs`, `crates/fake-imap/src/bin/fake_gmail.rs`, `crates/cli/src/cmd/accounts.rs`, `crates/cli/src/cmd/auth/mod.rs`, `app/src-tauri/src/accounts.rs` and the integration tests of every step-3 crate
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux unverified
- **Notes**: Exact `1.54.1`; already compiled for Tauri. `default-features = false`, features chosen per crate. Never in `model`, `headers`, `bridge` or `wasm` (they stay pure and wasm-compatible).

---

### tokio-util
- **License**: MIT
- **Used for**: `CancellationToken`: cancel a login in progress, stop the loopback listener
- **Used in**: `crates/auth/src/flow.rs`, `crates/engine/src/login.rs`, and the tests `crates/auth/tests/{flow,loopback,hostile_token_endpoint,qa_step3}.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux unverified
- **Notes**: Exact `0.7.20`; already compiled for Tauri.

---

### async-imap
- **License**: MIT OR Apache-2.0
- **Used for**: IMAP client and response parser (`imap-proto` 0.17.0): `CAPABILITY`, `AUTHENTICATE XOAUTH2`, `LIST`, `EXAMINE`
- **Used in**: `crates/imap/src/session.rs`, `crates/imap/src/raw.rs`, `crates/imap/src/connect.rs`, `crates/imap/src/capability.rs`, `crates/imap/src/error.rs`, `crates/imap/src/status.rs`, `crates/imap/src/xoauth2.rs` (the lint-checked writes only in `raw.rs`), `crates/imap/tests/readonly_source_scan.rs` (scans that nobody else uses it), and as a dev-dependency of `whosmailing-fake-imap` in `crates/fake-imap/tests/conformance.rs` (the fake is checked against the real client)
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes (run against the fake Gmail and one real Gmail account: connect, `LIST`, `EXAMINE`, `LOGOUT`, since 2026-12-05) · macOS unverified · Linux unverified
- **Notes**: Exact `0.12.0`, feature `runtime-tokio`. Read-only by construction: no write method of `async_imap::Session` may be called outside `raw.rs` (clippy `disallowed-methods`, wire-level `WriteGuard`). Pulls `chrono` and `pin-utils`: two unmaintained advisories (`DEPENDANCE.md`). Since step 4 it serves only connect, `LIST`, `EXAMINE` and `LOGOUT`: the FETCH path is our own streaming parser (`crates/imap/src/fetch/`, spec 04 D3), because `async-imap`'s parser allocates per message (benched as the `imap_proto_100k` spike) and its stream ends after one unparsable response. The public API of `whosmailing-imap` hides it, so it can be replaced.

---

### rustls, tokio-rustls
- **License**: rustls: Apache-2.0 OR ISC OR MIT · tokio-rustls: MIT OR Apache-2.0 (crypto provider `aws-lc-rs`: ISC AND (Apache-2.0 OR ISC); `aws-lc-sys`: several permissive licenses, all on the allow-list once ISC is added)
- **Used for**: TLS 1.2+ for IMAP (`imap.gmail.com:993`) and for the three Google HTTPS endpoints; certificate chain, host name and expiry always checked (invariant I7)
- **Used in**: `crates/net/src/tls.rs`, `crates/net/src/endpoints.rs`, `crates/net/src/error.rs`, `crates/imap/src/connect.rs`, `crates/fake-imap/src/tls.rs`, `crates/fake-imap/src/server.rs` (server side), `crates/net/tests/tls_validation.rs`, `crates/auth/tests/common/stub.rs`, `crates/fake-imap/tests/` (`binary.rs`, `conformance.rs`, `common/mod.rs`)
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes (against the fake's CA over loopback; the refusals of unknown CA, wrong name, expired and self-signed certificates were exercised; Google's real chain never) · macOS unverified · Linux unverified
- **Notes**: Exact `0.23.48` and `0.26.6`, features `aws_lc_rs`, `std`, `tls12` (rustls) and `aws_lc_rs`, `tls12` (tokio-rustls), no default features. **`aws-lc-sys` 0.47.0 compiles C** (and assembly): Windows needs the MSVC Build Tools (NASM objects are prebuilt), Linux and macOS need a C compiler, both unverified; ARM64 build unverified. Adds the `ISC` license to the tree. There is no code path that accepts an invalid certificate.

---

### webpki-roots
- **License**: CDLA-Permissive-2.0 (new license in the tree: notice duty in `DEPENDANCE.md`)
- **Used for**: Mozilla root certificates compiled in: the only trust anchors of production builds
- **Used in**: `crates/net/src/tls.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes (compiled in and used by the one `ClientConfig`; matched against Google's real chain: never) · macOS unverified · Linux unverified
- **Notes**: Exact `1.0.12`. Data, not code: the roots change by bumping the crate, so an old binary keeps old roots. Alternatives rejected in the spec: `webpki-root-certs`, `rustls-platform-verifier` (OS trust store). No network or file at run time.

---

### oauth2
- **License**: MIT OR Apache-2.0
- **Used for**: PKCE S256, authorization URL, code exchange, token refresh and revocation requests
- **Used in**: `crates/auth/src/client.rs`, `crates/auth/src/flow.rs`, `crates/auth/src/http.rs`, `crates/auth/src/tokens.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes (against the fake OAuth endpoints only) · macOS unverified · Linux unverified
- **Notes**: Exact `5.0.0` (January 2025), `default-features = false`, no `pkce-plain`. Pulls `rand` 0.8, `sha2` 0.10, `chrono`, `thiserror` 1 (duplicate versions). Its errors carry response bodies: never `Debug`-print them.

---

### reqwest
- **License**: MIT OR Apache-2.0
- **Used for**: HTTPS client for the Google authorization check, token and revocation endpoints
- **Used in**: `crates/auth/src/http.rs`, `crates/auth/src/flow.rs`, `crates/auth/src/tokens.rs`, `crates/auth/src/testing.rs` (the simulated browser), `crates/auth/tests/common/mod.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes (against the fake HTTPS endpoints only) · macOS unverified · Linux unverified
- **Notes**: Exact `0.13.5`, `default-features = false`, feature `rustls`; built with `https_only(true)`, no redirect, no proxy and a body cap. Tauri already compiles the same version and Cargo unifies the TLS feature into it; Tauri itself makes no HTTP request, and any plugin that did would be a new network endpoint to review.

---

### open
- **License**: MIT
- **Used for**: opens the consent URL in the default browser
- **Used in**: `crates/auth/src/browser.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows limited (compiled; the URL guard is unit-tested; no real browser was opened: every test and command used `--no-browser` or a simulated browser) · macOS unverified · Linux unverified (needs `xdg-open` or a similar opener)
- **Notes**: Exact `5.4.5`. On Windows it starts PowerShell (about 300 ms, slower on a managed PC); the URL travels in an environment variable, never on a command line. `--no-browser` prints the URL instead. A headless machine has no browser.

---

### keyring
- **License**: MIT OR Apache-2.0
- **Used for**: stores the refresh token (the only persisted secret) in the operating system keyring
- **Used in**: `crates/auth/src/keyring_store.rs`, `crates/auth/tests/keyring_real.rs` (ignored, opt-in: `make test-keyring`)
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes (Windows Credential Manager: one real round trip passed under a throwaway service name; normal use with a real token never run) (Credential Manager) · macOS unverified (Keychain) · Linux unverified (Secret Service; `limited` at best: not usable without one)
- **Notes**: Exact `3.6.3`, `default-features = false`, one platform feature per target: Windows `windows-native` (Credential Manager, blob limit 2,560 bytes: one refresh token fits), macOS `apple-native` (Keychain, may prompt), Linux `sync-secret-service` + `crypto-rust` (needs `libdbus-1-dev` and `pkg-config` to build and a running Secret Service to work). **WSL and headless Linux get `keyringUnavailable`: there is no file fallback by design.** No automated test touches the developer's keyring except the ignored `keyring_real` test, under a throwaway service name. v4.2.0 exists and is deliberately not used (spec 03 decision 5).

---

### zeroize
- **License**: Apache-2.0 OR MIT
- **Used for**: wipes the memory of tokens and secrets on drop (`Secret`)
- **Used in**: `crates/net/src/secret.rs`, `crates/imap/src/xoauth2.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux unverified
- **Notes**: Exact `1.9.2`. `Secret` has a redacted `Debug` and no `Display`, `Serialize` or `Eq`.

---

### url
- **License**: MIT OR Apache-2.0
- **Used for**: parses and validates URLs (authorization URL before it is opened, endpoints)
- **Used in**: `crates/net/src/endpoints.rs`, `crates/auth/src/browser.rs`, `crates/auth/src/client.rs`, `crates/auth/src/flow.rs`, `crates/auth/src/loopback.rs`, `crates/auth/src/tokens.rs`, `crates/engine/src/config.rs`, `crates/engine/src/login.rs`, `crates/fake-imap/src/oauth.rs`; tests of `net`, `auth`, `imap`, `engine`, `fake-imap` and `crates/cli/tests/support/mod.rs` (`Endpoints::fake` takes a `Url`)
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux unverified
- **Notes**: Exact `2.5.9`; already in the tree through Tauri and `idna`.

---

### base64
- **License**: MIT OR Apache-2.0
- **Used for**: base64 of the SASL lines in the fake server and in test helpers (the XOAUTH2 initial response of production code is encoded by `async-imap`, which depends on `base64` 0.23 itself)
- **Used in**: no code of ours encodes XOAUTH2 (`async-imap` does); our own uses are `crates/fake-imap/src/mailstore.rs`, `crates/fake-imap/src/server.rs`, `crates/fake-imap/src/tokens.rs`, `crates/fake-imap/src/imap/commands.rs` (the fake decodes the client's SASL lines), the unit-test peer `crates/imap/src/testing.rs` and `crates/fake-imap/tests/protocol.rs`, `crates/fake-imap/tests/common/mod.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux unverified
- **Notes**: Exact `0.23.1` in `Cargo.lock`; the lockfile also holds 0.21.7 (pulled by `oauth2` 5.0.0). `whosmailing-imap` lists it only as a dev-dependency (unit-test peer); `whosmailing-fake-imap` as a normal one.

---

### sha2
- **License**: MIT OR Apache-2.0
- **Used for**: SHA-256 of the PKCE code verifier, checked by the fake OAuth server; since step 7 (2026-12-17) the digest and confirm code of a trash move batch (`whosmailing-store`, spec 07 section 7.3: a pure function over the frozen list of UIDs and `X-GM-MSGID`s)
- **Used in**: `crates/fake-imap/src/tokens.rs`, `crates/fake-imap/src/mailstore.rs`; `crates/store/src/trash_move_digest.rs` (step 7: the digest v2 and the 12-character confirm code)
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux unverified
- **Notes**: Exact `0.11.3`; `oauth2` pulls `sha2` 0.10 (duplicate warning). The `whosmailing-fake-imap` use is test support only (production PKCE is done by `oauth2`); the `whosmailing-store` use ships in the CLI and the shell.

---

### rfd
- **License**: MIT
- **Used for**: the native confirmation window shown before every real trash move of the desktop app (a modal message box the webview can neither draw, click nor script; spec 07 D20, I44, A13)
- **Used in**: `app/src-tauri/src/confirm.rs` (the only file that names it) and `app/src-tauri/examples/confirm_window.rs` (a by-hand check with no database, network or webview)
- **Hardware**: x86-64 compiled on Windows (the example window was opened by hand on Windows 11 on 2026-12-21; the window inside the running app was used once by the user on a real move, 2026-12-22, no detailed check) · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows limited (builds; Task Dialog with `common-controls-v6`; the `confirm_window` example (`cargo run -p whosmailing-app --example confirm_window` today) was run by hand on 2026-12-21: the second button gave `confirmed`; Cancel, Enter, Escape and the close box gave `declined`; Cancel had the initial focus; the user used the window inside the running desktop app on a real move on 2026-12-22 with the 0.9.0 app, Windows 11, no detailed check recorded) · macOS unverified (`NSAlert`, one extra crate in the lockfile) · Linux unverified, and likely **not working**: rfd 0.18.0's GTK 3 async message dialog maps the two custom buttons to `Ok` and `Cancel` (not `Custom`), so the shell, which treats everything but `Custom(go label)` as a refusal, can never read a yes there
- **Notes**: Exact `0.18.0`, `default-features = false`, features `common-controls-v6` and `gtk3`; `xdg-portal` and `wayland` off. The first button is the safe one ("Annuler"), only a click on the second is a yes; every other outcome (close box, Esc, no window, timeout, error, a second request while a window is open) is a refusal. It contains `unsafe` and `unwrap` of its own; the shell removes every NUL and control character from the text first.

---

### rpassword
- **License**: Apache-2.0 (its helper `rtoolbox` 0.0.6 is also Apache-2.0, pulled only by it)
- **Used for**: reading an app password from the terminal without echo (`whosmailing auth login --app-password-prompt`, spec 09 D16); the stdin way (`--app-password-stdin`) needs no dependency
- **Used in**: `crates/cli/src/cmd/auth/password_input.rs` (the only file that names it); `whosmailing-cli` only, never `engine`, `imap`, the shell or the wasm graph
- **Hardware**: x86-64 compiled on Windows · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows limited (builds, and the tests that drive the CLI use `--app-password-stdin` against the fake Gmail; **the hidden prompt itself was never tried by hand**, neither in the Windows console nor in Git Bash) · macOS unverified · Linux unverified
- **Notes**: Exact `7.5.5`, Apache-2.0 read from `cargo metadata --offline` on 2026-12-22; it brings `rtoolbox` 0.0.6 (new in `Cargo.lock`) and uses `libc` and `windows-sys`, already in the lockfile. Added on 2026-12-22 (step 9).

---

### rcgen
- **License**: MIT OR Apache-2.0
- **Used for**: generates a test CA and leaf certificates at run time, so no key or certificate is committed
- **Used in**: `crates/fake-imap/src/tls.rs`, `crates/net/src/endpoints.rs` (unit tests), `crates/net/tests/tls_validation.rs`, `crates/auth/tests/common/stub.rs`
- **Hardware**: x86-64 yes · ARM64 unverified · Apple Silicon unverified · Intel Mac unverified · NVIDIA GPU n/a (CPU only) · AMD/ROCm n/a (CPU only)
- **OS**: Windows yes · macOS unverified · Linux unverified
- **Notes**: `0.14.11` in `Cargo.lock` (the manifest asks `0.14.10`), features `aws_lc_rs`, `pem`. Must never appear in the release graph of `whosmailing-cli` or `whosmailing-app`, nor `whosmailing-fake-imap` nor the feature `fake-endpoints` (`make check-net`).

---

## Step 10 (public release; `docs/specs/10-public-release.md`)

No new library. `directories` is now also used by the desktop shell (`app/src-tauri/src/channel.rs`, the Store version's
folders). The one new import is a build tool.

### Windows SDK (`makeappx.exe`, `makepri.exe`)
- **License**: Microsoft Software License Terms (proprietary; nothing of it is redistributed)
- **Used for**: packing the unsigned MSIX of the Microsoft Store channel and its `resources.pri`; the App Certification Kit of the same SDK is run by the user
- **Used in**: `scripts/msix.py` (called by `scripts/dist.py`)
- **Hardware**: x86-64 yes (10.0.26100.0, packs a trial package) · ARM64 unverified · Apple Silicon n/a (Windows tool) · Intel Mac n/a (Windows tool) · NVIDIA GPU n/a · AMD/ROCm n/a
- **OS**: Windows yes · macOS n/a (Windows tool) · Linux n/a (Windows tool)
- **Notes**: found through `WHOSMAILING_MAKEAPPX`, else the newest `x64` one of the Windows Kits. The package was never installed or submitted.

---

## Summary
| Import | License | Windows | macOS | Linux | NVIDIA GPU | Apple Silicon |
|--------|---------|---------|-------|-------|------------|---------------|
| rayon | MIT OR Apache-2.0 | yes | unverified | yes | n/a | unverified |
| serde | MIT OR Apache-2.0 | yes | unverified | yes | n/a | unverified |
| serde_json | MIT OR Apache-2.0 | yes | unverified | yes | n/a | unverified |
| hashbrown | MIT OR Apache-2.0 | yes | unverified | yes | n/a | unverified |
| thiserror | MIT OR Apache-2.0 | yes | unverified | yes | n/a | unverified |
| mail-parser | Apache-2.0 OR MIT | yes | unverified | yes | n/a | unverified |
| psl | MIT/Apache-2.0 (+ list data MPL-2.0) | yes | unverified | yes | n/a | unverified |
| idna | MIT OR Apache-2.0 (+ ICU4X: Unicode-3.0) | yes | unverified | yes | n/a | unverified |
| unicode-security | MIT/Apache-2.0 | yes | unverified | yes | n/a | unverified |
| unicode-normalization | (MIT OR Apache-2.0) AND Unicode-3.0 | yes | unverified | yes | n/a | unverified |
| rusqlite | MIT | yes | unverified | yes | n/a | unverified |
| directories | MIT OR Apache-2.0 | yes | unverified | yes | n/a | unverified |
| clap | MIT OR Apache-2.0 | yes | unverified | yes | n/a | unverified |
| anyhow | MIT OR Apache-2.0 | yes | unverified | yes | n/a | unverified |
| memory-stats | MIT OR Apache-2.0 | yes | unverified | yes | n/a | unverified |
| windows-sys | MIT OR Apache-2.0 | yes | n/a (not compiled) | n/a (not compiled) | n/a | unverified |
| libc | MIT OR Apache-2.0 | n/a (not compiled) | unverified | yes | n/a | unverified |
| tempfile | MIT OR Apache-2.0 | yes | unverified | yes | n/a | unverified |
| criterion | Apache-2.0 OR MIT | yes | unverified | yes | n/a | unverified |
| proptest | MIT OR Apache-2.0 | yes | unverified | yes | n/a | unverified |
| tauri | Apache-2.0 OR MIT | yes (builds, tests; window not launched by a test) | unverified | unverified | n/a | unverified |
| tauri-build | Apache-2.0 OR MIT | yes | unverified | unverified | n/a | unverified |
| wasm-bindgen | MIT OR Apache-2.0 | yes (engine runs in Node, not in a browser test) | unverified | unverified | n/a | unverified |
| ts-rs | MIT | yes | unverified | unverified | n/a | unverified |
| react, react-dom | MIT | yes | unverified | unverified | n/a | unverified |
| zustand | MIT | yes | unverified | unverified | n/a | unverified |
| @tanstack/react-virtual | MIT | yes | unverified | unverified | n/a | unverified |
| d3-hierarchy | ISC | yes | unverified | unverified | n/a | unverified |
| @tauri-apps/api | Apache-2.0 OR MIT | yes (fake `invoke` only) | unverified | unverified | n/a | unverified |
| @fontsource-variable/inter, @fontsource/jetbrains-mono | OFL-1.1 (font license) | yes (bundled) | unverified | unverified | n/a | unverified |
| vite | MIT | yes | unverified | unverified | n/a | unverified |
| @vitejs/plugin-react | MIT | yes | unverified | unverified | n/a | unverified |
| typescript | Apache-2.0 | yes | unverified | unverified | n/a | unverified |
| vitest | MIT | yes | unverified | unverified | n/a | unverified |
| jsdom | MIT | yes | unverified | unverified | n/a | unverified |
| @testing-library/react, @testing-library/dom, @testing-library/jest-dom | MIT | yes | unverified | unverified | n/a | unverified |
| @tauri-apps/cli | Apache-2.0 OR MIT | limited (`--version` only) | unverified | unverified | n/a | unverified |
| eslint, typescript-eslint, eslint-plugin-react-hooks | MIT | yes | unverified | unverified | n/a | unverified |
| prettier | MIT | yes | unverified | unverified | n/a | unverified |
| @types/react, @types/react-dom, @types/d3-hierarchy, @types/node | MIT | yes | unverified | unverified | n/a | unverified |
| tokio | MIT | yes | unverified | unverified | n/a | unverified |
| tokio-util | MIT | yes | unverified | unverified | n/a | unverified |
| async-imap | MIT OR Apache-2.0 | yes (fake only) | unverified | unverified | n/a | unverified |
| rustls, tokio-rustls | Apache-2.0 OR ISC OR MIT, MIT OR Apache-2.0 (+ aws-lc: ISC and others) | yes (fake only) | unverified | unverified | n/a | unverified |
| webpki-roots | CDLA-Permissive-2.0 | yes (compiled in; Google's chain never) | unverified | unverified | n/a | unverified |
| oauth2 | MIT OR Apache-2.0 | yes (fake only) | unverified | unverified | n/a | unverified |
| reqwest | MIT OR Apache-2.0 | yes (fake only) | unverified | unverified | n/a | unverified |
| open | MIT | limited (no real browser opened) | unverified | unverified | n/a | unverified |
| keyring | MIT OR Apache-2.0 | yes (one real round trip) | unverified | unverified (no Secret Service in WSL: `keyringUnavailable`) | n/a | unverified |
| zeroize | Apache-2.0 OR MIT | yes | unverified | unverified | n/a | unverified |
| url | MIT OR Apache-2.0 | yes | unverified | unverified | n/a | unverified |
| base64 | MIT OR Apache-2.0 | yes | unverified | unverified | n/a | unverified |
| sha2 | MIT OR Apache-2.0 | yes | unverified | unverified | n/a | unverified |
| rcgen | MIT OR Apache-2.0 | yes | unverified | unverified | n/a | unverified |
| Windows SDK (makeappx, makepri; build tool) | Microsoft Software License Terms | yes (packs) | n/a | n/a | n/a | n/a |
| rpassword (and its helper rtoolbox) | Apache-2.0 | limited (builds; the hidden prompt never tried by hand) | unverified | unverified | n/a | unverified |
