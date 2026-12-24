# `crates/wasm/src`

## Contents
| File | Contents |
|---|---|
| `lib.rs` | the whole public surface: `init`, `call`, `version`, and the `thread_local!` session |

## Entry points
- `lib.rs`.

## Dependencies
See [`../README.md`](../README.md).

## Tests / usage
`make wasm` (wasm32 gate), `make wasm-pkg` (package), then `make ui-headless`.
