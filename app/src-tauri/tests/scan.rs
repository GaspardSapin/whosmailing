//! Black-box tests of the scan core of the shell (spec `docs/specs/04-scan.md` sections 8.3, 10 and 16),
//! written against `whosmailing_app::scan` over an in-process fake engine: no webview, no network, no keyring.
//!
//! - `scan_start` forwards `AccountRef::Id`, keeps the handle, maps every refusal to its wire code
//!   (`scanBusy`, `scanRefused` with `details.reason`, `busy`);
//! - `scan_status` is a cheap snapshot (idle with no scan, never builds the engine) and `scan_cancel` is
//!   idempotent;
//! - `backend_init({source: "account"})` is a live session over the model of the scan when there is one, else
//!   the shell's database read-only, and never takes a path from the webview.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

use whosmailing_app::accounts::{AccountsEngine, AccountsState, LoginControl};
use whosmailing_app::core::{AppState, ShellConfig, init};
use whosmailing_app::scan::{self, ScanControl, ScanEngine, ScanSlot};
use whosmailing_bridge::{
    AttachmentsStatus, ConnectedAccount, DetailValue, FolderList, InitConfig, InitSource,
    LoginStatus, LogoutResult, ScanKind, ScanPhase, ScanRequest, ScanRunRequest, ScanStatus,
    SourceInfo, SyncStage, SyncStatus,
};
use whosmailing_engine::{AccountRef, EngineError, LoginOptions, ScanProblem};
use whosmailing_model::demo::{DEMO_MAILBOX, DemoConfig, generate};
use whosmailing_model::{Flags, MessageInput, Model};
use whosmailing_store::Store;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

// ----------------------------------------------------------------------------------------------
// The fake engine
// ----------------------------------------------------------------------------------------------

#[derive(Default)]
struct World {
    calls: Mutex<Vec<String>>,
    /// The `run` of every `start_scan` call, in order.
    runs: Mutex<Vec<ScanRunRequest>>,
    built: AtomicU32,
    cancels: AtomicU32,
    next_error: Mutex<Option<EngineError>>,
    rows: Mutex<u32>,
    /// A status every fake scan returns instead of the built one (a sync, for the pass-through tests).
    status_override: Mutex<Option<ScanStatus>>,
    /// A model every started scan shares, as the engine's model cache does for successive runs (spec 05 D14).
    shared_model: Mutex<Option<Arc<RwLock<Model>>>>,
}

struct FakeEngine(Arc<World>);

struct FakeScan {
    world: Arc<World>,
    account: u32,
    model: Arc<RwLock<Model>>,
    phase: Mutex<ScanPhase>,
}

impl ScanControl for FakeScan {
    fn status(&self) -> ScanStatus {
        if let Some(over) = lock(&self.world.status_override).clone() {
            return over;
        }
        ScanStatus {
            phase: *lock(&self.phase),
            account_id: Some(self.account),
            messages_done: u64::from(*lock(&self.world.rows)),
            connections_target: 6,
            ..ScanStatus::default()
        }
    }

    fn cancel(&self) {
        self.world.cancels.fetch_add(1, Ordering::SeqCst);
        *lock(&self.phase) = ScanPhase::Stopped;
    }

    fn model(&self) -> Arc<RwLock<Model>> {
        Arc::clone(&self.model)
    }
}

impl ScanEngine for FakeEngine {
    type Scan = FakeScan;

