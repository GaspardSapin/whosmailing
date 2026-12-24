//! The mutation overlay of the fake (spec 05 section 12, D19): what each mutation does to the messages, the
//! counters and the modseq, that a failed batch leaves no trace, that a seeded plan is deterministic, and the
//! ground-truth helpers the sync tests read.

use crate::common;

use std::collections::BTreeSet;

use common::{ALL_MAIL, ME, scan_fake, scan_fake_with};
use whosmailing_fake_imap::{
    FakeError, FakeGmail, GeneratedMessage, MessageLayout, MessageMix, Mutation, MutationPlan,
    generate_with,
};

const SEED: u64 = 11;
/// `10 * exists + 1`: the `HIGHESTMODSEQ` of a fresh layout of 1,000 messages.
const BASE_HIGHEST: u64 = 10_001;

fn mix() -> MessageMix {
    MessageMix {
        hostile_percent: 0,
        ..MessageMix::default()
    }
}

fn layout() -> MessageLayout {
    MessageLayout::new(1000, 1600).seed(SEED).mix(mix())
}

/// The first message that satisfies `pred`.
fn find(fake: &FakeGmail, pred: impl Fn(&GeneratedMessage) -> bool) -> u32 {
    fake.messages(ALL_MAIL)
        .into_iter()
        .find(|m| pred(m))
        .map(|m| m.uid)
        .expect("a message of that kind")
}

fn generated(uid: u32) -> GeneratedMessage {
    generate_with(SEED, ALL_MAIL, &mix(), uid)
}

#[tokio::test]
async fn a_fresh_mailbox_reports_its_layout_and_the_generated_messages() {
    let fake = scan_fake(layout()).await;
    let counters = fake.mailbox_counters(ALL_MAIL).expect("counters");
    assert_eq!(
        (counters.exists, counters.uid_next, counters.highest_modseq),
        (1000, 1600, Some(BASE_HIGHEST))
    );
    assert!(
        counters.uid_validity > 0,
        "the UIDVALIDITY of the mailbox set"
    );
    let all = fake.messages(ALL_MAIL);
    assert_eq!(all.len(), 1000);
    assert!(all.windows(2).all(|w| w[0].uid < w[1].uid));
    assert!(all.iter().all(|m| *m == generated(m.uid)));
    assert_eq!(
        all.iter().map(|m| m.uid).collect::<Vec<_>>(),
        fake.existing_uids(ALL_MAIL)
    );
    let changes = fake.mailbox_changes(ALL_MAIL).expect("changes");
    assert!(
        changes.touched.is_empty() && changes.appended.is_empty() && changes.deleted.is_empty()
    );
    assert_eq!(changes.uid_validity, None);
    fake.shutdown().await;
}

#[tokio::test]
async fn read_state_and_stars_change_the_message_and_move_the_modseq_once_each() {
    let fake = scan_fake(layout()).await;
    let digest = fake.mailbox_digest(ALL_MAIL).expect("digest");
    let unread = find(&fake, |m| m.is_unread());
    let plain = find(&fake, |m| {
        !m.is_unread() && !m.flags.contains(&"\\Flagged") && !m.is_sent()
    });
    let report = fake
        .mutate(
            ME,
            ALL_MAIL,
            &[
                Mutation::MarkSeen(unread),
                Mutation::SetFlagged(plain, true),
            ],
        )
        .expect("applied");
    assert_eq!((report.flagged, report.relabeled), (2, 0));
    assert_eq!(report.highest_modseq, BASE_HIGHEST + 2);
    let read = fake.message(ALL_MAIL, unread).expect("exists");
    assert!(!read.is_unread());
    assert_eq!(read.flags.first(), Some(&"\\Seen"), "canonical flag order");
    let starred = fake.message(ALL_MAIL, plain).expect("exists");
    assert!(starred.flags.contains(&"\\Flagged"));
    assert!(starred.labels.iter().any(|l| l == "\\Starred"));
    assert_eq!(
        starred.size,
        generated(plain).size,
        "only flags and labels move"
    );
    assert_eq!(starred.header, generated(plain).header);
    assert_ne!(fake.mailbox_digest(ALL_MAIL), Some(digest));
    let touched = fake.mailbox_changes(ALL_MAIL).expect("changes").touched;
    assert_eq!(touched, {
        let mut both = vec![unread, plain];
        both.sort_unstable();
        both
    });

    // Back to where it was: the content returns, the modseq does not.
    let back = fake
        .mutate(
            ME,
            ALL_MAIL,
            &[
                Mutation::MarkUnseen(unread),
                Mutation::SetFlagged(plain, false),
            ],
        )
        .expect("applied");
    assert_eq!(back.highest_modseq, BASE_HIGHEST + 4);
    assert_eq!(fake.mailbox_digest(ALL_MAIL), Some(digest));
    assert_eq!(fake.message(ALL_MAIL, unread), Some(generated(unread)));
    assert_eq!(fake.message(ALL_MAIL, plain), Some(generated(plain)));
    fake.shutdown().await;
}

