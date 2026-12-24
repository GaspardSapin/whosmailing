# `crates/fake-imap/src/trash`

## Purpose
What the fake keeps and checks for the Trash move (spec `docs/specs/07-trash.md` (working notes, not published) section 12):
the Trash of each account, and the oracle that compares two snapshots of an account. The IMAP handlers that fill the
Trash (`SELECT`, `UID MOVE`, the ids fetch) are in [`../imap`](../imap/README.md).

## Contents
| File | Contents |
|---|---|
| `mod.rs` | module list |
| `mailbox.rs` | `TrashStore` (the messages `UID MOVE` took out of All Mail: own `UIDVALIDITY` and UID space, 24 bytes each, never removed), `TrashedMessage` (public), the flag bits |
| `oracle.rs` | `Snapshot`, `ConservationReport`, the pure `check_conservation` and `check_no_other_write` between two snapshots, `snapshot` of an account (`FakeGmail::assert_conservation`, `assert_no_other_write` call them) |

## Entry points
`FakeGmail::snapshot`, `assert_conservation`, `assert_no_other_write`, `trash_messages` (see [`../../README.md`](../../README.md)).

## Dependencies
The rest of the crate only.

## Tests / usage
Unit tests per file (`cargo test -p whosmailing-fake-imap --lib`); the black-box suite is `tests/trash`.
