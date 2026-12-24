# app/src/components/Header

## Purpose
The header of the center column (spec 02-ui section 9.1).

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `Header.tsx` | component | toggles, view toggle, language button (`LanguageMenu`), trash move card (a button: two tracks only when a staged draft holds messages, opens the panel of batches; aria-disabled with the reason when unavailable), `data-testid="header"` |
| `Breadcrumb.tsx` | component | `Tous les messages > crumbs > current axis`, plus the subtitle (size and message count from the level totals). The root crumb shrinks first, then the middle crumbs (ellipsis); the current level never shrinks. Every crumb's full text shows in the Tooltip |
| `SearchBox.tsx` | component | the expanding search input; `FOCUS_SEARCH_EVENT` focuses it (sent by the Shell's global keys) |
| `*.module.css`, `Header.test.tsx` | styles, tests | |
| `headerLayout.test.ts` | test | the arrangement by the header's own width: trash card (with tracks when a draft is staged), then icon and title (under 940px), then icon only (under 720px), then two rows (under 600px); the language button keeps icon and name |

## Entry points
`Header`.

## Dependencies
`@/state`, `@/format`, `@/locale`, `@/components/Sidebar/Segmented`.

## Tests / usage
```sh
npm test --prefix app -- src/components/Header
```
