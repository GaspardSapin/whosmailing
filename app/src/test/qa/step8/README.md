# app/src/test/qa/step8

## Purpose
Adversarial QA suites of step 8 for the page, written from the spec (`docs/specs/08-polish-packaging.md`) and the public
API of the stores and components, never from the implementation: the first-run screens, the platform gate of the
Trash move and the French strings of the step.

## Contents
| File | Covers |
|---|---|
| `firstrun.test.tsx` | the welcome card (shown for demo + no account + desktop and nowhere else, follows the account list live, one add button, keyboard flow, hostile data as text), the OAuth help (only for `authNotConfigured`, in the add-account form and the failed-login dialog, locale text only, never the backend's message or a path), the About panel (every version string as text, no link, no URL, opens and closes fifty times with the focus returned) |
| `gate.test.tsx` | the confirmation dialog off the verified platforms never calls `onConfirm` (click, Enter, Space, double click, typed count) while the same dialog on a verified platform works; the store keeps `nativeConfirm: false` for a fresh plan and a resumed batch (QA-S8-1) and offers no retry after `unsupportedPlatform` (QA-S8-1b); no way to a move without the user's click |
| `locale.test.ts` | every visible string of `Welcome`, `OAuth help` and `About` is a `t()` key and every step-8 key is used; typography (no ASCII apostrophe, no space before `: ; ? !` and none inside guillemets); no URL, path, address or English word; the files the text names are among the five the installer carries and the CLI flag it names exists; error texts name an action (QA-S8-2) |

## Entry points
`npm test --prefix app -- src/test/qa/step8` (the unit project, jsdom). It is part of `make qa-step8` and of `make test-ui`.

## Dependencies
vitest, `@testing-library/react`, `@/state/stores/*`, `@/components/*`, `@/locale`, the fixtures in `src/test/`.

## Tests / usage
No test is skipped. A change of a step-8 string in `app/src/locale/fr.ts` or of the installer's file list in
`scripts/dist.py` (`INSTALL_TEXT_FILES`) is checked here.
