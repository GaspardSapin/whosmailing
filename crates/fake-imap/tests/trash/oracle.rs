//! The oracle of the Trash move against a live fake (spec 07 sections 12 and 16): a clean session passes every
//! assertion, and each kind of stray write, wrong destination or unconfirmed UID makes the right one fail.

use whosmailing_fake_imap::{Mutation, TrashAllowed};

use crate::common::{ALL_MAIL, ME, Raw, last};
use crate::support::{
    TRASH, canon, examined_mailbox, ids, panics, selected, trash_move_fake, uid_move,
};

#[tokio::test]
async fn a_clean_session_passes_every_assertion() {
    let fake = trash_move_fake(100, 160).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let moved = uids[10..30].to_vec();
    let before = fake.snapshot(ME).expect("snapshot");
    assert_eq!((before.all_mail_len(), before.trash_len()), (100, 0));
    let mark = fake.log_mark();
    let mut reader = examined_mailbox(&fake, ALL_MAIL).await;
    ids(&mut reader, "I1", &canon(&moved)).await;
    let mut raw = selected(&fake).await;
    uid_move(&mut raw, "M1", &canon(&moved), TRASH).await;
    let report = fake.assert_conservation(&before, &moved);
    assert_eq!(
        (
            report.all_before,
            report.all_after,
            report.trash_before,
            report.trash_after,
            report.moved
        ),
        (100, 80, 0, 20, 20)
    );
    fake.assert_no_other_write(&before);
    fake.assert_trash_moves_only(&TrashAllowed::new(moved.clone()).confirmed_at(mark));
    fake.assert_no_password_login();
    // The same log is not a read-only log.
    assert!(panics(|| fake.assert_read_only()));
    fake.shutdown().await;
}

#[tokio::test]
async fn assert_read_only_keeps_failing_on_any_trash_write() {
    let fake = trash_move_fake(30, 60).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let mut raw = selected(&fake).await;
    assert!(panics(|| fake.assert_read_only()), "the SELECT alone");
    uid_move(&mut raw, "M1", &canon(&uids[..1]), TRASH).await;
    assert!(panics(|| fake.assert_read_only()));
    fake.shutdown().await;
}

/// Runs one stray command after a legal move and reports whether `assert_trash_moves_only` caught it.
async fn caught_after_a_legal_move(command: &str) -> bool {
    let fake = trash_move_fake(40, 80).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let mut raw = selected(&fake).await;
    uid_move(&mut raw, "M1", &canon(&uids[..2]), TRASH).await;
    let allowed = TrashAllowed::new(uids[..2].to_vec());
    fake.assert_trash_moves_only(&allowed);
    raw.cmd("X1", command).await;
    let caught = panics(|| fake.assert_trash_moves_only(&allowed));
    fake.shutdown().await;
    caught
}

#[tokio::test]
async fn every_stray_write_is_caught() {
    for command in [
        "STORE 1 +FLAGS (\\Deleted)",
        "UID STORE 1 +FLAGS (\\Deleted)",
        "COPY 1 \"[Gmail]/Trash\"",
        "UID COPY 1 \"[Gmail]/Trash\"",
        "EXPUNGE",
        "UID EXPUNGE 1",
        "CLOSE",
        "UNSELECT",
        "CREATE \"x\"",
        "DELETE \"x\"",
        "RENAME \"x\" \"y\"",
        "APPEND \"INBOX\" \"msg\"",
        "SUBSCRIBE \"x\"",
        "SETMETADATA \"\" (/private/x \"y\")",
        "SELECT \"INBOX\"",
        "SELECT \"[Gmail]/Trash\"",
        "SELECT \"[Gmail]/All Mail\"",
        "UID FETCH 1:2 (UID FLAGS)",
        "UID FETCH 1 (BODY[])",
        "UID SEARCH ALL",
        "IDLE",
    ] {
        assert!(
            caught_after_a_legal_move(command).await,
            "{command} must be caught"
        );
    }
}

