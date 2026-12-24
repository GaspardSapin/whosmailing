//! `UID FETCH <set> (UID X-GM-MSGID FLAGS)` (spec 07 sections 5.1 and 12): the answer, the exact line, the log.

use whosmailing_fake_imap::{FetchKind, FetchStatus};

use crate::common::{ALL_MAIL, ME, Raw, last};
use crate::support::{
    TRASH, canon, examined_mailbox, ids, ids_command, parse_ids, trash_move_fake, uid_move,
};

#[tokio::test]
async fn the_answer_is_exact_for_the_examined_mailbox_with_modseq_after_condstore() {
    let fake = trash_move_fake(80, 140).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let want = vec![uids[2], uids[3], uids[9], 9_999];
    let mut sorted = want.clone();
    sorted.sort_unstable();
    let mut raw = examined_mailbox(&fake, ALL_MAIL).await;
    let (rows, tagged) = ids(&mut raw, "I1", &canon(&sorted)).await;
    assert_eq!(tagged, "I1 OK Success");
    assert_eq!(
        rows.iter().map(|r| r.uid).collect::<Vec<_>>(),
        [uids[2], uids[3], uids[9]]
    );
    for row in &rows {
        let truth = fake.message(ALL_MAIL, row.uid).expect("exists");
        let truth_flags: Vec<String> = truth.flags.iter().map(|f| (*f).to_owned()).collect();
        assert_eq!(row.msgid, truth.gm_msgid);
        assert_eq!(row.flags, truth_flags);
    }
    assert_eq!(rows.iter().map(|r| r.seq).collect::<Vec<_>>(), [3, 4, 10]);
    // No MODSEQ before CONDSTORE, one after.
    let raw_line = raw.cmd("I2", &ids_command(&canon(&uids[..1]))).await;
    assert!(!raw_line[0].contains("MODSEQ"), "{raw_line:?}");
    let mut raw = Raw::logged_in(&fake, ME).await;
    assert!(last(&raw.cmd("E0", "ENABLE CONDSTORE").await).starts_with("E0 OK"));
    assert!(last(&raw.cmd("E1", &format!("EXAMINE \"{ALL_MAIL}\"")).await).starts_with("E1 OK"));
    let lines = raw.cmd("I3", &ids_command(&canon(&uids[..1]))).await;
    assert!(lines[0].contains(" MODSEQ ("), "{lines:?}");
    assert!(
        parse_ids(&lines[0]).is_some(),
        "the MODSEQ is tolerated by a reader of the shape"
    );
    fake.assert_read_only();
    fake.assert_no_body_bytes();
    fake.shutdown().await;
}

#[tokio::test]
async fn the_log_records_the_ids_kind_and_the_bytes() {
    let fake = trash_move_fake(80, 140).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let mut raw = examined_mailbox(&fake, ALL_MAIL).await;
    let (rows, _) = ids(&mut raw, "I1", &canon(&uids[..10])).await;
    assert_eq!(rows.len(), 10);
    let log = fake.fetch_log();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].kind, FetchKind::Ids);
    assert!(log[0].items_exact && !log[0].sets_seen);
    assert_eq!((log[0].lo, log[0].hi), (uids[0], uids[9]));
    assert_eq!(
        (log[0].messages_sent, log[0].status),
        (10, FetchStatus::Completed)
    );
    assert!(log[0].bytes > 0);
    assert_eq!(fake.command_bytes().ids, log[0].bytes);
    assert_eq!(fake.command_bytes().headers, 0);
    fake.assert_ranges_disjoint();
    fake.shutdown().await;
}

#[tokio::test]
async fn every_other_item_list_is_refused_and_fails_the_read_only_oracle() {
    let fake = trash_move_fake(40, 80).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let one = canon(&uids[..1]);
    let wrong = [
        format!("UID FETCH {one} (UID X-GM-MSGID)"),
        format!("UID FETCH {one} (UID FLAGS X-GM-MSGID)"),
        format!("UID FETCH {one} (UID X-GM-MSGID FLAGS X-GM-LABELS)"),
        format!("UID FETCH {one} (UID X-GM-MSGID FLAGS BODY.PEEK[])"),
        format!("UID FETCH {one} (UID X-GM-MSGID FLAGS) (CHANGEDSINCE 5)"),
        format!("UID FETCH {one} (uid x-gm-msgid flags)"),
        format!("UID FETCH {one}  (UID X-GM-MSGID FLAGS)"),
        format!(
            "UID FETCH {},{} (UID X-GM-MSGID FLAGS)",
            uids[0],
            uids[0] + 1
        ),
        "UID FETCH 1:* (UID X-GM-MSGID FLAGS)".to_owned(),
        format!("UID FETCH 0{one} (UID X-GM-MSGID FLAGS)"),
    ];
    for (i, command) in wrong.iter().enumerate() {
        let fresh = trash_move_fake(40, 80).await;
        let mut raw = examined_mailbox(&fresh, ALL_MAIL).await;
        let tag = format!("W{i}");
        let reply = raw.cmd(&tag, command).await;
        assert!(
            last(&reply).starts_with(&format!("{tag} NO [CANNOT]"))
                || last(&reply).starts_with(&format!("{tag} BAD")),
            "{command}: {reply:?}"
        );
        assert!(
            crate::support::panics(|| fresh.assert_read_only()),
            "{command} must fail assert_read_only"
        );
        fresh.shutdown().await;
    }
    fake.shutdown().await;
}

#[tokio::test]
async fn a_set_over_500_uids_is_refused_and_one_of_500_is_served() {
    let fake = trash_move_fake(1_200, 2_000).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let mut raw = examined_mailbox(&fake, ALL_MAIL).await;
    let (rows, tagged) = ids(&mut raw, "I1", &canon(&uids[..500])).await;
    assert_eq!((rows.len(), tagged.as_str()), (500, "I1 OK Success"));
    let reply = raw.cmd("I2", &ids_command(&canon(&uids[..501]))).await;
    assert!(last(&reply).starts_with("I2 NO [CANNOT]"), "{reply:?}");
    fake.shutdown().await;
}

#[tokio::test]
async fn an_unexamined_connection_and_a_mailbox_without_messages_get_the_right_answers() {
    let fake = trash_move_fake(40, 80).await;
    let mut raw = Raw::logged_in(&fake, ME).await;
    let reply = raw.cmd("I1", &ids_command("1")).await;
    assert!(last(&reply).starts_with("I1 BAD"), "{reply:?}");
    let mut inbox = examined_mailbox(&fake, "INBOX").await;
    let (rows, tagged) = ids(&mut inbox, "I2", "1:3").await;
    assert!(rows.is_empty() && tagged == "I2 OK Success");
    let mut trash = examined_mailbox(&fake, TRASH).await;
    let (rows, _) = ids(&mut trash, "I3", "1:9").await;
    assert!(
        rows.is_empty(),
        "an empty Trash lists nothing, whatever its configured count"
    );
    // A move then makes Trash answer.
    let uids = fake.existing_uids(ALL_MAIL);
    let mut writer = crate::support::selected(&fake).await;
    uid_move(&mut writer, "M1", &canon(&uids[..2]), TRASH).await;
    let (rows, _) = ids(&mut trash, "I4", "1:9").await;
    assert_eq!(rows.iter().map(|r| r.uid).collect::<Vec<_>>(), [5, 6]);
    fake.shutdown().await;
}
