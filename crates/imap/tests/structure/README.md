# `crates/imap/tests/structure`

## Purpose
The step-6 suites of the structure reader (spec `docs/specs/06-attachments.md` (working notes, not published) sections
6, 13 and 17, row `imap`) as **one test binary**, `structure`: `main.rs` declares one module per suite. Tests may panic freely.

## Contents
| Module | Covers |
|---|---|
| `structure_parse.rs` | the structure reader on byte fixtures through `fetch_harness`: goldens shaped like Gmail, every chunking giving the same result, proptests over generated trees and arbitrary bytes |
| `structure_hostile.rs` | every poison of spec 06 section 13 as bytes between two good responses: the right `Unreadable` reason, `TooLarge` for what the framer refuses, bounded buffer and scratch |
| `fetch_modes_matrix.rs` | each kind of response through each of the three `FETCH` loops (`fetch`, `changes`, `structure`): accepted by exactly its own loop |
| `fetch_structure_session.rs` | `uid_fetch_structure` against the fake Gmail over real TLS sockets: 3,000 messages in windows against the generator's ground truth, each recipe family, every `StructurePoison` (readable, `Unreadable(reason)`, skipped, or `TooLarge` exactly when `exceeds_framer_caps()`), the 16-level and 1,024-node bounds, a poisoned UID among good ones, an oversized UID mid-window, a cut connection, scan mode (`LIST` and `EXAMINE` refused after the first fetch, headers, structure and changes on one connection), a fetch before `EXAMINE`, throttling, a `Break`, unsolicited lines, the command log (exact line, no body byte) |

## Entry points
`cargo test -p whosmailing-imap --test structure` (one module: `--test structure fetch_structure_session::`).

## Dependencies
The crate's dev-dependencies, `whosmailing-fake-imap` included (only `fetch_structure_session.rs` uses it).

## How to test
As above; a few seconds.

## Known gaps pinned here
- A structure whose UID comes after it and that breaks the grammar is skipped (the row cannot be named); with the UID known an unbalanced one is `Unreadable(Grammar)` (spec 06 D17).
- A literal over its cap is refused by the wire guard under the reader as soon as the chunk that announces it is read, so the
  responses before it in the same chunk may not be delivered (line and response caps deliver them).
