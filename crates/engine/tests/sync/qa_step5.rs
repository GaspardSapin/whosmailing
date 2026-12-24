//! QA step 5, engine: black-box attacks on the incremental sync, written from `docs/specs/05-sync.md` (decisions
//! D1 to D20, invariants I17 to I23, sections 7.1 to 7.9 and 8.3). The developer suites (`sync_*.rs`) prove the
//! nominal paths with small test knobs; this one tries to break them with the production window constants, a
//! differential oracle (a sync must give the rows a fresh scan gives), hostile label text, the exact boundaries of
//! the totals check, status invariants sampled while the run is in flight and a second engine on the same database.
//!
//! Every test that talks to the fake ends with `assert_read_only`, `assert_no_password_login` and
//! `assert_mailbox_digest_unchanged` (spec 05 section 16): `finish_with` below.

use std::collections::BTreeMap;
use std::time::Duration;

use crate::rig::*;
use whosmailing_bridge::{ScanKind, SyncStage};
use whosmailing_engine::{
    AccountRef, Engine, EngineConfig, EngineError, FakeConnection, RunMode, ScanOptions, ScanPhase,
    ScanProblem,
};
use whosmailing_fake_imap::{Fault, Mutation, PoisonKind};
use whosmailing_model::Model;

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

fn sync_only() -> ScanOptions {
    let mut o = opts();
    o.mode = RunMode::SyncOnly;
    o
}

/// The end of a test: the oracle of the four layers and a mailbox that no client moved.
async fn finish_with(env: Env) {
    let digest = env.fake.mailbox_digest(FAKE_ALL_MAIL).expect("digest");
    env.fake
        .assert_mailbox_digest_unchanged(FAKE_ALL_MAIL, digest);
    env.finish().await;
}

