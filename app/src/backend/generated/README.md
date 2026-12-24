# app/src/backend/generated

## Purpose
TypeScript types of the wire DTOs, **generated** from the Rust structs of `crates/bridge` with `ts-rs`
(spec `docs/specs/02-ui.md` (working notes, not published) section 3). One file for all the types.

## Contents
- `bindings.ts`: every wire DTO (`Query`, `LevelResult`, `NodeView`, `NodeDetail`, `BackendInfo`,
  `BackendError`, ...). Every DTO has `#[ts(export, export_to = "bindings.ts")]` and ts-rs merges them into the
  one file, declarations and imports sorted, so the output is deterministic. Never edit it by hand.
  (One file on purpose: one file per type made the folder too large to read.)

## Entry points
- Nothing imports this folder directly: the hand-written barrel [`../types.ts`](../types.ts) re-exports its
  types, and every other module imports `@/backend/types`.

## Dependencies
- Produced by `crates/bridge` (feature `ts`, test `tests/ts_export.rs`).

## Tests / usage
```sh
make types          # regenerate bindings.ts
make types-check    # fail when the committed file differs from what the DTOs export
```
Adding a DTO: give it `#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export, export_to = "bindings.ts"))]`,
add its name to `EXPECTED` in `crates/bridge/tests/ts_export.rs` and to the barrel `../types.ts`.
