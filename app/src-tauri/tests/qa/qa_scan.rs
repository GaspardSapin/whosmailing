//! QA step 4, shell: the scan core and `backend_init({source: "account"})` attacked from the spec (04 sections 8.3,
//! 10, 11 and invariant I16), over an in-process fake engine (the shell has no `fake-endpoints`). No webview, no
//! network, no keyring. The developer suite is `scan.rs`; this one adds a one-scan-at-a-time engine under 16
//! simultaneous starts, hostile databases and file names behind `init(account)`, a poisoned live lock, the
//! wire shape of the request and the snapshot, and a differential between the live and the fixed session.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

use whosmailing_app::accounts::{AccountsEngine, AccountsState, LoginControl};
use whosmailing_app::core::{AppState, ShellConfig, init};
use whosmailing_app::scan::{self, ScanControl, ScanEngine, ScanSlot};
use whosmailing_bridge::{
    ConnectedAccount, FolderList, InitConfig, InitSource, LiveSession, LoginStatus, LogoutResult,
    Mode, Queryable, ScanPhase, ScanRequest, ScanRunRequest, ScanStatus, Session, SourceInfo,
};
use whosmailing_engine::{AccountRef, EngineError, LoginOptions, ScanProblem};
use whosmailing_model::demo::{DEMO_MAILBOX, DemoConfig, generate};
use whosmailing_model::{Flags, MessageInput, Model};
use whosmailing_store::Store;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---------------------------------------------------------------------------------------------------------------
// An engine that, like the real one, runs one scan at a time
// ---------------------------------------------------------------------------------------------------------------

#[derive(Default)]
struct World {
    running: Mutex<Option<u32>>,
    started: AtomicU32,
    built: AtomicU32,
}

struct OneAtATime(Arc<World>);

struct Handle {
    world: Arc<World>,
    account: u32,
    model: Arc<RwLock<Model>>,
    phase: Mutex<ScanPhase>,
}

impl ScanControl for Handle {
    fn status(&self) -> ScanStatus {
        ScanStatus {
            phase: *lock(&self.phase),
            account_id: Some(self.account),
            ..ScanStatus::default()
        }
    }

    fn cancel(&self) {
        *lock(&self.phase) = ScanPhase::Stopped;
        let mut running = lock(&self.world.running);
        if *running == Some(self.account) {
            *running = None;
        }
    }

    fn model(&self) -> Arc<RwLock<Model>> {
        Arc::clone(&self.model)
    }
}

impl ScanEngine for OneAtATime {
    type Scan = Handle;

    async fn start_scan(
        &self,
        account: AccountRef,
        _run: ScanRunRequest,
    ) -> Result<Handle, EngineError> {
        let AccountRef::Id(id) = account else {
            return Err(EngineError::AccountNotFound);
        };
        // The check and the claim are one step, as in the engine (`ScanSlot` of the engine).
        {
            let mut running = lock(&self.0.running);
            if running.is_some() {
                return Err(EngineError::Scan(ScanProblem::Busy));
            }
            *running = Some(id);
        }
        tokio::task::yield_now().await;
        self.0.started.fetch_add(1, Ordering::SeqCst);
        Ok(Handle {
            world: Arc::clone(&self.0),
            account: id,
            model: Arc::new(RwLock::new(Model::new())),
            phase: Mutex::new(ScanPhase::Scanning),
        })
    }
}

struct NoLogin;

impl LoginControl for NoLogin {
    fn status(&self) -> LoginStatus {
        unreachable!("the scan tests never log in")
    }

    fn cancel(&self) {}
}

impl AccountsEngine for OneAtATime {
    type Login = NoLogin;

    async fn accounts(&self) -> Result<Vec<ConnectedAccount>, EngineError> {
        Ok(Vec::new())
    }

    async fn start_login(&self, _: &str, _: LoginOptions) -> Result<NoLogin, EngineError> {
        Err(EngineError::Internal("not used"))
    }

    async fn start_app_password_login(
        &self,
        _: &str,
        _: whosmailing_auth::AppPassword,
        _: LoginOptions,
    ) -> Result<NoLogin, EngineError> {
        Err(EngineError::Internal("not used"))
    }