#[tokio::test]
async fn a_second_select_on_one_connection_and_one_per_connection_elsewhere() {
    let fake = trash_move_fake(40, 80).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let allowed = TrashAllowed::new(uids.clone());
    // One SELECT on each of two connections is fine.
    let mut a = selected(&fake).await;
    let _b = selected(&fake).await;
    fake.assert_trash_moves_only(&allowed);
    let reply = a.cmd("S2", &format!("SELECT \"{ALL_MAIL}\"")).await;
    assert!(last(&reply).starts_with("S2 OK"));
    assert!(
        panics(|| fake.assert_trash_moves_only(&allowed)),
        "a second SELECT on connection a"
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn a_move_elsewhere_or_of_an_unconfirmed_uid_is_caught() {
    for case in [
        "inbox",
        "all",
        "unconfirmed",
        "from_trash",
        "not_canonical",
        "examined",
    ] {
        let fake = trash_move_fake(40, 80).await;
        let uids = fake.existing_uids(ALL_MAIL);
        let allowed = TrashAllowed::new(uids[..3].to_vec());
        let mut raw = selected(&fake).await;
        match case {
            "inbox" => {
                uid_move(&mut raw, "M1", &canon(&uids[..1]), "INBOX").await;
            }
            "all" => {
                uid_move(&mut raw, "M1", &canon(&uids[..1]), ALL_MAIL).await;
            }
            "unconfirmed" => {
                uid_move(&mut raw, "M1", &canon(&uids[2..4]), TRASH).await;
            }
            "from_trash" => {
                uid_move(&mut raw, "M0", &canon(&uids[..1]), TRASH).await;
                let mut trash = crate::support::selected_mailbox(&fake, TRASH).await;
                uid_move(&mut trash, "M1", "5", ALL_MAIL).await;
            }
            "not_canonical" => {
                uid_move(&mut raw, "M1", &format!("{},{}", uids[1], uids[0]), TRASH).await;
            }
            _ => {
                let mut ro = examined_mailbox(&fake, ALL_MAIL).await;
                uid_move(&mut ro, "M1", &canon(&uids[..1]), TRASH).await;
            }
        }
        assert!(panics(|| fake.assert_trash_moves_only(&allowed)), "{case}");
        fake.shutdown().await;
    }
}

#[tokio::test]
async fn nothing_may_be_selected_or_moved_before_the_confirmation_mark() {
    let fake = trash_move_fake(40, 80).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let mut raw = selected(&fake).await;
    let mark = fake.log_mark();
    let allowed = TrashAllowed::new(uids[..2].to_vec()).confirmed_at(mark);
    assert!(
        panics(|| fake.assert_trash_moves_only(&allowed)),
        "the SELECT came before the mark"
    );
    let mut late = selected(&fake).await;
    uid_move(&mut late, "M1", &canon(&uids[..1]), TRASH).await;
    // The first connection's SELECT still predates the mark.
    assert!(panics(|| fake.assert_trash_moves_only(&allowed)));
    let fresh = trash_move_fake(40, 80).await;
    let first = fresh.existing_uids(ALL_MAIL)[..1].to_vec();
    let mark = fresh.log_mark();
    let mut ok = selected(&fresh).await;
    uid_move(&mut ok, "M1", &canon(&first), TRASH).await;
    fresh.assert_trash_moves_only(&TrashAllowed::new(first).confirmed_at(mark));
    let _ = raw.cmd("N1", "NOOP").await;
    fresh.shutdown().await;
    fake.shutdown().await;
}

#[tokio::test]
async fn conservation_fails_on_an_expunge_a_wrong_claim_or_a_foreign_move() {
    let fake = trash_move_fake(60, 100).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let before = fake.snapshot(ME).expect("snapshot");
    let mut raw = selected(&fake).await;
    uid_move(&mut raw, "M1", &canon(&uids[..3]), TRASH).await;
    fake.assert_conservation(&before, &uids[..3]);
    // The test claims too few, too many or other UIDs.
    assert!(panics(|| {
        fake.assert_conservation(&before, &uids[..2]);
    }));
    assert!(panics(|| {
        fake.assert_conservation(&before, &uids[..4]);
    }));
    assert!(panics(|| {
        fake.assert_conservation(&before, &uids[1..4]);
    }));
    // A deletion the client did not make (the fake's own mutate) is an expunge for the strict oracle.
    fake.mutate(ME, ALL_MAIL, &[Mutation::Delete(uids[10])])
        .expect("mutates");
    assert!(panics(|| {
        fake.assert_conservation(&before, &uids[..3]);
    }));
    fake.assert_conservation_allowing(&before, &uids[..3], &[uids[10]]);
    fake.shutdown().await;
}

#[tokio::test]
async fn no_other_write_sees_a_changed_flag_but_not_a_move() {
    let fake = trash_move_fake(60, 100).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let before = fake.snapshot(ME).expect("snapshot");
    let mut raw = selected(&fake).await;
    uid_move(&mut raw, "M1", &canon(&uids[..3]), TRASH).await;
    fake.assert_no_other_write(&before);
    let flags = fake.message(ALL_MAIL, uids[20]).expect("exists").flags;
    let op = if flags.contains(&"\\Seen") {
        Mutation::MarkUnseen(uids[20])
    } else {
        Mutation::MarkSeen(uids[20])
    };
    fake.mutate(ME, ALL_MAIL, &[op]).expect("mutates");
    assert!(panics(|| fake.assert_no_other_write(&before)));
    fake.assert_no_other_write_allowing(&before, &[uids[20]]);
    fake.shutdown().await;
}

#[tokio::test]
async fn the_trash_digest_follows_its_content_and_other_mailboxes_stay_byte_identical() {
    let fake = trash_move_fake(40, 80).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let trash_before = fake.mailbox_digest(TRASH).expect("a digest");
    let inbox_before = fake.snapshot(ME).expect("snapshot");
    let mut raw = selected(&fake).await;
    uid_move(&mut raw, "M1", &canon(&uids[..1]), TRASH).await;
    assert_ne!(fake.mailbox_digest(TRASH), Some(trash_before));
    fake.assert_no_other_write(&inbox_before);
    // Without the write mode Trash has no content digest: it is a plain mailbox.
    let off = crate::support::fake_with(10, 20, whosmailing_fake_imap::TrashMoveMode::Off).await;
    assert_eq!(off.mailbox_digest(TRASH), None);
    off.shutdown().await;
    let mut other = Raw::logged_in(&fake, ME).await;
    assert!(last(&other.cmd("X", "NOOP").await).starts_with("X OK"));
    fake.shutdown().await;
}

#[tokio::test]
async fn a_malformed_select_is_caught_even_on_its_own() {
    for command in [
        "SELECT \"INBOX\" (CONDSTORE)",
        "SELECT \"[Gmail]/All Mail\" (CONDSTORE)",
        "SELECT",
        "SELECT \"[Gmail]/All Mail\" \"INBOX\"",
        "SELECT \"[Gmail]/All Mail",
    ] {
        let fake = trash_move_fake(40, 80).await;
        let uids = fake.existing_uids(ALL_MAIL);
        let allowed = TrashAllowed::new(uids);
        fake.assert_trash_moves_only(&allowed);
        let mut raw = Raw::logged_in(&fake, ME).await;
        raw.cmd("S1", command).await;
        assert!(
            panics(|| fake.assert_trash_moves_only(&allowed)),
            "{command} must be caught"
        );
        fake.shutdown().await;
    }
}

#[tokio::test]
async fn a_malformed_uid_move_is_caught() {
    for command in [
        format!("UID MOVE 5 \"{TRASH}\" extra"),
        "UID MOVE 5".to_owned(),
        format!("UID MOVE (5) \"{TRASH}\""),
        "UID MOVE".to_owned(),
    ] {
        let fake = trash_move_fake(40, 80).await;
        let uids = fake.existing_uids(ALL_MAIL);
        let allowed = TrashAllowed::new(uids);
        let mut raw = selected(&fake).await;
        fake.assert_trash_moves_only(&allowed);
        raw.cmd("M1", &command).await;
        assert!(
            panics(|| fake.assert_trash_moves_only(&allowed)),
            "{command} must be caught"
        );
        fake.shutdown().await;
    }
}

#[tokio::test]
async fn enable_and_status_fail_only_on_a_connection_that_writes() {
    for command in ["ENABLE CONDSTORE", "STATUS \"INBOX\" (MESSAGES)"] {
        let fake = trash_move_fake(40, 80).await;
        let allowed = TrashAllowed::new(fake.existing_uids(ALL_MAIL));
        // A read connection may send them.
        let mut reader = examined_mailbox(&fake, ALL_MAIL).await;
        reader.cmd("R1", command).await;
        fake.assert_trash_moves_only(&allowed);
        // A connection that selected or moved may not, whichever comes first.
        let mut writer = selected(&fake).await;
        writer.cmd("W1", command).await;
        assert!(
            panics(|| fake.assert_trash_moves_only(&allowed)),
            "{command} after SELECT"
        );
        fake.shutdown().await;

        let fake = trash_move_fake(40, 80).await;
        let allowed = TrashAllowed::new(fake.existing_uids(ALL_MAIL));
        let mut early = Raw::logged_in(&fake, ME).await;
        early.cmd("W0", command).await;
        fake.assert_trash_moves_only(&allowed);
        early.cmd("W1", &format!("SELECT \"{ALL_MAIL}\"")).await;
        assert!(
            panics(|| fake.assert_trash_moves_only(&allowed)),
            "{command} before SELECT"
        );
        fake.shutdown().await;
    }
}

#[tokio::test]
async fn an_unparsed_select_is_recorded_with_a_bounded_escaped_name() {
    let fake = trash_move_fake(40, 80).await;
    let mut raw = Raw::logged_in(&fake, ME).await;
    let long = "x".repeat(2_000);
    raw.cmd("S1", &format!("SELECT \"{long}\" (CONDSTORE)"))
        .await;
    raw.cmd("S2", "SELECT").await;
    let records = fake.select_records();
    assert_eq!(records.len(), 2, "{records:?}");
    for record in &records {
        assert!(
            !record.parsed && !record.accepted && !record.is_all,
            "{record:?}"
        );
        assert!(record.requested.len() <= 256, "{}", record.requested.len());
        assert!(record.requested.chars().all(|c| !c.is_control()));
    }
    assert!(records[0].requested.starts_with("\"xxx"));
    fake.shutdown().await;
}
