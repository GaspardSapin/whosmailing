# app / src / test / qa / trash

QA step 7 of the UI (vitest, project `unit`; `npm test --prefix app -- src/test/qa/trash`), written from
`docs/specs/07-trash.md` sections 2, 11.2 and 11.3: `static.test.ts` (the French strings of 11.3 row by row, the
2026-12-20 keys included, a source scan of the Trash move UI: no network API, anchor, raw HTML or `includeStarred`, the
fifteen permissions), `state.test.ts` (the store: no move without the user's confirmation whatever the order of events,
verified numbers, typed count, hostile snapshots from the scan slot). Details in [`../README.md`](../README.md).

`observation.test.tsx` (QA of the observation fix): resume of an aborted batch whose items are `Failed` (one dry run with a null code, the dialog lands on confirm with count 0 and can be left), the French result texts for `failed` of several counts, small and large, singular and plural, moved and failed together, moved 0 and failed 0, stopped with failed; QA-OBS-1 (the stuck dialog, fixed in 3beb081) runs as a normal test; after the fix: the update of a resumed batch (failed items plus one queued item now gone add up, the update is not typed, a double click and two calls send once, the platform gate and an unknown native flag disable it, forged batch and report numbers never throw); QA-OBS-3 (forged numbers never show more earlier messages than the batch holds, fixed with `sentEarlierOf` and `untreated` accepting only non-negative safe integers) runs as a normal test. Exact sentences of `trash.confirm.earlier*` are not pinned.
