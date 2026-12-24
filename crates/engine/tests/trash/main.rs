//! The step-7 Trash move suites of `whosmailing-engine` as one test binary (`cargo test -p whosmailing-engine --test
//! trash`), against the fake Gmail with its write mode on. Every test that opens a write connection ends
//! with the fake's oracle (`rig::finish`): only `SELECT` of `\All` and `UID MOVE` to `\Trash` inside the
//! confirmed list, conservation of every message, no other write, no password login.

#[path = "../common/mod.rs"]
mod common;

mod amendment;
mod app_password;
mod confirm;
mod dry_run;
mod e2e;
mod fallbacks;
mod faults;
mod observe;
mod qa;
mod resume;
mod rig;
mod verify;
