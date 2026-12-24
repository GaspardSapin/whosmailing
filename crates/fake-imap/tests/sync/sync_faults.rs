//! The faults of the sync (spec 05 section 12): `NoCondstore`, `PoisonSearch`, `PoisonChanges`,
//! `UnsolicitedUpdates`, and the older faults now reaching the two new commands (`Throttled`, `DropMidFetch`,
//! the response shapes). Each does what its documentation says and clearing the faults restores the answers.

use crate::common;

use common::{
    ALL_MAIL, ME, Raw, changes, changes_line, examined, last, parse_change, scan_fake,
    search_numbers, uid_fetch, uid_search,
};
use whosmailing_fake_imap::{
    ChangesPoison, FakeGmail, Fault, FetchStatus, MessageLayout, MessageMix, Mutation, SearchPoison,
};

/// `10 * 400 + 1`: the `HIGHESTMODSEQ` of the 400 message layout.
const BASE_HIGHEST: u64 = 4_001;

fn layout() -> MessageLayout {
    MessageLayout::new(400, 600).seed(9).mix(MessageMix {
        hostile_percent: 0,
        ..MessageMix::default()
    })
}

/// Marks the first `n` unread messages of the mailbox as read: `n` changes above `BASE_HIGHEST`.
fn touch(fake: &FakeGmail, n: usize) -> Vec<u32> {
    let uids: Vec<u32> = fake
        .messages(ALL_MAIL)
        .into_iter()
        .filter(|m| m.is_unread())
        .map(|m| m.uid)
        .take(n)
        .collect();
    assert_eq!(uids.len(), n, "the layout has enough unread messages");
    let ops: Vec<Mutation> = uids.iter().map(|u| Mutation::MarkSeen(*u)).collect();
    fake.mutate(ME, ALL_MAIL, &ops).expect("applied");
    uids
}

/// Everything the server sends until it closes the connection (or `STEP` passes without a byte).
async fn until_closed(raw: &mut Raw) -> Vec<u8> {
    let mut all = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = raw.read_some(&mut buf).await;
        if n == 0 {
            return all;
        }
        all.extend_from_slice(&buf[..n]);
    }
}

fn window(fake: &FakeGmail, n: usize) -> (Vec<u32>, u32, u32) {
    let uids: Vec<u32> = fake.existing_uids(ALL_MAIL).into_iter().take(n).collect();
    let (lo, hi) = (uids[0], uids[n - 1]);
    (uids, lo, hi)
}

// ---- NoCondstore ------------------------------------------------------------------------------------------

