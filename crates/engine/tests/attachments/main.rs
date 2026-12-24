//! The step-6 attachments pass of `whosmailing-engine` as one test binary
//! (`cargo test -p whosmailing-engine --test attachments`), one module per suite. The shared rig is `tests/common`.

#[path = "../common/mod.rs"]
mod common;

mod rig;

mod bisect;
mod budget;
mod e2e;
mod fallbacks;
mod hostile;
mod qa_step6;
mod rescan;
mod resume;
mod sync_interplay;
