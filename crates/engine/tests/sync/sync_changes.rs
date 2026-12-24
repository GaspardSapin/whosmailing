//! Stage 2 (spec 05 section 7.4): read states and labels. Only the server bits and the label set change, a
//! change of a message the database does not hold is ignored, windows are walked in order.

use crate::rig::*;
use whosmailing_fake_imap::{FetchKind, Mutation, MutationPlan};
use whosmailing_model::Flags;

#[tokio::test]
async fn labels_are_added_removed_and_important_follows_the_label() {
    let (env, _) = base(2_000, 3_000, 21).await;
    // Messages that are not already important, so that adding the label is a real change.
    let uids: Vec<u32> = pick(&env, false, 60)
        .into_iter()
        .filter(|&u| {
            env.fake.message(FAKE_ALL_MAIL, u).is_some_and(|m| {
                !m.labels
                    .iter()
                    .any(|l| l == "\\Important" || l == "\\Inbox")
            })
        })
        .take(6)
        .collect();
    assert!(uids.len() >= 3);
    let with_label = env
        .fake
        .existing_uids(FAKE_ALL_MAIL)
        .into_iter()
        .find(|&u| {
            env.fake
                .message(FAKE_ALL_MAIL, u)
                .is_some_and(|m| m.labels.iter().any(|l| l == "\\Inbox"))
        })
        .expect("an inboxed message");
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &[
                Mutation::AddLabel(uids[0], "Receipts".to_owned()),
                Mutation::AddLabel(uids[1], "\\Important".to_owned()),
                Mutation::AddLabel(uids[2], "Receipts".to_owned()),
                Mutation::RemoveLabel(uids[2], "Receipts".to_owned()),
                Mutation::RemoveLabel(with_label, "\\Inbox".to_owned()),
            ],
        )
        .unwrap();
    let report = sync(&env).await.expect("sync");
    let s = report.status.sync.expect("counters");
    assert!(s.complete);
    assert_eq!(
        s.updated, 3,
        "uids[2] ended where it began and is not a change"
    );
    assert_db_equals_fake(&env);
    let model = reload(&env);
    let row = model.find_row(0, uids[1]).expect("row");
    assert_ne!(model.columns().flags()[row as usize] & Flags::IMPORTANT, 0);
    env.finish().await;
}

#[tokio::test]
async fn a_changed_message_the_database_does_not_hold_is_ignored_then_recovered() {
    let (env, _) = base(1_200, 2_000, 22).await;
    let unread = pick(&env, true, 2);
    // Another tool lost two rows; the server then changes one of them.
    lose_rows(&env, &unread);
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::MarkSeen(unread[0])])
        .unwrap();
    let report = sync(&env).await.expect("sync");
    let s = report.status.sync.expect("counters");
    assert_eq!(s.updated, 0, "an update never creates a row (I18)");
    assert_eq!(s.recovered, 2, "the count gate found both and fetched them");
    assert!(s.complete);
    assert_db_equals_fake(&env);
    env.finish().await;
}

#[tokio::test]
async fn a_sent_mismatch_is_counted_and_never_applied() {
    let (env, _) = base(1_000, 1_600, 23).await;
    let victim = pick(&env, false, 1)[0];
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &[Mutation::AddLabel(victim, "\\Sent".to_owned())],
        )
        .unwrap();
    let report = sync(&env).await.expect("sync");
    let s = report.status.sync.expect("counters");
    assert_eq!(s.changes_skipped, 1, "{s:?}");
    assert_eq!(s.updated, 0, "nothing else changed on that row");
    let model = reload(&env);
    let row = model.find_row(0, victim).expect("row");
    assert_eq!(
        model.columns().flags()[row as usize] & Flags::SENT,
        0,
        "SENT is never applied"
    );
    env.finish().await;
}

#[tokio::test]
async fn many_changes_across_many_windows() {
    let (env, _) = base(4_000, 6_000, 24).await;
    let plan = MutationPlan {
        seed: 5,
        flag_bp: 2_500,
        label_bp: 1_500,
        ..MutationPlan::default()
    };
    let report = env.fake.mutate_plan(EMAIL, FAKE_ALL_MAIL, &plan).unwrap();
    assert!(report.flagged + report.relabeled > 1_000);
    let mut o = opts();
    o.changes_window = 700;
    let run = scan(&env, o).await.expect("sync");
    let s = run.status.sync.expect("counters");
    assert!(s.complete && s.updated > 1_000, "{s:?}");
    let windows: Vec<_> = env
        .fake
        .fetch_log()
        .into_iter()
        .filter(|f| matches!(f.kind, FetchKind::Changes { .. }))
        .collect();
    assert_eq!(windows.len(), 9, "5,999 UIDs in windows of 700");
    assert!(
        windows.windows(2).all(|w| w[0].hi < w[1].lo),
        "ascending, disjoint"
    );
    assert!(windows.iter().all(|f| f.items_exact));
    assert_db_equals_fake(&env);
    env.finish().await;
}

/// Security finding S5-2: updates carrying many labels. The stage waits for the writer after each window, and a
/// window is capped in bytes; a few hundred messages with 40 labels each are applied exactly.
#[tokio::test]
async fn updates_with_many_labels_are_applied_exactly() {
    let (env, _) = base(1_500, 2_400, 25).await;
    let targets = pick(&env, false, 200);
    let ops: Vec<Mutation> = targets
        .iter()
        .flat_map(|&u| (0..40).map(move |i| Mutation::AddLabel(u, format!("Label number {i:02}"))))
        .collect();
    env.fake.mutate(EMAIL, FAKE_ALL_MAIL, &ops).unwrap();
    let mut o = opts();
    o.changes_window = 500;
    let report = scan(&env, o).await.expect("sync");
    let s = report.status.sync.expect("counters");
    assert!(s.complete && s.updated == 200, "{s:?}");
    assert_db_equals_fake(&env);
    env.finish().await;
}
