# `crates/fake-imap/src`

Source of `whosmailing-fake-imap` (spec `docs/specs/03-auth-imap.md` (working notes, not published) section 11).
Crate-level `deny(clippy::unwrap_used, expect_used, panic, indexing_slicing)` outside tests (invariant I8);
the `assert_*` helpers use `assert!`, which is their purpose. Mutexes are never held across an `.await`.

## Contents
| File | Contents |
|---|---|
| `lib.rs` | crate docs, re-exports |
| `config.rs` | `FakeConfig`, `FakeAccount`, `FakeMailbox` (with its optional scan layout), `Profile`, `Locale`, `Consent`, `TrashMoveMode` (step 7 write switch), `FAKE_APP_PASSWORD`, `Fault` (step 3, the scan faults and the `Move*`, `SelectUidValidityChange`, `IdsPoison`, `External*` faults of step 7), `PoisonKind`, `StructurePoison` (step 6), `IdsPoison`, `TokenFault`, `GreetingFault` |
| `structure/` | step 6: `StructureMix`, `ExpectedKind`, `ExpectedPart`, `StructureRecipe`, the recipes and their ground truth, the hostile values, the wire writer; see its README |
| `layout.rs` | the scan layout: `MessageLayout`, `MessageMix`, `GenMode`, `UidSet` (bitmap + rank table, Knuth algorithm S, in-place edits), `ScanMailbox` (generated set, Fast pool, the overlay snapshot, digest, and `move_out` for the Trash move's atomic removal) |
| `mutate.rs` | step 5: `Mutation`, `MutationPlan`, `MutationReport`, `FakeError`, `MailboxCounters`, `MailboxChanges`, and the crate-private `Overlay` (touched messages, current UID set, `UIDNEXT`, `UIDVALIDITY`, `HIGHESTMODSEQ`), the atomic `apply` and the seeded `plan_ops` |
| `trash/` | step 7: `mailbox.rs` (`TrashStore`, `TrashedMessage`) and `oracle.rs` (`Snapshot`, the conservation and no-other-write checks), see its README |
| `server.rs` | `FakeGmail` (start, accept loops with a connection cap, shutdown), `ConnectionInfo` |
| `state.rs` | `Shared`: what the handlers share (accounts, token book, behavior, logs) |
| `tls.rs` | `rcgen` CA and server certificate at every start, rustls acceptors (IMAP: no ALPN; HTTPS: `http/1.1`) |
| `http.rs` | bounded HTTP/1.1 request parser and response writer (one request per connection) |
| `oauth.rs` | the fake authorize, token and revoke endpoints |
| `tokens.rs` | `TokenBook`: codes (single use, PKCE), refresh and access tokens, sentinels, revocation |
| `faults.rs` | `Behavior`: the injected faults, token lifetime and consent as seen at run time, with the fault constants; `plan_fetch` (one counter for every scan-mode command: throttle window, mid-fetch drops, slow link, poisons, unsolicited updates, search and changes poisons, the ids poison) and `examine_overrides` (`ExistsLie`, `UidValidityChange`), `no_condstore`; step 7: `plan_move` (the n-th `UID MOVE`), the one-shot `SELECT` validity change and external mutations |
| `log.rs` | `CommandLog`, `LoggedCommand`, `CommandClass`, `LoggedRequest`, `FetchRecord` (+ `FetchKind`), `SearchRecord`, `FetchStatus`, classification and sanitizing, `assert_read_only` / `assert_ranges_disjoint`; step 7: `MoveRecord`, `SelectRecord`, `MoveAnswer`, `LogMark`, `TrashAllowed`, `assert_trash_moves_only` |
| `mailstore.rs` | Gmail mailbox sets by locale and profile, modified UTF-7 encoder, `LIST` wildcard matcher, the message generator (`generate_with`: sent, unread, labels, hostile mix, ground truth) and the date and label writers |
| `imap/` | the IMAP connection state machine, see its README |
| `bin/` | the `fake-gmail` binary, see its README |

## Entry points
- `lib.rs`, `bin/fake_gmail.rs`.

## Dependencies
See [`../README.md`](../README.md).

## Tests / usage
Unit tests sit in each file (`cargo test -p whosmailing-fake-imap --lib`); the black-box suites are in [`../tests`](../tests/README.md).
