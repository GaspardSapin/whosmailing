# app/src/color

## Purpose
Tests that pin the tile palette contract of spec 02-ui section 6 on the UI side: the ink and the 85 % secondary
ink reach WCAG 4.5:1 on all 13 backgrounds sent in `BackendInfo.palette`.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `contrast.test.ts` | test | WCAG contrast of the ink on the palette (mock backend palette and the fixture palette) |

## Entry points
None (tests only).

## Dependencies
`@/backend/mock`, `@/test/fixtures`, vitest.

## Tests / usage
```sh
npm test --prefix app -- src/color
```
