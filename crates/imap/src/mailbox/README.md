# `crates/imap/src/mailbox`

Mailbox names, SPECIAL-USE roles and the `LIST` result (spec 03 section 6.2), moved here from two files of `src/` to keep the folder under 15 entries. No behaviour change.

| File | Role |
|---|---|
| `mod.rs` | `SpecialUse`, `MailboxName` (wire form and decoded form), `MailboxInfo`, `MailboxList` (`find_special`, `resolve`, `missing_expected`), `ListBuilder` (bounds, dropped and duplicate names) |
| `modutf7.rs` | modified UTF-7 (RFC 3501 section 5.1.3): strict decoder, `pub(crate)`; the encoder is test support. Also used by `fetch/labels.rs` for `X-GM-LABELS` |

## Dependencies

`crate::error::ImapError`, `whosmailing-headers` (`is_invisible_or_control`). Nothing else.

## How to test

Unit tests sit next to the code: `cargo test -p whosmailing-imap --lib mailbox::`; `tests/fake_session.rs` and `tests/qa_step3.rs` drive it through the public API.
