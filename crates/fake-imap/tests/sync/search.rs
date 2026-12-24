//! Conformance of the fake's `UID SEARCH UID lo:hi` (spec 05 section 12): one ascending `* SEARCH` line of the
//! UIDs that exist, deletions and appends visible at once, every other criterion refused and flagged by the
//! oracle.

use crate::common;

use std::panic::{AssertUnwindSafe, catch_unwind};

use common::{ALL_MAIL, ME, Raw, examined, last, scan_fake, search_numbers, uid_search};
use whosmailing_fake_imap::{FetchStatus, MessageLayout, Mutation};

fn layout() -> MessageLayout {
    MessageLayout::new(1000, 1600).seed(11)
}

fn panics(f: impl FnOnce()) -> bool {
    catch_unwind(AssertUnwindSafe(f)).is_err()
}

#[tokio::test]
async fn the_answer_is_one_ascending_line_of_the_uids_that_exist() {
    let fake = scan_fake(layout()).await;
    let all = fake.existing_uids(ALL_MAIL);
    let mut raw = examined(&fake, false).await;
    let lines = uid_search(&mut raw, "S1", 1, 1599).await;
    assert_eq!(
        lines.len(),
        2,
        "one SEARCH line and the tagged line: {lines:?}"
    );
    assert!(lines[0].starts_with("* SEARCH "));
    assert_eq!(lines[1], "S1 OK Success");
    assert_eq!(search_numbers(&lines), all);
    // A window of the mailbox, and one inside a gap.
    let (lo, hi) = (all[100], all[199]);
    let lines = uid_search(&mut raw, "S2", lo, hi).await;
    assert_eq!(search_numbers(&lines), all[100..200].to_vec());
    let gap = all
        .windows(2)
        .find(|w| w[1] - w[0] > 2)
        .expect("a gap of two UIDs or more");
    let lines = uid_search(&mut raw, "S3", gap[0] + 1, gap[1] - 1).await;
    assert_eq!(
        lines,
        vec!["* SEARCH".to_owned(), "S3 OK Success".to_owned()]
    );
    let lines = uid_search(&mut raw, "S4", 5000, 6000).await;
    assert_eq!(lines[0], "* SEARCH");
    // Single UID, both ends equal.
    let lines = uid_search(&mut raw, "S5", all[7], all[7]).await;
    assert_eq!(search_numbers(&lines), vec![all[7]]);
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn deleted_and_appended_messages_show_at_once() {
    let fake = scan_fake(layout()).await;
    let all = fake.existing_uids(ALL_MAIL);
    let victim = all[50];
    fake.mutate(
        ME,
        ALL_MAIL,
        &[Mutation::Delete(victim), Mutation::Append(5)],
    )
    .expect("applied");
    let appended = fake.mailbox_changes(ALL_MAIL).expect("changes").appended;
    let mut raw = examined(&fake, false).await;
    let lines = uid_search(&mut raw, "S1", 1, 2000).await;
    let got = search_numbers(&lines);
    assert!(!got.contains(&victim));
    assert!(appended.iter().all(|u| got.contains(u)));
    assert_eq!(got, fake.existing_uids(ALL_MAIL));
    assert_eq!(got.len(), 1004);
    fake.shutdown().await;
}

#[tokio::test]
async fn the_widest_window_fits_a_line_under_the_client_cap() {
    let fake = scan_fake(MessageLayout::new(25_000, 25_001).seed(3)).await;
    let mut raw = examined(&fake, false).await;
    let lines = uid_search(&mut raw, "W1", 1, 20_000).await;
    assert_eq!(search_numbers(&lines).len(), 20_000);
    let line = lines[0].len() + 2;
    assert!(line <= 20_000 * 6 + 10, "{line} bytes");
    assert!(line < 256 * 1024, "under the client's line cap");
    // One more UID is refused.
    raw.send("W2 UID SEARCH UID 1:20001").await;
    let reply = raw.until("W2").await;
    assert!(last(&reply).starts_with("W2 NO [CANNOT]"), "{reply:?}");
    let log = fake.search_log();
    assert_eq!(log.len(), 2);
    assert!(
        log[0].criteria_exact
            && log[0].uids_sent == 20_000
            && log[0].status == FetchStatus::Completed
    );
    assert!(!log[1].criteria_exact && log[1].status == FetchStatus::Refused);
    assert!(panics(|| fake.assert_read_only()));
    fake.shutdown().await;
}

#[tokio::test]
async fn the_log_records_window_count_and_bytes() {
    let fake = scan_fake(layout()).await;
    let all = fake.existing_uids(ALL_MAIL);
    let mut raw = examined(&fake, false).await;
    let lines = uid_search(&mut raw, "S1", all[0], all[99]).await;
    let sent: usize = lines.iter().map(|l| l.len() + 2).sum();
    let log = fake.search_log();
    assert_eq!(log.len(), 1);
    let record = &log[0];
    assert_eq!((record.lo, record.hi), (all[0], all[99]));
    assert_eq!(record.uids_sent, 100);
    assert_eq!(usize::try_from(record.bytes).unwrap(), sent);
    assert_eq!(record.tag, "S1");
    assert!(record.criteria_exact);
    assert_eq!(fake.command_bytes().search, record.bytes);
    fake.shutdown().await;
}

/// Everything a sync must never send as a search.
const REFUSED: &[&str] = &[
    "UID SEARCH ALL",
    "UID SEARCH UID 1:5 NOT SEEN",
    "UID SEARCH NOT SEEN",
    "UID SEARCH SEEN",
    "UID SEARCH UNSEEN",
    "UID SEARCH RETURN (ALL) UID 1:5",
    "UID SEARCH RETURN (COUNT) ALL",
    "UID SEARCH CHARSET UTF-8 UID 1:5",
    "UID SEARCH MODSEQ 5",
    "UID SEARCH X-GM-RAW \"has:attachment\"",
    "UID SEARCH UID 5:1",
    "UID SEARCH UID 0:5",
    "UID SEARCH UID 1:20001",
    "UID SEARCH UID 1:*",
    "UID SEARCH UID *",
    "UID SEARCH UID 5",
    "UID SEARCH UID 1,3:5",
    "UID SEARCH UID 01:5",
    "UID SEARCH UID 1:5 ",
    "UID SEARCH  UID 1:5",
    "UID SEARCH UID  1:5",
    "uid search uid 1:5",
    "UID SEARCH uid 1:5",
    "UID SEARCH 1:5",
    "SEARCH UID 1:5",
    "SEARCH ALL",
    "UID SEARCH UID 1:5 UID 6:9",
    "UID SEARCH",
    "UID SEARCH OR UID 1:5 UID 7:9",
];

#[tokio::test]
async fn every_other_search_is_refused_logged_inexact_and_fails_the_oracle() {
    let fake = scan_fake(layout()).await;
    let mut raw = examined(&fake, true).await;
    uid_search(&mut raw, "G0", 1, 100).await;
    fake.assert_read_only();
    let mut missed = Vec::new();
    for (i, line) in REFUSED.iter().enumerate() {
        let tag = format!("R{i}");
        let before = fake.search_log().len();
        raw.send(&format!("{tag} {line}")).await;
        let reply = raw.until(&tag).await;
        if reply.len() != 1
            || !(last(&reply).starts_with(&format!("{tag} NO"))
                || last(&reply).starts_with(&format!("{tag} BAD")))
        {
            missed.push(format!("{line:?} answered {reply:?}"));
        }
        let new: Vec<_> = fake.search_log().into_iter().skip(before).collect();
        // "UID SEARCH" alone is not a command that parses with arguments: BAD, possibly not logged as a search.
        if *line != "UID SEARCH" && (new.len() != 1 || new[0].criteria_exact) {
            missed.push(format!(
                "{line:?} was logged as exact or not logged: {new:?}"
            ));
        }
    }
    assert!(missed.is_empty(), "{}", missed.join("\n"));
    assert!(panics(|| fake.assert_read_only()), "the oracle flags them");
    fake.shutdown().await;
}

#[tokio::test]
async fn one_bad_search_among_many_exact_ones_fails_the_oracle() {
    let fake = scan_fake(layout()).await;
    let mut raw = examined(&fake, false).await;
    for i in 0..30u32 {
        uid_search(&mut raw, &format!("A{i}"), 1 + i, 100 + i).await;
    }
    fake.assert_read_only();
    raw.send("B1 UID SEARCH ALL").await;
    raw.until("B1").await;
    assert!(panics(|| fake.assert_read_only()));
    fake.shutdown().await;
}

#[tokio::test]
async fn a_search_before_examine_is_a_bad_command_and_not_judged() {
    let fake = scan_fake(layout()).await;
    let mut raw = Raw::logged_in(&fake, ME).await;
    let reply = raw.cmd("U1", "UID SEARCH UID 1:50").await;
    assert!(last(&reply).starts_with("U1 BAD"), "{reply:?}");
    let reply = raw.cmd("U2", "UID SEARCH ALL").await;
    assert!(last(&reply).starts_with("U2 BAD"), "{reply:?}");
    assert!(fake.search_log().is_empty());
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn a_mailbox_without_messages_answers_an_empty_search() {
    let fake = scan_fake(layout()).await;
    let mut raw = Raw::logged_in(&fake, ME).await;
    raw.cmd("E1", "EXAMINE INBOX").await;
    let lines = uid_search(&mut raw, "S1", 1, 100).await;
    assert_eq!(
        lines,
        vec!["* SEARCH".to_owned(), "S1 OK Success".to_owned()]
    );
    fake.assert_read_only();
    fake.shutdown().await;
}