fn code_of(result: &Result<whosmailing_engine::ScanReport, EngineError>) -> String {
    match result {
        Err(e) => e.code().to_owned(),
        Ok(r) => format!("ok:{:?}", r.status.phase),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Differential oracle: a sync equals a fresh scan (D6, I18, section 7.4 "the same function the scan uses")
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_sync_after_mixed_mutations_equals_a_fresh_restart_scan_row_by_row() {
    let (env, _) = base(1_200, 2_000, 51).await;
    let unread = pick(&env, true, 40);
    let read = pick(&env, false, 40);
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);

    // Label text that tries to break the quoted-string and sanitizing code of the changes parser.
    let nasty = [
        "Réunions 日本語",
        "with space",
        "quo\"te",
        "back\\slash",
        "paren(thes)is",
        "brace{d}",
        "bidi\u{202e}evil",
        "zero\u{200b}width",
        "tab\there",
        "e\u{0301}nfd",
        "\u{00e9}nfc",
        "star*percent%",
        "[Gmail]/Fake",
        "[ipv6]",
        &"L".repeat(300),
        "emoji \u{1F4E7}",
    ];
    let mut accepted = 0;
    for (i, label) in nasty.iter().enumerate() {
        let target = if i % 2 == 0 { unread[i] } else { read[i] };
        if env
            .fake
            .mutate(
                EMAIL,
                FAKE_ALL_MAIL,
                &[Mutation::AddLabel(target, (*label).to_owned())],
            )
            .is_ok()
        {
            accepted += 1;
        }
    }
    assert!(accepted >= 10, "the fake accepted only {accepted} labels");
    let mut ops: Vec<Mutation> = Vec::new();
    ops.extend(
        unread
            .iter()
            .skip(20)
            .take(8)
            .map(|&u| Mutation::MarkSeen(u)),
    );
    ops.extend(
        read.iter()
            .skip(20)
            .take(8)
            .map(|&u| Mutation::MarkUnseen(u)),
    );
    ops.extend(
        unread
            .iter()
            .skip(30)
            .take(3)
            .map(|&u| Mutation::SetFlagged(u, true)),
    );
    ops.extend(
        uids.iter()
            .skip(7)
            .step_by(97)
            .take(10)
            .map(|&u| Mutation::Delete(u)),
    );
    ops.push(Mutation::Append(35));
    env.fake.mutate(EMAIL, FAKE_ALL_MAIL, &ops).unwrap();

    let report = sync(&env).await.expect("sync");
    assert_eq!(report.status.kind, ScanKind::Sync);
    assert!(report.status.sync.unwrap().complete);
    let by_sync = resolved(&reload(&env));
    assert_db_equals_fake_after_labels(&env);

    // The same fake state, read from scratch.
    let mut restart = opts();
    restart.restart = true;
    let full = scan(&env, restart).await.expect("restart scan");
    assert_eq!(full.status.kind, ScanKind::Scan);
    // `restarted` is reserved for a UIDVALIDITY change (spec 04 section 6.2): the user asked for this one.
    assert!(!full.status.restarted);
    let by_scan = resolved(&reload(&env));
    assert_eq!(by_sync.len(), by_scan.len(), "same number of rows");
    for (uid, line) in &by_scan {
        assert_eq!(by_sync.get(uid), Some(line), "uid {uid}: sync != scan");
    }
    finish_with(env).await;
}

/// `assert_db_equals_fake` compares labels the way the generator spells them; nasty labels go through the
/// sanitizer, so this variant checks only the columns that are not label text and the row set.
fn assert_db_equals_fake_after_labels(env: &Env) {
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let model = reload(env);
    let c = model.columns();
    let mut have: Vec<u32> = c.uid().to_vec();
    have.sort_unstable();
    assert_eq!(have, uids, "the row set equals the fake's mailbox");
    for row in 0..c.len() as usize {
        let truth = env
            .fake
            .message(FAKE_ALL_MAIL, c.uid()[row])
            .expect("truth");
        assert_eq!(
            c.flags()[row] & !whosmailing_model::Flags::DATE_FROM_HEADER,
            expected_flags(&truth),
            "flags of {}",
            c.uid()[row]
        );
        assert_eq!(c.size()[row], truth.size);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// No-op responses write nothing (section 7.4, "A no-op response writes nothing")
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_read_mark_undone_before_the_sync_counts_as_zero_updates() {
    let (env, _) = base(700, 1_100, 52).await;
    let unread = pick(&env, true, 4);
    let read = pick(&env, false, 2);
    let mut ops = Vec::new();
    for &u in &unread {
        ops.push(Mutation::MarkSeen(u));
        ops.push(Mutation::MarkUnseen(u));
    }
    ops.push(Mutation::AddLabel(read[0], "Temp".to_owned()));
    ops.push(Mutation::RemoveLabel(read[0], "Temp".to_owned()));
    ops.push(Mutation::SetFlagged(read[1], true));
    ops.push(Mutation::SetFlagged(read[1], false));
    env.fake.mutate(EMAIL, FAKE_ALL_MAIL, &ops).unwrap();
    let before = state(&env);
    let want = counters(&env);

    let report = sync(&env).await.expect("sync");
    let s = report.status.sync.expect("counters");
    assert_eq!(s.updated, 0, "the net change is nothing: {s:?}");
    assert!(!s.up_to_date, "the modseq moved, so this is a sync: {s:?}");
    assert!(s.complete);
    // The base still advances to the server's value: the next run must be an UpToDate one.
    let after = state(&env);
    assert_eq!(after.highest_modseq, want.highest_modseq);
    assert_ne!(after.highest_modseq, before.highest_modseq);
    assert_db_equals_fake(&env);
    let again = sync(&env).await.expect("second sync");
    assert!(again.status.sync.unwrap().up_to_date, "idempotent");
    finish_with(env).await;
}

#[tokio::test]
async fn a_message_changed_and_then_deleted_is_removed_and_never_counted_as_updated() {
    let (env, _) = base(900, 1_500, 53).await;
    let unread = pick(&env, true, 3);
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &[
                Mutation::MarkSeen(unread[0]),
                Mutation::AddLabel(unread[0], "Gone".to_owned()),
                Mutation::Delete(unread[0]),
                Mutation::MarkSeen(unread[1]),
            ],
        )
        .unwrap();
    let report = sync(&env).await.expect("sync");
    let s = report.status.sync.unwrap();
    assert_eq!((s.updated, s.removed), (1, 1), "{s:?}");
    assert_db_equals_fake(&env);
    finish_with(env).await;
}

#[tokio::test]
async fn read_state_changes_on_sent_mail_keep_the_sent_bit() {
    let (env, _) = base(1_500, 2_400, 54).await;
    let sent: Vec<u32> = env
        .fake
        .existing_uids(FAKE_ALL_MAIL)
        .into_iter()
        .filter(|&u| {
            env.fake
                .message(FAKE_ALL_MAIL, u)
                .is_some_and(|m| m.is_sent())
        })
        .take(6)
        .collect();
    assert!(sent.len() >= 3, "the fake generates sent mail");
    let mut ops = Vec::new();
    for &u in &sent {
        let m = env.fake.message(FAKE_ALL_MAIL, u).unwrap();
        ops.push(if m.is_unread() {
            Mutation::MarkSeen(u)
        } else {
            Mutation::MarkUnseen(u)
        });
        ops.push(Mutation::SetFlagged(u, true));
        ops.push(Mutation::AddLabel(u, "Archive2".to_owned()));
    }
    env.fake.mutate(EMAIL, FAKE_ALL_MAIL, &ops).unwrap();
    let report = sync(&env).await.expect("sync");
    let s = report.status.sync.unwrap();
    assert!(s.complete && s.updated as usize == sent.len(), "{s:?}");
    // `assert_db_equals_fake` includes the SENT bit through `expected_flags`.
    assert_db_equals_fake(&env);
    finish_with(env).await;
}

// ---------------------------------------------------------------------------------------------------------------
// The totals check (D10, I18): the exact boundary
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn the_totals_check_accepts_a_gap_of_100_and_refuses_101_and_applies_nothing_then() {
    let (env, _) = base(500, 900, 55).await;
    let unread = pick(&env, true, 2);
    // A change that stage 2 will commit before the totals check fails.
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::MarkSeen(unread[0])])
        .unwrap();
    let before = state(&env);
    let rows_before = resolved(&reload(&env));

    // 101 too many on the server's own count: Gmail's list (500 UIDs) disagrees with EXISTS (601).
    env.fake
        .set_faults(vec![Fault::ExistsLie { reported: 601 }]);
    let failed = sync(&env).await;
    assert_eq!(code_of(&failed), "imapProtocol", "{failed:?}");
    assert!(matches!(
        failed,
        Err(EngineError::Scan(ScanProblem::SyncInconsistent))
    ));
    let mid = state(&env);
    assert_eq!(mid.highest_modseq, before.highest_modseq, "base unchanged");
    assert_eq!(mid.last_sync_at, before.last_sync_at);
    let rows_mid = resolved(&reload(&env));
    assert_eq!(rows_mid.len(), rows_before.len(), "nothing removed");
    // Flag updates committed before the check stay valid (spec 7.5 step 4).
    assert_ne!(rows_mid, rows_before, "the flag update was applied");

    // 100 too many: inside the tolerance, nothing to delete, the run completes.
    env.fake
        .set_faults(vec![Fault::ExistsLie { reported: 600 }]);
    let ok = sync(&env).await.expect("a gap of exactly 100 passes");
    assert!(ok.status.sync.unwrap().complete);
    assert_eq!(ok.status.sync.unwrap().removed, 0);
    // 100 too few passes as well; 101 too few does not.
    env.fake
        .set_faults(vec![Fault::ExistsLie { reported: 400 }]);
    let ok = sync(&env).await.expect("-100 passes");
    assert_eq!(ok.status.sync.unwrap().removed, 0);
    env.fake
        .set_faults(vec![Fault::ExistsLie { reported: 399 }]);
    let failed = sync(&env).await;
    assert_eq!(code_of(&failed), "imapProtocol", "{failed:?}");
    env.fake.set_faults(Vec::new());
    let clean = sync(&env).await.expect("the honest server");
    assert!(clean.status.sync.unwrap().complete);
    assert_db_equals_fake(&env);
    finish_with(env).await;
}

