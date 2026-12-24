# app/src/format

## Purpose
Display formatting in the current language (spec 02-ui section 10, spec 12): `Intl` with the registry's locale
(`fr-FR`, `en-GB`), no formatting library. Formatters are built on first use, per language.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `bytes.ts` | module | `formatBytes`: SI base 1000, symbols `o ko Mo Go To` or `B kB MB GB TB`, the decimals rule, unit promotion on rounding |
| `number.ts` | module | `formatInt`, `formatPercent`, `ratio`, `surfaceShare` (shares use the level `totals`) |
| `duration.ts` | module | `formatDuration`: `45 s`, `4 min 12 s`, `2 h 05 min` |
| `date.ts` | module | `formatDay` (`16 nov. 2026`, an en dash for the sentinels), `dayToYear`, `formatPeriod` |
| `text.ts` | module | `nodeTitle` (placeholder for id 0), `surfaceText` (size or `{n} msg`) |
| `format.test.ts` | test | the size table of the spec and the edge cases |

## Entry points
`formatBytes`, `formatInt`, `formatPercent`, `formatDay`, `nodeTitle`, `surfaceText`.

## Dependencies
`@/locale` (current language, unit symbols and placeholders), `@/backend/types`.

## Tests / usage
```sh
npm test --prefix app -- src/format
```
