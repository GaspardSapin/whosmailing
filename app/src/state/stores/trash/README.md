# app/src/state/stores/trash

## Purpose
The Trash move flow store (spec `docs/specs/07-trash.md` section 11.2): plan, dry-run verification, confirmation,
the stage while the desktop's native confirmation window is open, move, result (done, partial, stopped, declined) and
the batch list. The run lives in the scan slot: the scan store polls `scan_status`, this store watches its snapshots.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `index.ts` | module | re-exports `store.ts`, so `@/state/stores/trash` still resolves |
| `store.ts` | store | `createTrashStore(deps)`, `trashStore`, `useTrash`; steps `closed`, `planning`, `verifying`, `confirm`, `moving`, `declined`, `result`, `error`; `backToConfirm`, `typedCountMatches`, `stagedDraft` |
| `store.test.ts` | test | plan, verification, confirmation, move, result, the native window (awaiting, declined), failures, close, batch list |
| `scan.test.ts` | test | the scan store following a Trash move run (`follow`, revision reloads, a dry run never reloads) |

## Entry points
`trashStore`, `useTrash`, `createTrashStore`.

## Dependencies
`zustand`, `@/backend/trash` (the seam), `../scan` (the folder), `../accounts`, `@/test/trashFixtures` (tests).

## Tests / usage
```sh
npm test --prefix app -- src/state/stores/trash
```
