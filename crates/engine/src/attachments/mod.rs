//! The attachments pass of step 6 (spec `docs/specs/06-attachments.md` section 8): one read-only `BODYSTRUCTURE`
//! fetch per window of unscanned rows, summarized into `AttachSummary` and committed window by window.
//!
//! The pure parts are [`decide`] (what a pass does), [`plan`] (the worklist and its windows) and [`policy`] (what
//! counts as an attachment and how big). The run itself reuses the step-4 machinery: `prepare` is the blocking
//! part of the start sequence (decision, optional `--rescan` reset, worklist, windows), `worker` adds the
//! structure fetch and the bisection of a too-large window to the scan's connection loop, `apply` is what the
//! writer thread does with a finished window. Nothing here writes the sync base or the scan state (I27) and no
//! text from the peer is kept (I28).

mod apply;
mod decide;
mod plan;
mod policy;
mod prepare;
mod worker;

use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};

use whosmailing_model::AttachSummary;

pub(crate) use apply::apply;
pub(crate) use prepare::{AttachPrep, prepare};

use crate::scan::Chunk;

/// Most rows one run records as oversized (spec 06 D21): the next `TooLarge` after that fails its window like
/// any other failure, so a server that answers every request with a huge response costs a bounded number of
/// requests.
pub(crate) const MAX_OVERSIZED_ROWS: u32 = 256;
/// Most bisection steps (a split into halves, or a narrowing of a wide one-row window) one run makes (S6-4).
///
/// Derived from the limits, not chosen: isolating one oversized row in a window of at most
/// `MAX_ATTACH_WINDOW_ROWS` rows takes `ceil(log2 W)` splits along its path, plus one narrowing, and a run
/// records at most [`MAX_OVERSIZED_ROWS`] such rows (3,584 with the limits of step 6). A server that makes
/// ranges fail without any row being oversized therefore ends in an ordinary window failure instead of
/// splitting and reconnecting for hours.
pub(crate) const MAX_WINDOW_SPLITS: u32 = MAX_OVERSIZED_ROWS
    * (u32::BITS - (crate::scan::MAX_ATTACH_WINDOW_ROWS - 1).leading_zeros() + 1);
/// Bytes per message assumed by the daily budget until 200 rows were seen (spec 06 D12, an estimate to be
/// replaced by the measure of the stop point).
pub(crate) const ATTACH_BYTES_PER_MESSAGE: u64 = 500;
/// What the daily budget reserves for a window that was bisected after a too-large response: the framer's
/// whole-response cap (256 KiB line plus 1 MiB of literals), the most one failing request can download (spec 06
/// section 8.3).
pub(crate) const RETRY_RESERVE_BYTES: u64 = 1_310_720;

/// What one answered row becomes in the writer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowResult {
    /// The structure was read. The summary is **not yet clamped** to the row's size: the writer owns the
    /// model, so it applies `clamp_to_size` with the size of the row it finds (invariant I30).
    Summary(AttachSummary),
    /// The structure could not be read (or exceeded the framer caps, `oversized`): the row is recorded as
    /// scanned with no attachment and counted, never retried until `--rescan` (spec 06 D10).
    Unreadable {
        /// The structure was over the framer's caps even alone (D21).
        oversized: bool,
    },
}

/// One finished window, complete: nothing partial ever reaches the writer.
pub(crate) struct AttachBatch {
    /// First UID of the window's range.
    pub lo: u32,
    /// Last UID of the window's range.
    pub hi: u32,
    /// The answered rows, ascending by UID, every UID inside `lo..=hi` and in the window's expected set.
    pub rows: Vec<(u32, RowResult)>,
    /// Plaintext bytes downloaded for the window.
    pub bytes: u64,
    /// Expected UIDs Gmail did not answer: left unscanned (spec 06 D10).
    pub absent: u32,
}

/// What the workers of a pass share: the sorted worklist, the oversized-row count and the windows that are the
/// result of a bisection.
#[derive(Debug)]
pub(crate) struct AttachWork {
    /// The UIDs of the live rows without `ATTACH_SCANNED`, strictly ascending (`plan::unscanned_uids`).
    uids: Vec<u32>,
    /// Rows recorded as oversized by this run.
    oversized: AtomicU32,
    /// Bisection steps made by this run (see [`MAX_WINDOW_SPLITS`]).
    splits: AtomicU32,
    /// `lo` of the windows that descend from a `TooLarge` (they reserve [`RETRY_RESERVE_BYTES`]).
    split: Mutex<HashSet<u32>>,
}

