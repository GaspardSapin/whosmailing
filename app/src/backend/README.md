# app/src/backend

## Purpose
The one TypeScript seam between the UI and the data (spec `docs/specs/02-ui.md` (working notes, not published)
section 4): the `Backend` interface, its error type and the transports behind it: `demo.ts` (wasm in a Web Worker),
`tauri.ts` (desktop `invoke`) and `mock.ts` (TypeScript, development only). The wire types are generated from the
Rust bridge.

## Contents
| Entry | Purpose |
|-------|---------|
| `backend.ts` | `Backend`, `BackendFailure`, `ERROR_CODES`, `ErrorCode`, `toBackendError` |
| `types.ts` | hand-written barrel of the wire types; **the only place the UI imports them from** |
| `generated/` | `bindings.ts`: `ts-rs` output of all the bridge DTOs in one file (`make types`), never edited |
| `index.ts` | `createBackend()`: by build constant `__BACKEND__`, dynamic import of `demo`, `tauri` or `mock` (each exports one async factory: `createDemoBackend`, `createTauriBackend`, `createMockBackend`) |
| `demo.ts` | browser backend: compiles the wasm, owns the Web Worker, correlates replies by id, URL options (`?count=`, `?seed=`, dev-only `?source=contract`), `loadMs`, HMR dispose |
| `engine.ts` | `createEngine(wasm)` (envelopes to results, JS exception to `backendUnavailable`), `createEngineBackend(engine)` (a `Backend` over an in-thread engine, for Node tests) |
| `worker/` | the Web Worker, its protocol, the Node loader of the engine (see its README) |
| `contract.headless.test.ts`, `demo.headless.test.ts` | headless vitest project: the golden contract and a 100k demo on the real wasm |
| `tauri.ts`, `tauri.test.ts` | desktop backend over Tauri `invoke` (`createTauriBackend(invokeFn?)`; `@tauri-apps/api` is imported dynamically, so only the `tauri` build contains it); the test uses a fake `invoke` |
| `accounts/` | the accounts seam of step 3 (`AccountsBackend`, `accounts.tauri.ts`, `accounts.mock.ts`), desktop only; see its README. `Backend` is not changed |
| `scan/` | the scan seam of step 4 (`ScanBackend`, `scan.tauri.ts`, `scan.mock.ts` with the `?scan=` switches), desktop only; see its README. `Backend` is not changed |
| `trash/` | the Trash move seam of step 7 (`TrashBackend`: plan, batches, apply; `trash.tauri.ts`, `trash.mock.ts` with the `?trash=` switches, `mockSlot.ts` shared with the mock scan), desktop only; see its README |
| `mock.ts`, `mock.test.ts` | deterministic TypeScript backend for `vite --mode mock` (`createMockBackend(options?)`, 24,000 synthetic messages, suspicious, impersonation, IDN and `[ipv6]` cases). Dev switches in the URL: `?mock=slow` (250 ms per call), `timeout`, `corrupt`, `oom` (init fails with that error), `levelerror` (the first level query fails with `internal`), `empty` (no data) |

## Entry points
- `import { createBackend } from "@/backend"`; types from `@/backend/types`, the interface from `@/backend/backend`.
- In Node tests: `loadNodeEngine()` (`worker/nodeEngine.ts`) then `createEngineBackend(engine)`.

## Dependencies
- `app/wasm-pkg` (built by `make wasm-pkg`) for `demo.ts`, the worker and the headless tests.
- `crates/bridge` for the wire types and the golden files.

## Tests / usage
```sh
make wasm-pkg                       # once, and after any change of crates/{model,headers,bridge,wasm}
npm run test:headless --prefix app  # contract + demo tests on the real engine
make types-check                    # generated/ equals what the DTOs export
```