#[tokio::test]
async fn a_server_that_announces_an_empty_mailbox_and_lists_everything_never_wipes_the_database() {
    let (env, _) = base(600, 1_000, 56).await;
    let before = resolved(&reload(&env));
    env.fake.set_faults(vec![Fault::ExistsLie { reported: 0 }]);
    let failed = sync(&env).await;
    assert_eq!(code_of(&failed), "imapProtocol", "{failed:?}");
    assert_eq!(resolved(&reload(&env)), before, "not one row lost");
    env.fake.set_faults(Vec::new());
    finish_with(env).await;
}

// ---------------------------------------------------------------------------------------------------------------
// Production window constants (D12): the exact edges, read from the fake's logs
// ---------------------------------------------------------------------------------------------------------------

/// Runs a `--verify` sync on a mailbox of `exists` messages in `uid_next - 1` UIDs and returns the search windows.
async fn search_windows(exists: u32, uid_next: u32, seed: u64) -> Vec<(u32, u32)> {
    let (env, _) = base(exists, uid_next, seed).await;
    let mut o = opts();
    o.verify = true;
    let report = scan(&env, o).await.expect("verify sync");
    let s = report.status.sync.unwrap();
    assert!(s.complete && s.removed == 0 && s.recovered == 0, "{s:?}");
    let windows: Vec<(u32, u32)> = env
        .fake
        .search_log()
        .iter()
        .map(|r| {
            assert!(r.criteria_exact, "{r:?}");
            (r.lo, r.hi)
        })
        .collect();
    finish_with(env).await;
    windows
}

#[tokio::test]
async fn search_windows_are_cut_at_exactly_20000_uids_of_the_production_constant() {
    for (uid_next, want) in [
        (20_001_u32, vec![(1, 20_000)]),
        (20_002, vec![(1, 20_000), (20_001, 20_001)]),
        (40_001, vec![(1, 20_000), (20_001, 40_000)]),
        (
            40_002,
            vec![(1, 20_000), (20_001, 40_000), (40_001, 40_001)],
        ),
        (19_001, vec![(1, 19_000)]),
    ] {
        let mut got = search_windows(300, uid_next, 57).await;
        got.sort_unstable();
        assert_eq!(got, want, "UIDNEXT {uid_next}");
    }
}

