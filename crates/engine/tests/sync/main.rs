//! The step-5 sync suites of `whosmailing-engine` as one test binary (`cargo test -p whosmailing-engine --test sync`),
//! one module per suite. The shared rig is `tests/common`, included once here, plus `rig.rs`.

#[path = "../common/mod.rs"]
mod common;

mod rig;

mod qa_step5;
mod sync_budget;
mod sync_changes;
mod sync_deletions;
mod sync_e2e;
mod sync_fallbacks;
mod sync_hostile;
mod sync_resume;
mod sync_reuse;
