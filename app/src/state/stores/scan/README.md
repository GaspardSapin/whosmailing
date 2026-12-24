# app/src/state/stores/scan

The one scan of the process (spec `docs/specs/04-scan.md` section 11): the one scan of the process (step 4): `scan_status` polled every 500 ms, the treemap reloaded through `backendStore.reload` at most every 2 s when `ScanStatus.revision` changes (a flag-only sync moves it, `messagesDone` does not), a last reload at a terminal phase, start (refusal dialog, toasts, failed panel), cancel, adopt; `createScanStore(deps)`, `scanStore`, `useScan`; `start(id, run)` takes the closed run kind (`auto`, `attachments`), and a pass (step 6) refreshes only the node detail through `backendStore.refreshDetail` on a `revision` change, never the treemap (`attachments.test.ts`).

| File | What |
|------|------|
| `store.ts` | the store |
| `index.ts` | re-exports `store.ts`: import `@/state/stores/scan` |
| `store.test.ts` | start, polling, reloads, terminal phases, cancel, adopt |
| `deps.test.ts` | the default wiring to the application's stores |
| `attachments.test.ts` | the attachments pass: detail refresh only |

Depends on `zustand`, `@/backend/scan` (the seam) and the `accounts`, `backend`, `toasts` and `view` stores.
Test: `npm test --prefix app -- src/state/stores/scan`.
