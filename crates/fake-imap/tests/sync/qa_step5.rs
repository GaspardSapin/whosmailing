//! QA step 5, fake-imap: the sync QA stands on this server, so the server itself is attacked first (spec 05
//! section 12). A model-based test applies random mutations and compares every answer of the fake with a tiny
//! independent model of Gmail's CONDSTORE (one modseq counter, one modseq per touched UID, ranks for the sequence
//! numbers); a seeded plan must give the same mailbox in two separate fake processes (the 1M bench relies on it)
//! and the exact share it asks for; the oracle must fail on every line that is not one of the two sync shapes.

use crate::common;

use std::collections::BTreeMap;

use common::{ALL_MAIL, ME, changes, examined, last, scan_fake, search_numbers, uid_search};
use whosmailing_fake_imap::{FakeGmail, MessageLayout, MessageMix, Mutation, MutationPlan};

fn layout(seed: u64) -> MessageLayout {
    MessageLayout::new(600, 1_000).seed(seed).mix(MessageMix {
        hostile_percent: 0,
        ..MessageMix::default()
    })
}

/// xorshift: the tests must not depend on a random crate.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// What the test knows about a message, read from the fake's own ground truth.
fn view(fake: &FakeGmail, uid: u32) -> Option<(Vec<&'static str>, Vec<String>)> {
    fake.message(ALL_MAIL, uid).map(|m| {
        let mut flags = m.flags.clone();
        flags.sort_unstable();
        let mut labels = m.labels.clone();
        labels.sort();
        (flags, labels)
    })
}

#[tokio::test]
async fn model_based_every_answer_matches_an_independent_modseq_model_after_random_mutations() {
    for seed in [3_u64, 99, 2_024] {
        let fake = scan_fake(layout(seed)).await;
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let h0 = fake
            .mailbox_counters(ALL_MAIL)
            .unwrap()
            .highest_modseq
            .expect("modseq");
        let mut counter = h0;
        // uid -> modseq of its last effective change (absent = untouched = at most h0).
        let mut modseq: BTreeMap<u32, u64> = BTreeMap::new();
        let mut raw = examined(&fake, true).await;
        let mut label_n = 0;
        for round in 0..10 {
            for _ in 0..6 {
                let uids = fake.existing_uids(ALL_MAIL);
                let uid = uids[rng.below(uids.len())];
                let before = view(&fake, uid);
                let op = match rng.below(7) {
                    0 => Mutation::MarkSeen(uid),
                    1 => Mutation::MarkUnseen(uid),
                    2 => Mutation::SetFlagged(uid, rng.below(2) == 0),
                    3 => {
                        label_n += 1;
                        Mutation::AddLabel(uid, format!("M{}", label_n % 5))
                    }
                    4 => Mutation::RemoveLabel(uid, format!("M{}", rng.below(5))),
                    5 => Mutation::Delete(uid),
                    _ => Mutation::Append(1 + rng.below(3) as u32),
                };
                let uid_before: Vec<u32> = uids.clone();
                // A label removal of a label the message lacks may be an error: skip those ops.
                if fake
                    .mutate(ME, ALL_MAIL, std::slice::from_ref(&op))
                    .is_err()
                {
                    continue;
                }
                match op {
                    Mutation::Delete(_) => {
                        modseq.remove(&uid);
                    }
                    Mutation::Append(_) => {
                        for u in fake.existing_uids(ALL_MAIL) {
                            if !uid_before.contains(&u) {
                                counter += 1;
                                modseq.insert(u, counter);
                            }
                        }
                    }
                    _ => {
                        if view(&fake, uid) != before {
                            counter += 1;
                            modseq.insert(uid, counter);
                        }
                    }
                }
            }
            let c = fake.mailbox_counters(ALL_MAIL).unwrap();
            let uids = fake.existing_uids(ALL_MAIL);
            assert_eq!(
                c.highest_modseq,
                Some(counter),
                "seed {seed} round {round}: HIGHESTMODSEQ"
            );
            assert_eq!(c.exists as usize, uids.len(), "EXISTS");
            assert!(uids.windows(2).all(|w| w[0] < w[1]), "ascending");
            assert!(
                c.uid_next > *uids.last().unwrap(),
                "UIDNEXT above every UID"
            );

            // SEARCH over the whole range equals the existing UIDs.
            let lines = uid_search(&mut raw, "S", 1, c.uid_next - 1).await;
            assert_eq!(
                search_numbers(&lines),
                uids,
                "seed {seed} round {round}: SEARCH"
            );
            assert!(last(&lines).starts_with("S OK"));

            // CHANGEDSINCE for several bases returns exactly the model's set, with the model's modseq and ranks.
            for since in [
                h0,
                h0 + 1,
                (h0 + counter) / 2 + 1,
                counter.max(2) - 1,
                counter,
            ] {
                let since = since.max(1);
                let (got, tagged) =
                    changes(&mut raw, "C", &format!("1:{}", c.uid_next - 1), since).await;
                assert!(tagged.starts_with("C OK"), "{tagged}");
                let want: Vec<(u32, u64)> = modseq
                    .iter()
                    .filter(|&(_, &m)| m > since)
                    .map(|(&u, &m)| (u, m))
                    .collect();
                let have: Vec<(u32, u64)> = got.iter().map(|g| (g.uid, g.modseq)).collect();
                assert_eq!(have, want, "seed {seed} round {round} since {since}");
                for g in &got {
                    let rank = uids.binary_search(&g.uid).expect("exists") as u32 + 1;
                    assert_eq!(g.seq, rank, "sequence number of {}", g.uid);
                    let truth = fake.message(ALL_MAIL, g.uid).unwrap();
                    let mut flags = g.flags.clone();
                    flags.sort();
                    let mut tf: Vec<String> = truth.flags.iter().map(|f| (*f).to_owned()).collect();
                    tf.sort();
                    assert_eq!(flags, tf, "flags of {}", g.uid);
                    let mut labels = g.labels.clone();
                    labels.sort();
                    let mut tl = truth.labels.clone();
                    tl.sort();
                    assert_eq!(labels, tl, "labels of {}", g.uid);
                }
            }
        }
        fake.assert_read_only();
        fake.shutdown().await;
    }
}