#[tokio::test]
async fn a_change_that_changes_nothing_moves_nothing() {
    let fake = scan_fake(layout()).await;
    let digest = fake.mailbox_digest(ALL_MAIL).expect("digest");
    let seen = find(&fake, |m| !m.is_unread() && !m.flags.contains(&"\\Flagged"));
    let unread = find(&fake, |m| m.is_unread());
    let user_label = fake
        .messages(ALL_MAIL)
        .into_iter()
        .find_map(|m| {
            m.labels
                .iter()
                .find(|l| !l.starts_with('\\'))
                .map(|l| (m.uid, l.clone()))
        })
        .expect("a message with a user label");
    let report = fake
        .mutate(
            ME,
            ALL_MAIL,
            &[
                Mutation::MarkSeen(seen),
                Mutation::MarkUnseen(unread),
                Mutation::SetFlagged(seen, false),
                Mutation::AddLabel(user_label.0, user_label.1.clone()),
                Mutation::RemoveLabel(seen, "No Such Label".to_owned()),
            ],
        )
        .expect("applied");
    assert_eq!(
        (report.flagged, report.relabeled, report.highest_modseq),
        (0, 0, BASE_HIGHEST)
    );
    assert_eq!(fake.mailbox_digest(ALL_MAIL), Some(digest));
    fake.assert_mailbox_digest_unchanged(ALL_MAIL, digest);
    assert!(
        fake.mailbox_changes(ALL_MAIL)
            .expect("changes")
            .touched
            .is_empty()
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn labels_come_and_go_and_a_restored_label_leaves_the_message_as_generated() {
    let fake = scan_fake(layout()).await;
    let (uid, user_label) = fake
        .messages(ALL_MAIL)
        .into_iter()
        .find_map(|m| {
            m.labels
                .iter()
                .find(|l| !l.starts_with('\\'))
                .map(|l| (m.uid, l.clone()))
        })
        .expect("a message with a user label");
    let base = generated(uid);
    let report = fake
        .mutate(
            ME,
            ALL_MAIL,
            &[
                Mutation::AddLabel(uid, "Plan A".to_owned()),
                Mutation::AddLabel(uid, "Plan A".to_owned()),
                Mutation::RemoveLabel(uid, user_label.clone()),
                Mutation::AddLabel(uid, "\\Important".to_owned()),
            ],
        )
        .expect("applied");
    assert_eq!(report.relabeled, 3, "the second AddLabel changed nothing");
    assert_eq!(report.highest_modseq, BASE_HIGHEST + 3);
    let now = fake.message(ALL_MAIL, uid).expect("exists");
    assert!(now.labels.iter().any(|l| l == "Plan A"));
    assert!(now.labels.iter().any(|l| l == "\\Important"));
    assert!(!now.labels.contains(&user_label));
    assert_eq!(now.flags, base.flags);

    fake.mutate(
        ME,
        ALL_MAIL,
        &[
            Mutation::AddLabel(uid, user_label),
            Mutation::RemoveLabel(uid, "Plan A".to_owned()),
            Mutation::RemoveLabel(uid, "\\Important".to_owned()),
        ],
    )
    .expect("applied");
    let restored = fake.message(ALL_MAIL, uid).expect("exists");
    let mut want = base.labels.clone();
    want.retain(|l| l != "\\Important");
    let mut have = restored.labels.clone();
    have.sort();
    want.sort();
    assert_eq!(
        have, want,
        "the same label set (an \\Important the base had stays removed)"
    );
    for bad in [String::new(), "x".repeat(513)] {
        assert_eq!(
            fake.mutate(ME, ALL_MAIL, &[Mutation::AddLabel(uid, bad)]),
            Err(FakeError::InvalidLabel)
        );
    }
    fake.shutdown().await;
}

#[tokio::test]
async fn a_delete_shifts_the_sequence_numbers_and_leaves_the_modseq_alone_by_default() {
    let fake = scan_fake(layout()).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let (victim, next) = (uids[300], uids[301]);
    let scan = fake.scan_mailbox(ALL_MAIL).expect("layout");
    assert_eq!(scan.uids().seq(next), Some(302));
    let report = fake
        .mutate(ME, ALL_MAIL, &[Mutation::Delete(victim)])
        .expect("applied");
    assert_eq!(
        (report.deleted, report.highest_modseq),
        (1, BASE_HIGHEST),
        "an expunge does not move HIGHESTMODSEQ (the count gate exists for it)"
    );
    assert_eq!(fake.message(ALL_MAIL, victim), None);
    assert_eq!(scan.uids().seq(next), Some(301));
    assert_eq!(scan.exists(), 999);
    let counters = fake.mailbox_counters(ALL_MAIL).expect("counters");
    assert_eq!(
        (counters.exists, counters.uid_next, counters.highest_modseq),
        (999, 1600, Some(BASE_HIGHEST)),
        "UIDNEXT never goes down"
    );
    assert_eq!(
        fake.mailbox_changes(ALL_MAIL).expect("changes").deleted,
        vec![victim]
    );
    assert_eq!(
        fake.mutate(ME, ALL_MAIL, &[Mutation::Delete(victim)]),
        Err(FakeError::UnknownUid(victim)),
        "a UID is never reused"
    );
    assert_eq!(
        fake.mutate(ME, ALL_MAIL, &[Mutation::MarkSeen(victim)]),
        Err(FakeError::UnknownUid(victim))
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn a_delete_moves_the_modseq_when_the_switch_is_on() {
    let fake = scan_fake_with(layout(), true).await;
    let victim = fake.existing_uids(ALL_MAIL)[10];
    let report = fake
        .mutate(ME, ALL_MAIL, &[Mutation::Delete(victim)])
        .expect("applied");
    assert_eq!(report.highest_modseq, BASE_HIGHEST + 1);
    fake.shutdown().await;
}

#[tokio::test]
async fn appended_messages_continue_from_uidnext_sparsely_and_deterministically() {
    let a = scan_fake(layout()).await;
    let b = scan_fake(layout()).await;
    let report = a
        .mutate(ME, ALL_MAIL, &[Mutation::Append(40)])
        .expect("applied");
    b.mutate(ME, ALL_MAIL, &[Mutation::Append(25), Mutation::Append(15)])
        .expect("applied");
    assert_eq!(
        (report.appended, report.highest_modseq),
        (40, BASE_HIGHEST + 40)
    );
    let appended = a.mailbox_changes(ALL_MAIL).expect("changes").appended;
    assert_eq!(appended.len(), 40);
    assert!(appended[0] >= 1600 && appended.windows(2).all(|w| w[0] < w[1]));
    assert!(
        appended.windows(2).any(|w| w[1] - w[0] == 2),
        "gaps, like a real account"
    );
    assert!(appended.windows(2).all(|w| w[1] - w[0] <= 2));
    assert_eq!(
        appended,
        b.mailbox_changes(ALL_MAIL).expect("changes").appended,
        "the same UIDs however the appends are batched"
    );
    let counters = a.mailbox_counters(ALL_MAIL).expect("counters");
    assert_eq!(counters.exists, 1040);
    assert_eq!(counters.uid_next, appended[39] + 1);
    for uid in &appended {
        assert_eq!(a.message(ALL_MAIL, *uid), Some(generated(*uid)));
    }
    assert_eq!(a.mailbox_digest(ALL_MAIL), b.mailbox_digest(ALL_MAIL));

    // An appended message deleted again is gone without a trace of a delete.
    a.mutate(ME, ALL_MAIL, &[Mutation::Delete(appended[3])])
        .expect("applied");
    let changes = a.mailbox_changes(ALL_MAIL).expect("changes");
    assert_eq!(changes.appended.len(), 39);
    assert!(changes.deleted.is_empty());
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test]
async fn uidvalidity_and_highest_modseq_can_be_set_and_later_changes_count_up_from_them() {
    let fake = scan_fake(layout()).await;
    let report = fake
        .mutate(
            ME,
            ALL_MAIL,
            &[Mutation::NewUidValidity(77), Mutation::SetHighestModseq(5)],
        )
        .expect("applied");
    assert_eq!(report.highest_modseq, 5);
    let counters = fake.mailbox_counters(ALL_MAIL).expect("counters");
    assert_eq!(
        (counters.uid_validity, counters.highest_modseq),
        (77, Some(5))
    );
    let unread = find(&fake, |m| m.is_unread());
    let report = fake
        .mutate(ME, ALL_MAIL, &[Mutation::MarkSeen(unread)])
        .expect("applied");
    assert_eq!(report.highest_modseq, 6);
    assert_eq!(
        fake.mailbox_changes(ALL_MAIL)
            .expect("changes")
            .uid_validity,
        Some(77)
    );
    for bad in [Mutation::NewUidValidity(0), Mutation::SetHighestModseq(0)] {
        assert_eq!(
            fake.mutate(ME, ALL_MAIL, &[bad]),
            Err(FakeError::InvalidCounter)
        );
    }
    fake.shutdown().await;
}

#[tokio::test]
async fn a_failed_batch_changes_nothing() {
    let fake = scan_fake(layout()).await;
    let digest = fake.mailbox_digest(ALL_MAIL).expect("digest");
    let before = fake.mailbox_counters(ALL_MAIL).expect("counters");
    let unread = find(&fake, |m| m.is_unread());
    let victim = fake.existing_uids(ALL_MAIL)[5];
    let result = fake.mutate(
        ME,
        ALL_MAIL,
        &[
            Mutation::MarkSeen(unread),
            Mutation::Delete(victim),
            Mutation::Append(3),
            Mutation::NewUidValidity(9),
            Mutation::Delete(9_999_999),
        ],
    );
    assert_eq!(result, Err(FakeError::UnknownUid(9_999_999)));
    assert_eq!(fake.mailbox_digest(ALL_MAIL), Some(digest));
    assert_eq!(fake.mailbox_counters(ALL_MAIL), Some(before));
    let changes = fake.mailbox_changes(ALL_MAIL).expect("changes");
    assert!(
        changes.touched.is_empty() && changes.deleted.is_empty() && changes.appended.is_empty()
    );
    assert_eq!(
        fake.mutate(ME, ALL_MAIL, &[]).map(|r| r.highest_modseq),
        Ok(BASE_HIGHEST)
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn the_lookup_errors_are_distinct() {
    let fake = scan_fake(layout()).await;
    let op = [Mutation::NewUidValidity(2)];
    assert_eq!(
        fake.mutate("nobody@gmail.com", ALL_MAIL, &op),
        Err(FakeError::UnknownAccount)
    );
    assert_eq!(
        fake.mutate(ME, "No Such Box", &op),
        Err(FakeError::UnknownMailbox)
    );
    assert_eq!(fake.mutate(ME, "INBOX", &op), Err(FakeError::NoScanLayout));
    assert!(
        fake.mutate("A@GMAIL.COM", ALL_MAIL, &op).is_ok(),
        "the address is case-insensitive"
    );
    assert!(fake.mailbox_counters("INBOX").is_none());
    assert!(fake.messages("INBOX").is_empty());
    assert!(fake.mailbox_changes("INBOX").is_none());
    fake.shutdown().await;
}

fn plan() -> MutationPlan {
    MutationPlan {
        seed: 5,
        flag_bp: 100,
        label_bp: 50,
        delete_bp: 20,
        append: 7,
        new_uidvalidity: Some(9),
    }
}

#[tokio::test]
async fn a_plan_changes_the_asked_shares_and_the_same_plan_gives_the_same_mailbox() {
    let big = || MessageLayout::new(2000, 3000).seed(SEED).mix(mix());
    let a = scan_fake(big()).await;
    let b = scan_fake(big()).await;
    let other = scan_fake(big()).await;
    let report = a.mutate_plan(ME, ALL_MAIL, &plan()).expect("applied");
    b.mutate_plan(ME, ALL_MAIL, &plan()).expect("applied");
    other
        .mutate_plan(ME, ALL_MAIL, &MutationPlan { seed: 6, ..plan() })
        .expect("applied");
    // 2,000 messages: 1 % = 20 read-state changes, 0.5 % = 10 labels, 0.2 % = 4 deletes.
    assert_eq!(
        (
            report.flagged,
            report.relabeled,
            report.deleted,
            report.appended
        ),
        (20, 10, 4, 7)
    );
    assert_eq!(report.highest_modseq, 20_001 + 20 + 10 + 7);
    let changes = a.mailbox_changes(ALL_MAIL).expect("changes");
    assert_eq!(changes.touched.len(), 30, "the shares are disjoint");
    assert_eq!(changes.deleted.len(), 4);
    assert_eq!(changes.appended.len(), 7);
    assert_eq!(changes.uid_validity, Some(9));
    let touched: BTreeSet<u32> = changes.touched.iter().copied().collect();
    assert!(changes.deleted.iter().all(|u| !touched.contains(u)));
    let counters = a.mailbox_counters(ALL_MAIL).expect("counters");
    assert_eq!((counters.exists, counters.uid_validity), (2000 - 4 + 7, 9));
    assert_eq!(
        a.mailbox_changes(ALL_MAIL),
        b.mailbox_changes(ALL_MAIL),
        "deterministic by seed"
    );
    assert_eq!(a.mailbox_digest(ALL_MAIL), b.mailbox_digest(ALL_MAIL));
    assert_ne!(
        a.mailbox_changes(ALL_MAIL).map(|c| c.touched),
        other.mailbox_changes(ALL_MAIL).map(|c| c.touched),
        "another seed, other messages"
    );
    let labeled = a
        .messages(ALL_MAIL)
        .into_iter()
        .filter(|m| m.labels.iter().any(|l| l.starts_with("Plan ")))
        .count();
    assert_eq!(labeled, 10);
    a.shutdown().await;
    b.shutdown().await;
    other.shutdown().await;
}

#[test]
fn the_text_form_of_a_plan_parses_and_refuses_what_it_cannot_read() {
    let parsed: MutationPlan =
        "seed=7, flag_bp=100,label_bp=5,delete_bp=100,append=10000,uidvalidity=3"
            .parse()
            .expect("parses");
    assert_eq!(
        parsed,
        MutationPlan {
            seed: 7,
            flag_bp: 100,
            label_bp: 5,
            delete_bp: 100,
            append: 10_000,
            new_uidvalidity: Some(3),
        }
    );
    assert_eq!(
        "append=5"
            .parse::<MutationPlan>()
            .map(|p| (p.seed, p.flag_bp, p.append)),
        Ok((0, 0, 5))
    );
    for bad in [
        "",
        " ",
        "seed",
        "seed=",
        "seed=-1",
        "flag_bp=65536",
        "flag_bp=6000,label_bp=5000",
        "colour=red",
        "seed=1,seed=1",
        "uidvalidity=0",
        "append=4294967296",
    ] {
        assert!(
            matches!(bad.parse::<MutationPlan>(), Err(FakeError::InvalidPlan(_))),
            "{bad:?}"
        );
    }
}
