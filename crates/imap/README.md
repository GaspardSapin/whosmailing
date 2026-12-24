# whosmailing-imap

## Purpose
The read-only IMAP layer of step 3 (spec `docs/specs/03-auth-imap.md` (working notes, not published) section 6):
implicit TLS on port 993, `AUTHENTICATE XOAUTH2` (and, since spec 09, `AUTHENTICATE PLAIN` in the continuation form for an app password, never `LOGIN`), `LIST "" "*"` with SPECIAL-USE roles read from the attributes (never
from the localized names), `EXAMINE` and its counters. A `ReadOnlySession` has no write method; the read-only rule
(invariant I4) is enforced by four layers: the types (`ReadOnlySession` and `ReadOnlyCommand` have no write variant),
`clippy.toml` (`disallowed-methods`; `src/raw.rs` is the one file allowed to call a forbidden method), the wire guard on
the TLS stream (`WriteGuard`: every outgoing line is checked against the grammar before it reaches the socket) and the
command log of the fake server (`assert_read_only` in every test). It does not know `whosmailing-auth`: the engine hands
it an access token.

Hostile server (invariant I8): every response line, literal and `LIST` is bounded (`ResponseFramer`, `Limits`), every
counter of `EXAMINE` is clamped (`EXISTS` at 50,000,000, `UIDVALIDITY` and `UIDNEXT` at least 1, `HIGHESTMODSEQ` below
2^53), a name that cannot be decoded or holds an invisible character is dropped and counted, the text of a server
response is never copied into an error, and every step runs under a time budget (`Timeout`, never `Corrupt`).

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `Cargo.toml` | manifest | no feature; dev-dependencies: `whosmailing-fake-imap` (the fake Gmail), `whosmailing-net` with `fake-endpoints`, `url` (needed by `Endpoints::fake`), `base64`, `proptest`, `criterion` (the `fetch` bench; already in the workspace) |
| `clippy.toml` | config | `disallowed-methods`: every write or raw `async_imap` method, and since step 4 `Session::{fetch, uid_fetch, search, uid_search}` (the scan has its own FETCH path) (sensitive file: a change needs a security review) |
| `src/` | source | crate source, see its README |
| `benches/` | benchmark | `fetch.rs`: P1 of spec 04 (the FETCH parser, 1M responses in 4 KiB chunks) and the `imap-proto` spike of decision D3 |
| `tests/` | tests | black-box suites against the fake Gmail, the FETCH parser on byte fixtures and the source scan, see its README |

## Entry points
- `ReadOnlySession::{connect, capabilities, list_mailboxes, examine, bytes_received, logout}`; since 2026-12-22 `refresh_view` (a `NOOP` in any mode, so that the session's view of the mailbox is current before an observation: Gmail shows a session the mailbox as of its `EXAMINE` or last `NOOP`; no new line shape, its answer is streamed and dropped, spec 07 5.4); step 4: `uid_fetch_headers` with `UidRange`, `FetchedMessage`, `FetchSummary` (`src/fetch/`, spec 04 section 5: the grammar in `command.rs`, the streaming response reader and parser done and tested on byte fixtures; `uid_fetch_headers` is wired in `session.rs`); step 5 (spec 05 sections 5 and 6): `uid_fetch_changes` (`UID FETCH lo:hi (UID FLAGS X-GM-LABELS) (CHANGEDSINCE n)`, `ChangedMessage`, unordered, repeats allowed) and `uid_search_range` (`UID SEARCH UID lo:hi`, a `Vec<u32>` that is exact or an error), the two new exact lines of invariant I17; step 6 (spec 06 sections 5 and 6): `uid_fetch_structure` (`UID FETCH lo:hi (UID BODYSTRUCTURE)`, `StructuredMessage` with `LeafPart`s or `Unreadable(reason)`), the fourth exact line (invariant I24), parsed by a bounded one-pass walk (invariant I26); a header-read response now needs `RFC822.SIZE` and the header section, so an unsolicited flags update is skipped.
- Spec 09 (app password): `ImapCredentials` (`Xoauth2(Xoauth2)` or `AppPassword { user, password }`), `AuthMechanism`, and every entry point (`ReadOnlySession::connect`, `TrashMoveSession::connect`) takes `&ImapCredentials`. The pre-authentication `CAPABILITY` must hold `AUTH=PLAIN` for an app password (`MissingCapability("AUTH=PLAIN")` before any credential is built); a tagged `NO` or `BAD` to the authentication is `AuthRejected` and its text is never read. The write guard is **bound to the mechanism of the connection** (`WriteGuard::new(policy, mechanism, max_line)`): an OAuth connection refuses `AUTHENTICATE PLAIN`, an app-password connection refuses `AUTHENTICATE XOAUTH2`, a second `AUTHENTICATE` is refused, `LOGIN` is refused on every policy. `src/plain.rs` builds `\0user\0password` in a zeroized buffer and is, with `src/xoauth2.rs`, the only file that calls `Secret::expose`.
- `Xoauth2`, `ConnectOptions` (`Timeouts`, `Limits`), `MailboxList::resolve`, `MailboxInfo`, `MailboxStatus`,
  `SpecialUse`, `Capabilities`, `ImapError::code`.

## Dependencies
- Internal: `whosmailing-net` (`Secret`, `Endpoint`, `NetError`), `whosmailing-headers` (`is_invisible_or_control`, for mailbox names); dev: `whosmailing-fake-imap`.
- External: `async-imap` (0.12.0, tokio runtime), `tokio`, `tokio-rustls`, `rustls`, `zeroize`, `thiserror`; dev: `base64`, `proptest`, `url`. Versions in [`../../DEPENDANCE.md`](../../DEPENDANCE.md), usage in [`../../IMPORT.md`](../../IMPORT.md).
- Used by: `crates/engine`.

## Tests / usage
```sh
cargo test -p whosmailing-imap
cargo clippy -p whosmailing-imap --all-targets --no-deps -- -D warnings   # also enforces clippy.toml
```
Throughput of the framer (spec target 1 GB/s) is asserted by a unit test in release builds only:
`cargo test -p whosmailing-imap --release --lib framer_throughput -- --nocapture`.
