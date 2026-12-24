# `crates/imap/tests/trash`

## Purpose
The step-7 suites of `whosmailing-imap` (spec `docs/specs/07-trash.md` (working notes, not published) sections 5, 6 and 16,
row `imap`) as **one test binary**, `trash`: `main.rs` declares one module per suite. The first three modules run on byte
fixtures, `trash_move_session.rs` against the fake Gmail. Tests may panic freely.

## Contents
| Module | Covers |
|---|---|
| `uidset.rs` | `UidSet` through the public API (invariant I35): the canonical text of known lists, a range made only of present integers, about 40 refused spellings (`*`, `0`, leading zeros, descending, overlapping, adjacent, `n:n`, 501 UIDs, over 8,192 bytes, controls), the cardinality cap by width and the text cap checked first; proptests: decode(encode(x)) = x, nothing covered outside the list, a list over the cap refused, every single-byte mutation refused or another canonical set, arbitrary text never panics |
| `ids_fetch.rs` | the ids read `UID FETCH <set> (UID X-GM-MSGID FLAGS)` on byte fixtures through `fetch_harness::run_ids`: a Gmail-shaped transcript, every chunking, a repeated UID (the first wins), members only, the acceptance rule item by item (20-digit and saturating ids, `NIL`, repeats, 8 and 9 items, 32 and 33 flags, 64 and 65 byte flags, a mod-sequence, unknown items), every response kind through the ids loop and an ids response through the other loops, `Break`, typed tagged errors, cut and silent answers, bounds before the bytes arrive, hostile nesting, the `2 x len + 1,000` response cap, a full 500-UID answer; proptests: generated answers in any item order and chunking, arbitrary bytes, FETCH-shaped noise |
| `trash_response.rs` | the `SELECT` and `UID MOVE` answers on byte fixtures through `trash_harness` (`UIDVALIDITY` and `EXISTS` limits, `[READ-WRITE]` from the tagged code only, `COPYUID` as a hint ignored unless canonical and complete, the 1,000-line `EXPUNGE` cap and the 256 KiB cap, a disagreement is `Protocol`, every tagged status, no peer text in an error, cut and silent answers, hostile framing) and `MoveAuthorization`; proptests over generated answers and arbitrary bytes in any chunking |

| `trash_move_session.rs` | `TrashMoveSession` and `ReadOnlySession::uid_fetch_ids` against the fake over real TLS (`TrashMoveMode::On`, `OnWithoutMove`, `Off`): arm, select, move, logout with the exact slice moved; 1,300 UIDs in three slices; a replayed slice moves nothing; no `MOVE` capability and a missing or doubled `\Trash` stop before any write; the order of the calls and bad ranges send nothing; `UIDVALIDITY` bound to the plan (stale authorization, `SelectUidValidityChange`); the move faults (`MoveNo`, `MoveBad`, `MoveThrottled` then the same connection again, `MoveDropBefore`, `MoveDropAfter` settled by observation, `MovePartial`, `MoveExtraExpunge`, `MoveBadCopyUid`, `MoveHugeResponse`, `MoveSlow` with a short timeout); the ids read against the generator's ground truth, `ExternalDelete` and `ExternalStar`, every `IdsPoison`, scan-mode rules, `Throttled`. Each trash move test ends with `assert_trash_moves_only`, `assert_conservation`, `assert_no_other_write` and `assert_no_password_login`; the read-only ones with `assert_read_only` |

The guard tables of the two policies (every refused line, any chunking, the byte soup into both guards) and the grammar of
`TrashMoveCommand` are unit tests next to the code (`src/wire.rs`, `src/trash/command.rs`): they reach crate-private
types. `tests/readonly_source_scan.rs` carries the source scans.

## Entry points
`cargo test -p whosmailing-imap --test trash` (one module: `--test trash ids_fetch::`).

## Dependencies
The crate's dev-dependencies (`proptest`); no fake server in wave 1.

## How to test
As above; under a second.

## Known gaps
- A `MoveSlow` timeout test depends on the fake sleeping longer than the client's timeout (300 ms against 3 s).
