//! A hostile or lying server (spec 04 section 16, `scan_hostile`): poisoned UIDs, a lying `EXISTS`, hostile
//! headers. No panic, counted skips, the caps hold, a failed chunk is retried by the next run.

use crate::common::*;
use whosmailing_engine::{AccountRef, EngineError, ScanPhase, ScanProblem};
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, Fault, Locale, MessageLayout, MessageMix, PoisonKind, Profile,
};

#[tokio::test]
async fn a_poisoned_uid_fails_its_chunk_four_times_then_the_next_run_completes() {
    for kind in [PoisonKind::OversizeLiteral] {
        let env = scan_env(1_500, 2_250, 12).await;
        let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
        let poison = uids[700];
        env.fake
            .set_faults(vec![Fault::PoisonUid { uid: poison, kind }]);
        let report = scan(&env, opts())
            .await
            .expect("a failed chunk is not a failed scan");
        let st = &report.status;
        assert_eq!(st.phase, ScanPhase::Done, "{kind:?}");
        assert_eq!(st.chunks_failed, 1, "{kind:?}");
        assert!(!report.summary.complete);
        assert_eq!(report.summary.chunks_failed, 1);
        assert_eq!(
            report.summary.last_scan_at, None,
            "no complete scan is recorded"
        );
        assert!(
            st.messages_done > 1_300 && st.messages_done < 1_500,
            "{}",
            st.messages_done
        );
        // The chunk was attempted four times and never stored (no partial row).
        let attempts = env
            .fake
            .fetch_log()
            .iter()
            .filter(|f| f.lo <= poison && poison <= f.hi)
            .count();
        assert_eq!(attempts, 4, "{kind:?}");
        let model = reload(&env);
        assert_eq!(u64::from(model.len()), st.messages_done);
        assert!(!model.columns().uid().contains(&poison));

        // Fault removed: the next run requeues the failed chunk and completes.
        env.fake.set_faults(Vec::new());
        let report = scan(&env, opts()).await.unwrap();
        assert_eq!(report.status.phase, ScanPhase::Done);
        assert_eq!(report.status.messages_done, 1_500);
        assert!(report.summary.complete, "{kind:?}");
        assert!(report.summary.last_scan_at.is_some());
        assert_rows_match(&env, &reload(&env), &uids);
        env.finish().await;
    }
}

#[tokio::test]
async fn responses_the_reader_skips_are_counted_and_never_stored() {
    let env = scan_env(1_000, 1_500, 13).await;
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    env.fake.set_faults(vec![
        Fault::PoisonUid {
            uid: uids[100],
            kind: PoisonKind::DuplicateUid,
        },
        Fault::PoisonUid {
            uid: uids[300],
            kind: PoisonKind::OutOfRangeUid,
        },
        Fault::PoisonUid {
            uid: uids[500],
            kind: PoisonKind::BadNumber,
        },
        Fault::PoisonUid {
            uid: uids[700],
            kind: PoisonKind::UnknownItem,
        },
    ]);
    let report = scan(&env, opts()).await.expect("scan");
    let st = &report.status;
    assert_eq!(st.phase, ScanPhase::Done);
    assert_eq!(st.chunks_failed, 0);
    assert!(st.skipped_messages >= 2, "{}", st.skipped_messages);
    let model = reload(&env);
    let c = model.columns();
    // One row per UID, none twice, none outside the mailbox; the message with a bad size is the only one missing.
    let mut stored: Vec<u32> = c.uid().to_vec();
    stored.sort_unstable();
    let mut distinct = stored.clone();
    distinct.dedup();
    assert_eq!(stored, distinct, "no duplicate row");
    assert!(stored.iter().all(|u| uids.contains(u)));
    assert!(
        !stored.contains(&uids[500]),
        "an unreadable size is not stored"
    );
    assert!(
        stored.contains(&uids[700]),
        "a tolerated unknown item is stored"
    );
    assert_eq!(stored.len(), 999);
    env.finish().await;
}

#[tokio::test]
async fn an_exists_that_lies_low_fails_the_scan_at_the_row_cap_with_progress_saved() {
    let env = scan_env(3_000, 4_500, 14).await;
    env.fake.set_faults(vec![Fault::ExistsLie { reported: 7 }]);
    let handle = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap();
    let error = handle
        .wait()
        .await
        .expect_err("more rows than EXISTS + 1,000");
    assert!(
        matches!(error, EngineError::Scan(ScanProblem::LimitExceeded)),
        "{error:?}"
    );
    assert_eq!(error.code(), "imapProtocol");
    assert_eq!(env.engine.scan_status().phase, ScanPhase::Failed);
    // No row was stored past the cap.
    assert!(reload(&env).len() <= 1_007);
    env.finish().await;
}

#[tokio::test]
async fn an_exists_that_lies_high_only_skews_the_estimate() {
    let env = scan_env(800, 1_200, 15).await;
    env.fake
        .set_faults(vec![Fault::ExistsLie { reported: 5_000 }]);
    let report = scan(&env, opts()).await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(report.status.messages_total, Some(5_000));
    assert_eq!(report.status.messages_done, 800);
    assert_eq!(
        report.status.percent, 100,
        "done is 100 whatever the estimate"
    );
    env.finish().await;
}