#[tokio::test]
async fn a_plan_is_deterministic_across_two_separate_fakes_and_asks_for_exact_shares() {
    let plan = MutationPlan {
        seed: 7,
        flag_bp: 1_000,
        label_bp: 500,
        delete_bp: 1_000,
        append: 37,
        new_uidvalidity: Some(4_242),
    };
    let make = || async {
        let fake = scan_fake(MessageLayout::new(1_000, 1_800).seed(5)).await;
        let report = fake.mutate_plan(ME, ALL_MAIL, &plan).unwrap();
        (fake, report)
    };
    let (a, ra) = make().await;
    let (b, rb) = make().await;
    assert_eq!(ra, rb, "same report");
    assert_eq!(a.existing_uids(ALL_MAIL), b.existing_uids(ALL_MAIL));
    assert_eq!(a.mailbox_digest(ALL_MAIL), b.mailbox_digest(ALL_MAIL));
    assert_eq!(a.mailbox_counters(ALL_MAIL), b.mailbox_counters(ALL_MAIL));
    // 1,000 messages: 10 % flagged, 5 % relabeled, 10 % deleted, exactly.
    assert_eq!(
        (ra.flagged, ra.relabeled, ra.deleted, ra.appended),
        (100, 50, 100, 37),
        "{ra:?}"
    );
    assert_eq!(a.mailbox_counters(ALL_MAIL).unwrap().uid_validity, 4_242);
    // A different seed picks other messages.
    let other = scan_fake(MessageLayout::new(1_000, 1_800).seed(5)).await;
    other
        .mutate_plan(ME, ALL_MAIL, &MutationPlan { seed: 8, ..plan })
        .unwrap();
    assert_ne!(a.mailbox_digest(ALL_MAIL), other.mailbox_digest(ALL_MAIL));
    for f in [a, b, other] {
        f.shutdown().await;
    }
}

#[tokio::test]
async fn the_three_shares_may_cover_the_whole_mailbox_and_never_more() {
    let fake = scan_fake(MessageLayout::new(400, 700).seed(9)).await;
    let r = fake
        .mutate_plan(
            ME,
            ALL_MAIL,
            &MutationPlan {
                seed: 1,
                flag_bp: 3_000,
                label_bp: 3_000,
                delete_bp: 4_000,
                append: 0,
                new_uidvalidity: None,
            },
        )
        .unwrap();
    assert_eq!(
        r.flagged + r.relabeled + r.deleted,
        400,
        "{r:?}: each message in at most one share"
    );
    assert_eq!(
        fake.mailbox_counters(ALL_MAIL).unwrap().exists,
        400 - r.deleted
    );
    // The text form refuses shares that sum to more than 10,000 (the struct form is a test tool and trusts its caller).
    let over: Result<MutationPlan, _> = "seed=1,flag_bp=5000,label_bp=5000,delete_bp=1".parse();
    assert!(over.is_err(), "10,001 bp is refused: {over:?}");
    let exact: Result<MutationPlan, _> = "seed=1,flag_bp=5000,label_bp=5000".parse();
    assert!(exact.is_ok());
    fake.shutdown().await;
}

