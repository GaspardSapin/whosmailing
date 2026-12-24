# `crates/fake-imap/tests/attach`

## Purpose
The step-6 suites of the fake Gmail (spec `docs/specs/06-attachments.md` (working notes, not published) sections 13
and 17) as **one test binary**, `attach`: `main.rs` declares one module per suite and includes `tests/common` once. Real TLS
sockets on `127.0.0.1`, one fake per test, offline. Tests may panic freely.

## Contents
| Module | Covers |
|---|---|
| `reader.rs` | an independent reader of `BODYSTRUCTURE` written from spec 06 (bounds of 6.4, rules D7, D8, D9), sharing no code with the fake: the test oracle of the recipes |
| `recipes.rs` | M1: 100,000 generated messages read back equal their ground truth, every hostile recipe unreadable for the reason it names, the size formula within 1 %, parts fit the message, all name forms on the wire, the structure moves no header, saturation |
| `handler.rs` | M2: the exact line served in ascending order with and without `MODSEQ`, 31 refused lines failing `assert_read_only`, unexamined refusal, window bounds, `assert_no_body_bytes`, digest, Fast pool, mutations |
| `faults.rs` | M2: every `StructurePoison` shape, `PoisonStructureUid`, throttling shared with the other scan-mode commands, drop mid response, unsolicited updates, delay, slow link, the oracle after each poison |
| `scale.rs` | M3: the Fast pool and the Rich default mix between 350 and 550 bytes per message (prints the figure), a Fast mailbox of 1,000,000 messages |
| `qa_step6.rs` | QA step 6 (5 tests, `attach qa_step6::`): two fakes of one layout agree and another seed differs, the hostile-only mix is hostile and each recipe says what it is, after an append and a delete the wire serves the new truth in ascending order, `NoCondstore` sends no `MODSEQ`, a poison for one UID leaves every other response equal to the truth |
| `support.rs` | the raw `(UID BODYSTRUCTURE)` client that reassembles literals, shared fakes |

## Entry points
`cargo test -p whosmailing-fake-imap --test attach` (about 25 s in debug).

## Dependencies
The parent crate and `tests/common`.
