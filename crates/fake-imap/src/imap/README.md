# `crates/fake-imap/src/imap`

The IMAP side of the fake: one connection state machine over an established TLS stream.

## Contents
| File | Contents |
|---|---|
| `mod.rs` | `serve`: open-connection count and `BYE Too many`, greeting, read a command, log it before dispatch, apply the faults (`DropAfter`, `Bye`, `Delay`, hostile response shapes), literals (a synchronizing `{n}` gets `+`; over 16 KiB: `BAD [TOOBIG]` and close) |
| `commands.rs` | the handlers: `CAPABILITY NOOP LOGOUT ID NAMESPACE AUTHENTICATE (XOAUTH2, and PLAIN with `app_passwords`) LOGIN LIST STATUS EXAMINE ENABLE` (`EXAMINE` and `STATUS` report the overlay counters and, with the write mode on, the Trash store's; `NoCondstore` is applied here; the capability list drops `MOVE` under `OnWithoutMove`) and the routing of `SELECT` and `UID MOVE` to `trash_move.rs` when the write mode is on; every other known verb is `NO [CANNOT] not implemented` after login |
| `fetch.rs` | `UID FETCH` of the scan (spec 04 section 12) and the shared helpers of the three scan-mode commands: sequence set, the exact scan item list (anything else `NO [CANNOT]` and logged), the Gmail response with `MODSEQ` after CONDSTORE, the fetch faults (throttle, drop mid literal, slow link, poison UIDs, unsolicited updates), the answer prologue and epilogue, per-message modseq |
| `changes.rs` | `UID FETCH lo:hi (UID FLAGS X-GM-LABELS) (CHANGEDSINCE n)` of the sync (spec 05 section 12): the messages of the window above `n`, ascending, `MODSEQ` on each, implicit CONDSTORE, `PoisonChanges`, `NoCondstore` refusal |
| `search.rs` | `UID SEARCH UID lo:hi` (and bare `SEARCH`, always refused and logged): the one exact criterion, one ascending `* SEARCH` line, `PoisonSearch`, unsolicited updates |
| `structure.rs` | `UID FETCH lo:hi (UID BODYSTRUCTURE)` of the attachments pass (spec 06 section 13): the exact line, the generated structure per UID, `PoisonStructure` and `PoisonStructureUid`, the step 4 faults |
| `view.rs` | the per-session view of a scan mailbox in trash move mode (`open_view`, `seen`, `refresh_view`, `NOOP` with its `EXPUNGE` lines; spec 07 5.4) |
| `ids.rs` | `UID FETCH <set> (UID X-GM-MSGID FLAGS)` of the Trash move (spec 07 sections 5.1 and 12): the exact line over a canonical set of at most 500 UIDs, All Mail and Trash served, `IdsPoison`, the step 4 faults, the `ExternalDelete`, `ExternalStar`, `ExternalDraft` mutations and `ExternalStarAfterVerify` (after the first complete answer that lists the UID) |
| `trash_move.rs` | `SELECT` (read-write) and `UID MOVE <set> "<dest>"` from `\All` to `\Trash` (spec 07 section 12): `COPYUID`, shifting `EXPUNGE` lines, the move and the Trash append as one step, refusals, the move faults, the `MoveRecord`s; only when the write mode is on |
| `uidset.rs` | the canonical UID set (ascending, disjoint, not adjacent, no `*`, at most 500 UIDs and 8,192 bytes), its expansion and its writer |
| `parser.rs` | the tokenizer: tags, atoms (with `[...]` sections), quoted strings, literals, lists; every bound explicit, no indexing |
| `lines.rs` | the bounded line reader: over-long lines are discarded without being stored, never more than 1 MiB of one line |
| `response.rs` | serializers: `CAPABILITY` words, `LIST` lines, `EXAMINE` and `SELECT` lines, `STATUS` |

## Entry points
- `serve` (called by `server.rs` for every accepted IMAP connection).

## Dependencies
Parent crate only, see [`../../README.md`](../../README.md).

## Tests / usage
Unit tests per file; the protocol, conformance and hostile-client suites are in [`../../tests`](../../tests/README.md).
