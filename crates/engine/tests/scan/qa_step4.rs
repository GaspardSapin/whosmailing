//! QA step 4, engine: black-box attacks on the scan, written from spec 04 sections 2 (I10 to I16), 6 and 8. The
//! developer suites (`scan_*.rs`) prove the nominal paths; this one tries to break them: repeated cancels at
//! different points compared with an uninterrupted run, throttle boundaries, a lying `EXISTS`, hostile planned
//! chunks, out-of-range options, status invariants sampled while the scan runs, the lock between two engines.
//! Every test that talks to the fake ends with `assert_read_only` and `assert_no_password_login` (`finish`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant};

use crate::common::*;
use whosmailing_engine::{
    AccountRef, Engine, EngineConfig, EngineError, FakeConnection, ScanOptions, ScanPhase,
    ScanProblem, ScanStatus, ScanStopReason,
};
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, Fault, FetchStatus, Locale, MessageLayout, PoisonKind, Profile,
};
use whosmailing_model::Model;
use whosmailing_store::{DbLock, Store};

// ---------------------------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------------------------

/// Everything the database says about each message, resolved to text so two databases compare row by row (the ids
/// of the dictionaries depend on the completion order and must not matter).
fn resolved(model: &Model) -> BTreeMap<u32, String> {
    let c = model.columns();
    let mut out = BTreeMap::new();
    for row in 0..c.len() as usize {
        let party = model.dict().addresses().get(c.sender()[row]).to_owned();
        let mut labels: Vec<String> = model
            .dict()
            .label_sets()
            .get(c.labels()[row])
            .iter()
            .map(|&id| model.dict().labels().get(id).to_owned())
            .collect();
        labels.sort();
        let line = format!(
            "src={} size={} day={} flags={} msgid={} party={party:?} labels={labels:?}",
            c.src()[row],
            c.size()[row],
            c.day()[row],
            c.flags()[row],
            c.gm_msgid()[row],
        );
        assert!(
            out.insert(c.uid()[row], line).is_none(),
            "uid {} twice in the model",
            c.uid()[row]
        );
    }
    out
}

/// A second engine on the same fake, credentials and database as `env` (what a second process would be).
fn second_engine(env: &Env) -> Engine {
    let file = env.dir.path().join("fake-gmail-2.json");
    env.fake.write_connection_file(&file).unwrap();
    let conn = FakeConnection::from_file(&file).unwrap();
    let mut cfg = EngineConfig::fake(&conn, &env.dir.path().join("credentials"), env.db.clone());
    cfg.timeouts.command = Duration::from_secs(5);
    Engine::new(cfg)
}

async fn within<T>(secs: u64, what: &str, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(secs), f)
        .await
        .unwrap_or_else(|_| panic!("{what}: no answer within {secs} s (a hang)"))
}

fn done_chunks_of(env: &Env, uid_next: u32) -> BTreeSet<(u32, u32)> {
    // Chunks the database says are NOT pending are done or failed: the complement of `pending_chunks` over the
    // chunks the fetch log ever asked for is what a resumed run must never ask for again.
    let store = Store::open_read_only(&env.db).unwrap();
    let pending: BTreeSet<(u32, u32)> = store.pending_chunks(0).unwrap().into_iter().collect();
    let asked: BTreeSet<(u32, u32)> = env
        .fake
        .fetch_log()
        .iter()
        .filter(|f| f.lo < uid_next)
        .map(|f| (f.lo, f.hi))
        .collect();
    asked.difference(&pending).copied().collect()
}

