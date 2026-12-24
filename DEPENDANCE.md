# Dependencies

One line per dependency, added the moment it is introduced.
The license is always filled in: it determines whether commercial use is possible.

The product and the workspace crates were called MailScan / `mailscan-*` until the rename of 2026-12-23 (spec 11); dated
entries that record a run before it were obtained under the old names.

Source of the lines below: `[workspace.dependencies]` in the root `Cargo.toml` (versions equal the
resolved ones in `Cargo.lock`), licenses from `cargo metadata --offline`, re-checked on 2026-12-03 (the step-3 rows on 2026-12-05). Lines
were added on 2026-12-02 (the step 1 scaffold, then `idna` and `unicode-security` with the round-3 spoofing
work of the same day), except `unicode-normalization` (direct dependency of `whosmailing-headers` since
2026-12-03, round 4) and the widening of `libc` to every Unix target (2026-12-03, round 6). No dependency was
added by rounds 5 to 10. Where a package is used is in `IMPORT.md`.

**2026-12-03, step 2 Phase 0 (UI scaffold, spec `docs/specs/02-ui.md` section 12.1):** four Rust dependencies
(`tauri`, `tauri-build`, `wasm-bindgen`, `ts-rs`), the `wasm-bindgen` CLI as a tool, and the whole npm side of
`app/` (25 direct packages, exact versions, lockfile committed) were added; they are in the sections
"Runtime", "npm packages" and "Tools" below. The Tauri tree adds about 310 transitive crates to `Cargo.lock`
(no existing package changed version); `make security` passes on it.

**2026-12-04, step 2 closed:** no package was added after Phase 0. What changed is how three existing ones are
used: `serde_json` gets the feature `float_roundtrip` in `whosmailing-bridge` (`normalize_response` and the golden
files re-parse `f64` values such as `shareOfLevel`; without exact round-tripping the last digit could differ
between the wasm and the native builds, and the contract is compared byte for byte); `proptest` is also a
dev-dependency of `whosmailing-bridge` (`tests/props.rs`); `serde` and `serde_json` are used by the bridge and
`serde_json` by the Tauri shell. Versions below were re-read from `Cargo.lock` and licenses from
`cargo metadata --offline` on 2026-12-04 (`ts-rs` is not resolved by the offline metadata because it is optional and off by default; its `Cargo.toml` in the local registry says MIT).

**2026-12-04, step 3 Phase 0 (OAuth, IMAP, fake Gmail, spec `docs/specs/03-auth-imap.md` section 12):** nine
new packages (`async-imap`, `tokio-rustls`, `rustls`, `webpki-roots`, `oauth2`, `open`, `keyring`, `zeroize`, `rcgen`)
and six packages the Tauri tree already compiles that become direct dependencies of the new crates `net`, `auth`,
`imap`, `engine` and `fake-imap` (`tokio`, `tokio-util`, `reqwest`, `url`, `base64`, `sha2`). Their rows are in "Runtime", "Development" and the crates table
below, marked "step 3". **Checked on 2026-12-05 against the built crates:** every version in these rows equals
`Cargo.lock` and every license equals `cargo metadata --offline`, except `rcgen`, which resolved to 0.14.11 (the
manifest asks 0.14.10). `make security` passes (`advisories ok, bans ok, licenses ok, sources ok`) with `.cargo/deny.toml`
now allowing `ISC` and `CDLA-Permissive-2.0` and holding an AGPL-3.0-only exception for each of the five new crates.
New licenses in the tree: `ISC` and `CDLA-Permissive-2.0` (see License alerts); two **unmaintained** advisories
(warnings under `make security`, not failures): RUSTSEC-2026-0543 (`chrono`) and RUSTSEC-2026-0441 (`pin-utils`), both
pulled by `async-imap` (`chrono` is also in `Cargo.lock` through `serde_with`). Dev-dependencies added by the crates
since phase 0 are already-listed packages: `url` (tests of `imap`), `rcgen` and `tokio-rustls` (tests of `net` and
`auth`, the in-test HTTPS stub), `proptest`, `tempfile`; `net`, `auth` and `engine` also list themselves as
dev-dependencies with the feature `fake-endpoints`. No package was added after phase 0.

**2026-12-07, step 4 closed (the scan):** **no new package**; `Cargo.lock` gained only workspace edges between packages
already listed. New direct edges: `whosmailing-engine` now depends on `whosmailing-model` and `whosmailing-headers` (the scan builds
rows and appends to the live model); `libc` 0.2.191 is also a `[target.'cfg(unix)'.dependencies]` of `whosmailing-store`
(the `<db>.lock` code moved there as `DbLock`, same version); dev-dependencies: `proptest` in `whosmailing-store` and
`whosmailing-engine`, `criterion` in `whosmailing-imap` (the `fetch` bench), `rusqlite` in `whosmailing-engine` (tests only: a second
SQLite connection that holds the write lock or forges a row). `async-imap` stays and still pulls the two unmaintained
warnings of `make security`, but the FETCH path is our own parser (`crates/imap/src/fetch/`), so it no longer serves
fetches. Versions and licenses are unchanged from the rows below (read from `Cargo.lock` and `cargo metadata --offline`).

