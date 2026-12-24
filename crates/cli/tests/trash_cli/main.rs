//! The `trash_cli` test binary (spec `docs/specs/07-trash.md` sections 10 and 16): `whosmailing trash plan |
//! apply | status | discard`, black box, against the fake Gmail in trash move mode. One binary, two modules (the flags,
//! the usage errors and the refusal of `--fake-gmail` in a build without the fake are ``args.rs``):
//!
//! - `flow`: plan, dry run, move, resume after a partial move, refusals, `status`, `discard`, the exit codes
//!   0, 2, 3, 8 and 9 and the fake's oracles at the end of every test;
//! - `leaks`: the sentinel leak test (invariant I41, spec 07 section 16 `trash_leaks`).
//!
//! Built only with the cargo feature `fake-endpoints` (`required-features` in `Cargo.toml`). No test passes
//! `--real-account` and none talks to a production endpoint (spec 07 section 16). Every path has a space in it and is
//! a separate argument, never a shell string.

#[path = "../support/mod.rs"]
mod support;

mod flow;
mod leaks;
mod qa;
mod qa_amend;
mod qa_obs;
mod qa_step8;
mod s7_12;
mod s7_13;
