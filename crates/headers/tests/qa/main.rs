//! Adversarial QA suites of `whosmailing-headers`, grouped in ONE integration-test binary
//! (`cargo test -p whosmailing-headers --test qa`). Each module is a former test file, kept
//! self-contained (helpers are duplicated on purpose); the module names are the old file stems,
//! so a filter such as `qa_round9::` selects the same tests as the old `--test qa_round9`.

mod qa_idna;
mod qa_regress;
mod qa_round4;
mod qa_round5;
mod qa_round6;
mod qa_round7;
mod qa_round8;
mod qa_round9;
