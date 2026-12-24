# display (bridge)

Purpose: the way from the model to what the page shows. Private to the crate; nothing here is part of the wire contract.

| File | Content |
|------|---------|
| `mod.rs` | declares the two modules; `lib.rs` re-imports them as `crate::convert` and `crate::enrich` |
| `convert.rs` | DTO <-> model conversions (crate-private) |
| `enrich.rs` | host kind, suspicious host, impersonation, Unicode display label, sanitizing of a node (crate-private); a host stored in Unicode is shown in its ASCII form; names are clipped to 1,024 chars and hosts over 1,024 bytes are flagged before any analysis |

Dependencies: `whosmailing-model`, `whosmailing-headers`, the DTOs and `text` of the crate. Test: `cargo test -p whosmailing-bridge`.