#[tokio::test]
async fn changes_windows_are_contiguous_and_never_wider_than_100000_uids() {
    for uid_next in [100_001_u32, 100_002, 200_001] {
        let (env, _) = base(300, uid_next, 58).await;
        let unread = pick(&env, true, 2);
        // A change in the first and one in the last window.
        let last = *env.fake.existing_uids(FAKE_ALL_MAIL).last().unwrap();
        env.fake
            .mutate(
                EMAIL,
                FAKE_ALL_MAIL,
                &[Mutation::MarkSeen(unread[0]), Mutation::MarkSeen(last)],
            )
            .ok();
        let before = env.fake.fetch_log().len();
        let report = sync(&env).await.expect("sync");
        assert!(report.status.sync.unwrap().complete);
        let mut wins: Vec<(u32, u32)> = env
            .fake
            .fetch_log()
            .into_iter()
            .skip(before)
            .filter(|f| matches!(f.kind, whosmailing_fake_imap::FetchKind::Changes { .. }))
            .map(|f| {
                assert!(f.items_exact, "{f:?}");
                (f.lo, f.hi)
            })
            .collect();
        wins.sort_unstable();
        assert_eq!(wins.first().map(|w| w.0), Some(1), "UIDNEXT {uid_next}");
        for w in wins.windows(2) {
            assert_eq!(w[0].1 + 1, w[1].0, "contiguous, no overlap: {wins:?}");
        }
        for w in &wins {
            assert!(w.1 - w.0 < 100_000, "a window of {} UIDs", w.1 - w.0 + 1);
        }
        assert!(
            wins.last().unwrap().1 >= last,
            "covers the highest stored UID"
        );
        assert_db_equals_fake(&env);
        finish_with(env).await;
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Zero and everything: an emptied mailbox, an expunge that bumps the modseq
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn deleting_every_message_empties_the_database_and_the_next_arrivals_come_back() {
    let (env, _) = base(300, 500, 59).await;
    let all = env.fake.existing_uids(FAKE_ALL_MAIL);
    let ops: Vec<Mutation> = all.iter().map(|&u| Mutation::Delete(u)).collect();
    env.fake.mutate(EMAIL, FAKE_ALL_MAIL, &ops).unwrap();
    assert_eq!(counters(&env).exists, 0);
    let report = sync(&env).await.expect("sync of an empty mailbox");
    let s = report.status.sync.unwrap();
    assert_eq!((s.removed, s.new_messages), (300, 0), "{s:?}");
    assert!(s.complete);
    assert_eq!(report.summary.messages, 0);
    assert_eq!(reload(&env).columns().len(), 0, "the database holds no row");
    assert_eq!(state(&env).exists_count, Some(0));

    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::Append(12)])
        .unwrap();
    let report = sync(&env).await.expect("arrivals");
    let s = report.status.sync.unwrap();
    assert_eq!((s.new_messages, s.removed), (12, 0), "{s:?}");
    assert_db_equals_fake(&env);
    finish_with(env).await;
}

#[tokio::test]
async fn an_expunge_that_bumps_the_modseq_is_found_and_the_next_run_is_up_to_date() {
    let cfg = scan_config(800, 1_300, 60).expunge_bumps_modseq(true);
    let env = scan_env_with(cfg, |_| {}).await;
    let first = scan(&env, opts()).await.expect("scan");
    assert!(first.summary.complete);
    let doomed: Vec<u32> = env
        .fake
        .existing_uids(FAKE_ALL_MAIL)
        .into_iter()
        .skip(5)
        .step_by(50)
        .take(4)
        .collect();
    let ops: Vec<Mutation> = doomed.iter().map(|&u| Mutation::Delete(u)).collect();
    env.fake.mutate(EMAIL, FAKE_ALL_MAIL, &ops).unwrap();
    let report = sync(&env).await.expect("sync");
    let s = report.status.sync.unwrap();
    assert_eq!((s.removed, s.updated), (4, 0), "{s:?}");
    assert_db_equals_fake(&env);
    assert!(sync(&env).await.unwrap().status.sync.unwrap().up_to_date);
    finish_with(env).await;
}

