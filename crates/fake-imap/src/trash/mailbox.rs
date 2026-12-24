//! The Trash of a fake account (spec 07 section 12): the messages `UID MOVE` took out of All Mail.
//!
//! Trash has its own `UIDVALIDITY` and its own UID space (UIDs start at the `UIDNEXT` the mailbox was configured
//! with and only go up, one per message, never reused). A message keeps its `X-GM-MSGID` and its flags and
//! carries the label `\Trash`. Nothing here removes a message: no command of the fake expunges Trash and a
//! `UID MOVE` out of it is refused, so a message that entered Trash stays for the life of the fake.
//!
//! Memory is 24 bytes per message (the UID, the UID it had in All Mail, the `X-GM-MSGID` and the flags as bits):
//! 100,000 moved messages cost 2.4 MB.

use crate::config::FakeMailbox;
use crate::mutate::FLAG_ORDER;

/// The label every message of Trash carries.
pub(crate) const TRASH_LABEL: &str = "\\Trash";
/// Flags kept as bits, in the order of `FLAG_ORDER`.
const FLAG_BITS: usize = FLAG_ORDER.len();

/// One message of Trash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TrashEntry {
    /// Its UID in Trash.
    pub uid: u32,
    /// The UID it had in All Mail.
    pub source_uid: u32,
    /// Its `X-GM-MSGID`.
    pub gm_msgid: u64,
    /// Its flags, bit `i` for `FLAG_ORDER[i]`.
    pub flags: u8,
}

/// A message of Trash as a test sees it (`FakeGmail::trash_messages`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashedMessage {
    /// Its UID in Trash.
    pub uid: u32,
    /// The UID it had in All Mail before the move.
    pub source_uid: u32,
    /// Its `X-GM-MSGID`, unchanged by the move.
    pub gm_msgid: u64,
    /// Its flags, unchanged by the move (`\Seen`, `\Flagged`...).
    pub flags: Vec<String>,
}

/// The flags as bits. A flag the fake does not know is dropped.
pub(crate) fn flags_to_bits(flags: &[&str]) -> u8 {
    FLAG_ORDER
        .iter()
        .enumerate()
        .filter(|(_, name)| flags.contains(name))
        .fold(0u8, |bits, (i, _)| bits | (1u8 << i))
}

/// The flags of a bit set, in the generator's order.
pub(crate) fn bits_to_flags(bits: u8) -> Vec<&'static str> {
    FLAG_ORDER
        .iter()
        .enumerate()
        .filter(|(i, _)| *i < FLAG_BITS && bits & (1u8 << i) != 0)
        .map(|(_, name)| *name)
        .collect()
}

/// The Trash of one account.
#[derive(Debug)]
pub(crate) struct TrashStore {
    /// Whether the fake serves Trash (the write mode is on and the account has a `\Trash` mailbox).
    pub active: bool,
    /// The index of the `\Trash` mailbox in the account.
    pub mailbox: Option<usize>,
    /// `UIDVALIDITY` of Trash, fixed for the life of the fake.
    pub uid_validity: u32,
    /// The UID the next message gets.
    pub uid_next: u32,
    entries: Vec<TrashEntry>,
}

impl TrashStore {
    /// The store of an account: `active` only when `enabled` and a mailbox has the `\Trash` attribute.
    pub(crate) fn new(mailboxes: &[FakeMailbox], enabled: bool) -> TrashStore {
        let found = mailboxes.iter().enumerate().find(|(_, m)| {
            m.attributes
                .iter()
                .any(|a| a.eq_ignore_ascii_case("\\Trash"))
        });
        match found {
            Some((index, mailbox)) => TrashStore {
                active: enabled,
                mailbox: Some(index),
                uid_validity: mailbox.uid_validity,
                uid_next: mailbox.uid_next.max(1),
                entries: Vec::new(),
            },
            None => TrashStore {
                active: false,
                mailbox: None,
                uid_validity: 1,
                uid_next: 1,
                entries: Vec::new(),
            },
        }
    }

    /// Whether `count` more messages still get a UID (`u32::MAX` itself is never handed out).
    pub(crate) fn has_room(&self, count: usize) -> bool {
        u64::try_from(count).is_ok_and(|n| u64::from(u32::MAX - self.uid_next) >= n)
    }

    /// Appends a message and returns its Trash UID, `None` when the UID space is full.
    pub(crate) fn push(&mut self, source_uid: u32, gm_msgid: u64, flags: u8) -> Option<u32> {
        let uid = self.uid_next;
        self.uid_next = uid.checked_add(1)?;
        self.entries.push(TrashEntry {
            uid,
            source_uid,
            gm_msgid,
            flags,
        });
        Some(uid)
    }

    /// The messages, ascending by UID.
    pub(crate) fn entries(&self) -> &[TrashEntry] {
        &self.entries
    }