#[tokio::test]
async fn hostile_headers_never_panic_and_leave_the_regular_messages_exact() {
    let mix = MessageMix {
        hostile_percent: 40,
        ..MessageMix::default()
    };
    let config = FakeConfig::default().account(
        FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
            .with_scan_layout(MessageLayout::new(1_500, 2_250).seed(16).mix(mix)),
    );
    let env = scan_env_with(config, |_| {}).await;
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let report = scan(&env, opts()).await.expect("scan");
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(report.status.messages_done, 1_500);
    assert_eq!(report.status.chunks_failed, 0);
    let model = reload(&env);
    assert_eq!(model.len(), 1_500);
    let regular: Vec<u32> = uids
        .iter()
        .copied()
        .filter(|u| {
            env.fake
                .message(FAKE_ALL_MAIL, *u)
                .is_some_and(|m| m.hostile.is_none())
        })
        .collect();
    assert!(regular.len() > 600);
    // Regular messages equal the truth; the hostile ones are in the model with whatever party survived.
    let c = model.columns();
    for &uid in &regular {
        let row = c.uid().iter().position(|u| *u == uid).expect("row");
        let truth = env.fake.message(FAKE_ALL_MAIL, uid).unwrap();
        assert_eq!(c.size()[row], truth.size);
        assert_eq!(
            model.dict().addresses().get(c.sender()[row]),
            truth.expected_party.as_deref().unwrap_or("")
        );
    }
    // Nothing a header carried reaches the status.
    let json = format!("{:?}", env.engine.scan_status());
    assert!(!json.contains('@'));
    env.finish().await;
}

#[tokio::test]
async fn a_garbage_response_is_survived_and_never_stored() {
    let env = scan_env(1_000, 1_500, 17).await;
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let poison = uids[400];
    env.fake.set_faults(vec![Fault::PoisonUid {
        uid: poison,
        kind: PoisonKind::Garbage,
    }]);
    let report = scan(&env, opts()).await.expect("scan");
    assert_eq!(report.status.phase, ScanPhase::Done);
    let model = reload(&env);
    assert!(!model.columns().uid().contains(&poison));
    // Whatever the reader did with the garbage line (a skip, or a failed chunk), every stored row is exact.
    let stored: Vec<u32> = model.columns().uid().to_vec();
    assert_rows_match(&env, &model, &stored);
    env.finish().await;
}

/// S4-1 (security round 17): a forged chunk row (reversed, or `0..=u32::MAX`) is `corrupt`, never a panic, never a
/// budget estimate (no false `dailyBudget`), and nothing is fetched.
#[tokio::test]
async fn a_forged_chunk_row_is_corrupt_and_never_reaches_the_budget() {
    for (label, statement) in [
        (
            "reversed",
            "UPDATE scan_chunks SET uid_lo = 90, uid_hi = 20 WHERE state = 0",
        ),
        (
            "0 to u32::MAX",
            "UPDATE scan_chunks SET uid_lo = 0, uid_hi = 4294967295 WHERE state = 0",
        ),
    ] {
        let env = scan_env(600, 900, 61).await;
        // A cancelled scan leaves pending chunks behind.
        env.fake.set_faults(vec![Fault::FetchDelay(20)]);
        let handle = env
            .engine
            .start_scan(AccountRef::Id(1), opts())
            .await
            .unwrap();
        while handle.status().messages_done < 100 {
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
        handle.cancel();
        let stopped = handle.wait().await.unwrap();
        assert!(stopped.summary.chunks_pending > 1);
        env.fake.set_faults(Vec::new());
        let fetches = env.fake.fetch_log().len();

        {
            let conn = rusqlite::Connection::open(&env.db).unwrap();
            // Only the first pending chunk is forged: the primary key allows one such row.
            conn.execute_batch(&format!(
                "{} AND uid_lo = (SELECT min(uid_lo) FROM scan_chunks WHERE state = 0)",
                statement
            ))
            .unwrap();
        }
        let mut o = opts();
        o.daily_limit_bytes = 1_000_000;
        let error = env
            .engine
            .start_scan(AccountRef::Id(1), o)
            .await
            .expect_err("a damaged plan is refused");
        assert_eq!(error.code(), "corrupt", "{label}: {error:?}");
        let status = env.engine.scan_status();
        assert_eq!(status.phase, ScanPhase::Failed, "{label}");
        assert_eq!(status.stop_reason, None, "{label}: no false dailyBudget");
        assert_eq!(
            env.fake.fetch_log().len(),
            fetches,
            "{label}: nothing was fetched"
        );
        env.finish().await;
    }
}

/// QA4-3: the deadline of a whole command (`ScanTimeouts::fetch_total`) cuts a server that trickles bytes under
/// the idle limit; the chunk fails (retried, then state failed) and nothing partial is stored.
#[tokio::test]
async fn a_trickling_fetch_is_cut_by_the_command_deadline() {
    let env = scan_env(200, 300, 91).await;
    env.fake.set_faults(vec![Fault::SlowLink {
        bytes_per_sec: 4_000,
    }]);
    let mut o = opts();
    o.connections = 2;
    o.timeouts.idle = std::time::Duration::from_secs(30);
    o.timeouts.fetch_total = std::time::Duration::from_millis(300);
    let started = std::time::Instant::now();
    let outcome = scan(&env, o).await;
    assert!(started.elapsed() < std::time::Duration::from_secs(60));
    match outcome {
        Ok(report) => {
            assert!(report.status.chunks_failed > 0, "{:?}", report.status);
            assert!(!report.summary.complete);
        }
        Err(error) => assert_eq!(error.code(), "networkUnavailable", "{error:?}"),
    }
    assert_eq!(reload(&env).len(), 0, "no partial chunk is stored");
    env.fake.set_faults(Vec::new());
    env.finish().await;
}
