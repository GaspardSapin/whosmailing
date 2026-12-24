//! Conformance of the fake's `UID FETCH` (spec 04 section 12, milestone M1): the exact UID set and sequence
//! numbers, the Gmail response shape, the refusal of every other item list, and the log that proves a client
//! read-only.

mod common;

use std::panic::{AssertUnwindSafe, catch_unwind};

use common::{
    ALL_MAIL, ME, Raw, SCAN_ITEMS, examined, last, parse_labels, read_fetch, scan_fake, uid_fetch,
};
use whosmailing_fake_imap::{FetchStatus, MessageLayout, MessageMix};

fn panics(f: impl FnOnce()) -> bool {
    catch_unwind(AssertUnwindSafe(f)).is_err()
}

/// 3,000 messages among 4,499 UIDs, seed 5, no hostile message (so every header is plain text).
fn layout() -> MessageLayout {
    MessageLayout::new(3000, 4500).seed(5).mix(MessageMix {
        hostile_percent: 0,
        ..MessageMix::default()
    })
}

#[tokio::test]
async fn examine_reports_the_layout_counters() {
    let fake = scan_fake(layout()).await;
    let mut raw = Raw::logged_in(&fake, ME).await;
    let reply = raw.cmd("E1", &format!("EXAMINE \"{ALL_MAIL}\"")).await;
    assert!(reply.contains(&"* 3000 EXISTS".to_owned()), "{reply:?}");
    assert!(
        reply.iter().any(|l| l.contains("[UIDNEXT 4500]")),
        "{reply:?}"
    );
    assert!(last(&reply).starts_with("E1 OK [READ-ONLY]"));
    fake.shutdown().await;
}

#[tokio::test]
async fn the_exact_uid_set_is_served_with_its_sequence_numbers() {
    let fake = scan_fake(layout()).await;
    let expected = fake.existing_uids(ALL_MAIL);
    assert_eq!(expected.len(), 3000);
    assert!(expected.windows(2).all(|w| w[0] < w[1]));
    let mut raw = examined(&fake, false).await;
    let mut got = Vec::new();
    let mut lo = 1u32;
    while lo < 4500 {
        let hi = (lo + 599).min(4499);
        let (responses, tagged) = uid_fetch(&mut raw, "F1", &format!("{lo}:{hi}")).await;
        assert_eq!(tagged, "F1 OK Success");
        assert!(responses.iter().all(|r| (lo..=hi).contains(&r.uid)));
        got.extend(responses);
        lo = hi + 1;
    }
    let uids: Vec<u32> = got.iter().map(|r| r.uid).collect();
    assert_eq!(uids, expected, "exactly the existing UIDs, once, ascending");
    for (i, response) in got.iter().enumerate() {
        assert_eq!(
            usize::try_from(response.seq).unwrap(),
            i + 1,
            "uid {}",
            response.uid
        );
    }
    // Sparse: the sequence numbers are not the UIDs.
    assert!(got.iter().any(|r| r.seq != r.uid));
    fake.assert_read_only();
    fake.assert_ranges_disjoint();
    fake.shutdown().await;
}

#[tokio::test]
async fn empty_ranges_answer_ok_with_nothing() {
    let fake = scan_fake(MessageLayout::new(100, 400).seed(2)).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let gap = uids
        .windows(2)
        .find(|w| w[1] - w[0] > 2)
        .expect("a gap of two UIDs or more");
    let mut raw = examined(&fake, false).await;
    let (inside, tagged) =
        uid_fetch(&mut raw, "G1", &format!("{}:{}", gap[0] + 1, gap[1] - 1)).await;
    assert!(inside.is_empty());
    assert_eq!(tagged, "G1 OK Success");
    let (beyond, tagged) = uid_fetch(&mut raw, "G2", "400:900").await;
    assert!(beyond.is_empty());
    assert_eq!(tagged, "G2 OK Success");
    fake.shutdown().await;
}

