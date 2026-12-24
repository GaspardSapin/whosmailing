//! The trash move faults (spec 07 section 12): connection drops around a `UID MOVE`, refusals, partial moves,
//! throttling, slowness, a changed `UIDVALIDITY`, hostile answers and the external mutations.

use std::time::{Duration, Instant};

use whosmailing_fake_imap::{FakeGmail, Fault, FetchStatus, IdsPoison, MoveAnswer, TrashAllowed};

use crate::common::{ALL_MAIL, ME, Raw, last};
use crate::support::{
    TRASH, canon, copyuid, examined_mailbox, expunges, ids, ids_command, parse_ids, selected,
    trash_move_fake, uid_move,
};

/// Whether the connection ends (EOF or an error) within a few seconds.
async fn ends(raw: &mut Raw) -> bool {
    raw.closes_within(Duration::from_secs(5)).await
}

#[tokio::test]
async fn move_drop_before_applies_nothing_and_the_next_move_is_served() {
    let fake = trash_move_fake(60, 100).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let set = canon(&uids[..4]);
    fake.set_faults(vec![Fault::MoveDropBefore(1)]);
    let mut raw = selected(&fake).await;
    raw.send(&format!("M1 UID MOVE {set} \"{TRASH}\"")).await;
    assert!(ends(&mut raw).await, "the connection must drop");
    assert_eq!(fake.mailbox_counters(ALL_MAIL).map(|c| c.exists), Some(60));
    assert!(fake.trash_messages(ME).is_empty());
    assert_eq!(fake.move_records()[0].answer, MoveAnswer::DroppedBefore);
    // The second MOVE (a reconnect) is not the n-th.
    let mut again = selected(&fake).await;
    let reply = uid_move(&mut again, "M2", &set, TRASH).await;
    assert_eq!(expunges(&reply).len(), 4);
    fake.shutdown().await;
}

#[tokio::test]
async fn move_drop_after_applies_it_and_the_client_never_sees_the_answer() {
    let fake = trash_move_fake(60, 100).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let set = canon(&uids[..4]);
    let before = fake.snapshot(ME).expect("snapshot");
    fake.set_faults(vec![Fault::MoveDropAfter(1)]);
    let mut raw = selected(&fake).await;
    raw.send(&format!("M1 UID MOVE {set} \"{TRASH}\"")).await;
    assert!(ends(&mut raw).await);
    assert_eq!(fake.mailbox_counters(ALL_MAIL).map(|c| c.exists), Some(56));
    assert_eq!(
        fake.move_records()[0].answer,
        MoveAnswer::DroppedAfter { moved: 4 }
    );
    // The observation the engine makes: the UIDs are gone from All Mail, in Trash.
    let mut reader = examined_mailbox(&fake, ALL_MAIL).await;
    let (rows, _) = ids(&mut reader, "I1", &set).await;
    assert!(rows.is_empty());
    // Replaying the set moves nothing.
    let mut again = selected(&fake).await;
    assert_eq!(
        uid_move(&mut again, "M2", &set, TRASH).await,
        ["M2 OK Success"]
    );
    fake.assert_conservation(&before, &uids[..4]);
    fake.shutdown().await;
}

