# app/src/styles

## Purpose
The design tokens of spec 02-ui section 7 and the global reset. Component styles are CSS Modules next to their
component and use these variables only.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `tokens.css` | CSS | colors, radii, fonts, panel sizes as CSS variables (dark theme only) |
| `tokens.test.ts` | test | every `var(--x)` of `app/src` names a property that is defined (a stylesheet, or set from a component); the welcome button's tokens reach 4.5:1 |
| `global.css` | CSS | reset, base typography, focus ring, `.sr-only` (the treemap's accessible mirror), scrollbars |

## Entry points
Imported by `../main.tsx`.

## Dependencies
Fonts come from `@fontsource-variable/inter` and `@fontsource/jetbrains-mono` (imported in `main.tsx`).

## Tests / usage
```sh
npm test --prefix app -- src/styles
```
Visual: `npm run dev:mock --prefix app` and check the treemap, the
list and the detail panel by eye (spec section 13.6).