#[tokio::test]
async fn no_condstore_hides_the_capability_the_highest_modseq_and_every_modseq() {
    let fake = scan_fake(layout()).await;
    touch(&fake, 2);
    fake.set_faults(vec![Fault::NoCondstore]);
    let (mut raw, _) = Raw::connect(&fake).await;
    let reply = raw.cmd("A1", "CAPABILITY").await;
    assert!(reply[0].starts_with("* CAPABILITY IMAP4rev1") && !reply[0].contains("CONDSTORE"));
    assert!(
        reply[0].contains("ESEARCH") && reply[0].contains("AUTH=XOAUTH2"),
        "{reply:?}"
    );
    let token = fake.issue_access_token(ME);
    let reply = raw
        .cmd(
            "A2",
            &format!("AUTHENTICATE XOAUTH2 {}", common::xoauth2(ME, &token)),
        )
        .await;
    assert!(last(&reply).starts_with("A2 OK [CAPABILITY "));
    assert!(!last(&reply).contains("CONDSTORE"), "{reply:?}");
    let reply = raw.cmd("A3", "ENABLE CONDSTORE").await;
    assert_eq!(
        reply,
        vec!["A3 OK Success".to_owned()],
        "nothing was enabled"
    );
    let reply = raw
        .cmd("A4", &format!("EXAMINE \"{ALL_MAIL}\" (CONDSTORE)"))
        .await;
    assert!(last(&reply).starts_with("A4 OK [READ-ONLY]"));
    assert!(reply.iter().any(|l| l.contains("[NOMODSEQ]")), "{reply:?}");
    assert!(
        !reply.iter().any(|l| l.contains("HIGHESTMODSEQ")),
        "{reply:?}"
    );
    let reply = raw
        .cmd(
            "A5",
            &format!("STATUS \"{ALL_MAIL}\" (MESSAGES HIGHESTMODSEQ UIDNEXT)"),
        )
        .await;
    assert!(
        !reply[0].contains("HIGHESTMODSEQ") && reply[0].contains("UIDNEXT"),
        "{reply:?}"
    );
    // No MODSEQ in a header fetch, and the modifier is an unknown one.
    let (fetched, _) = uid_fetch(&mut raw, "A6", "1:60").await;
    assert!(!fetched.is_empty() && fetched.iter().all(|f| !f.head.contains("MODSEQ")));
    let reply = raw.cmd("A7", &changes_line("1:100", BASE_HIGHEST)).await;
    assert_eq!(reply, vec!["A7 BAD Unknown FETCH modifier".to_owned()]);
    let log = fake.fetch_log();
    assert_eq!(log.last().map(|r| r.status), Some(FetchStatus::Refused));
    assert!(
        log.last().is_some_and(|r| r.items_exact),
        "the client's line was exact"
    );
    fake.assert_read_only();

    // Clearing the fault gives CONDSTORE back.
    fake.set_faults(Vec::new());
    let mut raw = examined(&fake, true).await;
    let (got, _) = changes(&mut raw, "B1", "1:600", BASE_HIGHEST).await;
    assert_eq!(got.len(), 2);
    fake.shutdown().await;
}

// ---- PoisonSearch -----------------------------------------------------------------------------------------

