# app/src/state/stores

## Purpose
The zustand vanilla stores (spec 02-ui section 8.1), each with a React hook and a factory for tests.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `view.ts` | store | filters, axes, path, view, sort, search (150 ms debounce), selection, panels; `createViewStore`, `viewStore`, `useView`, `persistPrefs` |
| `prefs.ts` | module | `localStorage` preferences (`whosmailing.ui.v1`), whitelist validation, failure-safe; `language` is written only when the user chooses one (`saveLanguage`), and `savePrefs` keeps it |
| `language.ts`, `language.test.ts` | store | the current interface language and the user's choice (`start`, `choose`, the focus to give back after the remount); `languageStore`, `useLanguage` |
| `level.ts` | store | current level, its detail, statuses, errors, timings (written by the data loop only) |
| `backend.ts` | store | boot status, `BackendInfo`, memoized `init`, `retry`, `fail`, and `reload` (latest-wins in-place reload that bumps `revision`, used by the scan); which codes show the boot error screen |
| `hover.ts` | store | hovered node, or one full untrusted string, and the pointer position for the tooltip |
| `accounts.ts` | store | connected accounts, the one login (polled every 500 ms), which dialog is open, folders view, disconnect confirmation (step 3); `createAccountsStore`, `accountsStore`, `useAccounts` |
| `accounts.test.ts` | test | polling cadence, terminal phases, cancel and close races, failure paths |
| `scan/` | folder | the scan store and its tests, see its README: the one scan of the process (step 4): `scan_status` polled every 500 ms, the treemap reloaded through `backendStore.reload` at most every 2 s when `ScanStatus.revision` changes (a flag-only sync moves it, `messagesDone` does not), a last reload at a terminal phase, start (refusal dialog, toasts, failed panel), cancel, adopt; `createScanStore(deps)`, `scanStore`, `useScan`; `start(id, run)` takes the closed run kind (`auto`, `attachments`), and a pass (step 6) refreshes only the node detail through `backendStore.refreshDetail` on a `revision` change, never the treemap (`attachments.test.ts`) |
| `trash/` | folder | the Trash move flow store and its tests (`store.ts`, `index.ts`, `store.test.ts`, `scan.test.ts`), see its README: the Trash move flow (plan, dry-run verification, confirmation, native window, move, result, declined) and the batch list; the run is polled by the scan store (`scanStore.follow`), this store watches its snapshots; `typedCountMatches`, `stagedDraft` |
| `toasts.ts` | store | error toasts (code and details; the UI shows the locale text) |
| `view.test.ts` | test | actions, search debounce, selection policy, prefs |

## Entry points
`viewStore`, `levelStore`, `backendStore`, `hoverStore`, `toastStore` and their hooks.

## Dependencies
`zustand`, `@/backend/*` (types), `../flow/selection` (in tests).

## Tests / usage
```sh
npm test --prefix app -- src/state/stores
```
