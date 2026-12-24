//! `freeze`: turns the rows a query selected into the items of a `Draft` (spec 07 section 8.4, D1, D7, D10).
//!
//! Pure: reads a [`Model`] and a list of row ids, no I/O, no clock. One walk over the rows, ascending, under the
//! caller's read lock. The default protections (D10) leave out starred mail, drafts and sent mail (unless the Box
//! filter is exactly `Sent`), counting what they leave out; rows the model never aggregates (`SPAM`, `TRASH`,
//! `TOMBSTONE`) and rows of other mailboxes are skipped without being counted; a row whose `X-GM-MSGID` is unknown
//! (0) cannot be verified against Gmail and is left out too, and counted apart.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use whosmailing_model::{Flags, Model};
use whosmailing_store::TrashMoveItem;

use super::problem::TrashProblem;
use super::{MAX_BATCH_MESSAGES, PlanOptions, SAMPLE_ROWS};

/// What the default protections left out of a plan (spec 07 D10). A row is counted once, under the first of
/// `starred`, `drafts`, `sent` that applies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Exclusions {
    /// Starred (`\Flagged`) rows left out; always 0 when the plan includes starred mail.
    pub starred: u32,
    /// Draft rows left out.
    pub drafts: u32,
    /// Sent rows left out; always 0 when the Box filter is exactly `Sent`.
    pub sent: u32,
    /// Rows left out because their `X-GM-MSGID` is unknown (0), which no verification could match.
    pub unverifiable: u32,
    /// Starred mail is protected, in the plan and again in the verification (the CLI alone can turn it off).
    pub protect_starred: bool,
}

/// One of the largest messages of a plan, shown in the confirmation dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SampleRow {
    /// The model row it came from, in the generation `freeze` read.
    pub row: u32,
    /// The IMAP UID.
    pub uid: u32,
    /// `RFC822.SIZE` in bytes.
    pub size: u32,
    /// UTC day number.
    pub day: u32,
    /// The party's address id in the model's dictionary.
    pub party_id: u32,
    /// The party's canonical address as stored (untrusted text: the bridge sanitizes it before it is shown).
    pub party: String,
}

/// The frozen selection (spec 07 section 8.4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FrozenPlan {
    /// The items, strictly ascending by UID, at most the cap. **Only meaningful when `eligible` is within the
    /// cap**: past it the list stops growing (memory stays bounded) and `decide_plan` refuses the plan.
    pub items: Vec<TrashMoveItem>,
    /// Rows that passed every filter and protection, counted past the cap.
    pub eligible: u32,
    /// Sum of the sizes of all eligible rows.
    pub bytes: u64,
    /// Earliest day of the eligible rows (0 when there is none).
    pub first_day: u32,
    /// Latest day of the eligible rows (0 when there is none).
    pub last_day: u32,
    /// What the protections left out.
    pub exclusions: Exclusions,
    /// The ten largest eligible messages, largest first (ties: lower UID first).
    pub sample: Vec<SampleRow>,
}

/// Ranking of a sample candidate: bigger size wins, then the lower UID (deterministic ties).
type SampleKey = (u32, Reverse<u32>);

