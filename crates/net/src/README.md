# `crates/net/src`

Source of `whosmailing-net` (spec `docs/specs/03-auth-imap.md` (working notes, not published) section 4).
Crate-level `deny(clippy::unwrap_used, expect_used, panic, indexing_slicing)` outside tests (invariant I8).

## Contents
| File | Contents |
|---|---|
| `lib.rs` | crate docs, re-exports, `FAKE_ENDPOINTS_COMPILED` |
| `secret.rs` | `Secret`: zeroized string, redacted `Debug`, no `Display` / `Serialize` / `PartialEq`, `expose`, constant-time `ct_eq` |
| `endpoints.rs` | `Endpoint`, `Endpoints` (`production()`, getters, `tls()`, `is_production()`, `fake()` under feature `fake-endpoints`), `app_passwords_url()` (step 9, the sixth literal: Google's app-passwords page, opened in the browser by Rust and never connected to), `GMAIL_SCOPE`, `LOOPBACK_ADDR`, `loopback_host`, `loopback_url`: the only file with a URL or host literal |
| `tls.rs` | crate-private rustls `ClientConfig` builder (aws-lc-rs provider passed explicitly, `webpki-roots`, TLS 1.2 and 1.3) |
| `error.rs` | `NetError` (with `from_error` / `from_io`), `TlsKind` (with `from_rustls`), `server_name` |

## Entry points
- `lib.rs`.

## Dependencies
See [`../README.md`](../README.md).

## Tests / usage
Unit tests sit in each file (`cargo test -p whosmailing-net --lib`).
