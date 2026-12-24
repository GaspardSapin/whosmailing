//! The deletion stage's arithmetic (spec 05 sections 7.5 and D3, D10, I18): the live local UIDs, the sorted-merge
//! difference with a `SEARCH` window, and the totals check that guards every local deletion.
//!
//! Pure: no I/O. `diff_window` and `totals_agree` decide what the sync may delete, so they are small and
//! proptested against a `BTreeSet`.

use whosmailing_model::{Flags, Model};

use crate::error::EngineError;

/// The fewest UIDs by which the server's list may differ from `EXISTS` before the sync refuses to delete.
pub(crate) const TOTALS_MIN_SLACK: u64 = 100;
/// The relative part of the same slack: `EXISTS / TOTALS_SLACK_DIVISOR` (2 %).
pub(crate) const TOTALS_SLACK_DIVISOR: u64 = 50;

/// The number of live rows (no `TOMBSTONE`) of mailbox `src` in `model`.
///
/// This is the `local` of the count gate (D10) and the "live rows" of `exists_count` and of the reserve sizing.
/// One pass over two columns, no allocation.
pub(crate) fn live_count(model: &Model, src: u16) -> u64 {
    let cols = model.columns();
    cols.src()
        .iter()
        .zip(cols.flags())
        .filter(|&(&s, &f)| s == src && f & Flags::TOMBSTONE == 0)
        .count() as u64
}

/// The live UIDs of mailbox `src`, strictly ascending (sorted when the rows are not already in order, duplicates
/// removed). About 4 MB and 50 ms at 1M rows.
///
/// Errors: `Store(Io(OutOfMemory))` when the vector cannot be allocated.
pub(crate) fn live_uids(model: &Model, src: u16) -> Result<Vec<u32>, EngineError> {
    let cols = model.columns();
    let mut out: Vec<u32> = Vec::new();
    out.try_reserve_exact(usize::try_from(live_count(model, src)).unwrap_or(usize::MAX))
        .map_err(|_| {
            EngineError::Store(whosmailing_store::StoreError::Io(std::io::Error::from(
                std::io::ErrorKind::OutOfMemory,
            )))
        })?;
    for ((&s, &f), &uid) in cols.src().iter().zip(cols.flags()).zip(cols.uid()) {
        if s == src && f & Flags::TOMBSTONE == 0 {
            out.push(uid);
        }
    }
    if !out.windows(2).all(|w| w.first() < w.get(1)) {
        out.sort_unstable();
        out.dedup();
    }
    Ok(out)
}

/// The part of the ascending list `local` whose UIDs are in `lo..=hi`.
pub(crate) fn local_window(local: &[u32], lo: u32, hi: u32) -> &[u32] {
    let start = local.partition_point(|&u| u < lo);
    let end = local.partition_point(|&u| u <= hi);
    local.get(start..end.max(start)).unwrap_or(&[])
}

/// Compares the local UIDs of one window with the UIDs the server listed for it, by a sorted merge, O(n).
///
/// Inputs: `local` and `server`, both strictly ascending and both restricted to the same window (the caller
/// takes [`local_window`], the search parser guarantees the server list is ascending and inside the window).
/// Outputs, appended in ascending order: `deleted` gets the UIDs the database has and the server does not list;
/// `missing` gets those the server lists and the database lacks. Nothing is removed from the vectors.
pub(crate) fn diff_window(
    local: &[u32],
    server: &[u32],
    deleted: &mut Vec<u32>,
    missing: &mut Vec<u32>,
) {
    let (mut i, mut j) = (0, 0);
    while let (Some(&l), Some(&s)) = (local.get(i), server.get(j)) {
        match l.cmp(&s) {
            std::cmp::Ordering::Less => {
                deleted.push(l);
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                missing.push(s);
                j += 1;
            }
            std::cmp::Ordering::Equal => {
                i += 1;
                j += 1;
            }
        }
    }
    deleted.extend(local.get(i..).unwrap_or(&[]));
    missing.extend(server.get(j..).unwrap_or(&[]));
}

/// Tombstones a deleted message of mailbox `src` per UID in `uids` (spec 05 D7, section 7.5 step 5): the row
/// leaves every query at once. A UID with no live row (unknown, or already tombstoned) is skipped.
///
/// Inputs: the model under its **write** lock, the mailbox and the UIDs the sync decided to remove. Output: the
/// `(mailbox, uid)` keys of the rows that were tombstoned, in the order of `uids`, for `Store::delete_messages`.
/// Never panics: a row id that the model rejects is skipped.
pub(crate) fn tombstone_uids(model: &mut Model, src: u16, uids: &[u32]) -> Vec<(u16, u32)> {
    let mut keys = Vec::new();
    for &uid in uids {
        let Some(row) = model.find_row(src, uid) else {
            continue;
        };
        let live = model
            .columns()
            .flags_of(row)
            .is_some_and(|f| !f.contains(Flags::TOMBSTONE));
        if live && model.tombstone(row).is_ok() {
            keys.push((src, uid));
        }
    }
    keys
}

