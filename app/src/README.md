# app/src

## Purpose
The React application (spec `docs/specs/02-ui.md` (working notes, not published)): a read-only WhosMailing UI over one
`Backend` interface (the browser demo in wasm, the Tauri desktop shell, or the TypeScript mock for development).
No fetch, no network, no HTML injection: untrusted text goes through `<Text>`.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `main.tsx` | entry | fonts and styles, language (stored choice, else the system's), persisted preferences, backend boot, data loop, React root |
| `App.tsx` | component | `ErrorBoundary > BootGate > Shell`, keyed by the language so a choice remounts the view tree, plus tooltip, the account dialogs, toasts and the dev overlay |
| `backend/` | folder | the one seam to the data: contract, generated wire types, wasm (`demo.ts`, worker) and Tauri (`tauri.ts`) transports, `mock.ts`, `accounts/` (the desktop-only accounts seam of step 3) and `scan/` (the desktop-only scan seam of step 4) |
| `state/` | folder | `stores/` (zustand vanilla stores, prefs) and `flow/` (`buildQuery`, latest-wins scheduler, the data loop) |
| `components/` | folder | `Text`, `Shell/`, `Sidebar/`, `Header/`, `Detail/`, `Accounts/` (add-account dialog, folders, disconnect), `Menu/` (the list of a menu button), `LanguageMenu/` (the language button), `Scan/` (scan panel, buttons, notes, refusal dialog), `Feedback/` (tooltip, toasts, boot, error boundary), `icons/` |
| `treemap/` | folder | squarify layout, Canvas drawing, hit-testing, label fitting, keyboard navigation |
| `list/` | folder | the virtualized, sortable list view |
| `format/` | folder | sizes, numbers, percents, durations, dates, node text (in the current language) |
| `locale/` | folder | `fr.ts` and `en.ts`: every visible string, keyed in English; the language registry; `t()` and `tp()` |
| `styles/` | folder | CSS tokens (spec section 7) and the global reset |
| `debug/` | folder | dev-only `window.__whosmailing` hook and the `Ctrl+Shift+D` overlay |
| `color/` | folder | tile ink contrast test |
| `test/` | folder | vitest setup, fixtures, the scripted session, the QA suites (`qa/`) |

## Entry points
- `main.tsx`, loaded by `../index.html`.

## Dependencies
React 19, zustand, `@tanstack/react-virtual`, `d3-hierarchy`, `@tauri-apps/api` (Tauri build only), bundled fonts; see [`../../DEPENDANCE.md`](../../DEPENDANCE.md).

## Tests / usage
```sh
make ui-check                 # typecheck, eslint, prettier, license check
make test-ui                  # builds the wasm engine, then the unit (jsdom) and headless (real wasm engine) projects
npm test --prefix app         # the same projects without rebuilding the wasm engine
npm run dev:mock --prefix app # mock backend, http://127.0.0.1:5173 (?mock=slow|timeout|corrupt|oom|levelerror|empty; ?accounts=..., ?scan=...: see backend/accounts and backend/scan)
```
