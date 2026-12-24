//! Conformance of the fake's `CHANGEDSINCE` fetch (spec 05 section 12): exactly the messages whose modseq is
//! above `n`, in ascending UID order with their sequence numbers, per-message modseq that advances as Gmail's
//! would, implicit CONDSTORE, every other shape refused and flagged by the oracle.

use crate::common;

use std::panic::{AssertUnwindSafe, catch_unwind};

use common::{ALL_MAIL, ME, Raw, changes, changes_line, examined, last, scan_fake, uid_fetch};
use whosmailing_fake_imap::{
    FakeGmail, FetchKind, FetchStatus, MessageLayout, MessageMix, Mutation,
};

const BASE_HIGHEST: u64 = 10_001;

fn layout() -> MessageLayout {
    MessageLayout::new(1000, 1600).seed(11).mix(MessageMix {
        hostile_percent: 0,
        ..MessageMix::default()
    })
}

fn panics(f: impl FnOnce()) -> bool {
    catch_unwind(AssertUnwindSafe(f)).is_err()
}

fn first_of(
    fake: &FakeGmail,
    pred: impl Fn(&whosmailing_fake_imap::GeneratedMessage) -> bool,
) -> u32 {
    fake.messages(ALL_MAIL)
        .into_iter()
        .find(|m| pred(m))
        .map(|m| m.uid)
        .expect("a message of that kind")
}

/// Mutates five messages and appends three: returns (read, labeled, starred, deleted, appended).
fn touch(fake: &FakeGmail) -> (u32, u32, u32, u32, Vec<u32>) {
    let uids = fake.existing_uids(ALL_MAIL);
    let read = first_of(fake, |m| m.is_unread());
    let labeled = uids[200];
    let starred = first_of(fake, |m| {
        !m.flags.contains(&"\\Flagged") && !m.is_unread() && m.uid != labeled
    });
    let deleted = uids[400];
    fake.mutate(
        ME,
        ALL_MAIL,
        &[
            Mutation::MarkSeen(read),
            Mutation::AddLabel(labeled, "Plan A".to_owned()),
            Mutation::SetFlagged(starred, true),
            Mutation::Delete(deleted),
            Mutation::Append(3),
        ],
    )
    .expect("applied");
    let appended = fake.mailbox_changes(ALL_MAIL).expect("changes").appended;
    (read, labeled, starred, deleted, appended)
}

