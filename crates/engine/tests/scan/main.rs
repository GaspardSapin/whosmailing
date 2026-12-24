//! The step-4 scan suites of `whosmailing-engine` as one test binary (`cargo test -p whosmailing-engine --test scan`),
//! one module per former binary. The shared rig is `tests/common`, included once here.

#[path = "../common/mod.rs"]
mod common;

mod qa_step4;
mod scan_e2e;
mod scan_hostile;
mod scan_leaks;
mod scan_live;
mod scan_quota;
mod scan_refusals;
mod scan_resume;
mod scan_throttle;
