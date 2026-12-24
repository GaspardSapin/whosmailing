//! The plan of a scan: fixed UID windows over `1..=UIDNEXT-1`, and the shuffle of the work queue (spec
//! `docs/specs/04-scan.md` sections 6.3 and D2). Pure: no I/O, no clock, no allocation beyond the returned list.

use std::time::Duration;

/// Widest window of UIDs one chunk may span (the IMAP layer refuses 100,000 and more).
pub const MAX_WINDOW: u32 = 10_000;
/// Most chunks a plan may hold (`MailboxTooLarge` above).
pub const MAX_CHUNKS: usize = 200_000;
/// The sparsest mailbox the window formula distinguishes: density is clamped to `1 / MAX_SPARSITY`.
const MAX_SPARSITY: u64 = 1_000;

/// Why a plan could not be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    /// More than [`MAX_CHUNKS`] chunks would be needed.
    #[error("the plan needs more than {MAX_CHUNKS} chunks")]
    TooMany,
    /// A window of 0 UIDs, or a first UID of 0 (UIDs start at 1).
    #[error("invalid plan bounds")]
    BadBounds,
}

/// The number of UIDs of one window: `clamp(ceil(target / density), 1, MAX_WINDOW)` with
/// `density = exists / (uid_next - 1)` clamped to `[1/1000, 1]`, so a window holds about `target` messages.
///
/// Inputs: `EXISTS`, `UIDNEXT` and the target messages per chunk (0 counts as 1). Output: the window width,
/// always `1..=MAX_WINDOW`. An empty mailbox (`exists == 0`) or `uid_next <= 1` has the widest window.
pub fn window_for(exists: u32, uid_next: u32, target: u32) -> u32 {
    let target = u64::from(target.max(1));
    let span = u64::from(uid_next.saturating_sub(1));
    if exists == 0 || span == 0 {
        return MAX_WINDOW;
    }
    let exists = u64::from(exists);
    // ceil(target * span / exists), the density clamped to at most 1 (window >= target) and at least 1/1000.
    let wide = (target * span).div_ceil(exists);
    let window = wide.clamp(target, target * MAX_SPARSITY);
    u32::try_from(window.min(u64::from(MAX_WINDOW))).unwrap_or(MAX_WINDOW)
}

/// The messages a window of `window_uids` UIDs is expected to hold: `ceil(window_uids * exists / span)`,
/// at most `window_uids`. Used for the daily-budget estimate of a chunk.
pub fn expected_messages(window_uids: u32, exists: u32, uid_next: u32) -> u32 {
    let span = u64::from(uid_next.saturating_sub(1));
    if span == 0 {
        return 0;
    }
    let n = (u64::from(window_uids) * u64::from(exists)).div_ceil(span);
    u32::try_from(n.min(u64::from(window_uids))).unwrap_or(window_uids)
}

/// The UID range still to plan: everything after the highest UID of the chunks that already exist (or from
/// UID 1 when there are none) up to `uid_next - 1`. `None` when nothing is left (spec 04 section 6.2 step 6).
pub fn range_to_plan(max_uid_hi: Option<u32>, uid_next: u32) -> Option<(u32, u32)> {
    let first = match max_uid_hi {
        Some(hi) => hi.checked_add(1)?,
        None => 1,
    };
    let last = uid_next.checked_sub(1)?;
    (first <= last).then_some((first, last))
}

/// `true` when the server's `UIDNEXT` is not above the highest UID of the chunks already planned: a `UIDNEXT`
/// can never go backwards inside one `UIDVALIDITY`, so the stored scan describes another mailbox (spec 05
/// section 7.1 and section 20 item 7; `range_to_plan` alone would read it as "nothing left to plan").
///
/// Inputs: `max_uid_hi` of the chunk table (`None` when nothing is planned) and the server's `UIDNEXT`.
/// Output: `true` for a regression. Nothing planned is never a regression.
pub fn uidnext_regressed(max_uid_hi: Option<u32>, uid_next: u32) -> bool {
    max_uid_hi.is_some_and(|hi| uid_next <= hi)
}

/// Cuts `first..=last` into windows of `window` UIDs: inclusive pairs, ascending, disjoint, covering the
/// range exactly (the last one may be shorter). `first > last` is an empty plan.
///
/// # Errors
/// `BadBounds` (`first == 0` or `window == 0`), `TooMany` (more than [`MAX_CHUNKS`] windows; checked before
/// anything is allocated).
pub fn windows(first: u32, last: u32, window: u32) -> Result<Vec<(u32, u32)>, PlanError> {
    if first == 0 || window == 0 {
        return Err(PlanError::BadBounds);
    }
    if first > last {
        return Ok(Vec::new());
    }
    let width = u64::from(last) - u64::from(first) + 1;
    let count = width.div_ceil(u64::from(window));
    if count > MAX_CHUNKS as u64 {
        return Err(PlanError::TooMany);
    }
    let mut out = Vec::new();
    out.try_reserve_exact(usize::try_from(count).unwrap_or(MAX_CHUNKS))
        .map_err(|_| PlanError::TooMany)?;
    let mut lo = u64::from(first);
    let last = u64::from(last);
    while lo <= last {
        let hi = (lo + u64::from(window) - 1).min(last);
        // Both fit u32: lo >= first >= 1 and hi <= last.
        out.push((
            u32::try_from(lo).unwrap_or(u32::MAX),
            u32::try_from(hi).unwrap_or(u32::MAX),
        ));
        lo = hi + 1;
    }
    Ok(out)
}

