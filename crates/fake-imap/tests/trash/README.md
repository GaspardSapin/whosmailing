# `crates/fake-imap/tests/trash`

## Purpose
The step-7 suites of the fake Gmail (spec `docs/specs/07-trash.md` (working notes, not published) section 12) as **one test
binary**, `trash`: `main.rs` declares one module per suite and includes `tests/common` once. Real TLS sockets on `127.0.0.1`, one fake per
test, offline. Tests may panic freely.

## Contents
| Module | Covers |
|---|---|
| `support.rs` | the fake with the write mode on, a connection that has `SELECT`ed, the ids fetch and its parser, a canonical-set writer written apart from the fake's |
| `moves.rs` | `SELECT` (read-write, counters), the mode switch (`Off` refuses, `OnWithoutMove` has no `MOVE`), the answer of a move (`COPYUID`, shifting `EXPUNGE`, tagged `OK`), Trash UID space and counters, skipped UIDs, replay, every refusal and its record, a move out of Trash, non-canonical sets, a localized Trash, the modseq switch, two connections moving the same set (11 tests) |
| `ids_fetch.rs` | `UID FETCH <set> (UID X-GM-MSGID FLAGS)`: exact answers for All Mail and Trash, `MODSEQ` after CONDSTORE, the log kind and bytes, ten refused shapes failing `assert_read_only`, the 500 UID bound, unexamined and empty mailboxes (5) |
| `views.rs` | one view per session: a plain fetch does not refresh, `NOOP` does and sends the `EXPUNGE` lines, `ViewNewConnectionOnly`, `ViewDelay` (visible for a while, cut at 60 s), the conservation oracle unaffected |
| `faults.rs` | `MoveDropBefore`, `MoveDropAfter`, `MoveNo`, `MoveBad`, `MovePartial`, `MoveThrottled`, `MoveSlow`, `SelectUidValidityChange`, `MoveExtraExpunge`, `MoveBadCopyUid`, `MoveHugeResponse`, each `IdsPoison`, the step 4 faults on the ids fetch, `ExternalDelete` and `ExternalStar`, `ExternalDraft` (and a draft keeps its flag in Trash), `ExternalStarAfterVerify` (one answer later, not on a cut answer) (15) |
| `oracle.rs` | a clean session passes every assertion; `assert_read_only` keeps failing on a write; 21 stray commands, a second `SELECT`, a malformed `SELECT` or `UID MOVE`, an unparsed `SELECT` recorded bounded, `ENABLE` or `STATUS` on a connection that writes, a move elsewhere, of an unconfirmed UID, from Trash, non-canonical, on an examined connection and anything before the confirmation mark each fail `assert_trash_moves_only`; conservation fails on an expunge, a wrong claim or a foreign move; `assert_no_other_write` (13) |
| `hidden.rs` | `FakeAccount::hide_trash`, `Profile::HiddenTrash` and `Profile::HiddenAll`: the hidden mailbox is not listed, `SELECT` or `UID MOVE` find nothing and nothing moves (3) |
| `m1_conservation.rs` | milestone M1: 100,000 messages, a third moved in 67 `UID MOVE`s, checked by an independent reader (windowed `UID SEARCH`, ids fetch, its own sets) and then by the oracle; the two agree (1) |

## Entry points
`cargo test -p whosmailing-fake-imap --test trash`; `cargo test -p whosmailing-fake-imap --test trash m1 -- --nocapture` prints the M1 figures.

## Dependencies
The crate's dev-dependencies; `../common`.

## How to test
As above; about 8 s.
