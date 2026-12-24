//! The step-7 suites of the fake Gmail as one test binary (`cargo test -p whosmailing-fake-imap --test trash`), one
//! module per suite. The shared helpers are `tests/common`, included once here, and `support`.

#[path = "../common/mod.rs"]
mod common;

mod faults;
mod hidden;
mod ids_fetch;
mod m1_conservation;
mod moves;
mod oracle;
mod support;
mod views;
