//! Golden contract test (spec 02-ui.md section 13.2).
//!
//! `golden/cases.json` lists the requests (each case names its `group`); `golden/<group>.json` is one
//! JSON object that maps each case name to its normalized response (`elapsedUs` and `loadMs` zeroed,
//! `mode` and `version` of a `BackendInfo` replaced by `*`, keys sorted, pretty-printed). Three layers must reproduce the same files: this test (`dispatch` on a
//! contract `Session`), `app/src/backend/contract.headless.test.ts` (the real wasm engine) and
//! `app/src-tauri/tests/commands.rs` (the Tauri core).
//!
//! `UPDATE_GOLDEN=1 cargo test -p whosmailing-bridge --test golden` rewrites the files; without it any
//! difference fails. Never regenerate the golden from the demo (its floats differ per target).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use serde_json::Value;
use whosmailing_bridge::{ERROR_CODES, Mode, Session, dispatch, init, normalize_response};

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
}

struct Case {
    name: String,
    group: String,
    op: String,
    payload: String,
    uninitialized: bool,
}

fn load_cases() -> Vec<Case> {
    let text = fs::read_to_string(golden_dir().join("cases.json")).expect("cases.json");
    let v: Value = serde_json::from_str(&text).expect("cases.json is JSON");
    v.as_array()
        .expect("cases.json is an array")
        .iter()
        .map(|c| {
            let payload = match c.get("raw") {
                Some(raw) => raw.as_str().expect("raw is a string").to_owned(),
                None => serde_json::to_string(&c["request"]).expect("request"),
            };
            Case {
                name: c["name"].as_str().expect("name").to_owned(),
                group: c["group"].as_str().expect("group").to_owned(),
                op: c["op"].as_str().expect("op").to_owned(),
                payload,
                uninitialized: c
                    .get("uninitialized")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            }
        })
        .collect()
}

#[test]
fn golden_responses_match() {
    let update = std::env::var_os("UPDATE_GOLDEN").is_some();
    let cases = load_cases();
    let mut seen = BTreeSet::new();
    let mut session: Option<Session> = None;
    let mut actual: BTreeMap<String, BTreeMap<String, Value>> = BTreeMap::new();
    for case in &cases {
        assert!(
            seen.insert(case.name.clone()),
            "duplicate case {}",
            case.name
        );
        let response = if case.op == "init" {
            let (text, new) = init(&case.payload, Mode::Wasm);
            if let Some(s) = new {
                session = Some(s);
            }
            text
        } else if case.uninitialized {
            dispatch(None, &case.op, &case.payload)
        } else {
            dispatch(session.as_ref(), &case.op, &case.payload)
        };
        let value: Value =
            serde_json::from_str(&normalize_response(&response)).expect("normalized JSON");
        if let Some(code) = value.get("error").and_then(|e| e["code"].as_str()) {
            assert!(
                ERROR_CODES.contains(&code),
                "{}: code {code} not in ERROR_CODES",
                case.name
            );
        }
        actual
            .entry(case.group.clone())
            .or_default()
            .insert(case.name.clone(), value);
    }

    let mut failures = Vec::new();
    for (group, responses) in &actual {
        let path = golden_dir().join(format!("{group}.json"));
        let text = serde_json::to_string_pretty(responses).expect("pretty")
            + "
";
        if update {
            fs::write(&path, &text).expect("write golden");
            continue;
        }
        let stored: BTreeMap<String, Value> = match fs::read_to_string(&path) {
            Ok(t) => serde_json::from_str(&t).unwrap_or_else(|e| panic!("{}: {e}", path.display())),
            Err(e) => {
                failures.push(format!("{group}: cannot read {}: {e}", path.display()));
                continue;
            }
        };
        for (name, value) in responses {
            if stored.get(name) != Some(value) {
                failures.push(format!("{name}: differs from {group}.json"));
            }
        }
        for name in stored.keys().filter(|n| !responses.contains_key(*n)) {
            failures.push(format!("{group}.json holds `{name}`, which is not a case"));
        }
        if fs::read_to_string(&path).is_ok_and(|t| t != text) && failures.is_empty() {
            failures.push(format!(
                "{group}.json is not in canonical form: run with UPDATE_GOLDEN=1"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "golden mismatches:
{}",
        failures.join(
            "
"
        )
    );
}

#[test]
fn no_orphan_golden_files() {
    let groups: BTreeSet<String> = load_cases().into_iter().map(|c| c.group).collect();
    for entry in fs::read_dir(golden_dir()).expect("golden dir") {
        let path = entry.expect("entry").path();
        let file = path
            .file_name()
            .and_then(|f| f.to_str())
            .expect("name")
            .to_owned();
        if file == "cases.json" || file == "README.md" {
            continue;
        }
        let stem = file.strip_suffix(".json").unwrap_or(&file);
        assert!(
            groups.contains(stem),
            "golden file {file} is not the group of any case"
        );
    }
}

#[test]
fn golden_covers_the_spec_cases() {
    let names: BTreeSet<String> = load_cases().into_iter().map(|c| c.name).collect();
    for want in [
        "level_domain",
        "level_sender",
        "level_subdomain",
        "level_year",
        "level_label",
        "level_message_leaf",
        "drill_two_levels_leaf",
        "filter_sources_1",
        "filter_box_sent",
        "filter_read",
        "search_domain",
        "sort_count_ascending",
        "sort_last_date",
        "sort_label_ascending",
        "limit_1_others_present",
        "limit_500_others_absent",
        "detail_domain",
        "detail_sender_no_name",
        "detail_year",
        "detail_message",
        "error_empty_group_by",
        "error_path_axis_mismatch",
        "error_unknown_key",
        "error_missing_generation",
        "error_stale_generation",
        "bad_request_malformed_json",
        "not_initialized_level",
        "enrich_suspicious_and_idn",
        "enrich_impersonation",
        "enrich_ipv6_and_ipv4",
        "enrich_empty_label",
        "enrich_hostile_label",
    ] {
        assert!(names.contains(want), "missing golden case {want}");
    }
}