    async fn open_app_password_page(&self) -> Result<(), EngineError> {
        Err(EngineError::Internal("not used"))
    }

    async fn folders(&self, _: AccountRef) -> Result<FolderList, EngineError> {
        Err(EngineError::Internal("not used"))
    }

    async fn logout(&self, _: AccountRef) -> Result<LogoutResult, EngineError> {
        Err(EngineError::Internal("not used"))
    }
}

fn harness() -> (
    Arc<World>,
    Arc<AccountsState<OneAtATime>>,
    Arc<ScanSlot<Handle>>,
) {
    let world = Arc::new(World::default());
    let for_factory = Arc::clone(&world);
    let state = AccountsState::new(move || {
        for_factory.built.fetch_add(1, Ordering::SeqCst);
        Ok(OneAtATime(Arc::clone(&for_factory)))
    });
    (world, Arc::new(state), Arc::new(ScanSlot::new()))
}

fn request(id: u32) -> ScanRequest {
    ScanRequest {
        account_id: id,
        run: ScanRunRequest::Auto,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// scan_start under concurrency, status and cancel storms
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sixteen_simultaneous_starts_give_one_scan_and_fifteen_scan_busy_for_ten_rounds() {
    for round in 0..10 {
        let (world, accounts, slot) = harness();
        let mut tasks = Vec::new();
        for id in 1..=16_u32 {
            let (accounts, slot) = (accounts.clone(), slot.clone());
            tasks.push(tokio::spawn(async move {
                (id, scan::start(&accounts, &slot, request(id)).await)
            }));
        }
        let mut winners = Vec::new();
        let mut busy = 0;
        for t in tasks {
            let (id, r) = t.await.unwrap();
            match r {
                Ok(status) => {
                    assert_eq!(status.account_id, Some(id));
                    winners.push(id);
                }
                Err(e) => {
                    assert_eq!(e.code, "scanBusy", "round {round}: {e:?}");
                    busy += 1;
                }
            }
        }
        assert_eq!((winners.len(), busy), (1, 15), "round {round}");
        assert_eq!(world.started.load(Ordering::SeqCst), 1);
        assert_eq!(
            world.built.load(Ordering::SeqCst),
            1,
            "one engine per process"
        );
        // The slot follows the winner, and a status poll storm sees no other scan.
        let winner = winners[0];
        assert_eq!(
            scan::status(&slot).account_id,
            Some(winner),
            "round {round}"
        );
        let mut polls = Vec::new();
        for _ in 0..8 {
            let slot = slot.clone();
            polls.push(tokio::spawn(async move {
                for _ in 0..200 {
                    assert_eq!(scan::status(&slot).account_id, Some(winner));
                }
            }));
        }
        for p in polls {
            p.await.unwrap();
        }
        // Cancel storm: every call is harmless, the phase settles on stopped.
        let mut cancels = Vec::new();
        for _ in 0..8 {
            let slot = slot.clone();
            cancels.push(tokio::spawn(async move { scan::cancel(&slot).phase }));
        }
        for c in cancels {
            assert_eq!(c.await.unwrap(), ScanPhase::Stopped);
        }
        // After the cancel a new scan can start.
        scan::start(&accounts, &slot, request(99))
            .await
            .expect("the slot is free again");
        assert_eq!(scan::status(&slot).account_id, Some(99));
    }
}

#[tokio::test]
async fn extreme_account_ids_are_forwarded_untouched_and_never_panic() {
    for id in [0_u32, 1, u32::MAX, u32::MAX - 1, 65_536] {
        let (_world, accounts, slot) = harness();
        let status = scan::start(&accounts, &slot, request(id)).await.unwrap();
        assert_eq!(status.account_id, Some(id));
    }
}

#[tokio::test]
async fn a_factory_that_fails_is_an_error_not_a_panic_and_the_slot_stays_empty() {
    let state: AccountsState<OneAtATime> =
        AccountsState::new(|| Err(whosmailing_bridge::BackendError::internal("no engine")));
    let slot: ScanSlot<Handle> = ScanSlot::new();
    let e = scan::start(&state, &slot, request(1)).await.unwrap_err();
    assert!(!e.code.is_empty());
    assert_eq!(scan::status(&slot).phase, ScanPhase::Idle);
    assert!(slot.live_model().is_none());
}

#[test]
fn the_idle_snapshot_is_exactly_the_documented_shape() {
    let v = serde_json::to_value(scan::idle_status()).unwrap();
    let keys: std::collections::BTreeSet<&str> =
        v.as_object().unwrap().keys().map(String::as_str).collect();
    let want: std::collections::BTreeSet<&str> = [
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
        // Step 5 (spec 05 section 9).
        "kind",
        "revision",
        "sync",
        // Step 6 (spec 06 section 10).
        "attachments",
        // Step 7 (spec 07 section 9): the Trash move counters, `null` unless `kind` is `trash`.
        "trash",
    ]
    .into_iter()
    .collect();
    assert_eq!(keys, want);
    assert_eq!(v["phase"], "idle");
    assert!(v["accountId"].is_null() && v["messagesTotal"].is_null() && v["error"].is_null());
    assert_eq!(v["messagesDone"], 0);
    assert_eq!(
        (v["kind"].as_str(), v["revision"].as_u64()),
        (Some("scan"), Some(0))
    );
    assert!(v["sync"].is_null() && v["trash"].is_null());
}

// ---------------------------------------------------------------------------------------------------------------
// What the webview can send (I16): the request is one integer and nothing else
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_scan_request_accepts_exactly_one_unsigned_integer() {
    let ok: ScanRequest = serde_json::from_str(r#"{"accountId":7}"#).unwrap();
    assert_eq!(ok.account_id, 7);
    assert_eq!(
        serde_json::from_str::<ScanRequest>(r#"{"accountId":4294967295}"#)
            .unwrap()
            .account_id,
        u32::MAX
    );
    for bad in [
        r#"{}"#,
        r#"{"accountId":-1}"#,
        r#"{"accountId":4294967296}"#,
        r#"{"accountId":1.5}"#,
        r#"{"accountId":"1"}"#,
        r#"{"accountId":null}"#,
        r#"{"accountId":[1]}"#,
        r#"{"account_id":1}"#,
        r#"1"#,
        r#"null"#,
        r#""""#,
    ] {
        assert!(
            serde_json::from_str::<ScanRequest>(bad).is_err(),
            "accepted: {bad}"
        );
    }
    // A request that also names a path, a URL, a database or a mailbox must not carry them anywhere. Either the
    // parse refuses it, or the extra field is dropped: the type has one field, so nothing can reach the engine.
    for extra in [
        r#"{"accountId":1,"path":"C:/x.db"}"#,
        r#"{"accountId":1,"db":"x"}"#,
        r#"{"accountId":1,"mailbox":"INBOX"}"#,
    ] {
        if let Ok(r) = serde_json::from_str::<ScanRequest>(extra) {
            assert_eq!(
                r,
                ScanRequest {
                    account_id: 1,
                    run: ScanRunRequest::Auto
                }
            );
        }
    }
    // Step 6: the closed run kind defaults to `auto` and is serialized (spec 06 section 10).
    assert_eq!(
        serde_json::to_string(&ok).unwrap(),
        r#"{"accountId":7,"run":"auto"}"#
    );
}

// ---------------------------------------------------------------------------------------------------------------
// init({source: "account"}) on hostile databases and names
// ---------------------------------------------------------------------------------------------------------------

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = std::env::temp_dir()
            .join(format!("whosmailing-qa-scan-{tag}-{}", std::process::id()))
            .join("dir with space");
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Some(parent) = self.0.parent() {
            let _ = fs::remove_dir_all(parent);
        }
    }
}

fn write_db(path: &Path, count: u32, account: &str) {
    let cfg = DemoConfig {
        count,
        account: account.to_owned(),
        ..DemoConfig::default()
    };
    let model = generate(&cfg);
    let mut store = Store::open(path).unwrap();
    let id = store.ensure_account(&cfg.account).unwrap();
    store.ensure_mailbox(id, DEMO_MAILBOX, 1).unwrap();
    store.save_model(&model).unwrap();
}

fn account_request() -> InitConfig {
    InitConfig {
        source: InitSource::Account,
        demo_count: None,
        demo_seed: None,
    }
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

fn invisible_or_control(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}')
}

#[test]
fn a_database_that_is_not_a_database_is_a_typed_error_and_the_file_is_untouched() {
    let scratch = Scratch::new("garbage");
    let db = scratch.file("junk.db");
    fs::write(&db, b"not a database at all\n".repeat(500)).unwrap();
    let before = fs::read(&db).unwrap();
    let state = state_with_db(&db);
    let e = init(&state, account_request()).unwrap_err();
    assert!(
        ["corrupt", "notFound", "invalidInput", "sqlite"].contains(&e.code.as_str()),
        "{e:?}"
    );
    assert!(state.session().is_none());
    assert_eq!(fs::read(&db).unwrap(), before);
    let siblings: Vec<_> = fs::read_dir(&scratch.0)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(
        siblings.len(),
        1,
        "nothing was created beside it: {siblings:?}"
    );
    // The same through the session builder, with a live model: the database still has to be readable.
    let live = Arc::new(RwLock::new(Model::new()));
    assert!(scan::account_session(Some(live), &db).is_err());
    assert_eq!(fs::read(&db).unwrap(), before);
}

#[test]
fn an_empty_file_and_a_directory_in_place_of_the_database_are_clean_errors() {
    let scratch = Scratch::new("empty");
    let empty = scratch.file("empty.db");
    fs::write(&empty, b"").unwrap();
    let state = state_with_db(&empty);
    let e = init(&state, account_request());
    assert!(
        e.is_err() || state.session().is_some(),
        "an empty file is refused or an empty database, never a panic"
    );
    let dir = scratch.file("a-directory.db");
    fs::create_dir_all(&dir).unwrap();
    let state = state_with_db(&dir);
    assert!(init(&state, account_request()).is_err());
    assert!(dir.is_dir());
}

#[test]
fn the_account_list_and_the_file_name_of_a_hostile_database_are_sanitized_and_clipped() {
    let scratch = Scratch::new("hostile");
    // An address with a bidi override, a zero-width space and a control character, and a very long one.
    let evil = "bo\u{202e}b\u{200b}@exa\u{7}mple.test";
    let long = format!("{}@example.test", "a".repeat(400));
    // Windows refuses a bidi override in a path SQLite opens; Unix takes any byte.
    let rlo = if cfg!(unix) { "\u{202e}" } else { "" };
    let name = format!("scan{rlo}{}.db", "x".repeat(60));
    let db = scratch.file(&name);
    {
        let mut store = Store::open(&db).unwrap();
        for email in [evil, long.as_str()] {
            // The store may refuse such an address; whatever it accepts must not reach the UI raw.
            let _ = store.ensure_account(email);
        }
    }
    let state = state_with_db(&db);
    let info = init(&state, account_request()).expect("init");
    for a in &info.accounts {
        assert!(
            !a.email.chars().any(invisible_or_control),
            "raw hostile text on the wire: {:?}",
            a.email
        );
        assert!(
            a.email.chars().count() <= 256,
            "{} chars",
            a.email.chars().count()
        );
    }
    let SourceInfo::Database { file, .. } = &info.source else {
        panic!("{:?}", info.source)
    };
    assert!(!file.chars().any(invisible_or_control), "{file:?}");
    assert!(file.chars().count() <= 256);
    let json = serde_json::to_string(&info).unwrap();
    assert!(!json.contains("dir with space"), "a path crossed the wire");
    // Positive control (spec 11 I98): the path that must not cross the wire does hold the marker looked for.
    assert!(db.to_string_lossy().contains("whosmailing-qa-scan"));
    assert!(
        !json.contains("whosmailing-qa-scan"),
        "a path crossed the wire"
    );
}

#[test]
fn account_init_never_writes_to_a_wal_database_beyond_sqlites_own_side_files() {
    let scratch = Scratch::new("wal");
    let db = scratch.file("scan.db");
    write_db(&db, 400, "qa@example.test");
    let before = fs::read(&db).unwrap();
    let state = state_with_db(&db);
    for _ in 0..5 {
        let info = init(&state, account_request()).unwrap();
        assert_eq!(info.stats.rows, 400);
    }
    assert_eq!(
        fs::read(&db).unwrap(),
        before,
        "the main file is byte-identical after five loads"
    );
    let names: Vec<String> = fs::read_dir(&scratch.0)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    for n in &names {
        assert!(
            n == "scan.db" || n == "scan.db-wal" || n == "scan.db-shm",
            "{n}"
        );
    }
}

#[test]
fn a_live_model_survives_a_database_that_loses_its_rows_and_the_database_is_not_reread() {
    // With a live model the rows come from memory: truncating the database rows afterwards changes nothing.
    let scratch = Scratch::new("live");
    let db = scratch.file("scan.db");
    write_db(&db, 200, "qa@example.test");
    let live = Arc::new(RwLock::new(Model::new()));
    let session = scan::account_session(Some(Arc::clone(&live)), &db).unwrap();
    assert_eq!(session.info().stats.rows, 0);
    let labels: [&str; 0] = [];
    for uid in 1..=50_u32 {
        live.write().unwrap().append(&[MessageInput {
            src: 0,
            uid,
            gm_msgid: u64::from(uid),
            size: 10,
            day: 20_000,
            flags: Flags::default(),
            labels: &labels,
            party: None,
        }]);
        assert_eq!(
            session.info().stats.rows,
            uid,
            "fresh statistics at every info() call"
        );
    }
}

#[test]
fn a_poisoned_live_lock_is_an_internal_error_and_never_a_panic() {
    let live = Arc::new(RwLock::new(Model::new()));
    let poisoner = Arc::clone(&live);
    let _ = std::thread::spawn(move || {
        let _guard = poisoner.write().unwrap();
        panic!("a writer died holding the lock");
    })
    .join();
    assert!(live.is_poisoned());
    let scratch = Scratch::new("poison");
    let db = scratch.file("scan.db");
    write_db(&db, 20, "qa@example.test");
    let session = scan::account_session(Some(live), &db)
        .expect("a poisoned model does not stop the session being built");
    let q = serde_json::from_value(serde_json::json!({
        "surface": "count", "box": "all", "read": "all", "sources": [], "groupBy": ["domain"], "path": [],
        "search": null, "limit": 10, "sort": "surface", "descending": true, "generation": null
    }))
    .unwrap();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| session.query_level(&q)));
    let e = r
        .expect("query_level must not panic on a poisoned lock")
        .expect_err("an error");
    assert_eq!(e.code, "internal");
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| session.info())).is_ok(),
        "info() must not panic either"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// The live session equals the fixed one on the same data, and the search cap holds on both
