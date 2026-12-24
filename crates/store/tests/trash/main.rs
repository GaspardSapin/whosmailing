//! Step 7, `whosmailing-store`: the Trash move journal (spec 07 section 7). One test binary, `trash`, so that
//! `tests/` does not grow a file per suite: `journal` (batches, items, digest), `apply` (the local removal,
//! invariant I40) and `qa_step7` (the QA suite run by `make qa-step7`).

#[path = "../common/mod.rs"]
mod common;

mod apply;
mod journal;
mod qa_step7;
