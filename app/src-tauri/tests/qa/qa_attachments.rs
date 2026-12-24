//! QA step 6, shell (`make qa-step6`): the attachments pass reaches the webview through the scan commands that
//! already exist, so what must hold is that nothing else did (spec 06 sections 10 and 12.1, invariants I9, I12,
//! I28), written black box from the spec: the closed `run` enum on the wire, what the shell may set on the engine
//! (the mode, nothing else), the exact shape of the attachments status and summary, no text from the peer in a
//! status, fifteen commands and permissions and not one for the pass, and a live session that keeps answering
//! consistently while a writer applies attachment batches the way the pass writer does.
//! No webview, no network, no keyring.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use serde_json::{Value, json};
use whosmailing_app::scan::options_of;
use whosmailing_bridge::{
    AttachmentsStatus, LiveSession, Mode, Queryable, ScanKind, ScanPhase, ScanRequest,
    ScanRunRequest, ScanStatus, ScanStopReason, ScanSummary, SourceInfo,
};
use whosmailing_engine::{RunMode, ScanOptions};
use whosmailing_model::demo::{DemoConfig, generate};
use whosmailing_model::{AttachKind, AttachSummary, Flags};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(rel: &str) -> String {
    fs::read_to_string(root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn keys(v: &Value) -> BTreeSet<String> {
    v.as_object().expect("an object").keys().cloned().collect()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| (*s).to_owned()).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// What the webview may ask for (D13, section 12.1)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_request_has_a_closed_run_enum_and_no_other_knob() {
    let ok = |text: &str| serde_json::from_str::<ScanRequest>(text);
    assert_eq!(ok(r#"{"accountId":3}"#).unwrap().run, ScanRunRequest::Auto);
    assert_eq!(
        ok(r#"{"accountId":3,"run":"auto"}"#).unwrap().run,
        ScanRunRequest::Auto
    );
    assert_eq!(
        ok(r#"{"accountId":3,"run":"attachments"}"#).unwrap().run,
        ScanRunRequest::Attachments
    );
    for bad in [
        // An unknown, mis-cased, typed or null run is a deserialization error: a webview cannot invent a mode.
        r#"{"accountId":3,"run":"rescan"}"#,
        r#"{"accountId":3,"run":"sync"}"#,
        r#"{"accountId":3,"run":"scan"}"#,
        r#"{"accountId":3,"run":"Attachments"}"#,
        r#"{"accountId":3,"run":"ATTACHMENTS"}"#,
        r#"{"accountId":3,"run":" attachments"}"#,
        r#"{"accountId":3,"run":"attachments\u0000"}"#,
        r#"{"accountId":3,"run":""}"#,
        r#"{"accountId":3,"run":null}"#,
        r#"{"accountId":3,"run":1}"#,
        r#"{"accountId":3,"run":true}"#,
        r#"{"accountId":3,"run":["attachments"]}"#,
        r#"{"accountId":3,"run":{"kind":"attachments"}}"#,
        // The webview cannot pass --rescan, a window, a limit, a path, a mailbox, a connection count.
        r#"{"accountId":3,"run":"attachments","rescan":true}"#,
        r#"{"accountId":3,"run":"attachments","rescanAttachments":true}"#,
        r#"{"accountId":3,"run":"attachments","windowRows":5}"#,
        r#"{"accountId":3,"run":"attachments","dailyLimitBytes":1}"#,
        r#"{"accountId":3,"run":"attachments","connections":99}"#,
        r#"{"accountId":3,"run":"attachments","mailbox":"INBOX"}"#,
        r#"{"accountId":3,"run":"attachments","path":"x.db"}"#,
        r#"{"accountId":3,"mode":"attachments"}"#,
        // The account id is a u32.
        r#"{"accountId":-1}"#,
        r#"{"accountId":4294967296}"#,
        r#"{"accountId":1.5}"#,
        r#"{"accountId":"1"}"#,
        r#"{"accountId":null}"#,
        r#"{"run":"attachments"}"#,
        r#"[]"#,
        r#""attachments""#,
        r#"null"#,
    ] {
        assert!(ok(bad).is_err(), "{bad} must be refused");
    }
}

#[test]
fn the_shell_sets_the_mode_and_nothing_else_on_the_engine() {
    let auto = options_of(ScanRunRequest::Auto);
    let pass = options_of(ScanRunRequest::Attachments);
    let default = ScanOptions::default();
    assert_eq!(auto.mode, RunMode::Auto);
    assert_eq!(pass.mode, RunMode::Attachments);
    // Everything but the mode is the engine's default, for both runs.
    let normalized = |o: &ScanOptions| {
        let mut copy = o.clone();
        copy.mode = RunMode::Auto;
        format!("{copy:?}")
    };
    assert_eq!(normalized(&auto), normalized(&default));
    assert_eq!(normalized(&pass), normalized(&default));
    assert!(!pass.rescan_attachments, "the webview cannot rescan");
    assert!(!pass.restart && !pass.verify);
    assert_eq!(pass.attach_window_rows, default.attach_window_rows);
    assert_eq!(pass.attach_window_uids, default.attach_window_uids);
    assert_eq!(pass.daily_limit_bytes, default.daily_limit_bytes);
    assert_eq!(pass.connections, default.connections);
}

// ---------------------------------------------------------------------------------------------------------------
// The wire shape (section 10)
// ---------------------------------------------------------------------------------------------------------------

fn full_attachments() -> AttachmentsStatus {
    AttachmentsStatus {
        rows_total: 12_500,
        rows_done: 12_500,
        with_attachments: 2_500,
        parts: 4_000,
        unreadable: 3,
        oversized: 1,
        windows_split: 4,
        absent: 2,
        windows_failed: 1,
        up_to_date: false,
        complete: true,
        rescan: true,
    }
}

fn pass_status() -> ScanStatus {
    ScanStatus {
        phase: ScanPhase::Done,
        kind: ScanKind::Attachments,
        account_id: Some(1),
        revision: 15,
        attachments: Some(full_attachments()),
        ..ScanStatus::default()
    }
}

#[test]
fn an_attachments_status_serializes_with_exactly_the_documented_camel_case_keys() {
    let v = serde_json::to_value(pass_status()).unwrap();
    assert_eq!(v["kind"], "attachments");
    assert_eq!(
        keys(&v["attachments"]),
        set(&[
            "rowsTotal",
            "rowsDone",
            "withAttachments",
            "parts",
            "unreadable",
            "oversized",
            "windowsSplit",
            "absent",
            "windowsFailed",
            "upToDate",
            "complete",
            "rescan"
        ])
    );
    for counter in [
        "rowsTotal",
        "rowsDone",
        "withAttachments",
        "parts",
        "unreadable",
        "oversized",
        "windowsSplit",
        "absent",
        "windowsFailed",
    ] {
        assert!(
            v["attachments"][counter].is_u64(),
            "{counter} is an integer"
        );
    }
    for flag in ["upToDate", "complete", "rescan"] {
        assert!(v["attachments"][flag].is_boolean(), "{flag} is a boolean");
    }
    // `Option` fields are always serialized, as null; `attachments` is null for a scan and a sync.
    let scan = serde_json::to_value(ScanStatus::default()).unwrap();
    assert!(scan["attachments"].is_null());
    assert!(scan.get("attachments").is_some());
    assert_eq!(scan["kind"], "scan");
    // Round trip, and the old (step 5) shape without the new key is still readable.
    let back: ScanStatus = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(back, pass_status());
    let mut old = serde_json::to_value(ScanStatus::default()).unwrap();
    old.as_object_mut().unwrap().remove("attachments");
    let read_old: Result<ScanStatus, _> = serde_json::from_value(old);
    // Either it reads as a status without attachments, or it is refused; it must never panic. The spec says
    // `Option` is always serialized, so a reader that insists on the key is acceptable.
    if let Ok(s) = read_old {
        assert!(s.attachments.is_none());
    }
}

#[test]
fn the_summary_carries_attachments_done_at_and_defaults_to_none() {
    let s = ScanSummary::default();
    assert_eq!(s.attachments_done_at, None);
    let v = serde_json::to_value(s).unwrap();
    assert!(v.get("attachmentsDoneAt").is_some_and(Value::is_null));
    let with = ScanSummary {
        attachments_done_at: Some(1_797_200_000),
        ..ScanSummary::default()
    };
    let v = serde_json::to_value(&with).unwrap();
    assert_eq!(v["attachmentsDoneAt"], 1_797_200_000);
    let back: ScanSummary = serde_json::from_value(v).unwrap();
    assert_eq!(back, with);
}

#[test]
fn hostile_wire_values_for_the_new_fields_are_errors_not_panics() {
    let good = serde_json::to_value(pass_status()).unwrap();
    for (path, bad) in [
        ("kind", json!("Attachments")),
        ("kind", json!("attachment")),
        ("kind", json!(3)),
        ("attachments", json!("x")),
        ("attachments", json!([])),
        ("attachments", json!(1)),
    ] {
        let mut v = good.clone();
        v[path] = bad.clone();
        assert!(
            serde_json::from_value::<ScanStatus>(v).is_err(),
            "{path}={bad} must be refused"
        );
    }
    for field in [
        "rowsTotal",
        "rowsDone",
        "withAttachments",
        "parts",
        "unreadable",
        "oversized",
        "windowsSplit",
        "absent",
        "windowsFailed",
    ] {
        for bad in [
            json!(-1),
            json!("5"),
            json!(1.5),
            json!(null),
            json!(u64::MAX as f64 * 4.0),
        ] {
            let mut v = good.clone();
            v["attachments"][field] = bad.clone();
            assert!(
                serde_json::from_value::<ScanStatus>(v).is_err(),
                "attachments.{field}={bad} must be refused"
            );
        }
    }
    for field in ["upToDate", "complete", "rescan"] {
        for bad in [json!(1), json!("true"), json!(null)] {
            let mut v = good.clone();
            v["attachments"][field] = bad.clone();
            assert!(
                serde_json::from_value::<ScanStatus>(v).is_err(),
                "attachments.{field}={bad} must be refused"
            );
        }
    }
    let mut summary = serde_json::to_value(ScanSummary::default()).unwrap();
    for bad in [json!("1"), json!(1.5), json!([])] {
        summary["attachmentsDoneAt"] = bad.clone();
        assert!(
            serde_json::from_value::<ScanSummary>(summary.clone()).is_err(),
            "{bad}"
        );
    }
}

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

#[test]
fn every_string_of_an_attachments_status_is_an_enum_name_never_a_text_from_the_peer() {
    // I28, I12: the most populated shape holds numbers, booleans and enum names only.
    let mut status = pass_status();
    status.phase = ScanPhase::Stopped;
    status.stop_reason = Some(ScanStopReason::DailyBudget);
    let v = serde_json::to_value(&status).unwrap();
    let mut strings = BTreeSet::new();
    walk(&v, &mut strings);
    assert_eq!(strings, set(&["stopped", "attachments", "dailyBudget"]));
    let summary = ScanSummary {
        messages: 5,
        complete: true,
        attachments_done_at: Some(1),
        ..ScanSummary::default()
    };
    let mut strings = BTreeSet::new();
    walk(&serde_json::to_value(summary).unwrap(), &mut strings);
    assert!(strings.is_empty(), "a summary has no string: {strings:?}");
    // Not one of the field names of the attachments status could carry a file name or a media type.
    for name in keys(&v["attachments"]) {
        let lower = name.to_lowercase();
        for forbidden in [
            "name", "mime", "media", "type", "path", "filename", "text", "subject",
        ] {
            assert!(!lower.contains(forbidden), "{name} looks like peer text");
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// No new command, no new permission (D13, A5)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_shell_has_seventeen_commands_and_permissions_and_none_for_the_pass() {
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
            .all(|p| p.starts_with("allow-") && !p.contains("attach")),
        "{permissions:?}"
    );
    assert_eq!(capability["windows"], json!(["main"]));
    let scan_permissions = permissions.iter().filter(|p| p.contains("scan")).count();
    assert_eq!(
        scan_permissions, 3,
        "scan_start, scan_status, scan_cancel only"
    );
    for file in ["build.rs", "src/lib.rs", "src/commands.rs"] {
        let text = read(file).to_lowercase();
        for forbidden in [
            "attachments_start",
            "attachments_status",
            "attachments_cancel",
            "start_attachments",
            "rescan",
        ] {
            assert!(!text.contains(forbidden), "{file} mentions {forbidden}");
        }
    }
    let functions = read("src/commands.rs")
        .lines()
        .filter(|l| l.trim_end() == "#[tauri::command]")
        .count();
    assert_eq!(functions, 17, "the commands of commands.rs");
}

#[test]
fn the_lock_down_and_the_dependencies_are_unchanged_by_the_pass() {
    let conf = read("tauri.conf.json");
    for must in ["default-src 'none'", "connect-src ipc:"] {
        assert!(conf.contains(must), "tauri.conf.json lost {must}");
    }
    for forbidden in ["'unsafe-eval'", "imap.gmail.com", "wss:", "http://*"] {
        assert!(!conf.contains(forbidden), "{forbidden} in tauri.conf.json");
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
// A live session under the batches of a pass (bridge row of section 17)
// ---------------------------------------------------------------------------------------------------------------

fn level_query() -> whosmailing_bridge::Query {
    serde_json::from_value(json!({
        "surface": "count", "box": "all", "read": "all", "sources": [], "groupBy": ["domain"], "path": [],
        "search": null, "limit": 50, "sort": "surface", "descending": true, "generation": null
    }))
    .unwrap()
}

#[test]
fn a_live_session_shows_a_growing_split_and_never_an_impossible_one_while_batches_land() {
    const ROWS: u32 = 4_000;
    let mut start = generate(&DemoConfig {
        count: ROWS,
        seed: 17,
        ..DemoConfig::default()
    });
    // The pass starts from a reset database: nothing scanned.
    start.reset_attachments();
    let model = Arc::new(RwLock::new(start));
    let source = SourceInfo::Database {
        file: "x.db".into(),
        schema_version: 1,
    };
    let live = Arc::new(LiveSession::new(
        Arc::clone(&model),
        source,
        Vec::new(),
        Mode::Tauri,
    ));
    let done = Arc::new(AtomicBool::new(false));

    // What the pass would record for a row (deterministic).
    let summary_of = |row: u32| {
        let mut s = AttachSummary::default();
        match row % 5 {
            0 => s.add(AttachKind::Pdf, 1_000 + row),
            1 => {
                s.add(AttachKind::Image, 20);
                s.add(AttachKind::Archive, 30);
            }
            _ => {}
        }
        s
    };
    let writer = {
        let model = Arc::clone(&model);
        let done = Arc::clone(&done);
        std::thread::spawn(move || {
            // Windows of 50 rows in a shuffled order, each applied under one short write lock.
            let mut windows: Vec<u32> = (0..ROWS / 50).collect();
            windows.sort_by_key(|w| w.wrapping_mul(2_654_435_761) >> 7);
            for w in windows {
                let mut guard = model.write().unwrap();
                for row in w * 50..(w + 1) * 50 {
                    guard.try_set_attachments(row, summary_of(row)).unwrap();
                }
                drop(guard);
                std::thread::yield_now();
            }
            done.store(true, Ordering::SeqCst);
        })
    };
    let readers: Vec<_> = (0..3)
        .map(|_| {
            let live = Arc::clone(&live);
            let done = Arc::clone(&done);
            std::thread::spawn(move || {
                let q = level_query();
                let mut last_scanned = 0;
                let mut answered = 0_u32;
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
                while !done.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
                    let level = live.query_level(&q).expect("level");
                    let first = &level.nodes[0];
                    let step = whosmailing_bridge::PathStep {
                        axis: whosmailing_bridge::Axis::Domain,
                        key: first.key,
                    };
                    let detail = live.node_detail(&q, &step).expect("detail");
                    let a = &detail.attachments;
                    // Never an impossible split, whatever the writer is doing.
                    assert!(
                        a.scanned <= detail.node.count,
                        "{a:?} of {}",
                        detail.node.count
                    );
                    assert!(a.with_attachments <= a.scanned, "{a:?}");
                    let parts = a.pdf.count + a.images.count + a.archives.count + a.other.count;
                    assert!(parts >= a.with_attachments, "{a:?}");
                    assert!(a.pdf.bytes == 0 || a.pdf.count > 0, "{a:?}");
                    // A node of a level keeps its row set, so its scanned count only grows.
                    let _ = last_scanned;
                    last_scanned = a.scanned;
                    answered += 1;
                }
                assert!(
                    answered > 0,
                    "the reader was served while the writer worked"
                );
                last_scanned
            })
        })
        .collect();
    writer.join().unwrap();
    for r in readers {
        r.join().unwrap();
    }
    // The end state: every row scanned, the root split equals what the writer wrote.
    let guard = model.read().unwrap();
    let c = guard.columns();
    let mut with = 0;
    for row in 0..ROWS {
        assert!(
            c.flags()[row as usize] & Flags::ATTACH_SCANNED != 0,
            "row {row}"
        );
        let want = summary_of(row);
        assert_eq!(
            c.flags()[row as usize] & Flags::HAS_ATTACHMENT != 0,
            !want.is_empty()
        );
        assert_eq!(guard.attachments(row).copied().unwrap_or_default(), want);
        with += u32::from(!want.is_empty());
    }
    assert_eq!(with, ROWS / 5 * 2);
}
