# `crates/net/tests`

Black-box suites of `whosmailing-net` (spec `docs/specs/03-auth-imap.md` (working notes, not published)
invariants I1, I5 and I7). No test reaches the Internet: the TLS server of `tls_validation.rs` listens on `127.0.0.1`
and its keys are generated at run time by `rcgen`.

## Contents
| File | Covers |
|---|---|
| `network_surface.rs` | a textual scan of the whole workspace: no URL or Google host literal in production code outside `crates/net/src/endpoints.rs` (the fake server and `#[cfg(test)]` modules excepted); `Endpoints::production(` and `EngineConfig::production(` only at the sites that may reach the real Google; the scan is itself tested on samples |
| `tls_validation.rs` | `Endpoints::tls()` against a real TLS server: the test CA is accepted only as the extra anchor of `Endpoints::fake`; an unknown CA, an unparsable root, a wrong name, an expired or not-yet-valid certificate, a self-signed one and a plaintext server are all refused with the right `TlsKind`; a closed port is `Connect` |
| `qa_step3.rs` | QA step 3: `Secret` never printed through any wrapper, `ct_eq` is equality, `server_name` total on hostile hosts, loopback helpers never name another machine, production constants, an independent and stricter source scan for `EngineConfig::production` and `Endpoints::production` (path form included) |

## Tests / usage
```sh
cargo test -p whosmailing-net --test network_surface
cargo test -p whosmailing-net --test tls_validation
```
The crate lists itself as a dev-dependency with feature `fake-endpoints`, so `tls_validation.rs` runs under a plain
`cargo test -p whosmailing-net`.
