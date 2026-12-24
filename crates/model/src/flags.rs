//! Per-message flag bitfield (`u16`), spec §1.3.
//!
//! A hand-written newtype rather than the `bitflags` crate: fifteen constants do
//! not justify one more dependency.

/// Message flags packed in a `u16` (one column entry per row).
///
/// Bits 13..=15 are reserved. Build values with the associated constants, e.g.
/// `Flags(Flags::SEEN | Flags::SENT)`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Flags(pub u16);

impl Flags {
    /// `\Seen`: the message has been read. Unread means this bit is clear.
    pub const SEEN: u16 = 1 << 0;
    /// `\Sent` present in `X-GM-LABELS`: the party is the first `To` recipient.
    pub const SENT: u16 = 1 << 1;
    /// `\Flagged` / Gmail `\Starred`.
    pub const FLAGGED: u16 = 1 << 2;
    /// `\Answered`.
    pub const ANSWERED: u16 = 1 << 3;
    /// `\Draft` (IMAP flag or Gmail label).
    pub const DRAFT: u16 = 1 << 4;
    /// Gmail `\Important`.
    pub const IMPORTANT: u16 = 1 << 5;
    /// At least one attachment (set by the `BODYSTRUCTURE` pass or by the demo).
    pub const HAS_ATTACHMENT: u16 = 1 << 6;
    /// The `BODYSTRUCTURE` pass ran for this row (attachment data is meaningful).
    pub const ATTACH_SCANNED: u16 = 1 << 7;
    /// Gmail `\Spam`: never aggregated.
    pub const SPAM: u16 = 1 << 8;
    /// Moved to Trash (trash): never aggregated.
    pub const TRASH: u16 = 1 << 9;
    /// Gone server-side; in memory only, never persisted; removed by `compact()`.
    pub const TOMBSTONE: u16 = 1 << 10;
    /// Queued in a trash move batch, not yet moved.
    pub const IN_TRASH_MOVE: u16 = 1 << 11;
    /// `INTERNALDATE` was missing; the `Date` header was used for `day`.
    pub const DATE_FROM_HEADER: u16 = 1 << 12;
    /// Rows carrying any of these bits are never aggregated.
    pub const EXCLUDED: u16 = Self::SPAM | Self::TRASH | Self::TOMBSTONE;

    /// Returns the raw bits.
    #[inline]
    pub const fn bits(self) -> u16 {
        self.0
    }

    /// Returns `true` when **all** bits of `mask` are set.
    #[inline]
    pub const fn contains(self, mask: u16) -> bool {
        self.0 & mask == mask
    }

    /// Returns `true` when **any** bit of `mask` is set.
    #[inline]
    pub const fn intersects(self, mask: u16) -> bool {
        self.0 & mask != 0
    }

    /// Returns a copy with the bits of `set` turned on and then those of `clear` turned off.
    #[inline]
    pub const fn with(self, set: u16, clear: u16) -> Self {
        Self((self.0 | set) & !clear)
    }

    /// Returns `true` when the message is unread (`SEEN` clear).
    #[inline]
    pub const fn is_unread(self) -> bool {
        self.0 & Self::SEEN == 0
    }

    /// Returns `true` when the message is sent mail (`SENT` set).
    #[inline]
    pub const fn is_sent(self) -> bool {
        self.0 & Self::SENT != 0
    }

    /// Returns `true` when the row is never aggregated (`SPAM`, `TRASH` or `TOMBSTONE`).
    #[inline]
    pub const fn is_excluded(self) -> bool {
        self.0 & Self::EXCLUDED != 0
    }

    /// Maps one raw Gmail system label (`X-GM-LABELS` entry such as `\Sent`) to its flag bit.
    ///
    /// Input: the label exactly as received (case-insensitive after the backslash).
    /// Output: the flag bit, or `0` for `\Inbox`, unknown system labels and user labels
    /// (`\Inbox` is a user-visible label, see [`crate::Dictionaries::intern_label_names`]).
    pub fn from_gmail_label(raw: &str) -> u16 {
        let Some(name) = raw.strip_prefix('\\') else {
            return 0;
        };
        if name.eq_ignore_ascii_case("Sent") {
            Self::SENT
        } else if name.eq_ignore_ascii_case("Starred") || name.eq_ignore_ascii_case("Flagged") {
            Self::FLAGGED
        } else if name.eq_ignore_ascii_case("Important") {
            Self::IMPORTANT
        } else if name.eq_ignore_ascii_case("Draft") || name.eq_ignore_ascii_case("Drafts") {
            Self::DRAFT
        } else if name.eq_ignore_ascii_case("Spam") || name.eq_ignore_ascii_case("Junk") {
            Self::SPAM
        } else if name.eq_ignore_ascii_case("Trash") {
            Self::TRASH
        } else {
            0
        }
    }

    /// ORs [`Flags::from_gmail_label`] over a whole `X-GM-LABELS` list.
    ///
    /// Input: raw labels. Output: the union of their flag bits (no other bit set).
    pub fn from_gmail_labels(raw: &[&str]) -> Self {
        Self(raw.iter().fold(0, |acc, l| acc | Self::from_gmail_label(l)))
    }
}

impl core::ops::BitOr for Flags {
    type Output = Flags;

    /// Union of two flag sets.
    #[inline]
    fn bitor(self, rhs: Flags) -> Flags {
        Flags(self.0 | rhs.0)
    }
}

impl core::ops::BitOrAssign for Flags {
    /// In-place union of two flag sets.
    #[inline]
    fn bitor_assign(&mut self, rhs: Flags) {
        self.0 |= rhs.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bits_are_distinct_and_below_reserved() {
        let all = [
            Flags::SEEN,
            Flags::SENT,
            Flags::FLAGGED,
            Flags::ANSWERED,
            Flags::DRAFT,
            Flags::IMPORTANT,
            Flags::HAS_ATTACHMENT,
            Flags::ATTACH_SCANNED,
            Flags::SPAM,
            Flags::TRASH,
            Flags::TOMBSTONE,
            Flags::IN_TRASH_MOVE,
            Flags::DATE_FROM_HEADER,
        ];
        let mut acc = 0u16;
        for b in all {
            assert_eq!(b.count_ones(), 1);
            assert_eq!(acc & b, 0);
            acc |= b;
        }
        assert!(acc < 1 << 13);
    }

    #[test]
    fn helpers() {
        let f = Flags(Flags::SEEN | Flags::SPAM);
        assert!(!f.is_unread());
        assert!(f.is_excluded());
        assert!(f.contains(Flags::SEEN | Flags::SPAM));
        assert!(!f.contains(Flags::SEEN | Flags::SENT));
        assert!(f.intersects(Flags::SENT | Flags::SEEN));
        let g = f.with(Flags::SENT, Flags::SPAM);
        assert_eq!(g, Flags(Flags::SEEN | Flags::SENT));
        assert!(g.is_sent());
        assert!(Flags::default().is_unread());
    }

    #[test]
    fn gmail_system_labels() {
        assert_eq!(Flags::from_gmail_label("\\Sent"), Flags::SENT);
        assert_eq!(Flags::from_gmail_label("\\starred"), Flags::FLAGGED);
        assert_eq!(Flags::from_gmail_label("\\Inbox"), 0);
        assert_eq!(Flags::from_gmail_label("Sent"), 0);
        assert_eq!(
            Flags::from_gmail_labels(&["\\Important", "\\Trash", "Work"]),
            Flags(Flags::IMPORTANT | Flags::TRASH)
        );
    }
}
