# whosmailing-fake-imap

## Purpose
A fake Gmail for offline tests (spec `docs/specs/03-auth-imap.md` (working notes, not published) section 11):
an IMAP server over TLS speaking the Gmail dialect (XOAUTH2, SPECIAL-USE, localized folder names, `EXAMINE`),
the fake OAuth endpoints (authorize with PKCE checks, token, revoke), a command log that proves a client stayed
read-only (`assert_read_only`) and fault injection for hostile-server tests. It is a library and a binary,
`fake-gmail`, for manual runs (`make fake-gmail`). A fresh test CA and server certificate are generated at
every start (`rcgen`): no key is ever committed, and the CA private key never leaves the process (only the CA
certificate, PEM, is published). Both listeners bind `127.0.0.1` on ephemeral ports.

It depends on **no other WhosMailing crate**, so it can be a dev-dependency of `auth`, `imap`, `engine`, `cli` and
the shell without a cycle. It must never be a normal dependency of the release CLI or shell (`make check-net`).

It covers step 3 (TLS, OAuth, the IMAP set, the command log, faults and hostile modes) and step 4 (spec
`docs/specs/04-scan.md` section 12): a **scan layout** that makes a mailbox hold up to
millions of deterministic generated messages, the exact `UID FETCH` of the scan, the faults of a hostile or
overloaded Gmail, and a log that proves the client stayed read-only. Step 5 (spec
`docs/specs/05-sync.md` section 12) adds a **mutation overlay** (new messages,
flag and label changes, deletions, a new `UIDVALIDITY`, a moving `HIGHESTMODSEQ`), the two new read-only
commands (`UID FETCH ... (CHANGEDSINCE n)` and `UID SEARCH UID lo:hi`), their faults and the matching oracle.
Step 6 (spec `docs/specs/06-attachments.md` section 13) adds the third scan-mode
line, `UID FETCH lo:hi (UID BODYSTRUCTURE)`, served from **seeded structure recipes** (text, alternative, mixed with
attachments named in ten forms, inline images, signatures, forwarded and attached messages, albums, 255+ attachments,
hostile shapes), each with its **ground truth** written by the generator itself (`GeneratedMessage::expected_parts`,
`expected_unreadable`), `Fault::PoisonStructure` / `PoisonStructureUid`, `structure_bytes()` and `assert_no_body_bytes()`.

## Contents
| Entry | Type | Purpose |
|-------|------|---------|
| `Cargo.toml` | manifest | library `whosmailing_fake_imap`, binary `fake-gmail`; no WhosMailing dependency; dev-dependency `async-imap` (conformance tests) |
| `src/` | source | crate source, see its README (`layout.rs`: the scan layout; `mutate.rs`: the overlay; `imap/fetch.rs`, `imap/changes.rs`, `imap/search.rs`: the three scan-mode commands) |
| `tests/` | tests | black-box suites over real TLS sockets, see its README |

## Entry points
```rust
let fake = FakeGmail::start(FakeConfig::default().locale(Locale::Fr)
        .account(FakeAccount::with_profile("a@gmail.com", Locale::Fr, Profile::Standard))).await?;
let info = fake.connection_info();        // ConnectionInfo: imap_host/port, oauth_base_url, ca_pem, client id/secret, accounts
fake.write_connection_file(&path)?;       // the same, as JSON (camelCase), public data only
let token = fake.issue_access_token("a@gmail.com");   // IMAP tests that skip OAuth
fake.assert_read_only(); fake.assert_no_password_login();
fake.shutdown().await;
```
- `FakeGmail`: `start`, `connection_info`, `write_connection_file`, `issue_access_token`, `issue_refresh_token`,
  `revoke_grants`, `expire_access_tokens`, `commands`, `commands_with_verb`, `http_requests`, `imap_connections`,
  `assert_read_only`, `assert_no_password_login`, `set_faults`, `set_consent`, `shutdown` (dropping the handle also stops everything).
- `ConnectionInfo`: fields plus `auth_url()`, `token_url()`, `revocation_url()`, `ca_der()`. The OAuth endpoints are
  `GET {oauth_base_url}/o/oauth2/v2/auth`, `POST {oauth_base_url}/token`, `POST {oauth_base_url}/revoke`
  (constants `AUTH_PATH`, `TOKEN_PATH`, `REVOKE_PATH`).
- `FakeConfig` (fields and builder methods): `accounts` (empty means one account, `a@gmail.com`), `locale`
  (`En`, `Fr`), `consent` (`Approve`, `Deny`, `WrongState`, `NeverRedirect`), `consent_account` (the account the
  simulated user picks at the consent screen; default: the `login_hint` account, else the first), `access_token_ttl`,
  `client_id`, `client_secret`, `seed`, `fixed_access_token` / `fixed_refresh_token` (sentinels such as
  `ya29.SENTINEL_ACCESS`, `1//SENTINEL_REFRESH`; the client secret is `client_secret`), `examine_reports_modseq`, `expunge_bumps_modseq` (step 5, default `false`).