/// `true` when the live model should be compacted at the end of a `done` sync: more than 5 % of its rows are
/// tombstones (spec 01 and spec 05 D7). Compaction bumps `Model::generation`, so it is not done for a handful of
/// rows. An empty model is never due.
pub(crate) fn compaction_due(tombstones: u32, rows: u32) -> bool {
    u64::from(tombstones) * COMPACTION_DIVISOR > u64::from(rows)
}

/// `tombstones * 20 > rows` is "more than 5 %".
const COMPACTION_DIVISOR: u64 = 20;

/// The totals check (D10, I18): `true` when the number of UIDs the server listed is within
/// `max(100, exists / 50)` of its own `EXISTS`. No deletion and no recovery is applied otherwise.
pub(crate) fn totals_agree(server_total: u64, exists: u32) -> bool {
    let slack = (u64::from(exists) / TOTALS_SLACK_DIVISOR).max(TOTALS_MIN_SLACK);
    server_total.abs_diff(u64::from(exists)) <= slack
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use proptest::prelude::*;
    use whosmailing_model::{MessageInput, PartyInput};

    use super::*;

    fn run(local: &[u32], server: &[u32]) -> (Vec<u32>, Vec<u32>) {
        let (mut d, mut m) = (Vec::new(), Vec::new());
        diff_window(local, server, &mut d, &mut m);
        (d, m)
    }

    #[test]
    fn the_merge_finds_both_differences() {
        assert_eq!(run(&[1, 2, 3, 5], &[2, 3, 4, 5, 6]), (vec![1], vec![4, 6]));
        assert_eq!(run(&[], &[]), (vec![], vec![]));
        assert_eq!(
            run(&[1, 2], &[]),
            (vec![1, 2], vec![]),
            "an empty answer deletes everything it is given"
        );
        assert_eq!(run(&[], &[7, 8]), (vec![], vec![7, 8]));
        assert_eq!(run(&[4, 5], &[4, 5]), (vec![], vec![]));
    }

    #[test]
    fn diff_appends_without_clearing() {
        let (mut d, mut m) = (vec![99], vec![98]);
        diff_window(&[1], &[2], &mut d, &mut m);
        assert_eq!((d, m), (vec![99, 1], vec![98, 2]));
    }

    #[test]
    fn local_window_cuts_by_uid() {
        let local = [1, 5, 9, 10, 11, 40];
        assert_eq!(local_window(&local, 5, 10), &[5, 9, 10]);
        assert_eq!(local_window(&local, 12, 39), &[] as &[u32]);
        assert_eq!(local_window(&local, 1, u32::MAX), &local[..]);
        assert_eq!(local_window(&local, 41, 100), &[] as &[u32]);
        assert_eq!(
            local_window(&local, 10, 5),
            &[] as &[u32],
            "reversed bounds are empty"
        );
        assert_eq!(local_window(&[], 1, 5), &[] as &[u32]);
    }

    #[test]
    fn totals_agree_within_two_percent_or_a_hundred() {
        // Small mailbox: the floor of 100 applies.
        assert!(totals_agree(1_000, 1_000));
        assert!(totals_agree(1_100, 1_000));
        assert!(totals_agree(900, 1_000));
        assert!(!totals_agree(1_101, 1_000));
        assert!(!totals_agree(899, 1_000));
        // Empty: an empty list against EXISTS 0 agrees, a list of 101 does not.
        assert!(totals_agree(0, 0));
        assert!(totals_agree(100, 0));
        assert!(!totals_agree(101, 0));
        // Large mailbox: 2 % of 1,000,000 is 20,000.
        assert!(totals_agree(980_000, 1_000_000));
        assert!(totals_agree(1_020_000, 1_000_000));
        assert!(!totals_agree(979_999, 1_000_000));
        assert!(!totals_agree(1_020_001, 1_000_000));
        // The empty-answer attack: Gmail says 500,000 and lists nothing.
        assert!(!totals_agree(0, 500_000));
        assert!(!totals_agree(u64::MAX, 5));
        assert!(!totals_agree(0, u32::MAX));
    }

    fn model_with(rows: &[(u16, u32, bool)]) -> Model {
        let mut model = Model::new();
        let inputs: Vec<MessageInput<'_>> = rows
            .iter()
            .map(|&(src, uid, _)| MessageInput {
                src,
                uid,
                gm_msgid: u64::from(uid),
                size: 1,
                day: 1,
                flags: Flags(0),
                labels: &[],
                party: Some(PartyInput {
                    addr: "a@example.com",
                    name: "",
                    host: "example.com",
                    domain: "example.com",
                }),
            })
            .collect();
        model.append(&inputs);
        for (row, &(_, _, dead)) in rows.iter().enumerate() {
            if dead {
                model.tombstone(row as u32).unwrap();
            }
        }
        model
    }

    #[test]
    fn live_rows_of_one_mailbox_skip_tombstones_and_other_mailboxes() {
        let model = model_with(&[(0, 5, false), (1, 6, false), (0, 3, true), (0, 9, false)]);
        assert_eq!(live_count(&model, 0), 2);
        assert_eq!(live_count(&model, 1), 1);
        assert_eq!(live_count(&model, 2), 0);
        assert_eq!(live_uids(&model, 0).unwrap(), vec![5, 9]);
        assert_eq!(live_uids(&model, 2).unwrap(), Vec::<u32>::new());
    }

    #[test]
    fn live_uids_are_sorted_even_when_the_rows_are_not() {
        // Chunks append in shuffled order: the columns are not in UID order.
        let model = model_with(&[
            (0, 50, false),
            (0, 10, false),
            (0, 30, false),
            (0, 10, false),
        ]);
        assert_eq!(
            live_uids(&model, 0).unwrap(),
            vec![10, 30, 50],
            "sorted, no duplicate"
        );
    }

    #[test]
    fn tombstoning_skips_unknown_and_already_dead_rows() {
        for index in [false, true] {
            let mut model =
                model_with(&[(0, 5, false), (0, 6, true), (1, 5, false), (0, 9, false)]);
            if index {
                model.build_uid_index();
            }
            let keys = tombstone_uids(&mut model, 0, &[5, 6, 7, 9, 9]);
            assert_eq!(
                keys,
                vec![(0, 5), (0, 9)],
                "6 was dead, 7 unknown, the second 9 is dead by then"
            );
            assert_eq!(live_count(&model, 0), 0);
            assert_eq!(live_count(&model, 1), 1, "the other mailbox's UID 5 stays");
            assert_eq!(model.tombstones(), 3);
        }
    }

    #[test]
    fn compaction_is_due_above_five_percent() {
        assert!(!compaction_due(0, 0));
        assert!(!compaction_due(0, 1_000));
        assert!(!compaction_due(50, 1_000), "exactly 5 % is not above it");
        assert!(compaction_due(51, 1_000));
        assert!(compaction_due(1, 19));
        assert!(!compaction_due(1, 20));
        assert!(compaction_due(u32::MAX, u32::MAX));
        assert!(compaction_due(1, 0), "defensive: more tombstones than rows");
    }

    proptest! {
        /// `diff_window` equals the set differences, in ascending order, for any two sorted lists.
        #[test]
        fn diff_equals_the_set_differences(
            local in proptest::collection::btree_set(1u32..300, 0..150),
            server in proptest::collection::btree_set(1u32..300, 0..150),
        ) {
            let (l, s): (Vec<u32>, Vec<u32>) =
                (local.iter().copied().collect(), server.iter().copied().collect());
            let (d, m) = run(&l, &s);
            let want_d: Vec<u32> = local.difference(&server).copied().collect();
            let want_m: Vec<u32> = server.difference(&local).copied().collect();
            prop_assert_eq!(d, want_d);
            prop_assert_eq!(m, want_m);
        }

        /// Diffing window by window equals one diff of the whole lists, whatever the cut.
        #[test]
        fn windowed_diff_equals_the_whole_diff(
            local in proptest::collection::btree_set(1u32..300, 0..150),
            server in proptest::collection::btree_set(1u32..300, 0..150),
            width in 1u32..80,
        ) {
            let (l, s): (Vec<u32>, Vec<u32>) =
                (local.iter().copied().collect(), server.iter().copied().collect());
            let (want_d, want_m) = run(&l, &s);
            let (mut d, mut m) = (Vec::new(), Vec::new());
            let mut lo = 1u32;
            while lo <= 300 {
                let hi = (lo + width - 1).min(300);
                diff_window(local_window(&l, lo, hi), local_window(&s, lo, hi), &mut d, &mut m);
                lo = hi + 1;
            }
            prop_assert_eq!(d, want_d);
            prop_assert_eq!(m, want_m);
        }

        /// The totals check is symmetric around `EXISTS` and monotone in the distance.
        #[test]
        fn totals_agree_is_a_distance_test(exists in 0u32..2_000_000, total in 0u64..2_100_000) {
            let slack = (u64::from(exists) / 50).max(100);
            prop_assert_eq!(totals_agree(total, exists), total.abs_diff(u64::from(exists)) <= slack);
        }
    }

    // A model compacted after tombstoning no longer holds the tombstoned rows at all.
    #[test]
    fn compaction_leaves_the_live_rows_unchanged() {
        let mut model = model_with(&[(0, 1, false), (0, 2, true), (0, 3, false)]);
        let before = live_uids(&model, 0).unwrap();
        let _ = model.compact();
        assert_eq!(live_uids(&model, 0).unwrap(), before);
        assert_eq!(live_count(&model, 0), 2);
    }

    #[test]
    fn a_set_of_uids_round_trips_through_the_model() {
        let uids: BTreeSet<u32> = [4, 8, 15, 16, 23, 42].into_iter().collect();
        let rows: Vec<(u16, u32, bool)> = uids.iter().rev().map(|&u| (0, u, false)).collect();
        let model = model_with(&rows);
        assert_eq!(
            live_uids(&model, 0).unwrap(),
            uids.into_iter().collect::<Vec<_>>()
        );
    }
}
