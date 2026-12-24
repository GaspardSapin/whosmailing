//! `RowUpdate` and `merge_flags`: how a `CHANGEDSINCE` response changes a stored row (spec 05 sections 7.4 and D6).
//!
//! Pure: no I/O, no lock. Only the bits that come from the server change (`SEEN ANSWERED FLAGGED DRAFT`
//! `IMPORTANT`, and the label set). `SENT`, the party, the size, the day and `gm_msgid` never change: a message
//! cannot become sent mail, so a disagreement is counted and not applied. The flags and labels are derived by
//! [`crate::scan::derive_flags`], the function the scan uses, so a row built by the scan and the same message
//! updated by the sync agree.

use whosmailing_imap::{ChangedMessage, FetchFlags};
use whosmailing_model::Flags;

use crate::scan::derive_flags;

/// The model bits that come from the IMAP `FLAGS` item.
pub(crate) const FLAG_BITS: u16 = Flags::SEEN | Flags::ANSWERED | Flags::FLAGGED | Flags::DRAFT;

/// The model bits that come from the `X-GM-LABELS` item, besides the label set itself.
pub(crate) const LABEL_BITS: u16 = Flags::IMPORTANT | Flags::SENT;

/// The bits a sync may change on a stored row: [`FLAG_BITS`] and `IMPORTANT`. Every other bit of the row
/// (`SENT`, `DATE_FROM_HEADER`, `SPAM`, `TRASH`, `TOMBSTONE`, `IN_TRASH_MOVE`, the attachment bits) is kept.
pub(crate) const SERVER_BITS: u16 = FLAG_BITS | Flags::IMPORTANT;

/// Merges freshly derived bits into the stored flags of a row.
///
/// Inputs: the stored bits `old`, the derived bits `fresh` (the result of [`derive_flags`]), and which items the
/// response carried. Output: `old` with `SEEN ANSWERED FLAGGED DRAFT` replaced by those of `fresh` when
/// `flags_present`, `IMPORTANT` replaced when `labels_present`, and every other bit of `old` untouched, whatever
/// `fresh` holds there. A part the response did not carry never changes.
pub(crate) fn merge_flags(old: u16, fresh: u16, flags_present: bool, labels_present: bool) -> u16 {
    // Only a server bit can come from `fresh`, whatever the caller passes.
    let fresh = fresh & SERVER_BITS;
    let mut replace = 0;
    if flags_present {
        replace |= FLAG_BITS;
    }
    if labels_present {
        replace |= Flags::IMPORTANT;
    }
    (old & !replace) | (fresh & replace)
}

/// What the merge of one update into one stored row gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Merged {
    /// The new stored bits.
    pub flags: u16,
    /// The labels say `\Sent` and the row does not have `SENT`, or the converse: the bit is not applied, only
    /// counted (spec 05 section 7.4).
    pub sent_mismatch: bool,
}

/// One response of a changes window, ready for the writer. Owned: it leaves the reader's buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RowUpdate {
    /// The UID in the scanned mailbox.
    pub uid: u32,
    /// `SEEN ANSWERED FLAGGED DRAFT` as model bits; `None` when the response had no `FLAGS` item.
    pub flags: Option<u16>,
    /// The kept labels (user labels and `\Inbox`); `None` when the response had no `X-GM-LABELS` item.
    pub labels: Option<Vec<String>>,
    /// `IMPORTANT` and `SENT` as derived from the labels; `0` when `labels` is `None`.
    pub label_bits: u16,
    /// `MODSEQ (n)`, `0` when the response had none.
    pub modseq: u64,
    /// Labels dropped while deriving (empty, or holding an invisible or control character).
    pub dropped_labels: u32,
}

impl RowUpdate {
    /// Builds the update of one accepted response.
    ///
    /// Output: `None` when the response carries neither `FLAGS` nor `X-GM-LABELS` (nothing to apply; the reader
    /// already skips those, this is the second line of defence).
    pub(crate) fn from_changed(msg: &ChangedMessage<'_>) -> Option<RowUpdate> {
        if msg.flags.is_none() && msg.labels.is_none() {
            return None;
        }
        let derived = match msg.labels {
            Some(labels) => derive_flags(msg.flags.unwrap_or_else(FetchFlags::empty), labels),
            None => derive_flags::<&str>(msg.flags.unwrap_or_else(FetchFlags::empty), &[]),
        };
        Some(RowUpdate {
            uid: msg.uid,
            flags: msg.flags.map(|_| derived.flags & FLAG_BITS),
            label_bits: if msg.labels.is_some() {
                derived.flags & LABEL_BITS
            } else {
                0
            },
            labels: msg.labels.map(|_| derived.labels),
            modseq: msg.modseq.unwrap_or(0),
            dropped_labels: derived.dropped_labels,
        })
    }

