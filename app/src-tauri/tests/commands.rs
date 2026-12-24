//! Black-box tests of the shell core (spec `docs/specs/02-ui.md` sections 5.3 and 13.5), written
//! against `whosmailing_app::core` so that no webview is needed:
//!
//! - golden reproduction: the cases of `crates/bridge/tests/golden` that reach the core give the
//!   same normalized responses as the bridge and the wasm engine;
//! - a real database (path with a space) opened through `init`, read-only: the main file keeps its
//!   bytes, no file is created, hostile files and paths give errors, not panics;
//! - the shell configuration files (`tauri.conf.json`, the capability) say what section 5.3 says.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;
use whosmailing_app::core::{AppState, ShellConfig, init, node_detail, query_level};
use whosmailing_bridge::{
    Axis, BackendError, BackendInfo, BoxFilter, InitConfig, InitSource, NodeDetailRequest,
    PathStep, Query, ReadFilter, SortKey, SourceInfo, Surface, envelope_err, envelope_ok,
    normalize_response,
};
use whosmailing_model::demo::{DEMO_MAILBOX, DemoConfig, generate};
use whosmailing_store::Store;

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn golden_dir() -> PathBuf {
    manifest_dir().join("../../crates/bridge/tests/golden")
}

fn state_with(args: &[&str]) -> AppState {
    let args = args.iter().map(OsString::from);
    AppState::new(ShellConfig::from_args_env(args, |_| None))
}

fn state_with_db(db: &Path) -> AppState {
    AppState::new(ShellConfig::from_args_env(
        [
            OsString::from("whosmailing-app"),
            OsString::from("--db"),
            db.as_os_str().to_owned(),
        ],
        |_| None,
    ))
}

fn auto() -> InitConfig {
    InitConfig {
        source: InitSource::Auto,
        demo_count: None,
        demo_seed: None,
    }
}

fn demo(count: u32) -> InitConfig {
    InitConfig {
        source: InitSource::Demo,
        demo_count: Some(count),
        demo_seed: None,
    }
}

fn domain_query() -> Query {
    Query {
        surface: Surface::Size,
        box_filter: BoxFilter::All,
        read: ReadFilter::All,
        sources: vec![],
        group_by: vec![Axis::Domain, Axis::Sender],
        path: vec![],
        search: None,
        limit: 50,
        sort: SortKey::Surface,
        descending: true,
        generation: None,
    }
}