// ---------------------------------------------------------------------------------------------------------------

fn query(group_by: &[&str], search: Option<&str>, sources: &[u16]) -> whosmailing_bridge::Query {
    serde_json::from_value(serde_json::json!({
        "surface": "count", "box": "all", "read": "all", "sources": sources, "groupBy": group_by, "path": [],
        "search": search, "limit": 50, "sort": "surface", "descending": true, "generation": null
    }))
    .unwrap()
}

#[test]
fn the_live_session_answers_exactly_like_a_fixed_session_over_the_same_model() {
    let cfg = DemoConfig {
        count: 3_000,
        ..DemoConfig::default()
    };
    let fixed_model = generate(&cfg);
    let live_model = Arc::new(RwLock::new(generate(&cfg)));
    let source = SourceInfo::Database {
        file: "x.db".into(),
        schema_version: 1,
    };
    let fixed = Session::from_model(fixed_model, source.clone(), Vec::new(), Mode::Tauri, 0);
    let live = LiveSession::new(live_model, source, Vec::new(), Mode::Tauri);
    for (axes, search, sources) in [
        (vec!["domain"], None, vec![]),
        (vec!["sender"], None, vec![]),
        (vec!["year", "domain"], None, vec![]),
        (vec!["label"], None, vec![]),
        (vec!["subdomain", "sender"], None, vec![]),
        (vec!["domain"], Some("a"), vec![]),
        (vec!["domain"], Some("\u{e9}"), vec![]),
        (vec!["domain"], None, vec![0]),
        (vec!["domain"], None, vec![7]),
    ] {
        let q = query(&axes, search, &sources);
        let a = Queryable::query_level(&fixed, &q);
        let b = Queryable::query_level(&live, &q);
        assert_eq!(a.is_ok(), b.is_ok(), "{axes:?} {search:?} {sources:?}");
        if let (Ok(mut a), Ok(b)) = (a, b) {
            a.elapsed_us = b.elapsed_us; // the only field that is a measure, not data
            assert_eq!(a, b, "{axes:?} {search:?} {sources:?}");
        }
    }
    // The search cap counts characters, not bytes, on both: 256 accepted, 257 refused.
    for text in [
        "a".repeat(256),
        "\u{e9}".repeat(256),
        "\u{1f600}".repeat(256),
    ] {
        assert!(
            Queryable::query_level(&live, &query(&["domain"], Some(&text), &[])).is_ok(),
            "{} chars",
            text.chars().count()
        );
        assert!(Queryable::query_level(&fixed, &query(&["domain"], Some(&text), &[])).is_ok());
    }
    for text in [
        "a".repeat(257),
        "\u{e9}".repeat(257),
        "\u{1f600}".repeat(257),
    ] {
        let e = Queryable::query_level(&live, &query(&["domain"], Some(&text), &[])).unwrap_err();
        assert_eq!(e.code, "badRequest");
        let e = Queryable::query_level(&fixed, &query(&["domain"], Some(&text), &[])).unwrap_err();
        assert_eq!(e.code, "badRequest");
    }
}

