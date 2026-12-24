//! The sync end to end against the fake Gmail (spec 05 section 16, row `engine`): after mutations of every
//! kind the database equals the fake's ground truth row by row, the base and the counters moved as the spec
//! says, and a sync with nothing to do is cheap.

use crate::rig::*;
use whosmailing_bridge::{ScanKind, SyncStage};
use whosmailing_engine::ScanPhase;
use whosmailing_fake_imap::{FetchKind, Mutation};
use whosmailing_store::Store;

#[tokio::test]
async fn mutations_of_every_kind_then_sync_equal_the_ground_truth() {
    let (env, first) = base(3_000, 4_500, 11).await;
    let before = state(&env);
    let digest = env.fake.mailbox_digest(FAKE_ALL_MAIL).expect("digest");
    let unread = pick(&env, true, 6);
    let read = pick(&env, false, 6);
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let doomed: Vec<u32> = uids
        .iter()
        .copied()
        .skip(100)
        .step_by(150)
        .take(15)
        .collect();
    let mut ops: Vec<Mutation> = Vec::new();
    ops.extend(unread.iter().take(3).map(|&u| Mutation::MarkSeen(u)));
    ops.extend(read.iter().take(3).map(|&u| Mutation::MarkUnseen(u)));
    ops.push(Mutation::SetFlagged(unread[4], true));
    ops.push(Mutation::AddLabel(read[4], "Receipts".to_owned()));
    ops.push(Mutation::AddLabel(read[5], "\\Important".to_owned()));
    ops.extend(doomed.iter().map(|&u| Mutation::Delete(u)));
    ops.push(Mutation::Append(40));
    env.fake.mutate(EMAIL, FAKE_ALL_MAIL, &ops).unwrap();
    assert_ne!(env.fake.mailbox_digest(FAKE_ALL_MAIL), Some(digest));
    let changes = env.fake.mailbox_changes(FAKE_ALL_MAIL).unwrap();
    let want = counters(&env);

    let report = sync(&env).await.expect("sync");
    let st = &report.status;
    assert_eq!(st.phase, ScanPhase::Done);
    assert_eq!(st.kind, ScanKind::Sync);
    assert_eq!((st.messages_total, st.percent), (None, 100));
    let sync_status = st.sync.expect("sync counters");
    assert_eq!(sync_status.new_messages, 40);
    assert_eq!(sync_status.updated, changes.touched.len() as u64);
    assert_eq!(sync_status.removed, doomed.len() as u64);
    assert_eq!(sync_status.recovered, 0);
    assert!(!sync_status.up_to_date && !sync_status.modseq_reset);
    assert!(sync_status.complete, "{sync_status:?}");
    assert_eq!(sync_status.stage, SyncStage::Deletions);
    assert!(st.revision > 0);
    assert!(report.summary.complete && report.summary.last_sync_at.is_some());
    assert_eq!(report.summary.messages, 3_000 - 15 + 40);

    assert_db_equals_fake(&env);
    // The base and the counters of the end of a good run; the scan time never moves.
    let after = state(&env);
    assert_eq!(after.highest_modseq, want.highest_modseq);
    assert_eq!(after.uidnext, Some(want.uid_next));
    assert_eq!(after.exists_count, Some(want.exists));
    assert_eq!(after.last_full_scan_at, before.last_full_scan_at);
    assert!(after.last_sync_at.is_some());
    assert_eq!(
        after.max_uid,
        env.fake
            .existing_uids(FAKE_ALL_MAIL)
            .last()
            .copied()
            .unwrap()
    );
    // The usage counter holds both runs' bytes.
    let day = u32::try_from(whosmailing_engine::system_unix_secs().div_euclid(86_400)).unwrap();
    let used = Store::open_read_only(&env.db)
        .unwrap()
        .imap_bytes(1, day)
        .unwrap();
    assert_eq!(used, first.status.bytes_downloaded + st.bytes_downloaded);
    env.finish().await;
}

#[tokio::test]
async fn nothing_changed_is_up_to_date_and_costs_a_few_kilobytes() {
    let (env, _) = base(2_000, 3_000, 12).await;
    let fetches = env.fake.fetch_log().len();
    let before = state(&env);
    let report = sync(&env).await.expect("sync");
    let sync_status = report.status.sync.expect("sync counters");
    assert!(
        sync_status.up_to_date && sync_status.complete,
        "{sync_status:?}"
    );
    assert_eq!(report.status.kind, ScanKind::Sync);
    assert!(
        report.status.bytes_downloaded < 16 * 1024,
        "{} bytes",
        report.status.bytes_downloaded
    );
    assert_eq!(env.fake.fetch_log().len(), fetches, "no FETCH at all");
    assert!(env.fake.search_log().is_empty(), "no SEARCH");
    let after = state(&env);
    assert!(
        after.last_sync_at.is_some(),
        "an up-to-date sync still writes the time"
    );
    assert_eq!(
        (
            after.highest_modseq,
            after.uidnext,
            after.exists_count,
            after.last_full_scan_at
        ),
        (
            before.highest_modseq,
            before.uidnext,
            before.exists_count,
            before.last_full_scan_at
        )
    );
    assert!(report.summary.complete);
    assert_db_equals_fake(&env);
    env.finish().await;
}

#[tokio::test]
async fn a_read_state_change_only_runs_no_search() {
    let (env, _) = base(1_500, 2_200, 13).await;
    let unread = pick(&env, true, 2);
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &[
                Mutation::MarkSeen(unread[0]),
                Mutation::SetFlagged(unread[1], true),
            ],
        )
        .unwrap();
    let report = sync(&env).await.expect("sync");
    let s = report.status.sync.expect("sync counters");
    assert_eq!((s.updated, s.removed, s.new_messages), (2, 0, 0));
    assert!(
        env.fake.search_log().is_empty(),
        "the counts agree: no SEARCH"
    );
    let changes: Vec<_> = env
        .fake
        .fetch_log()
        .into_iter()
        .filter(|f| matches!(f.kind, FetchKind::Changes { .. }))
        .collect();
    assert_eq!(changes.len(), 1, "one window");
    assert_db_equals_fake(&env);
    env.finish().await;
}

#[tokio::test]
async fn verify_reads_the_uid_list_even_when_the_counts_agree() {
    let (env, _) = base(1_000, 1_800, 14).await;
    let mut o = opts();
    o.verify = true;
    let report = scan(&env, o).await.expect("sync");
    let s = report.status.sync.expect("sync counters");
    assert!(!s.up_to_date && s.complete);
    assert_eq!((s.removed, s.recovered, s.updated), (0, 0, 0));
    let searches = env.fake.search_log();
    assert_eq!(searches.len(), 1, "1,799 UIDs fit one window");
    assert_eq!(searches[0].uids_sent, 1_000);
    assert_db_equals_fake(&env);
    env.finish().await;
}

#[tokio::test]
async fn the_scan_after_a_sync_and_a_sync_after_a_scan_agree_on_the_counts() {
    let (env, _) = base(800, 1_400, 15).await;
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::Append(25)])
        .unwrap();
    let report = sync(&env).await.expect("sync");
    assert_eq!(report.summary.messages, 825);
    let again = sync(&env).await.expect("up to date");
    assert!(again.status.sync.expect("counters").up_to_date);
    assert_eq!(again.summary.messages, 825);
    assert_eq!(reload(&env).len(), 825);
    env.finish().await;
}