/// A `splitmix64` stream: the 15 lines of the reference generator, enough for a shuffle and a backoff jitter
/// (spec 04 section 14 rejects the `rand` crate).
#[derive(Clone, Debug)]
pub(crate) struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    /// A stream started from `seed`.
    pub(crate) fn new(seed: u64) -> SplitMix64 {
        SplitMix64 { state: seed }
    }

    /// The next 64 random bits.
    pub(crate) fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// A seed that differs between runs, for `ScanOptions::seed == None`: the wall clock in nanoseconds mixed
/// with the address of a stack value (no OS random source is needed to spread the first chunks).
pub fn random_seed() -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_nanos();
    let marker = 0u8;
    let addr = std::ptr::addr_of!(marker) as usize as u64;
    SplitMix64::new((nanos as u64) ^ addr.rotate_left(32)).next_u64()
}

/// Fisher-Yates shuffle of the chunk list, driven by a `splitmix64` stream: a permutation of the input,
/// deterministic in `seed` (the modulo bias is below 2^-44 for 200,000 items).
pub fn shuffle(chunks: &mut [(u32, u32)], seed: u64) {
    let mut rng = SplitMix64::new(seed);
    for i in (1..chunks.len()).rev() {
        let j = usize::try_from(rng.next_u64() % (i as u64 + 1)).unwrap_or(0);
        chunks.swap(i, j);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn window_for_dense_mailbox_is_the_target() {
        assert_eq!(window_for(10_000, 10_001, 5_000), 5_000);
        // Density above 1 (a lying EXISTS) never shrinks the window below the target.
        assert_eq!(window_for(50_000, 10_001, 5_000), 5_000);
    }

    #[test]
    fn window_for_sparse_mailbox_widens_up_to_the_maximum() {
        assert_eq!(window_for(12_000, 20_000, 5_000), 8_333);
        assert_eq!(window_for(10, 1_000_000, 5_000), MAX_WINDOW);
        assert_eq!(window_for(0, 1_000_000, 5_000), MAX_WINDOW);
        assert_eq!(window_for(5, 1, 5_000), MAX_WINDOW);
    }

    /// The default target (1,000 messages): 12,500 messages among 20,000 UIDs are cut into 13 chunks (3 at
    /// 5,000), and 1,000,000 messages among 1,500,000 UIDs into 1,000. 10,000,000 messages
    /// stay far below `MAX_CHUNKS`, so the cap does not move.
    #[test]
    fn the_default_target_makes_small_chunks() {
        let target = crate::scan::DEFAULT_CHUNK_MESSAGES;
        let window = window_for(12_500, 20_001, target);
        assert_eq!(window, 1_600);
        assert_eq!(windows(1, 20_000, window).unwrap().len(), 13);
        let window = window_for(1_000_000, 1_500_001, target);
        assert_eq!(window, 1_500);
        assert_eq!(windows(1, 1_500_000, window).unwrap().len(), 1_000);
        let window = window_for(10_000_000, 15_000_001, target);
        assert!(windows(1, 15_000_000, window).unwrap().len() <= MAX_CHUNKS / 10);
    }

    #[test]
    fn window_for_small_targets_of_the_tests() {
        assert_eq!(window_for(20_000, 30_001, 50), 75);
        assert_eq!(window_for(100, 101, 0), 1);
    }

    #[test]
    fn window_for_stays_in_bounds_on_extreme_inputs() {
        for exists in [0, 1, 2, u32::MAX] {
            for uid_next in [0, 1, 2, u32::MAX] {
                for target in [0, 1, 50, 10_000, u32::MAX] {
                    let w = window_for(exists, uid_next, target);
                    assert!(
                        (1..=MAX_WINDOW).contains(&w),
                        "{exists} {uid_next} {target}"
                    );
                }
            }
        }
    }

    #[test]
    fn expected_messages_follows_the_density() {
        assert_eq!(
            expected_messages(8_333, 12_000, 20_000),
            5_001,
            "rounded up"
        );
        assert_eq!(expected_messages(100, 10, 1), 0);
        assert_eq!(expected_messages(100, u32::MAX, 11), 100);
    }

    #[test]
    fn range_to_plan_is_the_tail_after_existing_chunks() {
        assert_eq!(range_to_plan(None, 101), Some((1, 100)));
        assert_eq!(range_to_plan(None, 1), None);
        assert_eq!(range_to_plan(Some(100), 101), None);
        assert_eq!(range_to_plan(Some(100), 151), Some((101, 150)));
        assert_eq!(range_to_plan(Some(u32::MAX), u32::MAX), None);
        assert_eq!(
            range_to_plan(Some(200), 101),
            None,
            "UIDNEXT went backwards"
        );
    }

    #[test]
    fn uidnext_regressed_only_when_it_is_not_above_the_planned_top() {
        assert!(!uidnext_regressed(None, 1), "nothing planned");
        assert!(
            !uidnext_regressed(None, 0),
            "nothing planned, whatever UIDNEXT"
        );
        assert!(!uidnext_regressed(Some(100), 101), "the usual case");
        assert!(!uidnext_regressed(Some(100), 500));
        assert!(
            uidnext_regressed(Some(100), 100),
            "UIDNEXT is one past the top"
        );
        assert!(uidnext_regressed(Some(200), 101));
        assert!(uidnext_regressed(Some(1), 0));
        assert!(uidnext_regressed(Some(u32::MAX), u32::MAX));
        // It is the exact complement of "range_to_plan is None because nothing is left" when hi + 1 == uid_next.
        assert_eq!(range_to_plan(Some(100), 101), None);
    }

    #[test]
    fn windows_cover_exactly() {
        assert_eq!(windows(1, 10, 4).unwrap(), vec![(1, 4), (5, 8), (9, 10)]);
        assert_eq!(windows(5, 5, 100).unwrap(), vec![(5, 5)]);
        assert_eq!(windows(6, 5, 3).unwrap(), Vec::new());
        assert_eq!(
            windows(u32::MAX - 1, u32::MAX, 1).unwrap(),
            vec![(u32::MAX - 1, u32::MAX - 1), (u32::MAX, u32::MAX)]
        );
    }

    #[test]
    fn windows_refuses_bad_bounds_and_too_many_chunks() {
        assert_eq!(windows(0, 10, 4), Err(PlanError::BadBounds));
        assert_eq!(windows(1, 10, 0), Err(PlanError::BadBounds));
        assert_eq!(windows(1, u32::MAX, 1), Err(PlanError::TooMany));
        assert_eq!(windows(1, 200_000, 1).unwrap().len(), MAX_CHUNKS);
        assert_eq!(windows(1, 200_001, 1), Err(PlanError::TooMany));
        assert_eq!(windows(1, u32::MAX, MAX_WINDOW), Err(PlanError::TooMany));
    }

    #[test]
    fn shuffle_is_deterministic_and_seed_dependent() {
        let base = windows(1, 1_000, 1).unwrap();
        let (mut a, mut b, mut c) = (base.clone(), base.clone(), base.clone());
        shuffle(&mut a, 7);
        shuffle(&mut b, 7);
        shuffle(&mut c, 8);
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, base);
        let mut empty: Vec<(u32, u32)> = Vec::new();
        shuffle(&mut empty, 1);
        let mut one = vec![(1, 2)];
        shuffle(&mut one, 1);
        assert_eq!(one, vec![(1, 2)]);
    }

    #[test]
    fn random_seeds_differ_between_calls_often_enough() {
        let seeds: std::collections::HashSet<u64> = (0..8).map(|_| random_seed()).collect();
        assert!(seeds.len() > 1);
    }

    proptest! {
        #[test]
        fn windows_are_disjoint_ascending_and_exact(
            first in 1u32..2_000_000,
            len in 0u32..400_000,
            window in 1u32..=MAX_WINDOW,
        ) {
            let last = first.saturating_add(len);
            match windows(first, last, window) {
                Ok(list) => {
                    prop_assert!(list.len() <= MAX_CHUNKS);
                    prop_assert_eq!(list.first().map(|w| w.0), Some(first));
                    prop_assert_eq!(list.last().map(|w| w.1), Some(last));
                    for pair in list.windows(2) {
                        prop_assert_eq!(pair[0].1 + 1, pair[1].0, "no gap, no overlap");
                    }
                    for (lo, hi) in &list {
                        prop_assert!(lo <= hi && hi - lo < window);
                    }
                }
                Err(e) => prop_assert_eq!(e, PlanError::TooMany),
            }
        }

        #[test]
        fn shuffle_is_a_permutation(n in 0usize..500, seed in any::<u64>()) {
            let mut v: Vec<(u32, u32)> = (0..n as u32).map(|i| (i * 2 + 1, i * 2 + 2)).collect();
            let mut sorted = v.clone();
            shuffle(&mut v, seed);
            v.sort_unstable();
            sorted.sort_unstable();
            prop_assert_eq!(v, sorted);
        }
    }

    /// P12 (spec 04 section 13): plan and shuffle of 200,000 chunks within 200 ms, asserted in release only.
    #[test]
    fn p12_plan_and_shuffle_of_200k_chunks() {
        let start = std::time::Instant::now();
        let mut chunks = windows(1, 200_000, 1).unwrap();
        shuffle(&mut chunks, 42);
        let elapsed = start.elapsed();
        assert_eq!(chunks.len(), MAX_CHUNKS);
        println!("P12: plan + shuffle of {MAX_CHUNKS} chunks in {elapsed:?}");
        if !cfg!(debug_assertions) {
            assert!(elapsed < Duration::from_millis(200), "{elapsed:?}");
        }
    }
}
