# app/src/components/Accounts

## Purpose

The account UI of step 3 (spec `docs/specs/03-auth-imap.md` (working notes, not published) section 10.2):
the add-account dialog with every login phase, the connected-account card, the folder list with SPECIAL-USE roles,
the disconnect confirmation. State lives in `@/state/stores/accounts`. Every server string (an address, a folder
name) goes through `<Text>`; there is no `<a>`, no `window.open`, and no URL, token or path is ever displayed.
Since step 9 (spec `09-app-password.md`) the form has two tabs, the app password first and "Connexion avec Google" one click away; the app-password field is the only password input of the product.

## Contents

| Entry                                                                           | Type             | Purpose                                                                                                                                                                                                                                                                                                                                                                                                             |
| ------------------------------------------------------------------------------- | ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `AccountsDialogs.tsx`                                                           | component        | mount point, rendered once by `App`: the add-account dialog and the disconnect confirmation                                                                                                                                                                                                                                                                                                                         |
| `AppPassword/` | folder | the app-password files (form, switch notes, the button to Google's page, their tests): see its `README.md` |
| `AddAccountDialog.tsx`                                                          | component        | the dialog: tabs and form (address, field error), the progress and end states (`LoginProgress`), or the folders of a connected account; the read-only line is always visible                                                                                                                                                                                                                                        |
| `LoginProgress.tsx`                                                             | component        | running phases with an elapsed bar and Cancel, then added (account and folders), failed (`error.<code>` text, Retry except for `tlsFailed`; after a password login it reopens the empty form, nothing is ever sent twice) or cancelled                                                                                                                                                                              |
| `ModalDialog.tsx`                                                               | component        | native `<dialog>` + `showModal()` (focus trap and Escape for free); Escape asks the owner to close, a backdrop click does nothing                                                                                                                                                                                                                                                                                   |
| `ConnectedAccountCard.tsx`, `ConnectedAccountCard.scan.test.tsx`                | component        | dot, address, state line, scan line (never scanned, N messages analysed, incomplete), the "Synchronisé le {date}" line of a complete scan (later of `lastScanAt` and `lastSyncAt`), the scan buttons (`Scan/ScanButton`), method badge, a refused-password state with "Saisir un nouveau mot de passe", "..." menu (`components/Menu`: folders, reconnect, disconnect; disconnect is disabled while this account is scanned)           |
| `FolderList.tsx`                                                                | component        | inbox and role rows with their French names and the server name in muted mono, the count of other labels, the missing special-use warning                                                                                                                                                                                                                                                                           |
| `DisconnectConfirm.tsx`                                                         | component        | confirm, working, done (says when Google could not revoke; for an app password it says WhosMailing cannot remove it at Google and offers the button that opens Google's page) or failed                                                                                                                                                                                                                                |
| `Dialog.module.css`, `ConnectedAccountCard.module.css`, `FolderList.module.css` | styles           |                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `*.test.tsx`                                                                    | tests            | every phase, hostile text, the French text of every error code, menu keyboard, disconnect                                                                                                                                                                                                                                                                                                                           |

## Entry points

`AccountsDialogs` (from `App.tsx`), `ConnectedAccountCard` (from `Sidebar/AccountsSection.tsx`).

## Dependencies

`@/state/stores/accounts`, `@/locale`, `@/components/Text`, `@/components/icons`, wire types from `@/backend/types`.

## Tests / usage

```sh
npm test --prefix app -- src/components/Accounts
```

Native `<dialog>` is modelled in jsdom by `src/test/setup.ts` (the `open` attribute only, no focus trap).
