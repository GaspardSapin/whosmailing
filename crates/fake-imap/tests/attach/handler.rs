//! Milestone M2, the handler (spec 06 section 13): `UID FETCH <lo>:<hi> (UID BODYSTRUCTURE)` serves exactly the
//! generated structure in ascending UID order, only for the exact line and only on an `EXAMINE`d connection; every
//! other list that mentions `BODYSTRUCTURE` or `BODY` stays a refusal and fails the oracle.

use std::panic::{AssertUnwindSafe, catch_unwind};

use whosmailing_fake_imap::{FakeGmail, FetchKind, FetchStatus, GenMode, Mutation, StructureMix};

use crate::common::{ALL_MAIL, Raw, SCAN_ITEMS, examined, last};
use crate::support::{self, fake_with, fetch_structures, layout};

fn panics(f: impl FnOnce()) -> bool {
    catch_unwind(AssertUnwindSafe(f)).is_err()
}

#[tokio::test]
async fn serves_the_generated_structure_of_every_uid_in_ascending_order() {
    let fake = fake_with(layout(600, 900)).await;
    let digest = fake.mailbox_digest(ALL_MAIL).expect("digest");
    let truth = support::truth(&fake);
    let mut raw = examined(&fake, false).await;
    let (responses, tagged) = fetch_structures(&mut raw, "S1", "1:899").await;
    assert!(tagged.starts_with("S1 OK"), "{tagged}");
    assert_eq!(responses.len(), truth.len());
    for (i, (got, want)) in responses.iter().zip(&truth).enumerate() {
        assert_eq!(got.uid(), Some(want.uid));
        assert_eq!(got.seq(), Some(u32::try_from(i).unwrap() + 1));
        assert_eq!(
            got.value().as_deref(),
            Some(want.structure.as_slice()),
            "uid {}",
            want.uid
        );
        assert!(!got.has_modseq(), "no MODSEQ before ENABLE CONDSTORE");
    }
    let records = fake.fetch_log();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(
        (record.kind, record.items_exact, record.status),
        (FetchKind::Structure, true, FetchStatus::Completed)
    );
    assert_eq!((record.lo, record.hi), (1, 899));
    assert_eq!(usize::try_from(record.messages_sent).unwrap(), truth.len());
    assert_eq!(fake.structure_bytes(), record.bytes);
    assert!(record.bytes > 100 * u64::try_from(truth.len()).unwrap());
    assert_eq!(fake.command_bytes().headers, 0);
    fake.assert_read_only();
    fake.assert_no_password_login();
    fake.assert_no_body_bytes();
    fake.assert_ranges_disjoint();
    fake.assert_mailbox_digest_unchanged(ALL_MAIL, digest);
    fake.shutdown().await;
}

