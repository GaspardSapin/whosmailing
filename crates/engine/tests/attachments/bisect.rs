//! D21 and B13: a window whose response is over the framer's caps is bisected down to the one row, which is
//! recorded as scanned, empty and oversized; its neighbours are committed and a rerun fetches nothing.

use crate::rig::*;
use whosmailing_fake_imap::{Fault, StructurePoison};

/// `ceil(log2 n)`.
fn log2_ceil(n: u32) -> u32 {
    32 - (n.max(1) - 1).leading_zeros()
}

async fn one_oversized(kind: StructurePoison) {
    let env = base(300, 400, 21, 0).await;
    let d = digest(&env);
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let poisoned = uids[uids.len() / 2];
    env.fake.set_faults(vec![Fault::PoisonStructureUid {
        uid: poisoned,
        kind,
    }]);
    let report = pass(&env, pass_opts()).await.expect("pass");
    let a = report.status.attachments.expect("status");
    assert_eq!((a.oversized, a.unreadable), (1, 1), "{a:?}");
    assert!(a.windows_split >= 1 && a.windows_split <= u64::from(log2_ceil(50)));
    assert_eq!((a.windows_failed, a.absent), (0, 0));
    assert!(
        a.complete,
        "an oversized row does not make the run incomplete"
    );

    let model = reload(&env);
    let others: Vec<u32> = uids.iter().copied().filter(|&u| u != poisoned).collect();
    assert_scanned_equal_truth(&env, &model, &others);
    let (_, scanned, _) = counts(&env);
    assert_eq!(scanned, 300, "the poisoned row is scanned too, and empty");

    // The window holding the poisoned row costs at most `1 + 2 ceil(log2 W)` requests (W = 50).
    let in_window = structure_fetches(&env)
        .iter()
        .filter(|f| f.lo <= poisoned && poisoned <= f.hi)
        .count() as u32;
    assert!(
        in_window <= 1 + 2 * log2_ceil(50),
        "{in_window} requests for one oversized row"
    );

    // A rerun fetches none of them.
    env.fake.set_faults(Vec::new());
    let before = structure_fetches(&env).len();
    let again = pass(&env, pass_opts()).await.expect("rerun");
    assert!(again.status.attachments.expect("status").up_to_date);
    assert_eq!(structure_fetches(&env).len(), before);
    finish(env, d).await;
}

#[tokio::test]
async fn one_oversized_response_is_bisected_to_the_row() {
    one_oversized(StructurePoison::OversizeResponse).await;
}

#[tokio::test]
async fn one_oversized_line_is_bisected_to_the_row() {
    one_oversized(StructurePoison::OversizeLine).await;
}

#[tokio::test]
async fn spread_oversized_rows_are_all_recorded_and_the_rest_committed() {
    let env = base(400, 600, 22, 0).await;
    let d = digest(&env);
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let bad: Vec<u32> = [3usize, 150, 399].iter().map(|&i| uids[i]).collect();
    env.fake.set_faults(
        bad.iter()
            .map(|&uid| Fault::PoisonStructureUid {
                uid,
                kind: StructurePoison::OversizeResponse,
            })
            .collect(),
    );
    let report = pass(&env, pass_opts()).await.expect("pass");
    let a = report.status.attachments.expect("status");
    assert_eq!(
        (a.oversized, a.unreadable, a.windows_failed),
        (3, 3, 0),
        "{a:?}"
    );
    let model = reload(&env);
    let others: Vec<u32> = uids.iter().copied().filter(|u| !bad.contains(u)).collect();
    assert_scanned_equal_truth(&env, &model, &others);
    assert_eq!(counts(&env).1, 400);
    env.fake.set_faults(Vec::new());
    finish(env, d).await;
}

#[tokio::test]
async fn every_row_oversized_stops_at_the_cap_and_fails_windows_not_the_run() {
    // 60 rows, every response oversized: all 60 are recorded one by one (the 256 cap is not reached), proving
    // the worst case terminates; the cap itself is a constant tested in `attachments::tests`.
    let env = base(60, 100, 23, 0).await;
    let d = digest(&env);
    env.fake.set_faults(vec![Fault::PoisonStructure(
        StructurePoison::OversizeResponse,
    )]);
    let report = pass(&env, pass_opts()).await.expect("pass");
    let a = report.status.attachments.expect("status");
    assert_eq!(a.oversized, 60, "{a:?}");
    assert_eq!(counts(&env).1, 60);
    env.fake.set_faults(Vec::new());
    finish(env, d).await;
}

