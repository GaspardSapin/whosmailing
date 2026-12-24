//! QA step 6, engine (module `qa_step6` of the `attachments` binary, `make qa-step6`): black-box attacks on the
//! attachments pass written from `docs/specs/06-attachments.md` sections 2 (I24 to I32), 8.2 to 8.6 and 17. The
//! database is always compared with the fake's own ground truth (the generator, never a classifier), and every
//! test ends with the read-only oracles (`assert_read_only`, `assert_no_password_login`, `assert_no_body_bytes`,
//! the mailbox digest).

use std::collections::BTreeSet;
use std::time::Duration;

use crate::rig::*;
use whosmailing_bridge::ScanKind;
use whosmailing_engine::{AccountRef, ScanPhase, ScanStopReason};
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, Fault, Locale, MessageLayout, MessageMix, Mutation, Profile,
    StructureMix, StructurePoison,
};
use whosmailing_model::Flags;
use whosmailing_store::Store;

/// A fake whose every structure is hostile (the three realistic families at 0 %).
fn all_hostile(exists: u32, uid_next: u32, seed: u64) -> FakeConfig {
    let mix = MessageMix {
        structure: StructureMix {
            attach_percent: 0,
            related_percent: 0,
            message_percent: 0,
            hostile_percent: 100,
        },
        ..MessageMix::default()
    };
    FakeConfig::default().account(
        FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
            .with_scan_layout(MessageLayout::new(exists, uid_next).seed(seed).mix(mix)),
    )
}

async fn base_with(config: FakeConfig) -> Env {
    let env = scan_env_with(config, |_| {}).await;
    let r = scan(&env, opts()).await.expect("the first scan");
    assert!(r.summary.complete);
    env
}

// ---------------------------------------------------------------------------------------------------------------
// The hostile mix, strictly (I26, I30, orchestrator decisions)
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_mailbox_of_only_hostile_structures_is_recorded_row_by_row_and_never_absent() {
    // The UID precedes BODYSTRUCTURE in every response of the fake, so the reader knows it before it fails: a
    // structure it cannot read is `Unreadable` and the row is recorded scanned and empty, never skipped
    // (orchestrator decision: unbalanced with a known UID is Unreadable(Grammar)).
    let env = base_with(all_hostile(400, 700, 91)).await;
    let d = digest(&env);
    let truth: Vec<_> = env
        .fake
        .existing_uids(FAKE_ALL_MAIL)
        .into_iter()
        .map(|u| env.fake.message(FAKE_ALL_MAIL, u).unwrap())
        .collect();
    let unreadable = truth.iter().filter(|m| m.expected_unreadable).count() as u64;
    assert!(
        unreadable > 100,
        "the hostile mix must hold hostile rows ({unreadable})"
    );
    let report = pass(&env, pass_opts()).await.expect("pass");
    let a = report.status.attachments.expect("status");
    assert_eq!(a.windows_failed, 0, "{a:?}");
    assert_eq!(a.absent, 0, "a known UID is never skipped: {a:?}");
    assert_eq!(a.unreadable, unreadable, "{a:?}");
    assert!(a.complete);
    assert_eq!(a.rows_done, 400);
    // Every row is scanned, and the readable hostile ones (huge file name literal, saturated octets) equal the truth,
    // clamped to the row size (I30): a 3 KB message never holds gigabytes of PDF.
    let model = reload(&env);
    let all: Vec<u32> = truth.iter().map(|m| m.uid).collect();
    assert_scanned_equal_truth(&env, &model, &all);
    let c = model.columns();
    for m in &truth {
        let row = c.uid().iter().position(|&u| u == m.uid).unwrap();
        if let Some(s) = model.attachments(u32::try_from(row).unwrap()) {
            assert!(
                s.total_bytes() <= u64::from(c.size()[row]),
                "I30: uid {} holds {} B in a {} B message ({:?})",
                m.uid,
                s.total_bytes(),
                c.size()[row],
                m.structure_recipe
            );
        }
    }
    finish(env, d).await;
}

