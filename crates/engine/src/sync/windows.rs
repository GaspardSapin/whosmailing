//! Window splitting and byte reservations of the sync stages (spec 05 sections 7.4, 7.5, 7.7 and D12).
//!
//! Pure: no I/O, no clock. The widths are parameters so that a test can use small windows; the production values
//! are the constants of `whosmailing-imap`, which the command grammar also enforces as maxima.

use whosmailing_imap::{CHANGES_WINDOW_UIDS, SEARCH_WINDOW_UIDS};

use crate::scan::{PlanError, windows};

/// Smallest byte reservation of a changes window (1 MiB), used until a mean exists (spec 05 section 7.7).
pub(crate) const MIN_CHANGES_RESERVE: u64 = 1024 * 1024;
/// Bytes reserved per UID of a search window: a UID is at most 10 digits and a space, 8 on average.
pub(crate) const SEARCH_BYTES_PER_UID: u64 = 8;
/// Bytes reserved per message of a recovery fetch (the step-4 header response, about 400 B).
pub(crate) const RECOVERY_BYTES_PER_MESSAGE: u64 = 400;

/// The windows of the changes stage: `1..=known_hi` cut into windows of `width` UIDs, `width` capped at
/// [`CHANGES_WINDOW_UIDS`] (the widest `UidRange`).
///
/// Output: inclusive ascending disjoint pairs covering the range exactly; empty when `known_hi == 0`.
///
/// # Errors
/// `BadBounds` (`width == 0`), `TooMany` (more than the plan limit of windows, cannot happen at the production
/// width for a `u32` UID).
pub(crate) fn changes_windows(known_hi: u32, width: u32) -> Result<Vec<(u32, u32)>, PlanError> {
    windows(1, known_hi, width.min(CHANGES_WINDOW_UIDS))
}

/// The windows of the search stage: `1..=uid_next - 1` cut into windows of `width` UIDs, `width` capped at
/// [`SEARCH_WINDOW_UIDS`] (so that an answer stays under the line cap).
///
/// Output: as [`changes_windows`]; empty when `uid_next <= 1`.
///
/// # Errors
/// `BadBounds` (`width == 0`), `TooMany`.
pub(crate) fn search_windows(uid_next: u32, width: u32) -> Result<Vec<(u32, u32)>, PlanError> {
    windows(1, uid_next.saturating_sub(1), width.min(SEARCH_WINDOW_UIDS))
}

/// The bytes to reserve before sending a changes window: the mean of the windows so far, at least
/// [`MIN_CHANGES_RESERVE`]. Input: that mean, `None` for the first window.
pub(crate) fn changes_reserve(previous_mean: Option<u64>) -> u64 {
    previous_mean.map_or(MIN_CHANGES_RESERVE, |m| m.max(MIN_CHANGES_RESERVE))
}

/// The bytes to reserve before sending the search of window `lo..=hi`: [`SEARCH_BYTES_PER_UID`] per UID of the
/// window (160,000 for a full window). Saturating; `lo > hi` reserves nothing.
pub(crate) fn search_reserve(lo: u32, hi: u32) -> u64 {
    if lo > hi {
        return 0;
    }
    let width = u64::from(hi) - u64::from(lo) + 1;
    width.saturating_mul(SEARCH_BYTES_PER_UID)
}

/// The bytes to reserve before a recovery fetch of `listed` messages: [`RECOVERY_BYTES_PER_MESSAGE`] each.
pub(crate) fn recovery_reserve(listed: u64) -> u64 {
    listed.saturating_mul(RECOVERY_BYTES_PER_MESSAGE)
}