// ---------------------------------------------------------------------------------------------------------------
// Status invariants while the run is in flight (section 9, D16)
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn status_never_goes_backwards_and_kind_and_sync_agree_while_a_sync_runs() {
    let (env, _) = base(2_500, 4_000, 61).await;
    let plan = whosmailing_fake_imap::MutationPlan {
        seed: 61,
        flag_bp: 1_000,
        label_bp: 400,
        delete_bp: 200,
        append: 250,
        new_uidvalidity: None,
    };
    env.fake.mutate_plan(EMAIL, FAKE_ALL_MAIL, &plan).unwrap();
    env.fake.set_faults(vec![Fault::FetchDelay(4)]);
    let handle = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .expect("start");
    let (mut percent, mut revision, mut bytes, mut added, mut updated, mut removed) =
        (0_u8, 0_u64, 0_u64, 0_u64, 0_u64, 0_u64);
    let mut stages = Vec::new();
    let mut samples = 0;
    loop {
        let st = handle.status();
        samples += 1;
        // The kind and the counters agree in every sample.
        assert_eq!(st.sync.is_some(), st.kind == ScanKind::Sync, "{st:?}");
        assert!(
            st.messages_total.is_none() || st.kind == ScanKind::Scan,
            "{st:?}"
        );
        assert!(st.eta_secs.is_none() || st.kind == ScanKind::Scan, "{st:?}");
        if st.kind == ScanKind::Sync {
            let s = st.sync.unwrap();
            assert!(
                st.percent >= percent,
                "percent went back: {} -> {}",
                percent,
                st.percent
            );
            percent = st.percent;
            assert!(st.revision >= revision, "revision went back");
            revision = st.revision;
            assert!(st.bytes_downloaded >= bytes);
            bytes = st.bytes_downloaded;
            assert!(
                s.new_messages >= added && s.updated >= updated && s.removed >= removed,
                "{s:?}"
            );
            (added, updated, removed) = (s.new_messages, s.updated, s.removed);
            if stages.last() != Some(&s.stage) {
                stages.push(s.stage);
            }
            if st.phase == ScanPhase::Scanning {
                assert!(st.percent <= 99, "100 only at done: {st:?}");
                assert!(!s.complete, "complete is false while running: {s:?}");
            }
        }
        if matches!(
            st.phase,
            ScanPhase::Done | ScanPhase::Failed | ScanPhase::Stopped
        ) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let report = within(30, "wait", handle.wait()).await.expect("done");
    env.fake.set_faults(Vec::new());
    assert!(samples > 5, "the run was observed ({samples} samples)");
    let st = report.status;
    assert_eq!(st.percent, 100);
    assert!(st.sync.unwrap().complete);
    assert!(st.revision >= revision);
    // The stages appear in the documented order.
    let order = |s: &SyncStage| match s {
        SyncStage::NewMessages => 0,
        SyncStage::Changes => 1,
        SyncStage::Deletions => 2,
    };
    assert!(
        stages.windows(2).all(|w| order(&w[0]) < order(&w[1])),
        "{stages:?}"
    );
    assert_db_equals_fake(&env);
    finish_with(env).await;
}

// ---------------------------------------------------------------------------------------------------------------
// One run at a time, one writer (I21)
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_second_engine_and_a_logout_are_refused_while_a_sync_runs_and_nothing_is_corrupted() {
    let (env, _) = base(1_500, 2_500, 62).await;
    let plan = whosmailing_fake_imap::MutationPlan {
        seed: 62,
        flag_bp: 800,
        label_bp: 0,
        delete_bp: 100,
        append: 200,
        new_uidvalidity: None,
    };
    env.fake.mutate_plan(EMAIL, FAKE_ALL_MAIL, &plan).unwrap();
    env.fake.set_faults(vec![Fault::FetchDelay(30)]);
    let handle = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .expect("start");
    // The same engine: scanBusy. Another engine (another process): busy.
    let again = env.engine.start_scan(AccountRef::Id(1), opts()).await;
    assert_eq!(again.err().map(|e| e.code()), Some("scanBusy"));
    let other = second_engine(&env);
    let raced = other.start_scan(AccountRef::Id(1), opts()).await;
    assert_eq!(raced.err().map(|e| e.code()), Some("busy"));
    let logout = env.engine.logout(AccountRef::Id(1)).await;
    assert_eq!(logout.err().map(|e| e.code()), Some("scanBusy"));
    env.fake.set_faults(Vec::new());
    let report = within(60, "the first run", handle.wait())
        .await
        .expect("done");
    assert!(report.status.sync.unwrap().complete);
    assert_db_equals_fake(&env);
    // The lock is free again.
    let next = within(30, "next", other.start_scan(AccountRef::Id(1), opts()))
        .await
        .expect("start");
    let next = next.wait().await.expect("done");
    assert!(next.status.sync.unwrap().up_to_date);
    finish_with(env).await;
}

// ---------------------------------------------------------------------------------------------------------------
// I19: the base moves only for a run that ended well
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_failed_tail_chunk_keeps_the_base_and_the_next_run_requeues_it() {
    let (env, _) = base(800, 1_300, 63).await;
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::Append(120)])
        .unwrap();
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let victim = *uids.last().unwrap();
    let before = state(&env);
    env.fake.set_faults(vec![Fault::PoisonUid {
        uid: victim,
        kind: PoisonKind::OversizeLiteral,
    }]);
    let report = sync(&env)
        .await
        .expect("a run with a failed chunk still ends");
    let s = report.status.sync.unwrap();
    assert!(report.status.chunks_failed > 0, "{:?}", report.status);
    assert!(!s.complete, "{s:?}");
    let mid = state(&env);
    assert_eq!(mid.highest_modseq, before.highest_modseq, "base unchanged");
    assert_eq!(mid.last_sync_at, before.last_sync_at);
    assert!(!report.summary.complete || report.summary.chunks_failed > 0);
    // Not an UpToDate run, not a scan: the failed chunk is requeued.
    env.fake.set_faults(Vec::new());
    let report = sync(&env).await.expect("rerun");
    assert_eq!(report.status.kind, ScanKind::Sync);
    assert!(report.status.sync.unwrap().complete);
    assert_eq!(report.status.chunks_failed, 0);
    assert_db_equals_fake(&env);
    assert_eq!(state(&env).highest_modseq, counters(&env).highest_modseq);
    finish_with(env).await;
}

