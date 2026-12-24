//! A sync after a pass keeps both bits, removes deleted rows with their attachment entries, and the next pass
//! fetches only the new rows (spec 06 section 8.7).

use crate::rig::*;
use whosmailing_fake_imap::Mutation;
use whosmailing_model::Flags;

#[tokio::test]
async fn a_pass_after_a_sync_fetches_only_the_new_rows() {
    let env = base(400, 600, 81, 0).await;
    pass(&env, pass_opts()).await.expect("pass");
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let with_attachment = uids
        .iter()
        .copied()
        .find(|&u| !expected_summary(&env.fake.message(FAKE_ALL_MAIL, u).unwrap()).is_empty())
        .expect("one message with an attachment");
    let doomed = *uids.last().unwrap();
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &[
                Mutation::MarkSeen(with_attachment),
                Mutation::Delete(doomed),
                Mutation::Append(30),
            ],
        )
        .unwrap();
    // The sync (Auto on a complete scan) brings 30 new rows, one flag change and one deletion.
    let synced = scan(&env, opts()).await.expect("sync");
    assert_eq!(synced.status.kind, whosmailing_bridge::ScanKind::Sync);
    let model = reload(&env);
    let c = model.columns();
    let row = c.uid().iter().position(|&u| u == with_attachment).unwrap();
    assert!(
        c.flags()[row] & (Flags::HAS_ATTACHMENT | Flags::ATTACH_SCANNED)
            == (Flags::HAS_ATTACHMENT | Flags::ATTACH_SCANNED),
        "the sync keeps both bits"
    );
    assert!(!c.uid().contains(&doomed));
    assert_eq!(counts(&env).1, 399, "the new rows are unscanned");
    assert_eq!(
        model.attachment_table().len() as u64,
        counts(&env).2,
        "no stale entry"
    );

    let before = env.fake.structure_bytes();
    let report = pass(&env, pass_opts()).await.expect("pass");
    let a = report.status.attachments.expect("status");
    assert_eq!((a.rows_total, a.rows_done), (30, 30), "{a:?}");
    assert!(a.complete);
    assert!(env.fake.structure_bytes() - before < 30 * 2_000);
    let now = env.fake.existing_uids(FAKE_ALL_MAIL);
    assert_scanned_equal_truth(&env, &reload(&env), &now);
    let d = digest(&env);
    finish(env, d).await;
}
