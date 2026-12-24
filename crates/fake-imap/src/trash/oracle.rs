//! The oracle of the Trash move's writes (spec 07 section 12): a `Snapshot` of an account before a run and the checks
//! that compare it with the account after.
//!
//! * **Conservation** (`assert_conservation`): every message that was in All Mail is still there or in Trash,
//!   exactly once, by `X-GM-MSGID`; the messages that left are exactly the ones the test says (plus the ones it
//!   deleted itself, named explicitly); nothing ever left Trash; All Mail and Trash share no message; no UID of
//!   either mailbox was reused; a moved message keeps its flags.
//! * **No other write** (`assert_no_other_write`): the list of mailboxes and their attributes, every other
//!   mailbox (counters and content digest), the `UIDVALIDITY` of Trash and the flags and labels of every message
//!   that stayed in All Mail are unchanged.
//!
//! The checks themselves are pure functions of two snapshots (`Snapshot::check_*`), so they are unit-tested without
//! a server; `FakeGmail` takes the second snapshot and panics, listing every violation, when one is found.

use std::collections::{BTreeMap, BTreeSet};

use crate::config::FakeMailbox;
use crate::state::{Shared, lock};
use crate::trash::mailbox::{TRASH_LABEL, bits_to_flags, flags_to_bits};

/// FNV-1a offset basis.
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
/// FNV-1a prime.
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// A running FNV-1a hash.
struct Fnv(u64);

impl Fnv {
    fn new() -> Fnv {
        Fnv(FNV_OFFSET)
    }

    fn eat(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(FNV_PRIME);
        }
    }
}

/// One message of All Mail or Trash as the oracle remembers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Row {
    uid: u32,
    /// The UID it had in All Mail (Trash rows only; 0 in All Mail rows).
    source_uid: u32,
    msgid: u64,
    flags: u8,
    /// A hash of the flags and labels, to see any change of an untouched message.
    meta: u64,
}

/// A mailbox other than All Mail and Trash.
#[derive(Clone, Debug, PartialEq, Eq)]
struct OtherMailbox {
    name: String,
    digest: u64,
    uid_validity: u32,
    uid_next: u32,
}

/// What an account held at one instant: the identity (`X-GM-MSGID`), flags and UIDs of All Mail and Trash, and a
/// digest of every other mailbox. Take it with `FakeGmail::snapshot` before the run under test.
#[derive(Clone, Debug)]
pub struct Snapshot {
    account: String,
    all: Vec<Row>,
    all_uid_next: u32,
    trash: Vec<Row>,
    trash_uid_next: u32,
    trash_uid_validity: u32,
    /// Every mailbox of the account, in `LIST` order, with its attributes.
    names: Vec<(String, Vec<String>)>,
    others: Vec<OtherMailbox>,
}

/// What `assert_conservation` counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConservationReport {
    /// Messages in All Mail at the snapshot.
    pub all_before: usize,
    /// Messages in All Mail now.
    pub all_after: usize,
    /// Messages in Trash at the snapshot.
    pub trash_before: usize,
    /// Messages in Trash now.
    pub trash_after: usize,
    /// Messages the test said moved.
    pub moved: usize,
    /// Messages the test said it deleted itself.
    pub external_deleted: usize,
}

impl Snapshot {
    /// The address of the account.
    pub fn account(&self) -> &str {
        &self.account
    }

    /// `(UID, X-GM-MSGID)` of every message of All Mail, ascending by UID.
    pub fn all_mail_ids(&self) -> Vec<(u32, u64)> {
        self.all.iter().map(|r| (r.uid, r.msgid)).collect()
    }

    /// `(UID, X-GM-MSGID)` of every message of Trash, ascending by UID.
    pub fn trash_ids(&self) -> Vec<(u32, u64)> {
        self.trash.iter().map(|r| (r.uid, r.msgid)).collect()
    }

    /// Messages in All Mail.
    pub fn all_mail_len(&self) -> usize {
        self.all.len()
    }

