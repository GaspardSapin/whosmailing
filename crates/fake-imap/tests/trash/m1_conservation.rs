//! Milestone M1 of spec 07 section 19: conservation proven on 100,000 messages with an independent reader.
//!
//! The reader is a minimal IMAP client written in this file on top of the raw line client: it lists the UIDs with
//! `UID SEARCH`, reads identities with the ids fetch, and writes its own canonical sets. It does not use the
//! production client (`crates/imap` is another stream's) and does not use the fake's oracle for its own verdict;
//! the oracle is then asked too, and the two must agree.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use whosmailing_fake_imap::{GenMode, MessageLayout, TrashAllowed};

use crate::common::{ALL_MAIL, ME, Raw, last, search_numbers, uid_search};
use crate::support::{
    IdRow, TRASH, canon, copyuid, examined_mailbox, expunges, ids, selected, uid_move,
};

/// Messages of the mailbox.
const EXISTS: u32 = 100_000;
/// The UID space: 50 % more UIDs than messages, as a real account.
const UID_NEXT: u32 = 150_001;
/// UIDs per `UID SEARCH` window (the grammar's bound is 20,000).
const SEARCH_WINDOW: u32 = 20_000;
/// UIDs per ids fetch and per move (the grammar's bound).
const SLICE: usize = 500;

/// Every UID of the examined mailbox, by windowed `UID SEARCH`.
async fn list_uids(raw: &mut Raw, uid_next: u32) -> Vec<u32> {
    let mut all = Vec::new();
    let mut lo = 1;
    while lo < uid_next {
        let hi = (lo + SEARCH_WINDOW - 1).min(uid_next - 1);
        let lines = uid_search(raw, "SR", lo, hi).await;
        assert!(last(&lines).starts_with("SR OK"), "{lines:?}");
        all.extend(search_numbers(&lines));
        lo = hi + 1;
    }
    all
}

/// The identity rows of `uids`, 500 per command.
async fn read_ids(raw: &mut Raw, uids: &[u32]) -> Vec<IdRow> {
    let mut rows = Vec::with_capacity(uids.len());
    for slice in uids.chunks(SLICE) {
        let (part, tagged) = ids(raw, "ID", &canon(slice)).await;
        assert!(tagged.starts_with("ID OK"), "{tagged}");
        rows.extend(part);
    }
    rows
}

