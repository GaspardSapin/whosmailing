# app/src/components/Sidebar

## Purpose
The left panel (spec 02-ui sections 7 and 9.1): brand, accounts, Surface, Boite, Lecture, group-by, footer.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `Sidebar.tsx` | component | the panel (`data-testid="sidebar"`) |
| `SyncButton.tsx` | component | "Synchroniser" in the footer: the sync of the account on screen (`@/state/flow/syncTarget`), disabled with the reason as tooltip (desktop only, no account, no complete scan, several accounts, access missing or refused, a run active) |
| `AccountsSection.tsx` | component | one card per data account (a click toggles the `sources` filter; its options button is a disabled placeholder), then the connected Gmail accounts (`Accounts/ConnectedAccountCard`), then "add an account": enabled on the desktop, disabled with the desktop-only line in browser mode |
| `Sidebar.scan.test.tsx` | test | the scan panel above the accounts and the permanent notes under them (step 4) |
| `Segmented.tsx` | component | the segmented control: `radiogroup`, arrow keys, roving tabindex; also used by the header's view toggle |
| `GroupBySection.tsx` | component | ordered axes: native HTML5 drag and drop (reads only the index set at `dragstart`), move-up chevron, remove cross, dimmed Message leaf, add-axis select |
| `*.module.css`, `Sidebar.test.tsx`, `AccountsSection.test.tsx` | styles, tests | |

## Entry points
`Sidebar`.

## Dependencies
`@/state/stores/view`, `@/state/stores/backend`, `@/state/stores/accounts`, `@/locale`, `@/components/Text`, `@/components/icons`.

## Tests / usage
```sh
npm test --prefix app -- src/components/Sidebar
```
