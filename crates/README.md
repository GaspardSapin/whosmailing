# crates

## Purpose
The Rust workspace members of WhosMailing, one folder per crate, all versioned together through the
root `Cargo.toml` (`[workspace]`). The crates that exist today are the four of step 1 and the two
UI crates of step 2 (`bridge`, `wasm`), then the five crates of step 3 (`net`, `auth`, `imap`, `engine`,
`fake-imap`); the others are planned by the roadmap and appear in this folder at the step that needs them. The desktop shell `whosmailing-app` is a workspace
member too, but lives in [`../app/src-tauri`](../app/src-tauri/README.md).

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `model/` | crate | `whosmailing-model`: columnar mailbox model, string interning, aggregation queries, demo generator, domain colors; pure and wasm-compatible — see its README |
| `headers/` | crate | `whosmailing-headers`: `From` / `To` / `Date` header parsing, canonical ASCII (IDNA) hosts, registrable domains, spoofing flags, shared invisible-character policy; pure and wasm-compatible — see its README |
| `store/` | crate | `whosmailing-store`: SQLite WAL persistence, schema migrations, model save and reload, scan state, trash move records; native only — see its README |
| `cli/` | crate | `whosmailing-cli`: the `whosmailing` binary (demo, query, detail, info, headers, bench, auth, imap, scan) — see its README |
| `bridge/` | crate | `whosmailing-bridge`: wire DTOs, `Session`, display enrichment and error codes shared by the browser and desktop backends of the UI; pure and wasm-compatible; the golden contract of the UI lives in its `tests/golden` — see its README |
| `wasm/` | crate | `whosmailing-wasm`: the `wasm-bindgen` exports (`init`, `call`, `version`) that run the bridge in the browser; `cdylib`, packaged by `make wasm-pkg` — see its README |
| `net/` | crate | `whosmailing-net` (step 3): `Secret` (never printed, zeroized), `Endpoints` (the only network destinations) and the single rustls `ClientConfig`; native only — see its README |
| `auth/` | crate | `whosmailing-auth` (step 3): OAuth installed-app flow with PKCE and a loopback redirect, token provider, refresh token in the OS keyring; native only — see its README |
| `imap/` | crate | `whosmailing-imap` (step 3): read-only IMAP session over implicit TLS with XOAUTH2, SPECIAL-USE roles, `EXAMINE`; the read-only rule is enforced by types, `clippy.toml`, a wire guard and the fake's command log; native only — see its README |
| `engine/` | crate | `whosmailing-engine` (steps 3 to 6): the account login state machine, folders, examine, logout, the read-only scan (`scan/`: workers, shuffled queue, writer thread, throttle, daily budget, resume) and the incremental sync (`sync/`, `live_model.rs`: run-kind decision, CHANGEDSINCE changes, windowed deletions, live-model reuse) and the opt-in attachments pass (`attachments/`: structure read of unscanned rows, bisection of oversized windows), shared by the CLI and the desktop shell; returns the bridge DTOs; native only — see its README |
| `fake-imap/` | crate | `whosmailing-fake-imap` (step 3, tests only): a fake Gmail (IMAP over TLS, fake OAuth endpoints, command log, fault injection), library and `fake-gmail` binary; no WhosMailing dependency; never in a release binary — see its README |

Step 3 (`docs/specs/03-auth-imap.md` (working notes, not published)) is built: the five new crates are complete
for sign-in, folder listing and `EXAMINE`. Step 4 (`docs/specs/04-scan.md`) is built and
added no crate: `imap` gained `fetch/` (the streaming FETCH parser), `engine` gained `scan/`, `store` the `DbLock`
and the chunk state, `bridge` the scan DTOs and `LiveSession`. Step 5 (`docs/specs/05-sync.md`) is built and added no crate either: `imap` gained `uid_fetch_changes` and `uid_search_range` (two new read-only lines), `engine` gained `sync/` and `live_model.rs`, `store` the in-place updates and deletions, `bridge` the sync status fields, `fake-imap` the mutation overlay. Step 6 (`docs/specs/06-attachments.md`) is built and added no crate: `imap` gained `uid_fetch_structure` (one new read-only line) with `fetch/structure.rs` and `fetch/mime_words.rs`, `engine` gained `attachments/`, `model` the attachment classification and `reset_attachments`, `store` `attach_state.rs`, `bridge` the run request and attachments status, `fake-imap` the `BODYSTRUCTURE` structures with ground truth. All of it is tested offline against the fake Gmail only;
Step 7 (`docs/specs/07-trash.md`) is built and added no crate: `imap` gained `trash/` (the write path: `TrashMoveSession`, `Policy::TrashMove`, the closed `UID MOVE` grammar) and `uid_fetch_ids`, `engine` gained `trash/`, `store` the plan, digest and journal (`trash.rs`, `trash_move_digest.rs`), `bridge` the Trash move DTOs, `fake-imap` a trash move mode with Trash, faults and a conservation oracle. Tested against the fake Gmail only; never run on a real account. The Tauri shell and the React UI live in
`app/`, outside this folder.

Dependency direction: `cli` -> `store` -> `model`, `cli` -> `headers`, `cli` -> `model`; `wasm` and
`whosmailing-app` (in `app/src-tauri`) -> `bridge` -> `model`, `headers`; `model` and `headers` depend on no
other crate of the workspace. Step 3: `engine` -> `auth`, `imap`, `store`, `bridge` (and, since step 4, `model`, `headers`); `auth` and `imap` -> `net`
(`imap` also -> `headers`); `net` depends on no workspace crate; `fake-imap` depends on none and is only a
dev-dependency (`auth`, `imap`, `engine`), so the release `cli` and `whosmailing-app` never contain it
(`make check-net`).

## Entry points
- `cli/src/main.rs` — the binary.
- `model/src/lib.rs` and `store/src/lib.rs` — the public APIs the later crates will build on.
- `bridge/src/lib.rs` (`dispatch`, `Session`, the account DTOs of `account.rs`) and `wasm/src/lib.rs` (`init`, `call`, `version`) — the UI contract and the browser exports.
- `engine/src/lib.rs` (`Engine`), `auth/src/lib.rs`, `imap/src/lib.rs`, `net/src/lib.rs` — sign-in and read-only IMAP (step 3); `fake-imap/src/bin/fake_gmail.rs` — the fake Gmail.

## Dependencies
- Internal: see the direction above.
- External: listed per crate in [`../DEPENDANCE.md`](../DEPENDANCE.md) and [`../IMPORT.md`](../IMPORT.md).

## Tests / usage
```sh
make test                              # cargo test --workspace --exclude whosmailing-app, then the CLI suites that need the fake Gmail
make check-net                         # step 3: no test-only network code in the release graph, `expose` allow-list, no secret pattern
make wasm                              # model, headers, bridge and wasm must keep building for wasm32
make types-check                       # app/src/backend/generated/bindings.ts equals what the bridge DTOs export
```
