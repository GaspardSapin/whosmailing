//! The plan of an attachments pass (spec 06 D11 and section 8.2): the worklist of live rows without
//! `ATTACH_SCANNED`, read from the model, and its cut into windows.
//!
//! Pure: no I/O, no clock. A window is a run of consecutive unscanned UIDs, so a resume after an interruption
//! does not refetch what is already scanned: the plan is derived from the flags, never from a stored list.

use whosmailing_imap::{STRUCTURE_WINDOW_UIDS, UidRange};
use whosmailing_model::{Flags, Model, ModelError};

use crate::scan::PlanError;

/// Two unscanned UIDs more than this far apart end a window, so that a scanned island between them is not
/// refetched (spec 06 D11).
pub(crate) const GAP_SPLIT_UIDS: u32 = 256;
/// Most windows a plan may hold; more is `MailboxTooLarge` (cannot happen below 10M rows with 50-row windows).
pub(crate) const MAX_WINDOWS: usize = 200_000;

/// What the model says about one mailbox's rows (both counts exclude `SPAM`, `TRASH` and `TOMBSTONE` rows: the
/// rows the treemap aggregates, so that "scanned of total" in the detail panel compares like with like).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LiveCounts {
    /// Live rows of the mailbox.
    pub live_rows: u64,
    /// Of those, rows without `ATTACH_SCANNED`.
    pub unscanned_live: u64,
}

/// One window of the pass: an inclusive UID range, and which of the sorted unscanned UIDs it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AttachWindow {
    /// The UID range to fetch (`first UID ..= last UID` of the window, at most `max_uids` wide).
    pub range: UidRange,
    /// Index, in the sorted UID list the plan was made from, of the window's first UID.
    pub first: u32,
    /// Number of rows (unscanned UIDs) the window holds, at least 1.
    pub rows: u32,
}

impl AttachWindow {
    /// The window's expected UIDs: its slice of the list the plan was made from (empty if `uids` is not that
    /// list). The run itself finds a window's rows by range (`AttachWork::expected`), so only the tests use it.
    #[cfg(test)]
    pub(crate) fn expected<'a>(&self, uids: &'a [u32]) -> &'a [u32] {
        let first = self.first as usize;
        let end = first.saturating_add(self.rows as usize);
        uids.get(first..end).unwrap_or(&[])
    }
}

/// `true` when a row of mailbox `mailbox` is live.
fn is_live(src: u16, flags: u16, mailbox: u16) -> bool {
    src == mailbox && flags & Flags::EXCLUDED == 0
}

/// Counts the live rows of `mailbox` and those without `ATTACH_SCANNED`, in one pass over the columns.
///
/// Inputs: the model (a read lock held by the caller) and the mailbox id (the model's `src`). Output: the counts.
pub(crate) fn live_counts(model: &Model, mailbox: u16) -> LiveCounts {
    let cols = model.columns();
    let mut counts = LiveCounts::default();
    for (&src, &flags) in cols.src().iter().zip(cols.flags()) {
        if is_live(src, flags, mailbox) {
            counts.live_rows += 1;
            if flags & Flags::ATTACH_SCANNED == 0 {
                counts.unscanned_live += 1;
            }
        }
    }
    counts
}

/// The worklist: the UIDs of the live rows of `mailbox` without `ATTACH_SCANNED`, sorted ascending, no
/// duplicate (a UID that has two live rows is listed once).
///
/// Inputs: the model, the mailbox id, and `out`, which is cleared first and reused (its capacity is kept).
///
/// Errors: `ModelError::OutOfMemory` when the list cannot be allocated (nothing is left in `out`).
pub(crate) fn unscanned_uids(
    model: &Model,
    mailbox: u16,
    out: &mut Vec<u32>,
) -> Result<(), ModelError> {
    out.clear();
    let counts = live_counts(model, mailbox);
    let wanted = usize::try_from(counts.unscanned_live).unwrap_or(usize::MAX);
    out.try_reserve_exact(wanted)?;
    let cols = model.columns();
    for ((&src, &flags), &uid) in cols.src().iter().zip(cols.flags()).zip(cols.uid()) {
        if is_live(src, flags, mailbox) && flags & Flags::ATTACH_SCANNED == 0 {
            out.push(uid);
        }
    }
    // Rows are usually in UID order already (a reloaded scan); a sync appends out of order.
    if !out.is_sorted() {
        out.sort_unstable();
    }
    out.dedup();
    Ok(())
}