/// Freezes `rows` of `model` into a plan for `mailbox`.
///
/// Inputs: the model (under the caller's read lock) and the ascending row ids `Model::select_rows` returned for
/// the user's node, the mailbox id of All Mail, the options (`include_starred`, `max_messages`) and whether the
/// Box filter is exactly `Sent` (then sent mail is the selection, not an exclusion). Output: the [`FrozenPlan`].
///
/// # Errors
/// `ModelMismatch` when a row id is not in the model's columns (the rows do not come from this model
/// generation): nothing is returned from a plan that cannot be trusted.
pub(crate) fn freeze(
    model: &Model,
    rows: &[u32],
    mailbox: u16,
    opts: &PlanOptions,
    box_is_sent: bool,
) -> Result<FrozenPlan, TrashProblem> {
    let cols = model.columns();
    let cap = usize::try_from(opts.max_messages.min(MAX_BATCH_MESSAGES)).unwrap_or(usize::MAX);
    let mut plan = FrozenPlan {
        exclusions: Exclusions {
            protect_starred: !opts.include_starred,
            ..Exclusions::default()
        },
        ..FrozenPlan::default()
    };
    // A min-heap of the best `SAMPLE_ROWS` candidates so far (`Reverse` turns the max-heap around).
    let mut best: BinaryHeap<Reverse<(SampleKey, u32)>> =
        BinaryHeap::with_capacity(SAMPLE_ROWS + 1);
    for &row in rows {
        let at = usize::try_from(row).map_err(|_| TrashProblem::ModelMismatch)?;
        let (Some(&src), Some(&bits), Some(&uid), Some(&gm), Some(&size), Some(&day)) = (
            cols.src().get(at),
            cols.flags().get(at),
            cols.uid().get(at),
            cols.gm_msgid().get(at),
            cols.size().get(at),
            cols.day().get(at),
        ) else {
            return Err(TrashProblem::ModelMismatch);
        };
        let flags = Flags(bits);
        if src != mailbox || flags.intersects(Flags::EXCLUDED) {
            continue;
        }
        if flags.contains(Flags::FLAGGED) && plan.exclusions.protect_starred {
            plan.exclusions.starred = plan.exclusions.starred.saturating_add(1);
            continue;
        }
        if flags.contains(Flags::DRAFT) {
            plan.exclusions.drafts = plan.exclusions.drafts.saturating_add(1);
            continue;
        }
        if flags.contains(Flags::SENT) && !box_is_sent {
            plan.exclusions.sent = plan.exclusions.sent.saturating_add(1);
            continue;
        }
        if gm == 0 {
            plan.exclusions.unverifiable = plan.exclusions.unverifiable.saturating_add(1);
            continue;
        }
        plan.eligible = plan.eligible.saturating_add(1);
        plan.bytes = plan.bytes.saturating_add(u64::from(size));
        plan.first_day = if plan.eligible == 1 {
            day
        } else {
            plan.first_day.min(day)
        };
        plan.last_day = plan.last_day.max(day);
        if plan.items.len() < cap {
            plan.items.push(TrashMoveItem {
                mailbox: src,
                uid,
                gm_msgid: gm,
                size,
            });
        }
        let key: SampleKey = (size, Reverse(uid));
        if best.len() < SAMPLE_ROWS {
            best.push(Reverse((key, row)));
        } else if best.peek().is_some_and(|Reverse((worst, _))| key > *worst) {
            best.pop();
            best.push(Reverse((key, row)));
        }
    }
    // Rows are not in UID order (the scan shuffles its chunks): the batch is ascending by UID (spec 07 D1).
    plan.items.sort_unstable_by_key(|i| i.uid);
    if plan
        .items
        .windows(2)
        .any(|w| w.first().zip(w.get(1)).is_some_and(|(a, b)| a.uid == b.uid))
    {
        // Two rows with one UID in one mailbox: a model that broke its own invariant.
        return Err(TrashProblem::ModelMismatch);
    }
    plan.sample = sample_rows(model, best)?;
    Ok(plan)
}

