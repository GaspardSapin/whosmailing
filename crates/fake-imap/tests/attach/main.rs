//! The step-6 suites of the fake Gmail as one test binary (`cargo test -p whosmailing-fake-imap --test attach`), one module
//! per suite (spec 06 sections 13 and 17). The shared helpers are `tests/common`, included once here.

#[path = "../common/mod.rs"]
mod common;

mod faults;
mod handler;
mod qa_step6;
mod reader;
mod recipes;
mod scale;
mod support;