#[tokio::test]
async fn a_uidvalidity_change_after_the_control_examine_fails_the_run_and_the_rerun_recovers() {
    let (env, _) = base(900, 1_500, 64).await;
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::Append(150)])
        .unwrap();
    let before = state(&env);
    let rows_before = resolved(&reload(&env));
    env.fake.set_faults(vec![Fault::UidValidityChange {
        after_examines: 1,
        new_value: 987_654,
    }]);
    let failed = sync(&env).await;
    assert!(
        matches!(
            &failed,
            Err(EngineError::Scan(ScanProblem::UidValidityChanged))
        ),
        "{}",
        code_of(&failed)
    );
    let mid = state(&env);
    assert_eq!(
        mid.uidvalidity, before.uidvalidity,
        "the stored identifier is not overwritten"
    );
    assert_eq!(mid.highest_modseq, before.highest_modseq);
    assert_eq!(mid.last_sync_at, before.last_sync_at);
    // No row of the foreign identifier: whatever was committed is from the old one and valid.
    let rows_mid = resolved(&reload(&env));
    for (uid, line) in &rows_before {
        assert_eq!(rows_mid.get(uid), Some(line), "uid {uid} changed");
    }
    env.fake.set_faults(Vec::new());
    let report = sync(&env).await.expect("rerun");
    assert!(report.status.sync.unwrap().complete);
    assert_db_equals_fake(&env);
    finish_with(env).await;
}

// ---------------------------------------------------------------------------------------------------------------
// Throttle on the deletion windows (D15, section 7.7)
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_throttled_search_window_backs_off_and_the_verify_run_still_completes() {
    let (env, _) = base(600, 1_000, 65).await;
    let mut o = opts();
    o.verify = true;
    env.fake.set_faults(vec![Fault::Throttled {
        after_fetches: 0,
        count: 2,
    }]);
    let report = scan(&env, o).await.expect("verify under throttling");
    env.fake.set_faults(Vec::new());
    let s = report.status.sync.unwrap();
    assert!(s.complete && s.removed == 0 && s.recovered == 0, "{s:?}");
    assert!(!env.fake.search_log().is_empty(), "the search ran");
    assert_db_equals_fake(&env);
    finish_with(env).await;
}

// ---------------------------------------------------------------------------------------------------------------
// The decide table, observed from outside (7.1)
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn sync_only_never_downloads_a_message_when_it_refuses() {
    // Never scanned: noCompleteScan, nothing written, no FETCH.
    let env = scan_env(400, 700, 66).await;
    let result = scan(&env, sync_only()).await;
    assert!(matches!(
        result,
        Err(EngineError::Scan(ScanProblem::NoCompleteScan))
    ));
    assert_eq!(env.fake.fetch_log().len(), 0, "no FETCH was sent");
    assert_eq!(env.fake.search_log().len(), 0);
    env.fake.assert_read_only();
    // After a complete scan a validity change is refused as well and the stored state is byte-identical.
    let report = scan(&env, opts()).await.expect("scan");
    assert!(report.summary.complete);
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::NewUidValidity(424_242)])
        .unwrap();
    let before = state(&env);
    let fetches = env.fake.fetch_log().len();
    let result = scan(&env, sync_only()).await;
    assert!(matches!(
        result,
        Err(EngineError::Scan(ScanProblem::FullScanNeeded))
    ));
    assert_eq!(state(&env), before);
    assert_eq!(env.fake.fetch_log().len(), fetches);
    // `Auto` rescans through the step-4 path and says so.
    let report = sync(&env).await.expect("auto");
    assert_eq!(report.status.kind, ScanKind::Scan);
    assert!(report.status.restarted);
    assert_db_equals_fake(&env);
    assert_eq!(state(&env).uidvalidity, 424_242);
    finish_with(env).await;
}

#[tokio::test]
async fn an_unreadable_new_message_is_counted_and_the_next_sync_does_not_refetch_the_chunk() {
    let (env, _) = base(700, 1_100, 67).await;
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::Append(60)])
        .unwrap();
    let victim = *env.fake.existing_uids(FAKE_ALL_MAIL).last().unwrap();
    env.fake.set_faults(vec![Fault::PoisonUid {
        uid: victim,
        kind: PoisonKind::BadNumber,
    }]);
    let report = sync(&env).await.expect("sync");
    assert!(report.status.skipped_messages >= 1, "{:?}", report.status);
    env.fake.set_faults(Vec::new());
    let fetches = env.fake.fetch_log().len();
    let report = sync(&env).await.expect("rerun");
    // Not an infinite loop of the same chunk: the rerun finishes.
    assert!(report.status.sync.unwrap().complete);
    let headers_again = env
        .fake
        .fetch_log()
        .into_iter()
        .skip(fetches)
        .filter(|f| matches!(f.kind, whosmailing_fake_imap::FetchKind::Headers))
        .count();
    // D17: the message Gmail lists and the database lacks is recovered (at most once per run).
    assert!(headers_again <= 2, "{headers_again} header fetches");
    finish_with(env).await;
}

