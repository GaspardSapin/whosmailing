# app/src/components/Detail

## Purpose
The right-hand detail panel (spec `docs/specs/02-ui.md` (working notes, not published) section 9.4): what the
selected tile or list row is. It fills its parent column; the parent sets the 282 px width, the border and the
`--bg-panel` background, this folder owns the padding and the scrolling.

## Contents
| Entry | Purpose |
|-------|---------|
| `DetailPanel.tsx` | `DetailPanel` (no props): picks what to show from `useLevel` (`level`, `detail`, `detailStatus`) and `useView` (`selected`, `surface`): empty text ("rectangle" in the treemap, "row" in the list view), the `others` bucket, or a node. Keeps the previous detail, dimmed (`aria-busy`), while a detail loads |
| `DetailHeader.tsx` | `DetailHeader` (node) and `OthersHeader`: kind label, color square, one-line ellipsis title (full value in the Tooltip on hover and focus), suspicious badge and the notices (suspicious host, impersonation, Unicode host with its Punycode, IPv6 and IPv4 literals) |
| `TrashMoveButton.tsx`, `TrashMoveButton.test.tsx` | the "send to Trash" button: enabled for a concrete group of a scanned account on the desktop, else disabled with the reason as its title; a click plans the selection and opens the dialog |
| `Section.tsx` | A titled block (heading row with an optional right-hand caption), used by the sections |
| `Templated.tsx` | Renders a localized sentence around one untrusted value (`MARK`, split, `<Text>`) |
| `headline.ts` | Title of a node (a suspicious host is always its ASCII label) and the Unicode-host test |
| `sections/` | The content blocks: stat rows, by-year histogram, top senders, attachments (see its README) |
| `*.module.css`, `DetailPanel.test.tsx` | CSS Modules over the `styles/tokens.css` variables; jsdom tests |

## Entry points
`DetailPanel` (named export), mounted by the Shell inside the detail column.

## Rules
- Every untrusted string (label, sublabel, address, display name, Punycode) is rendered through `<Text>`; a sentence
  that holds one is built with `Templated` so the untrusted part is a separate node, never part of a `t()` string.
- A suspicious host is shown by its ASCII `label`, never `displayLabel`. Percentages come from `shareOfLevel` and
  the level `totals`, never from a sum of nodes.
- No French in this folder: texts come from `t()` / `tp()`.

## Dependencies
`@/state/stores/{level,view,backend,hover}`, `@/format/*`, `@/locale`, `@/components/Text`, `@/components/icons`. No new package.

## Tests
```sh
npx vitest run --project unit src/components/Detail      # from app/
```
