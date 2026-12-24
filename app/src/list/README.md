# app/src/list

## Purpose
The list view of a level (spec `docs/specs/02-ui.md` (working notes, not published) section 9.3): the top groups
as a sortable, virtualized grid with a last `others` row. It shares selection, hover and drill with the treemap.

## Contents
| File | Purpose |
|------|---------|
| `ListView.tsx` | `ListView` (no props): header with sort buttons, virtualized body (`@tanstack/react-virtual`), keyboard navigation, footer notes |
| `columns.ts` | Column model: header label, sort key, grid template, row and header heights, `effectiveSortKey`, `ariaSortOf` |
| `title.ts` | Name shown for a node (a suspicious host is always its ASCII label) |
| `ListView.module.css` | CSS Module over the `styles/tokens.css` variables |
| `ListView.test.tsx` | jsdom tests |

The columns are set in `ListView.module.css` by the list's own width: under 620px the share column is hidden, under
540px the last-message date too, so the name keeps a usable width beside an open side panel (`listLayout.test.ts`).

## Entry points
`ListView` (named export), mounted by the level view when `view === "list"`. The empty state and the loading overlay
belong to the level view, not to this component.

## Behavior
- Columns: Nom, Messages, Volume, Part (share on the displayed surface, from `level.totals`), Dernier message.
  A header click calls `setListSort(key)` (`label`, `count`, `bytes`, `lastDate`); the default key `surface`
  highlights the column of the surface; `aria-sort` marks the sorted header.
- Rows: the nodes, then the `others` row (selectable, never drillable). `role="grid"` on the scroll container,
  which is focusable and keeps `aria-activedescendant`: `ArrowUp/Down`, `PageUp/Down`, `Home/End` move the active
  row, `Space` selects, `Enter` drills; click selects, double click drills; hover calls `hoverStore.setHover`.
- Virtualized: row height 34, overscan 10. `useVirtualizer` triggers the ESLint warning `react-hooks/incompatible-library`
  (React Compiler cannot memoize what it returns). It is accepted on purpose: a comment above the call says why, the
  rule stays enabled and nothing derived from the virtualizer is passed to a memoized child. A scroll container that measures zero (jsdom, hidden) is treated as
  800 x 600 so tests render a bounded window of rows.
- Every untrusted string is rendered through `<Text>`; no French here, texts come from `t()` / `tp()`.

## Dependencies
`@tanstack/react-virtual`, `@/state/stores/{level,view,hover,backend}`, `@/format/*`, `@/locale`, `@/components/Text`,
`@/components/icons`.

## Tests
```sh
npx vitest run --project unit src/list      # from app/
```
