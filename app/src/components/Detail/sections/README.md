# app/src/components/Detail/sections

## Purpose
The content blocks of the detail panel (spec `docs/specs/02-ui.md` (working notes, not published) section
9.4), composed by `../DetailPanel.tsx`.

## Contents
| Entry | Purpose |
|-------|---------|
| `StatRows.tsx` | The label/value rows (pitch 37 px, `--hairline` dividers) |
| `YearHistogram.tsx`, `histogram.ts` | By-year SVG histogram (14 px bars, scaled to fit when there are many buckets) and its pure geometry (`layoutBars`, `peakIndex`, `barHeight`) |
| `TopSenders.tsx` | Up to five senders as a table, address truncated with an ellipsis; the full address shows in the app's `Tooltip` (through `<Text>`, via `Feedback/hoverText`) on hover and on focus, never in a `title` attribute; hidden when empty |
| `AttachmentsBar.tsx` | Stacked four-segment bar and the PDF / Images / Archives / Autres rows; "not scanned" and "none" states; since step 6 it compares `scanned` with the node's `total` (partial coverage line and meter, "noneOfScanned", fine print on estimated sizes, where to start the pass on the desktop); `AttachmentsBar.test.tsx` |
| `*.module.css`, `TopSenders.test.tsx` | CSS Modules; the tooltip test (hover, focus, hostile text, no `title`) |

## Entry points
Each component is imported by `../DetailPanel.tsx`.

## Dependencies
`../Section`, `../headline`, `@/state/stores/hover`, `@/format/*`, `@/locale`, `@/components/Text`, `@/components/Feedback/Tooltip` (tests).

## Tests / usage
```sh
npx vitest run --project unit src/components/Detail      # from app/
```
