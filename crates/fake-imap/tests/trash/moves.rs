//! `SELECT` and `UID MOVE` (spec 07 section 12): semantics, Trash, refusals, the write-mode switch.

use whosmailing_fake_imap::{
    CommandClass, FakeAccount, FakeConfig, FakeGmail, Locale, MessageLayout, MoveAnswer, Profile,
    TrashAllowed, TrashMoveMode,
};

use crate::common::{ALL_MAIL, ME, Raw, last};
use crate::support::{
    TRASH, canon, copyuid, examined_mailbox, expunges, fake_with, ids, panics, selected,
    selected_mailbox, trash_move_fake, uid_move,
};

/// UIDVALIDITY of the English Trash: `BASE_UID_VALIDITY` (1000) plus its index (8) in the standard set.
const TRASH_VALIDITY: u32 = 1008;
/// The `UIDNEXT` the English Trash is configured with (4 messages, so 5).
const TRASH_FIRST_UID: u32 = 5;

#[tokio::test]
async fn select_is_read_write_and_reports_the_counters() {
    let fake = trash_move_fake(60, 100).await;
    let mut raw = Raw::logged_in(&fake, ME).await;
    let reply = raw.cmd("S1", &format!("SELECT \"{ALL_MAIL}\"")).await;
    let text = reply.join("\n");
    for expected in [
        "* FLAGS (",
        "[PERMANENTFLAGS (",
        "\\*)]",
        "* 60 EXISTS",
        "[UIDNEXT 100]",
        "[UIDVALIDITY 1002]",
        "S1 OK [READ-WRITE]",
    ] {
        assert!(text.contains(expected), "{expected} in {text}");
    }
    // EXAMINE of the same mailbox is still read-only.
    let reply = raw.cmd("E1", &format!("EXAMINE \"{ALL_MAIL}\"")).await;
    assert!(last(&reply).starts_with("E1 OK [READ-ONLY]"), "{reply:?}");
    let reply = raw.cmd("S2", "SELECT \"Nope\"").await;
    assert!(last(&reply).starts_with("S2 NO [NONEXISTENT]"), "{reply:?}");
    let records = fake.select_records();
    assert_eq!(
        records
            .iter()
            .map(|r| (r.accepted, r.is_all))
            .collect::<Vec<_>>(),
        [(true, true), (false, false)]
    );
    assert!(
        fake.commands_with_verb("SELECT")
            .iter()
            .all(|c| c.class == CommandClass::Write)
    );
    assert!(
        panics(|| fake.assert_read_only()),
        "SELECT is a write for the read-only oracle"
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn with_the_mode_off_every_write_is_refused_and_nothing_moves() {
    let fake = fake_with(40, 80, TrashMoveMode::Off).await;
    let mut raw = Raw::logged_in(&fake, ME).await;
    let reply = raw.cmd("S1", &format!("SELECT \"{ALL_MAIL}\"")).await;
    assert_eq!(last(&reply), "S1 NO [CANNOT] not implemented");
    let reply = uid_move(&mut raw, "M1", "1:5", TRASH).await;
    assert_eq!(last(&reply), "M1 NO [CANNOT] not implemented");
    assert!(fake.move_records().is_empty() && fake.select_records().is_empty());
    assert_eq!(fake.mailbox_counters(ALL_MAIL).map(|c| c.exists), Some(40));
    assert!(fake.trash_messages(ME).is_empty());
    // The capability list is Gmail's, MOVE included, whatever the mode.
    let caps = raw.cmd("C1", "CAPABILITY").await;
    assert!(caps[0].split(' ').any(|w| w == "MOVE"), "{caps:?}");
    assert!(panics(|| fake.assert_read_only()));
    fake.shutdown().await;
}

#[tokio::test]
async fn without_the_move_capability_the_list_has_no_move_and_the_command_is_bad() {
    let fake = fake_with(40, 80, TrashMoveMode::OnWithoutMove).await;
    let mut raw = selected(&fake).await;
    let caps = raw.cmd("C1", "CAPABILITY").await;
    assert!(!caps[0].split(' ').any(|w| w == "MOVE"), "{caps:?}");
    assert!(caps[0].contains("UIDPLUS"));
    let reply = uid_move(&mut raw, "M1", "1:5", TRASH).await;
    assert!(last(&reply).starts_with("M1 BAD"), "{reply:?}");
    assert_eq!(fake.mailbox_counters(ALL_MAIL).map(|c| c.exists), Some(40));
    let records = fake.move_records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].answer, MoveAnswer::Bad);
    // A client that sends it anyway is a violation.
    assert!(panics(|| fake.assert_trash_moves_only(&TrashAllowed::new(
        vec![1, 2, 3, 4, 5]
    ))));
    fake.shutdown().await;
}