    /// The heap this update holds, an estimate: the struct, the label vector's **capacity** and every label string's
    /// **capacity** (S5-3: the room reserved for dropped labels is memory too). Used to cap the bytes of one
    /// changes window (a response may carry up to 64 labels of 256 bytes).
    pub(crate) fn heap_bytes(&self) -> usize {
        let labels = self.labels.as_ref().map_or(0, |l| {
            l.capacity()
                .saturating_mul(std::mem::size_of::<String>())
                .saturating_add(l.iter().map(String::capacity).sum::<usize>())
        });
        std::mem::size_of::<RowUpdate>() + labels
    }

    /// Folds a later answer for the same UID into this one: what the later response carries replaces what this
    /// one carried, what it lacks is kept (spec 05 section 6.3: later answers overwrite earlier ones, and a
    /// response carries the full new value of each item it has).
    pub(crate) fn overlay(&mut self, later: RowUpdate) {
        if later.flags.is_some() {
            self.flags = later.flags;
        }
        if later.labels.is_some() {
            self.labels = later.labels;
            self.label_bits = later.label_bits;
            self.dropped_labels = later.dropped_labels;
        }
        self.modseq = self.modseq.max(later.modseq);
    }

    /// The stored bits after applying this update to a row whose bits are `old`.
    pub(crate) fn merge(&self, old: u16) -> Merged {
        let fresh = self.flags.unwrap_or(0) | self.label_bits;
        let labels_present = self.labels.is_some();
        let sent_mismatch = labels_present && (fresh & Flags::SENT) != (old & Flags::SENT);
        Merged {
            flags: merge_flags(old, fresh, self.flags.is_some(), labels_present),
            sent_mismatch,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use proptest::prelude::*;
    use whosmailing_imap::{FetchedMessage, InternalDate};

    use super::*;
    use crate::scan::build_row;

    const ALL_BITS: u16 = 0x1FFF;

    #[test]
    fn server_bits_are_exactly_the_five_server_flags() {
        assert_eq!(
            SERVER_BITS,
            Flags::SEEN | Flags::ANSWERED | Flags::FLAGGED | Flags::DRAFT | Flags::IMPORTANT
        );
        assert_eq!(SERVER_BITS & Flags::SENT, 0);
        assert_eq!(SERVER_BITS & Flags::EXCLUDED, 0);
        assert_eq!(
            SERVER_BITS & (Flags::IN_TRASH_MOVE | Flags::DATE_FROM_HEADER),
            0
        );
    }

    #[test]
    fn merge_replaces_what_is_present_and_keeps_the_rest() {
        let old = Flags::SEEN | Flags::SENT | Flags::DATE_FROM_HEADER | Flags::IMPORTANT;
        // FLAGS only: the read state moves, IMPORTANT stays.
        assert_eq!(
            merge_flags(old, Flags::FLAGGED, true, false),
            Flags::FLAGGED | Flags::SENT | Flags::DATE_FROM_HEADER | Flags::IMPORTANT
        );
        // Labels only: IMPORTANT is cleared, SEEN stays.
        assert_eq!(
            merge_flags(old, 0, false, true),
            Flags::SEEN | Flags::SENT | Flags::DATE_FROM_HEADER
        );
        // Both.
        assert_eq!(
            merge_flags(old, Flags::ANSWERED | Flags::IMPORTANT, true, true),
            Flags::ANSWERED | Flags::IMPORTANT | Flags::SENT | Flags::DATE_FROM_HEADER
        );
        // Neither: nothing changes, whatever `fresh` holds.
        assert_eq!(merge_flags(old, ALL_BITS, false, false), old);
    }

    #[test]
    fn merge_never_touches_a_bit_outside_the_server_bits() {
        let old = Flags::SENT
            | Flags::HAS_ATTACHMENT
            | Flags::ATTACH_SCANNED
            | Flags::SPAM
            | Flags::TRASH
            | Flags::TOMBSTONE
            | Flags::IN_TRASH_MOVE
            | Flags::DATE_FROM_HEADER;
        let merged = merge_flags(old, ALL_BITS, true, true);
        assert_eq!(
            merged & !SERVER_BITS,
            old,
            "the other bits are those of `old`"
        );
        assert_eq!(merged & SERVER_BITS, SERVER_BITS);
    }

    fn changed<'a>(
        flags: Option<FetchFlags>,
        labels: Option<&'a [Cow<'a, str>]>,
    ) -> ChangedMessage<'a> {
        ChangedMessage {
            uid: 7,
            flags,
            labels,
            modseq: Some(99),
        }
    }

    fn cows(names: &[&'static str]) -> Vec<Cow<'static, str>> {
        names.iter().map(|n| Cow::Borrowed(*n)).collect()
    }

    #[test]
    fn a_response_with_neither_item_is_no_update() {
        assert_eq!(RowUpdate::from_changed(&changed(None, None)), None);
    }

    #[test]
    fn a_flags_only_response_leaves_labels_and_important_alone() {
        let u = RowUpdate::from_changed(&changed(Some(FetchFlags::SEEN), None)).expect("update");
        assert_eq!(u.flags, Some(Flags::SEEN));
        assert_eq!((u.labels.as_ref(), u.label_bits), (None, 0));
        assert_eq!(u.modseq, 99);
        let m = u.merge(Flags::FLAGGED | Flags::IMPORTANT | Flags::SENT);
        assert_eq!(m.flags, Flags::SEEN | Flags::IMPORTANT | Flags::SENT);
        assert!(!m.sent_mismatch, "no labels, no sent check");
    }

    #[test]
    fn a_labels_only_response_leaves_the_read_state_alone() {
        let l = cows(&["\\Inbox", "Work", "\\Important", "\\Starred", "bad\u{200b}"]);
        let u = RowUpdate::from_changed(&changed(None, Some(&l))).expect("update");
        assert_eq!(u.flags, None);
        assert_eq!(u.label_bits, Flags::IMPORTANT);
        assert_eq!(
            u.labels.as_deref(),
            Some(&["\\Inbox".to_owned(), "Work".to_owned()][..])
        );
        assert_eq!(u.dropped_labels, 1);
        let m = u.merge(Flags::SEEN | Flags::ANSWERED);
        assert_eq!(m.flags, Flags::SEEN | Flags::ANSWERED | Flags::IMPORTANT);
    }

    #[test]
    fn a_sent_mismatch_is_counted_and_never_applied() {
        // The labels say \Sent, the row is received mail.
        let l = cows(&["\\Sent"]);
        let u =
            RowUpdate::from_changed(&changed(Some(FetchFlags::SEEN), Some(&l))).expect("update");
        let m = u.merge(0);
        assert!(m.sent_mismatch);
        assert_eq!(
            m.flags,
            Flags::SEEN,
            "the read state still applies, SENT does not"
        );
        // The labels no longer say \Sent, the row is sent mail.
        let l = cows(&["Work"]);
        let u = RowUpdate::from_changed(&changed(None, Some(&l))).expect("update");
        let m = u.merge(Flags::SENT);
        assert!(m.sent_mismatch);
        assert_eq!(m.flags, Flags::SENT);
        // Agreement: no mismatch.
        let l = cows(&["\\Sent"]);
        let u = RowUpdate::from_changed(&changed(None, Some(&l))).expect("update");
        assert!(!u.merge(Flags::SENT).sent_mismatch);
    }

    #[test]
    fn heap_bytes_counts_the_label_strings() {
        let none = RowUpdate::from_changed(&changed(Some(FetchFlags::SEEN), None)).expect("update");
        let l = cows(&["Work", "Receipts"]);
        let some = RowUpdate::from_changed(&changed(None, Some(&l))).expect("update");
        assert_eq!(none.heap_bytes(), std::mem::size_of::<RowUpdate>());
        assert!(some.heap_bytes() >= std::mem::size_of::<RowUpdate>() + "WorkReceipts".len());
    }

    #[test]
    fn a_later_answer_overlays_an_earlier_one_item_by_item() {
        let l = cows(&["Work"]);
        let mut first =
            RowUpdate::from_changed(&changed(Some(FetchFlags::SEEN), Some(&l))).expect("update");
        // Flags only, later: the read state is replaced, the labels of the first answer stay.
        let later = RowUpdate::from_changed(&ChangedMessage {
            modseq: Some(120),
            ..changed(Some(FetchFlags::FLAGGED), None)
        })
        .expect("update");
        first.overlay(later);
        assert_eq!(first.flags, Some(Flags::FLAGGED));
        assert_eq!(first.labels.as_deref(), Some(&["Work".to_owned()][..]));
        assert_eq!(first.modseq, 120);
        // Labels only, later: they replace the labels and the label bits.
        let l2 = cows(&["\\Important"]);
        first.overlay(RowUpdate::from_changed(&changed(None, Some(&l2))).expect("update"));
        assert_eq!(first.labels.as_deref(), Some(&[][..] as &[String]));
        assert_eq!(first.label_bits, Flags::IMPORTANT);
        assert_eq!(first.flags, Some(Flags::FLAGGED));
        assert_eq!(first.modseq, 120, "the highest modseq stays");
    }

    #[test]
    fn an_update_that_changes_nothing_merges_to_the_old_bits() {
        let l = cows(&["Work"]);
        let u =
            RowUpdate::from_changed(&changed(Some(FetchFlags::SEEN), Some(&l))).expect("update");
        let old = Flags::SEEN | Flags::DATE_FROM_HEADER;
        assert_eq!(u.merge(old).flags, old);
    }

    fn fetch_flags(bits: u8) -> FetchFlags {
        [
            FetchFlags::SEEN,
            FetchFlags::ANSWERED,
            FetchFlags::FLAGGED,
            FetchFlags::DRAFT,
            FetchFlags::DELETED,
        ]
        .iter()
        .enumerate()
        .filter(|(i, _)| bits & (1 << i) != 0)
        .fold(FetchFlags::empty(), |acc, (_, f)| acc.union(*f))
    }

    const LABEL_CHOICES: [&str; 9] = [
        "\\Inbox",
        "\\Sent",
        "\\SENT",
        "\\Important",
        "\\Starred",
        "Work",
        "Travel",
        "",
        "a\u{202e}b",
    ];

    fn label_list(picks: &[usize]) -> Vec<Cow<'static, str>> {
        picks
            .iter()
            .map(|i| Cow::Borrowed(LABEL_CHOICES[i % LABEL_CHOICES.len()]))
            .collect()
    }

    fn fetched<'a>(flags: FetchFlags, labels: &'a [Cow<'a, str>]) -> FetchedMessage<'a> {
        FetchedMessage {
            uid: 7,
            size: 10,
            internal_date: Some(InternalDate {
                year: 2024,
                month: 5,
                day: 6,
                hour: 7,
                minute: 8,
                second: 9,
                zone_minutes: 0,
            }),
            flags,
            gm_msgid: Some(1),
            gm_thrid: Some(2),
            labels,
            header: b"From: a@example.com\r\n\r\n",
        }
    }

    proptest! {
        /// `merge_flags` keeps every bit it does not own and takes the owned ones from `fresh`.
        #[test]
        fn merge_flags_is_a_masked_replacement(
            old in 0u16..=ALL_BITS, fresh in 0u16..=ALL_BITS, f: bool, l: bool,
        ) {
            let m = merge_flags(old, fresh, f, l);
            let owned = (if f { FLAG_BITS } else { 0 }) | (if l { Flags::IMPORTANT } else { 0 });
            prop_assert_eq!(m & !owned, old & !owned);
            prop_assert_eq!(m & owned, fresh & owned);
            prop_assert_eq!(merge_flags(m, fresh, f, l), m, "idempotent");
        }

        /// A row built by the scan from (flags1, labels1), then updated by the sync with (flags2, labels2),
        /// equals the row the scan builds from (flags2, labels2) directly, except that `SENT` never changes.
        #[test]
        fn the_sync_and_the_scan_agree(
            f1 in 0u8..32, f2 in 0u8..32,
            l1 in proptest::collection::vec(0usize..32, 0..6),
            l2 in proptest::collection::vec(0usize..32, 0..6),
        ) {
            let (la, lb) = (label_list(&l1), label_list(&l2));
            let first = build_row(&fetched(fetch_flags(f1), &la));
            let direct = build_row(&fetched(fetch_flags(f2), &lb));
            let update = RowUpdate::from_changed(&changed(Some(fetch_flags(f2)), Some(&lb)))
                .expect("both items present");
            let merged = update.merge(first.flags);
            prop_assert_eq!(merged.flags & !Flags::SENT, direct.flags & !Flags::SENT);
            prop_assert_eq!(merged.flags & Flags::SENT, first.flags & Flags::SENT);
            prop_assert_eq!(merged.sent_mismatch, (first.flags ^ direct.flags) & Flags::SENT != 0);
            prop_assert_eq!(update.labels.as_deref(), Some(direct.labels.as_slice()));
            prop_assert_eq!(update.dropped_labels, direct.dropped_labels);
        }
    }
}
