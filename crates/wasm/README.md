# whosmailing-wasm

## Purpose
Browser mode of the UI (spec `docs/specs/02-ui.md` (working notes, not published) section 4.2): a `cdylib`
exposing three `wasm-bindgen` functions, `init`, `call` and `version`, over `whosmailing-bridge`. JSON text goes
in and out (`{"ok": ...}` or `{"error": ...}`). State is one `thread_local!` `Session`; a reload drops the old
model before building the new one. The Web Worker of `app/src/backend/worker` loads it.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `Cargo.toml` | manifest | `crate-type = ["cdylib"]`; `wasm-bindgen` pinned with `=` at the workspace level |
| `src/` | source | the three exports, see its README |

## Entry points
- `src/lib.rs`: `init(config_json)`, `call(op, payload_json)`, `version()`.

## Dependencies
- Internal: `whosmailing-bridge`.
- External: `wasm-bindgen` (`=0.2.130`, exact: it must equal the `wasm-bindgen` CLI); see [`../../DEPENDANCE.md`](../../DEPENDANCE.md).

## Tests / usage
```sh
make wasm        # builds it for wasm32-unknown-unknown (CI gate)
make wasm-pkg    # release build + wasm-bindgen CLI into app/wasm-pkg (checks the CLI version first)
make ui-headless # the real engine in Node: contract and demo tests (needs wasm-pkg)
make bench-wasm  # 1M demo in Node-wasm
```
Panics abort on wasm32, so the model must never panic on a query (spec 01 section 11); the JS side maps a
trap to `backendUnavailable`.
