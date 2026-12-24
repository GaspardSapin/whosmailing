# `crates/auth/src`

Source of `whosmailing-auth` (spec `docs/specs/03-auth-imap.md` (working notes, not published) section 5).
Crate-level `deny(clippy::unwrap_used, expect_used, panic, indexing_slicing)` outside tests (invariant I8).
`.expose()` (the only way out of `Secret`) is called only from `client.rs`, `flow.rs`, `tokens.rs`,
`keyring_store.rs`, `store.rs`, `testing.rs` and, since step 9, `app_password.rs` (`AppPassword::from_secret`) (`make check-net`).

## Contents
| File | Contents |
|---|---|
| `lib.rs` | crate docs, module list, re-exports |
| `email.rs` | `AccountEmail`, `EmailError`: the typed address, ASCII, lowercase, bounded |
| `client.rs` | step 8: also `import_client_file`, `ImportError`, `ImportReport` (validate a downloaded client file and write `oauth-client.json` privately). `OAuthClient`, `ClientSource`: environment, then `oauth-client.json` (flat or Google's download, bounded, regular file only); endpoints never read from either; builds the `oauth2` client |
| `http.rs` | the one reqwest client (preconfigured TLS, https only, no redirect, no proxy, timeouts), the bounded body reader, the `oauth2` adapter, the whitelist of OAuth error words |
| `loopback.rs` | the `127.0.0.1` redirect listener: bounded request parser, Host, path and method checks, state check, bad-request limit, 303 to `/done`, neutral page |
| `flow.rs` | `LoginFlow`, `PendingLogin`, `Grant`, `AccessToken`: PKCE S256, state, authorization URL, code exchange, refresh-token and scope checks |
| `tokens.rs` | `TokenProvider`, `RevokeOutcome`: cache with a 120 s margin, singleflight refresh, rotated refresh token, revocation |
| `store.rs` | `CredentialStore` trait, `MemoryStore`, the validation of a stored token |
| `app_password.rs` | step 9: `AppPassword` (exactly 16 letters `a-z` after removing space, tab and U+00A0; at most 64 bytes typed; `Secret` inside, redacted `Debug`, no `Display`/`Clone`/`Eq`), `AppPasswordError` (`TooLong`, `WrongLength`, `NotLowercaseLetters`: static texts, never the input), `from_secret` (re-validation of a keyring value) |
| `keyring_store.rs` | `KeyringStore` over the OS keyring: service `WhosMailing`, user `google:<email>` (`for_oauth()`, `new()`, today's behaviour) or `apppassword:<email>` (`for_app_passwords()`, step 9: a value is stored and handed out only if it is an `AppPassword`, else `Keyring(BadValue)`) |
| `browser.rs` | `open_in_browser`: the URL is checked against the authorization endpoint, then handed to `open`; `open_app_passwords_page` (step 9): opens `Endpoints::app_passwords_url()` after an exact-equality check (no query, fragment or credentials); launches nothing for a non-production endpoint |
| `error.rs` | `AuthError` (+ `code()`), `ConfigProblem`, `RedirectProblem`, `TokenProblem`, `KeyringProblem` |
| `testing.rs` | feature `fake-endpoints` only: `PlaintextFileStore`, `simulate_consent` |

## Entry points
- `lib.rs`.

## Dependencies
See [`../README.md`](../README.md).

## Tests / usage
Unit tests sit in each file (`cargo test -p whosmailing-auth --lib`); black-box suites are in [`../tests`](../tests/README.md).
