//! One view of All Mail per session (spec 07 D19, 5.4, amendment of 2026-12-22): a session sees the mailbox as it
//! was when it opened it, until a `NOOP` (or a new `EXAMINE`) refreshes it; `ViewNewConnectionOnly` takes the `NOOP`
//! away; `ViewDelay` keeps a moved message visible to everyone for a while. The conservation oracle reads the real
//! mailbox, never a view.

use std::time::{Duration, Instant};

use whosmailing_fake_imap::Fault;

use crate::common::{ALL_MAIL, ME, last};
use crate::support::{
    TRASH, canon, examined_mailbox, expunges, ids, selected, trash_move_fake, uid_move,
};

#[tokio::test]
async fn a_plain_fetch_does_not_refresh_a_session_but_a_noop_does_and_says_what_left() {
    let fake = trash_move_fake(60, 100).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let moved = [uids[1], uids[4], uids[5]];
    let set = canon(&moved);
    let mut reader = examined_mailbox(&fake, ALL_MAIL).await;
    let mut writer = selected(&fake).await;
    let reply = uid_move(&mut writer, "M1", &set, TRASH).await;
    assert_eq!(expunges(&reply).len(), 3, "{reply:?}");

    // The reader still sees all three, two fetches in a row.
    for tag in ["I1", "I2"] {
        let (rows, _) = ids(&mut reader, tag, &set).await;
        assert_eq!(rows.iter().map(|r| r.uid).collect::<Vec<_>>(), moved);
    }
    // The NOOP refreshes it and sends the pending expunges, the sequence numbers shifting as each one goes.
    let lines = reader.cmd("N1", "NOOP").await;
    assert!(last(&lines).starts_with("N1 OK"), "{lines:?}");
    assert_eq!(expunges(&lines), [2, 4, 4], "{lines:?}");
    let (rows, _) = ids(&mut reader, "I3", &set).await;
    assert!(rows.is_empty(), "{rows:?}");
    // A second NOOP has nothing left to say.
    assert!(expunges(&reader.cmd("N2", "NOOP").await).is_empty());
    fake.shutdown().await;
}

#[tokio::test]
async fn the_session_that_moved_is_told_by_its_own_expunges() {
    let fake = trash_move_fake(60, 100).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let set = canon(&uids[..2]);
    let mut writer = selected(&fake).await;
    uid_move(&mut writer, "M1", &set, TRASH).await;
    assert!(expunges(&writer.cmd("N1", "NOOP").await).is_empty());
    fake.shutdown().await;
}

#[tokio::test]
async fn a_new_connection_sees_the_move_at_once() {
    let fake = trash_move_fake(60, 100).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let set = canon(&uids[..3]);
    let mut writer = selected(&fake).await;
    uid_move(&mut writer, "M1", &set, TRASH).await;
    let mut fresh = examined_mailbox(&fake, ALL_MAIL).await;
    let (rows, _) = ids(&mut fresh, "I1", &set).await;
    assert!(rows.is_empty());
    fake.shutdown().await;
}

#[tokio::test]
async fn a_star_is_a_change_of_the_view_too() {
    let fake = trash_move_fake(60, 100).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let target = uids[2];
    let flagged = |rows: &[crate::support::IdRow]| {
        rows.iter()
            .any(|r| r.flags.iter().any(|f| f == "\\Flagged"))
    };
    let mut reader = examined_mailbox(&fake, ALL_MAIL).await;
    fake.mutate(
        ME,
        ALL_MAIL,
        &[whosmailing_fake_imap::Mutation::SetFlagged(target, true)],
    )
    .unwrap();
    let set = canon(&[target]);
    assert!(!flagged(&ids(&mut reader, "I1", &set).await.0));
    reader.cmd("N1", "NOOP").await;
    assert!(flagged(&ids(&mut reader, "I2", &set).await.0));
    fake.shutdown().await;
}

#[tokio::test]
async fn view_new_connection_only_takes_the_noop_away() {
    let fake = trash_move_fake(60, 100).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let set = canon(&uids[..3]);
    fake.set_faults(vec![Fault::ViewNewConnectionOnly]);
    let mut reader = examined_mailbox(&fake, ALL_MAIL).await;
    let mut writer = selected(&fake).await;
    uid_move(&mut writer, "M1", &set, TRASH).await;
    let lines = reader.cmd("N1", "NOOP").await;
    assert!(expunges(&lines).is_empty(), "{lines:?}");
    assert_eq!(ids(&mut reader, "I1", &set).await.0.len(), 3);
    let mut fresh = examined_mailbox(&fake, ALL_MAIL).await;
    assert!(ids(&mut fresh, "I2", &set).await.0.is_empty());
    fake.shutdown().await;
}

#[tokio::test]
async fn view_delay_keeps_the_move_visible_to_everyone_for_a_while() {
    let fake = trash_move_fake(60, 100).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let set = canon(&uids[..3]);
    let before = fake.snapshot(ME).expect("snapshot");
    fake.set_faults(vec![Fault::ViewDelay(400)]);
    let mut writer = selected(&fake).await;
    let started = Instant::now();
    uid_move(&mut writer, "M1", &set, TRASH).await;
    // Even a new connection, even after a NOOP, still sees them (they keep their old sequence numbers).
    let mut fresh = examined_mailbox(&fake, ALL_MAIL).await;
    fresh.cmd("N1", "NOOP").await;
    let (rows, _) = ids(&mut fresh, "I1", &set).await;
    assert_eq!(rows.iter().map(|r| r.uid).collect::<Vec<_>>(), uids[..3]);
    // The real mailbox is already without them: the oracle reads it, not a view.
    fake.assert_conservation(&before, &uids[..3]);
    let wait = Duration::from_millis(450).saturating_sub(started.elapsed());
    tokio::time::sleep(wait).await;
    // After the delay the veil is gone: this session's own view was taken after the move, so it is empty at once.
    let (rows, _) = ids(&mut fresh, "I2", &set).await;
    assert!(rows.is_empty(), "{rows:?}");
    let mut later = examined_mailbox(&fake, ALL_MAIL).await;
    assert!(ids(&mut later, "I4", &set).await.0.is_empty());
    fake.shutdown().await;
}

#[tokio::test]
async fn view_delay_is_cut_to_a_minute() {
    // Not waited for: the fault is accepted with any value and a huge one still ends (cut at 60 s).
    let fake = trash_move_fake(20, 40).await;
    fake.set_faults(vec![Fault::ViewDelay(u64::MAX)]);
    let uids = fake.existing_uids(ALL_MAIL);
    let mut writer = selected(&fake).await;
    uid_move(&mut writer, "M1", &canon(&uids[..1]), TRASH).await;
    fake.shutdown().await;
}