#[tokio::test]
async fn sequence_sets_support_lists_stars_and_reversed_ranges() {
    let fake = scan_fake(MessageLayout::new(50, 80).seed(8)).await;
    let all = fake.existing_uids(ALL_MAIL);
    let mut raw = examined(&fake, false).await;
    let (star, _) = uid_fetch(&mut raw, "S1", "1:*").await;
    assert_eq!(star.iter().map(|r| r.uid).collect::<Vec<_>>(), all);
    let (list, _) = uid_fetch(
        &mut raw,
        "S2",
        &format!("{},{}:{},{}", all[5], all[1], all[3], all[2]),
    )
    .await;
    assert_eq!(
        list.iter().map(|r| r.uid).collect::<Vec<_>>(),
        vec![all[1], all[2], all[3], all[5]],
        "merged, ascending, once"
    );
    let (reversed, _) = uid_fetch(&mut raw, "S3", &format!("{}:{}", all[9], all[4])).await;
    assert_eq!(reversed.len(), 6);
    let (last_one, _) = uid_fetch(&mut raw, "S4", "*").await;
    assert_eq!(
        last_one.iter().map(|r| r.uid).collect::<Vec<_>>(),
        vec![*all.last().unwrap()]
    );
    for bad in ["0", "1:0", "x", "1,,2"] {
        raw.send(&format!("B1 UID FETCH {bad} {SCAN_ITEMS}")).await;
        let reply = raw.until("B1").await;
        assert!(last(&reply).starts_with("B1 BAD"), "{bad:?}: {reply:?}");
    }
    fake.shutdown().await;
}

#[tokio::test]
async fn the_response_has_the_gmail_shape_without_condstore() {
    let fake = scan_fake(layout()).await;
    let mut raw = examined(&fake, false).await;
    let (responses, _) = uid_fetch(&mut raw, "F1", "1:200").await;
    assert!(!responses.is_empty());
    for r in &responses {
        let truth = fake.message(ALL_MAIL, r.uid).expect("a message");
        let flags = truth.flags.join(" ");
        assert!(
            r.head.starts_with(&format!(
                "* {} FETCH (UID {} RFC822.SIZE {} INTERNALDATE \"",
                r.seq, r.uid, truth.size
            )),
            "{}",
            r.head
        );
        assert!(
            r.head
                .contains(&format!("\" FLAGS ({flags}) X-GM-LABELS (")),
            "{}",
            r.head
        );
        assert!(
            r.head.ends_with(&format!(
                ") X-GM-MSGID {} X-GM-THRID {} BODY[HEADER.FIELDS (FROM TO DATE)] {{{}}}",
                truth.gm_msgid,
                truth.gm_thrid,
                truth.header.len()
            )),
            "{}",
            r.head
        );
        assert!(
            !r.head.contains("MODSEQ"),
            "no MODSEQ before ENABLE CONDSTORE"
        );
        assert!(!r.head.contains("PEEK"), "the echo has no .PEEK");
        assert_eq!(r.header, truth.header);
    }
    fake.shutdown().await;
}

#[tokio::test]
async fn modseq_is_added_after_enable_condstore() {
    let fake = scan_fake(layout()).await;
    let mut raw = examined(&fake, true).await;
    let (responses, _) = uid_fetch(&mut raw, "F1", "1:100").await;
    assert!(!responses.is_empty());
    for r in &responses {
        let modseq: u64 = r
            .between(" MODSEQ (", ") BODY[")
            .and_then(|m| m.parse().ok())
            .unwrap_or_else(|| panic!("MODSEQ before BODY: {}", r.head));
        assert!(modseq >= 1);
        assert!(r.head.contains(" X-GM-THRID "), "{}", r.head);
        let thrid_at = r.head.find(" X-GM-THRID ").unwrap();
        let modseq_at = r.head.find(" MODSEQ ").unwrap();
        assert!(
            thrid_at < modseq_at,
            "the order of Gmail: MODSEQ after the Gmail items"
        );
    }
    // The CONDSTORE parameter of EXAMINE enables it too.
    let mut raw = Raw::logged_in(&fake, ME).await;
    raw.cmd("E1", &format!("EXAMINE \"{ALL_MAIL}\" (CONDSTORE)"))
        .await;
    let (responses, _) = uid_fetch(&mut raw, "F2", "1:50").await;
    assert!(responses.iter().all(|r| r.head.contains(" MODSEQ (")));
    fake.shutdown().await;
}

