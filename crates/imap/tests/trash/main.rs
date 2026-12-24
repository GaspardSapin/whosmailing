//! The step-7 suites of `whosmailing-imap` as one test binary (`cargo test -p whosmailing-imap --test trash`), one
//! module per suite.

mod ids_fetch;
mod trash_move_session;
mod trash_response;
mod uidset;
