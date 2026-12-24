//! Hostile structures are data, not errors (I26, D17): the row is scanned and empty, the window goes on.

use crate::rig::*;
use whosmailing_fake_imap::{Fault, StructurePoison};

#[tokio::test]
async fn unreadable_structures_are_recorded_empty_and_the_rest_equals_the_truth() {
    let env = base(300, 400, 31, 0).await;
    let d = digest(&env);
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let bad = [uids[5], uids[120], uids[299]];
    env.fake.set_faults(vec![
        Fault::PoisonStructureUid {
            uid: bad[0],
            kind: StructurePoison::Unbalanced,
        },
        Fault::PoisonStructureUid {
            uid: bad[1],
            kind: StructurePoison::Nil,
        },
        Fault::PoisonStructureUid {
            uid: bad[2],
            kind: StructurePoison::DeepNest { depth: 5_000 },
        },
    ]);
    let report = pass(&env, pass_opts()).await.expect("pass");
    let a = report.status.attachments.expect("status");
    // A structure that fails before its UID is known is skipped by the reader: that row stays unscanned and is
    // counted `absent` (spec 06 D10), the others are recorded unreadable.
    assert_eq!((a.oversized, a.windows_failed), (0, 0), "{a:?}");
    assert_eq!(a.unreadable + a.absent, 3, "{a:?}");
    assert!(a.unreadable >= 1 && a.complete);
    let model = reload(&env);
    let others: Vec<u32> = uids.iter().copied().filter(|u| !bad.contains(u)).collect();
    assert_scanned_equal_truth(&env, &model, &others);
    assert_eq!(counts(&env).1, 300 - a.absent);
    env.fake.set_faults(Vec::new());
    finish(env, d).await;
}

#[tokio::test]
async fn the_default_hostile_mix_never_fails_a_window() {
    let env = base(500, 700, 32, 20).await;
    let d = digest(&env);
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let report = pass(&env, pass_opts()).await.expect("pass");
    let a = report.status.attachments.expect("status");
    let unreadable_truth = uids
        .iter()
        .filter(|&&u| {
            env.fake
                .message(FAKE_ALL_MAIL, u)
                .unwrap()
                .expected_unreadable
        })
        .count() as u64;
    assert!(unreadable_truth > 0, "the mix holds hostile structures");
    // Every hostile structure is either recorded unreadable or skipped by the reader (UID unknown): absent.
    assert_eq!(a.unreadable + a.absent, unreadable_truth, "{a:?}");
    assert_eq!(a.windows_failed, 0);
    assert!(a.complete, "absent rows do not make a run incomplete");
    let model = reload(&env);
    let readable: Vec<u32> = uids
        .iter()
        .copied()
        .filter(|&u| {
            let m = env.fake.message(FAKE_ALL_MAIL, u).unwrap();
            !m.expected_unreadable
        })
        .collect();
    assert_scanned_equal_truth(&env, &model, &readable);
    finish(env, d).await;
}
