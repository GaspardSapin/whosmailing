# app/src/state/flow/loop

The data loop: view changes to level and detail queries. Import `state/flow/loop` (`index.ts`).

| File | Kind | What |
|------|------|------|
| `loop.ts` | module | `startDataLoop`: view changes to level and detail queries, selection policy, the error behaviors of spec 5.1 (`staleGeneration` retried once, `unknownKey` resets the path, boot-class errors show the retry screen; a new `backendStore.revision`, i.e. an in-place reload by the scan, queries the same level again; a new `backendStore.detailRevision` (`refreshDetail`, the attachments pass) asks the detail of the selected node again in place, no level query and no loading state) |
| `loop.detail.test.ts` | test | `refreshDetail`: detail asked again, no level query, no loading state, nothing without a selected node |
| `loop.reload.test.ts` | test | the loop and `backendStore.reload`: same query asked again, no loading screen, latest wins, failures keep the data |
| `index.ts` | module | re-exports `loop.ts` |

Depends on `../query`, `../selection`, `../scheduler` and the `backend`, `level`, `view` and `toasts` stores.
Test: `npm test --prefix app -- src/state/flow/loop`.
