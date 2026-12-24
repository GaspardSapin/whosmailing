//! The hostile-file, hardening and adversarial suites of `whosmailing-store` as one test binary
//! (`cargo test -p whosmailing-store --test hardening`), one module per former binary. The shared helpers are
//! `tests/common`, included once here. `oom.rs` stays a binary of its own: it lowers SQLite's process-wide heap
//! limit, which no other test may share.

#[path = "../common/mod.rs"]
mod common;

mod guarded_reads;
mod hardening;
mod qa_regress;
mod qa_round3;
mod qa_round4;
mod qa_store;
mod value_limits;
