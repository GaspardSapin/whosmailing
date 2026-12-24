# app/src/components/Accounts/AppPassword

## Purpose

The app-password way of signing in (spec `docs/specs/09-app-password.md` (working notes, not published)),
split out of `Accounts/` to keep that folder small. The add-account dialog (`../AddAccountDialog.tsx`) mounts the
form; the login result (`../LoginProgress.tsx`) and the disconnect confirmation (`../DisconnectConfirm.tsx`) use
`OpenGooglePage`.

## Contents

| Entry                         | Type      | Purpose                                                                                                                                                                                                                                                   |
| ----------------------------- | --------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `AppPasswordForm.tsx`         | component | the app-password tab: three steps, the button that has Rust open Google's page, the address, one uncontrolled `type="password"` field read by ref and emptied at once (spec 09 I63, I70), a local format check, the switch and replace notes                |
| `OpenGooglePage.tsx`          | component | the button "Ouvrir la page Google" (Rust opens the page, the webview never names a URL), shown after a disconnect and after a switch to Google                                                                                                            |
| `AppPasswordForm.test.tsx`    | tests     | the form: steps, field, cleared value, errors, notes                                                                                                                                                                                                      |
| `AppPasswordCard.test.tsx`    | tests     | method badge, refused or missing password card, the disconnect text of an app-password account, the OAuth help's button, the texts of `authRevoked` by method                                                                                             |
| `AppPasswordSwitch.test.tsx`  | tests     | what a finished login says after a switch (`replaced`), the clipboard hint, the introduction text                                                                                                                                                         |
| `appPassword.static.test.ts`  | tests     | the identifier `password` appears only in the files listed there; the form is uncontrolled and logs nothing                                                                                                                                               |

## Dependencies

`@/state/stores/accounts`, `@/backend/accounts/replaced`, `@/locale`, `../Dialog.module.css`.

## How to test

`npx vitest run --project unit src/components/Accounts` from `app/`, or `make test-ui`.