// ---------------------------------------------------------------------------------------------------------------
// Resume: exactly once, at any cut, equal to an uninterrupted run (I14)
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn four_cancels_at_different_points_then_a_resume_equal_an_uninterrupted_run_row_by_row() {
    // The reference: one uninterrupted scan of the same fake data.
    let reference = scan_env(4_000, 6_000, 31).await;
    let uids = reference.fake.existing_uids(FAKE_ALL_MAIL);
    let mut o = opts();
    o.connections = 3;
    let full = scan(&reference, o.clone()).await.unwrap();
    assert_eq!(full.status.messages_done, 4_000);
    let want = resolved(&reload(&reference));
    assert_eq!(want.len(), 4_000);

    // The subject: cancelled four times at different points (with a different shuffle each time), then finished.
    let env = scan_env(4_000, 6_000, 31).await;
    let mut previously_done: BTreeSet<(u32, u32)> = BTreeSet::new();
    let mut last_done = 0;
    for (round, threshold) in [1_u64, 400, 1_300, 2_600].into_iter().enumerate() {
        let mut o = o.clone();
        o.seed = Some(100 + round as u64);
        env.fake.set_faults(vec![Fault::FetchDelay(6)]);
        let fetches_before = env.fake.fetch_log().len();
        let handle = within(30, "start", env.engine.start_scan(AccountRef::Id(1), o))
            .await
            .unwrap();
        let t0 = Instant::now();
        while handle.status().messages_done < threshold.max(last_done + 1)
            && handle.status().phase == ScanPhase::Scanning
            && t0.elapsed() < Duration::from_secs(30)
        {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        handle.cancel();
        let report = within(30, "a cancelled scan", handle.wait()).await.unwrap();
        env.fake.set_faults(Vec::new());
        if report.status.phase == ScanPhase::Done {
            break; // too fast to cut: the rest of the test still compares the final state
        }
        assert_eq!(
            report.status.stop_reason,
            Some(ScanStopReason::Cancelled),
            "round {round}"
        );
        assert!(
            report.status.messages_done >= last_done,
            "progress never goes backwards"
        );
        last_done = report.status.messages_done;
        // What the database holds is exactly what the status says (nothing lost, nothing half written).
        assert_eq!(
            u64::from(reload(&env).len()),
            report.status.messages_done,
            "round {round}"
        );
        // No chunk that was done before this round was asked for again in it.
        let log = env.fake.fetch_log();
        for f in &log[fetches_before..] {
            assert!(
                !previously_done.contains(&(f.lo, f.hi)),
                "round {round}: a chunk already committed was fetched again: {:?}",
                (f.lo, f.hi)
            );
        }
        previously_done = done_chunks_of(&env, 6_000);
    }
    let live_len;
    {
        let handle = env
            .engine
            .start_scan(AccountRef::Id(1), o.clone())
            .await
            .unwrap();
        let model = handle.model();
        let report = within(60, "the final resume", handle.wait()).await.unwrap();
        assert_eq!(report.status.phase, ScanPhase::Done);
        assert_eq!(report.status.messages_done, 4_000);
        live_len = model.read().unwrap().len();
        // The live model has no duplicate either: one row per UID.
        assert_eq!(
            resolved(&model.read().unwrap()),
            want,
            "live model equals the uninterrupted run"
        );
    }
    assert_eq!(live_len, 4_000);
    let got = resolved(&reload(&env));
    assert_eq!(got.len(), uids.len());
    assert_eq!(
        got, want,
        "the interrupted-then-resumed database equals the uninterrupted one"
    );
    env.finish().await;
    reference.finish().await;
}

#[tokio::test]
async fn a_kill_in_the_middle_of_chunks_by_dropped_connections_and_a_cancel_loses_and_repeats_nothing()
 {
    let env = scan_env(3_000, 4_500, 41).await;
    env.fake.set_faults(vec![
        Fault::DropMidFetch {
            after_messages: 10,
            times: 12,
        },
        Fault::FetchDelay(3),
    ]);
    let mut o = opts();
    o.connections = 4;
    let handle = env
        .engine
        .start_scan(AccountRef::Id(1), o.clone())
        .await
        .unwrap();
    while handle.status().messages_done < 700 && handle.status().phase == ScanPhase::Scanning {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    handle.cancel();
    let first = within(30, "cancel", handle.wait()).await.unwrap();
    assert_eq!(u64::from(reload(&env).len()), first.status.messages_done);
    env.fake.set_faults(Vec::new());
    let second = scan(&env, o).await.unwrap();
    assert_eq!(second.status.phase, ScanPhase::Done);
    assert_eq!(second.status.chunks_failed, 0);
    assert_rows_match(&env, &reload(&env), &env.fake.existing_uids(FAKE_ALL_MAIL));
    env.finish().await;
}

#[tokio::test]
async fn cancel_with_no_scan_cancel_after_the_end_and_cancel_twice_are_harmless() {
    let env = scan_env(300, 450, 2).await;
    env.engine.cancel_scan();
    env.engine.cancel_scan();
    assert_eq!(env.engine.scan_status().phase, ScanPhase::Idle);
    let report = scan(&env, opts()).await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done);
    env.engine.cancel_scan();
    assert_eq!(
        env.engine.scan_status().phase,
        ScanPhase::Done,
        "a late cancel does not rewrite a finished scan"
    );
    assert_eq!(env.engine.scan_status().stop_reason, None);
    // A new scan after a late cancel is not poisoned by it.
    let again = scan(&env, opts()).await.unwrap();
    assert_eq!(again.status.phase, ScanPhase::Done);
    // The first scan is complete: the next run is a sync, which finds nothing new (spec 05 D1).
    assert_eq!(again.status.kind, whosmailing_bridge::ScanKind::Sync);
    assert_eq!(again.status.messages_done, 0);
    assert_eq!(again.summary.messages, 300);
    env.finish().await;
}

#[tokio::test]
async fn a_cancel_before_the_first_chunk_commits_nothing_and_the_database_is_still_resumable() {
    for _ in 0..5 {
        let env = scan_env(1_000, 1_500, 3).await;
        let handle = env
            .engine
            .start_scan(AccountRef::Id(1), opts())
            .await
            .unwrap();
        handle.cancel();
        let report = within(30, "cancel", handle.wait()).await.unwrap();
        assert!(matches!(
            report.status.phase,
            ScanPhase::Stopped | ScanPhase::Done
        ));
        assert_eq!(u64::from(reload(&env).len()), report.status.messages_done);
        let resumed = scan(&env, opts()).await.unwrap();
        assert_eq!(resumed.status.phase, ScanPhase::Done);
        assert_eq!(resumed.status.messages_done, 1_000);
        assert_rows_match(&env, &reload(&env), &env.fake.existing_uids(FAKE_ALL_MAIL));
        env.finish().await;
    }
}

#[tokio::test]
async fn a_uidvalidity_change_after_a_partial_scan_drops_the_old_rows_and_the_old_plan() {
    let env = scan_env(2_000, 3_000, 51).await;
    env.fake.set_faults(vec![Fault::FetchDelay(6)]);
    let handle = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap();
    while handle.status().messages_done < 500 && handle.status().phase == ScanPhase::Scanning {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    handle.cancel();
    let partial = handle.wait().await.unwrap();
    assert_eq!(partial.status.phase, ScanPhase::Stopped);
    let kept = partial.status.messages_done;
    assert!(kept > 0 && kept < 2_000);
    // Gmail renumbers the folder: the stored UIDs now point at other messages.
    env.fake.set_faults(vec![Fault::UidValidityChange {
        after_examines: 0,
        new_value: 777_777,
    }]);
    let report = scan(&env, opts()).await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert!(report.status.restarted, "the reset is announced");
    assert!(!report.status.resumed, "a reset scan is not a resumed one");
    assert_eq!(
        report.status.messages_done, 2_000,
        "none of the {kept} old rows is counted"
    );
    let model = reload(&env);
    assert_eq!(model.len(), 2_000);
    assert_rows_match(&env, &model, &env.fake.existing_uids(FAKE_ALL_MAIL));
    env.finish().await;
}

// ---------------------------------------------------------------------------------------------------------------
// Throttle: the exact boundary of the give-up rule (spec 6.5 and D9)
// ---------------------------------------------------------------------------------------------------------------

fn one_connection() -> ScanOptions {
    let mut o = opts();
    o.connections = 1;
    o.throttle.base = Duration::from_millis(5);
    o.throttle.cap = Duration::from_millis(20);
    o
}

#[tokio::test]
async fn seven_throttles_in_a_row_are_survived_and_the_eighth_stops_the_scan() {
    // One connection: the throttles are strictly sequential, so "8 in a row" has no ambiguity.
    let env = scan_env(1_500, 2_250, 61).await;
    env.fake.set_faults(vec![Fault::Throttled {
        after_fetches: 2,
        count: 7,
    }]);
    let report = scan(&env, one_connection()).await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done, "{:?}", report.status);
    assert_eq!(
        report.status.chunks_failed, 0,
        "a throttle is never a failed attempt"
    );
    assert_eq!(report.status.messages_done, 1_500);
    let throttled = env
        .fake
        .fetch_log()
        .iter()
        .filter(|f| f.status == FetchStatus::Throttled)
        .count();
    assert_eq!(throttled, 7);
    env.finish().await;

    let env = scan_env(1_500, 2_250, 61).await;
    env.fake.set_faults(vec![Fault::Throttled {
        after_fetches: 2,
        count: 8,
    }]);
    let report = scan(&env, one_connection()).await.unwrap();
    assert_eq!(
        report.status.phase,
        ScanPhase::Stopped,
        "{:?}",
        report.status
    );
    assert_eq!(report.status.stop_reason, Some(ScanStopReason::Throttled));
    assert!(
        report.status.messages_done > 0,
        "the two chunks before the throttles are saved"
    );
    assert_eq!(u64::from(reload(&env).len()), report.status.messages_done);
    let throttled = env
        .fake
        .fetch_log()
        .iter()
        .filter(|f| f.status == FetchStatus::Throttled)
        .count();
    assert_eq!(
        throttled, 8,
        "it stops at the eighth, it does not try a ninth"
    );
    env.fake.set_faults(Vec::new());
    let resumed = scan(&env, one_connection()).await.unwrap();
    assert_eq!(resumed.status.phase, ScanPhase::Done);
    assert_rows_match(&env, &reload(&env), &env.fake.existing_uids(FAKE_ALL_MAIL));
    env.finish().await;
}

#[tokio::test]
async fn throttles_separated_by_completed_chunks_never_add_up_to_a_stop() {
    // Four series of seven throttles with at least three chunks completed between two series: 28 throttles in
    // all, never 8 in a row, so the scan must finish.
    let env = scan_env(4_000, 6_000, 62).await;
    let mut o = one_connection();
    o.chunk_messages = 50;
    env.fake.set_faults(vec![Fault::Throttled {
        after_fetches: 0,
        count: 7,
    }]);
    let handle = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
    for series in 1..4_u32 {
        let want = 10 * series;
        let t0 = Instant::now();
        while handle.status().chunks_done < want && handle.status().phase == ScanPhase::Scanning {
            assert!(
                t0.elapsed() < Duration::from_secs(60),
                "stuck before series {series}"
            );
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        // set_faults restarts the counters: the next 7 FETCH commands are refused.
        env.fake.set_faults(vec![Fault::Throttled {
            after_fetches: 0,
            count: 7,
        }]);
    }
    let report = within(120, "the scan", handle.wait()).await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done, "{:?}", report.status);
    assert_eq!(report.status.messages_done, 4_000);
    assert_eq!(report.status.chunks_failed, 0);
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

#[tokio::test]
async fn throttling_every_fetch_forever_stops_in_bounded_time_with_the_policy_numbers() {
    let env = scan_env(800, 1_200, 63).await;
    env.fake.set_faults(vec![Fault::Throttled {
        after_fetches: 0,
        count: u32::MAX,
    }]);
    let started = Instant::now();
    let report = within(60, "a permanent throttle", scan(&env, opts()))
        .await
        .unwrap();
    assert_eq!(report.status.phase, ScanPhase::Stopped);
    assert_eq!(report.status.stop_reason, Some(ScanStopReason::Throttled));
    assert_eq!(report.status.messages_done, 0);
    assert!(started.elapsed() < Duration::from_secs(30));
    assert_eq!(
        env.fake
            .fetch_log()
            .iter()
            .filter(|f| f.status == FetchStatus::Completed)
            .count(),
        0
    );
    assert_eq!(report.status.error, None, "a stop is not an error");
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

// ---------------------------------------------------------------------------------------------------------------
// A lying EXISTS (G6-EXISTS)
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn an_exists_far_below_the_truth_is_refused_by_the_row_cap_and_percent_never_exceeds_one_hundred()
 {
    let env = scan_env(3_000, 4_500, 71).await;
    env.fake.set_faults(vec![Fault::ExistsLie { reported: 10 }]);
    let handle = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap();
    let mut worst = 0;
    while !matches!(
        handle.status().phase,
        ScanPhase::Failed | ScanPhase::Done | ScanPhase::Stopped
    ) {
        worst = worst.max(handle.status().percent);
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert!(worst <= 100);
    let result = within(30, "wait", handle.wait()).await;
    match result {
        // The spec cap: more rows than EXISTS + 1,000 is `LimitExceeded` (imapProtocol), progress saved.
        Err(e) => {
            assert!(
                matches!(e, EngineError::Scan(ScanProblem::LimitExceeded)),
                "{e:?}"
            );
            assert_eq!(e.code(), "imapProtocol");
            let st = env.engine.scan_status();
            assert_eq!(st.phase, ScanPhase::Failed);
            assert!(st.percent <= 100);
            assert_eq!(
                u64::from(reload(&env).len()),
                st.messages_done,
                "what is counted is what is stored"
            );
            assert!(
                st.messages_done <= 10 + 1_000 + 1_000,
                "the cap held to one chunk of slack: {}",
                st.messages_done
            );
        }
        Ok(report) => panic!(
            "3,000 rows against EXISTS 10 must not finish: {:?}",
            report.status
        ),
    }
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

#[tokio::test]
async fn an_exists_far_above_the_truth_finishes_and_a_huge_one_is_refused_before_any_fetch() {
    let env = scan_env(1_000, 1_500, 72).await;
    env.fake.set_faults(vec![Fault::ExistsLie {
        reported: 5_000_000,
    }]);
    let report = within(60, "scan", scan(&env, opts())).await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(report.status.messages_done, 1_000);
    assert_eq!(report.status.messages_total, Some(5_000_000));
    assert_eq!(
        report.status.percent, 100,
        "100 when done, whatever the estimate said"
    );
    env.finish().await;

    for reported in [10_000_001_u32, u32::MAX] {
        let env = scan_env(1_000, 1_500, 73).await;
        env.fake.set_faults(vec![Fault::ExistsLie { reported }]);
        let error = env
            .engine
            .start_scan(AccountRef::Id(1), opts())
            .await
            .expect_err("too large");
        if reported == 10_000_001 {
            assert!(
                matches!(error, EngineError::Scan(ScanProblem::MailboxTooLarge)),
                "{reported}: {error:?}"
            );
            assert_eq!(error.code(), "scanRefused");
        } else {
            // u32::MAX is refused one layer earlier, by the EXAMINE validation of step 3.
            assert!(
                ["scanRefused", "imapProtocol"].contains(&error.code()),
                "{reported}: {error:?}"
            );
        }
        assert!(env.fake.fetch_log().is_empty(), "nothing was fetched");
        env.fake.set_faults(Vec::new());
        env.finish().await;
    }
}

#[tokio::test]
async fn exists_exactly_at_the_cap_is_accepted() {
    // 10,000,000 is allowed; only a plan of more than 200,000 chunks (or more rows) refuses it. The windows of a
    // 1,000-UID mailbox that claims 10M messages are few, so this must start and finish.
    let env = scan_env(500, 800, 74).await;
    env.fake.set_faults(vec![Fault::ExistsLie {
        reported: 10_000_000,
    }]);
    let report = within(120, "scan", scan(&env, opts())).await;
    match report {
        Ok(r) => assert_eq!(r.status.messages_done, 500),
        Err(e) => panic!("EXISTS 10,000,000 is inside the documented cap: {e:?}"),
    }
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

// ---------------------------------------------------------------------------------------------------------------
// Options out of range: never a panic, never a hang
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn options_outside_the_documented_ranges_neither_panic_nor_hang() {
    for (connections, chunk) in [
        (0_u8, 50_u32),
        (11, 50),
        (255, 50),
        (2, 0),
        (2, 1),
        (2, 49),
        (2, 10_001),
        (2, u32::MAX),
    ] {
        let env = scan_env(600, 900, 81).await;
        let mut o = opts();
        o.connections = connections;
        o.chunk_messages = chunk;
        let result = within(
            60,
            &format!("connections {connections} chunk {chunk}"),
            async {
                match env.engine.start_scan(AccountRef::Id(1), o).await {
                    Ok(h) => h.wait().await,
                    Err(e) => Err(e),
                }
            },
        )
        .await;
        match result {
            Ok(report) => {
                assert_eq!(
                    report.status.phase,
                    ScanPhase::Done,
                    "{connections}/{chunk}"
                );
                assert_eq!(report.status.messages_done, 600, "{connections}/{chunk}");
                assert!(
                    env.fake.max_concurrent_connections() <= 11,
                    "the documented maximum is 10 (+ control)"
                );
                assert!(
                    report.status.connections_target <= 10,
                    "{connections}/{chunk}: {:?}",
                    report.status
                );
                assert_rows_match(&env, &reload(&env), &env.fake.existing_uids(FAKE_ALL_MAIL));
            }
            Err(e) => {
                // A refusal is fine; it must be a typed one.
                assert!(!e.code().is_empty());
            }
        }
        env.finish().await;
    }
}

#[tokio::test]
async fn the_connection_cap_holds_at_one_and_at_ten() {
    for n in [1_u8, 10] {
        let env = scan_env(3_000, 4_500, 82).await;
        let mut o = opts();
        o.connections = n;
        o.chunk_messages = 50;
        let report = scan(&env, o).await.unwrap();
        assert_eq!(report.status.phase, ScanPhase::Done);
        assert!(
            env.fake.max_concurrent_connections() <= u32::from(n) + 1,
            "{n} connections allowed (plus the control connection), {} seen",
            env.fake.max_concurrent_connections()
        );
        assert!(report.status.connections_target <= n);
        env.finish().await;
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Sparse and empty UID spaces
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn very_sparse_mailboxes_and_empty_windows_complete_exactly() {
    for (exists, uid_next, seed) in [
        (1_u32, 2_u32, 1_u64),
        (1, 1_000_000, 2),
        (5, 100_000, 3),
        (0, 1_000_000, 4),
        (2_000, 2_001, 5),
        (999, 1_000, 6),
        (20, 25_001, 7),
    ] {
        let env = scan_env(exists, uid_next, seed).await;
        let mut o = opts();
        o.chunk_messages = 50;
        let report = within(120, "sparse scan", scan(&env, o)).await.unwrap();
        let ctx = format!("exists {exists} uid_next {uid_next}");
        assert_eq!(report.status.phase, ScanPhase::Done, "{ctx}");
        assert_eq!(report.status.messages_done, u64::from(exists), "{ctx}");
        assert_eq!(report.status.chunks_failed, 0, "{ctx}");
        assert!(report.summary.complete, "{ctx}");
        assert_eq!(report.status.percent, 100, "{ctx}");
        let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
        assert_rows_match(&env, &reload(&env), &uids);
        // The windows tile 1..=UIDNEXT-1 exactly once (spec 6.3), whatever the density.
        let mut covered = 0_u64;
        let mut log = env.fake.fetch_log();
        log.sort_by_key(|f| f.lo);
        let mut next = 1_u64;
        for f in &log {
            assert_eq!(
                u64::from(f.lo),
                next,
                "{ctx}: a gap or an overlap before {}",
                f.lo
            );
            next = u64::from(f.hi) + 1;
            covered += u64::from(f.hi - f.lo) + 1;
            assert!(
                f.hi - f.lo < 10_000,
                "{ctx}: a window of at most 10,000 UIDs"
            );
        }
        assert_eq!(covered, u64::from(uid_next - 1), "{ctx}");
        env.fake.assert_ranges_disjoint();
        env.finish().await;
    }
}

#[tokio::test]
async fn a_window_never_exceeds_ten_thousand_uids_even_at_the_largest_uid_space() {
    let env = scan_env(100, 2_000_001, 9).await;
    let mut o = opts();
    o.connections = 8;
    let report = within(180, "huge uid space", scan(&env, o)).await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(report.status.messages_done, 100);
    assert_eq!(
        report.status.chunks_total, 200,
        "2,000,000 UIDs in windows of 10,000"
    );
    env.finish().await;
}

// ---------------------------------------------------------------------------------------------------------------
// Poisoned messages: every kind, no wrong row (I11)
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn every_poison_kind_ends_without_a_wrong_row_and_without_a_panic() {
    for kind in [
        PoisonKind::Garbage,
        PoisonKind::DuplicateUid,
        PoisonKind::OutOfRangeUid,
        PoisonKind::BadNumber,
        PoisonKind::UnknownItem,
        PoisonKind::OversizeLiteral,
    ] {
        let env = scan_env(1_200, 1_800, 91).await;
        let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
        let poison = uids[600];
        env.fake
            .set_faults(vec![Fault::PoisonUid { uid: poison, kind }]);
        let report = within(120, &format!("{kind:?}"), scan(&env, opts()))
            .await
            .expect("a poisoned message never fails the scan");
        let st = &report.status;
        assert_eq!(st.phase, ScanPhase::Done, "{kind:?}: {st:?}");
        let model = reload(&env);
        // Whatever the kind, every stored row equals the ground truth, with no duplicate and no stranger.
        let got = resolved(&model);
        for uid in got.keys() {
            assert!(uids.contains(uid), "{kind:?}: stranger uid {uid}");
        }
        let present: Vec<u32> = got.keys().copied().collect();
        let mut truth_checked = model;
        // `assert_rows_match` compares a model to a list of UIDs: give it exactly the stored ones.
        assert_rows_match(&env, &truth_checked, &present);
        truth_checked = reload(&env);
        assert_eq!(
            u64::from(truth_checked.len()),
            st.messages_done,
            "{kind:?}: counted = stored"
        );
        match kind {
            PoisonKind::Garbage => {
                assert!(
                    !present.contains(&poison),
                    "Garbage: the poisoned message is never delivered"
                );
                assert!(st.skipped_messages >= 1, "and counted: {st:?}");
            }
            PoisonKind::UnknownItem | PoisonKind::DuplicateUid | PoisonKind::OutOfRangeUid => {
                assert_eq!(
                    present.len(),
                    1_200,
                    "{kind:?}: a tolerated oddity costs no message"
                );
                assert_eq!(st.chunks_failed, 0, "{kind:?}");
            }
            PoisonKind::BadNumber => {
                assert!(
                    !present.contains(&poison),
                    "BadNumber: the message with a bad size is skipped"
                );
                assert!(st.skipped_messages >= 1, "and counted: {st:?}");
            }
            PoisonKind::OversizeLiteral => {
                assert_eq!(
                    st.chunks_failed, 1,
                    "{kind:?}: the chunk fails after four attempts: {st:?}"
                );
                assert!(!report.summary.complete);
            }
            _ => {}
        }
        env.fake.set_faults(Vec::new());
        env.finish().await;
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Daily budget edges (I15)
// ---------------------------------------------------------------------------------------------------------------

static CLOCK: AtomicI64 = AtomicI64::new(0);
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn clock() -> i64 {
    CLOCK.load(Ordering::SeqCst)
}

const DAY: u32 = 20_100;

fn at(day: u32, secs: i64) {
    CLOCK.store(i64::from(day) * 86_400 + secs, Ordering::SeqCst);
}

#[tokio::test]
async fn a_limit_below_one_chunk_stops_at_once_with_nothing_downloaded() {
    let _s = SERIAL.lock().await;
    at(DAY, 100);
    // One 50-message chunk is estimated at 50 x 400 B (`DEFAULT_BYTES_PER_MESSAGE`) = 20,000 B and a chunk starts
    // only when it fits in 90 % of the limit: any limit below 20,000 / 0.9 = 22,222 B must stop the scan at once.
    for limit in [0_u64, 1, 1_000, 22_000] {
        let env = scan_env(800, 1_200, 5).await;
        let mut o = opts();
        o.unix_clock = clock;
        o.daily_limit_bytes = limit;
        let report = within(30, "tiny limit", scan(&env, o))
            .await
            .expect("a budget stop is not an error");
        let st = &report.status;
        assert_eq!(st.phase, ScanPhase::Stopped, "limit {limit}: {st:?}");
        assert_eq!(
            st.stop_reason,
            Some(ScanStopReason::DailyBudget),
            "limit {limit}"
        );
        assert_eq!(st.messages_done, 0, "limit {limit}");
        // The control connection (LIST, EXAMINE) is not a chunk: a few KiB of handshake are unavoidable.
        assert!(
            st.bytes_downloaded <= limit.max(16 * 1024),
            "limit {limit}: {} bytes",
            st.bytes_downloaded
        );
        assert_eq!(st.daily_limit_bytes, limit);
        assert!(
            env.fake.fetch_log().is_empty(),
            "limit {limit}: not one FETCH may be sent"
        );
        env.finish().await;
    }
}

#[tokio::test]
async fn bytes_already_used_today_count_against_the_budget_and_the_next_day_does_not() {
    let _s = SERIAL.lock().await;
    at(DAY, 100);
    let env = scan_env(800, 1_200, 6).await;
    {
        let mut store = Store::open(&env.db).unwrap();
        store.add_imap_bytes(1, DAY, 9_500_000).unwrap(); // other WhosMailing runs today
    }
    let mut o = opts();
    o.unix_clock = clock;
    o.daily_limit_bytes = 10_000_000; // 90 % = 9,000,000, already passed
    let report = scan(&env, o.clone()).await.unwrap();
    assert_eq!(report.status.stop_reason, Some(ScanStopReason::DailyBudget));
    assert_eq!(
        report.status.bytes_today,
        9_500_000 + report.status.bytes_downloaded,
        "the status shows today's total, not only this run"
    );
    assert!(
        report.status.bytes_downloaded < 16 * 1024,
        "only the control connection downloaded"
    );
    assert!(env.fake.fetch_log().is_empty());
    at(DAY + 1, 100);
    let next = scan(&env, o).await.unwrap();
    assert_eq!(next.status.phase, ScanPhase::Done);
    assert_eq!(
        next.status.bytes_today, next.status.bytes_downloaded,
        "a fresh day starts at zero"
    );
    env.finish().await;
}

#[tokio::test]
async fn a_day_change_in_the_middle_of_a_run_loses_no_byte_of_the_counter() {
    let _s = SERIAL.lock().await;
    at(DAY, 86_390);
    let env = scan_env(2_000, 3_000, 7).await;
    env.fake.set_faults(vec![Fault::FetchDelay(5)]);
    let mut o = opts();
    o.unix_clock = clock;
    o.connections = 2;
    let handle = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
    while handle.status().messages_done < 600 && handle.status().phase == ScanPhase::Scanning {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    at(DAY + 1, 5); // midnight passes
    let report = within(60, "scan", handle.wait()).await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done);
    let store = Store::open_read_only(&env.db).unwrap();
    let total = store.imap_bytes(1, DAY).unwrap() + store.imap_bytes(1, DAY + 1).unwrap();
    assert_eq!(
        total, report.status.bytes_downloaded,
        "I15: every downloaded byte is recorded, on one day or the other"
    );
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

#[tokio::test]
async fn the_bytes_of_failed_attempts_are_recorded_too() {
    let _s = SERIAL.lock().await;
    at(DAY, 100);
    let env = scan_env(1_500, 2_250, 8).await;
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    env.fake.set_faults(vec![
        Fault::DropMidFetch {
            after_messages: 25,
            times: 6,
        },
        Fault::PoisonUid {
            uid: uids[400],
            kind: PoisonKind::OversizeLiteral,
        },
    ]);
    let mut o = opts();
    o.unix_clock = clock;
    let report = scan(&env, o).await.unwrap();
    let sent_by_fake: u64 = env.fake.fetch_log().iter().map(|f| f.bytes).sum();
    let store = Store::open_read_only(&env.db).unwrap();
    let recorded = store.imap_bytes(1, DAY).unwrap();
    assert_eq!(recorded, report.status.bytes_downloaded);
    assert!(
        recorded >= sent_by_fake / 2,
        "the failed attempts were downloaded and must be counted: recorded {recorded}, the fake sent {sent_by_fake} in FETCH answers"
    );
    assert!(report.status.chunks_failed <= 1);
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

// ---------------------------------------------------------------------------------------------------------------
// Status invariants, sampled while the scan runs, and the wire shape
// ---------------------------------------------------------------------------------------------------------------

fn phase_rank(p: ScanPhase) -> u8 {
    match p {
        ScanPhase::Idle => 0,
        ScanPhase::Connecting => 1,
        ScanPhase::Planning => 2,
        ScanPhase::Scanning => 3,
        ScanPhase::Finishing => 4,
        ScanPhase::Done | ScanPhase::Stopped | ScanPhase::Failed => 5,
    }
}

#[tokio::test]
async fn sampled_every_millisecond_the_status_never_breaks_an_invariant() {
    let env = scan_env(5_000, 7_500, 11).await;
    env.fake.set_faults(vec![Fault::FetchDelay(1)]);
    let mut o = opts();
    o.connections = 5;
    let handle = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
    let live = handle.model();
    let mut prev: Option<ScanStatus> = None;
    let mut samples = 0;
    let mut pointer_changes = 0;
    let mut last_ptr = live.read().unwrap().columns().uid().as_ptr();
    let mut max_chunk_rows = 0_u64;
    let t0 = Instant::now();
    loop {
        let st = handle.status();
        samples += 1;
        // Model first, then status: the status counters advance after the commit, so the model can be ahead of
        // the status by at most one chunk per writer, never behind.
        let (len, ptr) = {
            let m = live.read().unwrap();
            (u64::from(m.len()), m.columns().uid().as_ptr())
        };
        let after = handle.status();
        max_chunk_rows = max_chunk_rows.max(
            env.fake
                .fetch_log()
                .iter()
                .map(|f| u64::from(f.messages_sent))
                .max()
                .unwrap_or(0),
        );
        if ptr != last_ptr {
            pointer_changes += 1;
            last_ptr = ptr;
        }
        assert!(
            st.messages_done <= len,
            "committed rows ({}) can never exceed the live model ({len})",
            st.messages_done
        );
        assert!(
            len <= after.messages_done + max_chunk_rows * 2,
            "the model ({len}) is ahead of the committed count ({}) by more than one chunk",
            after.messages_done
        );
        assert!(st.percent <= 100);
        if matches!(
            st.phase,
            ScanPhase::Scanning | ScanPhase::Connecting | ScanPhase::Planning
        ) {
            assert!(st.percent <= 99, "100 % is reserved for done: {st:?}");
        }
        assert!(st.chunks_done <= st.chunks_total, "{st:?}");
        assert!(st.connections_target <= 5, "{st:?}");
        assert!(
            st.error.is_none() || st.phase == ScanPhase::Failed,
            "{st:?}"
        );
        assert!(
            st.stop_reason.is_none() || st.phase == ScanPhase::Stopped,
            "{st:?}"
        );
        assert!(st.messages_total.is_none_or(|t| t == 5_000), "{st:?}");
        if let Some(p) = &prev {
            assert!(
                st.messages_done >= p.messages_done,
                "messages_done went backwards"
            );
            assert!(
                st.chunks_done >= p.chunks_done,
                "chunks_done went backwards"
            );
            assert!(
                st.bytes_downloaded >= p.bytes_downloaded,
                "bytes went backwards"
            );
            assert!(st.elapsed_secs >= p.elapsed_secs, "elapsed went backwards");
            assert!(
                phase_rank(st.phase) >= phase_rank(p.phase),
                "{:?} then {:?}",
                p.phase,
                st.phase
            );
            assert!(
                st.resumed == p.resumed && st.restarted == p.restarted,
                "flags changed during a run"
            );
        }
        let terminal = matches!(
            st.phase,
            ScanPhase::Done | ScanPhase::Stopped | ScanPhase::Failed
        );
        prev = Some(st);
        if terminal {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(120),
            "the scan does not end"
        );
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let report = handle.wait().await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert!(samples > 20, "{samples} samples");
    assert_eq!(
        pointer_changes, 0,
        "fragile point 7: the pre-reserve keeps the columns in place ({pointer_changes} moves)"
    );
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

#[tokio::test]
async fn the_status_and_report_serialize_with_exactly_the_documented_keys() {
    let env = scan_env(400, 600, 12).await;
    let report = scan(&env, opts()).await.unwrap();
    let status = serde_json::to_value(&report.status).unwrap();
    let keys: BTreeSet<&str> = status
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let want: BTreeSet<&str> = [
        "phase",
        "accountId",
        "elapsedSecs",
        "messagesTotal",
        "messagesDone",
        "percent",
        "chunksTotal",
        "chunksDone",
        "chunksFailed",
        "bytesDownloaded",
        "bytesToday",
        "dailyLimitBytes",
        "messagesPerSec",
        "etaSecs",
        "connectionsActive",
        "connectionsTarget",
        "throttledForSecs",
        "resumed",
        "restarted",
        "skippedMessages",
        "droppedLabels",
        "stopReason",
        "error",
        // Step 5 (spec 05 section 9): the run kind, the commit counter and the sync counters.
        "kind",
        "revision",
        "sync",
        // Step 6 (spec 06 section 10): the attachments counters, null for a scan.
        "attachments",
        // Step 7 (spec 07 section 9): the Trash move counters, null for a scan.
        "trash",
    ]
    .into_iter()
    .collect();
    assert_eq!(
        keys, want,
        "spec 04 section 8.1 and spec 05 section 9: Option is always serialized, no extra field"
    );
    assert_eq!(status["phase"], "done");
    assert_eq!(status["kind"], "scan");
    assert!(status["sync"].is_null(), "a scan has no sync counters");
    assert!(
        status["revision"].as_u64().is_some_and(|r| r > 0),
        "every chunk commit moves it"
    );
    assert!(
        status["stopReason"].is_null() && status["error"].is_null() && status["etaSecs"].is_null()
    );
    let summary = serde_json::to_value(report.summary).unwrap();
    let keys: BTreeSet<&str> = summary
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let want: BTreeSet<&str> = [
        "messages",
        "complete",
        "lastScanAt",
        "lastSyncAt",
        // Step 6: the completion time of the last attachments pass.
        "attachmentsDoneAt",
        "chunksPending",
        "chunksFailed",
        // Step 7: the Trash move result, null for a scan.
        "trash",
    ]
    .into_iter()
    .collect();
    assert_eq!(keys, want);
    assert!(summary["lastSyncAt"].is_null(), "a scan never sets it");
    // No float anywhere, and nothing that looks like a path, a token or a server string.
    let text = format!("{status} {summary}");
    for needle in [
        concat!("ya", "29."),
        "1//",
        "Bearer",
        "[Gmail]",
        "All Mail",
        ".db",
        "imap.gmail",
        "127.0.0.1",
        "\\\\",
    ] {
        assert!(
            !text.contains(needle),
            "the report holds {needle:?}: {text}"
        );
    }
    for (_, v) in status.as_object().unwrap() {
        assert!(
            !v.is_f64() || v.as_f64().is_none_or(|f| f.fract() == 0.0),
            "a float on the wire: {v}"
        );
    }
    env.finish().await;
}

#[tokio::test]
async fn a_stopped_and_a_failed_status_carry_their_reason_and_only_theirs() {
    let env = scan_env(2_000, 3_000, 13).await;
    env.fake.set_faults(vec![Fault::Throttled {
        after_fetches: 1,
        count: 1_000,
    }]);
    let stopped = scan(&env, opts()).await.unwrap();
    let st = serde_json::to_value(&stopped.status).unwrap();
    assert_eq!(st["phase"], "stopped");
    assert_eq!(st["stopReason"], "throttled");
    assert!(st["error"].is_null());
    env.fake.set_faults(vec![Fault::ExistsLie { reported: 1 }]);
    let failed = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap()
        .wait()
        .await;
    assert!(failed.is_err());
    let st = serde_json::to_value(env.engine.scan_status()).unwrap();
    assert_eq!(st["phase"], "failed");
    assert!(st["stopReason"].is_null());
    assert_eq!(st["error"]["code"], "imapProtocol");
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

// ---------------------------------------------------------------------------------------------------------------
// The lock and the single-scan rule (I13)
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_second_engine_on_the_same_database_gets_busy_and_the_first_scan_is_untouched() {
    let env = scan_env(2_000, 3_000, 21).await;
    env.fake.set_faults(vec![Fault::FetchDelay(4)]);
    let handle = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap();
    let other = second_engine(&env);
    for _ in 0..3 {
        let error = other
            .start_scan(AccountRef::Id(1), opts())
            .await
            .expect_err("the database is in use");
        assert!(matches!(error, EngineError::DatabaseBusy), "{error:?}");
        assert_eq!(error.code(), "busy");
    }
    assert_ne!(
        other.scan_status().phase,
        ScanPhase::Scanning,
        "the other engine runs nothing"
    );
    // The same engine says scanBusy, not busy.
    let again = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .expect_err("already running");
    assert_eq!(again.code(), "scanBusy", "{again:?}");
    let report = within(60, "the first scan", handle.wait()).await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done);
    env.fake.set_faults(Vec::new());
    // The lock is free again: the other engine can scan now.
    let report = other
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap()
        .wait()
        .await
        .unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done);
    // The first scan is complete, so this run is a sync (spec 05 D1): nothing had changed.
    assert_eq!(report.status.kind, whosmailing_bridge::ScanKind::Sync);
    assert!(report.status.sync.is_some_and(|s| s.up_to_date));
    env.finish().await;
}

#[tokio::test]
async fn the_lock_is_held_for_the_whole_scan_and_free_the_moment_it_ends() {
    let env = scan_env(1_500, 2_250, 22).await;
    env.fake.set_faults(vec![Fault::FetchDelay(4)]);
    let handle = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap();
    for _ in 0..5 {
        assert!(
            DbLock::acquire(&env.db).is_err(),
            "the lock must be held while the scan runs"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    handle.cancel();
    handle.wait().await.unwrap();
    drop(DbLock::acquire(&env.db).expect("free after wait()"));
    // Also after a failure.
    env.fake.set_faults(vec![Fault::ExistsLie { reported: 1 }]);
    let mut again = opts();
    again.restart = true;
    let failed = env
        .engine
        .start_scan(AccountRef::Id(1), again)
        .await
        .unwrap()
        .wait()
        .await;
    assert!(failed.is_err());
    drop(DbLock::acquire(&env.db).expect("free after a failed scan"));
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

#[tokio::test]
async fn a_dropped_handle_does_not_leave_a_scan_that_never_ends_or_a_lock_that_never_frees() {
    let env = scan_env(1_000, 1_500, 23).await;
    let handle = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap();
    drop(handle);
    let t0 = Instant::now();
    loop {
        let st = env.engine.scan_status();
        if matches!(
            st.phase,
            ScanPhase::Done | ScanPhase::Stopped | ScanPhase::Failed
        ) {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "status stays {:?} after the handle was dropped",
            st.phase
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let t0 = Instant::now();
    while DbLock::acquire(&env.db).is_err() {
        assert!(
            t0.elapsed() < Duration::from_secs(30),
            "the lock outlives the scan of a dropped handle"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    env.finish().await;
}

#[tokio::test]
async fn logout_and_unknown_accounts_during_and_around_a_scan() {
    let env = scan_env(1_500, 2_250, 24).await;
    for account in [
        AccountRef::Id(0),
        AccountRef::Id(2),
        AccountRef::Id(u32::MAX),
        AccountRef::Email("nobody@gmail.com".into()),
    ] {
        let error = env
            .engine
            .start_scan(account, opts())
            .await
            .expect_err("no such account");
        assert_eq!(error.code(), "accountNotFound");
    }
    assert!(env.engine.scan_summary(AccountRef::Id(77)).await.is_err());
    env.fake.set_faults(vec![Fault::FetchDelay(4)]);
    let handle = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap();
    let during = env.engine.logout(AccountRef::Id(1)).await;
    assert_eq!(
        during.expect_err("refused during a scan").code(),
        "scanBusy"
    );
    assert!(
        env.stored_token(EMAIL).is_some(),
        "a refused logout deleted nothing"
    );
    handle.cancel();
    handle.wait().await.unwrap();
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

// ---------------------------------------------------------------------------------------------------------------
// Hostile planned chunks (a database written by someone else)
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn hostile_planned_chunks_never_panic_hang_or_store_a_stranger() {
    let hostile: &[(&str, &[(u32, u32)])] = &[
        ("zero lo", &[(0, 10), (11, 3_000)]),
        ("far beyond uidnext", &[(1, 3_000), (1_000_000, 1_000_050)]),
        ("wider than 100,000", &[(1, 5_000_000)]),
        (
            "top of the uid space",
            &[(1, 3_000), (u32::MAX - 5, u32::MAX)],
        ),
        ("single uid chunks", &[(1, 1), (2, 2), (3, 3), (4, 3_000)]),
    ];
    for (name, chunks) in hostile {
        let env = scan_env(2_000, 3_000, 33).await;
        scan(&env, opts()).await.unwrap();
        let uidvalidity = {
            let store = Store::open_read_only(&env.db).unwrap();
            store.list_mailboxes().unwrap()[0].state.uidvalidity
        };
        {
            let mut store = Store::open(&env.db).unwrap();
            store.reset_mailbox(0).unwrap();
            store.plan_chunks(0, uidvalidity, chunks).unwrap();
        }
        let result = within(90, name, async {
            match env.engine.start_scan(AccountRef::Id(1), opts()).await {
                Ok(h) => h.wait().await,
                Err(e) => Err(e),
            }
        })
        .await;
        let status = env.engine.scan_status();
        assert!(
            matches!(
                status.phase,
                ScanPhase::Done | ScanPhase::Stopped | ScanPhase::Failed
            ),
            "{name}: the status is stuck at {:?}",
            status.phase
        );
        if let Err(e) = &result {
            assert!(!e.code().is_empty(), "{name}");
        }
        let model = reload(&env);
        let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
        let stored: Vec<u32> = model.columns().uid().to_vec();
        let unique: BTreeSet<u32> = stored.iter().copied().collect();
        assert_eq!(
            unique.len(),
            stored.len(),
            "{name}: duplicate rows in the database"
        );
        for u in &stored {
            assert!(uids.contains(u), "{name}: stranger uid {u}");
        }
        assert_rows_match(&env, &model, &stored);
        drop(DbLock::acquire(&env.db).expect("the lock is released"));
        env.finish().await;
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Refusals: the status they leave behind (the UI polls it), and a refused scan sends no write
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_hidden_all_mail_leaves_a_terminal_status_and_no_connection_beyond_the_control_one() {
    let config = FakeConfig::default().account(FakeAccount::with_profile(
        EMAIL,
        Locale::En,
        Profile::HiddenAll,
    ));
    let env = scan_env_with(config, |_| {}).await;
    let before = env.fake.imap_connections();
    let error = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .expect_err("refused");
    assert_eq!(error.code(), "scanRefused");
    assert!(
        env.fake.imap_connections() <= before + 1,
        "only the control connection was opened"
    );
    assert!(env.fake.fetch_log().is_empty());
    let st = env.engine.scan_status();
    assert!(
        matches!(st.phase, ScanPhase::Failed | ScanPhase::Idle),
        "the UI polls this: {:?}",
        st.phase
    );
    assert_eq!(st.messages_done, 0);
    // A later scan on a working account of the same engine is possible (the refusal did not wedge the slot).
    env.finish().await;
}

#[tokio::test]
async fn a_scan_of_a_mailbox_with_a_layout_never_changes_the_mailbox() {
    let env = scan_env(2_500, 3_750, 34).await;
    let digest = env.fake.mailbox_digest(FAKE_ALL_MAIL);
    let seen_before = env.fake.existing_uids(FAKE_ALL_MAIL);
    let mut o = opts();
    o.connections = 6;
    scan(&env, o.clone()).await.unwrap();
    o.restart = true;
    scan(&env, o).await.unwrap();
    assert_eq!(env.fake.mailbox_digest(FAKE_ALL_MAIL), digest);
    assert_eq!(env.fake.existing_uids(FAKE_ALL_MAIL), seen_before);
    for f in env.fake.fetch_log() {
        assert!(f.items_exact);
        assert!(!f.sets_seen);
    }
    for c in env.fake.commands() {
        assert!(
            ![
                "SELECT",
                "STORE",
                "UID STORE",
                "COPY",
                "UID COPY",
                "MOVE",
                "UID MOVE",
                "EXPUNGE",
                "UID EXPUNGE",
                "APPEND",
                "FETCH",
                "SEARCH",
                "UID SEARCH"
            ]
            .contains(&c.verb.as_str()),
            "forbidden verb on the wire: {c:?}"
        );
    }
    env.finish().await;
}

#[tokio::test]
async fn a_held_lock_is_busy_before_any_network_io() {
    let env = scan_env(500, 800, 25).await;
    let connections_before = env.fake.imap_connections();
    let held = DbLock::acquire(&env.db).unwrap();
    for _ in 0..3 {
        let error = env
            .engine
            .start_scan(AccountRef::Id(1), opts())
            .await
            .expect_err("busy");
        assert!(matches!(error, EngineError::DatabaseBusy), "{error:?}");
        assert_eq!(error.code(), "busy");
    }
    assert_eq!(
        env.fake.imap_connections(),
        connections_before,
        "I13: the lock comes before any connection"
    );
    assert!(env.fake.fetch_log().is_empty());
    drop(held);
    let report = scan(&env, opts()).await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done);
    env.finish().await;
}

// ---------------------------------------------------------------------------------------------------------------
// Connection life: recycling, timeouts, a revoked grant, two accounts, localized names
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn connections_older_than_the_maximum_age_are_recycled_without_losing_a_row() {
    let env = scan_env(2_000, 3_000, 41).await;
    env.fake.set_faults(vec![Fault::FetchDelay(3)]);
    let mut o = opts();
    o.connections = 2;
    o.timeouts.connection_max_age = Duration::from_millis(40);
    let report = within(120, "recycling scan", scan(&env, o)).await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done, "{:?}", report.status);
    assert_eq!(report.status.chunks_failed, 0);
    assert!(
        env.fake.imap_connections() > 3 + 2,
        "D10: workers reconnect between chunks once their connection is old ({} connections in all)",
        env.fake.imap_connections()
    );
    assert_rows_match(&env, &reload(&env), &env.fake.existing_uids(FAKE_ALL_MAIL));
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

async fn silent_server_outcome(
    env: &Env,
    o: ScanOptions,
) -> Result<whosmailing_engine::ScanReport, EngineError> {
    let started = Instant::now();
    let outcome = within(90, "silent server", scan(env, o)).await;
    assert!(started.elapsed() < Duration::from_secs(60));
    let st = env.engine.scan_status();
    assert!(
        matches!(st.phase, ScanPhase::Done | ScanPhase::Failed),
        "{:?}",
        st.phase
    );
    outcome
}

#[tokio::test]
async fn a_silent_server_costs_bounded_time_and_a_typed_outcome_never_a_hang() {
    // The command timeout of the engine configuration (the one that is honoured today).
    let env = scan_env_with(scan_config(300, 450, 42), |cfg| {
        cfg.timeouts.command = Duration::from_millis(200)
    })
    .await;
    env.fake.set_faults(vec![Fault::FetchDelay(1_500)]);
    let mut o = opts();
    o.connections = 2;
    match silent_server_outcome(&env, o).await {
        Ok(report) => {
            // Every chunk timed out four times: all failed, none stored, never reported as complete.
            assert_eq!(report.status.phase, ScanPhase::Done);
            assert_eq!(
                report.status.chunks_failed, report.status.chunks_total,
                "{:?}",
                report.status
            );
            assert!(!report.summary.complete);
            assert_eq!(reload(&env).len(), 0);
        }
        Err(e) => assert!(
            ["networkUnavailable", "timeout", "imapProtocol"].contains(&e.code()),
            "{e:?}"
        ),
    }
    env.fake.set_faults(Vec::new());
    // The database is intact and the next run completes.
    let report = scan(&env, opts()).await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(report.status.messages_done, 300);
    assert!(report.summary.complete);
    env.finish().await;
}

/// QA4-3 (medium): `ScanTimeouts::idle` and `ScanTimeouts::fetch_total` (spec 04 sections 5.3 and 6.1: "deadline per
/// command 300 s (`ScanTimeouts::fetch_total`, engine-configurable)") are accepted and never read: a scan with a
/// 150 ms idle and a 400 ms command deadline waits for a FETCH that answers after 1.5 s and succeeds.
#[tokio::test]
async fn the_scan_timeouts_of_the_options_are_honoured() {
    let env = scan_env(300, 450, 42).await;
    env.fake.set_faults(vec![Fault::FetchDelay(1_500)]);
    let mut o = opts();
    o.connections = 2;
    o.timeouts.idle = Duration::from_millis(150);
    o.timeouts.fetch_total = Duration::from_millis(400);
    let outcome = silent_server_outcome(&env, o).await;
    let cut = match &outcome {
        Ok(report) => report.status.chunks_failed > 0,
        Err(_) => true,
    };
    assert!(
        cut,
        "the FETCH answered after 1.5 s was waited for in full: {outcome:?}"
    );
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

#[tokio::test]
async fn a_server_bye_in_the_middle_of_the_scan_is_a_reconnect_not_a_loss() {
    let env = scan_env(2_000, 3_000, 43).await;
    env.fake.set_faults(vec![Fault::FetchDelay(2)]);
    let mut o = opts();
    o.connections = 3;
    let handle = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
    while handle.status().messages_done < 200 && handle.status().phase == ScanPhase::Scanning {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    // The next command of whichever connection gets it is answered `* BYE` (once).
    env.fake.set_faults(vec![Fault::Bye, Fault::FetchDelay(2)]);
    let report = within(60, "scan", handle.wait()).await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done, "{:?}", report.status);
    assert_eq!(report.status.chunks_failed, 0);
    assert_rows_match(&env, &reload(&env), &env.fake.existing_uids(FAKE_ALL_MAIL));
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

#[tokio::test]
async fn a_grant_revoked_during_the_scan_fails_it_as_auth_revoked_with_the_progress_saved() {
    let env = scan_env(3_000, 4_500, 44).await;
    env.fake.set_faults(vec![Fault::FetchDelay(4)]);
    let mut o = opts();
    o.connections = 2;
    let handle = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
    while handle.status().messages_done < 300 && handle.status().phase == ScanPhase::Scanning {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    env.fake.revoke_grants(EMAIL);
    env.fake.expire_access_tokens(EMAIL);
    // Every connection dies, so every worker must authenticate again with the revoked grant.
    env.fake.set_faults(vec![Fault::DropMidFetch {
        after_messages: 3,
        times: 10_000,
    }]);
    let result = within(60, "revoked scan", handle.wait()).await;
    let error = result.expect_err("a revoked grant ends the scan");
    assert_eq!(error.code(), "authRevoked", "{error:?}");
    let st = env.engine.scan_status();
    assert_eq!(st.phase, ScanPhase::Failed);
    assert_eq!(st.error.map(|e| e.code), Some("authRevoked".to_owned()));
    assert_eq!(
        u64::from(reload(&env).len()),
        st.messages_done,
        "progress saved, nothing half written"
    );
    drop(DbLock::acquire(&env.db).expect("the lock is released"));
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

#[tokio::test]
async fn two_accounts_in_one_database_keep_their_rows_their_chunks_and_their_counters_apart() {
    let a_layout = MessageLayout::new(900, 1_400).seed(51);
    let b_layout = MessageLayout::new(600, 1_000).seed(52);
    let config = FakeConfig::default()
        .account(
            FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
                .with_scan_layout(a_layout),
        )
        .account(
            FakeAccount::with_profile("b@gmail.com", Locale::En, Profile::Standard)
                .with_scan_layout(b_layout),
        );
    let env = scan_env_with(config, |_| {}).await;
    env.login("b@gmail.com").await;
    let a = scan(&env, opts()).await.unwrap();
    assert_eq!(
        (a.status.phase, a.status.messages_done),
        (ScanPhase::Done, 900)
    );
    let b = env
        .engine
        .start_scan(AccountRef::Id(2), opts())
        .await
        .unwrap();
    let live = b.model();
    let b = b.wait().await.unwrap();
    assert_eq!(
        (b.status.phase, b.status.account_id, b.status.messages_done),
        (ScanPhase::Done, Some(2), 600)
    );
    assert!(
        !b.status.resumed,
        "account 2 has never been scanned: account 1's chunks are not its own"
    );
    assert_eq!(
        b.summary.messages, 600,
        "the summary of account 2 counts account 2"
    );
    let a_summary = env
        .engine
        .scan_summary(AccountRef::Id(1))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(a_summary.messages, 900);

    let model = reload(&env);
    assert_eq!(model.len(), 1_500);
    let c = model.columns();
    let mut per_src = BTreeMap::<u16, BTreeSet<u32>>::new();
    for row in 0..c.len() as usize {
        assert!(
            per_src
                .entry(c.src()[row])
                .or_default()
                .insert(c.uid()[row]),
            "a uid twice in one mailbox"
        );
    }
    assert_eq!(per_src.len(), 2, "two mailboxes: {:?}", per_src.keys());
    let want_a: BTreeSet<u32> = a_layout.build().uids().to_vec().into_iter().collect();
    let want_b: BTreeSet<u32> = b_layout.build().uids().to_vec().into_iter().collect();
    assert_eq!(
        per_src.get(&0),
        Some(&want_a),
        "mailbox 0 holds exactly account 1's messages"
    );
    assert_eq!(
        per_src.get(&1),
        Some(&want_b),
        "mailbox 1 holds exactly account 2's messages"
    );
    // The live model of the second scan also holds the first account (the treemap filters by sources).
    assert_eq!(live.read().unwrap().len(), 1_500);
    // Re-scanning the first leaves the second alone.
    let again = scan(&env, opts()).await.unwrap();
    assert_eq!(again.status.kind, whosmailing_bridge::ScanKind::Sync);
    assert!(again.status.sync.is_some_and(|s| s.up_to_date));
    assert_eq!(again.summary.messages, 900);
    assert_eq!(reload(&env).len(), 1_500);
    env.finish().await;
}

#[tokio::test]
async fn the_stored_mailbox_name_is_constant_whatever_the_language_of_the_account() {
    let fr = FakeConfig::default().account(
        FakeAccount::with_profile(EMAIL, Locale::Fr, Profile::Standard)
            .with_scan_layout(MessageLayout::new(500, 800).seed(61)),
    );
    let first = scan_env_with(fr, |_| {}).await;
    let report = scan(&first, opts()).await.unwrap();
    assert_eq!(report.status.messages_done, 500);
    let boxes = Store::open_read_only(&first.db)
        .unwrap()
        .list_mailboxes()
        .unwrap();
    assert_eq!(boxes.len(), 1);
    assert_eq!(
        boxes[0].name, "[Gmail]/All Mail",
        "D13: never the localized name"
    );
    assert_eq!(boxes[0].state.special_use.as_deref(), Some("all"));
    let db = first.db.clone();

    // The user switches Gmail to English: same mailbox, same UIDVALIDITY, nothing to download.
    let en = FakeConfig::default().account(
        FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
            .with_scan_layout(MessageLayout::new(500, 800).seed(61)),
    );
    let mut second = env_with(en, |cfg| cfg.db_path = db.clone()).await;
    second.db = db.clone();
    second.login(EMAIL).await;
    let report = scan(&second, opts()).await.unwrap();
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(
        report.status.kind,
        whosmailing_bridge::ScanKind::Sync,
        "the same mailbox, not a new one: a sync, not a scan"
    );
    assert!(!report.status.restarted);
    assert!(
        second.fake.fetch_log().is_empty(),
        "a language switch must not trigger a rescan"
    );
    let boxes = Store::open_read_only(&db)
        .unwrap()
        .list_mailboxes()
        .unwrap();
    assert_eq!(boxes.len(), 1, "no second mailbox row");
    second.finish().await;
    first.finish().await;
}

#[tokio::test]
async fn status_and_summary_calls_from_many_tasks_never_block_a_running_scan() {
    let env = scan_env(3_000, 4_500, 71).await;
    env.fake.set_faults(vec![Fault::FetchDelay(2)]);
    let engine = std::sync::Arc::new(env.engine);
    let handle = engine.start_scan(AccountRef::Id(1), opts()).await.unwrap();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut tasks = Vec::new();
    for i in 0..8 {
        let (engine, stop) = (engine.clone(), stop.clone());
        tasks.push(tokio::spawn(async move {
            let mut calls = 0_u32;
            while !stop.load(Ordering::Relaxed) {
                let st = engine.scan_status();
                assert!(st.percent <= 100);
                if i % 2 == 0 {
                    // Local and read-only: allowed while the writer runs.
                    let _ = engine.scan_summary(AccountRef::Id(1)).await;
                    let _ = engine.accounts().await;
                }
                calls += 1;
                tokio::task::yield_now().await;
            }
            calls
        }));
    }
    let report = within(120, "scan under load", handle.wait()).await.unwrap();
    stop.store(true, Ordering::Relaxed);
    for t in tasks {
        assert!(within(30, "a poller", t).await.unwrap() > 0);
    }
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(report.status.messages_done, 3_000);
    env.fake.set_faults(Vec::new());
    env.fake.assert_read_only();
    env.fake.assert_no_password_login();
    env.fake.shutdown().await;
}
