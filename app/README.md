# app

## Purpose
The WhosMailing UI of step 2 (spec `docs/specs/02-ui.md` (working notes, not published)) and the accounts UI of step 3 (spec
`docs/specs/03-auth-imap.md` section 10): one Vite + TypeScript + React code base that
runs in two shells, the browser on demo data (Rust compiled to wasm, in a Web Worker) and the desktop app (Tauri 2).
The UI has no write path to any database and never changes a mailbox. The browser mode never touches the network. The
desktop app can add a Gmail account (OAuth in the system browser, then a read-only IMAP check of the mailbox list),
but only from Rust: the webview calls six `account_*` commands and never sees a token, an authorization URL or a path. Step 4 (spec `docs/specs/04-scan.md` section 11) adds the scan, desktop only: three `scan_*` commands (twelve in all), a progress panel, "Analyser" / "Arrêter" / "Reprendre l'analyse" on the account card and a treemap that fills while it runs; it was only run against the fake Gmail. Step 5 (spec `docs/specs/05-sync.md` section 11) adds no command and no permission: the same `scan_*` commands start a sync when a complete scan exists, the account card shows "Synchroniser", the status panel shows the sync stage and the treemap reloads when `revision` changes; also only run against the fake Gmail. Step 6 (spec `docs/specs/06-attachments.md` section 12) adds no command and no permission either: the `scan_*` commands take a closed `run` (`scan`, `sync`, `attachments`), the account card gets a second button, "Analyser les pièces jointes", with its state line, the scan panel shows a pass (exact percent, estimated sizes), and the detail panel shows the attachments bar; also only run against the fake Gmail. Step 7 (spec `docs/specs/07-trash.md` section 11) adds three `trash_*` commands (fifteen permissions in all): the "Envoyer à la corbeille" button of the detail panel and its modal, the panel of batches, and, in the Tauri shell, a native confirmation window before every real move (`src-tauri/src/confirm.rs`, French text in `src-tauri/locale/fr.json`); desktop and account source only, run against the fake Gmail only and never on a real account; on Linux the native window fails closed.

Step 2 is done: the UI runs on demo data (1,000,000 generated messages by default in both shells) with a
treemap and a list view, filters, drill-down, search, a detail panel and a French locale. Since spec `docs/specs/12-languages.md` the page
has two interface languages, French and English: a language button with a menu (header and boot screens), the system's
language on first start (English when it is neither), the choice kept in the preferences, and the native window in the
same language (`language` in the trash apply request; French and English texts in `src-tauri/locale/`). The French
names quoted above are those of the French mode. The three ways to run it:

| Mode | Command | Data |
|------|---------|------|
| Browser | `make dev` (Vite on `http://127.0.0.1:5173`) | the Rust engine compiled to wasm, in a Web Worker; `?count=` and `?seed=` size the demo |
| Desktop | `make run` (Tauri dev), `make app-build` (release executable, no installer) | the Rust core in the shell; the database comes from the shell (`--db`, `WHOSMAILING_DB`), else the demo |
| Mock | `npm run dev:mock --prefix app` (same as `npx vite --mode mock` inside `app/`) | a deterministic TypeScript backend of 24,000 synthetic messages, no wasm; `?mock=slow\|timeout\|corrupt\|oom\|levelerror\|empty` |

Accounts (step 3) and the scan (step 4) work in the desktop shell only; in browser mode the "add an account" button is disabled. The mock
build plays every login phase on a clock and takes `?accounts=slow|denied|timeout|failed|keyring|revokedcard|nofolderall|desktoponly`
(`app/src/backend/accounts/README.md`).

The end-to-end paint time in a webview is not measured yet (see the Benchmarks section of the root README).

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `package.json`, `package-lock.json`, `.npmrc` | npm | exact pinned versions (spec section 12.1), `save-exact` and `engine-strict`, Node `>=24.19 <25`, npm 12 |
| `tsconfig.json`, `env.d.ts` | TypeScript | `strict`, `noUncheckedIndexedAccess`, `noImplicitOverride`; `__BACKEND__` build constant |
| `vite.config.ts` | Vite | modes `web` (default, wasm), `tauri`, `mock` (each sets the build constant `__BACKEND__`); port 5173 on 127.0.0.1, `strictPort`; CSP `<meta>` injected into web and mock builds, not into the Tauri one (the shell sets it) |
| `vitest.config.ts` | Vitest | project `unit` (jsdom, `src/**/*.test.ts(x)`) and project `headless` (Node, `*.headless.test.ts`, real wasm engine) |
| `eslint.config.js`, `.prettierrc`, `.prettierignore` | lint, format | bans HTML injection, `eval`, `<a>` and `window.open`; bans network APIs in the worker and `engine.ts` |
| `index.html` | entry | the Vite page (`lang="en"` until `main.tsx` sets the chosen language before the first render), no inline script or style (CSP) |
| `scripts/` | tooling | `check_npm_licenses.py` (`make ui-check`), `ensure-wasm.mjs` (the `predev` hook), `bench-wasm.mjs` (`make bench-wasm`) |
| `src/` | source | the application: backend seam, stores and data loop, components, treemap, list view, locale; see its README |
| `src-tauri/` | Rust crate | `whosmailing-app`, the Tauri 2 desktop shell: three read-only data commands, six `account_*` commands (step 3) and three `scan_*` commands (step 4), locked-down window |
| `wasm-pkg/` | build output | `make wasm-pkg`; git-ignored, absent on a fresh checkout |
| `node_modules/`, `dist/` | build output | git-ignored (`dist/` appears with `vite build`; `npm run build` and `build:tauri` are not part of `make ci`) |

## Entry points
- `index.html` -> `src/main.tsx` (browser and Tauri webview).
- `src-tauri/src/main.rs` (desktop shell).

## Dependencies
- npm packages: [`../DEPENDANCE.md`](../DEPENDANCE.md) and [`../IMPORT.md`](../IMPORT.md); licenses are checked by `scripts/check_npm_licenses.py`.
- Rust: `../crates/wasm` (browser engine), `../crates/bridge` (wire contract), `src-tauri` (desktop).
- Tools: Node 24 and npm 12, `wasm-bindgen-cli` at the version pinned in the root `Makefile` (`make install`).

## Tests / usage
Run `make` from the repository root (`make help` lists everything):
```sh
make install        # rustup pieces, wasm-bindgen-cli, npm ci
make ui-check       # typecheck, eslint, prettier, npm license check
make dev            # browser mode: builds the wasm engine, then Vite on http://127.0.0.1:5173
make run            # desktop mode (Tauri dev)
make types-check    # bindings.ts equals what the bridge DTOs export
make test-ui        # wasm engine + every vitest project (unit and headless)
make ci-all         # everything above plus the Tauri shell gates
```
`.npmrc` sets `save-exact=true`, `engine-strict=true` and `ignore-scripts=true` (supply-chain hardening: no
package runs an install script). Nothing needs one: `@tauri-apps/cli` and the `lightningcss` / `rolldown`
platform binaries ship prebuilt through optional dependencies, and `fsevents` (optional, macOS) ships a prebuilt
binary too. A future dependency that really needs a build step must be raised with the orchestrator, not worked
around with `--ignore-scripts=false`.

Without `make`: `npm ci`, then `npm run typecheck | lint | format:check | test` inside this folder.