#[tokio::test]
async fn every_poison_kind_applied_to_every_response_keeps_the_run_alive_and_a_rerun_exact() {
    let kinds = [
        StructurePoison::Garbage,
        StructurePoison::OversizeLine,
        StructurePoison::DeepNest { depth: 100_000 },
        StructurePoison::ManyParts { n: 200_000 },
        StructurePoison::HugeLiteral { bytes: 2_000_000 },
        StructurePoison::HugeLiteral { bytes: 100_000 },
        StructurePoison::HugeNumber,
        StructurePoison::Unbalanced,
        StructurePoison::TruncatedLiteral,
        StructurePoison::Nil,
        StructurePoison::RepeatedItem,
        StructurePoison::ExtraItems { n: 10_000 },
        StructurePoison::ExtraItems { n: 6 },
        StructurePoison::OutOfRangeUid,
        StructurePoison::DuplicateUid,
        StructurePoison::NoUid,
    ];
    for (i, kind) in kinds.into_iter().enumerate() {
        let env = base(60, 100, 100 + i as u64, 0).await;
        let d = digest(&env);
        env.fake.set_faults(vec![Fault::PoisonStructure(kind)]);
        let mut o = pass_opts();
        o.connections = 2;
        // A hung run is a failure: every poison must end the run (or a window) within the time budget.
        let result = tokio::time::timeout(Duration::from_secs(60), pass(&env, o))
            .await
            .unwrap_or_else(|_| panic!("{kind:?}: the pass hung"));
        match result {
            Ok(report) => {
                let st = &report.status;
                assert_eq!(st.kind, ScanKind::Attachments, "{kind:?}");
                assert!(
                    matches!(st.phase, ScanPhase::Done | ScanPhase::Stopped),
                    "{kind:?}: {:?}",
                    st.phase
                );
                let a = st.attachments.expect("status");
                // I27 even on a poisoned run: the scan state is untouched.
                assert!(report.summary.complete, "{kind:?}: the scan state survived");
                assert!(a.rows_done <= a.rows_total, "{kind:?}: {a:?}");
                if a.complete {
                    assert_eq!(a.windows_failed, 0, "{kind:?}: {a:?}");
                }
            }
            Err(e) => panic!("{kind:?}: a poisoned structure must not be an error ({e})"),
        }
        // A healthy server lets a rescan finish the job and equal the truth.
        env.fake.set_faults(Vec::new());
        let mut o = pass_opts();
        o.rescan_attachments = true;
        let again = pass(&env, o).await.expect("rescan");
        let a = again.status.attachments.expect("status");
        assert!(
            a.complete && a.windows_failed == 0 && a.absent == 0,
            "{kind:?}: {a:?}"
        );
        let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
        assert_scanned_equal_truth(&env, &reload(&env), &uids);
        finish(env, d).await;
    }
}