#[tokio::test]
async fn deleting_everything_and_appending_to_an_empty_mailbox_keeps_every_answer_well_formed() {
    let fake = scan_fake(MessageLayout::new(60, 100).seed(2)).await;
    let all = fake.existing_uids(ALL_MAIL);
    let ops: Vec<Mutation> = all.iter().map(|&u| Mutation::Delete(u)).collect();
    fake.mutate(ME, ALL_MAIL, &ops).unwrap();
    let mut raw = examined(&fake, true).await;
    let next = fake.mailbox_counters(ALL_MAIL).unwrap().uid_next;
    assert_eq!(fake.mailbox_counters(ALL_MAIL).unwrap().exists, 0);
    let lines = uid_search(&mut raw, "S", 1, next.max(2) - 1).await;
    assert_eq!(lines[0], "* SEARCH");
    let h = fake
        .mailbox_counters(ALL_MAIL)
        .unwrap()
        .highest_modseq
        .unwrap();
    let (none, tagged) = changes(&mut raw, "C", "1:99", h.max(2) - 1).await;
    assert!(none.is_empty() && tagged.starts_with("C OK"), "{tagged}");
    fake.mutate(ME, ALL_MAIL, &[Mutation::Append(5)]).unwrap();
    let next = fake.mailbox_counters(ALL_MAIL).unwrap().uid_next;
    let lines = uid_search(&mut raw, "S2", 1, next - 1).await;
    assert_eq!(search_numbers(&lines).len(), 5);
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn the_oracle_fails_on_a_search_that_is_not_exactly_uid_lo_hi() {
    for bad in [
        "UID SEARCH ALL",
        "UID SEARCH UID 1:5 NOT SEEN",
        "UID SEARCH RETURN (ALL) UID 1:5",
        "UID SEARCH UID 1:20001",
        "UID SEARCH UID 5:1",
        "UID SEARCH CHARSET UTF-8 UID 1:5",
        "UID SEARCH UID 1:5 MODSEQ 3",
        "SEARCH UID 1:5",
        "UID SEARCH UID 1,2",
        "UID SEARCH UID 1:*",
    ] {
        let fake = scan_fake(layout(1)).await;
        let mut raw = examined(&fake, true).await;
        let _ = raw.cmd("B", bad).await;
        let failed =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fake.assert_read_only()))
                .is_err();
        assert!(failed, "{bad:?} must fail the read-only oracle");
        // Do not shut the fake down through the oracle again: dropping it stops it.
    }
}

#[tokio::test]
async fn the_oracle_fails_on_a_changes_fetch_that_deviates_by_one_token() {
    for bad in [
        "UID FETCH 1:5 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 0)",
        "UID FETCH 1:5 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 007)",
        "UID FETCH 1:5 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5 VANISHED)",
        "UID FETCH 1:5 (UID FLAGS X-GM-LABELS) (VANISHED)",
        "UID FETCH 1:5 (FLAGS) (CHANGEDSINCE 5)",
        "UID FETCH 1:5 (UID FLAGS X-GM-LABELS BODY[]) (CHANGEDSINCE 5)",
        "UID FETCH 1:5 (UID FLAGS X-GM-LABELS RFC822) (CHANGEDSINCE 5)",
        "UID FETCH 1:100001 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5)",
        "UID FETCH 1:5 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 9007199254740992)",
        "UID FETCH 1:5 (UID  FLAGS X-GM-LABELS) (CHANGEDSINCE 5)",
        "UID FETCH 1:5 (uid flags x-gm-labels) (changedsince 5)",
        "UID FETCH 1:5 (UID FLAGS X-GM-LABELS)  (CHANGEDSINCE 5)",
        "UID STORE 1 +FLAGS (\\Seen)",
        "UID FETCH 1 BODY[]",
        "UID FETCH 1 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5) (CHANGEDSINCE 6)",
    ] {
        let fake = scan_fake(layout(1)).await;
        let mut raw = examined(&fake, true).await;
        let _ = raw.cmd("B", bad).await;
        let failed =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fake.assert_read_only()))
                .is_err();
        assert!(failed, "{bad:?} must fail the read-only oracle");
    }
}

#[tokio::test]
async fn the_two_exact_sync_lines_pass_the_oracle_at_their_edges() {
    let fake = scan_fake(layout(1)).await;
    let mut raw = examined(&fake, true).await;
    let h = fake
        .mailbox_counters(ALL_MAIL)
        .unwrap()
        .highest_modseq
        .unwrap();
    for (tag, line) in [
        (
            "A",
            format!("UID FETCH 1:100000 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE {h})"),
        ),
        (
            "B",
            "UID FETCH 1:1 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 1)".to_owned(),
        ),
        (
            "C",
            "UID FETCH 1:1 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 9007199254740991)".to_owned(),
        ),
        ("D", "UID SEARCH UID 1:20000".to_owned()),
        ("E", "UID SEARCH UID 7:7".to_owned()),
    ] {
        let lines = raw.cmd(tag, &line).await;
        assert!(
            last(&lines).starts_with(&format!("{tag} OK")),
            "{line}: {lines:?}"
        );
    }
    fake.assert_read_only();
    fake.shutdown().await;
}
