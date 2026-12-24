# whosmailing-net

## Purpose
The network foundation of step 3 (spec `docs/specs/03-auth-imap.md` (working notes, not published) section 4):
what `auth`, `imap` and `fake-imap` must share without depending on each other. It holds `Secret` (a token that
never prints and is zeroized on drop), `Endpoints` (the only network destinations of the application: Google's
IMAP host and OAuth URLs, nothing else), the single rustls `ClientConfig` (aws-lc-rs provider, `webpki-roots`
only, TLS validation always on) and the fixed classification of connect and handshake failures (`NetError`,
`TlsKind`), so that no text of a peer ever reaches an error message.

The only URL and host literals of the workspace live in `src/endpoints.rs`; the tests of `tests/` enforce that and
the TLS policy. `make check-net` proves that the feature `fake-endpoints` never reaches a release binary.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `Cargo.toml` | manifest | feature `fake-endpoints` (test-only, never default, never enabled from a normal dependency); dev-dependencies `rcgen`, `tokio`, `tokio-rustls`, and the crate itself with the feature so its tests always cover the fake endpoints |
| `src/` | source | crate source, see its README |
| `tests/` | tests | black-box suites: `network_surface.rs` (source scan), `tls_validation.rs` (bad certificates refused), see its README |

## Entry points
- `Secret::new`, `expose`, `ct_eq`.
- `Endpoints::production()`, `Endpoints::app_passwords_url()`, `Endpoints::tls()`, `server_name(host)`; `Endpoints::fake(..)` under `fake-endpoints`.
- `GMAIL_SCOPE`, `loopback_url(port, path)`, `loopback_host(port)`, `LOOPBACK_ADDR`: the scope and the loopback
  redirect, so that no other file spells a URL.
- `NetError::from_error` / `from_io`, `TlsKind::from_rustls`: classify a socket, `tokio-rustls` or `reqwest` failure.
- `FAKE_ENDPOINTS_COMPILED` (is the test-only feature compiled in?).

## Dependencies
- Internal: none (it sits at the bottom of the step-3 graph).
- External: `rustls` (aws-lc-rs), `webpki-roots`, `zeroize`, `url`, `thiserror`; dev: `rcgen`, `tokio`, `tokio-rustls`. Versions in [`../../DEPENDANCE.md`](../../DEPENDANCE.md), usage in [`../../IMPORT.md`](../../IMPORT.md).
- Used by: `crates/auth`, `crates/imap`, `crates/engine`, `crates/fake-imap` (through its clients' tests).

## Tests / usage
```sh
cargo test -p whosmailing-net
cargo clippy -p whosmailing-net --all-targets -- -D warnings
make check-net                      # no fake-endpoints, rcgen or fake-imap in the release graph of the CLI and the shell
```
