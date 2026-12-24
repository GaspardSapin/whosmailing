# app/src/test

## Purpose
Shared test support for vitest.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `setup.ts` | setup | jest-dom matchers, automatic cleanup, `ResizeObserver` and `matchMedia` stubs, and `<dialog>` `showModal`/`close` for jsdom |
| `fixtures.ts` | data | `makeNode`, `makeNodes`, `makeLevel`, `makeDetail`, `makeInfo`, `PALETTE` (deliberate non-ASCII test data lives in tests and fixtures) |
| `qa/` | folder | adversarial QA suites of step 2 (state, geometry, formats, wasm digest), see its README |
| `session.ts` | helper | the scripted session of spec 02-ui section 13.3, run on the mock and on the real wasm engine |

## Entry points
Imported by tests only.

## Dependencies
vitest, `@testing-library/*`, `@/state`, `@/backend`.

## Tests / usage
Loaded through `vitest.config.ts` (`setupFiles`).