#[tokio::test]
async fn move_no_and_move_bad_refuse_every_move_and_apply_nothing() {
    let fake = trash_move_fake(60, 100).await;
    let set = canon(&fake.existing_uids(ALL_MAIL)[..3]);
    let mut raw = selected(&fake).await;
    fake.set_faults(vec![Fault::MoveNo("trycreate".into())]);
    let reply = uid_move(&mut raw, "M1", &set, TRASH).await;
    assert!(last(&reply).starts_with("M1 NO [TRYCREATE]"), "{reply:?}");
    fake.set_faults(vec![Fault::MoveNo("bad code\r\n[x]".into())]);
    let reply = uid_move(&mut raw, "M2", &set, TRASH).await;
    assert!(
        last(&reply).starts_with("M2 NO [BADCODEX]"),
        "wire-safe code: {reply:?}"
    );
    fake.set_faults(vec![Fault::MoveNo(String::new())]);
    let reply = uid_move(&mut raw, "M3", &set, TRASH).await;
    assert!(last(&reply).starts_with("M3 NO Fake"), "{reply:?}");
    fake.set_faults(vec![Fault::MoveBad]);
    let reply = uid_move(&mut raw, "M4", &set, TRASH).await;
    assert!(last(&reply).starts_with("M4 BAD"), "{reply:?}");
    assert_eq!(fake.mailbox_counters(ALL_MAIL).map(|c| c.exists), Some(60));
    assert!(fake.trash_messages(ME).is_empty());
    let answers: Vec<MoveAnswer> = fake.move_records().iter().map(|r| r.answer).collect();
    assert_eq!(
        answers,
        [
            MoveAnswer::No,
            MoveAnswer::No,
            MoveAnswer::No,
            MoveAnswer::Bad
        ]
    );
    // The session is still usable and honest once the fault is cleared.
    fake.set_faults(Vec::new());
    assert_eq!(
        expunges(&uid_move(&mut raw, "M5", &set, TRASH).await).len(),
        3
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn move_partial_moves_only_the_first_k_and_answers_ok() {
    let fake = trash_move_fake(60, 100).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let set = canon(&uids[..5]);
    fake.set_faults(vec![Fault::MovePartial(2)]);
    let mut raw = selected(&fake).await;
    let reply = uid_move(&mut raw, "M1", &set, TRASH).await;
    assert_eq!(last(&reply), "M1 OK Success");
    assert_eq!(expunges(&reply).len(), 2);
    assert_eq!(
        copyuid(&reply).map(|c| c.split(' ').nth(1).map(str::to_owned)),
        Some(Some(canon(&uids[..2])))
    );
    assert_eq!(fake.move_records()[0].moved, uids[..2]);
    assert_eq!(fake.mailbox_counters(ALL_MAIL).map(|c| c.exists), Some(58));
    // The rest is still in All Mail: the set can be replayed.
    fake.set_faults(Vec::new());
    assert_eq!(
        expunges(&uid_move(&mut raw, "M2", &set, TRASH).await).len(),
        3
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn move_throttled_refuses_the_first_n_and_keeps_the_session() {
    let fake = trash_move_fake(60, 100).await;
    let set = canon(&fake.existing_uids(ALL_MAIL)[..3]);
    fake.set_faults(vec![Fault::MoveThrottled(2)]);
    let mut raw = selected(&fake).await;
    for tag in ["M1", "M2"] {
        let reply = uid_move(&mut raw, tag, &set, TRASH).await;
        assert!(
            last(&reply).starts_with(&format!("{tag} NO [THROTTLED]")),
            "{reply:?}"
        );
    }
    assert_eq!(fake.mailbox_counters(ALL_MAIL).map(|c| c.exists), Some(60));
    let reply = uid_move(&mut raw, "M3", &set, TRASH).await;
    assert_eq!(expunges(&reply).len(), 3);
    assert_eq!(
        fake.move_records()
            .iter()
            .map(|r| r.answer)
            .collect::<Vec<_>>(),
        [
            MoveAnswer::Throttled,
            MoveAnswer::Throttled,
            MoveAnswer::Ok { moved: 3 }
        ]
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn move_slow_waits_before_answering() {
    let fake = trash_move_fake(30, 60).await;
    let set = canon(&fake.existing_uids(ALL_MAIL)[..2]);
    fake.set_faults(vec![Fault::MoveSlow(200)]);
    let mut raw = selected(&fake).await;
    let started = Instant::now();
    let reply = uid_move(&mut raw, "M1", &set, TRASH).await;
    assert!(started.elapsed() >= Duration::from_millis(200));
    assert_eq!(expunges(&reply).len(), 2);
    fake.shutdown().await;
}

#[tokio::test]
async fn select_uidvalidity_change_shows_in_select_and_later_in_examine() {
    let fake = trash_move_fake(30, 60).await;
    let mut reader = examined_mailbox(&fake, ALL_MAIL).await;
    fake.set_faults(vec![Fault::SelectUidValidityChange(4242)]);
    let raw = ms_select(&fake).await;
    assert!(raw.contains("[UIDVALIDITY 4242]"), "{raw}");
    // Once only, and for good.
    let again = ms_select(&fake).await;
    assert!(again.contains("[UIDVALIDITY 4242]"), "{again}");
    let reply = reader.cmd("E2", &format!("EXAMINE \"{ALL_MAIL}\"")).await;
    assert!(reply.join("\n").contains("[UIDVALIDITY 4242]"), "{reply:?}");
    assert_eq!(
        fake.mailbox_counters(ALL_MAIL).map(|c| c.uid_validity),
        Some(4242)
    );
    fake.shutdown().await;
}

/// The text of a fresh connection's `SELECT` of All Mail.
async fn ms_select(fake: &whosmailing_fake_imap::FakeGmail) -> String {
    let mut raw = Raw::logged_in(fake, ME).await;
    raw.cmd("S1", &format!("SELECT \"{ALL_MAIL}\""))
        .await
        .join("\n")
}

#[tokio::test]
async fn hostile_move_answers_extra_expunge_bad_copyuid_and_a_huge_response() {
    let fake = trash_move_fake(60, 100).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let mut raw = selected(&fake).await;
    fake.set_faults(vec![Fault::MoveExtraExpunge]);
    let reply = uid_move(&mut raw, "M1", &canon(&uids[..2]), TRASH).await;
    assert_eq!(
        expunges(&reply).len(),
        3,
        "two moved and one extra: {reply:?}"
    );
    assert_eq!(
        fake.trash_messages(ME).len(),
        2,
        "the extra line removes nothing"
    );

    fake.set_faults(vec![Fault::MoveBadCopyUid]);
    let reply = uid_move(&mut raw, "M2", &canon(&uids[2..4]), TRASH).await;
    assert!(
        reply[0].contains("[COPYUID 0 4294967295,1:00 99999999999999999999]"),
        "{reply:?}"
    );
    assert_eq!(expunges(&reply).len(), 2);

    fake.set_faults(vec![Fault::MoveHugeResponse]);
    let reply = uid_move(&mut raw, "M3", &canon(&uids[4..6]), TRASH).await;
    let bytes: usize = reply.iter().map(|l| l.len() + 2).sum();
    assert!(bytes > 300 * 1024, "{bytes}");
    assert!(
        reply.iter().all(|l| l.len() <= 1024),
        "no line over the line cap"
    );
    assert_eq!(expunges(&reply).len(), 2);
    assert_eq!(fake.trash_messages(ME).len(), 6);
    fake.shutdown().await;
}

#[tokio::test]
async fn every_ids_poison_breaks_the_answer_the_way_it_says() {
    for poison in [
        IdsPoison::WrongMsgId,
        IdsPoison::HugeMsgId,
        IdsPoison::NoMsgId,
        IdsPoison::NoFlags,
        IdsPoison::RepeatedItem,
        IdsPoison::DuplicateUid,
        IdsPoison::OutOfRangeUid,
        IdsPoison::ManyFlags,
        IdsPoison::LongFlag,
        IdsPoison::ExtraItems,
        IdsPoison::Unsolicited,
        IdsPoison::Garbage,
    ] {
        let fake = trash_move_fake(30, 60).await;
        let uids = fake.existing_uids(ALL_MAIL);
        let truth = fake.message(ALL_MAIL, uids[1]).expect("exists");
        let mut raw = examined_mailbox(&fake, ALL_MAIL).await;
        fake.set_faults(vec![Fault::IdsPoison(poison)]);
        let lines = raw.cmd("I1", &ids_command(&canon(&uids[1..2]))).await;
        let text = lines.join("\n");
        assert_eq!(last(&lines), "I1 OK Success", "{poison:?}: {lines:?}");
        let id = truth.gm_msgid.to_string();
        let ok = match poison {
            IdsPoison::WrongMsgId => {
                !text.contains(&format!("X-GM-MSGID {id} ")) && text.contains("X-GM-MSGID ")
            }
            IdsPoison::HugeMsgId => text.contains("X-GM-MSGID 184467440737095516150"),
            IdsPoison::NoMsgId => !text.contains("X-GM-MSGID"),
            IdsPoison::NoFlags => !text.contains("FLAGS"),
            IdsPoison::RepeatedItem => text.matches("X-GM-MSGID").count() == 2,
            IdsPoison::DuplicateUid => lines.len() == 3 && lines[0] == lines[1],
            IdsPoison::OutOfRangeUid => {
                lines.len() == 3 && parse_ids(&lines[0]).is_some_and(|r| r.uid > uids[1])
            }
            IdsPoison::ManyFlags => text.matches("$f").count() == 33,
            IdsPoison::LongFlag => text.contains(&"a".repeat(64)),
            IdsPoison::ExtraItems => text.matches("X-FAKE-").count() == 9,
            IdsPoison::Unsolicited => lines.len() == 3 && !lines[1].contains("X-GM-MSGID"),
            IdsPoison::Garbage => text.contains("((((\u{1}"),
            _ => false,
        };
        assert!(ok, "{poison:?}: {lines:?}");
        fake.shutdown().await;
    }
}

#[tokio::test]
async fn the_step_four_faults_act_on_the_ids_fetch_too() {
    let fake = trash_move_fake(60, 100).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let set = canon(&uids[..10]);
    let mut raw = examined_mailbox(&fake, ALL_MAIL).await;
    fake.set_faults(vec![Fault::Throttled {
        after_fetches: 0,
        count: 1,
    }]);
    let reply = raw.cmd("I1", &ids_command(&set)).await;
    assert!(last(&reply).contains("[THROTTLED]"), "{reply:?}");
    let (rows, _) = ids(&mut raw, "I2", &set).await;
    assert_eq!(rows.len(), 10, "served again after the window");
    fake.set_faults(vec![Fault::DropMidFetch {
        after_messages: 3,
        times: 1,
    }]);
    raw.send(&format!("I3 {}", ids_command(&set))).await;
    let mut got = 0;
    while let Some(line) = raw.try_line(Duration::from_secs(2)).await {
        got += usize::from(line.ends_with(')') && parse_ids(&line).is_some());
    }
    assert_eq!(got, 3, "three whole responses, then the cut");
    let statuses: Vec<FetchStatus> = fake.fetch_log().iter().map(|f| f.status).collect();
    assert_eq!(
        statuses,
        [
            FetchStatus::Throttled,
            FetchStatus::Completed,
            FetchStatus::Interrupted
        ]
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn external_delete_and_star_fire_once_before_the_first_ids_answer() {
    let fake = trash_move_fake(60, 100).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let (gone, starred) = (uids[1], uids[2]);
    let before = fake.snapshot(ME).expect("snapshot");
    fake.set_faults(vec![
        Fault::ExternalDelete(gone),
        Fault::ExternalStar(starred),
    ]);
    let mut raw = examined_mailbox(&fake, ALL_MAIL).await;
    let set = canon(&uids[..4]);
    let (rows, _) = ids(&mut raw, "I1", &set).await;
    let found: Vec<u32> = rows.iter().map(|r| r.uid).collect();
    assert_eq!(
        found,
        [uids[0], uids[2], uids[3]],
        "the deleted UID is gone from the first answer"
    );
    assert!(
        rows[1].flags.iter().any(|f| f == "\\Flagged"),
        "{:?}",
        rows[1]
    );
    // Once only.
    let (rows, _) = ids(&mut raw, "I2", &set).await;
    assert_eq!(rows.len(), 3);
    fake.assert_conservation_allowing(&before, &[], &[gone]);
    fake.assert_no_other_write_allowing(&before, &[starred]);
    // An unknown UID does nothing and the other mutation still applies.
    fake.set_faults(vec![
        Fault::ExternalDelete(999_999),
        Fault::ExternalStar(uids[3]),
    ]);
    let (rows, _) = ids(&mut raw, "I3", &set).await;
    assert!(rows[2].flags.iter().any(|f| f == "\\Flagged"));
    let allowed = TrashAllowed::new(Vec::new());
    fake.assert_trash_moves_only(&allowed);
    fake.shutdown().await;
}

/// The first UIDs of All Mail that are neither starred nor drafts, so a mutation is a real change.
fn plain_uids(fake: &FakeGmail, count: usize) -> Vec<u32> {
    let plain: Vec<u32> = fake
        .existing_uids(ALL_MAIL)
        .into_iter()
        .filter(|uid| {
            fake.message(ALL_MAIL, *uid)
                .is_some_and(|m| !m.flags.contains(&"\\Flagged") && !m.flags.contains(&"\\Draft"))
        })
        .take(count)
        .collect();
    assert_eq!(
        plain.len(),
        count,
        "the generated mailbox has plain messages"
    );
    plain
}

#[tokio::test]
async fn external_draft_makes_the_flags_carry_draft_once_before_the_first_answer() {
    let fake = trash_move_fake(60, 100).await;
    let uids = plain_uids(&fake, 3);
    let before = fake.snapshot(ME).expect("snapshot");
    fake.set_faults(vec![Fault::ExternalDraft(uids[1])]);
    let mut raw = examined_mailbox(&fake, ALL_MAIL).await;
    let set = canon(&uids);
    let (rows, _) = ids(&mut raw, "I1", &set).await;
    let has_draft = |row: &crate::support::IdRow| row.flags.iter().any(|f| f == "\\Draft");
    assert_eq!(
        rows.iter().map(has_draft).collect::<Vec<_>>(),
        [false, true, false]
    );
    // The message itself, the label and the second answer agree.
    let truth = fake.message(ALL_MAIL, uids[1]).expect("exists");
    assert!(truth.flags.contains(&"\\Draft"), "{:?}", truth.flags);
    assert!(
        truth.labels.iter().any(|l| l == "\\Draft"),
        "{:?}",
        truth.labels
    );
    let (rows, _) = ids(&mut raw, "I2", &set).await;
    assert_eq!(
        rows.iter().map(has_draft).collect::<Vec<_>>(),
        [false, true, false]
    );
    // A draft is a flag change, not a deletion.
    fake.assert_conservation(&before, &[]);
    fake.assert_no_other_write_allowing(&before, &[uids[1]]);
    // An unknown UID does nothing.
    fake.set_faults(vec![Fault::ExternalDraft(999_999)]);
    let (rows, _) = ids(&mut raw, "I3", &set).await;
    assert_eq!(rows.len(), 3);
    fake.shutdown().await;
}

#[tokio::test]
async fn a_draft_keeps_its_flag_in_trash() {
    let fake = trash_move_fake(60, 100).await;
    let uid = plain_uids(&fake, 1)[0];
    fake.set_faults(vec![Fault::ExternalDraft(uid)]);
    let mut reader = examined_mailbox(&fake, ALL_MAIL).await;
    ids(&mut reader, "I1", &canon(&[uid])).await;
    let mut raw = selected(&fake).await;
    uid_move(&mut raw, "M1", &canon(&[uid]), TRASH).await;
    let trashed = fake.trash_messages(ME);
    assert_eq!(trashed.len(), 1);
    assert!(
        trashed[0].flags.iter().any(|f| f == "\\Draft"),
        "{:?}",
        trashed[0].flags
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn external_star_after_verify_is_invisible_to_the_first_answer_and_seen_by_the_second() {
    let fake = trash_move_fake(60, 100).await;
    let uids = plain_uids(&fake, 3);
    let (target, other) = (uids[1], uids[2]);
    fake.set_faults(vec![Fault::ExternalStarAfterVerify(target)]);
    let mut raw = examined_mailbox(&fake, ALL_MAIL).await;
    let starred = |rows: &[crate::support::IdRow], uid: u32| {
        rows.iter()
            .find(|r| r.uid == uid)
            .is_some_and(|r| r.flags.iter().any(|f| f == "\\Flagged"))
    };
    // An answer that does not list the UID does not fire it.
    let (rows, _) = ids(&mut raw, "I0", &canon(&[uids[0], other])).await;
    assert!(!starred(&rows, other));
    assert!(
        !fake
            .message(ALL_MAIL, target)
            .expect("exists")
            .flags
            .contains(&"\\Flagged")
    );
    // The first answer that lists it still shows it unstarred ...
    let set = canon(&uids);
    let (rows, _) = ids(&mut raw, "I1", &set).await;
    assert!(!starred(&rows, target), "{rows:?}");
    // ... and the message is starred right after it: this session sees it only once it is told (a plain fetch does
    // not refresh its view, a `NOOP` does), and it stays one shot.
    raw.cmd("N1", "NOOP").await;
    let (rows, _) = ids(&mut raw, "I2", &set).await;
    assert!(starred(&rows, target), "{rows:?}");
    assert!(!starred(&rows, other));
    let message = fake.message(ALL_MAIL, target).expect("exists");
    assert!(message.labels.iter().any(|l| l == "\\Starred"));
    fake.shutdown().await;
}

#[tokio::test]
async fn external_star_after_verify_waits_for_a_complete_answer() {
    let fake = trash_move_fake(60, 100).await;
    let uids = plain_uids(&fake, 2);
    fake.set_faults(vec![
        Fault::ExternalStarAfterVerify(uids[0]),
        Fault::DropMidFetch {
            after_messages: 0,
            times: 1,
        },
    ]);
    let mut raw = examined_mailbox(&fake, ALL_MAIL).await;
    raw.send(&format!("I1 {}", ids_command(&canon(&uids))))
        .await;
    assert!(ends(&mut raw).await, "the first answer is cut");
    assert!(
        !fake
            .message(ALL_MAIL, uids[0])
            .expect("exists")
            .flags
            .contains(&"\\Flagged"),
        "a cut answer is not a verification"
    );
    let mut again = examined_mailbox(&fake, ALL_MAIL).await;
    let (rows, _) = ids(&mut again, "I2", &canon(&uids)).await;
    assert!(!rows[0].flags.iter().any(|f| f == "\\Flagged"));
    assert!(
        fake.message(ALL_MAIL, uids[0])
            .expect("exists")
            .flags
            .contains(&"\\Flagged")
    );
    fake.shutdown().await;
}
