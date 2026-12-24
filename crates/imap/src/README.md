# `crates/imap/src`

Source of `whosmailing-imap` (spec `docs/specs/03-auth-imap.md` (working notes, not published) section 6).
Crate-level `deny(clippy::unwrap_used, expect_used, panic, indexing_slicing)` outside tests (invariant I8).

## Contents
| File | Contents |
|---|---|
| `lib.rs` | crate docs, module list, re-exports |
| `session.rs` | `ReadOnlySession`: `connect`, `uid_fetch_headers`, `uid_fetch_changes`, `uid_search_range`, `uid_fetch_structure`, step 7 `uid_fetch_ids` (scan mode; `ensure_raw` switches to it once), `capabilities`, `list_mailboxes` (the `LIST` text comes from `ReadOnlyCommand`, written through the guarded stream, so a tagged `NO` is an error and not an empty list), `examine` (+ the `STATUS (HIGHESTMODSEQ)` fallback), `bytes_received`, `logout`; the one file that names `async_imap::Session` besides `raw.rs`; scripted-peer unit tests |
| `connect.rs` | the connection sequence: DNS, TCP, TLS (`whosmailing_net::server_name`, always validated), greeting, `CAPABILITY` (through the guarded stream: `async_imap::Client` has no pre-authentication `capabilities`), `AUTHENTICATE XOAUTH2`, `CAPABILITY`, `ENABLE CONDSTORE`; `Transport` (TLS stream, or an in-memory pipe in unit tests); every step under its own `Timeouts` |
| `command.rs` | `ReadOnlyCommand` (no write, `SELECT`, `LOGIN` or `CLOSE` variant) and its grammar: `encode` builds the text, `parse` is the allow-list of the `WriteGuard`; the table of refused verbs; step 4: the one `UID FETCH <lo>:<hi> <FETCH_ITEMS>` line, compared byte for byte (invariant I10); step 5 (invariant I17): `UidFetchChanges` (`<lo>:<hi> (UID FLAGS X-GM-LABELS) (CHANGEDSINCE <n>)`, `n` in `1..=2^53 - 1` without sign or leading zero) and `UidSearchRange` (`UID SEARCH UID <lo>:<hi>`, at most 20,000 UIDs), nothing else of `SEARCH`; step 6 (invariant I24): `UidFetchStructure`, `UID FETCH <lo>:<hi> (UID BODYSTRUCTURE)` (constant `STRUCTURE_ITEMS`, compared byte for byte, no second item, no `BODY`, no `RFC822`); step 7 (invariant I35): `UidFetchIds`, the fifth and last read line, `UID FETCH <set> (UID X-GM-MSGID FLAGS)` (constant `IDS_ITEMS`, `<set>` a canonical `UidSet` of at most 500 UIDs); `SELECT` and `UID MOVE` stay in the refused table |
| `wire.rs` | `WriteGuard` (lines buffered to CRLF, allow-list, no literal, SASL lines after `AUTHENTICATE`, poisoning; step 7: `Policy::TrashMove` checks each line with `TrashMoveCommand` and the armed scope, the `SELECT` of the armed `\All` name once and the `UID MOVE` to the armed `\Trash` name only after it), `ResponseFramer` (O(1) state, independent of chunking: line and literal bounds, byte counter, `[READ-ONLY]` marker), `GuardedStream`, `WireHandle` (counters shared with the session), `WireFault` |
| `raw.rs` | the one file with `#[allow(clippy::disallowed_methods)]`: `run_command_and_check_ok(ENABLE_CONDSTORE)`, a constant |
| `xoauth2.rs` | the XOAUTH2 initial response (zeroized, injection-checked) and its `async-imap` authenticator (empty line to the error challenge); one of the files allowed to call `Secret::expose` |
| `plain.rs` | spec 09: the SASL PLAIN response `\0user\0password` (zeroized, printable ASCII only, 512 bytes at most) and its `async-imap` authenticator (the response once, an empty line to any other challenge); the second file allowed to call `Secret::expose` |
| `mailbox/` | `mod.rs`: `SpecialUse`, `MailboxName` (wire form and decoded form), `MailboxInfo`, `MailboxList` (`find_special`, `resolve`, `missing_expected`), `ListBuilder` (bounds, dropped and duplicate names) |
| | `mailbox/modutf7.rs`: modified UTF-7 (RFC 3501 section 5.1.3), strict decoder; the encoder is test support (see [`mailbox/README.md`](mailbox/README.md)) |
| `capability.rs` | `Capabilities` (at most 128 items of 64 bytes, uppercase, sorted) |
| `status.rs` | `MailboxStatus` and the clamps of `EXAMINE` |
| `options.rs` | `Xoauth2`, `Timeouts`, `Limits`, `ConnectOptions` and their defaults |
| `trash/` | step 7: the write path, the only module (with `wire.rs`) that may name `Policy::TrashMove`: `TrashMoveCommand` (the closed grammar), `TrashMoveScope`, `MoveAuthorization`, the bounded readers of the `SELECT` and `UID MOVE` answers (wave 1, tested on byte fixtures); `TrashMoveSession` is a stub that answers `Protocol("not implemented")` until wave 2; see its README |
| `fetch/` | steps 4 to 6: the streaming `UID FETCH` response reader and parser, the changes loop, the `* SEARCH` parser and (step 6) the bounded structure walk with its file-name decoder (tested on byte fixtures), see its README |
| `error.rs` | `ImapError` (+ `code()`; `Throttled` since step 4; step 7: `MoveRefused`, `UidValidityChanged`, `MissingMailbox`, `AmbiguousMailbox`), the mapping of `async-imap` and I/O failures (no server text kept) |
| `testing.rs` | `cfg(test)` only: a scripted IMAP peer on an in-memory pipe for the unit tests of the session |

## Entry points
- `lib.rs`.

## Dependencies
See [`../README.md`](../README.md).

## Tests / usage
Unit tests sit in each file (`cargo test -p whosmailing-imap --lib`).