/// A scratch directory whose name contains a space, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("whos mailing {tag} {}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");
        Scratch(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn listing(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.0)
            .expect("read dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Writes a demo database the way `whosmailing demo generate` does (account, mailbox, seed, rows).
fn write_demo_db(path: &Path, count: u32) {
    let cfg = DemoConfig {
        count,
        ..DemoConfig::default()
    };
    let model = generate(&cfg);
    let mut store = Store::open(path).expect("open store");
    let account = store.ensure_account(&cfg.account).expect("account");
    store
        .ensure_mailbox(account, DEMO_MAILBOX, 1)
        .expect("mailbox");
    store.save_model(&model).expect("save model");
}

// ----------------------------------------------------------------------------------------------
// Golden reproduction
// ----------------------------------------------------------------------------------------------

#[test]
fn golden_responses_are_reproduced_by_the_shell_core() {
    let cases_path = golden_dir().join("cases.json");
    assert!(
        cases_path.exists(),
        "golden contract file is missing: {} (it is committed by the bridge; a deleted file must fail, not skip)",
        cases_path.display()
    );
    let cases: Value =
        serde_json::from_str(&fs::read_to_string(&cases_path).expect("cases.json")).expect("json");
    let state = AppState::new(ShellConfig::default());
    let mut compared = 0;
    let mut tables: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
    let mut deserialization_refused = 0;
    for case in cases.as_array().expect("array") {
        let name = case["name"].as_str().expect("name");
        let op = case["op"].as_str().expect("op");
        let payload = match case.get("raw") {
            Some(raw) => raw.as_str().expect("raw").to_owned(),
            None => serde_json::to_string(&case["request"]).expect("request"),
        };
        let uninitialized = case
            .get("uninitialized")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let fresh = AppState::new(ShellConfig::default());
        let st = if uninitialized { &fresh } else { &state };
        // What Tauri does before a command runs: deserialize the arguments. A payload that does
        // not deserialize is refused there and never reaches the core (the bridge's `dispatch`
        // reports it as `badRequest`; the shell rejects the invoke).
        let response =
            match op {
                "init" => serde_json::from_str::<InitConfig>(&payload)
                    .ok()
                    .map(|cfg| match init(st, cfg) {
                        Ok(info) => envelope_ok(&info),
                        Err(e) => envelope_err(&e),
                    }),
                "queryLevel" => serde_json::from_str::<Query>(&payload).ok().map(|q| {
                    match query_level(st, &q) {
                        Ok(r) => envelope_ok(&r),
                        Err(e) => envelope_err(&e),
                    }
                }),
                "nodeDetail" => serde_json::from_str::<NodeDetailRequest>(&payload)
                    .ok()
                    .map(|r| match node_detail(st, &r.query, &r.node) {
                        Ok(d) => envelope_ok(&d),
                        Err(e) => envelope_err(&e),
                    }),
                _ => None, // not one of the three commands
            };
        let Some(response) = response else {
            assert!(
                name.starts_with("bad_request"),
                "{name}: only bad_request cases may be refused before the core"
            );
            deserialization_refused += 1;
            continue;
        };
        let group = case["group"]
            .as_str()
            .unwrap_or_else(|| panic!("{name}: case has no `group` in cases.json"));
        let table = tables.entry(group.to_owned()).or_insert_with(|| {
            let path = golden_dir().join(format!("{group}.json"));
            let text = fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("{name}: cannot read {}: {e}", path.display()));
            serde_json::from_str(&text)
                .unwrap_or_else(|e| panic!("{}: not JSON: {e}", path.display()))
        });
        let expected = table.get(name).unwrap_or_else(|| {
            panic!("{name}: no entry in golden/{group}.json (case missing from the golden file)")
        });
        // Compare parsed values: the normalized response is already key-sorted JSON.
        let actual: Value = serde_json::from_str(&normalize_response(&response))
            .unwrap_or_else(|e| panic!("{name}: response is not JSON: {e}"));
        assert_eq!(
            &actual, expected,
            "{name}: differs from golden/{group}.json"
        );
        compared += 1;
    }
    assert!(compared >= 30, "only {compared} golden cases compared");
    assert!(deserialization_refused >= 1);
}

// ----------------------------------------------------------------------------------------------
// Sources
// ----------------------------------------------------------------------------------------------

#[test]
fn demo_source_loads_and_answers_queries() {
    let state = state_with(&["whosmailing-app"]);
    let info = init(&state, demo(3_000)).expect("init");
    assert!(matches!(info.source, SourceInfo::Demo { count: 3_000, .. }));
    assert_eq!(info.stats.rows, 3_000);
    assert_eq!(info.palette.colors.len(), 11);

    let level = query_level(&state, &domain_query()).expect("level");
    assert!(!level.nodes.is_empty());
    let first = &level.nodes[0];
    let step = PathStep {
        axis: Axis::Domain,
        key: first.key,
    };
    let detail = node_detail(&state, &domain_query(), &step).expect("detail");
    assert_eq!(detail.node.count, first.count);

    // A second init reloads.
    let again = init(&state, demo(500)).expect("reload");
    assert_eq!(again.stats.rows, 500);
}

#[test]
fn a_failed_init_keeps_the_previous_session() {
    let state = state_with(&["whosmailing-app"]);
    init(&state, demo(200)).expect("init");
    let bad = init(&state, demo(0)).unwrap_err();
    assert_eq!(bad.code, "badRequest");
    let still = query_level(&state, &domain_query()).expect("old session still answers");
    assert!(!still.nodes.is_empty());
}

#[test]
fn hostile_demo_count_in_the_environment_is_an_error_not_a_panic() {
    let args = [OsString::from("whosmailing-app")];
    for bad in [
        "",
        "0",
        "nope",
        "5000001",
        "-3",
        "99999999999999999999",
        "1e3",
    ] {
        let value = OsString::from(bad);
        let cfg = ShellConfig::from_args_env(args.clone(), |k| {
            (k == "WHOSMAILING_DEMO_COUNT").then(|| value.clone())
        });
        let state = AppState::new(cfg);
        let result = init(&state, auto());
        if bad.is_empty() {
            assert!(result.is_ok(), "empty means unset");
            continue;
        }
        assert_eq!(result.unwrap_err().code, "badRequest", "{bad:?}");
        assert!(state.session().is_none());
    }
}

#[test]
fn the_request_cannot_name_a_path() {
    // `InitConfig` has no path field and refuses unknown ones: the webview cannot pick a file.
    let json = r#"{"source":"auto","demoCount":null,"demoSeed":null,"path":"C:/x.db"}"#;
    assert!(serde_json::from_str::<InitConfig>(json).is_err());
    let json = r#"{"source":"database","demoCount":null,"demoSeed":null}"#;
    assert!(serde_json::from_str::<InitConfig>(json).is_err());
}

#[test]
fn a_real_database_opens_read_only_and_stays_byte_identical() {
    let dir = Scratch::new("db");
    let db = dir.path("demo copy.db");
    write_demo_db(&db, 2_000);
    let before = fs::read(&db).expect("read db");
    let listing_before = dir.listing();

    let state = state_with_db(&db);
    let info = init(&state, auto()).expect("init from database");
    match &info.source {
        SourceInfo::Database {
            file,
            schema_version,
        } => {
            assert_eq!(file, "demo copy.db", "file name only, never the full path");
            assert!(*schema_version >= 1);
        }
        other => panic!("expected a database source, got {other:?}"),
    }
    assert_eq!(info.stats.rows, 2_000);
    assert_eq!(info.accounts.len(), 1);
    assert_eq!(info.accounts[0].sources, vec![0]);
    assert!(info.accounts[0].email.is_empty());

    // Queries and details, a reload, and an explicit demo request while a database is configured.
    for _ in 0..3 {
        let level = query_level(&state, &domain_query()).expect("level");
        assert!(!level.nodes.is_empty());
        let step = PathStep {
            axis: Axis::Domain,
            key: level.nodes[0].key,
        };
        node_detail(&state, &domain_query(), &step).expect("detail");
    }
    init(&state, auto()).expect("reload");
    let demo_info = init(&state, demo(100)).expect("explicit demo ignores the database");
    assert!(matches!(demo_info.source, SourceInfo::Demo { .. }));
    drop(state);

    assert_eq!(fs::read(&db).expect("read db"), before, "main file changed");
    for name in dir.listing() {
        assert!(
            listing_before.contains(&name) || name.ends_with("-wal") || name.ends_with("-shm"),
            "unexpected new file {name}"
        );
    }
}

#[test]
fn missing_database_is_not_found_and_nothing_is_created() {
    let dir = Scratch::new("missing");
    let missing = dir.path("nope.db");
    let state = state_with_db(&missing);
    let e = init(&state, auto()).unwrap_err();
    assert_eq!(e.code, "notFound");
    assert!(!missing.exists());
    assert!(dir.listing().is_empty(), "{:?}", dir.listing());

    let nested = dir.path("sub dir").join("x.db");
    let e = init(&state_with_db(&nested), auto()).unwrap_err();
    assert_eq!(e.code, "notFound");
    assert!(dir.listing().is_empty(), "no directory is created");
}

#[test]
fn hostile_files_are_refused_and_left_untouched() {
    let dir = Scratch::new("hostile");
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty.db", Vec::new()),
        (
            "garbage.db",
            (0..5_000u32).map(|i| (i * 31 % 251) as u8).collect(),
        ),
        ("text.db", b"SQLite format 3\0 but not really".to_vec()),
    ];
    for (name, bytes) in cases {
        let path = dir.path(name);
        fs::write(&path, &bytes).expect("write");
        let state = state_with_db(&path);
        let e: BackendError = init(&state, auto()).expect_err(name);
        assert!(
            ["corrupt", "sqlite", "io", "invalidInput", "notFound"].contains(&e.code.as_str()),
            "{name}: {}",
            e.code
        );
        assert_ne!(e.code, "timeout", "{name}");
        assert_eq!(fs::read(&path).expect("read"), bytes, "{name} was modified");
        assert!(state.session().is_none());
    }
    // A directory in place of the file.
    let sub = dir.path("a directory");
    fs::create_dir(&sub).expect("mkdir");
    let e = init(&state_with_db(&sub), auto()).unwrap_err();
    assert!(!e.code.is_empty());
}