// ---------------------------------------------------------------------------------------------------------------
// I23 / section 7.4: the 10,000-distinct-label cap holds for updates, nothing panics, the rest still lands
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn more_than_10000_new_labels_in_one_sync_are_capped_counted_and_never_break_the_run() {
    let (env, _) = base(10_600, 14_000, 68).await;
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let ops: Vec<Mutation> = uids
        .iter()
        .take(10_300)
        .enumerate()
        .map(|(i, &u)| Mutation::AddLabel(u, format!("qa-label-{i}")))
        .collect();
    env.fake.mutate(EMAIL, FAKE_ALL_MAIL, &ops).unwrap();
    let unread = pick(&env, true, 1)[0];
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::MarkSeen(unread)])
        .unwrap();
    let report = sync(&env).await.expect("sync");
    assert!(report.status.dropped_labels > 0, "{:?}", report.status);
    let model = reload(&env);
    assert!(
        model.dict().labels().len() <= 10_000 + 64,
        "the label pool is bounded: {}",
        model.dict().labels().len()
    );
    // The row set and the flags are right whatever happened to the label text.
    assert_eq!(model.columns().len() as usize, uids.len());
    let c = model.columns();
    let row = (0..c.len() as usize)
        .find(|&r| c.uid()[r] == unread)
        .unwrap();
    assert_ne!(
        c.flags()[row] & whosmailing_model::Flags::SEEN,
        0,
        "the read mark landed"
    );
    // The next run is quiet: the cap does not make the base stick.
    let again = sync(&env).await.expect("second sync");
    assert!(
        again.status.sync.unwrap().up_to_date,
        "{:?}",
        again.status.sync
    );
    finish_with(env).await;
}

// ---------------------------------------------------------------------------------------------------------------
// The live model is the database (D14, I21): the model the run leaves in memory (the one the shell queries and the
// next run reuses) must equal what a reload gives, row by row, with no duplicate UID, after every kind of run
// ---------------------------------------------------------------------------------------------------------------

/// The live rows of a model (tombstones left out) as text, keyed by UID; panics on a UID held twice.
fn live_resolved(model: &Model) -> BTreeMap<u32, String> {
    let c = model.columns();
    let mut out = BTreeMap::new();
    for row in 0..c.len() as usize {
        if c.flags()[row] & whosmailing_model::Flags::TOMBSTONE != 0 {
            continue;
        }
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
            "size={} day={} flags={} msgid={} party={party:?} labels={labels:?}",
            c.size()[row],
            c.day()[row],
            c.flags()[row],
            c.gm_msgid()[row],
        );
        assert!(
            out.insert(c.uid()[row], line).is_none(),
            "uid {} is live twice in the in-memory model",
            c.uid()[row]
        );
    }
    out
}

/// Runs one sync through a handle and compares the live model it leaves with a reload of the database.
async fn run_and_compare(env: &Env, o: ScanOptions, what: &str) -> whosmailing_engine::ScanReport {
    let handle = env
        .engine
        .start_scan(AccountRef::Id(1), o)
        .await
        .unwrap_or_else(|e| panic!("{what}: {e:?}"));
    let live = handle.model();
    let report = within(60, what, handle.wait()).await.expect("the run");
    let in_memory = live_resolved(&live.read().unwrap());
    let on_disk = live_resolved(&reload(env));
    assert_eq!(
        in_memory.len(),
        on_disk.len(),
        "{what}: row count live vs database"
    );
    for (uid, line) in &on_disk {
        assert_eq!(
            in_memory.get(uid),
            Some(line),
            "{what}: uid {uid} live vs database"
        );
    }
    report
}

#[tokio::test]
async fn the_live_model_equals_the_database_after_every_kind_of_run_and_across_reuse() {
    let (env, _) = base(1_400, 2_300, 69).await;
    let unread = pick(&env, true, 30);
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);

    // 1. Mixed mutations: flags, labels, deletions, arrivals.
    let mut ops: Vec<Mutation> = unread
        .iter()
        .take(10)
        .map(|&u| Mutation::MarkSeen(u))
        .collect();
    ops.extend(
        unread
            .iter()
            .skip(10)
            .take(5)
            .map(|&u| Mutation::AddLabel(u, "QA".to_owned())),
    );
    ops.extend(
        uids.iter()
            .skip(3)
            .step_by(40)
            .take(20)
            .map(|&u| Mutation::Delete(u)),
    );
    ops.push(Mutation::Append(90));
    env.fake.mutate(EMAIL, FAKE_ALL_MAIL, &ops).unwrap();
    let r = run_and_compare(&env, opts(), "mixed").await;
    assert!(r.status.sync.unwrap().complete);

    // 2. Nothing changed: the cached model is reused and still equals the database.
    let r = run_and_compare(&env, opts(), "up to date").await;
    assert!(r.status.sync.unwrap().up_to_date);

    // 3. A tail chunk that fails (a cut connection), recovered by the deletion stage, then requeued by the next run.
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::Append(70)])
        .unwrap();
    env.fake.set_faults(vec![Fault::DropMidFetch {
        after_messages: 5,
        times: 8,
    }]);
    let failed = run_and_compare(&env, opts(), "failed chunk").await;
    env.fake.set_faults(Vec::new());
    assert!(!failed.status.sync.unwrap().complete || failed.status.chunks_failed == 0);
    let again = run_and_compare(&env, opts(), "requeued").await;
    assert!(again.status.sync.unwrap().complete);
    assert_db_equals_fake(&env);

    // 4. Deletions of the newest rows and arrivals in the same window of UIDs, with `--verify`.
    let now = env.fake.existing_uids(FAKE_ALL_MAIL);
    let mut ops: Vec<Mutation> = now
        .iter()
        .rev()
        .take(15)
        .map(|&u| Mutation::Delete(u))
        .collect();
    ops.push(Mutation::Append(25));
    env.fake.mutate(EMAIL, FAKE_ALL_MAIL, &ops).unwrap();
    let mut o = opts();
    o.verify = true;
    run_and_compare(&env, o, "newest deleted, new arrivals, verify").await;

    // 5. A reset of the base: every flag is read again over the reused model.
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::SetHighestModseq(5)])
        .unwrap();
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &[Mutation::MarkSeen(pick(&env, true, 1)[0])],
        )
        .unwrap();
    let reset = run_and_compare(&env, opts(), "modseq reset").await;
    assert!(reset.status.sync.unwrap().modseq_reset);

    // 6. Another process wrote between two runs: the cache is dropped and the reload is what the run extends.
    invalidate_model_cache(&env);
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::Append(5)])
        .unwrap();
    run_and_compare(&env, opts(), "after a foreign write").await;
    assert_db_equals_fake(&env);
    finish_with(env).await;
}

