# app/src/components/Trash

## Purpose
The Trash move UI of step 7 (spec `docs/specs/07-trash.md` (working notes, not published) section 11.2): the
modal that follows the flow (plan, read-only verification, confirmation, move, result, failures) and the panel of
batches opened by the header card. State is in `@/state/stores/trash`; the run itself is polled by the scan store.
Labels and addresses are untrusted text (`<Text>`, `dir="ltr"` for addresses and hosts); every failure is shown by its
`error.<code>` text, never the English message. Desktop only: in browser mode and on demo data the button is disabled.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `TrashMoveDialog.tsx` | component | the modal, mounted once by `App`: planning, verifying (progress, Annuler), confirm, moving (progress, Arrêter; at the stage `awaitingConfirmation` the native window is announced and Arrêter is disabled), declined ("rien n’a été déplacé", neither a result nor an error, Reprendre goes back to the confirmation), result card, failure |
| `ConfirmDialog.tsx` | component | the confirmation step: verified count and size, period, ten-message sample, left out, vanished, Trash sentence, staleness note, the typed count above 1,000 (digits, or groups of three with a space or the language's separator; a note says when the text is not the number) |
| `TrashMovePanel.tsx` | component | the batches (staged with "Reprendre", history) |
| `remaining.ts`, `remaining.test.ts` | module, tests | `untreated(total, summary)`: how many messages of the whole batch are not recorded as moved, gone, protected or failed (still to move, or sent and not yet observed), for the result card's "Il reste … à déplacer ou à vérifier" line and the relaunch button; `null` for unknown or incoherent numbers, so the page says nothing rather than guess |
| `reasonText.ts` | module | the French text of why the Trash move is unavailable |
| `Trash.module.css` | styles | |
| `*.test.tsx` | tests | each component, and `TrashMoveFlow.test.tsx` the whole flow on the mock backends |

## Entry points
`TrashMoveDialog` and `TrashMovePanel` (from `App.tsx`); `disabledReasonText` (detail button, header card).

## Dependencies
`@/state/stores/trash`, `@/state/flow/trashTarget`, `@/state/stores/scan`, `@/components/Accounts/ModalDialog`, `@/locale`, `@/format`.

## Tests / usage
```sh
npm test --prefix app -- src/components/Trash
```
