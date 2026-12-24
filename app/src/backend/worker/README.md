# app/src/backend/worker

## Purpose
The Web Worker that owns the wasm engine, and the Node loader used by tests and tools (spec
`docs/specs/02-ui.md` (working notes, not published) section 4.2).

## Contents
| File | Purpose |
|---|---|
| `worker.ts` | receives a compiled `WebAssembly.Module` (never a URL), instantiates the engine, then redefines `fetch`, `XMLHttpRequest`, `WebSocket`, `EventSource`, `importScripts` and `navigator.sendBeacon` as `undefined`: no network in the worker (ESLint also bans those names here) |
| `protocol.ts` | `ToWorker` / `FromWorker`: JSON text in and out, correlated by `id` |
| `nodeEngine.ts` | `loadNodeEngine()`: instantiates `app/wasm-pkg` in Node (`initSync`); `wasmPackageExists()`. Never part of a browser bundle |
| `wasm-pkg.d.ts` | ambient types of the generated glue so `tsc` passes before `make wasm-pkg` has run |

## Entry points
- `worker.ts`, started by `../demo.ts`; `nodeEngine.ts`, imported by tests.

## Dependencies
`../engine.ts`, `../backend.ts`, `app/wasm-pkg`.

## Tests / usage
Covered through the engine by `../contract.headless.test.ts` and `../demo.headless.test.ts`; the worker itself is
exercised in a browser (`make dev`).
