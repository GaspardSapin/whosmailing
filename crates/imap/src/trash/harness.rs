//! Support for the black-box tests (`tests/trash_response.rs`): runs the readers of the `SELECT` and
//! `UID MOVE` answers over an in-memory transcript delivered in chunks of any size.
//!
//! Reached as `whosmailing_imap::trash_harness` (hidden from the documentation). It touches no socket and has no
//! way to send a line: it only reads bytes it is given, through the same `FetchReader` and the same accumulators as
//! the session.

use super::response::{self, MoveOutcome, SelectedAll};
use crate::error::ImapError;
use crate::fetch::UidSet;
pub use crate::fetch::harness::{Chunks, End, Scenario};

/// Reads the transcript of a `SELECT` answered under `tag`.
///
/// Output: what the answer said, or the typed error (nothing here panics: a runtime that cannot start is a
/// `Protocol` error).
pub fn run_select(tag: &str, scenario: &Scenario) -> Result<SelectedAll, ImapError> {
    let mut reader = scenario.reader();
    block_on(response::read_select(&mut reader, tag, scenario.timeouts()))
}

/// Reads the transcript of a `UID MOVE` of `sent` answered under `tag`.
///
/// Output: the counts and the `COPYUID` hint, or the typed error.
pub fn run_move(tag: &str, sent: &UidSet, scenario: &Scenario) -> Result<MoveOutcome, ImapError> {
    let mut reader = scenario.reader();
    block_on(response::read_move(
        &mut reader,
        tag,
        sent.clone(),
        scenario.timeouts(),
    ))
}

/// Runs `future` to completion on a fresh current-thread runtime with timers.
fn block_on<T>(future: impl Future<Output = Result<T, ImapError>>) -> Result<T, ImapError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .map_err(|_| ImapError::Protocol("the test runtime did not start"))?;
    runtime.block_on(future)
}
