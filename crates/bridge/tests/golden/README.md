# `crates/bridge/tests/golden`

## Purpose
The golden set of the UI contract: one list of requests and the expected response of each, reproduced by
three layers (Rust `dispatch`, the real wasm engine in Node, the Tauri core). Equal to the same files means
equal to each other.

## Contents
- `cases.json`: array of `{ name, group, op, request | raw, uninitialized? }`. `group` is the response file
  (`session`, `levels`, `details`, `errors`). `op` is `init`, `queryLevel`, `nodeDetail` or a wrong op.
  `request` is the payload as JSON, `raw` a payload sent as is (malformed JSON). `uninitialized: true` runs with
  no session (wasm: before the first `init`). Cases run in order on the contract model
  (`fixture::contract_model()`, generation 0).
- `session.json`, `levels.json`, `details.json`, `errors.json`: one JSON object per group, case name to
  normalized response (`whosmailing_bridge::normalize_response`: `elapsedUs` and `loadMs` zeroed, `mode` and
  `version` of a `BackendInfo` replaced by `*`, keys sorted, pretty-printed). Case names are sorted, so a diff
  shows one changed case as one changed block. Never edit by hand; they contain the palette colors.

## Entry points
- `../golden.rs`; `UPDATE_GOLDEN=1 cargo test -p whosmailing-bridge --test golden` rewrites them.

## Dependencies
The contract fixture, the bridge, and the palette of `whosmailing-model`.

## Tests / usage
Review the diff of every regenerated file: a change here is a change of the wire contract.
Never regenerate from the demo (its floats are bit-exact only per target).
