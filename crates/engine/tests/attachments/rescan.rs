//! `--rescan` (D15) and the model cache (spec 05 D14, spec 06 8.6).

use crate::rig::*;
use whosmailing_store::Store;

#[tokio::test]
async fn a_rescan_resets_then_runs_and_ends_in_the_same_database() {
    let env = base(400, 600, 61, 0).await;
    let d = digest(&env);
    pass(&env, pass_opts()).await.expect("pass");
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let boxes = Store::open_read_only(&env.db)
        .unwrap()
        .list_mailboxes()
        .unwrap();
    let before = structure_fetches(&env).len();

    let mut o = pass_opts();
    o.rescan_attachments = true;
    let report = pass(&env, o).await.expect("rescan");
    let a = report.status.attachments.expect("status");
    assert!(a.rescan && a.complete && !a.up_to_date);
    assert_eq!((a.rows_total, a.rows_done), (400, 400));
    assert!(structure_fetches(&env).len() > before);
    assert_scanned_equal_truth(&env, &reload(&env), &uids);
    assert_eq!(
        Store::open_read_only(&env.db)
            .unwrap()
            .list_mailboxes()
            .unwrap(),
        boxes,
        "I27: the mailbox state is untouched"
    );
    finish(env, d).await;
}

#[tokio::test]
async fn an_interrupted_rescan_resumes_like_any_pass() {
    let env = base(1_500, 2_000, 62, 0).await;
    let d = digest(&env);
    pass(&env, pass_opts()).await.expect("pass");
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);

    let mut o = pass_opts();
    o.rescan_attachments = true;
    o.connections = 1;
    let handle = env
        .engine
        .start_scan(whosmailing_engine::AccountRef::Id(1), o)
        .await
        .unwrap();
    while handle
        .status()
        .attachments
        .is_some_and(|a| a.rows_done < 100)
    {
        tokio::task::yield_now().await;
    }
    handle.cancel();
    let stopped = handle.wait().await.expect("stop");
    assert_eq!(stopped.status.phase, whosmailing_engine::ScanPhase::Stopped);
    let (_, scanned, _) = counts(&env);
    assert!(scanned < 1_500, "the panel is partial: {scanned}");

    let rest = pass(&env, pass_opts()).await.expect("resume");
    let a = rest.status.attachments.expect("status");
    assert!(!a.rescan && a.complete);
    assert!(a.rows_total < 1_500, "only the unscanned rows");
    assert_scanned_equal_truth(&env, &reload(&env), &uids);
    finish(env, d).await;
}

#[tokio::test]
async fn another_process_reset_with_a_rev_bump_forces_a_reload() {
    let env = base(200, 300, 63, 0).await;
    let d = digest(&env);
    pass(&env, pass_opts()).await.expect("pass");
    {
        let mut s = Store::open(&env.db).unwrap();
        s.reset_attachments(0).unwrap();
        s.bump_attachments_rev(0).unwrap();
    }
    let report = pass(&env, pass_opts()).await.expect("pass again");
    let a = report.status.attachments.expect("status");
    assert_eq!(a.rows_total, 200, "the cached model was not trusted: {a:?}");
    assert!(a.complete);
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    assert_scanned_equal_truth(&env, &reload(&env), &uids);
    finish(env, d).await;
}

/// S6-3: the reset alone moves the revision (no manual bump, no window written afterwards by the other
/// process), so this engine's cached model is dropped and its pass scans the reset rows instead of ending
/// up to date with `done_at` over unscanned rows.
#[tokio::test]
async fn a_committed_reset_alone_invalidates_another_engines_cached_model() {
    let env = base(200, 300, 64, 0).await;
    let d = digest(&env);
    pass(&env, pass_opts()).await.expect("pass");
    let done_before = Store::open_read_only(&env.db)
        .unwrap()
        .attachments_done_at(0)
        .unwrap();
    assert!(done_before.is_some());
    let rev_before = Store::open_read_only(&env.db)
        .unwrap()
        .attachments_rev(0)
        .unwrap();
    {
        let mut s = Store::open(&env.db).unwrap();
        s.reset_attachments(0).unwrap();
        assert!(
            s.attachments_rev(0).unwrap() > rev_before,
            "the reset bumps"
        );
        assert_eq!(s.unscanned_live_rows(0).unwrap(), 200);
    }
    let report = pass(&env, pass_opts()).await.expect("pass after the reset");
    let a = report.status.attachments.expect("status");
    assert!(!a.up_to_date, "{a:?}");
    assert_eq!((a.rows_total, a.rows_done), (200, 200), "{a:?}");
    assert!(a.complete);
    assert_eq!(counts(&env).1, 200);
    finish(env, d).await;
}

