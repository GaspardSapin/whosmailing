# `crates/fake-imap/src/bin`

## Purpose
The `fake-gmail` binary of `whosmailing-fake-imap`: a fake Gmail in the foreground for manual runs and for the
CLI's `--fake-gmail FILE` flag. It runs until Ctrl-C, writes the connection file (public data only: ports,
addresses, the test CA certificate, the fake client id and secret; the file is LF, written atomically) and removes
it on a clean stop.

## Contents
| File | Contents |
|---|---|
| `fake_gmail.rs` | `fake-gmail [--out FILE] [--locale en\|fr] [--account EMAIL]... [--profile standard\|hidden-all\|hidden-trash\|nested\|many] [--consent approve\|deny\|wrong-state\|never] [--seed N] [--messages N [--uid-next M] [--fast] [--sent-percent P] [--unread-percent P] [--hostile-percent P] [--max-labels N] [--attach-percent P] [--structure-hostile-percent P] [--mutate PLAN] [--expunge-bumps-modseq] [--trash \| --trash-without-move]] [--app-passwords] [--max-connections C]`; without `--account` the one account is `a@gmail.com`; without `--out` the connection data goes to stdout; exit 2 on a usage error, 1 when it cannot start |

## Scan flags (spec 04 section 12)
| Flag | Effect |
|---|---|
| `--messages N` | the `\All` mailbox of every account holds N generated messages that `UID FETCH` serves (scan layout); prints `scan layout of N messages, UIDNEXT M, built in T ms` on stderr |
| `--uid-next M` | `UIDNEXT`; the N UIDs are drawn from `1..M-1`. Default `N + N/2 + 1`. Must be greater than N (else exit 2) |
| `--seed S` | seed of the UID selection and of every message (also of the tokens, as before) |
| `--fast` | `GenMode::Fast`: a pool of 8,192 messages reused by `uid % 8192`, no hostile header (benchmarks) |
| `--sent-percent P`, `--unread-percent P`, `--hostile-percent P` | the `MessageMix` shares, 0 to 100 (defaults 10, 10, 2) |
| `--attach-percent P`, `--structure-hostile-percent P` | step 6: the share of messages drawn from the attachment recipes (default 20) and of hostile structures (default 1; ignored by `--fast`), 0 to 100. `make fake-gmail ARGS="--messages 1000000 --fast --attach-percent 20"` |
| `--max-labels N` | most user labels per message (default 3) |
| `--mutate PLAN` | step 5: applies a seeded `MutationPlan` to All Mail before the first client connects (`seed=7,flag_bp=100,label_bp=50,delete_bp=100,append=10000,uidvalidity=9`, every key optional, the three `_bp` values sum to at most 10000; the same `--messages --uid-next --seed` plus the same plan give the same mailbox in any process); prints the report on stderr. Needs `--messages` |
| `--expunge-bumps-modseq` | a delete moves `HIGHESTMODSEQ` (off by default: Gmail may not). Needs `--messages` |
| `--trash`, `--trash-without-move` | step 7 (spec 07 section 12): serves `SELECT` and `UID MOVE` from All Mail to Trash (`TrashMoveMode::On`), or the same with no `MOVE` capability (`OnWithoutMove`). Without them every write is `NO [CANNOT] not implemented`. Needs `--messages` and one account (the accounts of the binary share one All Mail). `make fake-gmail ARGS="--messages 100000 --fast --trash"` |
| `--app-passwords` | step 9 (spec 09 D9): accepts `AUTHENTICATE PLAIN` with `FAKE_APP_PASSWORD` for every account and announces `SASL-IR AUTH=PLAIN AUTH=PLAIN-CLIENTTOKEN` before login. The password is not written in the connection file. Works with or without `--messages` |
| `--max-connections C` | `Fault::ByeTooMany { over: C }`: the connection that makes more than C open gets `* BYE Too many simultaneous connections.` |

`--uid-next` and `--fast` without `--messages` are a usage error. The 1,000,000 message bench of spec 04 section 13:
`cargo run --release -p whosmailing-fake-imap --bin fake-gmail -- --out target/fake-gmail.json --messages 1000000 --fast --max-connections 15`.

## Entry points
- `fake_gmail.rs`; `make fake-gmail` (writes `target/fake-gmail.json`).

## Dependencies
The library of the crate and `serde_json` (stdout form), see [`../../README.md`](../../README.md).

## Tests / usage
```sh
make fake-gmail
cargo test -p whosmailing-fake-imap --test binary
```
