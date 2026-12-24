# whosmailing-auth

## Purpose
OAuth for Gmail (spec `docs/specs/03-auth-imap.md` (working notes, not published) section 5): the installed-app
flow with PKCE S256 and a loopback redirect on `127.0.0.1`, the access-token provider (cache, margin,
singleflight, revocation) and the refresh token in the OS keyring. The scope is exactly
`https://mail.google.com/`; the app never sees a password. No token ever reaches a log, an error, the store or
the UI (`Secret` from `whosmailing-net`).

Tested offline against `whosmailing-fake-imap` (no test reaches Google); the real Windows keyring has one opt-in round trip
test (`make test-keyring`, run once on Windows 11 with a throwaway service name). The check against a real Google
account is the stop point of spec section 17 and is the user's. Refresh tokens of a Google project in Testing mode
expire after 7 days (`authRevoked`).

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `Cargo.toml` | manifest | feature `fake-endpoints` (test-only: `testing` module, forwards to `whosmailing-net`); `keyring` with one backend per target OS; dev-dependencies `whosmailing-fake-imap` (the fake OAuth endpoint), `rcgen` and `tokio-rustls` (the in-test HTTPS stub), and the crate itself with the feature so its tests always have `testing` |
| `src/` | source | crate source, see its README |
| `tests/` | tests | black-box suites against the fake Gmail, see its README |

## Entry points
- `OAuthClient::resolve` / `resolve_default` (environment, then `oauth-client.json`), `AccountEmail::parse`.
- `import_client_file(source, dir)` (step 8, spec 08 P8, behind `whosmailing auth client --import`): validates a downloaded Desktop-app client file (64 KiB read from the opened handle, which must be a regular file; an `installed` object with a `client_id` and a `client_secret` of 1 to 256 printable ASCII characters; a `web` client or any other shape is refused) and writes only those two values as `oauth-client.json` through a temporary file renamed over the destination (a failure leaves the old file as it was; Unix `0700` folder and `0600` file; a link or directory at the destination is refused). `ImportError` holds fixed texts, never a value of the file; the secret stays in a zeroizing `Secret` and the one output file. `OAuthClient::default_file` is the documented config folder of each system (`tests/client_config.rs` pins it).
- `LoginFlow::new` / `begin`, `PendingLogin::auth_url` / `complete`, `open_in_browser`.
- `TokenProvider::{access_token, seed, invalidate, revoke}`.
- `AppPassword` / `AppPasswordError` (step 9), `open_app_passwords_page`; `CredentialStore` with `KeyringStore` (`for_oauth()`, `for_app_passwords()`) and `MemoryStore`; under `fake-endpoints`, `testing::PlaintextFileStore` and `testing::simulate_consent`.
- `AuthError::code` (the wire codes of spec section 8.2).

## Dependencies
- Internal: `whosmailing-net`; dev: `whosmailing-fake-imap`.
- External: `tokio`, `tokio-util`, `oauth2` (without its HTTP feature; our own reqwest client is the adapter), `reqwest` (rustls, preconfigured with `Endpoints::tls()`), `open`, `keyring` (3.6.3), `url`, `serde`, `serde_json`, `directories`, `thiserror`; dev: `rcgen`, `tokio-rustls`, `proptest`, `tempfile`. Versions in [`../../DEPENDANCE.md`](../../DEPENDANCE.md), usage in [`../../IMPORT.md`](../../IMPORT.md). Linux builds of `keyring` need `libdbus-1-dev` and `pkg-config`.
- Used by: `crates/engine`.

## Tests / usage
```sh
cargo test -p whosmailing-auth
cargo clippy -p whosmailing-auth --all-targets -- -D warnings
make test-keyring                  # opt-in, real OS keyring, never part of `make ci`
```
