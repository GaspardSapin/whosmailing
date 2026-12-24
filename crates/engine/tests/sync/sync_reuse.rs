//! The live model is reused across runs while the database is what the last run left (spec 05 D14).

use std::sync::Arc;

use crate::rig::*;
use whosmailing_engine::AccountRef;
use whosmailing_fake_imap::Mutation;

#[tokio::test]
async fn an_unchanged_database_reuses_the_very_same_model() {
    let env = scan_env(1_000, 1_600, 71).await;
    let first = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap();
    let a = first.model();
    first.wait().await.expect("scan");

    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::Append(10)])
        .unwrap();
    let second = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap();
    let b = second.model();
    assert!(Arc::ptr_eq(&a, &b), "no second copy, no reload");
    second.wait().await.expect("sync");
    assert_eq!(
        a.read().unwrap().len(),
        1_010,
        "the reader of the first run sees the new rows"
    );

    let third = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap();
    assert!(Arc::ptr_eq(&a, &third.model()));
    third.wait().await.expect("up to date");
    assert_db_equals_fake(&env);
    env.finish().await;
}

#[tokio::test]
async fn another_writer_in_between_forces_a_reload() {
    let env = scan_env(800, 1_300, 72).await;
    let first = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap();
    let a = first.model();
    first.wait().await.expect("scan");
    // Another process lost rows and moved a state column between the runs.
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    lose_rows(&env, &uids[..3]);
    let second = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap();
    assert!(
        !Arc::ptr_eq(&a, &second.model()),
        "a different fingerprint: reloaded"
    );
    let report = second.wait().await.expect("sync");
    assert_eq!(report.status.sync.expect("counters").recovered, 3);
    assert_db_equals_fake(&env);
    env.finish().await;
}

#[tokio::test]
async fn a_failed_run_drops_the_cached_model() {
    let env = scan_env(600, 1_000, 73).await;
    let first = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap();
    let a = first.model();
    first.wait().await.expect("scan");
    env.fake
        .set_faults(vec![whosmailing_fake_imap::Fault::ExistsLie {
            reported: 5_000,
        }]);
    let failed = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap();
    let _ = failed.wait().await;
    env.fake.set_faults(Vec::new());
    let next = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap();
    assert!(!Arc::ptr_eq(&a, &next.model()));
    next.wait().await.expect("sync");
    assert_db_equals_fake(&env);
    env.finish().await;
}
