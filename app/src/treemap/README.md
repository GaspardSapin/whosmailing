# app/src/treemap

## Purpose
The treemap of a level (spec `docs/specs/02-ui.md` (working notes, not published) section 9.2): d3 squarified
layout, one `<canvas>` for the tiles and a visually hidden listbox mirror for screen readers and keyboard
focus. The layout, fitting, hit-testing, navigation and display-list code is pure (no DOM), so it is tested
without a canvas.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `layout.ts` | pure | `layoutTreemap(nodes, others, surface, w, h): Tile[]` (d3-hierarchy, `paddingInner(2)`, zero values dropped, `others` is one more tile with a proportional area, laid out LAST so it fills the bottom-right while the named nodes take the top-left in descending order) |
| `hit.ts` | pure | `hitTest(tiles, x, y)`: linear scan on tiles grown by 1 px (half open), at most one tile |
| `fit.ts` | pure | label fitting: thresholds, `Intl.Segmenter` ellipsis by binary search, injected `Measure`, `createMeasureCache` |
| `nav.ts` | pure | `moveSelection` (nearest center in the arrow direction), selection/key mapping |
| `draw.ts` | pure + canvas | `buildDisplayList(input)` (rects, ring, hatch, warning mark, text runs; edges snapped to device pixels) and `paint(ctx, list, dpr)` |
| `TreemapView.tsx` / `.module.css` | React | `TreemapView` (no props), `getCurrentTiles()`; HiDPI, ResizeObserver, fonts, rAF-coalesced paint, pointer and keys |
| `*.test.ts(x)` | tests | vitest, project `unit` |

## Entry points
- `TreemapView` (mounted by the level view in a `position: relative` parent with a definite size).
- `getCurrentTiles()` (dev hook `window.__whosmailing.tiles()`).

## Decisions
- **Gaps:** d3 `paddingInner(2)` lays children out in a rectangle grown by 1 px and insets each child by 1 px, so
  neighbours are exactly 2 px apart and the outer tiles touch the bounds of the area. Tiles are used as d3
  returns them; a tile grown by 1 px on every side (its "cell") has an area exactly proportional to its value.
- **Accessibility:** the focusable container is itself the `role="listbox"` (so `aria-activedescendant` is valid);
  each tile is a `role="option"` with the `sr-only` class, its text rendered through `<Text>`.
- **Surface:** the layout uses the surface of the level's query (`levelQuery.surface`), not the live view
  surface, so an old level is never drawn with the figures of a surface it was not queried for.
- Escape and Backspace (go up one level) are handled globally by the shell, not here.

## Dependencies
`d3-hierarchy`, `react`, `zustand` stores `state/stores/{view,level,hover,backend}`, `format/{text,number}`, `locale`,
`components/Text`, `test/fixtures` (tests only). No network, no HTML injection (see `eslint.config.js`).

## Tests / usage
```sh
npx vitest run --project unit src/treemap      # from app/
npx eslint src/treemap
```
