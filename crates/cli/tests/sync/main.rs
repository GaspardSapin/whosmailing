//! The `sync_cli` test binary (spec `docs/specs/05-sync.md` sections 10 and 16): `whosmailing sync` and `whosmailing scan` on
//! a complete database, black box, against the fake Gmail. One binary, three modules, so that `tests/` does not
//! grow a file per suite:
//!
//! - `cli`: flags, usage errors, refusals, the report of an unchanged mailbox;
//! - `mutations`: real changes made on the fake (read marks, labels, new mail, deletions), gaps, hostile
//!   answers, budget, `UIDVALIDITY`;
//! - `leaks`: the sentinel leak test of a sync (I23);
//! - `qa_step5`: the QA attacks (exact JSON keys, exit-code table, hard kill, progress lines).
//!
//! Built only with the cargo feature `fake-endpoints` (`required-features` in `Cargo.toml`).

#[path = "../support/mod.rs"]
mod support;

mod cli;
mod leaks;
mod mutations;
mod qa_step5;
