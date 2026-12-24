# app/src/state

## Purpose
All UI state and the data flow (spec 02-ui section 8). zustand vanilla stores (`createStore`) with React hooks; the
modules here do not depend on React components. Imports use the explicit paths `@/state/stores/*` and
`@/state/flow/*`.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `stores/` | folder | the zustand stores (view, level, backend, hover, toasts, accounts, scan, language) and the persisted preferences |
| `flow/` | folder | how a state change becomes a query: `buildQuery`, the selection policy, the latest-wins scheduler, the data loop, and the scripted session tests |

## Entry points
`flow/loop.ts` (`startDataLoop`, called by `main.tsx`), `stores/view.ts` (`viewStore`), `stores/level.ts`
(`levelStore`), `stores/backend.ts` (`backendStore`).

## Dependencies
`zustand`, `@/backend/*` (types and `BackendFailure`), `@/test/*` in tests only.

## Tests / usage
```sh
npm test --prefix app -- src/state                    # unit project
npm run test:headless --prefix app -- src/state       # real wasm engine (needs make wasm-pkg)
```
