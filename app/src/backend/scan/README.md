# app/src/backend/scan

## Purpose
The scan seam of step 4 (spec `docs/specs/04-scan.md` (working notes, not published) sections 10 and 11): what the
UI can ask about the scan of a Gmail account. Like `accounts/`, it is separate from `Backend` (spec 02 section 4),
which is not changed: the browser can never scan. Desktop only; `createScanBackend()` is `null` in browser mode. The
webview only ever sends an account id and only receives numbers and enums: no token, no path, no mailbox name, no
server string.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `index.ts` | module | `ScanBackend` (`start`, `status`, `cancel`) and `createScanBackend()`: by `__BACKEND__`, `tauri` gives the Tauri commands, `mock` the fake, `wasm` gives `null` |
| `scan.tauri.ts`, `scan.tauri.test.ts` | transport | the three commands (`scan_start { request: { accountId } }`, `scan_status`, `scan_cancel`); rejections become `BackendFailure`; `@tauri-apps/api` is imported dynamically; the test also goes through `mockIPC` |
| `scan.mock.ts`, `scan.mock.test.ts` | mock | deterministic fake for `npm run dev:mock` and component tests: a timeline on a clock (about 14 s), remembered per account so the mock accounts backend shows the scan line, resume and rescan |

### Mock switches (`?scan=`, mock build only)
Each switch applies to the **first** scan of an account, so that "Reprendre" or "Réessayer" then leads to a normal run.
Without a switch the scan runs about 14 s (`scanning`, `finishing`, `done`).

| `?scan=` | What it shows |
|----------|---------------|
| `slow` | the same scan ten times slower (about 2 min 20 s) |
| `throttled` | at 40 %, a banner counts down 8 s ("Gmail ralentit les requêtes"), then the scan ends `done` |
| `throttledstop` | the same, then the scan stops with reason `throttled` |
| `budget` | stops at 45 % with reason `dailyBudget`; "Reprendre l'analyse" resumes and completes |
| `cancel` | stops at 50 % with reason `cancelled` (as if stopped from the CLI) |
| `gaps` | ends `done` with 2 failed chunks ("... 2 lots n'ont pas pu être lus"), the summary stays incomplete |
| `restarted` | ends `done` with the "Gmail a renouvelé l'identifiant" note and 3 skipped messages |
| `fail` | fails at 30 % with `imapProtocol` and "Réessayer" |
| `refused` | `scan_start` rejects with `scanRefused` every time; `&reason=allMailHidden` (default), `sentHidden`, `demoDatabase`, `mailboxTooLarge` |
| `busy` | `scan_start` rejects with `scanBusy` every time (a toast) |

Sync switches (spec `05-sync.md` section 11): the first start of an account is
always a normal scan (`kind` `scan`); a start on an account whose scan is complete is a sync (`kind` `sync`, about 6 s,
stages `newMessages`, `changes`, `deletions`, counters that grow, `revision` that moves). The switch applies to the
**first sync** of an account; the next syncs play the plain `sync` scenario. Without a switch a sync is the plain one.

| `?scan=` | What the first sync shows |
|----------|---------------------------|
| `sync` | 128 new and 342 changed messages (the default sync) |
| `syncchanges` | only 1,508 changed messages: `messagesDone` stays, `revision` moves (the treemap must still refresh) |
| `syncdeletions` | 12 new, 40 changed, 57 removed, 3 recovered messages |
| `syncuptodate` | nothing changed: ends in 1.5 s with "Déjà à jour" |
| `syncincomplete` | ends `done` with 2 unreadable changes (`sync.complete` false): "Relancez la synchronisation" |
| `syncreset` | 5,120 changed messages and the note that Gmail reset its change log (`sync.modseqReset`) |
| `syncrefused` | `scan_start` of a sync rejects with `scanRefused` every time; `&reason=fullScanNeeded` (default) or `noCompleteScan` |

The mock data backend (`../mock.ts`) does not grow during a scan: only the panel moves.

## Entry points
`import { createScanBackend, type ScanBackend } from "@/backend/scan"`; the store `@/state/stores/scan` holds the
backend and is the only caller.

## Dependencies
`@/backend/backend` (`BackendFailure`, `toBackendError`), wire types from `@/backend/types`, `@tauri-apps/api` (Tauri build only).

## Tests / usage
```sh
npm test --prefix app -- src/backend/scan
npm run dev:mock --prefix app   # sign in (3 s), then ?scan=budget, ?scan=refused&reason=sentHidden ... on the URL
```

Attachments switches (spec `06-attachments.md` sections 12.2 and 17): the
pass needs a complete scan, so run a scan first, then press "Analyser les pièces jointes" (`start(id, "attachments")`;
without a complete scan it rejects with `scanRefused`, reason `noCompleteScan`). The switch plays at the **first pass**
of an account; later passes are the plain `attachments` one. `kind` is `attachments`, `attachments` is filled and
`summary.attachmentsDoneAt` moves only on a pass with no gap.

| `?scan=` | What the first pass shows |
|---|---|
| `attachments` | about 8 s, counters grow (22 % of the rows have attachments), ends `done` and `complete` (the default pass) |
| `attachmentsuptodate` | nothing left: ends in 1.2 s, `upToDate`, "Déjà à jour" |
| `attachmentsgaps` | ends `done` with 2 windows given up (`complete` false, `attachmentsDoneAt` unchanged) |
| `attachmentsunreadable` | ends `done` and `complete` with 37 unreadable messages (2 oversized, 3 windows split) |