#[tokio::test]
async fn a_move_takes_the_messages_to_trash_and_answers_like_rfc_6851() {
    let fake = trash_move_fake(60, 100).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let pick = vec![uids[3], uids[4], uids[10]];
    let truth: Vec<_> = pick
        .iter()
        .map(|u| fake.message(ALL_MAIL, *u).expect("exists"))
        .collect();
    let before = fake.snapshot(ME).expect("snapshot");
    let mut raw = selected(&fake).await;
    let set = canon(&pick);
    let reply = uid_move(&mut raw, "M1", &set, TRASH).await;
    // COPYUID first, then one EXPUNGE per message with shifting sequence numbers, then the tagged OK.
    assert_eq!(
        copyuid(&reply).as_deref(),
        Some(
            format!(
                "{TRASH_VALIDITY} {set} {TRASH_FIRST_UID}:{}",
                TRASH_FIRST_UID + 2
            )
            .as_str()
        )
    );
    assert_eq!(expunges(&reply), [4, 4, 9]);
    assert!(reply[0].starts_with("* OK [COPYUID"), "{reply:?}");
    assert_eq!(last(&reply), "M1 OK Success");

    // All Mail lost them, Trash holds them with their identity and flags, under new UIDs.
    assert_eq!(fake.mailbox_counters(ALL_MAIL).map(|c| c.exists), Some(57));
    let trash = fake.trash_messages(ME);
    assert_eq!(trash.len(), 3);
    for (i, (entry, truth)) in trash.iter().zip(&truth).enumerate() {
        assert_eq!(entry.uid, TRASH_FIRST_UID + u32::try_from(i).unwrap());
        assert_eq!(entry.source_uid, truth.uid);
        assert_eq!(entry.gm_msgid, truth.gm_msgid);
        assert_eq!(entry.flags, truth.flags);
    }
    let counters = fake.mailbox_counters(TRASH).expect("trash counters");
    assert_eq!(
        (counters.exists, counters.uid_next, counters.uid_validity),
        (3, TRASH_FIRST_UID + 3, TRASH_VALIDITY)
    );
    let mut trash_reader = examined_mailbox(&fake, TRASH).await;
    let (rows, tagged) = ids(
        &mut trash_reader,
        "I1",
        &format!("{TRASH_FIRST_UID}:{}", TRASH_FIRST_UID + 2),
    )
    .await;
    assert!(tagged.starts_with("I1 OK"), "{tagged}");
    assert_eq!(
        rows.iter()
            .map(|r| (r.seq, r.uid, r.msgid))
            .collect::<Vec<_>>(),
        truth
            .iter()
            .enumerate()
            .map(|(i, t)| (
                u32::try_from(i).unwrap() + 1,
                TRASH_FIRST_UID + u32::try_from(i).unwrap(),
                t.gm_msgid
            ))
            .collect::<Vec<_>>()
    );
    for (row, t) in rows.iter().zip(&truth) {
        assert_eq!(row.flags, t.flags);
    }
    // The next move continues the Trash UIDs; All Mail UIDNEXT is untouched.
    let next = vec![uids[0]];
    let reply = uid_move(&mut raw, "M2", &canon(&next), TRASH).await;
    assert_eq!(
        copyuid(&reply).as_deref(),
        Some(format!("{TRASH_VALIDITY} {} {}", uids[0], TRASH_FIRST_UID + 3).as_str())
    );
    assert_eq!(expunges(&reply), [1]);
    assert_eq!(
        fake.mailbox_counters(ALL_MAIL).map(|c| c.uid_next),
        Some(100)
    );
    let mut moved = pick.clone();
    moved.extend(next);
    fake.assert_conservation(&before, &moved);
    fake.assert_no_other_write(&before);
    fake.assert_trash_moves_only(&TrashAllowed::new(moved.clone()));
    fake.assert_no_password_login();
    assert_eq!(
        fake.move_records()
            .iter()
            .map(|r| r.moved.len())
            .collect::<Vec<_>>(),
        [3, 1]
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn uids_that_do_not_exist_are_skipped_silently() {
    let fake = trash_move_fake(30, 60).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let missing = (1..60).find(|u| !uids.contains(u)).expect("a gap");
    let mut raw = selected(&fake).await;
    let reply = uid_move(&mut raw, "M1", &canon(&[missing]), TRASH).await;
    assert_eq!(
        reply,
        ["M1 OK Success"],
        "nothing moved: no COPYUID, no EXPUNGE"
    );
    let mut both = vec![uids[1], missing];
    both.sort_unstable();
    let reply = uid_move(&mut raw, "M2", &canon(&both), TRASH).await;
    assert_eq!(expunges(&reply).len(), 1, "{reply:?}");
    let reply = uid_move(&mut raw, "M3", &canon(&[uids[1]]), TRASH).await;
    assert_eq!(reply, ["M3 OK Success"], "a replayed set moves nothing");
    assert_eq!(fake.trash_messages(ME).len(), 1);
    fake.shutdown().await;
}

#[tokio::test]
async fn refused_moves_apply_nothing_and_are_all_recorded() {
    let fake = trash_move_fake(1_000, 1_500).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let one = canon(&uids[..1]);
    // No mailbox, then an examined one (read-only).
    let mut raw = Raw::logged_in(&fake, ME).await;
    let reply = uid_move(&mut raw, "M1", &one, TRASH).await;
    assert!(last(&reply).starts_with("M1 BAD"), "{reply:?}");
    let reply = raw.cmd("E1", &format!("EXAMINE \"{ALL_MAIL}\"")).await;
    assert!(last(&reply).starts_with("E1 OK"));
    let reply = uid_move(&mut raw, "M2", &one, TRASH).await;
    assert!(last(&reply).starts_with("M2 NO [READ-ONLY]"), "{reply:?}");
    // Selected All Mail, then everything the fake must refuse.
    let mut raw = selected(&fake).await;
    let over: Vec<u32> = uids[..501].to_vec();
    let cases: Vec<(&str, String, String, &str)> = vec![
        ("M3", one.clone(), "INBOX".into(), "NO [CANNOT]"),
        ("M4", one.clone(), "[Gmail]/All Mail".into(), "NO [CANNOT]"),
        ("M5", one.clone(), "[Gmail]/Sent Mail".into(), "NO [CANNOT]"),
        ("M6", one.clone(), "Nowhere".into(), "NO [TRYCREATE]"),
        ("M7", canon(&over), TRASH.into(), "NO [CANNOT]"),
        ("M8", "1:*".into(), TRASH.into(), "NO [CANNOT]"),
        ("M9", "x".into(), TRASH.into(), "BAD"),
        ("M10", "0".into(), TRASH.into(), "BAD"),
    ];
    for (tag, set, dest, expected) in &cases {
        let reply = uid_move(&mut raw, tag, set, dest).await;
        assert!(
            last(&reply).starts_with(&format!("{tag} {expected}")),
            "{tag}: {reply:?}"
        );
    }
    let reply = raw.cmd("M11", "UID MOVE 1").await;
    assert!(last(&reply).starts_with("M11 BAD"), "{reply:?}");
    assert_eq!(
        fake.mailbox_counters(ALL_MAIL).map(|c| c.exists),
        Some(1_000)
    );
    assert!(fake.trash_messages(ME).is_empty());
    let records = fake.move_records();
    assert_eq!(
        records.len(),
        2 + cases.len() + 1,
        "every UID MOVE is recorded"
    );
    assert!(records.iter().all(|r| r.moved.is_empty()));
    assert!(!records[2].destination_is_trash && records[2].selected.is_some());
    assert_eq!(records[6].requested, 501);
    // The oracle sees every refused attempt as a violation of the rules, not of the data.
    assert!(panics(
        || fake.assert_trash_moves_only(&TrashAllowed::new(uids.clone()))
    ));
    fake.shutdown().await;
}

#[tokio::test]
async fn nothing_leaves_trash_and_a_move_out_of_it_is_refused() {
    let fake = trash_move_fake(30, 60).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let mut raw = selected(&fake).await;
    let reply = uid_move(&mut raw, "M1", &canon(&uids[..2]), TRASH).await;
    assert_eq!(expunges(&reply).len(), 2);
    let mut trash = selected_mailbox(&fake, TRASH).await;
    for dest in [ALL_MAIL, "INBOX", TRASH] {
        let reply = uid_move(
            &mut trash,
            "T1",
            &format!("{TRASH_FIRST_UID}:{}", TRASH_FIRST_UID + 1),
            dest,
        )
        .await;
        assert!(
            last(&reply).starts_with("T1 NO [CANNOT]"),
            "{dest}: {reply:?}"
        );
    }
    assert_eq!(fake.trash_messages(ME).len(), 2);
    assert_eq!(fake.mailbox_counters(ALL_MAIL).map(|c| c.exists), Some(28));
    fake.shutdown().await;
}

#[tokio::test]
async fn a_set_that_parses_is_served_and_the_record_says_it_was_not_canonical() {
    let fake = trash_move_fake(30, 60).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let mut raw = selected(&fake).await;
    let loose = format!("{},{}", uids[5], uids[4]);
    let reply = uid_move(&mut raw, "M1", &loose, TRASH).await;
    assert_eq!(expunges(&reply).len(), 2, "{reply:?}");
    let records = fake.move_records();
    assert!(records[0].set_valid && !records[0].set_canonical);
    assert_eq!(records[0].uids, [uids[4], uids[5]]);
    assert!(panics(|| fake.assert_trash_moves_only(&TrashAllowed::new(
        vec![uids[4], uids[5]]
    ))));
    fake.shutdown().await;
}

#[tokio::test]
async fn trash_has_its_own_uid_space_and_a_localized_name_works() {
    let fake = FakeGmail::start(
        FakeConfig::default()
            .locale(Locale::Fr)
            .trash_move(TrashMoveMode::On)
            .account(
                FakeAccount::with_profile(ME, Locale::Fr, Profile::Standard)
                    .with_scan_layout(MessageLayout::new(20, 40).seed(1)),
            ),
    )
    .await
    .expect("fake starts");
    let all = "[Gmail]/Tous les messages";
    let trash = "[Gmail]/Corbeille";
    let uids = fake.existing_uids(all);
    let mut raw = Raw::logged_in(&fake, ME).await;
    let reply = raw.cmd("S1", &format!("SELECT \"{all}\"")).await;
    assert!(last(&reply).starts_with("S1 OK [READ-WRITE]"), "{reply:?}");
    let reply = uid_move(&mut raw, "M1", &canon(&uids[..3]), trash).await;
    assert_eq!(expunges(&reply).len(), 3, "{reply:?}");
    assert!(
        fake.trash_messages(ME)
            .iter()
            .all(|t| t.uid >= TRASH_FIRST_UID)
    );
    let reply = raw
        .cmd(
            "T1",
            &format!("STATUS \"{trash}\" (MESSAGES UIDNEXT UIDVALIDITY)"),
        )
        .await;
    assert!(
        reply[0].contains("MESSAGES 3") && reply[0].contains("UIDNEXT 8"),
        "{reply:?}"
    );
    assert_ne!(
        fake.mailbox_counters(trash).map(|c| c.uid_validity),
        fake.mailbox_counters(all).map(|c| c.uid_validity)
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn the_modseq_moves_with_an_expunge_only_when_the_switch_is_on() {
    for bumps in [false, true] {
        let fake = FakeGmail::start(
            FakeConfig::default()
                .trash_move(TrashMoveMode::On)
                .expunge_bumps_modseq(bumps)
                .account(FakeAccount::new(ME).with_scan_layout(MessageLayout::new(30, 60).seed(2))),
        )
        .await
        .expect("fake starts");
        let uids = fake.existing_uids(ALL_MAIL);
        let before = fake
            .mailbox_counters(ALL_MAIL)
            .expect("counters")
            .highest_modseq;
        let mut raw = selected(&fake).await;
        uid_move(&mut raw, "M1", &canon(&uids[..3]), TRASH).await;
        let after = fake
            .mailbox_counters(ALL_MAIL)
            .expect("counters")
            .highest_modseq;
        if bumps {
            assert_eq!(after, before.map(|m| m + 3), "one per expunged message");
        } else {
            assert_eq!(after, before);
        }
        fake.shutdown().await;
    }
}

#[tokio::test]
async fn two_connections_moving_at_once_never_move_a_message_twice() {
    let fake = trash_move_fake(400, 800).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let before = fake.snapshot(ME).expect("snapshot");
    let mut a = selected(&fake).await;
    let mut b = selected(&fake).await;
    let overlapping = canon(&uids[..200]);
    let (ra, rb) = tokio::join!(
        uid_move(&mut a, "A1", &overlapping, TRASH),
        uid_move(&mut b, "B1", &overlapping, TRASH)
    );
    assert_eq!(
        expunges(&ra).len() + expunges(&rb).len(),
        200,
        "each message once"
    );
    assert_eq!(fake.trash_messages(ME).len(), 200);
    fake.assert_conservation(&before, &uids[..200]);
    fake.shutdown().await;
}