#[tokio::test]
async fn only_the_messages_above_the_base_come_back_in_ascending_order_with_their_modseq() {
    let fake = scan_fake(layout()).await;
    let (read, labeled, starred, deleted, appended) = touch(&fake);
    let mut raw = examined(&fake, false).await;

    let (got, tagged) = changes(&mut raw, "C1", "1:2000", BASE_HIGHEST).await;
    assert_eq!(tagged, "C1 OK Success");
    let mut want: Vec<u32> = vec![read, labeled, starred];
    want.extend(&appended);
    want.sort_unstable();
    let uids: Vec<u32> = got.iter().map(|c| c.uid).collect();
    assert_eq!(uids, want, "exactly the touched and appended, ascending");
    assert!(!uids.contains(&deleted));

    let scan = fake.scan_mailbox(ALL_MAIL).expect("layout");
    for change in &got {
        let truth = fake.message(ALL_MAIL, change.uid).expect("exists");
        assert_eq!(
            change.flags,
            truth
                .flags
                .iter()
                .map(|f| (*f).to_owned())
                .collect::<Vec<_>>(),
            "uid {}",
            change.uid
        );
        assert_eq!(change.labels, truth.labels, "uid {}", change.uid);
        assert_eq!(scan.uids().seq(change.uid), Some(change.seq));
        assert!(change.modseq > BASE_HIGHEST);
    }
    // The modseq of each is the one its change got: 1 to 3 for the three flag and label changes, the
    // appended after them (the delete moves nothing).
    let by_uid = |uid: u32| got.iter().find(|c| c.uid == uid).map(|c| c.modseq);
    assert_eq!(by_uid(read), Some(BASE_HIGHEST + 1));
    assert_eq!(by_uid(labeled), Some(BASE_HIGHEST + 2));
    assert_eq!(by_uid(starred), Some(BASE_HIGHEST + 3));
    assert_eq!(by_uid(appended[0]), Some(BASE_HIGHEST + 4));
    assert_eq!(by_uid(appended[2]), Some(BASE_HIGHEST + 6));

    // A higher base drops the older changes; one past the top drops everything.
    let (newer, _) = changes(&mut raw, "C2", "1:2000", BASE_HIGHEST + 3).await;
    assert_eq!(
        newer.iter().map(|c| c.uid).collect::<Vec<_>>(),
        appended,
        "strictly above n"
    );
    let (none, tagged) = changes(&mut raw, "C3", "1:2000", BASE_HIGHEST + 6).await;
    assert!(none.is_empty());
    assert_eq!(tagged, "C3 OK Success");
    // The window bounds the UIDs.
    let (window, _) = changes(&mut raw, "C4", &format!("1:{labeled}"), BASE_HIGHEST).await;
    assert!(window.iter().all(|c| c.uid <= labeled));
    assert!(window.iter().any(|c| c.uid == labeled));
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn untouched_messages_keep_a_modseq_at_or_below_the_first_highest() {
    let fake = scan_fake(layout()).await;
    let mut raw = examined(&fake, false).await;
    let (quiet, _) = changes(&mut raw, "Q1", "1:2000", BASE_HIGHEST).await;
    assert!(
        quiet.is_empty(),
        "nothing above the highest of a fresh mailbox"
    );
    touch(&fake);
    let (still_quiet, _) = changes(&mut raw, "Q2", "1:2000", BASE_HIGHEST + 6).await;
    assert!(still_quiet.is_empty());
    // CHANGEDSINCE 1 is the whole mailbox (but the rare message whose own modseq is 1): the reset path.
    let (all, _) = changes(&mut raw, "Q3", "1:2000", 1).await;
    assert!(all.len() >= 1000 - 2, "{}", all.len());
    assert!(
        all.iter()
            .all(|c| (2..=BASE_HIGHEST + 6).contains(&c.modseq))
    );
    assert!(all.windows(2).all(|w| w[0].uid < w[1].uid));
    fake.shutdown().await;
}

#[tokio::test]
async fn the_modifier_enables_condstore_so_header_fetches_carry_the_same_modseq() {
    let fake = scan_fake(layout()).await;
    let (read, ..) = touch(&fake);
    let mut raw = examined(&fake, false).await;
    let (before, _) = uid_fetch(&mut raw, "H1", &format!("{read}:{read}")).await;
    assert_eq!(
        before[0].between(" MODSEQ (", ")"),
        None,
        "no CONDSTORE yet"
    );
    let (got, _) = changes(&mut raw, "C1", &format!("{read}:{read}"), BASE_HIGHEST).await;
    assert_eq!(got.len(), 1);
    let (after, _) = uid_fetch(&mut raw, "H2", &format!("{read}:{read}")).await;
    let modseq: u64 = after[0]
        .between(" MODSEQ (", ")")
        .expect("MODSEQ after the modifier")
        .parse()
        .expect("a number");
    assert_eq!(modseq, got[0].modseq);
    // The header fetch shows the mutation too.
    let truth = fake.message(ALL_MAIL, read).expect("exists");
    assert_eq!(after[0].header, truth.header);
    assert!(
        after[0]
            .between("FLAGS (", ")")
            .is_some_and(|f| f.contains("\\Seen"))
    );
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn the_log_records_the_kind_the_window_and_what_was_sent() {
    let fake = scan_fake(layout()).await;
    touch(&fake);
    let mut raw = examined(&fake, false).await;
    let (got, _) = changes(&mut raw, "C1", "1:700", BASE_HIGHEST).await;
    let (_, _) = uid_fetch(&mut raw, "H1", "1:700").await;
    let log = fake.fetch_log();
    assert_eq!(log.len(), 2);
    assert_eq!(
        log[0].kind,
        FetchKind::Changes {
            since: BASE_HIGHEST
        }
    );
    assert_eq!((log[0].lo, log[0].hi), (1, 700));
    assert!(log[0].items_exact && !log[0].sets_seen);
    assert_eq!(log[0].status, FetchStatus::Completed);
    assert_eq!(usize::try_from(log[0].messages_sent).unwrap(), got.len());
    assert!(log[0].bytes > 0);
    assert_eq!(log[1].kind, FetchKind::Headers);
    // A scan range and a changes window over the same UIDs are not an overlap.
    fake.assert_ranges_disjoint();
    let bytes = fake.command_bytes();
    assert_eq!(bytes.changes, log[0].bytes);
    assert_eq!(bytes.headers, log[1].bytes);
    assert_eq!(bytes.search, 0);
    // Two scan fetches of the same range still are.
    let (_, _) = uid_fetch(&mut raw, "H2", "1:700").await;
    assert!(panics(|| fake.assert_ranges_disjoint()));
    fake.shutdown().await;
}

/// Every command here is something a sync must never send.
const REFUSED: &[&str] = &[
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 0)",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 007)",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE +5)",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 9007199254740992)",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5 VANISHED)",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE)",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (VANISHED)",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5) (VANISHED)",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (changedsince 5)",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5) (CHANGEDSINCE 6)",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS)",
    "UID FETCH 1:* (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5)",
    "UID FETCH * (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5)",
    "UID FETCH 1,3:5 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5)",
    "UID FETCH 5:1 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5)",
    "UID FETCH 0:5 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5)",
    "UID FETCH 1:100001 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5)",
    "UID FETCH 1 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5)",
    "UID FETCH 01:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5)",
    "UID FETCH 1:50 (FLAGS) (CHANGEDSINCE 5)",
    "UID FETCH 1:50 (UID FLAGS) (CHANGEDSINCE 5)",
    "UID FETCH 1:50 (FLAGS UID X-GM-LABELS) (CHANGEDSINCE 5)",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS X-GM-MSGID) (CHANGEDSINCE 5)",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS BODY[]) (CHANGEDSINCE 5)",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS RFC822) (CHANGEDSINCE 5)",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS BODY[HEADER]) (CHANGEDSINCE 5)",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5 MODSEQ)",
    "uid fetch 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5)",
    "UID FETCH 1:50  (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5)",
    "UID FETCH 1:50 ( UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5)",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS)  (CHANGEDSINCE 5)",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE  5)",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5) ",
    "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) UNCHANGEDSINCE 5",
    "UID STORE 1:50 (UNCHANGEDSINCE 5) +FLAGS (\\Seen)",
];

