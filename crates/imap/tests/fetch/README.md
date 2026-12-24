# `crates/imap/tests/fetch`

The FETCH and SEARCH suites of steps 4 and 5, moved here so that `tests/` keeps at most 15 entries. Each file is still its own test binary under its old name (`[[test]]` entries in `../../Cargo.toml`, `cargo test -p whosmailing-imap --test fetch_parse`), so every command, Makefile target and workflow that named one still works.

| File | Covers |
|---|---|
| `fetch_parse.rs` | step 4: the FETCH reader and parser on byte fixtures through `whosmailing_imap::fetch_harness` (no socket): a golden Gmail transcript (any item order, `MODSEQ`, folded literal, `NIL` header, space-padded day, negative zones, labels as atoms, quoted strings with escapes, literals and modified UTF-7, a flag update without UID, the top of the UID space, a 20-digit size), the same result for every chunking from 1 byte up, protocol text inside a literal staying data, the callback `Break`, tagged completions; proptests: generated transcripts round trip in any chunking, arbitrary bytes never panic and chunking changes nothing, FETCH-shaped noise delivers only valid UIDs |
| `fetch_session.rs` | step 4: `uid_fetch_headers` against the fake Gmail over TLS: 20,000 messages (sparse UIDs) in four chunks compared field by field with `message()`, `Break`, `Throttled` (same connection goes on), a drop mid-literal, a silent FETCH (timeout), `* BYE Too many`, poisoned UIDs (bad number, duplicate, out of range, unknown item, 2 GiB literal, garbage); each test ends with `assert_read_only` and `assert_no_password_login` |
| `fetch_hostile.rs` | step 4 (I11): a hostile server against the reader, each case ends in a typed error or a counted skip with the buffer under the response bound: UIDs out of range, repeated, descending, 2^40 or malformed, 20-digit and 21-digit sizes, 5,000 labels (64 kept, the rest counted), a 1 MiB label, invalid modified UTF-7 and invisible characters, repeated items, unknown items 100 deep or 200,000 parentheses, literals announcing 2 GiB (refused before the bytes), 16 MiB endless line, a chain of literals, a cut mid-literal, `* BYE` mid-command, `NO [THROTTLED]`, `NO [AUTHENTICATIONFAILED]`, `BAD` (no server text in the error), a stale tag, a flood past the command cap, 100,000 garbage and 100,000 valid responses |
| `fetch_changes.rs` | step 5: the changes read on byte fixtures through `fetch_harness` (golden Gmail answer with items in any order, flags without labels and the converse, modified UTF-7 labels, a repeated UID, unsolicited updates in and outside the window, skips counted), every chunking giving the same result, the header read's acceptance rule (a flags-only update is skipped inside the window, a `NIL` header with a size is a message), typed tagged errors, bounds; proptests: generated answers in any item order and chunking, arbitrary bytes, FETCH-shaped noise |
| `fetch_sync_session.rs` | step 5: `uid_fetch_changes` and `uid_search_range` against the fake Gmail over TLS: changes, a windowed search and a header fetch on one connection compared with the ground truth after mutations of every kind, `Throttled` and refused commands (no CONDSTORE), every search and changes poison, unsolicited updates in every answer, the widest windows, a wider search never sent; each test ends with `assert_read_only`, `assert_no_password_login` and an unchanged mailbox digest |
| `search_parse.rs` | step 5: `* SEARCH` answers: empty (with or without a line), one, many, several lines, ` (MODSEQ n)`, trailing space, a split at every byte, a full 20,000-UID window at the top of the UID space, the vector cleared first; proptests: generated sorted sets over one to four lines, arbitrary bytes, SEARCH-shaped noise is exact or an error |
| `search_hostile.rs` | step 5 (I18): every violation of the grammar, the window or the order is `Protocol("SEARCH response")` (about 60 shapes: duplicates, descending, out of the window, leading zeros, 11 digits, signs, separators, bad suffixes, a literal, `ESEARCH`), five lines, status lines to typed errors, no byte of the peer in an error, endless lines and 2 GiB literals with bounded memory, a flood, cut answers, silence |

## Dependencies

The crate's dev-dependencies (`whosmailing-fake-imap`, `proptest`, `tokio`, `base64`, `url`). No shared module between the files.

## How to test

```sh
cargo test -p whosmailing-imap --test fetch_parse --test fetch_hostile --test fetch_session --test fetch_changes --test fetch_sync_session --test search_parse --test search_hostile
```