#[tokio::test]
async fn a_third_of_one_hundred_thousand_messages_moves_and_every_message_is_conserved() {
    let started = Instant::now();
    let layout = MessageLayout::new(EXISTS, UID_NEXT)
        .seed(11)
        .gen_mode(GenMode::Fast);
    let fake = whosmailing_fake_imap::FakeGmail::start(
        whosmailing_fake_imap::FakeConfig::default()
            .trash_move(whosmailing_fake_imap::TrashMoveMode::On)
            .account(whosmailing_fake_imap::FakeAccount::new(ME).with_scan_layout(layout)),
    )
    .await
    .expect("fake starts");

    // The reader's picture of the account before: UIDs, identities and flags of All Mail, an empty Trash.
    let mut reader = examined_mailbox(&fake, ALL_MAIL).await;
    let all_uids = list_uids(&mut reader, UID_NEXT).await;
    assert_eq!(all_uids.len(), EXISTS as usize);
    let before: BTreeMap<u32, IdRow> = read_ids(&mut reader, &all_uids)
        .await
        .into_iter()
        .map(|r| (r.uid, r))
        .collect();
    assert_eq!(before.len(), EXISTS as usize);
    let msgids: BTreeSet<u64> = before.values().map(|r| r.msgid).collect();
    assert_eq!(msgids.len(), EXISTS as usize, "identities are unique");
    let mut trash_reader = examined_mailbox(&fake, TRASH).await;
    assert!(read_ids(&mut trash_reader, &[1, 2, 3]).await.is_empty());
    let mut inbox = examined_mailbox(&fake, "INBOX").await;
    let inbox_before = inbox
        .cmd("N1", "STATUS \"INBOX\" (MESSAGES UIDNEXT UIDVALIDITY)")
        .await;
    let oracle_before = fake.snapshot(ME).expect("snapshot");
    let read_time = started.elapsed();

    // The writer: every third message, in canonical sets of 500 UIDs; plus a UID that never existed.
    let moved: Vec<u32> = all_uids.iter().copied().step_by(3).collect();
    let mark = fake.log_mark();
    let mut writer = selected(&fake).await;
    let wrote = Instant::now();
    let mut expunged = 0usize;
    let mut slices = 0usize;
    for slice in moved.chunks(SLICE) {
        let reply = uid_move(&mut writer, "MV", &canon(slice), TRASH).await;
        assert_eq!(last(&reply), "MV OK Success", "{reply:?}");
        assert_eq!(expunges(&reply).len(), slice.len());
        assert!(copyuid(&reply).is_some());
        expunged += slice.len();
        slices += 1;
    }
    let write_time = wrote.elapsed();
    assert_eq!(expunged, moved.len());

    // The reader's picture after, from the wire only.
    let mut reader = examined_mailbox(&fake, ALL_MAIL).await;
    let after_uids = list_uids(&mut reader, UID_NEXT).await;
    let after = read_ids(&mut reader, &after_uids).await;
    let trash_uids: Vec<u32> = (5..5 + u32::try_from(moved.len()).unwrap()).collect();
    let mut trash_reader = examined_mailbox(&fake, TRASH).await;
    let trash = read_ids(&mut trash_reader, &trash_uids).await;

    let moved_set: BTreeSet<u32> = moved.iter().copied().collect();
    // All Mail after = All Mail before minus the moved, same identities, same flags.
    let expected_after: Vec<u32> = all_uids
        .iter()
        .copied()
        .filter(|u| !moved_set.contains(u))
        .collect();
    assert_eq!(after_uids, expected_after);
    for row in &after {
        let was = &before[&row.uid];
        assert_eq!(
            (row.msgid, &row.flags),
            (was.msgid, &was.flags),
            "UID {}",
            row.uid
        );
    }
    // Trash = the moved, once each, in order, under fresh ascending UIDs, flags kept, nothing else in it.
    assert_eq!(trash.len(), moved.len());
    for (row, source) in trash.iter().zip(&moved) {
        let was = &before[source];
        assert_eq!(
            (row.msgid, &row.flags),
            (was.msgid, &was.flags),
            "source {source}"
        );
    }
    assert!(trash.windows(2).all(|w| w[0].uid < w[1].uid));
    let trash_ids: BTreeSet<u64> = trash.iter().map(|r| r.msgid).collect();
    assert_eq!(trash_ids.len(), moved.len(), "each message once");
    let after_ids: BTreeSet<u64> = after.iter().map(|r| r.msgid).collect();
    assert!(after_ids.is_disjoint(&trash_ids), "never in both");
    assert_eq!(
        &after_ids | &trash_ids,
        msgids,
        "every message is in All Mail or Trash"
    );
    assert!(trash_reader.cmd("T9", "NOOP").await.len() == 1);
    // Nothing past the Trash's last UID.
    let beyond = read_ids(
        &mut trash_reader,
        &[5 + u32::try_from(moved.len()).unwrap()],
    )
    .await;
    assert!(beyond.is_empty());
    // INBOX did not move.
    let inbox_after = inbox
        .cmd("N2", "STATUS \"INBOX\" (MESSAGES UIDNEXT UIDVALIDITY)")
        .await;
    assert_eq!(inbox_before[0], inbox_after[0]);

    // The oracle reaches the same verdict.
    let report = fake.assert_conservation(&oracle_before, &moved);
    fake.assert_no_other_write(&oracle_before);
    fake.assert_trash_moves_only(&TrashAllowed::new(moved.clone()).confirmed_at(mark));
    fake.assert_no_password_login();
    assert_eq!(
        (
            report.all_before,
            report.all_after,
            report.trash_before,
            report.trash_after
        ),
        (
            EXISTS as usize,
            EXISTS as usize - moved.len(),
            0,
            moved.len()
        )
    );
    let records = fake.move_records();
    assert_eq!(records.len(), slices);
    assert!(
        records
            .iter()
            .all(|r| r.set_canonical && r.destination_is_trash)
    );
    assert_eq!(
        records.iter().map(|r| r.moved.len()).sum::<usize>(),
        moved.len()
    );
    eprintln!(
        "M1: {EXISTS} messages, {} moved in {slices} MOVEs ({write_time:?} writing, {read_time:?} first read, {:?} in all); \
         scan mailbox heap about {} KiB",
        moved.len(),
        started.elapsed(),
        fake.scan_mailbox(ALL_MAIL).map_or(0, |m| m.heap_bytes()) / 1024
    );
    fake.shutdown().await;
}