#[tokio::test]
async fn each_search_poison_breaks_the_answer_as_documented() {
    let fake = scan_fake(layout()).await;
    let (uids, lo, hi) = window(&fake, 6);
    let mut raw = examined(&fake, false).await;
    let cases: [(SearchPoison, Vec<u32>); 5] = [
        (SearchPoison::Empty, vec![]),
        (SearchPoison::Truncated, uids[..3].to_vec()),
        (SearchPoison::Unsorted, uids.iter().rev().copied().collect()),
        (
            SearchPoison::Duplicate,
            vec![
                uids[0], uids[1], uids[1], uids[2], uids[3], uids[4], uids[5],
            ],
        ),
        (SearchPoison::OutOfRange, {
            let mut v = uids.clone();
            v.push(hi + 1);
            v
        }),
    ];
    for (poison, want) in cases {
        fake.set_faults(vec![Fault::PoisonSearch(poison)]);
        let lines = uid_search(&mut raw, "P1", lo, hi).await;
        assert_eq!(lines.len(), 2, "{poison:?}: {lines:?}");
        assert_eq!(search_numbers(&lines), want, "{poison:?}");
        assert_eq!(lines[1], "P1 OK Success");
    }
    fake.set_faults(vec![Fault::PoisonSearch(SearchPoison::Garbage)]);
    let lines = uid_search(&mut raw, "P2", lo, hi).await;
    assert!(lines[0].ends_with(" x9"), "{lines:?}");
    assert!(lines[0].starts_with("* SEARCH "));
    fake.set_faults(vec![Fault::PoisonSearch(SearchPoison::TooMany)]);
    let lines = uid_search(&mut raw, "P3", lo, hi).await;
    assert_eq!(
        lines.iter().filter(|l| l.starts_with("* SEARCH")).count(),
        5,
        "{lines:?}"
    );
    assert_eq!(search_numbers(&lines), uids);
    fake.set_faults(vec![Fault::PoisonSearch(SearchPoison::SplitLine)]);
    let lines = uid_search(&mut raw, "P4", lo, hi).await;
    assert_eq!(
        search_numbers(&lines),
        uids,
        "correct, only written byte by byte"
    );
    assert_eq!(lines.len(), 2);
    // The log still sees the honest number of UIDs sent.
    assert!(
        fake.search_log()
            .iter()
            .all(|r| r.uids_sent == 6 && r.criteria_exact)
    );
    fake.set_faults(Vec::new());
    let lines = uid_search(&mut raw, "P5", lo, hi).await;
    assert_eq!(search_numbers(&lines), uids);
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn a_poisoned_search_on_an_empty_window_still_breaks_what_it_can() {
    let fake = scan_fake(layout()).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let gap = uids.windows(2).find(|w| w[1] - w[0] > 2).expect("a gap");
    let (lo, hi) = (gap[0] + 1, gap[1] - 1);
    let mut raw = examined(&fake, false).await;
    fake.set_faults(vec![Fault::PoisonSearch(SearchPoison::OutOfRange)]);
    let lines = uid_search(&mut raw, "E1", lo, hi).await;
    assert_eq!(search_numbers(&lines), vec![hi + 1]);
    fake.set_faults(vec![Fault::PoisonSearch(SearchPoison::TooMany)]);
    let lines = uid_search(&mut raw, "E2", lo, hi).await;
    assert_eq!(lines.iter().filter(|l| l.as_str() == "* SEARCH").count(), 5);
    fake.shutdown().await;
}

// ---- PoisonChanges ----------------------------------------------------------------------------------------

#[tokio::test]
async fn each_changes_poison_breaks_the_answer_as_documented() {
    let fake = scan_fake(layout()).await;
    let touched = touch(&fake, 3);
    let mut raw = examined(&fake, false).await;
    let honest = raw.cmd("H0", &changes_line("1:600", BASE_HIGHEST)).await;
    assert_eq!(honest.len(), 4);
    let honest = &honest[..3];

    fake.set_faults(vec![Fault::PoisonChanges(ChangesPoison::Garbage)]);
    let lines = raw.cmd("H1", &changes_line("1:600", BASE_HIGHEST)).await;
    assert!(lines[0].starts_with("* 1 FETCH (UID (((("), "{lines:?}");
    assert_eq!(&lines[1..4], honest, "then the honest answer");

    fake.set_faults(vec![Fault::PoisonChanges(ChangesPoison::OutOfRange)]);
    let lines = raw.cmd("H2", &changes_line("1:600", BASE_HIGHEST)).await;
    let stray = parse_change(&lines[0]).expect("a change line");
    assert_eq!(stray.uid, 601, "one above the window");
    assert_eq!(&lines[1..4], honest);

    fake.set_faults(vec![Fault::PoisonChanges(ChangesPoison::NoUid)]);
    let lines = raw.cmd("H3", &changes_line("1:600", BASE_HIGHEST)).await;
    assert!(
        lines[0].contains("FETCH (FLAGS") && !lines[0].contains("(UID "),
        "{lines:?}"
    );
    assert_eq!(&lines[1..4], honest);

    fake.set_faults(vec![Fault::PoisonChanges(ChangesPoison::HugeModseq)]);
    let lines = raw.cmd("H4", &changes_line("1:600", BASE_HIGHEST)).await;
    assert!(
        lines[0].ends_with("MODSEQ (9007199254740992))"),
        "{lines:?}"
    );
    assert_eq!(&lines[1..3], &honest[1..], "only the first response");

    fake.set_faults(vec![Fault::PoisonChanges(ChangesPoison::Repeat)]);
    let lines = raw.cmd("H5", &changes_line("1:600", BASE_HIGHEST)).await;
    assert_eq!(lines.len(), 7);
    let uids: Vec<u32> = lines[..6]
        .iter()
        .map(|l| parse_change(l).expect("a change").uid)
        .collect();
    assert_eq!(
        uids,
        vec![
            touched[0], touched[0], touched[1], touched[1], touched[2], touched[2]
        ]
    );
    fake.set_faults(Vec::new());
    assert_eq!(
        raw.cmd("H6", &changes_line("1:600", BASE_HIGHEST))
            .await
            .len(),
        4
    );
    fake.assert_read_only();
    fake.shutdown().await;
}

// ---- UnsolicitedUpdates -----------------------------------------------------------------------------------

fn unsolicited(lines: &[String]) -> Vec<&String> {
    lines
        .iter()
        .filter(|l| {
            l.starts_with("* ") && l.contains(" FETCH (UID ") && l.contains("FLAGS (\\Seen)")
        })
        .filter(|l| !l.contains("RFC822.SIZE") && !l.contains("X-GM-LABELS"))
        .collect()
}

fn uid_of(line: &str) -> u32 {
    line.split_once("(UID ")
        .and_then(|(_, r)| r.split(' ').next())
        .and_then(|n| n.parse().ok())
        .expect("a UID")
}

#[tokio::test]
async fn unsolicited_updates_are_injected_into_header_fetches_inside_and_outside_the_window() {
    let fake = scan_fake(layout()).await;
    let (uids, lo, hi) = window(&fake, 6);
    fake.set_faults(vec![Fault::UnsolicitedUpdates { every: 2 }]);
    let mut raw = examined(&fake, false).await;
    let lines = raw
        .cmd("U1", &format!("UID FETCH {lo}:{hi} {}", common::SCAN_ITEMS))
        .await;
    let injected = unsolicited(&lines);
    assert_eq!(injected.len(), 3, "after messages 2, 4 and 6: {injected:?}");
    assert!(
        injected.iter().all(|l| !l.contains("MODSEQ")),
        "no CONDSTORE enabled"
    );
    let inside = |l: &&String| uids.contains(&uid_of(l));
    assert_eq!(injected.iter().filter(|l| inside(l)).count(), 2);
    assert!(injected.iter().any(|l| uid_of(l) == hi + 1));
    // The honest responses are all still there, and the tagged line last.
    let (fetched, tagged) = uid_fetch(&mut raw, "U2", &format!("{lo}:{hi}")).await;
    assert_eq!(tagged, "U2 OK Success");
    assert!(
        fetched
            .iter()
            .filter(|f| f.head.contains("RFC822.SIZE"))
            .count()
            >= 6
    );
    // With CONDSTORE the lines carry a MODSEQ.
    let mut raw = examined(&fake, true).await;
    let lines = raw
        .cmd("U3", &format!("UID FETCH {lo}:{hi} {}", common::SCAN_ITEMS))
        .await;
    assert!(unsolicited(&lines).iter().all(|l| l.contains(" MODSEQ (")));
    fake.shutdown().await;
}

#[tokio::test]
async fn unsolicited_updates_are_injected_into_changes_and_search_answers() {
    let fake = scan_fake(layout()).await;
    touch(&fake, 4);
    let (uids, lo, hi) = window(&fake, 6);
    fake.set_faults(vec![Fault::UnsolicitedUpdates { every: 0 }]);
    let mut raw = examined(&fake, false).await;
    let lines = raw.cmd("U1", &changes_line("1:600", BASE_HIGHEST)).await;
    // `every` of 0 acts as 1: a line after every response, all with a MODSEQ.
    let real: Vec<_> = lines.iter().filter_map(|l| parse_change(l)).collect();
    assert_eq!(real.len(), 4, "the four real changes: {lines:?}");
    let injected = unsolicited(&lines);
    assert_eq!(injected.len(), 4, "and four injected: {lines:?}");
    assert!(injected.iter().all(|l| l.contains(" MODSEQ (")));
    assert!(
        injected.iter().any(|l| uid_of(l) == 601),
        "one outside the window"
    );
    assert!(
        injected
            .iter()
            .any(|l| real.iter().any(|c| c.uid == uid_of(l)))
    );
    assert_eq!(last(&lines), "U1 OK Success");

    let lines = uid_search(&mut raw, "U2", lo, hi).await;
    assert_eq!(
        search_numbers(&lines),
        uids,
        "the SEARCH line itself is intact"
    );
    let injected = unsolicited(&lines);
    assert_eq!(
        injected.len(),
        4,
        "two before the SEARCH line, two after: {lines:?}"
    );
    assert!(injected.iter().any(|l| uid_of(l) == hi + 1));
    assert!(injected.iter().any(|l| uid_of(l) == uids[0]));
    assert!(
        lines[0].starts_with("* ")
            && lines[0].contains("FETCH")
            && lines[2].starts_with("* SEARCH"),
        "the SEARCH line is not split: {lines:?}"
    );
    fake.shutdown().await;
}

// ---- the older faults on the new commands -----------------------------------------------------------------

#[tokio::test]
async fn throttling_counts_header_changes_and_search_commands_alike() {
    let fake = scan_fake(layout()).await;
    touch(&fake, 2);
    fake.set_faults(vec![Fault::Throttled {
        after_fetches: 1,
        count: 3,
    }]);
    let mut raw = examined(&fake, false).await;
    let (_, tagged) = uid_fetch(&mut raw, "T0", "1:60").await;
    assert_eq!(tagged, "T0 OK Success");
    let throttled = |tag: &str| {
        format!("{tag} NO [THROTTLED] Account exceeded command or bandwidth limits. (Failure)")
    };
    let (got, tagged) = changes(&mut raw, "T1", "1:600", BASE_HIGHEST).await;
    assert!(got.is_empty());
    assert_eq!(tagged, throttled("T1"));
    let lines = uid_search(&mut raw, "T2", 1, 100).await;
    assert_eq!(lines, vec![throttled("T2")]);
    let (_, tagged) = uid_fetch(&mut raw, "T3", "1:60").await;
    assert_eq!(tagged, throttled("T3"));
    // Served again, the connection never closed.
    let (got, tagged) = changes(&mut raw, "T4", "1:600", BASE_HIGHEST).await;
    assert_eq!((got.len(), tagged.as_str()), (2, "T4 OK Success"));
    let statuses: Vec<FetchStatus> = fake.fetch_log().iter().map(|r| r.status).collect();
    assert_eq!(
        statuses,
        [
            FetchStatus::Completed,
            FetchStatus::Throttled,
            FetchStatus::Throttled,
            FetchStatus::Completed
        ]
    );
    assert_eq!(fake.search_log()[0].status, FetchStatus::Throttled);
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn a_drop_mid_fetch_cuts_a_changes_answer_and_a_search_answer() {
    let fake = scan_fake(layout()).await;
    touch(&fake, 5);
    fake.set_faults(vec![Fault::DropMidFetch {
        after_messages: 2,
        times: 2,
    }]);
    let mut raw = examined(&fake, false).await;
    raw.send(&format!("D1 {}", changes_line("1:600", BASE_HIGHEST)))
        .await;
    let bytes = until_closed(&mut raw).await;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let whole: Vec<&str> = text.split("\r\n").collect();
    // Two complete responses, then half of the third, no tagged line, closed.
    assert!(
        whole[..2].iter().all(|l| parse_change(l).is_some()),
        "{text:?}"
    );
    assert!(
        !whole[2].is_empty() && parse_change(whole[2]).is_none(),
        "{text:?}"
    );
    assert!(!text.contains("D1 OK"));

    let mut raw = examined(&fake, false).await;
    raw.send("D2 UID SEARCH UID 1:600").await;
    let bytes = until_closed(&mut raw).await;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    assert!(
        text.starts_with("* SEARCH ") && !text.contains("D2 OK"),
        "{text:?}"
    );
    assert!(!text.ends_with("\r\n"), "cut inside the line: {text:?}");

    // `times` is spent: the next ones are whole.
    let mut raw = examined(&fake, false).await;
    let (got, tagged) = changes(&mut raw, "D3", "1:600", BASE_HIGHEST).await;
    assert_eq!((got.len(), tagged.as_str()), (5, "D3 OK Success"));
    let statuses: Vec<FetchStatus> = fake.fetch_log().iter().map(|r| r.status).collect();
    assert_eq!(
        statuses,
        [FetchStatus::Interrupted, FetchStatus::Completed],
        "the interrupted record is not completed"
    );
    assert_eq!(fake.search_log()[0].status, FetchStatus::Interrupted);
    fake.shutdown().await;
}

#[tokio::test]
async fn the_response_shapes_of_step_three_wrap_the_new_answers_too() {
    let fake = scan_fake(layout()).await;
    touch(&fake, 2);
    let mut raw = examined(&fake, false).await;
    fake.set_faults(vec![Fault::Truncate]);
    raw.send(&format!("X1 {}", changes_line("1:600", BASE_HIGHEST)))
        .await;
    let bytes = until_closed(&mut raw).await;
    assert!(
        !String::from_utf8_lossy(&bytes).contains("X1 OK"),
        "half of the answer only"
    );
    assert!(!bytes.is_empty());

    fake.set_faults(Vec::new());
    let mut raw = examined(&fake, false).await;
    fake.set_faults(vec![Fault::OversizeLine]);
    raw.send("X2 UID SEARCH UID 1:50").await;
    let lines = raw.until("X2").await;
    assert!(
        lines[0].len() > 1024 * 1024,
        "the oversize line comes first"
    );
    assert!(lines.iter().any(|l| l.starts_with("* SEARCH")) && last(&lines) == "X2 OK Success");

    fake.set_faults(vec![Fault::FetchDelay(30)]);
    let mut raw = examined(&fake, false).await;
    let started = std::time::Instant::now();
    uid_search(&mut raw, "X3", 1, 50).await;
    assert!(started.elapsed() >= std::time::Duration::from_millis(30));
    fake.shutdown().await;
}

// ---- the oracle -------------------------------------------------------------------------------------------

#[tokio::test]
async fn the_digest_assertion_proves_nothing_moved_and_catches_what_did() {
    let fake = scan_fake(layout()).await;
    let before = fake.mailbox_digest(ALL_MAIL).expect("digest");
    let mut raw = examined(&fake, true).await;
    changes(&mut raw, "D1", "1:600", 1).await;
    uid_search(&mut raw, "D2", 1, 600).await;
    uid_fetch(&mut raw, "D3", "1:300").await;
    fake.assert_read_only();
    fake.assert_mailbox_digest_unchanged(ALL_MAIL, before);
    touch(&fake, 1);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        fake.assert_mailbox_digest_unchanged(ALL_MAIL, before);
    }));
    assert!(caught.is_err());
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        fake.assert_mailbox_digest_unchanged("INBOX", before);
    }));
    assert!(caught.is_err(), "no layout, no digest");
    fake.shutdown().await;
}

#[tokio::test]
async fn writes_and_non_peek_bodies_still_fail_the_oracle_next_to_the_new_lines() {
    for line in [
        "UID STORE 1 +FLAGS (\\Seen)",
        "UID FETCH 1:5 (UID FLAGS X-GM-LABELS BODY[]) (CHANGEDSINCE 5)",
        "UID FETCH 1:5 (BODY[HEADER])",
        "UID FETCH 1:5 (RFC822)",
        "UID EXPUNGE 1:5",
        "UID MOVE 1:5 \"[Gmail]/Trash\"",
        "UID COPY 1:5 \"[Gmail]/Trash\"",
        "UID SEARCH ALL",
    ] {
        let fake = scan_fake(layout()).await;
        let mut raw = examined(&fake, true).await;
        changes(&mut raw, "G1", "1:100", 5).await;
        uid_search(&mut raw, "G2", 1, 100).await;
        fake.assert_read_only();
        raw.send(&format!("Z1 {line}")).await;
        raw.until("Z1").await;
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            fake.assert_read_only();
        }));
        assert!(caught.is_err(), "{line:?}");
        fake.shutdown().await;
    }
}