- Accounts and mailboxes: `FakeAccount::{new, with_profile, with_mailboxes}`, `FakeMailbox::{new, with_attributes,
  with_messages, with_uid_validity, with_uid_next, with_highest_modseq, with_wire_name}` (every counter is a plain
  field, so a hostile value is one assignment), `Profile::{Standard, HiddenAll, HiddenTrash, Nested, Many(n)}`, `FakeAccount::hide_trash`,
  `gmail_mailboxes(locale, profile)`, `generate_message(seed, mailbox, uid)` and `generate_with(seed, key, mix, uid)`
  (the generator behind the scan layout), `FakeMailbox::{with_scan_layout, with_scan_mailbox}`, the public field
  `FakeMailbox.scan`, `FakeAccount::{with_scan_layout, with_scan_mailbox}`.
- Faults (`Fault`, replaced as a whole by `set_faults`, `Vec::new()` clears): `Delay(ms)` (greeting, IMAP and HTTP
  answers), `DropAfter(n)` (close on a connection's command number n+1 without answering), `Bye` (next command, once),
  `AuthFailures(n)`, `TokenExpiresAfter(d)`, `OversizeLine` (1 MiB before every answer), `OversizeLiteral` (a 1 GiB
  announcement), `EndlessLine` (a line without end, 64 MiB at most), `Truncate` (half of the answer, then close),
  `SlowLoris` (one byte per 100 ms), `Greeting(Bye | Preauth | Garbage)`, `Token(Redirect | HugeBody | MalformedJson
  | SlowBody | ErrorEchoesSecret | OmitRefreshToken | OmitScope | WrongScope | OmitExpiresIn)`. Response faults hit every
  answer after the greeting: set them after the handshake to hit one command.
- Log: `LoggedCommand { conn, tag, verb, line, class }`, `CommandClass { Read, Auth, Write, SetsSeen, Unknown }`
  (spec 03 section 11.3; the log is written at parse time, before dispatch; bounded to 100,000 entries and 4 KiB per
  line, and a full log still keeps every non-read-only command), `LoggedRequest { method, path, status, params, values }`
  (parameter names of the whitelist, values only of public parameters, never `code`, `token`, `refresh_token`,
  `client_secret`, `code_verifier`, `state`).
- `fake-gmail [--out FILE] [--locale en|fr] [--account EMAIL]... [--profile NAME] [--consent NAME] [--seed N]
  [--messages N ...] [--max-connections C]` (`make fake-gmail`), see `src/bin/README.md`.

## The scan fake (step 4)
```rust
// 20,000 messages with sparse UIDs among 29,999 , seed 7.
let layout = MessageLayout::new(20_000, 30_000).seed(7);          // MessageLayout { exists, uid_next, seed, mix, gen_mode }
let account = FakeAccount::new("a@gmail.com").with_scan_layout(layout);   // fills the \All mailbox ("[Gmail]/All Mail" in En)
let fake = FakeGmail::start(FakeConfig::default().account(account)).await?;
// ... run the scan ...
fake.assert_read_only(); fake.assert_no_password_login(); fake.assert_ranges_disjoint();
let truth = fake.message("[Gmail]/All Mail", uid);                // Option<GeneratedMessage>: the ground truth
```
- **Layout.** `MessageLayout::new(exists, uid_next)` + `.seed(u64)`, `.mix(MessageMix)`, `.gen_mode(GenMode)`;
  `normalized()` clamps (`uid_next` in `1..=MAX_UID_NEXT` = 20,000,001, `exists < uid_next`, percentages at most 100);
  `build() -> ScanMailbox`. The `exists` UIDs are drawn from `1..uid_next` by selection sampling (Knuth algorithm S)
  over a seeded splitmix64 stream and stored as a bitmap plus a per-word rank table (`UidSet`), so a range and the
  sequence number of each UID cost O(range / 64 + hits). Same seed, same set. Spec 04 names the last field `gen`, a
  reserved word in edition 2024: it is `gen_mode`.
- **Mix.** `MessageMix { sent_percent: 10, unread_percent: 10, hostile_percent: 2, max_labels: 3 }` (the default).
  Sent mail carries `\Sent` (the party is the first `To`), is always seen, and has no `\Inbox`; received mail is
  unread for `unread_percent`; a few messages are `\Flagged` (+ `\Starred`), `\Answered`, `\Draft`
  (+ `\Draft`, party = `From`), `\Important`; up to `max_labels` user labels from a pool with accents, `&`, CJK, an
  emoji, nesting and a space, written in modified UTF-7 (atom, or quoted when needed). `INTERNALDATE` in one of six
  zones (the day is space padded for odd UIDs), `Date` header up to 2 h before it, `X-GM-MSGID` unique per UID,
  `X-GM-THRID` shared by four UIDs, `RFC822.SIZE` 800 B to 2 MB (always at least the header).
- **Hostile messages** (`hostile_percent`, `HostileKind::ALL`): `Rfc2047` (B and Q encoded display name), `HugeTo`
  (a 64 KiB `To`, folded), `BadUtf8` (bytes `FF FE` in the display name), `Ipv6Host` (`user@[IPv6:2001:db8::n]`),
  `Bidi` (U+202E, U+202C, U+2067, U+2069 in the name), `NoParty` (no `From`, or no `To` on sent mail), `NoDate`.
- **Ground truth.** `GeneratedMessage { uid, flags, labels, gm_msgid, gm_thrid, size, internal_date (UTC secs),
  zone_minutes, header, expected_party, expected_registrable, hostile }` and the methods `is_sent()`, `is_unread()`,
  `utc_day()`. `expected_party` is the lowercase address the database must hold (the first `To` address of sent mail,
  else the first `From`); an `[IPv6:...]` host is the sentinel `[ipv6]` of the headers crate; `None` when the header is
  missing. `expected_registrable` assumes the Public Suffix List treats `.test` by its default rule (last two labels).
- **`GenMode`.** `Rich` (default): every message derived from a SHA-256 of seed, key and UID, with the whole mix.
  `Fast`: a pool of 8,192 prebuilt messages reused by `uid % 8192` (own `X-GM-MSGID`), no hostile message: the cheap
  mode of the 1,000,000 message bench. At 1,000,000 messages (1,500,001 UIDs) the layout builds in 0.07 s (Rich) or
  0.18 s (Fast, debug build) and holds 0.3 MB (Rich) or 3.3 MB (Fast).
- **`UID FETCH`** (`src/imap/fetch.rs`): only on an `EXAMINE`d connection (`BAD` otherwise, as Gmail); the sequence set
  (`lo:hi`, lists, `*`, reversed ranges) is merged and served in ascending order; the item list must be **byte for
  byte** `(UID RFC822.SIZE INTERNALDATE FLAGS X-GM-LABELS X-GM-MSGID X-GM-THRID BODY.PEEK[HEADER.FIELDS (FROM TO DATE)])`,
  anything else (other items, other order, lowercase, `BODY[`, `RFC822`, `BODYSTRUCTURE`, a missing item) is answered
  **`NO [CANNOT]`** (a set that does not parse is `BAD`), logged with `items_exact: false`, and fails `assert_read_only`. The answer is Gmail's:
  `* <seq> FETCH (UID u RFC822.SIZE n INTERNALDATE "..." FLAGS (...) X-GM-LABELS (...) X-GM-MSGID m X-GM-THRID t [MODSEQ (k)]
  BODY[HEADER.FIELDS (FROM TO DATE)] {len}` + header + `)`, then `<tag> OK Success`; the section is echoed without
  `.PEEK`, `MODSEQ` appears after `ENABLE CONDSTORE` (or `EXAMINE ... (CONDSTORE)`). A mailbox without a layout answers
  `OK` with nothing.
- **Faults** (`set_faults`, all active until replaced; counters restart at each `set_faults`):
  `Throttled { after_fetches, count }` (FETCH commands numbered `after_fetches ..` over all connections get
  `NO [THROTTLED] Account exceeded command or bandwidth limits. (Failure)`, the connection stays open),
  `ByeTooMany { over }` (a connection that makes more than `over` open is answered `* BYE Too many simultaneous
  connections.` instead of the greeting and does not count), `DropMidFetch { after_messages, times }` (the next `times`
  commands that would send more than `after_messages` messages send that many, then half of the next one inside its
  header literal, and close), `UidValidityChange { after_examines, new_value }` and `ExistsLie { reported }` (what
  `EXAMINE` of a scan mailbox reports; the messages served are unchanged), `SlowLink { bytes_per_sec }`,
  `FetchDelay(ms)` (before the first byte of a FETCH answer; the generic `Delay` and the response shapes of step 3
  also apply to FETCH), `PoisonUid { uid, kind: PoisonKind }` with `OversizeLiteral` (2 GiB announced, 64 KiB sent,
  close), `Garbage` (a line that is not IMAP), `DuplicateUid`, `OutOfRangeUid` (a stray response with UID `hi + 1`
  first), `BadNumber` (`RFC822.SIZE 4x2`), `UnknownItem` (an item nested 7 lists deep: a tolerant client still accepts
  the message).
- **Log and assertions.** `fetch_log() -> Vec<FetchRecord>` (`FetchRecord { conn, tag, lo, hi, items_exact, kind, sets_seen,
  messages_sent, bytes, status: FetchStatus }`, `FetchStatus` = `Completed | Throttled | Refused | Interrupted`; a record is
  complete before the tagged line leaves), `max_concurrent_connections()`, `bytes_sent()`, `message(mailbox, uid)`,
  `existing_uids(mailbox)`, `scan_mailbox(mailbox) -> Option<Arc<ScanMailbox>>`, `mailbox_digest(mailbox) -> Option<u64>`
  (FNV over every UID, flag and label: unchanged after any scan), `assert_ranges_disjoint()` (no two exact FETCHes
  overlap: a clean run fetches every range once), `assert_read_only()` (now also fails on a FETCH whose item list is not
  exactly the scan line or the changes line and on any item that sets `\Seen`; only FETCH and SEARCH commands on an
  `EXAMINE`d connection are judged, so the step-3 oracle suites keep their meaning). `mailbox` is the decoded name
  (`[Gmail]/All Mail`). Since step 5 the layout helpers (`message`, `existing_uids`, `mailbox_digest`) describe the
  mailbox **now**, mutations included.
- **Binary flags** (`fake-gmail`; `make fake-gmail` passes `--out target/fake-gmail.json` and appends `ARGS`, e.g.
  `make fake-gmail ARGS="--messages 1000000 --fast"`): `--messages N` (fills the `\All` mailbox of every account), `--uid-next M`
  (default `N + N/2 + 1`, must exceed `N`), `--seed S`, `--fast`, `--sent-percent P`, `--unread-percent P`,
  `--hostile-percent P`, `--max-labels N`, `--max-connections C` (`ByeTooMany`), and for step 5 `--mutate PLAN`
  (`seed=7,flag_bp=100,label_bp=50,delete_bp=100,append=10000,uidvalidity=9`, applied to All Mail before the first client)
  and `--expunge-bumps-modseq`. The 1,000,000 message bench:
  `fake-gmail --out F --messages 1000000 --fast --max-connections 15`; the sync bench starts it twice with the same
  `--messages --uid-next --seed`, first as is, then with `--mutate`.

## The sync fake (step 5)
```rust
// A mailbox, a mutation, then what a sync must find.
let fake = FakeGmail::start(FakeConfig::default()
    .account(FakeAccount::new("a@gmail.com").with_scan_layout(MessageLayout::new(1000, 1600).seed(11)))).await?;
let before = fake.mailbox_digest("[Gmail]/All Mail");
let report = fake.mutate("a@gmail.com", "[Gmail]/All Mail", &[
    Mutation::MarkSeen(14), Mutation::AddLabel(15, "Plan A".into()), Mutation::Delete(28), Mutation::Append(10),
])?;                                                       // atomic: all or none; MutationReport { flagged, relabeled, deleted, appended, highest_modseq }
let truth = fake.messages("[Gmail]/All Mail");             // the expected database: every message as it is now
let counters = fake.mailbox_counters("[Gmail]/All Mail");  // exists, uid_next, uid_validity, highest_modseq
let changes = fake.mailbox_changes("[Gmail]/All Mail");    // touched, appended, deleted, uid_validity
// ... run the sync ...
fake.assert_read_only();
```
- **Overlay** (`src/mutate.rs`, `ScanMailbox`): the generated mailbox never changes; an immutable snapshot of what
  differs sits on top (current UID set rebuilt after a delete or append, `UIDNEXT`, `UIDVALIDITY`, `HIGHESTMODSEQ`, a
  sparse map of touched messages, the appended and deleted UIDs). A batch is applied to a copy and swapped in, so a
  failed batch changes nothing and a running command answers from one consistent state. `ScanMailbox::{exists,
  uid_next, uids, message, current_message, digest, changes}` describe the mailbox now; `layout()` is the generated
  base. Mailboxes that share one `Arc<ScanMailbox>` (the binary shares it between accounts) share the changes.
- **`Mutation`**: `MarkSeen`, `MarkUnseen`, `SetFlagged` (also the `\Starred` label), `SetDraft` (`\Draft` in FLAGS and the `\Draft` label, as the generator pairs them; step 7, S7-8), `AddLabel`, `RemoveLabel`,
  `Delete` (the UID is gone for good, later sequence numbers shift), `Append(n)` (UIDs from `UIDNEXT` with seeded gaps of
  0 or 1, so they stay sparse; messages from the generator), `NewUidValidity`, `SetHighestModseq` (the reset path).
  An operation that changes nothing (marking a read message read) changes no modseq and is not counted.
  Errors (`FakeError`): `UnknownAccount`, `UnknownMailbox`, `NoScanLayout`, `UnknownUid(u)`, `UidSpaceExhausted`,
  `InvalidCounter`, `InvalidLabel`, `InvalidPlan(why)`.
- **Modseq**: each change but a delete moves the mailbox `HIGHESTMODSEQ` up by one and stamps the message with it. A
  delete moves it only with `FakeConfig::expunge_bumps_modseq` (default off: real Gmail may not, and the sync's count
  gate is for that). An untouched message keeps the deterministic step-4 modseq, at most the `HIGHESTMODSEQ` the
  mailbox had before its first mutation. `EXAMINE` and `STATUS` report the overlay values (faults still apply on top).
- **`MutationPlan`** (`seed`, `flag_bp`, `label_bp`, `delete_bp`, `append`, `new_uidvalidity`; basis points = 1/10,000 of
  the messages; `FromStr` for `seed=7,flag_bp=100,...`): disjoint sets chosen by a seeded partial shuffle of the
  existing UIDs, so two processes with the same layout and plan agree. `flag_bp` toggles the read state (one in four
  stars or unstars), `label_bp` adds one of four `Plan A`..`Plan D` labels. At 1,000,000 messages (Fast) a plan of
  1 % + 1 % + 1 % + 10,000 appends takes about 0.2 s and about 4 MB (a debug build).
- **`UID FETCH lo:hi (UID FLAGS X-GM-LABELS) (CHANGEDSINCE n)`** (`imap/changes.rs`): byte for byte, `lo:hi` canonical
  and at most 100,000 UIDs, `n` canonical in `1..=2^53-1`. Answers `* seq FETCH (UID u FLAGS (..) X-GM-LABELS (..)
  MODSEQ (m))` in ascending UID order for the messages of the window with a modseq above `n`, enables CONDSTORE on the
  connection (RFC 7162), `OK Success`. Anything else is `NO [CANNOT]`, logged `items_exact: false`.
- **`UID SEARCH UID lo:hi`** (`imap/search.rs`): byte for byte, at most 20,000 UIDs. One `* SEARCH <uid>...` line
  (`* SEARCH` when empty), ascending, then `OK Success`. Any other criterion (`ALL`, `NOT`, `RETURN`, `CHARSET`...) and a
  bare `SEARCH` are `NO [CANNOT]` with `criteria_exact: false`. Only an `EXAMINE`d connection is served and judged
  (an unexamined `UID SEARCH ALL` stays unjudged, as the step-3 oracle suite pins).
- **New faults**: `NoCondstore` (capability without `CONDSTORE`, no `HIGHESTMODSEQ`, `[NOMODSEQ]`, `ENABLE CONDSTORE` enables
  nothing, `CHANGEDSINCE` is `BAD`), `PoisonSearch(SearchPoison)` (`Empty`, `Truncated` = first half, `Unsorted`,
  `Duplicate`, `OutOfRange`, `Garbage`, `TooMany` = five `* SEARCH` lines, `SplitLine` = correct answer written byte by
  byte for the first 4 KiB), `PoisonChanges(ChangesPoison)` (`Garbage`, `OutOfRange` and `NoUid` = one extra response
  before the real ones, `HugeModseq` = 2^53 on the first, `Repeat` = every response twice),
  `UnsolicitedUpdates { every }` (lines `* n FETCH (UID u FLAGS (\Seen) MODSEQ (m))`, alternately inside and outside the
  window, into header fetches, changes and searches). `Throttled`, `DropMidFetch`, `FetchDelay`, `SlowLink` and the
  step-3 response shapes now also act on the two new commands; the `Throttled` counter counts every scan-mode command
  (headers, changes, search).
- **Log and oracle**: `FetchRecord.kind` (`FetchKind::{Headers, Changes { since }}`), `SearchRecord { conn, tag, lo, hi,
  uids_sent, bytes, criteria_exact, status }` via `search_log()`, `command_bytes()` (plaintext bytes per class:
  headers, changes, search), `assert_read_only()` (also fails on any FETCH that is not one of the two exact lines and
  on any search that is not exactly `UID SEARCH UID lo:hi`), `assert_mailbox_digest_unchanged(mailbox, before)`,
  `assert_ranges_disjoint()` (header fetches only: a changes window may overlap a scan range).

## Step 6: structures, ground truth, faults (spec 06 section 13)
- **Command**: `UID FETCH <lo>:<hi> (UID BODYSTRUCTURE)`, byte for byte (one canonical `lo:hi` of at most 100,000 UIDs, the
  item list `(UID BODYSTRUCTURE)`); the answer is `* seq FETCH (UID u BODYSTRUCTURE <value> [MODSEQ (m)])` in ascending UID
  order (`MODSEQ` once CONDSTORE is enabled), then `OK Success`. Every other list that mentions `BODYSTRUCTURE` or `BODY`
  stays `NO [CANNOT]`, is logged `items_exact: false` and fails `assert_read_only`. Only an `EXAMINE`d connection is served.
- **Generator**: `MessageMix.structure: StructureMix { attach_percent 20, related_percent 10, message_percent 3,
  hostile_percent 1 }`. `GeneratedMessage` gains `structure` (the wire text after `BODYSTRUCTURE `), `expected_parts:
  Vec<ExpectedPart { kind: ExpectedKind::{Pdf, Image, Archive, Other}, decoded_bytes }>` (the D9 formula, spelled in the
  fake), `expected_unreadable`, `structure_recipe: StructureRecipe` and `true_attachment_bytes` (the real decoded bytes, to
  measure the formula's error: under 1 % for 76-character base64 lines). The structure uses its own random stream: no header
  field, flag, label or size moved. `generate_with` gives the full message; the fake's own header, changes and digest paths
  use a view without the structure (no cost on the step 4 and 5 benches). `FakeGmail::message(mailbox, uid)` and
  `messages(mailbox)` give the full ground truth, mutations included. `GenMode::Fast` keeps the 8,192-entry pool (no hostile
  structure, about 3.7 MB of structures more).
- **Readable hostile recipes** (a hostile share that a reader must still read): `NameLiteral` (a 1 MiB file-name literal,
  one PDF) and `SaturatedOctets` (20 digits, saturates, one PDF of `decoded_bytes(u32::MAX)`). **Unreadable**: `DepthBomb`,
  `PartBomb` (3,000 leaves), `MediaTypeBomb`, `HugeNumber` (21 digits), `Unbalanced`, `Nil`, `EnvelopeBomb` (64 KiB),
  `ControlBytes`, `ExtensionFlood` (10,000 items). Every one fits the client's framer caps (256 KiB line, 1 MiB literal,
  1.25 MiB response): they test the parser, not the framer.
- **Faults**: `Fault::PoisonStructure(kind)` (every structure response) and `Fault::PoisonStructureUid { uid, kind }` (that
  UID, wins), `StructurePoison::{Garbage, OversizeLine, OversizeResponse, DeepNest { depth }, ManyParts { n }, HugeLiteral {
  bytes }, HugeNumber, Unbalanced, TruncatedLiteral, Nil, RepeatedItem, ExtraItems { n }, OutOfRangeUid, DuplicateUid, NoUid}`
  (sizes clamped); `OversizeLine` (300 KiB line, no literal) and `OversizeResponse` (seven 200 KiB literals) exceed the
  client's framer (`StructurePoison::exceeds_framer_caps()`): a client bisects the window. The step 4 faults act on the
  structure command too (`Throttled` counts every scan-mode command).
- **Log and oracle**: `FetchKind::Structure`, `structure_bytes()` (and `CommandBytes::structure`), `assert_no_body_bytes()`
  (no fetch that is not one of the three exact lines, nor any `BODY[`, `BODY.PEEK[`, `BINARY`, `RFC822` outside the scan's
  own header line), `assert_read_only()` extended, `assert_mailbox_digest_unchanged` as before.
- **Bytes**: the default mix costs about 420 bytes per message on the wire (Fast pool: 424 without and 439 with `MODSEQ`;
  gate 350 to 550, `tests/attach/scale.rs`).
- **Binary**: `--attach-percent P`, `--structure-hostile-percent P`.

## Step 7: writes, Trash, faults, oracle (spec 07 section 12)
```rust
let fake = FakeGmail::start(FakeConfig::default().trash_move(TrashMoveMode::On)
    .account(FakeAccount::new("a@gmail.com").with_scan_layout(MessageLayout::new(100_000, 150_001)))).await?;
let before = fake.snapshot("a@gmail.com").unwrap();            // All Mail and Trash by X-GM-MSGID, other mailboxes by digest
let mark = fake.log_mark();                                    // the instant of the first confirmed apply
// ... the client under test SELECTs All Mail and sends UID MOVE ... to "[Gmail]/Trash" ...
fake.assert_trash_moves_only(&TrashAllowed::new(confirmed_uids).confirmed_at(mark));
fake.assert_conservation(&before, &moved_uids);                // every message in All Mail or Trash once, nothing expunged
fake.assert_no_other_write(&before);
fake.assert_no_password_login();
```
- **The switch.** `FakeConfig::trash(TrashMoveMode)`: `Off` (default: `SELECT` and `UID MOVE` are `NO [CANNOT] not
  implemented`, so every existing test stays read-only and `assert_read_only` still fails on any write), `On` (served;
  the capability list has `MOVE`, as Gmail's always has), `OnWithoutMove` (served `SELECT`, no `MOVE` in the list, `UID MOVE`
  answered `BAD`). `fake-gmail --trash` and `--trash-without-move` (need `--messages` and one account).
- **`SELECT "<name>"`** opens any listed mailbox read-write (`* FLAGS`, `EXISTS`, `UIDVALIDITY`, `UIDNEXT`,
  `PERMANENTFLAGS`, `OK [READ-WRITE]`); the oracle, not the fake, rejects one that is not `\All`. `EXAMINE` is still read-only.
- **`UID MOVE <set> "<dest>"`** needs a selected `\All` with a scan layout and the `\Trash` mailbox as destination (anything
  else `NO [CANNOT]`, `NO [TRYCREATE]` for an unknown name, `NO [READ-ONLY]` on an examined connection, `BAD` with no mailbox; a
  set over 500 UIDs is `NO [CANNOT]`). For each existing UID, ascending, the message leaves All Mail (an overlay `Delete`) and is
  appended to Trash under the next Trash UID with the same `X-GM-MSGID`, its flags and the label `\Trash`. The answer is
  `* OK [COPYUID <trash validity> <source set> <destination set>]`, one `* n EXPUNGE` per message (numbers shifting), `OK Success`.
  A UID that does not exist is skipped; a parseable but non-canonical set is served and recorded as such.
  `HIGHESTMODSEQ` moves only with `expunge_bumps_modseq`. The move and the Trash append are one step under the Trash lock.
- **Trash** (`trash/mailbox.rs`): its own `UIDVALIDITY` (the mailbox's configured one) and UID space (from the configured `UIDNEXT`, one
  per message, never reused), 24 bytes per message. Nothing removes a message from it; `UID MOVE` out of Trash is `NO [CANNOT]`.
  With the mode on, Trash reports `EXISTS` and `UIDNEXT` from the store (`EXAMINE`, `SELECT`, `STATUS`, `mailbox_counters`,
  `mailbox_digest`).
- **`UID FETCH <set> (UID X-GM-MSGID FLAGS)`** (`imap/ids.rs`): byte for byte, one canonical set of at most 500 UIDs (ascending,
  disjoint, not adjacent, no `*`, no `a:a`); `* seq FETCH (UID u X-GM-MSGID m FLAGS (...) [MODSEQ (k)])`; served for All Mail and Trash on
  an examined or selected connection; logged `FetchKind::Ids` (`CommandBytes::ids`); it is a read, so `assert_read_only` accepts it.
- **Faults** (`Fault`, one counter per kind, restarted by `set_faults`; the `n`-th `UID MOVE` counts from 1 over all connections and
  only moves that passed the checks count): `MoveDropBefore(n)`, `MoveDropAfter(n)` (applied, no answer), `MoveNo(code)` (every move,
  the code cut to 32 letters, digits and dashes), `MoveBad`, `MovePartial(k)` (the first `k` existing UIDs, answer `OK`),
  `MoveThrottled(n)` (the first `n`), `MoveSlow(ms)` (before anything else), `SelectUidValidityChange(v)` (the first `SELECT` of the scan
  mailbox gives it `v` for good), `MoveExtraExpunge`, `MoveBadCopyUid`, `MoveHugeResponse` (320 KiB of untagged lines),
  `IdsPoison(IdsPoison)` (`WrongMsgId`, `HugeMsgId`, `NoMsgId`, `NoFlags`, `RepeatedItem`, `DuplicateUid`, `OutOfRangeUid`, `ManyFlags`,
  `LongFlag`, `ExtraItems`, `Unsolicited`, `Garbage`), `ExternalDelete(uid)`, `ExternalStar(uid)` and `ExternalDraft(uid)` (applied once, just before the
  first ids answer after `set_faults`, so a verification sees them), `ExternalStarAfterVerify(uid)` (the star is applied once, right after the
  first complete ids answer that lists the UID: the first verification does not see it and the second one, after the native window, does; a
  throttled or cut answer does not count). **One view of All Mail per session** (spec 07 D19, 5.4, 2026-12-22; `src/imap/view.rs`): in trash move mode `EXAMINE` and `SELECT` take a snapshot of the scan mailbox (existence **and** flags), the ids fetch answers from the session's own snapshot, and `NOOP` takes a new one and answers one `* n EXPUNGE` per message that left (ascending, the numbers shifting). A plain fetch never refreshes; the session that sent a `UID MOVE` is refreshed by its own `EXPUNGE` lines; `ExternalDelete`, `ExternalStar` and `ExternalDraft` refresh the session they fire on (they happen "before the answer"). Two faults model what is still unproven about Gmail: `ViewNewConnectionOnly` (a `NOOP` does not refresh: only a new connection sees a move) and `ViewDelay(ms)` (a moved message stays visible to every session for `ms` ms after the move, cut to 60,000; `set_faults` ends it). `assert_conservation` reads the real mailbox, never a view. A `SELECT` that does not parse still gets a `SelectRecord` (`parsed: false`, the text after the verb cut at 256 bytes and escaped). Priority of refusals: `MoveBad`, then `MoveNo`, then `MoveThrottled`.
  The step 4 to 6 faults (`Throttled`, `DropMidFetch`, `FetchDelay`, `SlowLink`, `UnsolicitedUpdates`, `Delay`, `DropAfter`, the response
  shapes) act on the ids fetch and on the answers of `SELECT` and `UID MOVE` as they do on the other commands.
- **Log and oracle**: `log_mark()`, `move_records()` (`MoveRecord`: set, canonical or not, the UIDs, destination, selected mailbox, the
  UIDs that really moved, `MoveAnswer`), `select_records()`, `trash_move_mode()`, `trash_messages(email)` (`TrashedMessage`),
  `snapshot(email) -> Snapshot` (`all_mail_ids()`, `trash_ids()`), `assert_trash_moves_only(&TrashAllowed { confirmed_uids, confirmed_at })`,
  `assert_conservation(&before, &moved)` and `_allowing(.., &external_deleted)` (returns a `ConservationReport`),
  `assert_no_other_write(&before)` and `_allowing(.., &touched)`. Every assertion panics listing all its violations.
- **Tests**: `tests/trash/` (see its README), milestone M1 in `tests/trash/m1_conservation.rs`.

## App password (`AUTHENTICATE PLAIN`, step 9, spec 09 D9, D18, I60, I66, I73)
- **Off by default**: `FakeConfig::app_passwords(true)` (binary: `fake-gmail --app-passwords`) makes the pre-authentication
  `CAPABILITY` carry Gmail's real list `... SASL-IR AUTH=XOAUTH2 AUTH=PLAIN AUTH=PLAIN-CLIENTTOKEN AUTH=OAUTHBEARER`
  (observed 2026-12-22 on `imap.gmail.com:993`, no account) and serves `AUTHENTICATE PLAIN`. Off, `PLAIN` is
  `NO [CANNOT] Unsupported authentication mechanism` and every existing list and test is unchanged. After login the
  `AUTH=` words and `SASL-IR` are gone as before.
- **Passwords**: `FakeAccount::with_app_password(&str)` per account, else the public constant `FAKE_APP_PASSWORD`
  (`whosmailingtests`, 16 letters, I78). The password is **not** in the connection file or the binary's output: tests
  and scripts know the constant.
- **Exchange**: `AUTHENTICATE PLAIN` answers `+`, reads one bounded line (8,192 bytes), decodes `authzid NUL user NUL password`
  (exactly two NULs, UTF-8), takes the user ASCII case-insensitively, accepts an empty authorization identity or the
  user itself, compares the password in constant time. Success is the same `OK [CAPABILITY ...] <email> authenticated
  (Success)` as XOAUTH2. Failure is a tagged `NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)` with **no**
  challenge (unlike XOAUTH2). A response on the command line (SASL-IR) is also served, but recorded as inline so that the
  oracle can fail a client that uses it; `*` is `BAD` (cancelled), an over-long line `BAD`.
- **Faults** (`Fault`, restarted by `set_faults`): `PlainNotAnnounced` (no `AUTH=PLAIN` or `SASL-IR` before login although
  PLAIN is served, so a blind client still gets in and is caught by the oracle), `PlainRefuseNext(n)` (the next n attempts
  get Gmail's `NO [ALERT] Application-specific password required`, a text a client must ignore),
  `AppPasswordRevokedAfter(n)` (n successful authentications since the faults were set, then **every** later attempt
  gets `NO [AUTHENTICATIONFAILED]`; `0` is revoked at once), `PlainTwoChallenges` (a second `+` after the response; the
  attempt then ends `NO`). `Fault::AuthFailures(n)` also refuses PLAIN (with the `[ALERT]` text).
- **Observation**: `auth_attempts()` (every `AUTHENTICATE`, any mechanism and outcome, all connections),
  `plain_attempts() -> Vec<AuthRecord>` (decoded user, `announced`, `initial_response`, `response_lines`, `AuthOutcome`: no
  password), `commands()` (the `AUTHENTICATE PLAIN` line is elided when inline; the continuation line is never logged).
- **Oracles** (panic when violated, like the others): `assert_auth_attempts(n)`, `assert_secret_not_logged(&str)` (the secret,
  its base64 and the base64 PLAIN blob of each recorded user, in every logged line and record; an empty secret panics),
  `assert_plain_only_after_capability()` (every PLAIN attempt followed a `CAPABILITY` answer that announced `AUTH=PLAIN` on the
  same connection), `assert_plain_continuation_only()` (no inline response); `assert_no_password_login()` is unchanged and
  `LOGIN` still answers `NO [ALERT]`. The existing oracles end the tests of the new method too.
- **Tests**: `tests/app_password.rs` (22 tests, raw TLS client, the binary flag included).

## What the fake does
- IMAP: greeting `* OK Gimap ready`, the real Gmail `CAPABILITY` list (the `AUTH=` words are gone after login), `NOOP`,
  `LOGOUT`, `ID`, `NAMESPACE`, `AUTHENTICATE XOAUTH2` (initial response or continuation; failure is the Gmail
  challenge `+ <base64 JSON>`, the client's line, then `NO [AUTHENTICATIONFAILED]`), `LOGIN` (`NO [ALERT]`, logged),
  `LIST` (wildcards, `LIST "" ""`, selection options and `RETURN` tolerated, names in modified UTF-7), `STATUS`,
  `EXAMINE` (`FLAGS`, `PERMANENTFLAGS ()`, `EXISTS`, `RECENT`, `UIDVALIDITY`, `UIDNEXT`, `HIGHESTMODSEQ` once CONDSTORE is
  enabled, tagged `OK [READ-ONLY]`), `ENABLE CONDSTORE`. Every other known verb is `NO [CANNOT] not implemented`
  after login (and logged with its class); an unknown verb is `BAD`. With `TrashMoveMode::On` (step 7) `SELECT` and `UID MOVE`
  are served too (see above).
- OAuth over HTTPS: authorize validates `client_id`, `response_type=code`, a loopback `redirect_uri`
  (`http://127.0.0.1:<port>/callback`), the mail scope, `code_challenge_method=S256`, a 43-character challenge and
  `state`, then follows `Consent`; token verifies the client, single-use codes, `redirect_uri` and the PKCE
  verifier (a failed attempt burns the code), refresh grant without a new refresh token, `invalid_grant`,
  `invalid_client`; revoke kills a refresh token and its access tokens.
- Tokens are deterministic (`ya29.fake.<48 hex>`, `1//fake.<48 hex>`, codes `4/fake.<48 hex>`; SHA-256 of seed, a counter and the kind).

## Limits (the server never trusts the client)
Command line 16 KiB (longer lines are discarded without being stored: `* BAD`, and the connection closes after 1 MiB of
one line), tag 64 bytes, 1,024 tokens, nesting 8, literal 16 KiB and 16 literals per command (a bigger announcement,
a `{1073741824}` for instance, is answered `BAD [TOOBIG]` and `* BYE` without reading it), 256 connections per listener
(the next ones are closed at once), TLS handshake 10 s, idle 120 s, HTTP head 16 KiB, 64 headers, body 16 KiB,
request 10 s, 1,024 pending authorization codes.

## Dependencies
- Internal: none.
- External: `tokio`, `tokio-rustls`, `rustls`, `rcgen`, `base64`, `sha2`, `url`, `serde`, `serde_json`, `thiserror`; dev: `async-imap`. Versions in [`../../DEPENDANCE.md`](../../DEPENDANCE.md), usage in [`../../IMPORT.md`](../../IMPORT.md).
- Used by: dev-dependencies of `crates/auth`, `crates/imap`, `crates/engine` and `crates/cli`; never by `app/src-tauri` (its tests use an in-process fake engine instead).

## Tests / usage
```sh
cargo test -p whosmailing-fake-imap
cargo clippy -p whosmailing-fake-imap --all-targets -- -D warnings
make fake-gmail                    # a fake Gmail in the foreground, connection file at target/fake-gmail.json
```