    /// Messages in Trash.
    pub fn trash_len(&self) -> usize {
        self.trash.len()
    }

    /// The conservation rules between this snapshot (before) and `now` (after) for the messages `moved` (their UIDs
    /// in All Mail) and `external_deleted` (messages the test deleted itself). Output: the counts, or every
    /// violation found.
    pub fn check_conservation(
        &self,
        now: &Snapshot,
        moved: &[u32],
        external_deleted: &[u32],
    ) -> Result<ConservationReport, Vec<String>> {
        let mut problems = Vec::new();
        if self.account != now.account {
            problems.push("the snapshots are of two accounts".to_owned());
        }
        let before: BTreeMap<u32, &Row> = self.all.iter().map(|r| (r.uid, r)).collect();
        let mut gone: BTreeSet<u32> = BTreeSet::new();
        for (uids, what) in [(moved, "moved"), (external_deleted, "deleted")] {
            for uid in uids {
                if !before.contains_key(uid) {
                    problems.push(format!("UID {uid} is said {what} but was not in All Mail"));
                }
                if !gone.insert(*uid) {
                    problems.push(format!("UID {uid} is named twice"));
                }
            }
        }
        // All Mail: nothing vanished, nothing reappeared, no UID reused.
        let mut still: BTreeSet<u32> = BTreeSet::new();
        for row in &now.all {
            still.insert(row.uid);
            if row.uid >= self.all_uid_next {
                continue;
            }
            match before.get(&row.uid) {
                None => problems.push(format!("All Mail UID {} was never there", row.uid)),
                Some(b) if b.msgid != row.msgid => problems.push(format!(
                    "All Mail UID {} now holds another message (reused UID)",
                    row.uid
                )),
                Some(_) => {}
            }
            if gone.contains(&row.uid) {
                problems.push(format!("UID {} moved but is still in All Mail", row.uid));
            }
        }
        for row in &self.all {
            if !gone.contains(&row.uid) && !still.contains(&row.uid) {
                problems.push(format!(
                    "UID {} left All Mail and nobody moved it (expunged)",
                    row.uid
                ));
            }
        }
        if now.all_uid_next < self.all_uid_next || now.trash_uid_next < self.trash_uid_next {
            problems.push("a UIDNEXT went down".to_owned());
        }
        if now.trash_uid_validity != self.trash_uid_validity {
            problems.push("the UIDVALIDITY of Trash changed".to_owned());
        }
        // Trash: nothing left, each message once, the new ones are the moved ones.
        let trash_now: BTreeMap<u32, &Row> = now.trash.iter().map(|r| (r.uid, r)).collect();
        for row in &self.trash {
            match trash_now.get(&row.uid) {
                Some(n) if n.msgid == row.msgid => {}
                _ => problems.push(format!("Trash UID {} left Trash or changed", row.uid)),
            }
        }
        let mut seen_ids: BTreeSet<u64> = BTreeSet::new();
        for row in &now.trash {
            if !seen_ids.insert(row.msgid) {
                problems.push(format!("message {} is in Trash twice", row.msgid));
            }
        }
        let old_trash: BTreeSet<u32> = self.trash.iter().map(|r| r.uid).collect();
        let mut new_sources: BTreeSet<u32> = BTreeSet::new();
        for row in now.trash.iter().filter(|r| !old_trash.contains(&r.uid)) {
            if row.uid < self.trash_uid_next {
                problems.push(format!("Trash UID {} reuses an old UID", row.uid));
            }
            if !new_sources.insert(row.source_uid) {
                problems.push(format!("UID {} entered Trash twice", row.source_uid));
            }
            match before.get(&row.source_uid) {
                Some(b) if moved.contains(&row.source_uid) => {
                    if b.msgid != row.msgid {
                        problems.push(format!(
                            "Trash UID {} is not the message of All Mail UID {}",
                            row.uid, row.source_uid
                        ));
                    }
                    if b.flags != row.flags {
                        problems.push(format!(
                            "Trash UID {} lost the flags of its message",
                            row.uid
                        ));
                    }
                }
                _ => problems.push(format!(
                    "Trash UID {} came from UID {}, which nobody moved",
                    row.uid, row.source_uid
                )),
            }
        }
        for uid in moved {
            if !new_sources.contains(uid) {
                problems.push(format!("UID {uid} moved but did not arrive in Trash"));
            }
        }
        // One place at a time.
        let in_trash: BTreeSet<u64> = now.trash.iter().map(|r| r.msgid).collect();
        for row in &now.all {
            if in_trash.contains(&row.msgid) {
                problems.push(format!("message {} is in All Mail and in Trash", row.msgid));
            }
        }
        if problems.is_empty() {
            Ok(ConservationReport {
                all_before: self.all.len(),
                all_after: now.all.len(),
                trash_before: self.trash.len(),
                trash_after: now.trash.len(),
                moved: moved.len(),
                external_deleted: external_deleted.len(),
            })
        } else {
            Err(problems)
        }
    }

