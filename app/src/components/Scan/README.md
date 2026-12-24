# app/src/components/Scan

## Purpose
The scan UI of step 4 (spec `docs/specs/04-scan.md` (working notes, not published) section 11): the progress
panel, the buttons of an account, the permanent notes and the refusal dialog. State lives in
`@/state/stores/scan`. The address is untrusted text (`<Text dir="ltr">`); there is no `<a>`, no `window.open`, and
no path, mailbox name or server string is ever shown. Every error is shown from its code (`error.<code>`), never from
the English message.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `ScanProgress.tsx` | component | the panel at the top of the sidebar: title (wraps, full text also as its tooltip), phase, bar, percent ("estimation" while running), counts, rate, time left, connections, bytes of today, throttling banner, restart and skipped notes; end states `done` (with the failed chunks), `stopped` (text by reason, "Reprendre l'analyse"), `failed` (error text, "Réessayer"); one "Arrêter" button while it runs; for a run of kind `sync` (step 5) the title, the stage line, the counters (new, updated, removed, recovered) and the sync end texts (up to date, done, gaps, stop reasons, reset of Gmail's change log); for a run of kind `attachments` (step 6) its own title, "{done} messages sur {total}", an exact percent, the counters (with attachments, unreadable) and its end texts (up to date, done, gaps, three stop reasons, failed) |
| `ScanButton.tsx` | component | the buttons of a connected account: Analyser, Reprendre l'analyse, or Voir les résultats and Synchroniser (step 5, replaces Analyser à nouveau); a third button on a complete scan, "Analyser les pièces jointes" or "Mettre à jour les pièces jointes" (step 6, `start(id, "attachments")`); disabled while a scan runs and in browser mode |
| `attachmentsState.ts`, `ScanAttachments.test.tsx` | module, test | `never` / `current` / `stale` of the attachments pass from the scan summary (stale when older than the later of the last scan and sync), and the tests of the button, the card lines and the attachments panel |
| `ScanNotes.tsx` | component | the two permanent lines: read only, and Spam and Trash are not scanned |
| `ScanRefusedDialog.tsx` | component | the `scanRefused` dialog with the text of `details.reason`, mounted once by `App` |
| `Scan.module.css` | styles | |
| `Scan.test.tsx` | tests | every phase and stop reason, the buttons, the notes, the dialog, and the whole flow on the mock backend with fake timers |

## Entry points
`ScanProgress` and `ScanNotes` (from `Sidebar/Sidebar.tsx`), `ScanButton` (from `Accounts/ConnectedAccountCard.tsx`),
`ScanRefusedDialog` (from `App.tsx`).

## Dependencies
`@/state/stores/scan`, `@/state/stores/accounts`, `@/locale`, `@/format`, `@/components/Text`, `@/components/Accounts/ModalDialog`, wire types from `@/backend/types`.

## Tests / usage
```sh
npm test --prefix app -- src/components/Scan
```