#[test]
fn queries_during_a_burst_of_appends_never_deadlock_and_totals_only_grow() {
    let model = Arc::new(RwLock::new(Model::new()));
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
    let writer = {
        let model = Arc::clone(&model);
        std::thread::spawn(move || {
            let labels: [&str; 0] = [];
            for chunk in 0..200_u32 {
                let mut guard = model.write().unwrap();
                for i in 0..50 {
                    let uid = chunk * 50 + i + 1;
                    guard.append(&[MessageInput {
                        src: 0,
                        uid,
                        gm_msgid: u64::from(uid),
                        size: 100,
                        day: 19_000 + chunk % 300,
                        flags: Flags::default(),
                        labels: &labels,
                        party: None,
                    }]);
                }
            }
        })
    };
    let readers: Vec<_> = (0..4)
        .map(|_| {
            let live = Arc::clone(&live);
            std::thread::spawn(move || {
                let mut last = 0;
                let q = query(&["year"], None, &[]);
                for _ in 0..300 {
                    let rows = live.info().stats.rows;
                    assert!(rows >= last, "the row count went backwards");
                    last = rows;
                    if let Ok(level) = live.query_level(&q) {
                        assert!(u64::from(level.totals.count) <= 10_000);
                    }
                }
            })
        })
        .collect();
    writer.join().unwrap();
    for r in readers {
        r.join().unwrap();
    }
    assert_eq!(live.info().stats.rows, 10_000);
}

#[test]
fn the_other_sources_still_work_after_an_account_init_and_a_failed_one() {
    let scratch = Scratch::new("mix");
    let db = scratch.file("scan.db");
    write_db(&db, 100, "qa@example.test");
    let state = state_with_db(&db);
    assert_eq!(init(&state, account_request()).unwrap().stats.rows, 100);
    let demo = InitConfig {
        source: InitSource::Demo,
        demo_count: Some(50),
        demo_seed: None,
    };
    assert_eq!(init(&state, demo).unwrap().stats.rows, 50);
    fs::remove_file(&db).unwrap();
    assert!(init(&state, account_request()).is_err());
    assert_eq!(
        state.session().unwrap().info().stats.rows,
        50,
        "the failed init kept the demo session"
    );
}