**2026-12-22, step 9 (sign in with an app password, spec `docs/specs/09-app-password.md` section 12):** **one new direct
dependency, `rpassword` 7.5.5 (Apache-2.0), and its helper `rtoolbox` 0.0.6 (Apache-2.0)**, `whosmailing-cli` only (row in
"Runtime"). Versions read from `Cargo.lock`, licenses from `cargo metadata --offline`. Everything else of step 9 uses
packages already listed (`zeroize`, `thiserror`, `url`, `open`, `base64`). No new Tauri plugin, no JavaScript package.
`THIRD-PARTY-NOTICES.md` is generated by `scripts/gen_notices.py` at `make dist` and is not tracked, so it picks the two
crates up by itself.

## Runtime
| Package | Version | License | Purpose | Added on | Notes |
|---------|---------|---------|---------|----------|-------|
| rayon | 1.12.0 | MIT OR Apache-2.0 | data-parallel aggregation and demo generation in `whosmailing-model` | 2026-12-02 | optional (feature `parallel`); off on wasm |
| serde | 1.0.230 | MIT OR Apache-2.0 | `Serialize` / `Deserialize` of query types, CLI output and the wire DTOs of the UI | 2026-12-02 | `derive` feature; optional in model and headers (feature `serde`); normal dependency of `whosmailing-bridge` since 2026-12-03; 2026-12-20: bumped from 1.0.229 (yanked, MSRV problem, not a vulnerability) |
| serde_json | 1.0.157 | MIT OR Apache-2.0 | `--json` output of the CLI; JSON envelope, payloads and golden files of the UI bridge; JSON in the Tauri shell | 2026-12-02 | also a dev-dependency of model; bridge uses the feature `float_roundtrip` (identical `f64` text on wasm and native); `whosmailing-app` and `whosmailing-cli` use it without features; 2026-12-08: bumped from 1.0.154 for RUSTSEC-2026-0649 and RUSTSEC-2026-0650 |
| hashbrown | 0.17.2 | MIT OR Apache-2.0 | hash tables of the string pools and side tables | 2026-12-02 | pulls `foldhash` 0.2.0 (Zlib) |
| thiserror | 2.0.21 | MIT OR Apache-2.0 | error enums of model and store | 2026-12-02 | — |
| mail-parser | 1.0.3 | Apache-2.0 OR MIT | RFC 5322 addresses, RFC 2047 encoded words, legacy charsets, `Date` | 2026-12-02 | `full_encoding` feature pulls `encoding_rs` 0.8.44 ((Apache-2.0 OR MIT) AND BSD-3-Clause); wrapped by `whosmailing-headers` |
| psl | 2.1.269 | MIT/Apache-2.0 (crate code); MPL-2.0 (list data) | Public Suffix List compiled in, registrable domains | 2026-12-02 | the list data is MPL-2.0 (verified 2026-12-02): attribution obligation in License alerts |
| idna | 1.1.0 | MIT OR Apache-2.0 | UTS 46 host to canonical ASCII (Punycode) and back, so `Bücher.DE` and `xn--bcher-kva.de` share one key | 2026-12-02 | non-transitional processing, wrapped by `whosmailing-headers`; pulls `idna_adapter` 1.2.2, `utf8_iter` 1.1.0, `smallvec` 1.16.6 and the ICU4X crates below; builds for wasm32 |
| unicode-security | 0.1.3 | MIT/Apache-2.0 | UTS 39 mixed-script, restriction-level and confusable-skeleton checks (`is_suspicious_host`) | 2026-12-02 | pulls `unicode-normalization` (also a direct dependency, next row) and `unicode-script` 0.5.9 (MIT OR Apache-2.0); flags only, never rewrites a host |
| unicode-normalization | 0.1.26 | (MIT OR Apache-2.0) AND Unicode-3.0 | NFKC fold of display names before the impersonation check (`name_impersonates_address`) | 2026-12-03 | direct dependency of `whosmailing-headers` with `default-features = false`; the same crate version is already in the tree through `unicode-security`; pulls `tinyvec` 1.13.3 (Zlib OR Apache-2.0 OR MIT); builds for wasm32; Unicode-3.0 notice duty in License alerts |
| rusqlite | 0.43.0 | MIT | SQLite access | 2026-12-02 | `bundled` feature compiles SQLite (public domain) via `libsqlite3-sys` 0.40.0 (MIT); store adds `limits` and `hooks` |
| directories | 6.0.0 | MIT OR Apache-2.0 | default per-user database path | 2026-12-02 | since 2026-12-23 also a direct dependency of `whosmailing-app` (the Store version's folders, `channel.rs`); no new package |
| clap | 4.6.10 | MIT OR Apache-2.0 | CLI argument parsing | 2026-12-02 | `derive` feature |
| anyhow | 1.0.105 | MIT OR Apache-2.0 | error context at the CLI edge | 2026-12-02 | cli only |
| memory-stats | 1.2.0 | MIT OR Apache-2.0 | current RSS in the benchmark | 2026-12-02 | cli only |
| windows-sys | 0.101.0 | MIT OR Apache-2.0 | `GetProcessMemoryInfo` for peak RSS | 2026-12-02 | cli, Windows only; features `Win32_System_ProcessStatus`, `Win32_System_Threading`; the lockfile also holds 0.52.0 and 0.61.2 pulled by other crates |
| libc | 0.2.191 | MIT OR Apache-2.0 | `O_NOFOLLOW` / `O_NONBLOCK` / `ELOOP` for the `<db>.lock` file (every Unix); `getrusage` for peak RSS (macOS) | 2026-12-02 | cli, `[target.'cfg(unix)'.dependencies]` since 2026-12-03; also `whosmailing-store` (same section, since 2026-12-05, step 4 phase 0: the `<db>.lock` code now lives in `crates/store/src/lock.rs`, spec 04 A5; no new package, same version) (it was macOS only before); the Linux path is built and run under WSL Ubuntu, the macOS `getrusage` path never |
| tempfile | 3.27.0 | MIT OR Apache-2.0 | private temporary directory of `whosmailing bench` | 2026-12-02 | normal dependency of cli; dev-dependency of store (tests, bench) |
| tauri | 2.13.0 | Apache-2.0 OR MIT | the desktop shell (webview window, IPC, ACL) | 2026-12-03 | crate `whosmailing-app` only; `default-features = false`, features `wry`, `common-controls-v6`, `x11`, `dbus` (no `compression`, no `protocol-asset`); pulls `wry`, `tao`, `tauri-runtime-wry`, `webview2-com` (Windows), the GTK 3 and `webkit2gtk` bindings (Linux) and the objc2 crates (macOS), about 310 crates in all; built only by `make app-*` |
| tauri-build | 2.8.0 | Apache-2.0 OR MIT | build script of `whosmailing-app`: app manifest, ACL, Windows resources | 2026-12-03 | build-dependency; `tauri-codegen`, `tauri-utils` 2.11.0 and `tauri-winres` come with it |
| wasm-bindgen | =0.2.130 | MIT OR Apache-2.0 | exports of the browser engine (`init`, `call`, `version`) | 2026-12-03 | crate `whosmailing-wasm`; **exact `=` pin**: it must equal the `wasm-bindgen` CLI (`scripts/check_wasm_bindgen.py`); pulls `wasm-bindgen-macro`, `-macro-support` and `-shared` |
| ts-rs | 12.0.1 | MIT | TypeScript types generated from the bridge DTOs (`make types`) | 2026-12-03 | optional, bridge feature `ts` (off by default, never in the wasm or Tauri builds); pulls `ts-rs-macros` |
| tokio | 1.54.1 | MIT | async runtime of the step-3 crates (`whosmailing-auth`, `-imap`, `-engine`, `-fake-imap`, the CLI) | 2026-12-04 | step 3; `default-features = false`, features chosen per crate (`rt`, `rt-multi-thread`, `net`, `time`, `io-util`, `sync`, `macros`, `signal`); already compiled for Tauri, same version |
| tokio-util | 0.7.20 | MIT | `CancellationToken` of the login flow and the engine | 2026-12-04 | step 3; `default-features = false`; already in the tree |
| async-imap | 0.12.0 | MIT OR Apache-2.0 | IMAP client and response parser (`whosmailing-imap`) | 2026-12-04 | step 3; feature `runtime-tokio`, `default-features = false`; pulls `imap-proto` 0.17.0 (MIT OR Apache-2.0), `chrono` and `pin-utils`: **two unmaintained advisories**, RUSTSEC-2026-0543 (`chrono`) and RUSTSEC-2026-0441 (`pin-utils`), warnings under `-W unmaintained`, not failures; its public API stays hidden behind `whosmailing-imap`, so it can be replaced |
| rustls | 0.23.48 | Apache-2.0 OR ISC OR MIT | TLS for IMAP and HTTPS (`whosmailing-net`, the one `ClientConfig`) | 2026-12-04 | step 3; features `aws_lc_rs`, `std`, `tls12`, no default features; provider `aws-lc-rs` 1.19.0 (`ISC AND (Apache-2.0 OR ISC)`) and `aws-lc-sys` 0.47.0 (`ISC AND (Apache-2.0 OR ISC) AND Apache-2.0 AND MIT AND BSD-3-Clause AND ...`): **compiles C**, needs a C compiler; adds the `ISC` license |
| tokio-rustls | 0.26.6 | MIT OR Apache-2.0 | TLS over tokio streams (`whosmailing-imap`, `whosmailing-fake-imap`) | 2026-12-04 | step 3; features `aws_lc_rs`, `tls12` |
| webpki-roots | 1.0.12 | CDLA-Permissive-2.0 | Mozilla root certificates compiled in (the only trust anchors in production) | 2026-12-04 | step 3, `whosmailing-net`; **new license**, notice duty in License alerts; the roots are data, updating them means bumping the crate |
| oauth2 | 5.0.0 | MIT OR Apache-2.0 | OAuth PKCE (S256 only), authorization URL, code exchange, token and revocation calls (`whosmailing-auth`) | 2026-12-04 | step 3; `default-features = false`, no `pkce-plain`; from January 2025; pulls `rand` 0.8, `sha2` 0.10, `chrono`, `thiserror` 1 (duplicates, warnings); its errors can carry response bodies, never `Debug`-print them |
| reqwest | 0.13.5 | MIT OR Apache-2.0 | HTTP client of the three Google endpoints (authorization check, token, revocation) | 2026-12-04 | step 3, `whosmailing-auth`; `default-features = false`, feature `rustls`; same version as the one Tauri already compiles (Cargo unifies the TLS feature; Tauri makes no HTTP request itself); built with `https_only`, no redirect, no proxy |
| open | 5.4.5 | MIT | opens the consent URL in the default browser (`whosmailing-auth`) | 2026-12-04 | step 3; on Windows starts PowerShell (about 300 ms) |
| keyring | 3.6.3 | MIT OR Apache-2.0 | the refresh token in the OS keyring (`whosmailing-auth`) | 2026-12-04 | step 3; `default-features = false`, platform feature per target: Windows `windows-native`, macOS `apple-native`, Linux `sync-secret-service` + `crypto-rust` (needs `libdbus-1-dev` and `pkg-config` to build); v4.2.0 exists, deliberately not used (spec 03 decision 5) |
| zeroize | 1.9.2 | Apache-2.0 OR MIT | wipes secrets on drop (`Secret` in `whosmailing-net`) | 2026-12-04 | step 3 |
| url | 2.5.9 | MIT OR Apache-2.0 | URL parsing and validation (`whosmailing-auth`, `whosmailing-net`) | 2026-12-04 | step 3; already in the tree through Tauri and `idna` |
| base64 | 0.23.1 | MIT OR Apache-2.0 | XOAUTH2 initial response (`whosmailing-imap`, tests of `whosmailing-fake-imap`) | 2026-12-04 | step 3; the lockfile also holds 0.21.7, pulled by `oauth2` 5.0.0 (a duplicate warning); `async-imap` and `whosmailing-fake-imap` use 0.23.1; `whosmailing-imap` has it as a dev-dependency only |
| sha2 | 0.11.3 | MIT OR Apache-2.0 | PKCE S256 check in `whosmailing-fake-imap`; since 2026-12-17 (step 7 phase 0, spec 07 section 14, A8) also the batch digest of a trash move in `whosmailing-store` (a pure function, no I/O) | 2026-12-04 | step 3; `oauth2` pulls a second version, 0.10 (duplicate warning); the edge from `whosmailing-store` puts it in the release graph of the CLI and the shell: no new package, no new license, `Cargo.lock` gains one dependency line of `whosmailing-store` |
| rfd | 0.18.0 | MIT | the native confirmation window of a real trash move (`whosmailing-app`, `app/src-tauri/src/confirm.rs` and the example `confirm_window`; spec 07 D20, I44, A13) | 2026-12-20 | step 7 amendment; `default-features = false`, features `common-controls-v6` (custom button texts of the Windows Task Dialog) and `gtk3` (already linked by Tauri); `xdg-portal` and `wayland` off (they need a portal and `zenity` at run time); exact pin in the root `[workspace.dependencies]`, never a dependency of any other crate (`check-net` check 8); `Cargo.lock` gains `rfd` and, for macOS only, `objc2-uniform-type-identifiers` 0.3.2 (`Zlib OR Apache-2.0 OR MIT`); contains `unsafe` and a few `unwrap`s of its own (its GTK 3 backend unwraps a `CString` of the text: the shell strips NUL and controls first); **its GTK 3 async dialog returns `Ok` / `Cancel` for custom buttons, never `Custom`, so on Linux every answer is a refusal until that is settled by hand** |
| rpassword | 7.5.5 | Apache-2.0 | the hidden password prompt of `whosmailing auth login --app-password-prompt` (`whosmailing-cli` only; never in `engine`, `imap`, the shell or the wasm graph; spec 09 D16, section 12) | 2026-12-22 | step 9; read from `Cargo.lock` and `cargo metadata --offline`; pulls `rtoolbox` and `windows-sys` and `libc` (both already in the lockfile); the only way to read a password without echo that needs no `unsafe` of ours |
| rtoolbox | 0.0.6 | Apache-2.0 | helper of `rpassword` (transitive, `whosmailing-cli` graph only) | 2026-12-22 | step 9; new in `Cargo.lock` with `rpassword` |

### Transitive ICU4X crates (Unicode-3.0)
`idna` 1.1.0 reaches the ICU4X crates through `idna_adapter`: `icu_collections`, `icu_locale_core`, `icu_normalizer`, `icu_normalizer_data`, `icu_properties`, `icu_properties_data`, `icu_provider` (all 2.4.0), `litemap` 0.8.3, `potential_utf` 0.1.6, `tinystr` 0.8.5, `writeable` 0.6.4, `yoke` 0.8.4 and `zerofrom` 0.1.8, `zerotrie` 0.2.5, `zerovec` 0.11.9 (plus the `*-derive`, `displaydoc` 0.2.7 and `synstructure` 0.14.0 proc macros, build time only). They are not direct dependencies and are not
listed one by one in `IMPORT.md`. Their license is **Unicode-3.0** (permissive: keep the copyright and
permission notice with copies of the data files and software; the `*_data` crates embed Unicode data). It is
new in the tree and is on the `.cargo/deny.toml` allow-list. Obligation at packaging time (step 8): the
third-party notices file must carry the Unicode-3.0 notice next to the MPL-2.0 one. `unicode-normalization`
is `(MIT OR Apache-2.0) AND Unicode-3.0`, so it carries the same notice (it is a direct dependency since 2026-12-03).

## Development
| Package | Version | License | Purpose | Added on | Notes |
|---------|---------|---------|---------|----------|-------|
| criterion | 0.8.2 | Apache-2.0 OR MIT | Criterion benchmarks (`cargo bench`; step 4: also `whosmailing-imap`, the FETCH parser) | 2026-12-02 | `default-features = false`, `cargo_bench_support` |
| proptest | 1.12.0 | MIT OR Apache-2.0 | property tests (model, headers, bridge; step 4: store, engine) | 2026-12-02 | counterexamples committed in `proptest-regressions/`; dev-dependency of `whosmailing-bridge` since 2026-12-03 (`tests/props.rs`: sanitized text, `clip` bounds, `dispatch` never panics), of `whosmailing-store` and `whosmailing-engine` since 2026-12-07 (step 4: `scan_resume.rs`, `qa_step4.rs`, `scan/plan.rs`) |
| rcgen | 0.14.11 | MIT OR Apache-2.0 | test CA and leaf certificates generated at run time (`whosmailing-fake-imap`, TLS tests of `whosmailing-net`) | 2026-12-04 | step 3; `default-features = false`, features `aws_lc_rs`, `pem`; the manifest asks 0.14.10 and the lockfile resolves 0.14.11; no key or certificate is committed; must never appear in the release graph of `whosmailing-cli` or `whosmailing-app` (`make check-net`) |

## Workspace crates (path dependencies, AGPL-3.0-only, the project license)
| Package | Version | License | Purpose | Added on | Notes |
|---------|---------|---------|---------|----------|-------|
| whosmailing-model | 0.1.0 | AGPL-3.0-only | columnar model and queries | 2026-12-02 | `default-features = false` at workspace level; store and cli enable `parallel` and `serde` |
| whosmailing-headers | 0.1.0 | AGPL-3.0-only | header parsing | 2026-12-02 | — |
| whosmailing-store | 0.1.0 | AGPL-3.0-only | SQLite persistence | 2026-12-02 | — |
| whosmailing-cli | 0.1.0 | AGPL-3.0-only | the `whosmailing` binary | 2026-12-02 | not a dependency of anything |
| whosmailing-bridge | 0.1.0 | AGPL-3.0-only | wire DTOs, `Session`, enrichment, error codes of the UI | 2026-12-03 | depends on model and headers; used by `whosmailing-wasm` and `whosmailing-app` |
| whosmailing-wasm | 0.1.0 | AGPL-3.0-only | browser engine (`wasm-bindgen` exports) | 2026-12-03 | `cdylib`, not a dependency of anything |
| whosmailing-app | 0.1.0 | AGPL-3.0-only | the Tauri 2 desktop shell (`app/src-tauri`) | 2026-12-03 | depends on bridge (feature `parallel`), model, store; kept out of `make build`, `test`, `lint` and `ci` (see `make ci-app`) |
| whosmailing-net | 0.1.0 | AGPL-3.0-only | `Secret`, the endpoint allow-list, the one rustls `ClientConfig` (`crates/net`) | 2026-12-04 | step 3; shared by auth, imap and fake-imap so they need not depend on each other |
| whosmailing-auth | 0.1.0 | AGPL-3.0-only | OAuth PKCE loopback flow, token provider, OS keyring store (`crates/auth`) | 2026-12-04 | step 3 |
| whosmailing-imap | 0.1.0 | AGPL-3.0-only | read-only IMAP session over TLS with XOAUTH2, SPECIAL-USE (`crates/imap`) | 2026-12-04 | step 3; does not depend on `whosmailing-auth` |
| whosmailing-engine | 0.1.0 | AGPL-3.0-only | account login state machine, folders, examine, logout (`crates/engine`) | 2026-12-04 | step 3; used by the CLI and the Tauri shell |
| whosmailing-fake-imap | 0.1.0 | AGPL-3.0-only | fake Gmail: IMAP and OAuth endpoints for tests, binary `fake-gmail` (`crates/fake-imap`) | 2026-12-04 | step 3; test and manual use only, never in a release graph (`make check-net`) |

## npm packages (`app/package.json`, exact versions, `app/package-lock.json` committed)
`.npmrc` sets `save-exact=true`, `engine-strict=true` and `ignore-scripts=true`; Node `>=24.19 <25`, npm 12. `npm ci` installs from the
lockfile (269 packages in the lockfile, 233 installed on Windows x64; by the lockfile `dev` flag: 12 not
development, 257 development, optional platform binaries included). Licenses are verified by `app/scripts/check_npm_licenses.py` (`make ui-check`).
Versions and licenses as in spec 02-ui.md section 12.1, re-verified with `npm view` and the lockfile on 2026-12-03.

### Production
| Package | Version | License | Purpose | Added on | Notes |
|---------|---------|---------|---------|----------|-------|
| react | 19.3.1 | MIT | UI components | 2026-12-03 | — |
| react-dom | 19.3.1 | MIT | DOM renderer | 2026-12-03 | — |
| zustand | 5.1.0 | MIT | view, level and prefs stores | 2026-12-03 | — |
| @tanstack/react-virtual | 3.14.32 | MIT | virtualized rows of the list view | 2026-12-03 | — |
| d3-hierarchy | 3.1.3 | ISC | squarified treemap layout | 2026-12-03 | layout only; no other d3 module |
| @tauri-apps/api | 2.13.0 | Apache-2.0 OR MIT | `invoke` of the three backend commands | 2026-12-03 | only in the `tauri` build (dynamic import by `__BACKEND__`; `app/src/backend/tauri.ts`) |
| @fontsource-variable/inter | 5.3.0 | OFL-1.1 | bundled UI font (Inter Variable) | 2026-12-03 | font license: OFL-1.1, allowed by the license check for `@fontsource*` only; the license text must ship with the fonts (step 8 notices file) |
| @fontsource/jetbrains-mono | 5.3.0 | OFL-1.1 | bundled monospace font | 2026-12-03 | same as above |

### Development
| Package | Version | License | Purpose | Added on | Notes |
|---------|---------|---------|---------|----------|-------|
| vite | 8.4.1 | MIT | dev server and bundler | 2026-12-03 | modes `web`, `tauri`, `mock` |
| @vitejs/plugin-react | 6.3.1 | MIT | React transform and fast refresh | 2026-12-03 | — |
| typescript | 6.0.3 | Apache-2.0 | type checking (`tsc --noEmit`) | 2026-12-03 | not 7.x: `typescript-eslint` 8.74.0 declares `<6.1.0` |
| vitest | 5.1.2 | MIT | unit and headless tests | 2026-12-03 | projects `unit` and `headless` (36 test files, 353 tests passing on 2026-12-04) |
| jsdom | 31.0.1 | MIT | DOM for the `unit` project | 2026-12-03 | — |
| @testing-library/react | 16.3.3 | MIT | component tests | 2026-12-03 | — |
| @testing-library/dom | 10.4.2 | MIT | peer of the react binding | 2026-12-03 | — |
| @testing-library/jest-dom | 8.0.0 | MIT | DOM matchers | 2026-12-03 | — |
| @tauri-apps/cli | 2.13.0 | Apache-2.0 OR MIT | the `tauri` command (`make run`, `make app-build`) | 2026-12-03 | prebuilt binary per platform from an optional dependency; replaces `cargo install tauri-cli` (spec 12.1) |
| eslint | 10.16.0 | MIT | lint | 2026-12-03 | — |
| typescript-eslint | 8.74.0 | MIT | TypeScript rules for ESLint | 2026-12-03 | — |
| eslint-plugin-react-hooks | 7.1.1 | MIT | rules of hooks | 2026-12-03 | pulls `@babel/core` and `browserslist`, hence `caniuse-lite` (CC-BY-4.0, see License alerts) |
| prettier | 3.10.2 | MIT | format check | 2026-12-03 | — |
| @types/react | 19.3.3 | MIT | types | 2026-12-03 | — |
| @types/react-dom | 19.3.0 | MIT | types | 2026-12-03 | — |
| @types/d3-hierarchy | 3.1.7 | MIT | types | 2026-12-03 | — |
| @types/node | 24.19.4 | MIT | types for `vite.config.ts` and the scripts | 2026-12-03 | matches Node 24 |

## Tools (installed on the machine, never a dependency)
| Tool | Version | License | Purpose | Added on | Notes |
|------|---------|---------|---------|----------|-------|
| wasm-bindgen-cli | 0.2.130 | MIT OR Apache-2.0 | `make wasm-pkg`: turns the `.wasm` into a browser package | 2026-12-03 | `make install` runs `cargo install wasm-bindgen-cli --version 0.2.130 --locked`; must equal the crate (`scripts/check_wasm_bindgen.py`) |
| cargo-deny | 0.20.2 | MIT OR Apache-2.0 | `make security` | 2026-12-02 | unchanged |
| Windows SDK: `makeappx.exe`, `makepri.exe` | 10.0.26100.0 (x64), the one on the build machine; 10.0.22000 or newer | Microsoft Software License Terms (proprietary, not redistributed) | step 10: pack the Store MSIX and its `resources.pri` (`scripts/msix.py`); nothing of the SDK is shipped | 2026-12-23 | build time only, Windows only; the MSVC Build Tools this project needs install the SDK; without it `dist.py` makes no Store package |
| Windows App Certification Kit (same SDK) | with the SDK | Microsoft Software License Terms | run by the user on the final `.msix` (spec 10 section 10) | 2026-12-23 | never run so far |

## Build and CI services (never in the product, never a dependency of the code)
| Item | Version | License | Purpose | Added on | Notes |
|------|---------|---------|---------|----------|-------|
| `actions/checkout` | v7.0.1, commit `3d3c42e5aac5ba805825da76410c181273ba90b1` | MIT | `.github/workflows/ci.yml`: fetches the repository (`persist-credentials: false`) | 2026-12-21 | GitHub-owned; pinned by hash, never by tag (spec 08 I56, check 9 (e)) |
| `actions/cache` | v6.1.0, commit `55cc8345863c7cc4c66a329aec7e433d2d1c52a9` | MIT | CI: cargo and npm caches (never a secret, never `target/real*`) | 2026-12-21 | same rules |
| `actions/setup-node` | v7.2.0, commit `8fccf151e3ba8038c300f83b40c8fd1e94f9c5ce` | MIT | CI: Node 24 for the UI jobs | 2026-12-21 | same rules |
| `actions/setup-python` | v7.1.0, commit `6d4fd22b20465ccc0f7354476588e8df7c9ca0e0` | MIT | CI: Python 3 for `scripts/` | 2026-12-21 | same rules |
| `actions/upload-artifact` | v7.0.2, commit `cf430e030ddbb5b0abf93d22962f4752f3646cd9` | MIT | CI: failure logs and the unsigned test bundle, kept 3 days | 2026-12-21 | same rules |
| NSIS (through the Tauri bundler) | 3.13 (read from the bundler's cache on this machine, 2026-12-22) | zlib/libpng for the NSIS source, plug-ins and documentation; the bzip2 module is bzip2-licensed and the LZMA module is CPL-1.0 (from the `COPYING` file of the cache, read only) | `make dist`: builds the per-user Windows installer; the Tauri helper plug-in `nsis_tauri_utils` 0.6.1 (MIT or Apache-2.0, from its cache folder) is downloaded with it | 2026-12-21 | **one build-time download** by the bundler on the first installer build (spec 08 A1), kept in the bundler's cache; nothing is downloaded when the installer runs (`webviewInstallMode: skip`). It never enters `Cargo.lock`. The installer's own stub and LZMA decompressor are NSIS code inside every `*-setup.exe`: their notice duty is the NSIS `COPYING` text, which `THIRD-PARTY-NOTICES.md` does not reproduce today (unverified whether the generator should add it; reported to the coordinator) |

None of these runs at the user's machine. A workflow change that adds an action needs a line here the same day.

## Considered, not added
- `memmap2` 0.9.12 (MIT OR Apache-2.0): only if the columnar snapshot of spec 01 §5.3 is ever needed; the SQLite reload of 1M rows takes about 0.22 s against a 2 s target, so it is not.
- `tauri-cli` (Cargo, 3.0.0-alpha on crates.io today): spec 02-ui.md section 12.1 takes the CLI from npm (`@tauri-apps/cli` 2.13.0, pinned by the lockfile) instead of a global 10-minute `cargo install`.
- Tauri 3.0.0-alpha and `typescript` 7.x: pre-release and not yet supported by `typescript-eslint`; stay on Tauri 2.13 and TypeScript 6.0.3.

## License alerts
No GPL, AGPL, SSPL, BUSL or unidentified license among the third-party dependencies (the workspace crates
are AGPL-3.0-only, the project license); the transitive ones
named above are permissive (`foldhash` Zlib, `encoding_rs` BSD-3-Clause part, SQLite public domain, the
ICU4X crates and `unicode-normalization` under Unicode-3.0).
Two obligations to meet when distributing binaries:

- **Public Suffix List data inside `psl`: MPL-2.0 (verified 2026-12-02).** The crate code is MIT (its
  `LICENSE`; the 2.1.269 package ships no `LICENSE-APACHE` although it declares MIT/Apache-2.0). The list it compiles in (`data/rules.txt`,
  turned into `src/list.rs` by cargo-make) is the Public Suffix List of the Mozilla project, published
  at publicsuffix.org and https://github.com/publicsuffix/list. Its `LICENSE` is the Mozilla Public
  License 2.0, and `public_suffix_list.dat` opens with the MPL 2.0 notice. The `psl` crate strips that
  header: no MPL text or notice ships in the crate, and its metadata does not mention MPL-2.0, so
  `cargo deny list` shows only MIT and Apache-2.0 for it. MPL-2.0 is file-level copyleft: the binary
  may stay under MIT (section 3.2 allows the Executable Form under other terms) and the list is
  used unmodified. **Obligation (section 3.2, 3.4):** a distributed binary must tell recipients that it
  contains Public Suffix List data under MPL-2.0, where the Source Code Form is available
  (https://github.com/publicsuffix/list, and the `psl` crate on crates.io) and where the licence text
  is (https://mozilla.org/MPL/2.0/), and the notices must not be removed. To do at packaging time
  (step 8): a third-party notices file shipped with the binary and a `--version`/about line. The
  `.cargo/deny.toml` allow-list contains MPL-2.0 for this reason and for `option-ext` 0.2.0
  (via `directories`, MPL-2.0, used unmodified).
- **Unicode-3.0 (ICU4X crates, `unicode-normalization`), added 2026-12-02 with `idna` and
  `unicode-security`.** Permissive, no copyleft, usable under MIT. **Obligation:** a distributed binary
  must reproduce the Unicode copyright and permission notice (the license text of `icu_*` / `unicode-normalization`),
  to be done in the same third-party notices file as the MPL-2.0 notice (step 8).
- **New in the tree with Tauri (2026-12-03), all passing `make security` without a change of `.cargo/deny.toml`:**
  every new license appears only as one alternative of an `OR` expression that also offers an allowed one
  (`adler2`: `0BSD OR MIT OR Apache-2.0`; `dunce`: `CC0-1.0 OR MIT-0 OR Apache-2.0`; `r-efi`: `MIT OR Apache-2.0 OR
  LGPL-2.1-or-later`, already present before). Four more MPL-2.0 crates join `option-ext`, all pulled by Tauri's HTML
  and CSS parsing (`cssparser` 0.38.0, `cssparser-macros` 0.7.1, `dtoa-short` 0.3.5, `selectors` 0.41.0): MPL-2.0 is
  file-level copyleft, used unmodified, so the same notice duty as for the Public Suffix List data applies to the
  desktop binary (third-party notices file, step 8). No advisory, no yanked crate, no unknown registry; 18 duplicate
  crate warnings (`windows-sys` x4, `windows-targets`, `syn`, `thiserror`, `getrandom`, `base64`...), not regressions.
- **CDLA-Permissive-2.0 (`webpki-roots` 1.0.12, and `webpki-root-certs` if it ever appears), in the tree since step 3
  (2026-12-04).** The crate is Mozilla's CA root list compiled into the binary as data. CDLA-Permissive-2.0 is
  permissive, no copyleft, and puts no obligation on use or on results; **obligation (section 2.1):** whoever shares the
  Data, with or without modification, must make the text of the agreement available with it. A distributed
  binary embeds the data, so the third-party notices file shipped with it (step 8, the same file as the MPL-2.0
  and Unicode-3.0 notices) must carry the CDLA-Permissive-2.0 text (the `LICENSE` of the crate, also at
  https://cdla.dev/permissive-2-0/). The MPL-2.0 line above is the same kind of duty. `cargo deny` sees this
  license, so the policy allows it (`.cargo/deny.toml`).
- **ISC (in the tree since step 3, 2026-12-04):** `rustls`, `rustls-webpki`, `aws-lc-rs`, `aws-lc-sys`, `untrusted`
  and `hyper-rustls` are ISC or offer ISC. Permissive, no copyleft; the copyright and permission notice must
  be kept (same notices file). `aws-lc-sys` also carries Apache-2.0, MIT and BSD-3-Clause parts, all allowed.
- **Unmaintained advisories (step 3):** `make security` prints two warnings, RUSTSEC-2026-0543 for `chrono` and
  RUSTSEC-2026-0441 for `pin-utils` (both through `async-imap`). They are informational (`-W unmaintained`),
  not vulnerabilities; no `ignore` is configured. Reconsider at step 4 when the FETCH path is measured: the public
  API of `whosmailing-imap` hides `async-imap`, so a custom parser can replace it.
- **npm: named exception for `caniuse-lite` (decided 2026-12-04, not a blanket CC-BY-4.0).** `caniuse-lite`
  1.0.30001829 is the browserslist data table (browser-support statistics) under **CC-BY-4.0**; the license asks
  for attribution only. It is build-time only and never bundled into the application. Path:
  `eslint-plugin-react-hooks` -> `@babel/core` -> `@babel/helper-compilation-targets` -> `browserslist` ->
  `caniuse-lite`. `app/scripts/check_npm_licenses.py` allows CC-BY-4.0 for that one package and only while the
  lockfile flags it `dev: true`; every other CC-BY-4.0 package, or `caniuse-lite` as a production dependency, fails.
  **Attribution:** this project uses `caniuse-lite` (data from caniuse.com, by Alexis Deveria and contributors),
  licensed CC-BY-4.0 (https://creativecommons.org/licenses/by/4.0/), unmodified, for build tooling only.
  The OFL-1.1 fonts are production packages (`@fontsource*`), allowed by name. The other npm licenses seen are
  MIT, ISC, Apache-2.0, `Apache-2.0 OR MIT`, BSD-2-Clause, BSD-3-Clause, BlueOak-1.0.0 and MPL-2.0 (12 packages,
  development only: `lightningcss`, the Vite CSS tool, and its platform binaries, all MPL-2.0).
- `.cargo/deny.toml` configures `cargo deny check` (advisories, licenses, bans, sources); `make security` runs
  it. The license allow-list is MIT, Apache-2.0, Apache-2.0 WITH LLVM-exception, BSD-3-Clause, Zlib,
  MPL-2.0 and Unicode-3.0, the set present in the tree on 2026-12-02. A new license fails the check
  until it is reviewed and added here. Step 3 added `ISC` and `CDLA-Permissive-2.0` to that list (2026-12-04), so the allow-list now has those
two more. The workspace crates are covered by `[[licenses.exceptions]]`
(AGPL-3.0-only), one per crate, the five step-3 crates included. `make security` passed on 2026-12-05.