    async fn start_scan(
        &self,
        account: AccountRef,
        run: ScanRunRequest,
    ) -> Result<FakeScan, EngineError> {
        lock(&self.0.calls).push(format!("start_scan:{account:?}"));
        lock(&self.0.runs).push(run);
        if let Some(e) = lock(&self.0.next_error).take() {
            return Err(e);
        }
        let AccountRef::Id(id) = account else {
            return Err(EngineError::AccountNotFound);
        };
        Ok(FakeScan {
            world: Arc::clone(&self.0),
            account: id,
            model: lock(&self.0.shared_model)
                .clone()
                .unwrap_or_else(|| Arc::new(RwLock::new(Model::new()))),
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

impl AccountsEngine for FakeEngine {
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

fn harness() -> (Arc<World>, AccountsState<FakeEngine>, ScanSlot<FakeScan>) {
    let world = Arc::new(World::default());
    let for_factory = Arc::clone(&world);
    let state = AccountsState::new(move || {
        for_factory.built.fetch_add(1, Ordering::SeqCst);
        Ok(FakeEngine(Arc::clone(&for_factory)))
    });
    (world, state, ScanSlot::new())
}

fn request(id: u32) -> ScanRequest {
    ScanRequest {
        account_id: id,
        run: ScanRunRequest::Auto,
    }
}

// ----------------------------------------------------------------------------------------------
// scan_start, scan_status, scan_cancel
// ----------------------------------------------------------------------------------------------

#[tokio::test]
async fn start_forwards_the_account_id_keeps_the_handle_and_returns_the_snapshot() {
    let (world, accounts, slot) = harness();
    let status = scan::start(&accounts, &slot, request(7))
        .await
        .expect("start");
    assert_eq!(status.phase, ScanPhase::Scanning);
    assert_eq!(status.account_id, Some(7));
    assert_eq!(lock(&world.calls).as_slice(), ["start_scan:Id(7)"]);
    // The handle is kept: the next snapshot comes from it.
    *lock(&world.rows) = 4_200;
    assert_eq!(scan::status(&slot).messages_done, 4_200);
    assert_eq!(world.built.load(Ordering::SeqCst), 1);
}

/// Spec 06 section 12.1: `run` reaches the engine as the closed enum, `auto` by default, and the attachments
/// status (`kind`, `attachments`) passes through the three commands untouched.
#[tokio::test]
async fn the_run_of_the_request_reaches_the_engine_and_an_attachments_status_passes_through() {
    let (world, accounts, slot) = harness();
    scan::start(&accounts, &slot, request(1))
        .await
        .expect("start auto");
    let pass = ScanStatus {
        phase: ScanPhase::Scanning,
        kind: ScanKind::Attachments,
        account_id: Some(1),
        attachments: Some(AttachmentsStatus {
            rows_total: 1_000,
            rows_done: 620,
            with_attachments: 90,
            parts: 130,
            ..AttachmentsStatus::default()
        }),
        ..ScanStatus::default()
    };
    *lock(&world.status_override) = Some(pass.clone());
    let started = scan::start(
        &accounts,
        &slot,
        ScanRequest {
            account_id: 1,
            run: ScanRunRequest::Attachments,
        },
    )
    .await
    .expect("start attachments");
    assert_eq!(started, pass);
    assert_eq!(scan::status(&slot), pass);
    assert_eq!(scan::cancel(&slot), pass);
    assert_eq!(
        lock(&world.runs).as_slice(),
        [ScanRunRequest::Auto, ScanRunRequest::Attachments]
    );
    let json = serde_json::to_value(&pass).unwrap();
    assert_eq!(json["kind"], "attachments");
    assert_eq!(json["attachments"]["rowsDone"], 620);
}

/// Spec 05 section 11.1: no new command and no new field in the shell; a sync status is the engine's DTO, passed
/// through `scan_start`, `scan_status` and `scan_cancel` untouched.
#[tokio::test]
async fn a_sync_status_passes_through_start_status_and_cancel_unchanged() {
    let (world, accounts, slot) = harness();
    let sync = ScanStatus {
        phase: ScanPhase::Scanning,
        kind: ScanKind::Sync,
        account_id: Some(3),
        revision: 17,
        sync: Some(SyncStatus {
            stage: SyncStage::Changes,
            new_messages: 4,
            updated: 312,
            removed: 1,
            ..SyncStatus::default()
        }),
        ..ScanStatus::default()
    };
    *lock(&world.status_override) = Some(sync.clone());
    assert_eq!(
        scan::start(&accounts, &slot, request(3))
            .await
            .expect("start"),
        sync
    );
    assert_eq!(scan::status(&slot), sync);
    assert_eq!(scan::cancel(&slot), sync);
    // Still plain camelCase JSON with `null` for the absent counters of a scan.
    let json = serde_json::to_value(&sync).expect("serialize");
    assert_eq!(json["kind"], "sync");
    assert_eq!(json["revision"], 17);
    assert_eq!(json["sync"]["stage"], "changes");
    assert_eq!(json["sync"]["updated"], 312);
    let idle = serde_json::to_value(scan::idle_status()).expect("serialize");
    assert_eq!(
        (idle["kind"].as_str(), idle["sync"].is_null()),
        (Some("scan"), true)
    );
}

#[tokio::test]
async fn status_is_idle_before_any_scan_and_never_builds_the_engine() {
    let (world, accounts, slot) = harness();
    let s = scan::status(&slot);
    assert_eq!(s.phase, ScanPhase::Idle);
    assert_eq!(s.account_id, None);
    assert_eq!(scan::cancel(&slot).phase, ScanPhase::Idle);
    assert_eq!(world.built.load(Ordering::SeqCst), 0, "lazy");
    assert_eq!(world.cancels.load(Ordering::SeqCst), 0);
    drop(accounts);
}

#[tokio::test]
async fn cancel_reaches_the_scan_and_is_idempotent() {
    let (world, accounts, slot) = harness();
    scan::start(&accounts, &slot, request(1))
        .await
        .expect("start");
    assert_eq!(scan::cancel(&slot).phase, ScanPhase::Stopped);
    assert_eq!(scan::cancel(&slot).phase, ScanPhase::Stopped);
    assert_eq!(
        world.cancels.load(Ordering::SeqCst),
        2,
        "each call is forwarded"
    );
    // The terminal snapshot stays readable.
    assert_eq!(scan::status(&slot).phase, ScanPhase::Stopped);
}

#[tokio::test]
async fn a_new_start_replaces_the_handle_and_a_failed_one_keeps_the_old() {
    let (world, accounts, slot) = harness();
    scan::start(&accounts, &slot, request(1))
        .await
        .expect("first");
    *lock(&world.next_error) = Some(EngineError::Scan(ScanProblem::Busy));
    let e = scan::start(&accounts, &slot, request(2)).await.unwrap_err();
    assert_eq!(e.code, "scanBusy");
    assert_eq!(
        scan::status(&slot).account_id,
        Some(1),
        "the running scan is untouched"
    );
    scan::start(&accounts, &slot, request(2))
        .await
        .expect("second");
    assert_eq!(scan::status(&slot).account_id, Some(2));
}

#[tokio::test]
async fn every_refusal_has_its_wire_code_and_reason() {
    let cases: [(EngineError, &str, Option<&str>); 8] = [
        (EngineError::Scan(ScanProblem::Busy), "scanBusy", None),
        (
            EngineError::Scan(ScanProblem::AllMailHidden),
            "scanRefused",
            Some("allMailHidden"),
        ),
        (
            EngineError::Scan(ScanProblem::SentHidden),
            "scanRefused",
            Some("sentHidden"),
        ),
        (
            EngineError::Scan(ScanProblem::DemoDatabase),
            "scanRefused",
            Some("demoDatabase"),
        ),
        (
            EngineError::Scan(ScanProblem::MailboxTooLarge),
            "scanRefused",
            Some("mailboxTooLarge"),
        ),
        (EngineError::DatabaseBusy, "busy", None),
        (EngineError::AccountNotFound, "accountNotFound", None),
        (
            EngineError::Scan(ScanProblem::UidValidityChanged),
            "imapProtocol",
            None,
        ),
    ];
    for (error, code, reason) in cases {
        let (world, accounts, slot) = harness();
        *lock(&world.next_error) = Some(error);
        let e = scan::start(&accounts, &slot, request(1)).await.unwrap_err();
        assert_eq!(e.code, code);
        match (reason, &e.details) {
            (Some(r), Some(d)) => {
                assert_eq!(d.get("reason"), Some(&DetailValue::Text(r.to_owned())));
            }
            (None, None) => {}
            other => panic!("{code}: unexpected details {other:?}"),
        }
        assert_eq!(
            scan::status(&slot).phase,
            ScanPhase::Idle,
            "nothing kept after a refusal"
        );
    }
}

#[tokio::test]
async fn a_start_error_carries_no_text_from_the_peer() {
    // The message of a wire error is the engine's static text; the details hold only the fixed reason.
    let e = whosmailing_app::accounts::to_wire(&EngineError::Scan(ScanProblem::AllMailHidden));
    let json = serde_json::to_string(&e).expect("json");
    for forbidden in ["token", "http", "\\\\", "/home", "C:"] {
        assert!(!json.contains(forbidden), "{forbidden} in {json}");
    }
}

// ----------------------------------------------------------------------------------------------
// backend_init({source: "account"})
// ----------------------------------------------------------------------------------------------

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = std::env::temp_dir()
            .join(format!(
                "whosmailing-shell-scan-{tag}-{}",
                std::process::id()
            ))
            .join("dir with space");
        fs::create_dir_all(&dir).expect("scratch dir");
        Scratch(dir)
    }

    fn db(&self) -> PathBuf {
        self.0.join("scan.db")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Some(parent) = self.0.parent() {
            let _ = fs::remove_dir_all(parent);
        }
    }
}

/// A database with `count` demo rows, the way `demo generate` writes it.
fn write_db(path: &Path, count: u32) {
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

#[test]
fn without_a_scan_the_account_source_loads_the_database_read_only() {
    let scratch = Scratch::new("db");
    write_db(&scratch.db(), 300);
    let before = fs::read(scratch.db()).expect("db bytes");
    let state = state_with_db(&scratch.db());
    let info = init(&state, account_request()).expect("init");
    assert_eq!(info.stats.rows, 300);
    assert!(
        matches!(&info.source, SourceInfo::Database { file, .. } if file == "scan.db"),
        "{:?}",
        info.source
    );
    // The sidebar comes from the store: one entry per account with its address and mailbox ids.
    assert_eq!(info.accounts.len(), 1);
    assert_eq!(info.accounts[0].email, DemoConfig::default().account);
    assert_eq!(info.accounts[0].sources, vec![0]);
    // The full path never crosses the wire.
    let json = serde_json::to_string(&info).expect("json");
    assert!(!json.contains("dir with space"), "{json}");
    assert!(state.session().is_some());
    assert_eq!(
        fs::read(scratch.db()).expect("db bytes"),
        before,
        "read-only"
    );
}

#[test]
fn a_missing_database_is_not_found_and_nothing_is_created() {
    let scratch = Scratch::new("missing");
    let db = scratch.db();
    let state = state_with_db(&db);
    let e = init(&state, account_request()).unwrap_err();
    assert_eq!(e.code, "notFound", "{e:?}");
    assert!(!db.exists());
    assert!(state.session().is_none());
    // A bad `--db` argument is `invalidInput`, as for `auto`.
    let bad = AppState::new(ShellConfig::from_args_env(
        [OsString::from("app"), OsString::from("--db")],
        |_| None,
    ));
    assert_eq!(
        init(&bad, account_request()).unwrap_err().code,
        "invalidInput"
    );
}

#[test]
fn a_failed_account_init_keeps_the_previous_session() {
    let scratch = Scratch::new("keep");
    write_db(&scratch.db(), 50);
    let state = state_with_db(&scratch.db());
    init(&state, account_request()).expect("first");
    fs::remove_file(scratch.db()).expect("remove");
    assert!(init(&state, account_request()).is_err());
    assert!(state.session().is_some(), "the loaded session survives");
}

#[test]
fn with_a_live_model_the_session_follows_the_scan_and_ignores_the_database_rows() {
    let scratch = Scratch::new("live");
    write_db(&scratch.db(), 300);
    let live = Arc::new(RwLock::new(Model::new()));
    let session = scan::account_session(Some(Arc::clone(&live)), &scratch.db()).expect("live");
    assert_eq!(
        session.info().stats.rows,
        0,
        "the live model, not the 300 stored rows"
    );
    assert_eq!(
        session.info().accounts.len(),
        1,
        "accounts still come from the store"
    );
    // Rows appear as chunks commit; the info and the queries see them without a new init.
    let labels: [&str; 0] = [];
    live.write().expect("write lock").append(&[MessageInput {
        src: 0,
        uid: 1,
        gm_msgid: 1,
        size: 1_000,
        day: 20_000,
        flags: Flags::default(),
        labels: &labels,
        party: None,
    }]);
    assert_eq!(session.info().stats.rows, 1);
    assert_eq!(session.info().stats.bytes, 1_000);
    let SourceInfo::Database { file, .. } = session.info().source else {
        panic!("a live session reports the database it belongs to");
    };
    assert_eq!(file, "scan.db");
}

/// Spec 05 D14: the engine reuses one model across runs, so a second `scan_start` hands the shell the very same
/// `Arc`. The session built after the first run keeps following it; the slot never holds a copy.
#[tokio::test]
async fn a_second_run_over_the_same_model_keeps_the_live_session_valid() {
    let scratch = Scratch::new("reuse");
    write_db(&scratch.db(), 50);
    let (world, accounts, slot) = harness();
    let shared = Arc::new(RwLock::new(Model::new()));
    *lock(&world.shared_model) = Some(Arc::clone(&shared));

    scan::start(&accounts, &slot, request(1))
        .await
        .expect("first run");
    let live = slot.live_model().expect("a live model");
    assert!(Arc::ptr_eq(&live, &shared));
    let session = scan::account_session(Some(live), &scratch.db()).expect("session");
    assert_eq!(session.info().stats.rows, 0);

    // The second run (a sync) is the same model: rows it appends show in the first session without a new init.
    scan::start(&accounts, &slot, request(1))
        .await
        .expect("second run");
    let again = slot.live_model().expect("a live model");
    assert!(Arc::ptr_eq(&again, &shared), "no second copy of the model");
    let labels: [&str; 0] = [];
    shared.write().expect("write lock").append(&[MessageInput {
        src: 0,
        uid: 9,
        gm_msgid: 9,
        size: 2_000,
        day: 20_000,
        flags: Flags::default(),
        labels: &labels,
        party: None,
    }]);
    assert_eq!(session.info().stats.rows, 1);
    assert_eq!(session.info().stats.bytes, 2_000);
}

#[test]
fn the_account_source_takes_no_path_from_the_request() {
    // `InitConfig` has no path field and denies unknown ones: a path cannot be smuggled in.
    let with_path = r#"{"source":"account","demoCount":null,"demoSeed":null,"path":"C:/x.db"}"#;
    assert!(serde_json::from_str::<InitConfig>(with_path).is_err());
    let ok = r#"{"source":"account","demoCount":null,"demoSeed":null}"#;
    assert_eq!(
        serde_json::from_str::<InitConfig>(ok)
            .expect("parse")
            .source,
        InitSource::Account
    );
}

#[test]
fn the_other_sources_are_unchanged() {
    let state = AppState::new(ShellConfig::default());
    let demo = InitConfig {
        source: InitSource::Demo,
        demo_count: Some(100),
        demo_seed: None,
    };
    assert_eq!(init(&state, demo).expect("demo").stats.rows, 100);
    let contract = InitConfig {
        source: InitSource::Contract,
        demo_count: None,
        demo_seed: None,
    };
    assert_eq!(init(&state, contract).expect("contract").stats.rows, 2_000);
}