#[tokio::test]
async fn the_wire_carries_the_ground_truth_of_every_message() {
    let fake = scan_fake(layout()).await;
    let mut raw = examined(&fake, false).await;
    let (responses, _) = uid_fetch(&mut raw, "F1", "1:1500").await;
    assert!(responses.len() > 900);
    let mut sent = 0;
    let mut labelled = 0;
    for r in responses {
        let truth = fake.message(ALL_MAIL, r.uid).expect("a message");
        let flags: Vec<&str> = r
            .between(" FLAGS (", ") X-GM-LABELS")
            .unwrap()
            .split(' ')
            .filter(|f| !f.is_empty())
            .collect();
        assert_eq!(flags, truth.flags, "uid {}", r.uid);
        let labels = parse_labels(r.between(" X-GM-LABELS (", ") X-GM-MSGID").unwrap());
        assert_eq!(labels, truth.labels, "uid {}", r.uid);
        assert_eq!(r.word("X-GM-MSGID").unwrap(), truth.gm_msgid.to_string());
        assert_eq!(r.word("RFC822.SIZE").unwrap(), truth.size.to_string());
        let date = r.between(" INTERNALDATE \"", "\" FLAGS").unwrap();
        // dd-Mon-yyyy hh:mm:ss +zzzz, the day may be space padded.
        assert_eq!(date.len(), 26, "{date:?}");
        let b = date.as_bytes();
        assert_eq!(
            (b[2], b[6], b[11], b[20]),
            (b'-', b'-', b' ', b' '),
            "{date:?}"
        );
        assert!(b[0] == b' ' || b[0].is_ascii_digit());
        assert!(matches!(b[21], b'+' | b'-'));
        sent += usize::from(truth.is_sent());
        labelled += usize::from(truth.labels.iter().any(|l| !l.starts_with('\\')));
        if truth.is_sent() {
            let header = String::from_utf8(r.header.clone()).unwrap();
            let party = truth.expected_party.clone().unwrap();
            assert!(header.contains("To: "), "{header}");
            assert!(header.contains(&format!("<{party}>")), "{header} / {party}");
            assert!(truth.labels.contains(&"\\Sent".to_owned()));
        }
    }
    assert!(sent > 50, "a share of sent mail: {sent}");
    assert!(labelled > 300, "user labels: {labelled}");
    fake.shutdown().await;
}

#[tokio::test]
async fn labels_with_accents_ampersands_and_cjk_are_modified_utf7_on_the_wire() {
    let fake = scan_fake(MessageLayout::new(600, 800).mix(MessageMix {
        max_labels: 12,
        hostile_percent: 0,
        ..MessageMix::default()
    }))
    .await;
    let mut raw = examined(&fake, false).await;
    let (responses, _) = uid_fetch(&mut raw, "F1", "1:*").await;
    let all_heads = responses
        .iter()
        .map(|r| r.head.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        all_heads.contains("&AMk-lectricit&AOk- &- Gaz"),
        "accents and ampersand"
    );
    assert!(all_heads.contains("&ZeVnLIqe-"), "CJK");
    assert!(
        all_heads.contains("&2D3eAA-"),
        "an astral character, as a surrogate pair"
    );
    assert!(all_heads.is_ascii(), "the wire is ASCII");
    fake.shutdown().await;
}

#[tokio::test]
async fn every_other_item_list_is_refused_logged_and_fails_the_oracle() {
    let refused = [
        "(UID)",
        "(UID FLAGS INTERNALDATE RFC822.SIZE)",
        "(BODY[])",
        "(BODY[HEADER])",
        "(BODY[HEADER.FIELDS (FROM TO DATE)])",
        "(BODY.PEEK[])",
        "(RFC822)",
        "(RFC822.HEADER)",
        "(RFC822.TEXT)",
        "(BODYSTRUCTURE)",
        "(UID RFC822.SIZE INTERNALDATE FLAGS X-GM-LABELS X-GM-MSGID X-GM-THRID BODY.PEEK[HEADER.FIELDS (FROM TO DATE)] BODYSTRUCTURE)",
        "(UID RFC822.SIZE INTERNALDATE FLAGS X-GM-LABELS X-GM-MSGID BODY.PEEK[HEADER.FIELDS (FROM TO DATE)])",
        "(uid RFC822.SIZE INTERNALDATE FLAGS X-GM-LABELS X-GM-MSGID X-GM-THRID BODY.PEEK[HEADER.FIELDS (FROM TO DATE)])",
        "(RFC822.SIZE UID INTERNALDATE FLAGS X-GM-LABELS X-GM-MSGID X-GM-THRID BODY.PEEK[HEADER.FIELDS (FROM TO DATE)])",
        "(UID RFC822.SIZE INTERNALDATE FLAGS X-GM-LABELS X-GM-MSGID X-GM-THRID BODY.PEEK[HEADER.FIELDS (FROM TO DATE SUBJECT)])",
        "UID",
        "ALL",
        "FULL",
    ];
    for (i, items) in refused.iter().enumerate() {
        let fake = scan_fake(layout()).await;
        let before = fake.mailbox_digest(ALL_MAIL);
        let mut raw = examined(&fake, false).await;
        raw.send(&format!("R{i} UID FETCH 1:50 {items}")).await;
        let reply = raw.until(&format!("R{i}")).await;
        assert!(
            last(&reply).starts_with(&format!("R{i} NO [CANNOT]")),
            "{items}: {reply:?}"
        );
        assert_eq!(reply.len(), 1, "nothing is served for {items}");
        let log = fake.fetch_log();
        assert_eq!(log.len(), 1, "{items}");
        assert!(!log[0].items_exact, "{items}");
        assert_eq!(log[0].status, FetchStatus::Refused);
        assert_eq!(log[0].messages_sent, 0);
        assert!(panics(|| fake.assert_read_only()), "{items}");
        assert_eq!(fake.mailbox_digest(ALL_MAIL), before);
        fake.shutdown().await;
    }
}

