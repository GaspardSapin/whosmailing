# `crates/imap/src/trash`

The write path of step 7 (spec `docs/specs/07-trash.md` (working notes, not published) sections 5 and 6): the one
module of `whosmailing-imap` (with the guard in `wire.rs`) that may name `Policy::TrashMove`. Nothing else in the project can
send a write line.

**State.** Done. Wave 1 (byte fixtures): the closed grammar, the armed scope, the guard branch (in `wire.rs`),
`MoveAuthorization` and the readers of the `SELECT` and `UID MOVE` answers. Wave 2: `TrashMoveSession` (connect, `arm`,
`select_all`, `uid_move_to_trash`, `logout`), tested end to end against the fake Gmail with its oracle
(`tests/trash/trash_move_session.rs`). It wraps one `ReadOnlySession` built with the trash move guard (no `ENABLE` is
sent) and reuses its `LIST`, its raw mode and its tag counter through three crate-private methods (`wire`,
`run_select_line`, `run_move_line`); the inner session is private, so none of its read methods is reachable from
`TrashMoveSession`, and the guard under the stream releases only the closed grammar anyway.

## The grammar (after the tag), the whole list
| Line | Variant | Accepted when |
|---|---|---|
| `CAPABILITY`, `NOOP`, `LOGOUT`, `AUTHENTICATE XOAUTH2` (and its SASL lines), `LIST "" "*"` | `Shared` | always |
| `SELECT "<name>"` | `SelectAll` | the scope is armed, `<name>` is the armed `\All` wire name, no `SELECT` was released before on this connection |
| `UID MOVE <set> "<name>"` | `UidMove` | the scope is armed, a `SELECT` was released, `<set>` is a canonical `UidSet` of at most 500 UIDs, `<name>` is the armed `\Trash` wire name |

Everything else is refused with a static reason and poisons the stream: every `UID FETCH` and `UID SEARCH`, `EXAMINE`,
`STATUS`, `ENABLE`, `STORE`, `COPY`, `EXPUNGE`, `UID EXPUNGE`, `CLOSE`, `UNSELECT`, `CREATE`, `DELETE`, `RENAME`, `APPEND`, `IDLE`,
bare `MOVE`, `LOGIN`, any literal, NUL, bare CR or LF, a lower-case `SELECT` or `UID MOVE`, a name that is not the armed one
(compared exactly, after unescaping), a second `SELECT`, a `UID MOVE` before `SELECT`.

## Contents
| File | Contents |
|---|---|
| `mod.rs` | module list, constants (`MAX_EXPUNGE_LINES` 1,000, `MOVE_TIMEOUT` 120 s) |
| `command.rs` | `TrashMoveCommand { Shared(ReadOnlyCommand), SelectAll, UidMove }`, `encode` (the only producer of the two write lines, invariant I34) and `parse` (syntax only: the guard compares the names with the scope) |
| `scope.rs` | `TrashTargets` (the armed roles) and `TrashMoveScope` (the two armed wire names: the unique selectable `\All` and the unique selectable `\Trash` of one `LIST`, distinct, printable ASCII), `ScopeCell` (`Arc<OnceLock>`, filled once through the guard's handle) |
| `authorization.rs` | `MoveAuthorization` (private fields, one constructor: ascending, non-zero UIDs, at most `MAX_AUTHORIZED_UIDS` = 100,000, a non-zero `UIDVALIDITY`; `new` is called only by `engine/src/trash/mover.rs`, invariant I36) and `set_for(range)`, the only way a command's `UidSet` is built (a slice of at most 500 authorized UIDs) |
| `response.rs` | `SelectedAll`, `MoveOutcome`, `CopyUid`; `SelectAnswer` and `MoveAnswer` (accumulators over whole framed responses) and `read_select` / `read_move` (drivers over the bounded `FetchReader::answer`): `UIDVALIDITY` at least 1 and `EXISTS` at most 50,000,000, `[READ-WRITE]` from the tagged code only, at most 256 KiB of answer, at most 1,000 `EXPUNGE` lines (`Protocol`), one `COPYUID` of at most 8 KiB whose two sets are canonical and of equal size (anything else, or a second `COPYUID`, is ignored: `copyuid: None`), more `EXPUNGE` lines than UIDs sent or a `COPYUID` source outside the set sent is `Protocol`; nothing decides the fate of a message (D8), no server text is kept |
| `harness.rs` | `whosmailing_imap::trash_harness` (hidden from the docs): an in-memory transcript of a `SELECT` or `UID MOVE` answer in chunks of any size through the same readers (`run_select`, `run_move`); it has no way to send anything |
| `session.rs` | `TrashMoveSession`: `connect` (trash move guard, no `ENABLE`), `capabilities`, `arm` (`MOVE` capability first, then `LIST`, then the scope into the guard), `select_all` (once; `[READ-WRITE]` recorded), `uid_move_to_trash` (nothing is sent when the `UIDVALIDITY` of the authorization differs from the `SELECT`'s, when the mailbox is not read-write, or for a bad range; the set is built by `MoveAuthorization::set_for`), `bytes_received`, `logout`; no method takes a command string, no `fetch`, no `examine` |

## Entry points
`TrashMoveSession` and `MoveAuthorization`, re-exported from `lib.rs`.

## Rules
- `Policy::TrashMove`, `TrashMoveCommand`, `TrashMoveScope` and `UidMove` are named only here and in `wire.rs`;
  `TrashMoveSession` and `MoveAuthorization::new` in non-test code only here and in the engine's `mover.rs`
  (`make check-net`, check 7; `tests/readonly_source_scan.rs` checks the in-crate half).
- No `#[allow(clippy::disallowed_methods)]` in this folder and no `async_imap`: the commands are written through the guarded
  stream.
- The sources deny `unwrap`, `expect`, `panic` and indexing (crate-level lint); no text from the server is kept.

## Dependencies
`whosmailing-net`, the crate's own `wire`, `command`, `capability`, `fetch` (`FetchReader`, `UidSet`) and `status` modules.

## Tests / usage
Unit tests next to the code (`command.rs`: every refused line, round trips, proptests; `scope.rs`; `authorization.rs`;
`response.rs`) and the guard tables in `wire.rs`; black-box: `tests/trash/trash_response.rs`, `tests/readonly_source_scan.rs`.
`tests/trash/trash_move_session.rs` runs the session against the fake (`FakeConfig::trash`) and ends every test with the
fake's oracle.
