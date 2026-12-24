# `crates/fake-imap/src/structure`

## Purpose
The `BODYSTRUCTURE` side of the fake (spec `docs/specs/06-attachments.md` (working notes, not published)
sections 5 and 13): each generated message gets one structure drawn from a recipe, and the generator is its own oracle:
the recipe knows by construction what a correct reader must report (`ExpectedPart`, in the fake's own vocabulary
`ExpectedKind`, never by calling a classifier). The stream is seeded by the message digest and independent of the header
draws, so adding it moved no header.

## Contents
| File | Contents |
|---|---|
| `mod.rs` | `StructureMix`, `ExpectedKind`, `ExpectedPart`, `StructureRecipe`, the D9 size formula (`decoded_bytes`), `build` (the draw of a recipe) |
| `recipes.rs` | the realistic recipes (text, alternative, signed, mixed, related, inline and attached `message/rfc822`, ten name forms, transfer encodings, albums, 255+ attachments, nil everywhere) and their ground truth, by the rules of spec 06 D7 and D8 |
| `poison.rs` | the hostile values: the hostile recipes and the shapes of `StructurePoison`, sized against the client's caps (256 KiB line, 1 MiB literal, 1.25 MiB response, 128 KiB structure, depth 16, 1,024 nodes, 20 digits) |
| `wire.rs` | the tree of parts and the writer of the wire text (quoted strings, literals, `NIL`, token case) |

## Entry points
`structure::build` (called by `mailstore.rs`), `structure::poisoned_value` (called by `imap/structure.rs`).

## Dependencies
`base64` (RFC 2047 names) and the crate's `SplitMix`; no WhosMailing crate.

## Tests / usage
Unit tests per file (`cargo test -p whosmailing-fake-imap --lib structure`); the independent-reader suite is
[`../../tests/attach`](../../tests/attach/README.md).
