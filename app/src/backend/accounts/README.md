# app/src/backend/accounts

## Purpose

The accounts seam of step 3 (spec `docs/specs/03-auth-imap.md` (working notes, not published) sections
8 and 10): what the UI can ask about Gmail accounts. It is separate from `Backend` (spec 02 section 4), which is not
changed: the browser could never do these actions. Desktop only; `createAccountsBackend()` is `null` in browser mode.
The webview only ever sees an account id: no token, no authorization URL, no client secret, no path.

## Contents

| Entry                                         | Type      | Purpose                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| --------------------------------------------- | --------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `index.ts`                                    | module    | `AccountsBackend` (list, loginStart, loginAppPassword, openAppPasswordPage, loginStatus, loginCancel, folders, logout) and `createAccountsBackend()`: by `__BACKEND__`, `tauri` gives the Tauri commands, `mock` the fake, `wasm` gives `null`                                                                                                                                                                                                                                         |
| `replaced.ts` | module | `replacedOf(status)`: reads the optional `replaced` object of a finished login (`{ method, removedHere, revokedAtGoogle }`, audit S9-2/S9-3) and gives `null` for anything else; the mock sets it after a switch of method (`?accounts=switchnote`, `switchrevokefail`) |
| `accounts.tauri.ts`, `accounts.tauri.test.ts` | transport | the six commands (`account_list`, `account_login_start { request }`, `account_login_status`, `account_login_cancel`, `account_folders { accountId }`, `account_logout { accountId }`); rejections become `BackendFailure`; `@tauri-apps/api` is imported dynamically                                                                                                                                                                                                                   |
| `accounts.mock.ts`, `accounts.mock.test.ts`   | mock      | deterministic fake for `npm run dev:mock` and component tests: the login is a timeline on a clock (consent after 3 s, 0.8 s per later phase). URL switches `?accounts=slow\|denied\|timeout\|failed\|keyring\|revokedcard\|nofolderall\|firstrun\|apppasswordbad\|apppasswordrejected\|rejectedcard\|switchnote\|switchrevokefail\|desktoponly` (the app-password login has no switch for success: it takes 16 letters, spaces allowed) (`desktoponly` gives no backend at all, the browser-build state) |

## Entry points

`import { createAccountsBackend, type AccountsBackend } from "@/backend/accounts"`; the store
`@/state/stores/accounts` holds the backend and is the only caller.

## Dependencies

`@/backend/backend` (`BackendFailure`, `toBackendError`), wire types from `@/backend/types`, `@tauri-apps/api` (Tauri build only).

## Tests / usage

```sh
npm test --prefix app -- src/backend/accounts
npm run dev:mock --prefix app   # then ?accounts=denied, ?accounts=nofolderall ... on the URL
```