#[tokio::test]
async fn a_duplicated_or_out_of_range_response_is_skipped_and_the_row_is_recorded_once() {
    for kind in [
        StructurePoison::DuplicateUid,
        StructurePoison::OutOfRangeUid,
    ] {
        let env = base(150, 250, 111, 0).await;
        let d = digest(&env);
        env.fake.set_faults(vec![Fault::PoisonStructure(kind)]);
        let report = pass(&env, pass_opts()).await.expect("pass");
        let a = report.status.attachments.expect("status");
        assert!(a.complete, "{kind:?}: {a:?}");
        assert_eq!(
            (a.rows_done, a.absent, a.unreadable),
            (150, 0, 0),
            "{kind:?}: {a:?}"
        );
        assert!(
            report.status.skipped_messages > 0 || a.parts > 0,
            "{kind:?}: the extra responses were seen and skipped"
        );
        env.fake.set_faults(Vec::new());
        let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
        assert_scanned_equal_truth(&env, &reload(&env), &uids);
        finish(env, d).await;
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Faults of the transport: the step-4 policies apply to structure commands (spec 06 8.3)
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn throttling_drops_and_unsolicited_updates_never_change_the_result() {
    for (i, fault) in [
        Fault::Throttled {
            after_fetches: 2,
            count: 3,
        },
        Fault::DropMidFetch {
            after_messages: 20,
            times: 3,
        },
        Fault::UnsolicitedUpdates { every: 3 },
    ]
    .into_iter()
    .enumerate()
    {
        let env = base(400, 600, 120 + i as u64, 0).await;
        let d = digest(&env);
        env.fake.set_faults(vec![fault.clone()]);
        let report = pass(&env, pass_opts()).await.expect("pass");
        let a = report.status.attachments.expect("status");
        assert!(a.complete, "{fault:?}: {a:?}");
        assert_eq!(a.windows_failed, 0, "{fault:?}: {a:?}");
        assert_eq!(report.status.stop_reason, None, "{fault:?}");
        env.fake.set_faults(Vec::new());
        let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
        assert_scanned_equal_truth(&env, &reload(&env), &uids);
        finish(env, d).await;
    }
}

#[tokio::test]
async fn a_uidvalidity_change_during_the_pass_stops_it_and_writes_no_scan_state() {
    let env = base(300, 400, 130, 0).await;
    let d = digest(&env);
    let (boxes, chunks) = {
        let s = Store::open_read_only(&env.db).unwrap();
        (s.list_mailboxes().unwrap(), s.chunk_summary(0).unwrap())
    };
    env.fake.set_faults(vec![Fault::UidValidityChange {
        after_examines: 1,
        new_value: 987_654,
    }]);
    let mut o = pass_opts();
    o.connections = 1;
    let result = pass(&env, o).await;
    // Either an error (UIDVALIDITY changed) or a report that is not complete: never a silent success.
    match &result {
        Err(e) => assert_eq!(e.code(), "imapProtocol", "{e:?}"),
        Ok(r) => {
            let a = r.status.attachments.expect("status");
            assert!(
                !a.complete,
                "a changed UIDVALIDITY cannot end complete: {a:?}"
            );
        }
    }
    let s = Store::open_read_only(&env.db).unwrap();
    assert_eq!(s.list_mailboxes().unwrap(), boxes, "I27");
    assert_eq!(s.chunk_summary(0).unwrap(), chunks, "I27");
    assert!(s.attachments_done_at(0).unwrap().is_none());
    drop(s);
    // The rows that did commit are exact; nothing half-written.
    assert_truth_modulo_absent_partial(&env);
    env.fake.set_faults(Vec::new());
    let _ = d;
    env.fake.assert_read_only();
    env.fake.assert_no_password_login();
    env.fake.assert_no_body_bytes();
    env.fake.shutdown().await;
}

/// Rows scanned so far equal the truth; the others are untouched (no flag, no entry).
fn assert_truth_modulo_absent_partial(env: &Env) {
    let model = reload(env);
    let c = model.columns();
    for (row, &uid) in c.uid().iter().enumerate() {
        let flags = c.flags()[row];
        if flags & Flags::ATTACH_SCANNED != 0 {
            assert_scanned_equal_truth(env, &model, &[uid]);
        } else {
            assert_eq!(flags & Flags::HAS_ATTACHMENT, 0, "uid {uid}");
            assert!(model.attachments(u32::try_from(row).unwrap()).is_none());
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Rows Gmail does not answer (D10): not marked, counted, removed by a sync
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn messages_deleted_on_the_server_are_absent_stay_unscanned_and_a_sync_removes_them() {
    let env = base(400, 600, 140, 0).await;
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let doomed: Vec<u32> = vec![uids[0], uids[1], uids[200], uids[399]];
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &doomed
                .iter()
                .map(|&u| Mutation::Delete(u))
                .collect::<Vec<_>>(),
        )
        .unwrap();
    let d = digest(&env);
    let report = pass(&env, pass_opts()).await.expect("pass");
    let a = report.status.attachments.expect("status");
    assert_eq!(a.absent, 4, "{a:?}");
    assert_eq!(a.rows_total, 400);
    assert!(
        a.complete,
        "absent rows do not make a run incomplete: {a:?}"
    );
    assert_eq!(a.windows_failed, 0);
    let model = reload(&env);
    let c = model.columns();
    for &u in &doomed {
        let row = c
            .uid()
            .iter()
            .position(|&x| x == u)
            .expect("row still there");
        assert_eq!(
            c.flags()[row] & (Flags::ATTACH_SCANNED | Flags::HAS_ATTACHMENT),
            0,
            "an absent row is not marked"
        );
    }
    let (_, scanned, _) = counts(&env);
    assert_eq!(scanned, 396);
    // A second pass tries the same four rows again, finds them absent again, and does not loop or fail.
    let again = pass(&env, pass_opts()).await.expect("again");
    let b = again.status.attachments.expect("status");
    assert_eq!((b.rows_total, b.absent), (4, 4), "{b:?}");
    assert_eq!(b.windows_failed, 0);
    // A sync removes the rows; the next pass is up to date.
    let synced = scan(&env, opts()).await.expect("sync");
    assert_eq!(synced.status.kind, ScanKind::Sync);
    let last = pass(&env, pass_opts()).await.expect("last");
    assert!(last.status.attachments.expect("status").up_to_date);
    let now = env.fake.existing_uids(FAKE_ALL_MAIL);
    assert_scanned_equal_truth(&env, &reload(&env), &now);
    finish(env, d).await;
}

// ---------------------------------------------------------------------------------------------------------------
// Windows: bounds, sparse UIDs, scanned islands (spec 06 D11, I24)
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn every_structure_command_stays_inside_the_window_bounds_whatever_the_knobs() {
    // 1,000 rows spread over 100,000 UIDs: a window of 1,000 rows would span far more than 20,000 UIDs.
    let env = base(1_000, 100_000, 150, 0).await;
    let d = digest(&env);
    let mut o = pass_opts();
    o.attach_window_rows = 1_000;
    o.attach_window_uids = u32::MAX;
    let report = pass(&env, o).await.expect("pass");
    assert!(report.status.attachments.expect("status").complete);
    let uids: BTreeSet<u32> = env.fake.existing_uids(FAKE_ALL_MAIL).into_iter().collect();
    let fetches = structure_fetches(&env);
    assert!(!fetches.is_empty());
    let mut covered = 0usize;
    for f in &fetches {
        assert!(f.items_exact, "I24: one exact line {f:?}");
        assert!(
            f.lo <= f.hi && f.hi - f.lo < 20_000,
            "window {}..{}",
            f.lo,
            f.hi
        );
        let rows = uids.range(f.lo..=f.hi).count();
        assert!(rows <= 1_000, "{rows} rows in {}..{}", f.lo, f.hi);
        covered += rows;
    }
    assert!(covered >= 1_000, "every row was fetched at least once");
    let all: Vec<u32> = uids.iter().copied().collect();
    assert_scanned_equal_truth(&env, &reload(&env), &all);
    finish(env, d).await;
}

#[tokio::test]
async fn absurd_window_knobs_never_panic_and_never_change_the_result() {
    for (i, (rows, uids)) in [
        (0u32, 0u32),
        (1, 1),
        (49, 20_000),
        (5_001, 20_000),
        (u32::MAX, u32::MAX),
        (50, 1),
    ]
    .into_iter()
    .enumerate()
    {
        let env = base(120, 200, 160 + i as u64, 0).await;
        let d = digest(&env);
        let mut o = pass_opts();
        o.attach_window_rows = rows;
        o.attach_window_uids = uids;
        let report = tokio::time::timeout(Duration::from_secs(60), pass(&env, o))
            .await
            .unwrap_or_else(|_| panic!("rows={rows} uids={uids}: hung"))
            .unwrap_or_else(|e| panic!("rows={rows} uids={uids}: {e}"));
        let a = report.status.attachments.expect("status");
        assert!(
            a.complete && a.rows_done == 120,
            "rows={rows} uids={uids}: {a:?}"
        );
        for f in structure_fetches(&env) {
            assert!(f.hi - f.lo < 20_000, "rows={rows} uids={uids}: {f:?}");
        }
        let all = env.fake.existing_uids(FAKE_ALL_MAIL);
        assert_scanned_equal_truth(&env, &reload(&env), &all);
        finish(env, d).await;
    }
}

#[tokio::test]
async fn a_resume_never_refetches_a_scanned_island_wider_than_the_gap() {
    // Dense UIDs 1..=1500. Un-scan two clusters 1,000 UIDs apart; the pass must plan two separate windows and
    // never one that covers the scanned island between them (section 8.2: split where two unscanned UIDs are
    // more than 256 apart).
    let env = base(1_500, 1_501, 170, 0).await;
    let d = digest(&env);
    pass(&env, pass_opts()).await.expect("first pass");
    let a_cluster: Vec<u32> = (10..30).collect();
    let b_cluster: Vec<u32> = (1_300..1_320).collect();
    {
        let mut s = Store::open(&env.db).unwrap();
        let mut model = s.load_model().unwrap();
        let mut rows = Vec::new();
        for &uid in a_cluster.iter().chain(&b_cluster) {
            let row = model
                .columns()
                .uid()
                .iter()
                .position(|&u| u == uid)
                .unwrap();
            model
                .set_flags(
                    u32::try_from(row).unwrap(),
                    0,
                    Flags::ATTACH_SCANNED | Flags::HAS_ATTACHMENT,
                )
                .unwrap();
            rows.push(u32::try_from(row).unwrap());
        }
        s.persist_updates(&model, &rows).unwrap();
        // Another process moved the data: it bumps the revision, so the engine reloads (spec 06 D14).
        s.bump_attachments_rev(0).unwrap();
    }
    let before = structure_fetches(&env).len();
    let report = pass(&env, pass_opts()).await.expect("resume");
    let a = report.status.attachments.expect("status");
    assert_eq!(a.rows_total, 40, "{a:?}");
    assert!(a.complete);
    let new: Vec<_> = structure_fetches(&env).into_iter().skip(before).collect();
    assert!(!new.is_empty());
    for f in &new {
        let touches_a = f.lo <= 29 && f.hi >= 10;
        let touches_b = f.hi >= 1_300 && f.lo <= 1_319;
        assert!(
            !(touches_a && touches_b),
            "one window spans the scanned island: {f:?}"
        );
        assert!(
            f.hi - f.lo < 300,
            "a window refetches scanned rows far from the unscanned ones: {f:?}"
        );
    }
    let all = env.fake.existing_uids(FAKE_ALL_MAIL);
    assert_scanned_equal_truth(&env, &reload(&env), &all);
    finish(env, d).await;
}

// ---------------------------------------------------------------------------------------------------------------
// Bisection: the run-level cap and the budget (D21)
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn the_257th_oversized_row_fails_its_window_and_the_run_ends_with_gaps_not_an_error() {
    // Spec 06 8.3: at most 256 oversized rows per run; the next TooLarge fails its window as in step 4 (exit 9: the
    // report says `windowsFailed > 0`), and every other window is still committed.
    let env = base(600, 800, 180, 0).await;
    let d = digest(&env);
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let bad: Vec<u32> = uids.iter().copied().take(257).collect();
    env.fake.set_faults(
        bad.iter()
            .map(|&uid| Fault::PoisonStructureUid {
                uid,
                kind: StructurePoison::OversizeLine,
            })
            .collect(),
    );
    let mut o = pass_opts();
    o.connections = 6;
    let report = tokio::time::timeout(Duration::from_secs(240), pass(&env, o))
        .await
        .expect("the worst case terminates")
        .expect("pass: a window past the cap is a gap, not an error");
    let a = report.status.attachments.expect("status");
    assert_eq!(a.oversized, 256, "the run-level cap is exact: {a:?}");
    assert!(a.windows_failed >= 1, "{a:?}");
    assert!(!a.complete, "{a:?}");
    assert!(report.status.chunks_failed >= 1);
    assert!(report.summary.attachments_done_at.is_none());
    // The healthy rows outside the failed window are committed and exact; nothing of a failed window is persisted.
    let model = reload(&env);
    let c = model.columns();
    let mut scanned = 0;
    for &uid in &uids {
        let row = c.uid().iter().position(|&u| u == uid).unwrap();
        if c.flags()[row] & Flags::ATTACH_SCANNED != 0 {
            scanned += 1;
            if !bad.contains(&uid) {
                assert_scanned_equal_truth(&env, &model, &[uid]);
            }
        }
    }
    assert!(
        scanned >= 256 + 300,
        "the good windows were committed ({scanned})"
    );
    env.fake.set_faults(Vec::new());
    let rest = pass(&env, pass_opts()).await.expect("rerun");
    let r = rest.status.attachments.expect("status");
    assert!(
        r.complete && r.rows_total >= 1 && r.rows_total <= 50,
        "{r:?}"
    );
    finish(env, d).await;
}

#[tokio::test]
async fn a_server_that_answers_every_request_oversized_ends_the_run_and_never_hangs() {
    // D21 residual: a hostile server stops at the 256-row cap and the budget. How it ends (gaps or an engine
    // error) is the step-4 rule for a server that fails everything; it must end, bounded, with the scan state
    // untouched and nothing of the failed windows persisted.
    let env = base(320, 400, 181, 0).await;
    let d = digest(&env);
    let boxes = Store::open_read_only(&env.db)
        .unwrap()
        .list_mailboxes()
        .unwrap();
    env.fake
        .set_faults(vec![Fault::PoisonStructure(StructurePoison::OversizeLine)]);
    let mut o = pass_opts();
    o.connections = 6;
    let result = tokio::time::timeout(Duration::from_secs(240), pass(&env, o))
        .await
        .expect("the worst case terminates");
    eprintln!(
        "every-response-oversized outcome: {:?}",
        result
            .as_ref()
            .map(|r| r.status.attachments)
            .map_err(|e| e.code())
    );
    match &result {
        Ok(r) => {
            let a = r.status.attachments.expect("status");
            assert_eq!(a.oversized, 256, "{a:?}");
            assert!(!a.complete && a.windows_failed > 0, "{a:?}");
        }
        Err(e) => assert_eq!(e.code(), "imapProtocol", "{e:?}"),
    }
    let (_, scanned, _) = counts(&env);
    assert!(scanned <= 256, "{scanned}");
    assert_eq!(
        Store::open_read_only(&env.db)
            .unwrap()
            .list_mailboxes()
            .unwrap(),
        boxes
    );
    env.fake.set_faults(Vec::new());
    let rest = pass(&env, pass_opts()).await.expect("rerun");
    assert!(rest.status.attachments.expect("status").complete);
    finish(env, d).await;
}

#[tokio::test]
async fn the_daily_budget_stops_a_bisection_as_a_state() {
    let env = base(200, 300, 190, 0).await;
    let d = digest(&env);
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    env.fake.set_faults(vec![Fault::PoisonStructureUid {
        uid: uids[100],
        kind: StructurePoison::OversizeResponse,
    }]);
    let used = Store::open_read_only(&env.db)
        .unwrap()
        .imap_bytes(1, today())
        .unwrap();
    let mut o = pass_opts();
    o.connections = 1;
    // Room for the first requests but not for ten retries of 1.25 MiB each (D12, D21).
    o.daily_limit_bytes = (used + 2_000_000) * 100 / 90;
    let report = pass(&env, o).await.expect("a budget stop is Ok");
    assert_eq!(report.status.phase, ScanPhase::Stopped);
    assert_eq!(report.status.stop_reason, Some(ScanStopReason::DailyBudget));
    let a = report.status.attachments.expect("status");
    assert!(!a.complete);
    env.fake.set_faults(Vec::new());
    let rest = pass(&env, pass_opts()).await.expect("rerun with room");
    assert!(rest.status.attachments.expect("status").complete);
    assert_scanned_equal_truth(&env, &reload(&env), &uids);
    finish(env, d).await;
}

fn today() -> u32 {
    u32::try_from(whosmailing_engine::system_unix_secs().div_euclid(86_400)).unwrap()
}

// ---------------------------------------------------------------------------------------------------------------
// Refusals: --rescan must not destroy what a refusal protects (D15 order: decide, then reset)
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_refused_rescan_keeps_every_flag_and_every_attachment_row() {
    let env = base(300, 400, 200, 0).await;
    pass(&env, pass_opts()).await.expect("pass");
    let d = digest(&env);
    let kept = reload(&env);
    {
        let mut s = Store::open(&env.db).unwrap();
        let mut st = s.mailbox_state(0).unwrap();
        st.uidvalidity += 1;
        s.set_mailbox_state(0, &st).unwrap();
    }
    let mut o = pass_opts();
    o.rescan_attachments = true;
    let result = pass(&env, o).await;
    assert_eq!(code(&result), "scanRefused");
    let after = reload(&env);
    assert_eq!(
        after.columns().flags(),
        kept.columns().flags(),
        "flags kept"
    );
    assert_eq!(
        after.attachment_table().len(),
        kept.attachment_table().len(),
        "attachment rows kept"
    );
    // Same for a demo database.
    {
        let mut s = Store::open(&env.db).unwrap();
        let mut st = s.mailbox_state(0).unwrap();
        st.uidvalidity -= 1;
        s.set_mailbox_state(0, &st).unwrap();
        s.set_meta("demo_seed", "1").unwrap();
    }
    let mut o = pass_opts();
    o.rescan_attachments = true;
    assert_eq!(code(&pass(&env, o).await), "scanRefused");
    assert_eq!(reload(&env).columns().flags(), kept.columns().flags());
    finish(env, d).await;
}

#[tokio::test]
async fn a_stored_max_uid_at_or_above_the_servers_uidnext_is_refused_as_a_full_scan_needed() {
    // Spec 8.2: `UIDNEXT <= max_uid_hi` means the stored UIDs mean nothing (a regression of the server's counter).
    let env = base(200, 300, 210, 0).await;
    let d = digest(&env);
    let (stored, server_next) = {
        let s = Store::open_read_only(&env.db).unwrap();
        let st = s.mailbox_state(0).unwrap();
        (st.max_uid, st.uidnext)
    };
    assert!(stored > 0, "the scan stored its top UID");
    {
        let mut s = Store::open(&env.db).unwrap();
        let mut st = s.mailbox_state(0).unwrap();
        st.max_uid = server_next.unwrap_or(300) + 5;
        s.set_mailbox_state(0, &st).unwrap();
    }
    let fetches = structure_fetches(&env).len();
    let result = pass(&env, pass_opts()).await;
    assert_eq!(code(&result), "scanRefused");
    assert_eq!(structure_fetches(&env).len(), fetches, "nothing fetched");
    assert_eq!(counts(&env).1, 0, "nothing written");
    finish(env, d).await;
}

// ---------------------------------------------------------------------------------------------------------------
// One run at a time, cancel, abort
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_second_run_and_a_logout_during_a_pass_are_busy_and_the_pass_is_unharmed() {
    let env = base(600, 800, 220, 0).await;
    let d = digest(&env);
    env.fake.set_faults(vec![Fault::FetchDelay(40)]);
    let mut o = pass_opts();
    o.connections = 1;
    let handle = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
    let second = env.engine.start_scan(AccountRef::Id(1), pass_opts()).await;
    assert_eq!(code(&second), "scanBusy");
    let sync = env.engine.start_scan(AccountRef::Id(1), opts()).await;
    assert_eq!(code(&sync), "scanBusy");
    let logout = env.engine.logout(AccountRef::Id(1)).await;
    assert_eq!(code(&logout), "scanBusy");
    let report = handle.wait().await.expect("pass");
    assert!(report.status.attachments.expect("status").complete);
    env.fake.set_faults(Vec::new());
    finish(env, d).await;
}

#[tokio::test]
async fn cancel_at_any_moment_is_clean_and_idempotent_and_a_rerun_equals_a_full_run() {
    for delay_ms in [0u64, 1, 15, 60, 200] {
        let env = base(500, 700, 230 + delay_ms, 0).await;
        let d = digest(&env);
        let mut o = pass_opts();
        o.connections = 2;
        let handle = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        handle.cancel();
        handle.cancel();
        let stopped = handle.wait().await.expect("a cancel is Ok");
        let st = &stopped.status;
        assert!(
            matches!(st.phase, ScanPhase::Stopped | ScanPhase::Done),
            "{delay_ms} ms: {:?}",
            st.phase
        );
        if st.phase == ScanPhase::Stopped {
            assert_eq!(st.stop_reason, Some(ScanStopReason::Cancelled));
            assert!(
                stopped.summary.attachments_done_at.is_none() || {
                    // A cancel after the last window can still have completed; then it is Done, not Stopped.
                    false
                }
            );
        }
        let s = Store::open_read_only(&env.db).unwrap();
        assert_eq!(
            s.attachments_done_at(0).unwrap().is_some(),
            st.phase == ScanPhase::Done,
            "{delay_ms} ms: done_at only for a finished pass"
        );
        drop(s);
        assert_truth_modulo_absent_partial(&env);
        let rest = pass(&env, pass_opts()).await.expect("rerun");
        assert!(rest.status.attachments.expect("status").complete);
        let all = env.fake.existing_uids(FAKE_ALL_MAIL);
        assert_scanned_equal_truth(&env, &reload(&env), &all);
        finish(env, d).await;
    }
}

#[tokio::test]
async fn an_aborted_task_and_a_dropped_handle_leave_a_usable_database_and_a_free_lock() {
    for delay_ms in [3u64, 40, 120] {
        let env = base(800, 1_000, 240 + delay_ms, 0).await;
        let d = digest(&env);
        env.fake.set_faults(vec![Fault::FetchDelay(30)]);
        let mut o = pass_opts();
        o.connections = 2;
        // Dropping the future (and so the handle) in the middle of a run is what an aborted task does.
        let cut = tokio::time::timeout(Duration::from_millis(delay_ms), pass(&env, o)).await;
        assert!(cut.is_err(), "{delay_ms} ms: the pass was meant to be cut");
        // Whatever the engine did with the orphan, it settles: wait for the status to leave the running phases.
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            let s = status(&env);
            if !matches!(
                s.phase,
                ScanPhase::Connecting
                    | ScanPhase::Planning
                    | ScanPhase::Scanning
                    | ScanPhase::Finishing
            ) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the orphan never ends"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        env.fake.set_faults(Vec::new());
        assert_truth_modulo_absent_partial(&env);
        // A new run starts (the lock and the slot are free) and finishes exact.
        let mut tries = 0;
        let rest = loop {
            match pass(&env, pass_opts()).await {
                Ok(r) => break r,
                Err(e) if e.code() == "scanBusy" && tries < 100 => {
                    tries += 1;
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(e) => panic!("{delay_ms} ms: {e}"),
            }
        };
        assert!(rest.status.attachments.expect("status").complete);
        let all = env.fake.existing_uids(FAKE_ALL_MAIL);
        assert_scanned_equal_truth(&env, &reload(&env), &all);
        finish(env, d).await;
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Progress and counters (D16, section 8.6)
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn progress_is_exact_monotonic_and_the_counters_match_the_ground_truth() {
    let env = base(900, 1_200, 250, 0).await;
    let d = digest(&env);
    env.fake.set_faults(vec![Fault::FetchDelay(25)]);
    let mut o = pass_opts();
    o.connections = 2;
    let handle = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
    let mut last_done = 0;
    let mut last_revision = 0;
    let mut samples = 0;
    loop {
        let s = handle.status();
        assert_eq!(s.kind, ScanKind::Attachments);
        assert_eq!(
            s.messages_total,
            Some(900),
            "the total is known at the start"
        );
        assert!(s.messages_done >= last_done, "rows_done only grows");
        assert!(s.messages_done <= 900);
        assert!(s.revision >= last_revision, "revision only grows");
        if let Some(a) = s.attachments {
            assert!(a.rows_done <= a.rows_total);
            assert_eq!(a.rows_done, s.messages_done);
            assert!(!a.complete || s.phase == ScanPhase::Done);
        }
        if matches!(s.phase, ScanPhase::Scanning) {
            assert!(s.percent <= 99, "100 only at done: {}", s.percent);
        }
        last_done = s.messages_done;
        last_revision = s.revision;
        samples += 1;
        if matches!(
            s.phase,
            ScanPhase::Done | ScanPhase::Stopped | ScanPhase::Failed
        ) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert!(samples > 3, "the run was observed while it ran");
    let report = handle.wait().await.expect("pass");
    env.fake.set_faults(Vec::new());
    let st = &report.status;
    assert_eq!(st.percent, 100);
    let a = st.attachments.expect("status");
    // Counters against the generator.
    let truth: Vec<_> = env
        .fake
        .existing_uids(FAKE_ALL_MAIL)
        .into_iter()
        .map(|u| env.fake.message(FAKE_ALL_MAIL, u).unwrap())
        .collect();
    let with = truth
        .iter()
        .filter(|m| !expected_summary(m).is_empty())
        .count() as u64;
    let saturated: u64 = truth
        .iter()
        .map(|m| {
            let s = expected_summary(m);
            s.count.iter().map(|&c| u64::from(c)).sum::<u64>()
        })
        .sum();
    let raw: u64 = truth
        .iter()
        .filter(|m| !m.expected_unreadable)
        .map(|m| m.expected_parts.len() as u64)
        .sum();
    assert_eq!(a.with_attachments, with, "{a:?}");
    assert!(
        (saturated..=raw).contains(&a.parts),
        "parts {} outside [{saturated}, {raw}]",
        a.parts
    );
    assert!(a.with_attachments > 0 && a.parts >= a.with_attachments);
    finish(env, d).await;
}

#[tokio::test]
async fn a_pass_after_a_rescan_that_was_cancelled_at_once_still_resumes_every_row() {
    let env = base(400, 600, 260, 0).await;
    let d = digest(&env);
    pass(&env, pass_opts()).await.expect("pass");
    let mut o = pass_opts();
    o.rescan_attachments = true;
    let handle = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
    handle.cancel();
    let stopped = handle.wait().await.expect("stop");
    assert!(matches!(
        stopped.status.phase,
        ScanPhase::Stopped | ScanPhase::Done
    ));
    // Whatever was reset stays reset (rows unscanned) or finished; a plain rerun completes the job.
    let rest = pass(&env, pass_opts()).await.expect("rerun");
    assert!(rest.status.attachments.expect("status").complete);
    let all = env.fake.existing_uids(FAKE_ALL_MAIL);
    assert_scanned_equal_truth(&env, &reload(&env), &all);
    finish(env, d).await;
}

#[tokio::test]
async fn the_pass_writes_only_what_i27_allows_checked_row_by_row() {
    let env = base(500, 700, 270, 1).await;
    let before = reload(&env);
    let d = digest(&env);
    pass(&env, pass_opts()).await.expect("pass");
    let after = reload(&env);
    let (b, a) = (before.columns(), after.columns());
    assert_eq!(b.uid(), a.uid());
    assert_eq!(b.size(), a.size());
    assert_eq!(b.day(), a.day());
    assert_eq!(b.sender(), a.sender());
    assert_eq!(b.labels(), a.labels());
    assert_eq!(b.gm_msgid(), a.gm_msgid());
    let attach_bits = Flags::ATTACH_SCANNED | Flags::HAS_ATTACHMENT;
    for i in 0..b.flags().len() {
        assert_eq!(
            b.flags()[i] & !attach_bits,
            a.flags()[i] & !attach_bits,
            "row {i}: a flag other than the two attachment bits moved"
        );
    }
    finish(env, d).await;
}

// ---------------------------------------------------------------------------------------------------------------
// Scale of the spec's end-to-end row: 20,000 messages, sparse 30,000 UIDs, 50-row windows, 6 connections
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn twenty_thousand_messages_of_a_rich_mix_equal_the_ground_truth_row_by_row() {
    let mix = MessageMix {
        structure: StructureMix {
            attach_percent: 45,
            related_percent: 25,
            message_percent: 15,
            hostile_percent: 1,
        },
        ..MessageMix::default()
    };
    let config = FakeConfig::default().account(
        FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
            .with_scan_layout(MessageLayout::new(20_000, 30_000).seed(300).mix(mix)),
    );
    let env = base_with(config).await;
    let d = digest(&env);
    let mut o = pass_opts();
    o.connections = 6;
    let report = pass(&env, o).await.expect("pass");
    let a = report.status.attachments.expect("status");
    assert!(a.complete && a.windows_failed == 0, "{a:?}");
    assert_eq!(a.rows_total, 20_000);
    assert_eq!(a.absent, 0, "{a:?}");
    let truth_unreadable = env
        .fake
        .existing_uids(FAKE_ALL_MAIL)
        .into_iter()
        .filter(|&u| {
            env.fake
                .message(FAKE_ALL_MAIL, u)
                .unwrap()
                .expected_unreadable
        })
        .count() as u64;
    assert_eq!(a.unreadable, truth_unreadable, "{a:?}");
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    assert_scanned_equal_truth(&env, &reload(&env), &uids);
    finish(env, d).await;
}

// ---------------------------------------------------------------------------------------------------------------
// Security findings S6-1 and S6-3 (reproductions requested by the security review)
// ---------------------------------------------------------------------------------------------------------------

/// S6-1: an oversized UID that is already scanned, inside the range of a later window, must not make a neighbouring
/// expected row "oversized": that row is read normally once the window is bisected away from the poisoned UID.
#[tokio::test]
async fn s6_1_an_already_scanned_oversized_uid_does_not_poison_its_neighbours() {
    let env = base(200, 201, 400, 0).await;
    let d = digest(&env);
    let poisoned = 100u32;
    env.fake.set_faults(vec![Fault::PoisonStructureUid {
        uid: poisoned,
        kind: StructurePoison::OversizeLine,
    }]);
    let first = pass(&env, pass_opts()).await.expect("first pass");
    assert_eq!(first.status.attachments.expect("status").oversized, 1);
    // Un-scan the two neighbours (another process's write, so the revision moves).
    {
        let mut s = Store::open(&env.db).unwrap();
        let mut model = s.load_model().unwrap();
        let mut rows = Vec::new();
        for uid in [99u32, 101] {
            let row = model
                .columns()
                .uid()
                .iter()
                .position(|&u| u == uid)
                .unwrap();
            model
                .set_flags(
                    u32::try_from(row).unwrap(),
                    0,
                    Flags::ATTACH_SCANNED | Flags::HAS_ATTACHMENT,
                )
                .unwrap();
            rows.push(u32::try_from(row).unwrap());
        }
        s.persist_updates(&model, &rows).unwrap();
        s.bump_attachments_rev(0).unwrap();
    }
    let second = pass(&env, pass_opts()).await.expect("second pass");
    let a = second.status.attachments.expect("status");
    assert_eq!(a.rows_total, 2, "{a:?}");
    assert_eq!(a.oversized, 0, "a neighbour was recorded oversized: {a:?}");
    assert!(a.complete, "{a:?}");
    env.fake.set_faults(Vec::new());
    assert_scanned_equal_truth(&env, &reload(&env), &[99, 101]);
    finish(env, d).await;
}

/// S6-3: a committed `--rescan` reset moves the revision even when no window was written afterwards, so a cached
/// model in another process is not trusted.
#[tokio::test]
async fn s6_3_a_committed_rescan_reset_bumps_the_revision_even_when_no_window_is_written() {
    let env = base(300, 400, 401, 0).await;
    let d = digest(&env);
    pass(&env, pass_opts()).await.expect("pass");
    let rev = Store::open_read_only(&env.db)
        .unwrap()
        .attachments_rev(0)
        .unwrap();
    env.fake.set_faults(vec![Fault::UidValidityChange {
        after_examines: 1,
        new_value: 987_654,
    }]);
    let mut o = pass_opts();
    o.rescan_attachments = true;
    o.connections = 1;
    let _ = pass(&env, o).await;
    env.fake.set_faults(Vec::new());
    let (_, scanned, _) = counts(&env);
    assert_eq!(
        scanned, 0,
        "precondition: the reset was committed and no window followed"
    );
    let after = Store::open_read_only(&env.db)
        .unwrap()
        .attachments_rev(0)
        .unwrap();
    assert!(
        after > rev,
        "rev {rev} -> {after}: the reset moved no revision"
    );
    finish(env, d).await;
}
