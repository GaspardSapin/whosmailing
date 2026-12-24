# `crates/fake-imap/tests/common`

Helpers shared by the black-box suites of `whosmailing-fake-imap` (each suite declares `mod common;`).

## Contents
| File | Contents |
|---|---|
| `mod.rs` | `client_config` (a rustls client whose only trust anchor is the fake's CA), `tls_connect`, `Raw` (line-oriented IMAP client: `connect`, `logged_in`, `cmd`, `until`, `closes_within`, `read_exact`, `connect_info`), the scan helpers (`scan_fake`, `examined`, `uid_fetch`, `read_fetch`, `Fetched`, `decode_utf7`, `parse_labels`, `ALL_MAIL`, `SCAN_ITEMS`), `https` (raw HTTPS client) and `Reply`, `auth_query`, `consent`, `exchange`, the RFC 7636 appendix B verifier and challenge, `xoauth2` |

## Entry points
- `mod.rs`.

## Dependencies
The crate's own dependencies (`tokio`, `tokio-rustls`, `rustls`, `base64`, `url`, `serde_json`), see [`../../README.md`](../../README.md).

## Tests / usage
Not a test itself; exercised by every suite in [`..`](../README.md). Helpers may panic: they run only in tests.
