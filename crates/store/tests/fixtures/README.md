# Store test fixtures

A database file that an earlier release wrote, kept so that a later one is proven to open it unchanged.

## Contents

| File | What it is |
|---|---|
| `db_0_10_0.db` | a database as written by MailScan 0.10.0: 120 fake messages of the account `user@example.com` (app-password method mark, no credential anywhere), one complete scan, one Draft trash batch of 6 messages (confirm code `cd662a16d0da`); a single file, its write-ahead log folded in |

## How it was made

Once, from the last commit before the rename (spec 11): the version string was 0.10.0 and the code was 0.10.0 plus the
renaming of the trash feature, with the same storage format. The CLI of that commit, built with `fake-endpoints`, ran
against its own fake Gmail (`fake-gmail --account user@example.com --app-passwords --trash --messages 120 --seed 11`):
`auth login --app-password-stdin` with the fake's password, `scan`, then
`trash plan --group-by domain --node domain=dom15.test`; the log was then folded in with
`PRAGMA wal_checkpoint(TRUNCATE)`. Every address is generated and the passwords are not in the file.

Do not regenerate it: it proves that what the earlier release wrote still opens. `tests/compat_0_10.rs` opens a copy.

## Used by

`cargo test -p whosmailing-store --test compat_0_10`, and the engine test of a missing credential
(`crates/engine/tests/app_password.rs`, spec 11 I101).
