//! The step-5 suites of the fake Gmail as one test binary (`cargo test -p whosmailing-fake-imap --test sync`), one module per
//! suite. The shared helpers are `tests/common`, included once here.

#[path = "../common/mod.rs"]
mod common;

mod changes_fetch;
mod mutations;
mod qa_step5;
mod search;
mod sync_faults;
mod sync_scale;