/// Clears `ATTACH_SCANNED` of `n` scanned rows straight in the database: a foreign write that moves no mailbox
/// state, no chunk and no `rev`, so the fingerprint of a cached model does not see it (S6-6).
fn clear_scanned_bits_silently(env: &Env, n: u32) {
    let conn = rusqlite::Connection::open(&env.db).unwrap();
    let changed = conn
        .execute(
            "UPDATE messages SET flags = flags & ?1 WHERE uid IN \
             (SELECT uid FROM messages WHERE flags & ?2 != 0 ORDER BY uid LIMIT ?3)",
            (
                i64::from(
                    !(whosmailing_model::Flags::ATTACH_SCANNED
                        | whosmailing_model::Flags::HAS_ATTACHMENT),
                ),
                i64::from(whosmailing_model::Flags::ATTACH_SCANNED),
                n,
            ),
        )
        .unwrap();
    assert_eq!(changed, n as usize);
}

fn done_at(env: &Env) -> Option<i64> {
    Store::open_read_only(&env.db)
        .unwrap()
        .attachments_done_at(0)
        .unwrap()
}

/// S6-6, a cached model that believes everything is scanned: the up-to-date decision must not record
/// completion, and the next pass must not end up to date again from the same stale model.
#[tokio::test]
async fn a_stale_up_to_date_decision_is_not_complete_and_does_not_loop() {
    let env = base(300, 400, 65, 0).await;
    let d = digest(&env);
    pass(&env, pass_opts()).await.expect("pass");
    let first = done_at(&env);
    assert!(first.is_some());
    clear_scanned_bits_silently(&env, 20);

    let stale = pass(&env, pass_opts()).await.expect("stale pass");
    let a = stale.status.attachments.expect("status");
    assert!(
        !a.up_to_date && !a.complete,
        "a mismatch is not up to date: {a:?}"
    );
    assert_eq!(done_at(&env), first, "no new completion time");

    let healed = pass(&env, pass_opts()).await.expect("healing pass");
    let a = healed.status.attachments.expect("status");
    assert!(!a.up_to_date, "the stale model was dropped: {a:?}");
    assert_eq!((a.rows_total, a.rows_done), (20, 20), "{a:?}");
    assert!(a.complete, "{a:?}");
    assert_eq!(counts(&env).1, 300);
    finish(env, d).await;
}

/// S6-6, a cached model that still has some unscanned rows: the windows are written, but the database holds
/// 20 more unscanned rows than the run left on purpose, so the run is not complete and records no `done_at`.
#[tokio::test]
async fn a_stale_model_with_unscanned_rows_does_not_record_completion() {
    let env = base(1_500, 2_000, 66, 0).await;
    let d = digest(&env);
    let mut o = pass_opts();
    o.connections = 1;
    let handle = env
        .engine
        .start_scan(whosmailing_engine::AccountRef::Id(1), o)
        .await
        .unwrap();
    while handle
        .status()
        .attachments
        .is_some_and(|a| a.rows_done < 100)
    {
        tokio::task::yield_now().await;
    }
    handle.cancel();
    handle.wait().await.expect("stop");
    assert!(counts(&env).1 < 1_500);
    assert_eq!(done_at(&env), None);
    clear_scanned_bits_silently(&env, 20);

    let report = pass(&env, pass_opts()).await.expect("stale pass");
    let a = report.status.attachments.expect("status");
    assert!(!a.complete, "{a:?}");
    assert_eq!(done_at(&env), None, "no completion over unscanned rows");
    assert_eq!(counts(&env).1, 1_480);

    let healed = pass(&env, pass_opts()).await.expect("healing pass");
    let a = healed.status.attachments.expect("status");
    assert_eq!((a.rows_total, a.complete), (20, true), "{a:?}");
    assert!(done_at(&env).is_some());
    finish(env, d).await;
}

/// S6-7: rows that have `HAS_ATTACHMENT` but not `ATTACH_SCANNED` in the database (a damaged or edited file)
/// stay unscanned after a reload, so a plain pass reads them again and completes; it is not reported up to date.
#[tokio::test]
async fn rows_with_attachments_but_no_scanned_bit_are_read_again_by_a_plain_pass() {
    let env = base(300, 400, 67, 0).await;
    let d = digest(&env);
    pass(&env, pass_opts()).await.expect("pass");
    let changed = {
        let mut s = Store::open(&env.db).unwrap();
        let conn = rusqlite::Connection::open(&env.db).unwrap();
        let n = conn
            .execute(
                "UPDATE messages SET flags = flags & ?1 WHERE flags & ?2 != 0",
                (
                    i64::from(!whosmailing_model::Flags::ATTACH_SCANNED),
                    i64::from(whosmailing_model::Flags::HAS_ATTACHMENT),
                ),
            )
            .unwrap();
        s.bump_attachments_rev(0).unwrap();
        n as u64
    };
    assert!(changed > 0);
    let report = pass(&env, pass_opts()).await.expect("repair pass");
    let a = report.status.attachments.expect("status");
    assert!(!a.up_to_date && a.complete, "{a:?}");
    assert_eq!(a.rows_total, changed, "{a:?}");
    assert_eq!(counts(&env).1, 300);
    finish(env, d).await;
}
