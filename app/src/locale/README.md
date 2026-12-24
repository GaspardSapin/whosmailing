# app/src/locale

## Purpose
Every visible string of the page, in every interface language (spec 02-ui section 10, spec 12). Keys are English.
French has typographic apostrophes and no-break spaces before `: ; ? !` and inside guillemets; English has no space
before punctuation or `%` and curly quotes. There is no fallback from one language to another, and no `t()`, `tp()`
or formatter call at module level.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `fr.ts` | data | defines the keys (`LocaleKey`): every user-facing string, one `error.<code>` per code of `ERROR_CODES`, `error.unknown`; counted texts have a `.one` and a `.other` form; `error.scanRefused.<reason>` and `error.trashRefused.<reason>` are picked by `errorText` from `details.reason` |
| `en.ts` | data | the English texts, typed `Record<LocaleKey, string>` so a missing or extra key does not compile |
| `registry.ts` | module | `LANGUAGES`, keyed by the generated type `UiLanguage`: own name, dictionary, direction, number locale, plural forms; `systemLanguage`, `isUiLanguage` |
| `current.ts` | module | the language the page shows now (written only by `setLanguage`) |
| `index.ts` | module | `setLanguage`, `t(key, params)` typed on the keys, `tp(base, n)` for plurals, `pluralCategory`, `errorKey`, `errorText` |
| `plural-vectors.json` | data | `(language, n, category)` rows checked here against `Intl` and by the shell tests against the native window |
| `locale.test.ts` | test | completeness of the French texts, typography, no accented letter outside this folder |
| `languages.test.ts` | test | same keys and placeholders in every language, plurals, formats, the system-language rule, fixed-width texts, no literal text in JSX |

## Adding a language
Follow the checklist of `docs/specs/12-languages.md` (working notes, not published) section 6: a code in the Rust
enum, `make types`, a new `xx.ts`, its entry in `registry.ts`, rows in `plural-vectors.json`, and the native, guide,
installer and script steps.

## Entry points
`t`, `tp`, `errorText`, `setLanguage`, `LANGUAGES`.

## Dependencies
`@/format/number` (number parameters are formatted in the current language), `@/backend/types`.

## Tests / usage
```sh
npm test --prefix app -- src/locale
```
