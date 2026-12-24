//! QA step 5, shell: the sync reaches the webview through the scan commands that already exist, so what must hold
//! is that nothing else did (spec 05 sections 9 and 11.1, invariants I9 and I21), written black box from the spec:
//! the wire shape of the extended status, the old shape still readable, no text from the peer in a sync status,
//! fifteen commands and permissions and no sync one, the lock-down files unchanged in what matters, and a live
//! session that keeps answering consistently while a writer applies read-state updates, tombstones and a
//! compaction the way the sync writer does. No webview, no network, no keyring.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use serde_json::{Value, json};
use whosmailing_bridge::{
    LiveSession, Mode, Queryable, ScanKind, ScanPhase, ScanStatus, ScanStopReason, ScanSummary,
    Session, SourceInfo, SyncStage, SyncStatus,
};
use whosmailing_model::demo::{DemoConfig, generate};
use whosmailing_model::{Flags, Model};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn keys(v: &Value) -> BTreeSet<String> {
    v.as_object().expect("an object").keys().cloned().collect()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| (*s).to_owned()).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// The wire shape (section 9)
// ---------------------------------------------------------------------------------------------------------------

fn sync_status() -> ScanStatus {
    ScanStatus {
        phase: ScanPhase::Done,
        kind: ScanKind::Sync,
        account_id: Some(1),
        revision: 4,
        sync: Some(SyncStatus {
            stage: SyncStage::Deletions,
            new_messages: 1,
            updated: 3,
            removed: 1,
            recovered: 2,
            changes_skipped: 5,
            up_to_date: false,
            modseq_reset: true,
            complete: true,
        }),
        ..ScanStatus::default()
    }
}

#[test]
fn a_sync_status_serializes_with_exactly_the_documented_camel_case_keys() {
    let v = serde_json::to_value(sync_status()).unwrap();
    assert_eq!(v["kind"], "sync");
    assert_eq!(
        keys(&v["sync"]),
        set(&[
            "stage",
            "newMessages",
            "updated",
            "removed",
            "recovered",
            "changesSkipped",
            "upToDate",
            "modseqReset",
            "complete"
        ])
    );
    assert_eq!(v["sync"]["stage"], "deletions");
    for (stage, text) in [
        (SyncStage::NewMessages, "newMessages"),
        (SyncStage::Changes, "changes"),
        (SyncStage::Deletions, "deletions"),
    ] {
        let s = SyncStatus {
            stage,
            ..SyncStatus::default()
        };
        assert_eq!(serde_json::to_value(s).unwrap()["stage"], text);
    }
    assert_eq!(serde_json::to_value(ScanKind::Scan).unwrap(), "scan");
    // `Option` fields are always serialized, as null.
    let scan = serde_json::to_value(ScanStatus::default()).unwrap();
    assert!(scan["sync"].is_null());
    assert_eq!(scan["kind"], "scan");
    assert_eq!(scan["revision"], 0);
    for field in [
        "messagesTotal",
        "etaSecs",
        "throttledForSecs",
        "stopReason",
        "error",
        "accountId",
    ] {
        assert!(
            scan.get(field).is_some_and(Value::is_null),
            "{field} is serialized as null"
        );
    }
    // Round trip.
    let back: ScanStatus =
        serde_json::from_value(serde_json::to_value(sync_status()).unwrap()).unwrap();
    assert_eq!(back, sync_status());
}

#[test]
fn the_defaults_of_the_new_fields_are_a_scan_with_no_sync_and_revision_zero() {
    let idle = ScanStatus::default();
    assert_eq!(
        (idle.kind, idle.sync.is_none(), idle.revision),
        (ScanKind::Scan, true, 0)
    );
    assert_eq!(SyncStatus::default().stage, SyncStage::NewMessages);
    assert!(
        !SyncStatus::default().complete,
        "complete is false until the run ended well"
    );
    let summary = ScanSummary::default();
    assert_eq!(summary.last_sync_at, None);
}

#[test]
fn hostile_wire_values_for_the_new_fields_are_errors_not_panics() {
    let mut base = serde_json::to_value(sync_status()).unwrap();
    for (field, bad) in [
        ("kind", json!("Sync")),
        ("kind", json!(3)),
        ("kind", json!("")),
        ("revision", json!(-1)),
        ("revision", json!("4")),
        ("revision", json!(1.5)),
        ("sync", json!("x")),
        ("sync", json!([])),
    ] {
        base[field] = bad.clone();
        assert!(
            serde_json::from_value::<ScanStatus>(base.clone()).is_err(),
            "{field}={bad} must be refused"
        );
        base = serde_json::to_value(sync_status()).unwrap();
    }
    let mut counters = serde_json::to_value(sync_status()).unwrap();
    counters["sync"]["stage"] = json!("recovery");
    assert!(
        serde_json::from_value::<ScanStatus>(counters).is_err(),
        "an unknown stage"
    );
    let mut counters = serde_json::to_value(sync_status()).unwrap();
    counters["sync"]["updated"] = json!(-3);
    assert!(
        serde_json::from_value::<ScanStatus>(counters).is_err(),
        "a negative counter"
    );
}