#[tokio::test]
async fn every_other_shape_is_refused_logged_inexact_and_fails_the_oracle() {
    let fake = scan_fake(layout()).await;
    let mut raw = examined(&fake, true).await;
    // The exact line is fine, with the largest allowed values.
    let (_, tagged) = changes(&mut raw, "G0", "1:100000", (1 << 53) - 1).await;
    assert_eq!(tagged, "G0 OK Success");
    fake.assert_read_only();
    let mut missed = Vec::new();
    for (i, line) in REFUSED.iter().enumerate() {
        let tag = format!("R{i}");
        let before = fake.fetch_log().len();
        raw.send(&format!("{tag} {line}")).await;
        let reply = raw.until(&tag).await;
        let tagged = last(&reply);
        if reply.len() != 1
            || !(tagged.starts_with(&format!("{tag} NO"))
                || tagged.starts_with(&format!("{tag} BAD")))
        {
            missed.push(format!("{line:?} answered {reply:?}"));
        }
        let new_fetches = fake.fetch_log().len() - before;
        if line.starts_with("UID FETCH") || line.starts_with("uid fetch") {
            let judged = fake
                .fetch_log()
                .into_iter()
                .skip(before)
                .all(|r| !r.items_exact);
            if new_fetches != 1 || !judged {
                missed.push(format!("{line:?} was logged as exact or not logged"));
            }
        }
    }
    assert!(missed.is_empty(), "{}", missed.join("\n"));
    assert!(panics(|| fake.assert_read_only()), "the oracle flags them");
    fake.shutdown().await;
}