    /// The "no other write" rules between this snapshot and `now`; `touched` names All Mail UIDs the test changed
    /// itself (their flags and labels may differ).
    pub fn check_no_other_write(&self, now: &Snapshot, touched: &[u32]) -> Result<(), Vec<String>> {
        let mut problems = Vec::new();
        if self.names != now.names {
            problems.push("the list of mailboxes or their attributes changed".to_owned());
        }
        if self.others != now.others {
            problems.push(format!(
                "another mailbox changed: {:?} became {:?}",
                self.others, now.others
            ));
        }
        if self.trash_uid_validity != now.trash_uid_validity {
            problems.push("the UIDVALIDITY of Trash changed".to_owned());
        }
        let after: BTreeMap<u32, &Row> = now.all.iter().map(|r| (r.uid, r)).collect();
        for row in &self.all {
            if let Some(n) = after.get(&row.uid)
                && n.meta != row.meta
                && !touched.contains(&row.uid)
            {
                problems.push(format!(
                    "the flags or labels of untouched UID {} changed",
                    row.uid
                ));
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems)
        }
    }
}

/// A hash of the flags and labels of a message.
fn meta_hash(flags: &[&str], labels: &[String]) -> u64 {
    let mut hash = Fnv::new();
    for flag in flags {
        hash.eat(flag.as_bytes());
        hash.eat(&[0]);
    }
    hash.eat(&[1]);
    for label in labels {
        hash.eat(label.as_bytes());
        hash.eat(&[0]);
    }
    hash.0
}

/// The digest of a mailbox nobody serves messages for: its name, attributes and counters.
fn static_digest(mailbox: &FakeMailbox) -> u64 {
    let mut hash = Fnv::new();
    hash.eat(mailbox.name.as_bytes());
    for attribute in &mailbox.attributes {
        hash.eat(&[0]);
        hash.eat(attribute.as_bytes());
    }
    for number in [
        mailbox.messages,
        mailbox.recent,
        mailbox.uid_validity,
        mailbox.uid_next,
    ] {
        hash.eat(&number.to_le_bytes());
    }
    hash.eat(&mailbox.highest_modseq.unwrap_or(0).to_le_bytes());
    hash.0
}