/// Cuts the sorted worklist into windows (spec 06 D11).
///
/// A window closes when it holds `rows` rows, when adding the next UID would make its range wider than
/// `max_uids`, or when the next UID is more than `gap_split` above the previous one (so 1 splits at every hole
/// and 0 even between neighbours). Together the windows
/// cover `uids` exactly once, in ascending order, with no overlap, each non-empty and within bounds. Shuffling
/// and queueing are the caller's (step 4's).
///
/// Inputs: `uids` strictly ascending and non-zero (`unscanned_uids`), `rows >= 1`, `max_uids` in
/// `1..=STRUCTURE_WINDOW_UIDS`, `gap_split` (any value; 0 splits at every hole).
///
/// Errors: `PlanError::BadBounds` (`rows` or `max_uids` out of range, a UID list that is not strictly ascending
/// or holds 0), `PlanError::TooMany` (more than [`MAX_WINDOWS`] windows; nothing is returned).
pub(crate) fn plan_windows(
    uids: &[u32],
    rows: u32,
    max_uids: u32,
    gap_split: u32,
) -> Result<Vec<AttachWindow>, PlanError> {
    if rows == 0 || max_uids == 0 || max_uids > STRUCTURE_WINDOW_UIDS {
        return Err(PlanError::BadBounds);
    }
    if uids.first() == Some(&0) || !uids.windows(2).all(|w| matches!(w, [a, b] if a < b)) {
        return Err(PlanError::BadBounds);
    }
    let mut out: Vec<AttachWindow> = Vec::new();
    // Lower bound of the window count (`ceil(n / rows)`): reserved up front so that the usual plan allocates once.
    let lower_bound = uids.len().div_ceil(rows as usize);
    out.try_reserve_exact(lower_bound.min(MAX_WINDOWS))
        .map_err(|_| PlanError::TooMany)?;

    // The open window: index of its first UID, its first UID, its last UID and its row count.
    let mut open: Option<(usize, u32, u32, u32)> = None;
    for (index, &uid) in uids.iter().enumerate() {
        if let Some((first, lo, last, n)) = open {
            let fits = n < rows
                && uid - lo < max_uids // width = uid - lo + 1 <= max_uids
                && uid - last <= gap_split;
            if fits {
                open = Some((first, lo, uid, n + 1));
                continue;
            }
            push_window(&mut out, first, lo, last, n)?;
        }
        open = Some((index, uid, uid, 1));
    }
    if let Some((first, lo, last, n)) = open {
        push_window(&mut out, first, lo, last, n)?;
    }
    Ok(out)
}