#[tokio::test]
async fn one_inexact_shape_is_enough_to_fail_the_oracle_after_many_exact_ones() {
    let fake = scan_fake(layout()).await;
    let mut raw = examined(&fake, false).await;
    for i in 0..20 {
        changes(&mut raw, &format!("A{i}"), "1:2000", 1 + i).await;
    }
    fake.assert_read_only();
    raw.send("B1 UID FETCH 1:5 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5 VANISHED)")
        .await;
    raw.until("B1").await;
    assert!(panics(|| fake.assert_read_only()));
    fake.shutdown().await;
}

#[tokio::test]
async fn an_unexamined_connection_is_not_served() {
    let fake = scan_fake(layout()).await;
    let mut raw = Raw::logged_in(&fake, ME).await;
    let reply = raw.cmd("U1", &changes_line("1:50", 5)).await;
    assert!(last(&reply).starts_with("U1 BAD"), "{reply:?}");
    assert!(fake.fetch_log().is_empty());
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn a_mailbox_without_messages_answers_ok_with_nothing() {
    let fake = scan_fake(layout()).await;
    let mut raw = Raw::logged_in(&fake, ME).await;
    let reply = raw.cmd("E1", "EXAMINE INBOX").await;
    assert!(last(&reply).starts_with("E1 OK [READ-ONLY]"));
    let reply = raw.cmd("C1", &changes_line("1:50", 5)).await;
    assert_eq!(reply, vec!["C1 OK Success".to_owned()]);
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn examine_and_status_report_the_overlay_counters() {
    let fake = scan_fake(layout()).await;
    touch(&fake);
    fake.mutate(ME, ALL_MAIL, &[Mutation::NewUidValidity(4242)])
        .expect("applied");
    let counters = fake.mailbox_counters(ALL_MAIL).expect("counters");
    assert_eq!(counters.exists, 1002);
    let mut raw = examined(&fake, true).await;
    let reply = raw.cmd("E2", &format!("EXAMINE \"{ALL_MAIL}\"")).await;
    assert!(
        reply.contains(&format!("* {} EXISTS", counters.exists)),
        "{reply:?}"
    );
    assert!(
        reply.iter().any(|l| l.contains("[UIDVALIDITY 4242]")),
        "{reply:?}"
    );
    assert!(
        reply
            .iter()
            .any(|l| l.contains(&format!("[UIDNEXT {}]", counters.uid_next))),
        "{reply:?}"
    );
    assert!(
        reply.iter().any(|l| l.contains(&format!(
            "[HIGHESTMODSEQ {}]",
            counters.highest_modseq.expect("a highest")
        ))),
        "{reply:?}"
    );
    let reply = raw
        .cmd(
            "S1",
            &format!("STATUS \"{ALL_MAIL}\" (MESSAGES UIDNEXT UIDVALIDITY HIGHESTMODSEQ)"),
        )
        .await;
    let status = &reply[0];
    assert!(
        status.contains("MESSAGES 1002") && status.contains("UIDVALIDITY 4242"),
        "{status}"
    );
    assert!(
        status.contains(&format!("UIDNEXT {}", counters.uid_next))
            && status.contains(&format!(
                "HIGHESTMODSEQ {}",
                counters.highest_modseq.unwrap()
            )),
        "{status}"
    );
    fake.shutdown().await;
}