/// Takes the snapshot of an account. `None` for an unknown address. The Trash lock is held while All Mail is read,
/// so a `UID MOVE` running meanwhile is seen whole or not at all.
pub(crate) fn snapshot(shared: &Shared, email: &str) -> Option<Snapshot> {
    let account = shared.account(email)?;
    let trash = lock(&account.trash);
    let all_index = account.mailboxes.iter().position(|m| {
        m.scan.is_some() && m.attributes.iter().any(|a| a.eq_ignore_ascii_case("\\All"))
    });
    let mut all = Vec::new();
    let mut all_uid_next = 1;
    if let Some(scan) = all_index
        .and_then(|i| account.mailboxes.get(i))
        .and_then(|m| m.scan.clone())
    {
        let state = scan.snapshot();
        all_uid_next = state.uid_next;
        all.reserve(state.uids.len() as usize);
        for (uid, _) in state.uids.range(1, u32::MAX) {
            let message = state.compose(&scan, uid);
            all.push(Row {
                uid,
                source_uid: 0,
                msgid: message.gm_msgid,
                flags: flags_to_bits(&message.flags),
                meta: meta_hash(&message.flags, &message.labels),
            });
        }
    }
    let trash_rows: Vec<Row> = trash
        .entries()
        .iter()
        .map(|e| Row {
            uid: e.uid,
            source_uid: e.source_uid,
            msgid: e.gm_msgid,
            flags: e.flags,
            meta: meta_hash(&bits_to_flags(e.flags), &[TRASH_LABEL.to_owned()]),
        })
        .collect();
    let mut others = Vec::new();
    for (i, mailbox) in account.mailboxes.iter().enumerate() {
        if Some(i) == all_index || Some(i) == trash.mailbox {
            continue;
        }
        let mut now = mailbox.clone();
        let digest = match mailbox.scan.clone() {
            Some(scan) => {
                scan.apply_counters(&mut now);
                scan.digest()
            }
            None => static_digest(mailbox),
        };
        others.push(OtherMailbox {
            name: mailbox.name.clone(),
            digest,
            uid_validity: now.uid_validity,
            uid_next: now.uid_next,
        });
    }
    Some(Snapshot {
        account: account.email.clone(),
        all,
        all_uid_next,
        trash: trash_rows,
        trash_uid_next: trash.uid_next,
        trash_uid_validity: trash.uid_validity,
        names: account
            .mailboxes
            .iter()
            .map(|m| (m.name.clone(), m.attributes.clone()))
            .collect(),
        others,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_row(uid: u32, msgid: u64, flags: u8) -> Row {
        Row {
            uid,
            source_uid: 0,
            msgid,
            flags,
            meta: u64::from(flags),
        }
    }

    fn trash_row(uid: u32, source_uid: u32, msgid: u64, flags: u8) -> Row {
        Row {
            uid,
            source_uid,
            msgid,
            flags,
            meta: 0,
        }
    }

    fn before() -> Snapshot {
        Snapshot {
            account: "a@gmail.com".into(),
            all: vec![all_row(1, 101, 0), all_row(2, 102, 1), all_row(5, 105, 0)],
            all_uid_next: 9,
            trash: vec![trash_row(3, 40, 900, 0)],
            trash_uid_next: 4,
            trash_uid_validity: 7,
            names: vec![("INBOX".into(), vec![])],
            others: vec![OtherMailbox {
                name: "INBOX".into(),
                digest: 1,
                uid_validity: 1,
                uid_next: 2,
            }],
        }
    }

    /// `before()` after UID 2 moved to Trash UID 4.
    fn after_one_move() -> Snapshot {
        let mut now = before();
        now.all.remove(1);
        now.trash.push(trash_row(4, 2, 102, 1));
        now.trash_uid_next = 5;
        now
    }

    fn violations(now: &Snapshot, moved: &[u32]) -> Vec<String> {
        before()
            .check_conservation(now, moved, &[])
            .err()
            .unwrap_or_default()
    }

    #[test]
    fn an_honest_move_conserves_everything() {
        let report = before()
            .check_conservation(&after_one_move(), &[2], &[])
            .expect("conserved");
        assert_eq!(
            (
                report.all_before,
                report.all_after,
                report.trash_before,
                report.trash_after
            ),
            (3, 2, 1, 2)
        );
        assert!(
            before()
                .check_no_other_write(&after_one_move(), &[])
                .is_ok()
        );
        assert!(before().check_conservation(&before(), &[], &[]).is_ok());
    }

    #[test]
    fn a_message_that_vanished_is_an_expunge() {
        let mut now = after_one_move();
        now.all.remove(0);
        let found = violations(&now, &[2]);
        assert!(found.iter().any(|p| p.contains("expunged")), "{found:?}");
        // The test may own up to a deletion of its own.
        assert!(before().check_conservation(&now, &[2], &[1]).is_ok());
    }

    #[test]
    fn a_message_in_both_places_or_nowhere_fails() {
        let mut both = after_one_move();
        both.all.insert(1, all_row(2, 102, 1));
        assert!(
            violations(&both, &[2])
                .iter()
                .any(|p| p.contains("still in All Mail"))
        );
        let mut nowhere = after_one_move();
        nowhere.trash.pop();
        assert!(
            violations(&nowhere, &[2])
                .iter()
                .any(|p| p.contains("did not arrive"))
        );
    }

    #[test]
    fn nothing_may_leave_trash_and_nothing_enters_it_twice() {
        let mut left = after_one_move();
        left.trash.remove(0);
        assert!(
            violations(&left, &[2])
                .iter()
                .any(|p| p.contains("left Trash"))
        );
        let mut twice = after_one_move();
        twice.trash.push(trash_row(5, 2, 102, 1));
        let found = violations(&twice, &[2]);
        assert!(found.iter().any(|p| p.contains("twice")), "{found:?}");
    }

    #[test]
    fn flags_identity_and_uid_reuse_are_checked() {
        let mut flags = after_one_move();
        if let Some(row) = flags.trash.last_mut() {
            row.flags = 0;
        }
        assert!(violations(&flags, &[2]).iter().any(|p| p.contains("flags")));
        let mut other = after_one_move();
        if let Some(row) = other.trash.last_mut() {
            row.msgid = 7;
        }
        assert!(
            violations(&other, &[2])
                .iter()
                .any(|p| p.contains("not the message"))
        );
        let mut reused = after_one_move();
        if let Some(row) = reused.trash.last_mut() {
            row.uid = 3;
        }
        assert!(!violations(&reused, &[2]).is_empty());
        let mut swapped = after_one_move();
        if let Some(row) = swapped.all.first_mut() {
            row.msgid = 555;
        }
        assert!(
            violations(&swapped, &[2])
                .iter()
                .any(|p| p.contains("reused UID"))
        );
        let mut down = after_one_move();
        down.trash_uid_next = 2;
        assert!(
            violations(&down, &[2])
                .iter()
                .any(|p| p.contains("went down"))
        );
    }

    #[test]
    fn a_trash_message_nobody_moved_or_an_unknown_uid_fails() {
        let mut extra = after_one_move();
        extra.trash.push(trash_row(5, 5, 105, 0));
        extra.all.remove(1);
        assert!(
            violations(&extra, &[2])
                .iter()
                .any(|p| p.contains("nobody moved"))
        );
        assert!(
            violations(&after_one_move(), &[77])
                .iter()
                .any(|p| p.contains("not in All Mail"))
        );
        assert!(
            violations(&after_one_move(), &[2, 2])
                .iter()
                .any(|p| p.contains("twice"))
        );
    }

    #[test]
    fn other_writes_are_seen() {
        let base = before();
        let mut renamed = after_one_move();
        renamed.names.push(("New".into(), vec![]));
        assert!(base.check_no_other_write(&renamed, &[]).is_err());
        let mut inbox = after_one_move();
        if let Some(o) = inbox.others.first_mut() {
            o.digest = 2;
        }
        assert!(base.check_no_other_write(&inbox, &[]).is_err());
        let mut validity = after_one_move();
        validity.trash_uid_validity = 8;
        assert!(base.check_no_other_write(&validity, &[]).is_err());
        let mut starred = after_one_move();
        if let Some(row) = starred.all.first_mut() {
            row.meta = 99;
        }
        assert!(base.check_no_other_write(&starred, &[]).is_err());
        assert!(
            base.check_no_other_write(&starred, &[1]).is_ok(),
            "named by the test"
        );
    }
}
