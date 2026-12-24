# .github/workflows

## Purpose
The CI workflow (spec `docs/specs/08-polish-packaging.md` (working notes, not published) section 21). Fake data only,
read-only token, no secret. The rules are in the `README.md` of `.github/` (not part of the public source).

## Contents
| File | Purpose |
|---|---|
| `ci.yml` | workflow `ci`: triggers `push` on `ci/**` and `release/**`, and a manual run (input `bundles`) |

## Jobs
| Job | Runner | Commands (all `make` targets of the root Makefile) |
|---|---|---|
| `linux` (workspace) | `ubuntu-24.04`, 45 min | `make build`, `make test`, `make test-nodefault`, `make wasm`, `make check-net` |
| `linux-ui` | `ubuntu-24.04`, 30 min | `make ui-install`, `make test-ui` (builds `app/wasm-pkg` first), `make ui-check`, `make types-check` |
| `linux-shell` | `ubuntu-24.04`, 45 min | `make ui-install`, `make app-lint`, `make app-test`, `make app-build`; on `release/**` or a manual run with `bundles`: `tauri build --bundles deb`, `SHA256SUMS`, upload (3 days) |
| `macos` | `macos-15` (Apple Silicon), 60 min, **manual or `release/**` only** | one job, sequential: `make ui-install`, `make check-net`, `make build`, `make test`, `make test-nodefault`, `make wasm`, `make test-ui`, `make ui-check`, `make types-check`, `make app-lint`, `make app-test`, `make app-build`; with bundles: `tauri build --bundles dmg`, `SHA256SUMS`, upload (3 days) |

The three Linux jobs start together on separate runners because their slow parts do not depend on each other; macOS is one job
because its minutes cost a multiple of Linux minutes.

## Entry points
`ci.yml` on GitHub. Caches: the cargo registry and git database (keyed by `Cargo.lock`), the one `wasm-bindgen` binary (keyed by the
version in the Makefile), npm (through `actions/setup-node`). `target/` is not cached.

## Dependencies
`actions/checkout`, `actions/cache`, `actions/setup-node`, `actions/setup-python`, `actions/upload-artifact`, pinned by commit.

## Tests / usage
Check 9 (e) of `make check-net` (step 8 phase 0) reads this folder as text. The workflow cannot be run here.