#[test]
fn every_string_of_a_sync_status_is_one_of_the_enums_never_a_text_from_the_peer() {
    // Invariant I23: a full status with the most populated shape holds only enum names.
    let mut status = sync_status();
    status.phase = ScanPhase::Stopped;
    status.stop_reason = Some(ScanStopReason::DailyBudget);
    let v = serde_json::to_value(&status).unwrap();
    let mut strings = BTreeSet::new();
    fn walk(v: &Value, out: &mut BTreeSet<String>) {
        match v {
            Value::String(s) => {
                out.insert(s.clone());
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            Value::Object(o) => o.values().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    walk(&v, &mut strings);
    let allowed: BTreeSet<String> = set(&["stopped", "sync", "deletions", "dailyBudget"]);
    assert_eq!(strings, allowed, "only enum names appear in a sync status");
}

// ---------------------------------------------------------------------------------------------------------------
// No new command, no new permission (A4, section 11.1)
// ---------------------------------------------------------------------------------------------------------------

fn read(rel: &str) -> String {
    fs::read_to_string(root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

#[test]
fn the_shell_has_seventeen_commands_and_permissions_and_not_one_for_sync() {
    let capability: Value = serde_json::from_str(&read("capabilities/default.json")).unwrap();
    let permissions: Vec<&str> = capability["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert_eq!(permissions.len(), 17, "{permissions:?}");
    assert!(
        permissions
            .iter()
            .all(|p| p.starts_with("allow-") && !p.contains("sync")),
        "{permissions:?}"
    );
    assert_eq!(capability["windows"], json!(["main"]));
    for file in ["build.rs", "src/lib.rs", "src/commands.rs"] {
        let text = read(file).to_lowercase();
        for forbidden in [
            "sync_start",
            "sync_status",
            "sync_cancel",
            "start_sync",
            "syncengine",
        ] {
            assert!(!text.contains(forbidden), "{file} mentions {forbidden}");
        }
    }
    let handler = read("src/lib.rs");
    let registered = handler.matches("commands::").count();
    let functions = read("src/commands.rs")
        .lines()
        .filter(|l| l.trim_end() == "#[tauri::command]")
        .count();
    assert_eq!(functions, 17, "the commands of commands.rs");
    assert!(registered >= 17);
    // Nothing in the permission folder invents a sync permission either.
    let dir = root().join("permissions");
    if dir.exists() {
        fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(dir).unwrap().flatten() {
                let p = entry.path();
                if p.is_dir() {
                    walk(&p, out);
                } else {
                    out.push(p);
                }
            }
        }
        let mut files = Vec::new();
        walk(&dir, &mut files);
        for f in files {
            let name = f.file_name().unwrap().to_string_lossy().to_lowercase();
            assert!(!name.contains("sync"), "{}", f.display());
        }
    }
}

#[test]
fn the_lock_down_is_unchanged_in_what_the_sync_could_have_widened() {
    let conf = read("tauri.conf.json");
    for must in ["default-src 'none'", "connect-src ipc:"] {
        assert!(conf.contains(must), "tauri.conf.json lost {must}");
    }
    for forbidden in [
        "https://",
        "http://*",
        "wss:",
        "'unsafe-eval'",
        "'unsafe-inline' 'unsafe-eval'",
        "imap.gmail.com",
    ] {
        assert!(
            !conf.contains(forbidden)
                || forbidden == "https://" && conf.contains("schema.tauri.app"),
            "{forbidden} in tauri.conf.json"
        );
    }
    let cargo = read("Cargo.toml");
    assert!(
        cargo.contains("whosmailing-engine"),
        "positive control of the names looked for below (spec 11 I98)"
    );
    assert!(
        !cargo.contains("fake-endpoints"),
        "the shell never takes a fake endpoint"
    );
    assert!(
        !cargo.contains("whosmailing-fake-imap"),
        "the shell never links the fake"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// A live session under the writes of a sync (I21, bridge row of section 16)
// ---------------------------------------------------------------------------------------------------------------

fn query(generation: Option<u64>) -> whosmailing_bridge::Query {
    serde_json::from_value(json!({
        "surface": "count", "box": "all", "read": "all", "sources": [], "groupBy": ["domain"], "path": [],
        "search": null, "limit": 50, "sort": "surface", "descending": true, "generation": generation
    }))
    .unwrap()
}

#[test]
fn a_live_session_stays_consistent_while_updates_tombstones_and_a_compaction_land() {
    const ROWS: u32 = 4_000;
    let cfg = DemoConfig {
        count: ROWS,
        ..DemoConfig::default()
    };
    let model = Arc::new(RwLock::new(generate(&cfg)));
    let source = SourceInfo::Database {
        file: "x.db".into(),
        schema_version: 1,
    };
    let live = Arc::new(LiveSession::new(
        Arc::clone(&model),
        source.clone(),
        Vec::new(),
        Mode::Tauri,
    ));
    let done = Arc::new(AtomicBool::new(false));

    let writer = {
        let model = Arc::clone(&model);
        let done = Arc::clone(&done);
        std::thread::spawn(move || {
            // The shape of the sync writer: slices under the write lock, each short.
            for slice in 0..40_u32 {
                let mut guard = model.write().unwrap();
                for i in 0..50_u32 {
                    let row = slice * 50 + i;
                    if row % 3 == 0 {
                        guard.set_flags(row, Flags::SEEN, 0).unwrap();
                    } else if row % 3 == 1 {
                        guard.set_flags(row, 0, Flags::SEEN).unwrap();
                    }
                }
                drop(guard);
                std::thread::yield_now();
            }
            for slice in 0..10_u32 {
                let mut guard = model.write().unwrap();
                for i in 0..30_u32 {
                    guard.tombstone(2_000 + slice * 30 + i).unwrap();
                }
            }
            // 300 of 4,000 rows is 7.5 %: above the 5 % compaction threshold.
            model.write().unwrap().compact();
            done.store(true, Ordering::SeqCst);
        })
    };
    let readers: Vec<_> = (0..4)
        .map(|_| {
            let live = Arc::clone(&live);
            let done = Arc::clone(&done);
            std::thread::spawn(move || {
                let mut last_count = ROWS;
                let mut generation: Option<u64> = None;
                let mut stale = 0_u32;
                let mut answered = 0_u32;
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
                // Bounded: a reader never waits for an event that may not come.
                while !done.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
                    match live.query_level(&query(generation)) {
                        Ok(level) => {
                            answered += 1;
                            assert!(
                                level.totals.count <= last_count,
                                "rows only leave: {} > {last_count}",
                                level.totals.count
                            );
                            assert!(level.totals.unread <= level.totals.count);
                            last_count = level.totals.count;
                            generation = Some(level.generation);
                        }
                        Err(e) => {
                            assert_eq!(e.code, "staleGeneration", "{e:?}");
                            stale += 1;
                            generation = None;
                        }
                    }
                }
                assert!(
                    answered > 0,
                    "the reader was served while the writer worked"
                );
                (answered, stale, generation)
            })
        })
        .collect();
    writer.join().unwrap();
    for r in readers {
        r.join().unwrap();
    }
    // The compaction moved the generation: row ids (the `message` axis) of an older read are stale after it, the
    // keys of the other axes are not (spec 01: only `message` steps carry the generation).
    assert_eq!(model.read().unwrap().generation(), 1);
    assert!(Queryable::query_level(&*live, &query(None)).is_ok());
    // After everything: the live session equals a fixed session over the same final model.
    let final_model: Model = {
        let guard = model.read().unwrap();
        let mut copy = generate(&cfg);
        // The reference is rebuilt with the same operations, single threaded.
        for row in 0..2_000_u32 {
            match row % 3 {
                0 => copy.set_flags(row, Flags::SEEN, 0).unwrap(),
                1 => copy.set_flags(row, 0, Flags::SEEN).unwrap(),
                _ => {}
            }
        }
        for row in 2_000..2_300_u32 {
            copy.tombstone(row).unwrap();
        }
        copy.compact();
        assert_eq!(guard.len(), copy.len(), "the same rows survive");
        copy
    };
    let fixed = Session::from_model(final_model, source, Vec::new(), Mode::Tauri, 0);
    let a = Queryable::query_level(&*live, &query(None)).unwrap();
    let mut b = Queryable::query_level(&fixed, &query(None)).unwrap();
    b.elapsed_us = a.elapsed_us;
    assert_eq!(a.totals, b.totals);
    assert_eq!(a.group_count, b.group_count);
    assert_eq!(a.totals.count, ROWS - 300);
}
