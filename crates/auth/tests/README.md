# `crates/auth/tests`

Black-box suites of `whosmailing-auth` (spec `docs/specs/03-auth-imap.md` (working notes, not published)
sections 5 and 14). They use the public API only. The OAuth server is the fake Gmail of `whosmailing-fake-imap`
(HTTPS on `127.0.0.1`, a CA generated at run time, trusted through `Endpoints::fake`, so certificate validation is
the production one); the answers the fake never gives are served by a small in-test HTTPS stub. No test reaches the
Internet or the developer's keyring, and none opens a browser (`testing::simulate_consent` plays it).

## Contents
| File | Covers |
|---|---|
| `common/` | shared helpers (the fixture around a running fake, a raw loopback client, a browser played with `reqwest`, and `stub.rs`, an HTTPS stub answering with a chosen status, body, redirect or drip), see its README |
| `client_config.rs` | step 8: the config folder of each system is the one `docs/GOOGLE-SETUP.md` documents (component by component, case-sensitive; fixed in `74910ca` after the first Linux runs). `OAuthClient::resolve`: environment over file, incomplete environment, Google's download shape, `web` refused, 64 KiB cap, link and directory refused, endpoints in the file ignored |
| `loopback.rs` | the redirect listener through `PendingLogin::complete`: Host, path and method checks, a wrong state that cannot cancel the login, a flood of bad requests that cannot cancel the login, slow and oversize clients, access denied, `303` then `/done`, the code never in a response, loopback-only bind |
| `flow.rs` | `LoginFlow`: URL parameters, PKCE S256 verified by the fake, the grant, denial, forged state, timeout, cancel, port in use, wrong client secret, refresh token and scope checks, default `expires_in` |
| `tokens.rs` | `TokenProvider`: cache and 120 s margin, singleflight (10 callers, one request), `invalid_grant` is `Revoked` and keeps the entry, seed and invalidate, rotated refresh token stored, network and TLS failures, store failures, access token never on disk |
| `revoke.rs` | revocation: live grant, already invalid, form body, 5xx, redirect not followed, unreachable, timeout, no token in errors |
| `hostile_token_endpoint.rs` | 301 not followed, 70 KiB body, bad JSON, slow body, error JSON with token-looking text not echoed, whitelisted error words |
| `keyring_real.rs` | `#[ignore]`: one round trip in the real OS keyring under the throwaway service `WhosMailing.test.<pid>` |
| `qa_step3.rs` | QA step 3: `AccountEmail` boundaries and a differential oracle (never looser than the spec grammar, proptest 2 x 2,000 cases), login-hint parameter injection (12 hostile addresses), the loopback listener under a callback written byte by byte, pipelined garbage, the exact 8 KiB request cap, 20 bad requests then the real redirect, Host and path variants, bare line feeds; token lifetime just over and under the 120 s margin, `expires_in` 0 and huge, two accounts under concurrency; odd refresh tokens on revocation; client configuration corner cases (BOM, white space, web next to installed, NUL path) |
| `qa_rename.rs` | QA of spec 11 (D3, D5): the OAuth client variables of the former product name are ignored and the default client file is under the new folder only; no file is read or created |

## Tests / usage
```sh
cargo test -p whosmailing-auth                       # everything except keyring_real
make test-keyring                                 # WHOSMAILING_TEST_REAL_KEYRING=1, real keyring, opt-in
cargo test -p whosmailing-auth --test loopback       # one suite
```
The crate lists itself as a dev-dependency with feature `fake-endpoints`, so `testing` (plaintext store, simulated
browser) and `Endpoints::fake` exist in every test run.