/// Appends one closed window.
fn push_window(
    out: &mut Vec<AttachWindow>,
    first: usize,
    lo: u32,
    hi: u32,
    rows: u32,
) -> Result<(), PlanError> {
    if out.len() >= MAX_WINDOWS {
        return Err(PlanError::TooMany);
    }
    let range = UidRange::new(lo, hi).ok_or(PlanError::BadBounds)?;
    let first = u32::try_from(first).map_err(|_| PlanError::TooMany)?;
    out.push(AttachWindow { range, first, rows });
    Ok(())
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use whosmailing_model::{MessageInput, PartyInput};

    use super::*;

    const DEFAULT_ROWS: u32 = 1_000;
    const DEFAULT_UIDS: u32 = 20_000;

    fn windows(uids: &[u32], rows: u32, max_uids: u32, gap: u32) -> Vec<(u32, u32, u32, u32)> {
        plan_windows(uids, rows, max_uids, gap)
            .unwrap()
            .iter()
            .map(|w| (w.range.lo(), w.range.hi(), w.first, w.rows))
            .collect()
    }

    // ---- plan_windows ----

    #[test]
    fn an_empty_list_has_no_window() {
        assert!(windows(&[], 50, 100, 256).is_empty());
    }

    #[test]
    fn consecutive_uids_split_at_the_row_cap() {
        let uids: Vec<u32> = (1..=120).collect();
        assert_eq!(
            windows(&uids, 50, DEFAULT_UIDS, 256),
            [(1, 50, 0, 50), (51, 100, 50, 50), (101, 120, 100, 20)]
        );
    }

    #[test]
    fn a_hole_wider_than_the_gap_split_ends_the_window() {
        // 256 above the previous UID stays in the window, 257 starts a new one.
        let uids = [10, 11, 12, 12 + 256, 12 + 256 + 257];
        assert_eq!(
            windows(&uids, 1_000, DEFAULT_UIDS, 256),
            [(10, 268, 0, 4), (525, 525, 4, 1)]
        );
        let uids = [10, 11, 12, 12 + 257, 12 + 258];
        assert_eq!(
            windows(&uids, 1_000, DEFAULT_UIDS, 256),
            [(10, 12, 0, 3), (269, 270, 3, 2)]
        );
    }

    #[test]
    fn the_uid_span_cap_ends_the_window() {
        // Holes of 100 (inside the gap split) add up to a range wider than 1,000.
        let uids: Vec<u32> = (0..30).map(|i| 1 + i * 100).collect();
        let w = windows(&uids, 1_000, 1_000, 256);
        assert_eq!(w.first().copied(), Some((1, 901, 0, 10)));
        for &(lo, hi, _, _) in &w {
            assert!(hi - lo < 1_000, "width {} of {lo}..={hi}", hi - lo + 1);
        }
        // A range of exactly `max_uids` UIDs fits.
        assert_eq!(
            windows(&[1, 1_000], 1_000, 1_000, 2_000),
            [(1, 1_000, 0, 2)]
        );
        assert_eq!(
            windows(&[1, 1_001], 1_000, 1_000, 2_000),
            [(1, 1, 0, 1), (1_001, 1_001, 1, 1)]
        );
    }

    #[test]
    fn a_gap_split_of_one_splits_at_every_hole_and_zero_even_between_neighbours() {
        assert_eq!(
            windows(&[1, 2, 4, 5, 6, 9], 100, 100, 1),
            [(1, 2, 0, 2), (4, 6, 2, 3), (9, 9, 5, 1)]
        );
        assert_eq!(windows(&[1, 2, 3], 100, 100, 0).len(), 3);
    }

    #[test]
    fn a_single_uid_is_one_window() {
        assert_eq!(
            windows(&[7], DEFAULT_ROWS, DEFAULT_UIDS, 256),
            [(7, 7, 0, 1)]
        );
        assert_eq!(
            windows(&[u32::MAX], DEFAULT_ROWS, DEFAULT_UIDS, 256),
            [(u32::MAX, u32::MAX, 0, 1)]
        );
    }

    #[test]
    fn bounds_are_checked() {
        let bad = Err(PlanError::BadBounds);
        assert_eq!(plan_windows(&[1], 0, 10, 1).map(|_| ()), bad);
        assert_eq!(plan_windows(&[1], 1, 0, 1).map(|_| ()), bad);
        assert_eq!(
            plan_windows(&[1], 1, STRUCTURE_WINDOW_UIDS + 1, 1).map(|_| ()),
            bad
        );
        assert_eq!(plan_windows(&[0, 1], 1, 10, 1).map(|_| ()), bad, "UID 0");
        assert_eq!(
            plan_windows(&[2, 1], 1, 10, 1).map(|_| ()),
            bad,
            "descending"
        );
        assert_eq!(
            plan_windows(&[1, 1], 1, 10, 1).map(|_| ()),
            bad,
            "duplicate"
        );
        assert!(plan_windows(&[1, 2], 1, STRUCTURE_WINDOW_UIDS, 1).is_ok());
    }

    #[test]
    fn too_many_windows_is_refused() {
        // 200,001 UIDs, one per window.
        let uids: Vec<u32> = (1..=u32::try_from(MAX_WINDOWS).unwrap() + 1).collect();
        assert_eq!(
            plan_windows(&uids, 1, DEFAULT_UIDS, 256).map(|_| ()),
            Err(PlanError::TooMany)
        );
        assert_eq!(
            plan_windows(&uids[..MAX_WINDOWS], 1, DEFAULT_UIDS, 256)
                .map(|w| w.len())
                .unwrap(),
            MAX_WINDOWS
        );
    }

    #[test]
    fn expected_is_the_windows_slice() {
        let uids = [5, 6, 7, 400, 401];
        let plan = plan_windows(&uids, 2, DEFAULT_UIDS, 256).unwrap();
        let slices: Vec<&[u32]> = plan.iter().map(|w| w.expected(&uids)).collect();
        assert_eq!(slices, [&[5, 6][..], &[7][..], &[400, 401][..]]);
        assert!(plan[0].expected(&[]).is_empty(), "not the list of the plan");
    }

    proptest! {
        /// The windows cover the input exactly once, in order, within every bound.
        #[test]
        fn windows_partition_the_input(
            gaps in proptest::collection::vec(1u32..700, 0..400),
            rows in 1u32..80,
            max_uids in 1u32..3_000,
            gap_split in 0u32..600,
        ) {
            let mut uid = 0u32;
            let uids: Vec<u32> = gaps.iter().map(|g| { uid += g; uid }).collect();
            let plan = plan_windows(&uids, rows, max_uids, gap_split).unwrap();
            let mut next = 0usize;
            let mut prev_hi = 0u32;
            for w in &plan {
                prop_assert_eq!(w.first as usize, next, "contiguous, ascending, no overlap");
                prop_assert!(w.rows >= 1 && w.rows <= rows);
                let held = w.expected(&uids);
                prop_assert_eq!(held.len(), w.rows as usize);
                prop_assert_eq!(held.first().copied(), Some(w.range.lo()));
                prop_assert_eq!(held.last().copied(), Some(w.range.hi()));
                prop_assert!(w.range.hi() - w.range.lo() < max_uids);
                prop_assert!(w.range.lo() > prev_hi);
                for pair in held.windows(2) {
                    prop_assert!(pair[1] - pair[0] <= gap_split);
                }
                prev_hi = w.range.hi();
                next += w.rows as usize;
            }
            prop_assert_eq!(next, uids.len(), "everything is covered");
        }

        /// A window is only closed for a reason: merging two neighbours would break a bound.
        #[test]
        fn windows_are_maximal(
            gaps in proptest::collection::vec(1u32..400, 1..300),
            rows in 1u32..60,
            max_uids in 1u32..2_000,
            gap_split in 0u32..300,
        ) {
            let mut uid = 0u32;
            let uids: Vec<u32> = gaps.iter().map(|g| { uid += g; uid }).collect();
            let plan = plan_windows(&uids, rows, max_uids, gap_split).unwrap();
            for pair in plan.windows(2) {
                let (a, b) = (&pair[0], &pair[1]);
                let too_many = a.rows == rows;
                let too_wide = b.range.lo() - a.range.lo() >= max_uids;
                let too_far = b.range.lo() - a.range.hi() > gap_split;
                prop_assert!(too_many || too_wide || too_far, "{a:?} and {b:?} could be one window");
            }
        }
    }

    /// B4 of spec 06 section 14 is measured in release by the bench; here only the shape at a million rows.
    #[test]
    fn a_million_dense_uids_make_a_thousand_windows() {
        let uids: Vec<u32> = (1..=1_000_000).collect();
        let plan = plan_windows(&uids, DEFAULT_ROWS, DEFAULT_UIDS, GAP_SPLIT_UIDS).unwrap();
        assert_eq!(plan.len(), 1_000);
        assert!(plan.iter().all(|w| w.rows == DEFAULT_ROWS));
    }

    // ---- the worklist from the model ----

    const PARTY: PartyInput<'static> = PartyInput {
        addr: "a@b.com",
        name: "",
        host: "b.com",
        domain: "b.com",
    };

    fn row(src: u16, uid: u32, flags: u16) -> MessageInput<'static> {
        MessageInput {
            src,
            uid,
            gm_msgid: u64::from(uid),
            size: 100,
            day: 18_000,
            flags: Flags(flags),
            labels: &[],
            party: Some(PARTY),
        }
    }

    /// A model of `rows` (`src`, `uid`, flags); a `TOMBSTONE` flag is applied after the append, which strips it.
    fn model_of(rows: &[(u16, u32, u16)]) -> Model {
        let mut m = Model::new();
        let msgs: Vec<_> = rows.iter().map(|&(s, u, f)| row(s, u, f)).collect();
        m.append(&msgs);
        for (i, &(_, _, flags)) in rows.iter().enumerate() {
            if flags & Flags::TOMBSTONE != 0 {
                m.tombstone(u32::try_from(i).unwrap()).unwrap();
            }
        }
        m
    }

    #[test]
    fn the_worklist_is_the_live_unscanned_rows_of_the_mailbox_sorted() {
        let m = model_of(&[
            (1, 30, 0),
            (1, 10, 0),
            (1, 20, Flags::ATTACH_SCANNED),
            (1, 21, Flags::ATTACH_SCANNED | Flags::HAS_ATTACHMENT),
            (2, 5, 0),
            (1, 40, Flags::SPAM),
            (1, 41, Flags::TRASH),
            (1, 42, Flags::SEEN | Flags::SENT),
            (1, 50, Flags::TOMBSTONE),
        ]);
        let mut out = vec![999];
        unscanned_uids(&m, 1, &mut out).unwrap();
        assert_eq!(
            out,
            [10, 30, 42],
            "sorted, scanned and excluded rows left out, other mailbox left out"
        );
        unscanned_uids(&m, 2, &mut out).unwrap();
        assert_eq!(out, [5]);
        unscanned_uids(&m, 9, &mut out).unwrap();
        assert!(out.is_empty());
        let c = live_counts(&m, 1);
        assert_eq!(
            c,
            LiveCounts {
                live_rows: 5,
                unscanned_live: 3
            }
        );
        assert_eq!(live_counts(&m, 9), LiveCounts::default());
    }

    #[test]
    fn a_duplicated_uid_is_listed_once_and_a_tombstoned_twin_is_ignored() {
        let m = model_of(&[(1, 7, Flags::TOMBSTONE), (1, 7, 0), (1, 8, 0), (1, 8, 0)]);
        let mut out = Vec::new();
        unscanned_uids(&m, 1, &mut out).unwrap();
        assert_eq!(out, [7, 8]);
    }

    #[test]
    fn the_worklist_shrinks_as_rows_are_scanned() {
        let mut m = model_of(&[(1, 1, 0), (1, 2, 0), (1, 3, 0)]);
        let mut out = Vec::new();
        unscanned_uids(&m, 1, &mut out).unwrap();
        assert_eq!(out, [1, 2, 3]);
        m.set_attachments(1, whosmailing_model::AttachSummary::default())
            .unwrap();
        unscanned_uids(&m, 1, &mut out).unwrap();
        assert_eq!(out, [1, 3]);
        m.reset_attachments();
        unscanned_uids(&m, 1, &mut out).unwrap();
        assert_eq!(out, [1, 2, 3]);
    }

    #[test]
    fn the_worklist_feeds_the_plan() {
        let rows: Vec<(u16, u32, u16)> = (1..=300u32).map(|u| (0, u * 2, 0)).collect();
        let m = model_of(&rows);
        let mut out = Vec::new();
        unscanned_uids(&m, 0, &mut out).unwrap();
        let plan = plan_windows(&out, 50, DEFAULT_UIDS, GAP_SPLIT_UIDS).unwrap();
        assert_eq!(plan.len(), 6);
        assert_eq!(plan.iter().map(|w| w.rows).sum::<u32>(), 300);
    }
}