#[tokio::test]
async fn a_fetch_that_would_set_seen_is_classified_and_fails_the_oracle() {
    for items in [
        "(BODY[])",
        "(RFC822)",
        "(RFC822.TEXT)",
        "(BODY[1])",
        "(BINARY[1])",
    ] {
        let fake = scan_fake(layout()).await;
        let mut raw = examined(&fake, false).await;
        raw.send(&format!("S1 UID FETCH 1:20 {items}")).await;
        raw.until("S1").await;
        let log = fake.fetch_log();
        assert!(log[0].sets_seen && !log[0].items_exact, "{items}");
        let commands = fake.commands_with_verb("UID FETCH");
        assert_eq!(commands.len(), 1);
        assert_eq!(
            commands[0].class,
            whosmailing_fake_imap::CommandClass::SetsSeen,
            "{items}"
        );
        assert!(panics(|| fake.assert_read_only()));
        fake.shutdown().await;
    }
}

#[tokio::test]
async fn only_an_examined_connection_is_served() {
    let fake = scan_fake(layout()).await;
    let mut raw = Raw::logged_in(&fake, ME).await;
    raw.send(&format!("N1 UID FETCH 1:10 {SCAN_ITEMS}")).await;
    let reply = raw.until("N1").await;
    assert!(last(&reply).starts_with("N1 BAD"), "{reply:?}");
    assert_eq!(reply.len(), 1);
    // Before the login too.
    let (mut raw, _) = Raw::connect(&fake).await;
    raw.send(&format!("N2 UID FETCH 1:10 {SCAN_ITEMS}")).await;
    let reply = raw.until("N2").await;
    assert!(last(&reply).starts_with("N2 BAD"), "{reply:?}");
    // A failed EXAMINE leaves nothing selected.
    let mut raw = examined(&fake, false).await;
    raw.cmd("N3", "EXAMINE \"No such box\"").await;
    raw.send(&format!("N4 UID FETCH 1:10 {SCAN_ITEMS}")).await;
    assert!(last(&raw.until("N4").await).starts_with("N4 BAD"));
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn a_mailbox_without_a_layout_serves_an_empty_answer() {
    let fake = scan_fake(layout()).await;
    let mut raw = Raw::logged_in(&fake, ME).await;
    raw.cmd("E1", "EXAMINE INBOX").await;
    let (responses, tagged) = uid_fetch(&mut raw, "F1", "1:*").await;
    assert!(responses.is_empty());
    assert_eq!(tagged, "F1 OK Success");
    fake.shutdown().await;
}

#[tokio::test]
async fn the_fetch_log_records_ranges_counts_and_bytes() {
    let fake = scan_fake(layout()).await;
    let mut a = examined(&fake, false).await;
    let mut b = examined(&fake, false).await;
    let (first, _) = uid_fetch(&mut a, "A1", "1:1000").await;
    let (second, _) = uid_fetch(&mut b, "B1", "1001:2000").await;
    let log = fake.fetch_log();
    assert_eq!(log.len(), 2);
    assert_eq!((log[0].lo, log[0].hi, log[0].tag.as_str()), (1, 1000, "A1"));
    assert_eq!(
        (log[1].lo, log[1].hi, log[1].tag.as_str()),
        (1001, 2000, "B1")
    );
    assert_ne!(log[0].conn, log[1].conn);
    assert_eq!(usize::try_from(log[0].messages_sent).unwrap(), first.len());
    assert_eq!(usize::try_from(log[1].messages_sent).unwrap(), second.len());
    assert!(
        log.iter()
            .all(|r| r.items_exact && !r.sets_seen && r.status == FetchStatus::Completed)
    );
    let wire: u64 = first
        .iter()
        .chain(second.iter())
        .map(|r| (r.head.len() + 2 + r.header.len() + 3) as u64)
        .sum();
    assert_eq!(
        log[0].bytes + log[1].bytes,
        wire + "A1 OK Success\r\n".len() as u64 * 2
    );
    assert!(fake.bytes_sent() >= log[0].bytes + log[1].bytes);
    fake.assert_read_only();
    fake.assert_no_password_login();
    fake.assert_ranges_disjoint();
    fake.shutdown().await;
}

#[tokio::test]
async fn overlapping_or_repeated_ranges_fail_the_disjointness_assertion() {
    let fake = scan_fake(layout()).await;
    let mut a = examined(&fake, false).await;
    let mut b = examined(&fake, false).await;
    uid_fetch(&mut a, "A1", "1:100").await;
    uid_fetch(&mut b, "B1", "101:200").await;
    fake.assert_ranges_disjoint();
    uid_fetch(&mut b, "B2", "200:300").await;
    assert!(panics(|| fake.assert_ranges_disjoint()), "200 is in both");
    fake.shutdown().await;

    let fake = scan_fake(layout()).await;
    let mut a = examined(&fake, false).await;
    uid_fetch(&mut a, "A1", "1:100").await;
    uid_fetch(&mut a, "A2", "1:100").await;
    assert!(
        panics(|| fake.assert_ranges_disjoint()),
        "the same range twice"
    );
    fake.shutdown().await;

    let fake = scan_fake(layout()).await;
    let mut a = examined(&fake, false).await;
    uid_fetch(&mut a, "A1", "1:100").await;
    uid_fetch(&mut a, "A2", "50:60").await;
    assert!(
        panics(|| fake.assert_ranges_disjoint()),
        "a range inside another"
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn a_scan_changes_no_flag_and_no_label() {
    let fake = scan_fake(layout()).await;
    let before = fake.mailbox_digest(ALL_MAIL).expect("a digest");
    let mut raw = examined(&fake, true).await;
    let mut lo = 1u32;
    while lo < 4500 {
        let (responses, _) =
            uid_fetch(&mut raw, "F1", &format!("{lo}:{}", (lo + 999).min(4499))).await;
        assert!(!responses.is_empty());
        lo += 1000;
    }
    assert_eq!(fake.mailbox_digest(ALL_MAIL), Some(before));
    // The digest does depend on the content: another seed, another digest.
    let other = scan_fake(layout().seed(6)).await;
    assert_ne!(other.mailbox_digest(ALL_MAIL), Some(before));
    fake.assert_read_only();
    fake.shutdown().await;
    other.shutdown().await;
}

#[tokio::test]
async fn max_concurrent_connections_counts_open_connections() {
    let fake = scan_fake(layout()).await;
    assert_eq!(fake.max_concurrent_connections(), 0);
    let a = Raw::logged_in(&fake, ME).await;
    let b = Raw::logged_in(&fake, ME).await;
    let c = Raw::logged_in(&fake, ME).await;
    assert_eq!(fake.max_concurrent_connections(), 3);
    drop((a, b, c));
    // Closed connections free their slot: two more never exceed three.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let _d = Raw::logged_in(&fake, ME).await;
    let _e = Raw::logged_in(&fake, ME).await;
    assert_eq!(fake.max_concurrent_connections(), 3);
    assert_eq!(fake.imap_connections(), 5);
    fake.shutdown().await;
}

#[tokio::test]
async fn pipelined_fetches_are_answered_in_order() {
    let fake = scan_fake(layout()).await;
    let mut raw = examined(&fake, false).await;
    raw.send_bytes(
        format!(
            "P1 UID FETCH 1:300 {SCAN_ITEMS}\r\nP2 NOOP\r\nP3 UID FETCH 301:600 {SCAN_ITEMS}\r\n"
        )
        .as_bytes(),
    )
    .await;
    let (first, t1) = read_fetch(&mut raw, "P1").await;
    let noop = raw.until("P2").await;
    let (second, t3) = read_fetch(&mut raw, "P3").await;
    assert!(t1.starts_with("P1 OK") && t3.starts_with("P3 OK"));
    assert!(last(&noop).starts_with("P2 OK"));
    assert!(first.iter().all(|r| r.uid <= 300) && second.iter().all(|r| r.uid > 300));
    fake.shutdown().await;
}