#[tokio::test]
async fn modseq_follows_the_structure_once_condstore_is_enabled() {
    let fake = fake_with(layout(100, 150)).await;
    let mut raw = examined(&fake, true).await;
    let (responses, tagged) = fetch_structures(&mut raw, "S1", "1:149").await;
    assert!(tagged.starts_with("S1 OK"));
    assert_eq!(responses.len(), 100);
    let truth = support::truth(&fake);
    for (got, want) in responses.iter().zip(&truth) {
        assert!(
            got.has_modseq(),
            "{}",
            got.text().chars().take(120).collect::<String>()
        );
        assert_eq!(got.value().as_deref(), Some(want.structure.as_slice()));
    }
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn a_sparse_window_and_an_empty_window() {
    let fake = fake_with(layout(50, 400)).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let mut raw = examined(&fake, false).await;
    let (lo, hi) = (uids[10], uids[20]);
    let (responses, tagged) = fetch_structures(&mut raw, "S1", &format!("{lo}:{hi}")).await;
    assert!(tagged.starts_with("S1 OK"));
    let got: Vec<u32> = responses.iter().filter_map(|r| r.uid()).collect();
    assert_eq!(got, uids[10..=20].to_vec());
    // Sequence numbers are ranks among the existing UIDs.
    assert_eq!(responses[0].seq(), Some(11));
    let (none, tagged) = fetch_structures(&mut raw, "S2", "5000:5010").await;
    assert!(none.is_empty() && tagged.starts_with("S2 OK"));
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn only_an_examined_connection_is_served() {
    let fake = fake_with(layout(10, 20)).await;
    let mut raw = Raw::logged_in(&fake, crate::common::ME).await;
    let reply = raw.cmd("S1", &support::structure_line("1:5")).await;
    assert!(last(&reply).starts_with("S1 BAD"), "{reply:?}");
    assert!(fake.fetch_log().is_empty(), "not judged before EXAMINE");
    fake.shutdown().await;
}

/// Every refused form of spec 06 section 5.1, and the lines of the older tests that mention the item.
const REFUSED: [&str; 31] = [
    "UID FETCH 1:5 (BODYSTRUCTURE)",
    "UID FETCH 1:5 (BODYSTRUCTURE UID)",
    "UID FETCH 1:5 (UID BODYSTRUCTURE FLAGS)",
    "UID FETCH 1:5 (UID BODYSTRUCTURE X-GM-LABELS)",
    "UID FETCH 1:5 (UID BODY)",
    "UID FETCH 1:5 (UID BODY[])",
    "UID FETCH 1:5 (UID BODY.PEEK[])",
    "UID FETCH 1:5 (UID BODY.PEEK[1.MIME])",
    "UID FETCH 1:5 (UID BODYSTRUCTURE BODY.PEEK[1])",
    "UID FETCH 1:5 (UID RFC822)",
    "UID FETCH 1:5 (UID BODYSTRUCTURE) (CHANGEDSINCE 5)",
    "UID FETCH 1:5 (UID BODYSTRUCTURE) (VANISHED)",
    "UID FETCH 1:5 (UID  BODYSTRUCTURE)",
    "UID FETCH 1:5 (uid bodystructure)",
    "UID FETCH 1:5 (UID BODYSTRUCTURE) ",
    "UID FETCH 1:* (UID BODYSTRUCTURE)",
    "UID FETCH * (UID BODYSTRUCTURE)",
    "UID FETCH 1,2:5 (UID BODYSTRUCTURE)",
    "UID FETCH 0:5 (UID BODYSTRUCTURE)",
    "UID FETCH 5:1 (UID BODYSTRUCTURE)",
    "UID FETCH 1:100001 (UID BODYSTRUCTURE)",
    "UID FETCH 01:5 (UID BODYSTRUCTURE)",
    "UID FETCH 1:5  (UID BODYSTRUCTURE)",
    "UID FETCH 1:5 UID BODYSTRUCTURE",
    "UID FETCH 1:5 (UID BODYSTRUCTURE UID)",
    "uid fetch 1:5 (UID BODYSTRUCTURE)",
    "UID FETCH 1:5 ((UID BODYSTRUCTURE))",
    "UID FETCH 1:5 (UID BODYSTRUCTURE) (UID BODYSTRUCTURE)",
    "UID FETCH 1:5 (UID FLAGS BODYSTRUCTURE)",
    "UID FETCH 1 (X-GM-MSGID X-GM-THRID X-GM-LABELS BODYSTRUCTURE)",
    "UID FETCH 1:5 (UID BINARY[1])",
];

#[tokio::test]
async fn every_other_line_that_mentions_the_item_is_refused_and_fails_the_oracle() {
    for line in REFUSED {
        let fake = fake_with(layout(10, 20)).await;
        let mut raw = examined(&fake, false).await;
        let reply = raw.cmd("S1", line).await;
        let tagged = last(&reply);
        assert!(
            tagged.starts_with("S1 NO") || tagged.starts_with("S1 BAD"),
            "{line:?} was served: {tagged}"
        );
        assert!(
            reply
                .iter()
                .all(|l| !l.contains("BODYSTRUCTURE") || l.starts_with("S1 ")),
            "{line:?} got a structure back"
        );
        let log = fake.fetch_log();
        assert!(
            log.iter()
                .all(|r| !r.items_exact || r.kind != FetchKind::Structure),
            "{line:?}"
        );
        assert!(
            panics(|| fake.assert_read_only()),
            "the oracle accepted {line:?}"
        );
        fake.shutdown().await;
    }
}

#[tokio::test]
async fn a_window_of_100000_uids_is_the_largest() {
    let fake = fake_with(layout(30, 60)).await;
    let mut raw = examined(&fake, false).await;
    let (all, tagged) = fetch_structures(&mut raw, "S1", "1:100000").await;
    assert!(tagged.starts_with("S1 OK") && all.len() == 30, "{tagged}");
    fake.assert_read_only();
    let reply = raw.cmd("S2", &support::structure_line("1:100001")).await;
    assert!(!last(&reply).starts_with("S2 OK"));
    assert!(panics(|| fake.assert_read_only()));
    fake.shutdown().await;
}

#[tokio::test]
async fn the_oracle_for_body_bytes_allows_the_scan_headers_and_nothing_else() {
    let fake = fake_with(layout(40, 80)).await;
    let mut raw = examined(&fake, true).await;
    // The scan line, the changes line and the structure line: no body byte.
    let (_, tagged) = crate::common::uid_fetch(&mut raw, "H1", "1:79").await;
    assert!(tagged.starts_with("H1 OK"));
    let reply = raw.cmd("C1", &crate::common::changes_line("1:79", 1)).await;
    assert!(last(&reply).starts_with("C1 OK"));
    let (_, tagged) = fetch_structures(&mut raw, "S1", "1:79").await;
    assert!(tagged.starts_with("S1 OK"));
    fake.assert_read_only();
    fake.assert_no_body_bytes();
    assert!(
        SCAN_ITEMS.contains("BODY.PEEK[HEADER.FIELDS"),
        "the allowed line is the scan's"
    );
    fake.shutdown().await;

    for line in [
        "UID FETCH 1:5 (UID BODY.PEEK[HEADER])",
        "UID FETCH 1:5 (UID BODY.PEEK[1])",
        "UID FETCH 1:5 (UID BODY.PEEK[1.MIME])",
        "UID FETCH 1:5 (UID BODYSTRUCTURE BODY.PEEK[1])",
        "UID FETCH 1:5 (UID RFC822.HEADER)",
        "UID FETCH 1:5 (UID RFC822.TEXT)",
        "UID FETCH 1:5 (UID BINARY.PEEK[1])",
        "UID FETCH 1:5 (UID RFC822)",
        "FETCH 1 (BODY[])",
    ] {
        let fake = fake_with(layout(10, 20)).await;
        let mut raw = examined(&fake, false).await;
        let _ = raw.cmd("X1", line).await;
        assert!(
            panics(|| fake.assert_no_body_bytes()),
            "the oracle for body bytes accepted {line:?}"
        );
        fake.shutdown().await;
    }
}

#[tokio::test]
async fn the_digest_is_unchanged_by_a_pass_and_moved_by_a_mutation() {
    let fake = fake_with(layout(200, 300)).await;
    let before = fake.mailbox_digest(ALL_MAIL).expect("digest");
    let mut raw = examined(&fake, false).await;
    let (_, tagged) = fetch_structures(&mut raw, "S1", "1:299").await;
    assert!(tagged.starts_with("S1 OK"));
    fake.assert_mailbox_digest_unchanged(ALL_MAIL, before);
    let uid = fake.existing_uids(ALL_MAIL)[3];
    let structure_before = fake.message(ALL_MAIL, uid).unwrap().structure;
    fake.mutate(
        crate::common::ME,
        ALL_MAIL,
        &[Mutation::SetFlagged(uid, true)],
    )
    .expect("mutation");
    assert!(panics(
        || fake.assert_mailbox_digest_unchanged(ALL_MAIL, before)
    ));
    // A flag change never changes the structure, a delete leaves no response and an append gets one.
    let appended = fake
        .mutate(
            crate::common::ME,
            ALL_MAIL,
            &[Mutation::Delete(uid), Mutation::Append(3)],
        )
        .expect("mutation");
    assert_eq!(appended.appended, 3);
    let (responses, tagged) = fetch_structures(&mut raw, "S2", "1:*").await;
    assert!(
        tagged.starts_with("S2 BAD") || tagged.starts_with("S2 NO"),
        "{tagged}"
    );
    let top = fake.mailbox_counters(ALL_MAIL).unwrap().uid_next;
    let (responses2, tagged) = fetch_structures(&mut raw, "S3", &format!("1:{}", top - 1)).await;
    assert!(tagged.starts_with("S3 OK"));
    assert!(responses.is_empty());
    assert!(responses2.iter().all(|r| r.uid() != Some(uid)));
    assert_eq!(responses2.len(), 202);
    for r in &responses2 {
        let want = fake.message(ALL_MAIL, r.uid().unwrap()).unwrap();
        assert_eq!(r.value().as_deref(), Some(want.structure.as_slice()));
    }
    assert!(structure_before.len() > 40);
    fake.shutdown().await;
}

#[tokio::test]
async fn a_fast_mailbox_serves_the_pool_structure_of_the_slot() {
    let layout = layout(20_000, 20_001).gen_mode(GenMode::Fast);
    let fake = fake_with(layout).await;
    let mut raw = examined(&fake, false).await;
    let (a, _) = fetch_structures(&mut raw, "S1", "5:5").await;
    let (b, _) = fetch_structures(&mut raw, "S2", "8197:8197").await;
    assert_eq!(a.len(), 1);
    assert_eq!(
        a[0].value(),
        b[0].value(),
        "uid and uid + 8192 share a pool slot"
    );
    let truth = fake.message(ALL_MAIL, 8197).unwrap();
    assert_eq!(b[0].value().as_deref(), Some(truth.structure.as_slice()));
    fake.shutdown().await;
}

#[tokio::test]
async fn the_structure_mix_reaches_the_wire() {
    let mix = whosmailing_fake_imap::MessageMix {
        hostile_percent: 0,
        structure: StructureMix {
            attach_percent: 100,
            related_percent: 0,
            message_percent: 0,
            hostile_percent: 0,
        },
        ..whosmailing_fake_imap::MessageMix::default()
    };
    let fake: FakeGmail = fake_with(
        whosmailing_fake_imap::MessageLayout::new(300, 400)
            .seed(2)
            .mix(mix),
    )
    .await;
    let mut raw = examined(&fake, false).await;
    let (responses, _) = fetch_structures(&mut raw, "S1", "1:399").await;
    let with = responses
        .iter()
        .filter(|r| {
            r.value().is_some_and(|v| {
                support::find(&v, b"\"ATTACHMENT\"").is_some()
                    || support::find(&v, b"\"NAME\"").is_some()
                    || support::find(&v, b"\"name\"").is_some()
            })
        })
        .count();
    assert!(with > 250, "{with} of {}", responses.len());
    fake.shutdown().await;
}
