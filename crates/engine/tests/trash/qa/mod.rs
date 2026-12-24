//! QA's suites of the Trash move binary, grouped so that the folder stays small. The module names are kept
//! (`qa_step7::`, `qa_amend::`, `qa_obs::`), so the filters of `make qa-step7` select the same tests.

mod qa_amend;
mod qa_obs;
mod qa_step7;