/// Groups the UIDs Gmail lists and the database lacks into ranges to fetch (spec 05 section 7.5 step 6).
///
/// Inputs: `missing` (ascending, a subset of `server`), `server` (the ascending UIDs Gmail listed in the same
/// window) and `max_width` (UIDs per range, at least 1). Two missing UIDs share a range when they are
/// consecutive in `server`, so the holes of UIDs Gmail does not have cost nothing and no message the database
/// already has is fetched again; a range never spans more than `max_width` UIDs. A UID that is not in `server`
/// (a caller bug) gets a range of its own.
///
/// Output: inclusive ascending disjoint `(lo, hi)` pairs covering every missing UID.
pub(crate) fn recovery_ranges(missing: &[u32], server: &[u32], max_width: u32) -> Vec<(u32, u32)> {
    let max_width = max_width.max(1);
    let mut out: Vec<(u32, u32)> = Vec::new();
    // `server` position of the last missing UID put in the open range.
    let mut last_pos: Option<usize> = None;
    for &uid in missing {
        let pos = server.binary_search(&uid).ok();
        let extends = match (out.last(), last_pos, pos) {
            (Some(&(lo, _)), Some(prev), Some(now)) => now == prev + 1 && uid - lo < max_width,
            _ => false,
        };
        match out.last_mut() {
            Some(range) if extends => range.1 = uid,
            _ => out.push((uid, uid)),
        }
        last_pos = pos;
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use proptest::prelude::*;

    use super::*;

    #[test]
    fn production_windows_follow_the_spec_figures() {
        // 1.5M UIDs: 15 changes windows and 75 search windows (spec 05 D12).
        assert_eq!(
            changes_windows(1_500_000, CHANGES_WINDOW_UIDS)
                .unwrap()
                .len(),
            15
        );
        assert_eq!(
            search_windows(1_500_001, SEARCH_WINDOW_UIDS).unwrap().len(),
            75
        );
        let first = changes_windows(250_000, CHANGES_WINDOW_UIDS).unwrap();
        assert_eq!(
            first,
            vec![(1, 100_000), (100_001, 200_000), (200_001, 250_000)]
        );
    }

    #[test]
    fn widths_are_capped_at_the_grammar_maxima() {
        let w = changes_windows(300_000, u32::MAX).unwrap();
        assert!(w.iter().all(|&(lo, hi)| hi - lo < CHANGES_WINDOW_UIDS));
        let w = search_windows(300_001, u32::MAX).unwrap();
        assert!(w.iter().all(|&(lo, hi)| hi - lo < SEARCH_WINDOW_UIDS));
    }

    #[test]
    fn an_empty_mailbox_has_no_window() {
        assert_eq!(changes_windows(0, 100).unwrap(), Vec::new());
        assert_eq!(search_windows(0, 100).unwrap(), Vec::new());
        assert_eq!(search_windows(1, 100).unwrap(), Vec::new());
        assert_eq!(search_windows(2, 100).unwrap(), vec![(1, 1)]);
    }

    #[test]
    fn a_zero_width_is_refused() {
        assert_eq!(changes_windows(10, 0), Err(PlanError::BadBounds));
        assert_eq!(search_windows(10, 0), Err(PlanError::BadBounds));
    }

    #[test]
    fn reservations_follow_section_7_7() {
        assert_eq!(changes_reserve(None), 1024 * 1024);
        assert_eq!(changes_reserve(Some(10)), 1024 * 1024, "never below 1 MiB");
        assert_eq!(changes_reserve(Some(5_000_000)), 5_000_000);
        assert_eq!(search_reserve(1, SEARCH_WINDOW_UIDS), 160_000);
        assert_eq!(search_reserve(5, 5), 8);
        assert_eq!(search_reserve(6, 5), 0);
        assert_eq!(search_reserve(1, u32::MAX), 8 * u64::from(u32::MAX));
        assert_eq!(recovery_reserve(10_000), 4_000_000);
        assert_eq!(recovery_reserve(u64::MAX), u64::MAX);
    }

    #[test]
    fn recovery_ranges_skip_the_holes_gmail_does_not_have() {
        // Gmail lists 10 11 12 20 21 30; the database has 11 and 21.
        let server = [10, 11, 12, 20, 21, 30];
        let missing = [10, 12, 20, 30];
        // 10 and 12 are not consecutive in the list (11 sits between them, and the database has it): two
        // ranges. 12 and 20 are consecutive in the list: the hole of UIDs Gmail lacks between them is free.
        assert_eq!(
            recovery_ranges(&missing, &server, 100),
            vec![(10, 10), (12, 20), (30, 30)]
        );
        // Everything missing: consecutive in the list means one range, even across a hole of UIDs Gmail lacks.
        let all = [10, 11, 12, 20, 21, 30];
        assert_eq!(recovery_ranges(&all, &server, 100), vec![(10, 30)]);
        assert_eq!(
            recovery_ranges(&all, &server, 3),
            vec![(10, 12), (20, 21), (30, 30)]
        );
    }

    #[test]
    fn recovery_ranges_respect_the_width() {
        let server: Vec<u32> = (1..=10).collect();
        assert_eq!(
            recovery_ranges(&server, &server, 4),
            vec![(1, 4), (5, 8), (9, 10)]
        );
        assert_eq!(
            recovery_ranges(&server, &server, 0),
            recovery_ranges(&server, &server, 1)
        );
        assert_eq!(recovery_ranges(&[], &server, 4), Vec::new());
    }

    #[test]
    fn recovery_ranges_give_a_stray_uid_its_own_range() {
        assert_eq!(recovery_ranges(&[5, 6], &[], 10), vec![(5, 5), (6, 6)]);
    }

    proptest! {
        /// Windows cover the range exactly, ascending and disjoint, each at most `width` wide.
        #[test]
        fn windows_partition_the_range(known_hi in 0u32..5_000, width in 1u32..300) {
            let w = changes_windows(known_hi, width).unwrap();
            let mut next = 1u32;
            for &(lo, hi) in &w {
                prop_assert_eq!(lo, next);
                prop_assert!(hi >= lo && hi - lo < width);
                next = hi + 1;
            }
            prop_assert_eq!(next, known_hi + 1);
        }

        /// The recovery ranges contain every missing UID, contain no UID of `server` that is not missing, and
        /// never exceed the width.
        #[test]
        fn recovery_ranges_hold_exactly_the_missing_uids(
            server in proptest::collection::btree_set(1u32..400, 0..120),
            pick in proptest::collection::vec(any::<bool>(), 120),
            width in 1u32..40,
        ) {
            let server: Vec<u32> = server.into_iter().collect();
            let missing: Vec<u32> = server
                .iter()
                .zip(pick.iter().cycle())
                .filter(|(_, p)| **p)
                .map(|(u, _)| *u)
                .collect();
            let ranges = recovery_ranges(&missing, &server, width);
            let wanted: BTreeSet<u32> = missing.iter().copied().collect();
            let mut covered: BTreeSet<u32> = BTreeSet::new();
            let mut prev_hi = 0;
            for &(lo, hi) in &ranges {
                prop_assert!(lo > prev_hi && hi >= lo && hi - lo < width);
                prev_hi = hi;
                // The listed UIDs inside the range are all missing: nothing present is fetched again.
                for u in server.iter().filter(|u| (lo..=hi).contains(u)) {
                    prop_assert!(wanted.contains(u), "{u} is listed and present but inside {lo}..={hi}");
                    covered.insert(*u);
                }
            }
            prop_assert_eq!(covered, wanted);
        }
    }
}
