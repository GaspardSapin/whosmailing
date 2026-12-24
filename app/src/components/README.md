# app/src/components

## Purpose
The React components (spec 02-ui section 9). Every untrusted string is rendered through `Text` (a `<bdi>` with
`unicode-bidi: isolate`); there is no `<a>`, no `window.open`, no HTML injection.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `Text.tsx`, `Text.module.css`, `Text.test.tsx` | component | the untrusted-text wrapper, imported everywhere as `@/components/Text` |
| `Shell/` | folder | `Shell` (sidebar, main, detail panel, global keys) and `LevelView` (treemap or list, loading line, empty state) |
| `Sidebar/` | folder | accounts, segmented filters, group-by axes with native drag and drop, footer |
| `Accounts/` | folder | the add-account dialog (every login phase), connected-account card, folder list, disconnect confirmation (step 3, desktop only) |
| `Scan/` | folder | the scan panel, the scan buttons of an account, the permanent notes and the refusal dialog (step 4, desktop only) |
| `Trash/` | folder | the Trash move flow of step 7: the modal (verification, confirmation, move, result), the confirmation step, the panel of batches (desktop only) |
| `Welcome/` | folder | the first-run welcome card and the OAuth client help (step 8, desktop) |
| `About/` | folder | the "À propos" panel (version, license, source text, notices file name; step 8) |
| `a11y.test.tsx` | test | accessibility assertions that cost nothing: roles, names, Escape, reduced motion, forced colors (step 8 P9) |
| `Header/` | folder | sidebar toggle, breadcrumb and subtitle, view toggle, search, trash move card, language button, detail toggle |
| `Menu/` | folder | the open list of a menu button (account card, language button) |
| `LanguageMenu/` | folder | the language button and its menu (spec 12), header and boot screens |
| `Detail/` | folder | the right panel (kind, title, warnings, and `sections/`: stats, histogram, top senders, attachments) |
| `Feedback/` | folder | `Tooltip`, `Toasts`, `BootGate` (loading and error screens) and `ErrorBoundary` |
| `icons/` | folder | inline SVG icons |

## Entry points
`Shell/Shell.tsx` and `Feedback/*` (via `../App.tsx`); `Text` from everywhere.

## Dependencies
`@/state/stores`, `@/state/flow`, `@/format`, `@/locale`, `@/treemap`, `@/list`.

## Tests / usage
```sh
npm test --prefix app -- src/components
```