/// The heap's candidates, largest first, with the party text resolved.
fn sample_rows(
    model: &Model,
    best: BinaryHeap<Reverse<(SampleKey, u32)>>,
) -> Result<Vec<SampleRow>, TrashProblem> {
    let cols = model.columns();
    let mut ranked: Vec<(SampleKey, u32)> = best.into_iter().map(|Reverse(e)| e).collect();
    ranked.sort_unstable_by(|a, b| b.cmp(a));
    ranked
        .into_iter()
        .map(|((size, Reverse(uid)), row)| {
            let at = usize::try_from(row).map_err(|_| TrashProblem::ModelMismatch)?;
            let (Some(&day), Some(&party_id)) = (cols.day().get(at), cols.sender().get(at)) else {
                return Err(TrashProblem::ModelMismatch);
            };
            let party = model
                .dict()
                .addresses()
                .try_get(party_id)
                .ok_or(TrashProblem::ModelMismatch)?
                .to_owned();
            Ok(SampleRow {
                row,
                uid,
                size,
                day,
                party_id,
                party,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use whosmailing_model::{MessageInput, PartyInput};

    const BOX: u16 = 0;

    fn opts() -> PlanOptions {
        PlanOptions {
            include_starred: false,
            max_messages: MAX_BATCH_MESSAGES,
            now: || 0,
        }
    }

    /// A model of rows `(uid, gm_msgid, size, day, flags, mailbox)`; the party of row i is `p{i % 3}@x.example`.
    fn model_of(spec: &[(u32, u64, u32, u32, u16, u16)]) -> Model {
        let mut m = Model::new();
        for (i, &(uid, gm, size, day, flags, mailbox)) in spec.iter().enumerate() {
            let addr = format!("p{}@x.example", i % 3);
            m.append(&[MessageInput {
                src: mailbox,
                uid,
                gm_msgid: gm,
                size,
                day,
                flags: Flags(flags),
                labels: &[],
                party: Some(PartyInput {
                    addr: &addr,
                    name: "",
                    host: "x.example",
                    domain: "x.example",
                }),
            }]);
        }
        m
    }

    fn all(m: &Model) -> Vec<u32> {
        (0..m.len()).collect()
    }

    #[test]
    fn plain_rows_become_items_ascending_by_uid() {
        // Rows are in shuffled UID order, like a scan that pulls shuffled windows.
        let m = model_of(&[
            (30, 3, 300, 10, 0, BOX),
            (10, 1, 100, 12, 0, BOX),
            (20, 2, 200, 11, 0, BOX),
        ]);
        let p = freeze(&m, &all(&m), BOX, &opts(), false).unwrap();
        assert_eq!(
            p.items.iter().map(|i| i.uid).collect::<Vec<_>>(),
            [10, 20, 30]
        );
        assert_eq!(
            p.items.iter().map(|i| i.gm_msgid).collect::<Vec<_>>(),
            [1, 2, 3]
        );
        assert_eq!(
            (p.eligible, p.bytes, p.first_day, p.last_day),
            (3, 600, 10, 12)
        );
        assert_eq!(
            p.exclusions,
            Exclusions {
                protect_starred: true,
                ..Exclusions::default()
            }
        );
    }

    #[test]
    fn protections_leave_out_starred_drafts_and_sent_and_count_each_once() {
        let m = model_of(&[
            (1, 1, 10, 5, 0, BOX),
            (2, 2, 10, 5, Flags::FLAGGED, BOX),
            (3, 3, 10, 5, Flags::DRAFT, BOX),
            (4, 4, 10, 5, Flags::SENT, BOX),
            (
                5,
                5,
                10,
                5,
                Flags::FLAGGED | Flags::DRAFT | Flags::SENT,
                BOX,
            ),
            (
                6,
                6,
                10,
                5,
                Flags::SEEN | Flags::IMPORTANT | Flags::ANSWERED,
                BOX,
            ),
        ]);
        let p = freeze(&m, &all(&m), BOX, &opts(), false).unwrap();
        assert_eq!(p.items.iter().map(|i| i.uid).collect::<Vec<_>>(), [1, 6]);
        assert_eq!(
            (p.exclusions.starred, p.exclusions.drafts, p.exclusions.sent),
            (2, 1, 1),
            "the starred+draft+sent row counts once, as starred"
        );
        assert!(p.exclusions.protect_starred);
    }

    #[test]
    fn the_sent_box_selects_sent_mail_and_include_starred_keeps_stars() {
        let m = model_of(&[
            (1, 1, 10, 5, Flags::SENT, BOX),
            (2, 2, 10, 5, Flags::SENT | Flags::FLAGGED, BOX),
            (3, 3, 10, 5, Flags::DRAFT | Flags::SENT, BOX),
        ]);
        let p = freeze(&m, &all(&m), BOX, &opts(), true).unwrap();
        assert_eq!(p.items.iter().map(|i| i.uid).collect::<Vec<_>>(), [1]);
        assert_eq!(
            (p.exclusions.starred, p.exclusions.drafts, p.exclusions.sent),
            (1, 1, 0)
        );
        let mut with_stars = opts();
        with_stars.include_starred = true;
        let p = freeze(&m, &all(&m), BOX, &with_stars, true).unwrap();
        assert_eq!(p.items.iter().map(|i| i.uid).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(p.exclusions.starred, 0);
        assert!(!p.exclusions.protect_starred);
    }

    #[test]
    fn other_mailboxes_and_never_aggregated_rows_are_skipped_silently() {
        let mut m = model_of(&[
            (1, 1, 10, 5, 0, BOX),
            (2, 2, 10, 5, 0, 7),
            (3, 3, 10, 5, Flags::SPAM, BOX),
            (4, 4, 10, 5, Flags::TRASH, BOX),
            (5, 5, 10, 5, 0, BOX),
        ]);
        // `append` clears TOMBSTONE, so the row is tombstoned afterwards, like a sync that saw it deleted.
        m.tombstone(4).unwrap();
        let p = freeze(&m, &all(&m), BOX, &opts(), false).unwrap();
        assert_eq!(p.items.iter().map(|i| i.uid).collect::<Vec<_>>(), [1]);
        assert_eq!(
            p.exclusions,
            Exclusions {
                protect_starred: true,
                ..Exclusions::default()
            }
        );
    }

    #[test]
    fn rows_without_a_message_id_are_left_out_and_counted_apart() {
        let m = model_of(&[(1, 0, 10, 5, 0, BOX), (2, 9, 10, 5, 0, BOX)]);
        let p = freeze(&m, &all(&m), BOX, &opts(), false).unwrap();
        assert_eq!(p.items.iter().map(|i| i.uid).collect::<Vec<_>>(), [2]);
        assert_eq!(p.exclusions.unverifiable, 1);
    }

    #[test]
    fn only_the_given_rows_are_walked() {
        let m = model_of(&[
            (1, 1, 10, 5, 0, BOX),
            (2, 2, 10, 5, 0, BOX),
            (3, 3, 10, 5, 0, BOX),
        ]);
        let p = freeze(&m, &[0, 2], BOX, &opts(), false).unwrap();
        assert_eq!(p.items.iter().map(|i| i.uid).collect::<Vec<_>>(), [1, 3]);
        let none = freeze(&m, &[], BOX, &opts(), false).unwrap();
        assert_eq!(
            (none.eligible, none.bytes, none.first_day, none.last_day),
            (0, 0, 0, 0)
        );
        assert!(none.items.is_empty() && none.sample.is_empty());
    }

    #[test]
    fn a_row_outside_the_model_is_a_mismatch() {
        let m = model_of(&[(1, 1, 10, 5, 0, BOX)]);
        assert_eq!(
            freeze(&m, &[0, 5], BOX, &opts(), false),
            Err(TrashProblem::ModelMismatch)
        );
        assert_eq!(
            freeze(&m, &[u32::MAX], BOX, &opts(), false),
            Err(TrashProblem::ModelMismatch)
        );
    }

    #[test]
    fn the_cap_stops_the_list_but_not_the_count() {
        let spec: Vec<_> = (1..=50u32)
            .map(|u| (u, u64::from(u), 10, u, 0, BOX))
            .collect();
        let m = model_of(&spec);
        let mut o = opts();
        o.max_messages = 20;
        let p = freeze(&m, &all(&m), BOX, &o, false).unwrap();
        assert_eq!(
            p.eligible, 50,
            "the true count is reported so the refusal can name it"
        );
        assert_eq!(p.items.len(), 20, "memory stays bounded");
        assert_eq!(p.bytes, 500);
        assert_eq!((p.first_day, p.last_day), (1, 50));
        // An option above the constant is clamped to it.
        o.max_messages = u32::MAX;
        let p = freeze(&m, &all(&m), BOX, &o, false).unwrap();
        assert_eq!(p.items.len(), 50);
    }

    #[test]
    fn the_sample_holds_the_ten_largest_largest_first_with_stable_ties() {
        let spec: Vec<_> = (1..=30u32)
            .map(|u| {
                (
                    u,
                    u64::from(u),
                    if u % 2 == 0 { 500 } else { u * 10 },
                    u,
                    0,
                    BOX,
                )
            })
            .collect();
        let m = model_of(&spec);
        let p = freeze(&m, &all(&m), BOX, &opts(), false).unwrap();
        assert_eq!(p.sample.len(), SAMPLE_ROWS);
        // 15 rows of 500 bytes tie; the ten with the lowest UIDs win, then the odd rows below 500 do not fit.
        assert_eq!(
            p.sample.iter().map(|s| s.uid).collect::<Vec<_>>(),
            [2, 4, 6, 8, 10, 12, 14, 16, 18, 20]
        );
        assert!(p.sample.iter().all(|s| s.size == 500));
        // The party text comes from the dictionary.
        let first = p.sample.first().unwrap();
        assert_eq!(first.party, format!("p{}@x.example", first.row % 3));
        assert_eq!(m.dict().addresses().get(first.party_id), first.party);
    }

    #[test]
    fn sample_is_ordered_by_size_descending() {
        let m = model_of(&[
            (1, 1, 30, 5, 0, BOX),
            (2, 2, 90, 5, 0, BOX),
            (3, 3, 60, 5, 0, BOX),
        ]);
        let p = freeze(&m, &all(&m), BOX, &opts(), false).unwrap();
        assert_eq!(
            p.sample.iter().map(|s| s.size).collect::<Vec<_>>(),
            [90, 60, 30]
        );
        assert_eq!(
            p.sample.iter().map(|s| s.uid).collect::<Vec<_>>(),
            [2, 3, 1]
        );
    }

    #[test]
    fn two_rows_with_one_uid_are_a_mismatch() {
        let m = model_of(&[(5, 1, 10, 5, 0, BOX), (5, 2, 10, 5, 0, BOX)]);
        assert_eq!(
            freeze(&m, &all(&m), BOX, &opts(), false),
            Err(TrashProblem::ModelMismatch)
        );
    }

    mod prop {
        use super::*;
        use proptest::prelude::*;

        proptest! {
            /// The items are exactly the allowed rows: right mailbox, none of the excluded bits, not starred,
            /// not a draft, not sent, a known message id, each once, ascending by UID; and the counts agree.
            #[test]
            fn items_are_exactly_the_allowed_rows(
                rows in proptest::collection::vec((0u16..2, 0u16..(1 << 13), 0u64..3, 1u32..5_000), 0..120),
                include_starred in any::<bool>(),
                box_is_sent in any::<bool>(),
            ) {
                // Distinct UIDs, in a scrambled order.
                let mut uids: Vec<u32> = (1..=rows.len() as u32).collect();
                uids.reverse();
                uids.rotate_left(rows.len() / 3);
                let spec: Vec<_> = rows
                    .iter()
                    .zip(&uids)
                    .map(|(&(mb, flags, gm, size), &uid)| {
                        // `append` clears TOMBSTONE: generate rows without it.
                        (uid, gm, size, uid % 400, flags & !Flags::TOMBSTONE, mb)
                    })
                    .collect();
                let m = model_of(&spec);
                let mut o = opts();
                o.include_starred = include_starred;
                let p = freeze(&m, &all(&m), BOX, &o, box_is_sent).unwrap();
                let mut expected: Vec<(u32, u64)> = Vec::new();
                for &(uid, gm, _size, _day, flags, mb) in &spec {
                    let f = Flags(flags);
                    let allowed = mb == BOX
                        && !f.intersects(Flags::EXCLUDED)
                        && (include_starred || !f.contains(Flags::FLAGGED))
                        && !f.contains(Flags::DRAFT)
                        && (box_is_sent || !f.contains(Flags::SENT))
                        && gm != 0;
                    if allowed {
                        expected.push((uid, gm));
                    }
                }
                expected.sort_unstable();
                let got: Vec<(u32, u64)> = p.items.iter().map(|i| (i.uid, i.gm_msgid)).collect();
                prop_assert_eq!(got, expected.clone());
                prop_assert_eq!(p.eligible as usize, expected.len());
                prop_assert!(p.sample.len() <= SAMPLE_ROWS);
                prop_assert_eq!(p.sample.len(), expected.len().min(SAMPLE_ROWS));
            }
        }
    }
}
