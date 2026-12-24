# app/src/test/qa/languages

## Purpose
Black-box QA suite of spec `docs/specs/12-languages.md` for what belongs to the page (I102 to I112): written from the
spec and the public API of the stores, the locale module and the components. It adds to the developer's tests
(`src/locale/languages.test.ts`, `components/LanguageMenu/*.test.tsx`, `components/Menu/Menu.test.tsx`), it does not
replace them.

## Contents
| File | Covers |
|---|---|
| `preferences.test.ts` | D2, D4, I105: `fr`, `fr-CA`, `FR-be`, `en-US`, `de`, empty list and hostile system values; unknown, ill-typed and broken stored values; `localStorage` that throws; only a click writes, and the view preferences keep it |
| `formats.test.ts` | section 2b: numbers, percent, sizes, dates and plurals at 0, 1, 2 and 1,000,000 in both languages, expected values taken from the spec table; every plural text resolves; typography (I108) |
| `menu.test.tsx` | section 2, I110, I111 through the whole application: keyboard only, focus after the remount, Escape not going up a level, Tab, outside click, 40 fake entries, blocked in every trash dialog step and move phase |
| `switching.test.tsx` | D3, I104: a change during a mock scan (nothing restarted), stores kept, a half-filled app-password form (no code kept), one language per screen in both directions |
| `support.ts` | shared set-up and the "readable text" helper |

Not here: the native window and the installer (I106, I107, I109, I112: shell and script tests), and anything that
needs layout (jsdom measures nothing).

## Entry points
```sh
cd app && npx vitest run src/test/qa/languages
```

## Dependencies
vitest, `@testing-library/react`, the mock accounts and scan backends, `@/test/fixtures`.