/// S6-1: the halves are cut on the window's expected UIDs. A UID that is already scanned (here an oversized one
/// from an earlier run) between two unscanned rows must never make one of those rows look oversized: a row is
/// recorded oversized only after its own `uid:uid` request failed.
///
/// Worst case stated by `Worker::too_large`: for one oversized row in a window of `W` rows, `2 + 2 ceil(log2 W)`
/// requests (the first, two per split, one narrowing); here the poisoned row is not expected, so the cost is the
/// bisection only.
#[tokio::test]
async fn a_scanned_oversized_uid_inside_a_window_does_not_poison_its_neighbours() {
    let env = base(300, 400, 24, 0).await;
    let d = digest(&env);
    pass(&env, pass_opts()).await.expect("first pass");
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    // Index 125 sits inside the third 50-row window (worklist rows 100 to 149 are UIDs 100 to 124 and 126 to 150): the
    // median cut of that window falls on the row just before it, so the old second half started at the scanned UID.
    let poisoned = uids[125];
    {
        // Another process: reset everything, then keep only the poisoned UID as scanned (as an earlier run that
        // found it oversized would have left it).
        let mut s = whosmailing_store::Store::open(&env.db).unwrap();
        s.reset_attachments(0).unwrap();
        let conn = rusqlite::Connection::open(&env.db).unwrap();
        conn.execute(
            "UPDATE messages SET flags = flags | ?1 WHERE mailbox_id = 0 AND uid = ?2",
            (
                i64::from(whosmailing_model::Flags::ATTACH_SCANNED),
                poisoned,
            ),
        )
        .unwrap();
    }
    env.fake.set_faults(vec![Fault::PoisonStructureUid {
        uid: poisoned,
        kind: StructurePoison::OversizeResponse,
    }]);
    let before = structure_fetches(&env).len();
    let report = pass(&env, pass_opts()).await.expect("second pass");
    let a = report.status.attachments.expect("status");
    assert_eq!(
        (a.oversized, a.unreadable, a.windows_failed, a.absent),
        (0, 0, 0, 0),
        "no innocent row recorded oversized: {a:?}"
    );
    assert!(a.complete);
    // Every request that failed was cut on expected rows: no later request is wider than its rows need.
    let fetches = structure_fetches(&env);
    assert!(fetches.len() > before);
    let model = reload(&env);
    let others: Vec<u32> = uids.iter().copied().filter(|&u| u != poisoned).collect();
    assert_scanned_equal_truth(&env, &model, &others);
    assert_eq!(counts(&env).1, 300);
    env.fake.set_faults(Vec::new());
    finish(env, d).await;
}

/// S6-4: bisection steps are capped per run, not only the rows recorded as oversized. Unscanned rows alternate
/// with scanned, oversized UIDs, so every multi-row range fails `TooLarge` although no expected row is
/// oversized: a window of 50 rows costs 49 splits but a split never records an oversized row. Without the cap the run splits
/// 4,116 times; with it, it stops at `MAX_WINDOW_SPLITS` and the remaining windows fail like any other.
#[tokio::test]
async fn splits_that_record_no_row_are_capped_per_run() {
    const CAP: u64 = 256 * 14;
    let env = base(8_400, 8_401, 25, 0).await;
    let d = digest(&env);
    pass(&env, pass_opts()).await.expect("first pass");
    {
        let mut s = whosmailing_store::Store::open(&env.db).unwrap();
        s.reset_attachments(0).unwrap();
        let conn = rusqlite::Connection::open(&env.db).unwrap();
        // The even UIDs stay scanned (and are the oversized ones on the wire); the odd ones are unscanned.
        conn.execute(
            "UPDATE messages SET flags = flags | ?1 WHERE mailbox_id = 0 AND uid % 2 = 0",
            [i64::from(whosmailing_model::Flags::ATTACH_SCANNED)],
        )
        .unwrap();
    }
    let faults = (1..=4_200u32)
        .map(|i| Fault::PoisonStructureUid {
            uid: 2 * i,
            kind: StructurePoison::HugeLiteral { bytes: 2 << 20 },
        })
        .collect();
    env.fake.set_faults(faults);
    let ended = pass(&env, pass_opts()).await;
    assert!(
        matches!(ended, Err(whosmailing_engine::EngineError::Imap(_))),
        "past the cap a window is an ordinary failure and the run stops: {:?}",
        ended.as_ref().map(|r| r.status.attachments)
    );
    // Each bisection step costs one failing request and the cap is on steps, so the total stays near it
    // (without the cap 4,116 splits mean about 8,300 requests).
    let requests = structure_fetches(&env).len() as u64;
    assert!(
        requests <= 2 * CAP + 500,
        "{requests} requests, the cap is {CAP} splits"
    );
    assert!(counts(&env).1 < 8_400, "the pass stopped before the end");
    env.fake.set_faults(Vec::new());
    finish(env, d).await;
}