impl AttachWork {
    /// A worklist over `uids` (strictly ascending, see `plan::unscanned_uids`).
    pub(crate) fn new(uids: Vec<u32>) -> AttachWork {
        AttachWork {
            uids,
            oversized: AtomicU32::new(0),
            splits: AtomicU32::new(0),
            split: Mutex::new(HashSet::new()),
        }
    }

    /// The rows of the worklist.
    #[cfg(test)]
    pub(crate) fn rows(&self) -> usize {
        self.uids.len()
    }

    /// The expected UIDs of `chunk`: the worklist entries inside its range, ascending. A window is a range, so
    /// the expected set is found by two binary searches and needs no storage of its own.
    pub(crate) fn expected(&self, chunk: Chunk) -> &[u32] {
        let from = self.uids.partition_point(|&u| u < chunk.lo);
        let to = self.uids.partition_point(|&u| u <= chunk.hi);
        self.uids.get(from..to).unwrap_or(&[])
    }

    /// Rows recorded as oversized so far.
    pub(crate) fn oversized_rows(&self) -> u32 {
        self.oversized.load(Ordering::Relaxed)
    }

    /// One more row was recorded as oversized.
    pub(crate) fn add_oversized(&self) {
        self.oversized.fetch_add(1, Ordering::Relaxed);
    }

    /// Bisection steps made so far.
    pub(crate) fn splits_made(&self) -> u32 {
        self.splits.load(Ordering::Relaxed)
    }

    /// One more bisection step was made.
    pub(crate) fn add_split(&self) {
        self.splits.fetch_add(1, Ordering::Relaxed);
    }

    /// Remembers that the window starting at `lo` descends from a too-large response.
    pub(crate) fn mark_split(&self, lo: u32) {
        self.split
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(lo);
    }

    /// Forgets the mark of the window starting at `lo` (it is done).
    pub(crate) fn clear_split(&self, lo: u32) {
        self.split
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&lo);
    }

    /// The bytes to reserve for `chunk`: `estimate`, and at least [`RETRY_RESERVE_BYTES`] for a window that
    /// descends from a too-large response (spec 06 section 8.3).
    pub(crate) fn reserve_for(&self, chunk: Chunk, estimate: u64) -> u64 {
        let retry = self
            .split
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&chunk.lo);
        if retry {
            estimate.max(RETRY_RESERVE_BYTES)
        } else {
            estimate
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work() -> AttachWork {
        AttachWork::new(vec![3, 4, 9, 10, 11, 40])
    }

    #[test]
    fn the_expected_uids_are_the_worklist_entries_inside_the_range() {
        let w = work();
        assert_eq!(w.rows(), 6);
        assert_eq!(w.expected(Chunk { lo: 3, hi: 40 }), [3, 4, 9, 10, 11, 40]);
        assert_eq!(w.expected(Chunk { lo: 5, hi: 10 }), [9, 10]);
        assert_eq!(w.expected(Chunk { lo: 12, hi: 39 }), <[u32; 0]>::default());
        assert_eq!(w.expected(Chunk { lo: 41, hi: 50 }), <[u32; 0]>::default());
        assert_eq!(w.expected(Chunk { lo: 1, hi: 3 }), [3]);
    }

    #[test]
    fn a_split_window_reserves_the_retry_bytes_until_it_is_cleared() {
        let w = work();
        let c = Chunk { lo: 9, hi: 11 };
        assert_eq!(w.reserve_for(c, 1_500), 1_500);
        w.mark_split(9);
        assert_eq!(w.reserve_for(c, 1_500), RETRY_RESERVE_BYTES);
        assert_eq!(
            w.reserve_for(c, 2 * RETRY_RESERVE_BYTES),
            2 * RETRY_RESERVE_BYTES
        );
        w.clear_split(9);
        assert_eq!(w.reserve_for(c, 1_500), 1_500);
    }

    #[test]
    fn the_split_cap_follows_from_the_limits() {
        // 256 rows x (13 halvings of 5,000 rows + 1 narrowing); the default 1,000-row window needs 10 + 1.
        assert_eq!(MAX_WINDOW_SPLITS, 256 * 14);
        let w = work();
        w.add_split();
        assert_eq!(w.splits_made(), 1);
    }

    #[test]
    fn the_oversized_count_only_grows() {
        let w = work();
        assert_eq!(w.oversized_rows(), 0);
        w.add_oversized();
        w.add_oversized();
        assert_eq!(w.oversized_rows(), 2);
    }
}
