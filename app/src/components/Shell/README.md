# app/src/components/Shell

## Purpose
The application frame (spec 02-ui sections 7 and 9): the three columns and the center area.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `Shell.tsx` | component | sidebar, main (header and level), detail panel; below 900 px the panels are overlays; `handleGlobalKey` (`Escape`/`Backspace` up one level, `Ctrl+F` or `/` focus the search) |
| `LevelView.tsx` | component | treemap or list (`data-testid="treemap-area"`), the 2 px loading line shown after 120 ms, the empty states (the search text goes through `<Text>`) |
| `*.module.css`, `*.test.tsx` | styles, tests | |

## Entry points
`Shell` (rendered by `../../App.tsx`).

## Dependencies
`../Sidebar`, `../Header`, `../Detail`, `@/treemap`, `@/list`, `@/state/stores`.

## Tests / usage
```sh
npm test --prefix app -- src/components/Shell
```
