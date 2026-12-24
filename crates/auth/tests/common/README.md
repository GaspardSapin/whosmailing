# `crates/auth/tests/common`

Shared helpers of the `whosmailing-auth` black-box suites (not a test target of its own).

## Contents
| File | Contents |
|---|---|
| `mod.rs` | `Fixture` (a running fake Gmail, the `Endpoints::fake`, the OAuth client and ready-made flows and providers), `raw` / `get` (a raw client of the loopback listener), `browser` / `consent_redirect` / `browse_to_the_end` (the user's browser played with `reqwest`) |
| `stub.rs` | a minimal HTTPS server (rcgen CA and leaf, `tokio-rustls`) that answers with a chosen status, body, redirect or slow drip, for what the fake never says |

## Tests / usage
Used through `mod common;` by the suites in [`../`](../README.md). Nothing here is compiled into the crate.
