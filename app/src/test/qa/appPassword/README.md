# app/src/test/qa/appPassword

## Purpose
Adversarial QA suite of step 9 for the page, written from `docs/specs/09-app-password.md` and the public API of the
accounts store and the components: the add-account form with one uncontrolled password field, the answers of the backend
and what each leaves on the page.

## Contents
| File | Covers |
|---|---|
| `form.test.tsx` | the typed value is nowhere (DOM, store, storages, console) after a submit, on success and on every failure; Retry returns to an empty field; a double submit sends once; every shape of pasted text; the texts of the tab (no "never sees your password" promise); no dead end on a card or in a failed login |
| `replaced.test.tsx` | what the page says after a login that replaced the other method (`LoginStatus.replaced`: nothing, grant revoked, grant not confirmed revoked, old app password still valid with the button to Google's page, never called revoked), the "À savoir sur ce code" section, the switch and replace notes by address |

## Entry points
`make qa-step9` (`npm test --prefix app -- src/test/qa/appPassword`).

## Dependencies
`vitest`, `@testing-library/react`, the accounts store and `AccountsDialogs`. The values are fake 16-letter constants.

## How to test
`npm test --prefix app -- src/test/qa/appPassword`