// ---------------------------------------------------------------------------------------------------------------
// Credentials and size caps meet the sync (spec 05 section 7.6, 17.13)
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_revoked_grant_fails_the_sync_cleanly_and_an_expired_token_is_refreshed() {
    let (env, _) = base(500, 800, 70).await;
    let u = pick(&env, true, 1)[0];
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::MarkSeen(u)])
        .unwrap();
    let before = state(&env);
    // An access token that expired: one refresh, then the sync works.
    env.fake.expire_access_tokens(EMAIL);
    let ok = sync(&env).await.expect("the token is refreshed");
    assert!(ok.status.sync.unwrap().complete);
    assert_db_equals_fake(&env);
    let mid = state(&env);
    assert_ne!(mid.highest_modseq, before.highest_modseq);
    // A revoked grant (the 7-day expiry of a Testing app looks like this): a typed error, nothing written.
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &[Mutation::MarkUnseen(u), Mutation::Append(3)],
        )
        .unwrap();
    env.fake.revoke_grants(EMAIL);
    let fetches = env.fake.fetch_log().len();
    let failed = sync(&env).await;
    let code = code_of(&failed);
    assert!(
        code == "authRevoked" || code == "imapAuthFailed",
        "a revoked grant is an authentication error, got {code}"
    );
    assert_eq!(state(&env), mid, "nothing was written");
    assert_eq!(
        env.fake.fetch_log().len(),
        fetches,
        "no FETCH without a token"
    );
    env.fake.assert_read_only();
}

#[tokio::test]
async fn the_ten_million_message_cap_applies_to_a_sync_at_exactly_its_edge() {
    let (env, _) = base(400, 700, 71).await;
    let before = state(&env);
    // Over the cap: refused before anything is read.
    env.fake.set_faults(vec![Fault::ExistsLie {
        reported: 10_000_001,
    }]);
    let fetches = env.fake.fetch_log().len();
    let refused = sync(&env).await;
    assert_eq!(code_of(&refused), "scanRefused", "{refused:?}");
    assert_eq!(state(&env), before);
    assert_eq!(env.fake.fetch_log().len(), fetches);
    // At the cap: not refused as too large, and the totals check (400 listed against 10,000,000) fails the run
    // without deleting anything.
    env.fake.set_faults(vec![Fault::ExistsLie {
        reported: 10_000_000,
    }]);
    let inconsistent = sync(&env).await;
    assert_eq!(code_of(&inconsistent), "imapProtocol", "{inconsistent:?}");
    assert_eq!(reload(&env).columns().len(), 400, "no row deleted");
    env.fake.set_faults(Vec::new());
    finish_with(env).await;
}

// ---------------------------------------------------------------------------------------------------------------
// Cost by ratio, never by absolute time (S1, S4): an unchanged sync does not grow with the mailbox, a verify grows
// with the UIDs it lists
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn the_bytes_of_an_unchanged_sync_stay_flat_and_a_verify_grows_linearly_with_the_uids() {
    let mut flat = Vec::new();
    let mut verify = Vec::new();
    for (exists, next) in [(1_000_u32, 5_000_u32), (4_000, 20_000)] {
        let (env, _) = base(exists, next, 72).await;
        let quiet = sync(&env).await.expect("sync");
        assert!(quiet.status.sync.unwrap().up_to_date);
        flat.push(quiet.status.bytes_downloaded);
        let mut o = opts();
        o.verify = true;
        let checked = scan(&env, o).await.expect("verify");
        let s = checked.status.sync.unwrap();
        assert!(s.complete && s.removed == 0 && s.recovered == 0, "{s:?}");
        verify.push(checked.status.bytes_downloaded);
        finish_with(env).await;
    }
    // 4x the messages and 4x the UIDs: the quiet run is flat (EXAMINE and LIST only), the verify is about 4x.
    assert!(
        flat[1] <= flat[0] * 2 + 512,
        "an unchanged sync grew with the mailbox: {flat:?}"
    );
    assert!(flat[1] < 16 * 1024, "spec S1: at most 16 KB, got {flat:?}");
    let ratio = verify[1] as f64 / verify[0].max(1) as f64;
    assert!(
        (2.0..=8.0).contains(&ratio),
        "a verify costs about 4x for 4x the UIDs, got {ratio:.1}x ({verify:?})"
    );
}
