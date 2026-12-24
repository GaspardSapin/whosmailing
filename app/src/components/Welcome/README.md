# app/src/components/Welcome

## Purpose
The first-run help of spec `docs/specs/08-polish-packaging.md` section 7 (P3): a welcome card instead of an empty account
list, and the numbered help shown when a sign-in fails because no OAuth client is configured.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `FirstRun.tsx` | component | the card: the button "Ajouter un compte" first (visible without scrolling at 900x600), then what WhosMailing does, that the demo is generated and how to connect; shown by `AccountsSection` on the demo data, with no connected account, on the desktop (it replaces the plain add button) |
| `OAuthClientHelp.tsx` | component | three numbered steps (create a client, save `oauth-client.json`, restart); shown by the add-account dialog on `authNotConfigured` (form error and failed login); never shows the configuration folder (I9) |
| `Welcome.module.css` | style | the two blocks |
| `Welcome.test.tsx` | test | the three lines, the button, shown or hidden by source, accounts and mode; the help in both dialog paths |

## Entry points
`FirstRun`, `OAuthClientHelp`.

## Dependencies
`@/locale` (`welcome.*`, `oauthHelp.*`), `@/state/stores/accounts`, `@/components/icons`.

## Tests / usage
```sh
npm test --prefix app -- src/components/Welcome
```
Mock scenario: `npm run dev:mock --prefix app`, then `?accounts=firstrun` (every sign-in is refused with `authNotConfigured`).