#[test]
fn concurrent_queries_and_reloads_do_not_deadlock_or_panic() {
    let state = Arc::new(state_with(&["whosmailing-app"]));
    init(&state, demo(1_000)).expect("init");
    let mut handles = Vec::new();
    for i in 0..4u32 {
        let st = Arc::clone(&state);
        handles.push(std::thread::spawn(move || {
            for _ in 0..20 {
                if i == 0 {
                    init(&st, demo(800)).expect("reload");
                } else {
                    query_level(&st, &domain_query()).expect("query during reload");
                }
            }
        }));
    }
    for h in handles {
        h.join().expect("thread");
    }
}

#[test]
fn info_is_serialized_as_the_contract_says() {
    let state = state_with(&["whosmailing-app"]);
    let info: BackendInfo = init(&state, demo(100)).expect("init");
    let v: Value = serde_json::to_value(&info).expect("json");
    assert_eq!(v["mode"], "tauri");
    assert_eq!(v["source"]["kind"], "demo");
    assert_eq!(v["source"]["count"], 100);
}

// ----------------------------------------------------------------------------------------------
// Configuration files (spec 5.3)
// ----------------------------------------------------------------------------------------------

fn read_json(rel: &str) -> Value {
    let text =
        fs::read_to_string(manifest_dir().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

#[test]
fn capability_lists_only_the_seventeen_commands() {
    let cap = read_json("capabilities/default.json");
    assert_eq!(cap["windows"], serde_json::json!(["main"]));
    let mut perms: Vec<&str> = cap["permissions"]
        .as_array()
        .expect("permissions")
        .iter()
        .map(|p| p.as_str().expect("string permission"))
        .collect();
    perms.sort_unstable();
    // Three data commands (step 2), six account commands (step 3), the two app-password commands (step 9), three
    // scan commands (step 4) and three Trash move commands (step 7);
    // `tests/capabilities.rs` checks the lists against the build script, the handler and the generated permissions.
    assert_eq!(
        perms,
        [
            "allow-account-folders",
            "allow-account-list",
            "allow-account-login-app-password",
            "allow-account-login-cancel",
            "allow-account-login-start",
            "allow-account-login-status",
            "allow-account-logout",
            "allow-account-open-app-password-page",
            "allow-backend-init",
            "allow-backend-node-detail",
            "allow-backend-query-level",
            "allow-scan-cancel",
            "allow-scan-start",
            "allow-scan-status",
            "allow-trash-apply",
            "allow-trash-batches",
            "allow-trash-plan",
        ]
    );
    assert!(cap.get("remote").is_none(), "no remote capability");
    let caps_dir = fs::read_dir(manifest_dir().join("capabilities")).expect("dir");
    let json_files = caps_dir
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .count();
    assert_eq!(json_files, 1, "exactly one capability file");
}

#[test]
fn tauri_conf_matches_section_5_3() {
    let conf = read_json("tauri.conf.json");
    assert_eq!(conf["build"]["devUrl"], "http://127.0.0.1:5173");
    // Spec 08 section 5.1: the bundle is configured for `make dist`; `make app-build` keeps `--no-bundle`.
    let bundle = &conf["bundle"];
    assert_eq!(bundle["active"], true);
    assert_eq!(bundle["targets"], serde_json::json!(["nsis"]));
    assert_eq!(bundle["createUpdaterArtifacts"], false);
    assert_eq!(bundle["windows"]["nsis"]["installMode"], "currentUser");
    assert_eq!(bundle["windows"]["webviewInstallMode"]["type"], "skip");
    for key in ["resources", "externalBin", "updater"] {
        assert!(bundle.get(key).is_none(), "no bundle.{key} (invariant I52)");
    }
    for key in ["signCommand", "certificateThumbprint"] {
        assert!(bundle["windows"].get(key).is_none(), "no signing: {key}");
    }
    for key in ["signingIdentity", "providerShortName"] {
        assert!(bundle["macOS"].get(key).is_none(), "no signing: {key}");
    }
    assert!(
        conf.get("plugins")
            .is_none_or(|p| p.get("updater").is_none())
    );
    // Tauri adds `libwebkit2gtk-4.1-0` and `libgtk-3-0` to the `.deb` itself: listing them again doubled them.
    assert!(
        bundle["linux"]["deb"].get("depends").is_none(),
        "no deb depends of our own"
    );
    assert_eq!(
        bundle["linux"]["deb"]["recommends"],
        serde_json::json!(["gnome-keyring"])
    );
    let app = &conf["app"];
    assert_eq!(app["withGlobalTauri"], false);
    assert_eq!(app["security"]["freezePrototype"], true);
    assert_eq!(app["security"]["assetProtocol"]["enable"], false);
    assert!(
        app["security"]
            .get("dangerousDisableAssetCspModification")
            .is_none()
    );
    let window = &app["windows"][0];
    assert_eq!(window["label"], "main");
    assert_eq!(window["dragDropEnabled"], false);
    assert_eq!(
        window["create"], false,
        "the window is created in code, with handlers"
    );
    assert_eq!(app["windows"].as_array().expect("windows").len(), 1);
    assert_eq!(
        (window["width"].as_u64(), window["height"].as_u64()),
        (Some(1316), Some(804))
    );
    assert_eq!(
        (window["minWidth"].as_u64(), window["minHeight"].as_u64()),
        (Some(900), Some(600))
    );
    assert_eq!(window["title"], "WhosMailing");
    assert!(
        conf.get("plugins")
            .is_none_or(|p| p.as_object().is_some_and(|o| o.is_empty()))
    );

    for key in ["csp", "devCsp"] {
        let csp = app["security"][key].as_str().expect(key);
        assert!(csp.starts_with("default-src 'none'"), "{key}");
        assert!(!csp.contains("unsafe-eval"), "{key}");
        assert!(!csp.contains("unsafe-inline"), "{key}");
        assert!(
            csp.contains("connect-src ipc: http://ipc.localhost"),
            "{key}"
        );
        assert!(csp.contains("object-src 'none'"), "{key}");
        assert!(csp.contains("base-uri 'none'"), "{key}");
        assert!(csp.contains("form-action 'none'"), "{key}");
    }
    let csp = app["security"]["csp"].as_str().expect("csp");
    assert!(
        !csp.contains("127.0.0.1") && !csp.contains("localhost:"),
        "{csp}"
    );
    let dev = app["security"]["devCsp"].as_str().expect("devCsp");
    assert!(
        dev.contains("ws://127.0.0.1:5173") && !dev.contains("//localhost:"),
        "{dev}"
    );
}

#[test]
fn cargo_manifest_has_no_plugin() {
    let manifest = fs::read_to_string(manifest_dir().join("Cargo.toml")).expect("Cargo.toml");
    assert!(
        !manifest.contains("tauri-plugin"),
        "no Tauri plugin (shell, fs, http, opener...)"
    );
}
