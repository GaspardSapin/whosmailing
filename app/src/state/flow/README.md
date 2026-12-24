# app/src/state/flow

## Purpose
How a state change becomes a backend query and a screen update (spec 02-ui sections 8.2 and 8.3).

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `loop/` | folder | the data loop, `startDataLoop` (see its README); import `state/flow/loop` |
| `query.ts` | module | `buildQuery`, `TREEMAP_LIMIT` (200), `LIST_LIMIT` (500) |
| `selection.ts` | module | the selection policy applied when a level arrives |
| `syncTarget.ts` | module | `resolveSyncTarget` / `useSyncTarget`: the account the sidebar's sync button acts on, or the reason it cannot |
| `scheduler.ts` | module | `createLatestWins`: one in flight, one pending, stale results dropped |
| `*.test.ts` | tests | one per module, plus the scripted session of spec 13.3 (`session.test.ts` on the mock, `session.headless.test.ts` on the real wasm engine) |

## Entry points
`startDataLoop`.

## Dependencies
`../stores/*`, `@/backend/*`, `@/test/session` (tests).

## Tests / usage
```sh
npm test --prefix app -- src/state/flow
npm run test:headless --prefix app -- src/state/flow     # needs make wasm-pkg
```