    /// The messages whose UID is in `lo..=hi`, each with its sequence number.
    pub(crate) fn range(&self, lo: u32, hi: u32) -> impl Iterator<Item = (u32, &TrashEntry)> {
        let first = self.entries.partition_point(|e| e.uid < lo);
        self.entries
            .iter()
            .enumerate()
            .skip(first)
            .take_while(move |(_, e)| e.uid <= hi)
            .map(|(i, e)| (u32::try_from(i + 1).unwrap_or(u32::MAX), e))
    }

    /// Puts the counters of the store in a mailbox record (`EXISTS`, `UIDNEXT`) once the store is active.
    pub(crate) fn apply_counters(&self, mailbox: &mut FakeMailbox) {
        if !self.active {
            return;
        }
        mailbox.messages = u32::try_from(self.entries.len()).unwrap_or(u32::MAX);
        mailbox.uid_next = self.uid_next;
        mailbox.uid_validity = self.uid_validity;
    }

    /// The messages as a test sees them.
    pub(crate) fn messages(&self) -> Vec<TrashedMessage> {
        self.entries
            .iter()
            .map(|e| TrashedMessage {
                uid: e.uid,
                source_uid: e.source_uid,
                gm_msgid: e.gm_msgid,
                flags: bits_to_flags(e.flags)
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            })
            .collect()
    }

    /// FNV-1a over the UID, flags and label of every message (the same idea as `ScanMailbox::digest`).
    pub(crate) fn digest(&self) -> u64 {
        const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
        const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
        let mut hash = FNV_OFFSET;
        let mut eat = |bytes: &[u8]| {
            for byte in bytes {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(FNV_PRIME);
            }
        };
        for entry in &self.entries {
            eat(&entry.uid.to_le_bytes());
            for flag in bits_to_flags(entry.flags) {
                eat(flag.as_bytes());
                eat(&[0]);
            }
            eat(&[1]);
            eat(TRASH_LABEL.as_bytes());
            eat(&[0, 2]);
        }
        hash
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> TrashStore {
        let boxes = vec![
            FakeMailbox::new("INBOX"),
            FakeMailbox::new("[Gmail]/Trash")
                .with_attributes(&["\\HasNoChildren", "\\Trash"])
                .with_uid_validity(77)
                .with_uid_next(5),
        ];
        TrashStore::new(&boxes, true)
    }

    #[test]
    fn flags_round_trip_through_bits() {
        let all = ["\\Seen", "\\Answered", "\\Flagged", "\\Draft"];
        assert_eq!(bits_to_flags(flags_to_bits(&all)), all);
        assert_eq!(bits_to_flags(flags_to_bits(&["\\Flagged"])), ["\\Flagged"]);
        assert_eq!(flags_to_bits(&["$Phishing"]), 0);
        assert!(bits_to_flags(0).is_empty());
    }

    #[test]
    fn uids_start_at_the_configured_uidnext_and_only_go_up() {
        let mut s = store();
        assert!(s.active);
        assert_eq!((s.uid_validity, s.uid_next, s.mailbox), (77, 5, Some(1)));
        assert_eq!(s.push(10, 100, 1), Some(5));
        assert_eq!(s.push(11, 101, 0), Some(6));
        assert_eq!(s.uid_next, 7);
        let uids: Vec<(u32, u32)> = s.range(6, 100).map(|(seq, e)| (seq, e.uid)).collect();
        assert_eq!(uids, vec![(2, 6)]);
        assert_eq!(s.range(1, 4).count(), 0);
        let mut counters = FakeMailbox::new("t").with_messages(4);
        s.apply_counters(&mut counters);
        assert_eq!(
            (counters.messages, counters.uid_next, counters.uid_validity),
            (2, 7, 77)
        );
    }

    #[test]
    fn a_full_uid_space_is_refused_not_wrapped() {
        let mut s = store();
        s.uid_next = u32::MAX - 1;
        assert!(s.has_room(1));
        assert!(!s.has_room(2));
        assert_eq!(s.push(1, 1, 0), Some(u32::MAX - 1));
        assert_eq!(s.push(2, 2, 0), None, "u32::MAX is never handed out");
        assert_eq!(s.entries().len(), 1);
    }

    #[test]
    fn the_digest_moves_with_content_and_an_inactive_store_leaves_counters_alone() {
        let mut s = store();
        let empty = s.digest();
        s.push(1, 1, 0);
        let one = s.digest();
        assert_ne!(empty, one);
        s.push(2, 2, 1);
        assert_ne!(one, s.digest());
        let mut off = TrashStore::new(&[], true);
        assert!(!off.active && off.mailbox.is_none());
        off.push(1, 1, 0);
        let mut counters = FakeMailbox::new("t").with_messages(4);
        off.apply_counters(&mut counters);
        assert_eq!(counters.messages, 4);
    }
}
