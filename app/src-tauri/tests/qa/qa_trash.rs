//! Tests of the Trash move core of the shell (spec `docs/specs/07-trash.md` sections 11.1, 16 and 21), written
//! against `whosmailing_app::trash` over an in-process fake engine: no webview, no network, no keyring, never a
//! fake endpoint (the shell has none).
//!
//! What must hold:
//! - the fake engine receives only an account, a `Query`, a `PathStep`, a batch id and a confirm code;
//! - unknown fields are rejected when a request is decoded, and a malformed batch id or code is rejected **before**
//!   the engine is even built;
//! - `trash_apply` returns the snapshot of the run and keeps its handle in the scan slot, so `scan_status` and
//!   `scan_cancel` reach it; a refused start leaves the running handle alone;
//! - every Trash move refusal maps to its wire code and `details.reason`, with static text;
//! - the shell calls the engine with the default options, so the webview cannot widen a plan.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

use std::future::Future;
use std::pin::Pin;
use whosmailing_app::accounts::{AccountsEngine, AccountsState, LoginControl};
use whosmailing_app::confirm::{
    CURRENT_PLATFORM, NATIVE_CONFIRM_VERIFIED_PLATFORMS, native_confirm_supported,
};
use whosmailing_app::scan::{self, ScanControl, ScanEngine, ScanSlot};
use whosmailing_app::trash::{self, TrashEngine};
use whosmailing_bridge::{
    Axis, BoxFilter, ConnectedAccount, DetailValue, FolderList, LoginStatus, LogoutResult,
    PathStep, Query, ReadFilter, ScanKind, ScanPhase, ScanRunRequest, ScanStatus, ScanStopReason,
    SortKey, Surface, TrashApplyRequest, TrashBatchState, TrashBatchView, TrashExclusions,
    TrashOutcome, TrashPlan, TrashPlanRequest, TrashRunStatus, TrashStage, TrashSummary,
    TrashSummaryState, UiLanguage,
};

use whosmailing_engine::{
    AccountRef, ConfirmAnswer, ConfirmFacts, EngineError, LoginOptions, MoveConfirmer, TrashProblem,
};
use whosmailing_model::Model;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

// ----------------------------------------------------------------------------------------------
// The fake engine
// ----------------------------------------------------------------------------------------------

#[derive(Default)]
struct World {
    built: AtomicU32,
    cancels: AtomicU32,
    /// What the fake run reports: 0 verifying, 1 awaiting the native window, 2 declined (stopped, cancelled).
    script: AtomicU32,
    /// Everything the engine received, in order.
    plans: Mutex<Vec<(AccountRef, TrashPlanRequest)>>,
    batches: Mutex<Vec<AccountRef>>,
    applies: Mutex<Vec<(AccountRef, TrashApplyRequest)>>,
    /// The confirmer each `trash_apply` was handed (I44: the argument is required, so every call has one).
    confirmers: Mutex<Vec<Arc<dyn MoveConfirmer>>>,
    scans: Mutex<Vec<ScanRunRequest>>,
    next_error: Mutex<Option<EngineError>>,
}

struct FakeEngine(Arc<World>);

/// A test double that declines every request (the safe answer). The shell's tests never need a confirmer that says
/// yes: the engine's own suites cover the move, and the check in `make check-net` forbids an always-yes one outside
/// tests.
struct Decline;

impl MoveConfirmer for Decline {
    fn confirm(
        &self,
        _facts: ConfirmFacts,
    ) -> Pin<Box<dyn Future<Output = ConfirmAnswer> + Send + '_>> {
        Box::pin(async { ConfirmAnswer::Declined })
    }
}

fn confirmer() -> Arc<dyn MoveConfirmer> {
    Arc::new(Decline)
}

struct FakeRun {
    world: Arc<World>,
    account: u32,
    batch: i64,
    dry_run: bool,
    phase: Mutex<ScanPhase>,
}

impl ScanControl for FakeRun {
    fn status(&self) -> ScanStatus {
        let script = self.world.script.load(Ordering::SeqCst);
        let declined = script == 2;
        let run = TrashRunStatus {
            batch_id: self.batch,
            dry_run: self.dry_run,
            stage: if script == 1 {
                TrashStage::AwaitingConfirmation
            } else {
                TrashStage::Verifying
            },
            items_total: 1_234,
            verified: 0,
            gone: 0,
            protected: 0,
            moved: 0,
            failed: 0,
            moves_sent: 0,
            reconnects: 0,
            // What the engine fills for a declined run (spec 07 section 11.5): the shell passes it through.
            outcome: declined.then_some(TrashOutcome::Summary(TrashSummary {
                batch_id: self.batch,
                state: TrashSummaryState::Declined,
                moved: 0,
                moved_bytes: 0,
                gone: 0,
                protected: 0,
                failed: 0,
                moved_at: None,
            })),
        };
        ScanStatus {
            phase: if declined {
                ScanPhase::Stopped
            } else {
                *lock(&self.phase)
            },
            kind: ScanKind::Trash,
            account_id: Some(self.account),
            stop_reason: declined.then_some(ScanStopReason::Cancelled),
            trash: Some(run),
            ..ScanStatus::default()
        }
    }

    fn cancel(&self) {
        self.world.cancels.fetch_add(1, Ordering::SeqCst);
        *lock(&self.phase) = ScanPhase::Stopped;
    }

    fn model(&self) -> Arc<RwLock<Model>> {
        Arc::new(RwLock::new(Model::new()))
    }
}

impl ScanEngine for FakeEngine {
    type Scan = FakeRun;

    async fn start_scan(
        &self,
        _account: AccountRef,
        run: ScanRunRequest,
    ) -> Result<FakeRun, EngineError> {
        lock(&self.0.scans).push(run);
        Err(EngineError::Internal(
            "a scan is not started by these tests",
        ))
    }
}

impl TrashEngine for FakeEngine {
    async fn trash_plan(
        &self,
        account: AccountRef,
        request: TrashPlanRequest,
    ) -> Result<TrashPlan, EngineError> {
        lock(&self.0.plans).push((account, request));
        if let Some(e) = lock(&self.0.next_error).take() {
            return Err(e);
        }
        Ok(plan())
    }

    async fn trash_batches(&self, account: AccountRef) -> Result<Vec<TrashBatchView>, EngineError> {
        lock(&self.0.batches).push(account);
        if let Some(e) = lock(&self.0.next_error).take() {
            return Err(e);
        }
        Ok(vec![TrashBatchView {
            id: 7,
            state: TrashBatchState::Draft,
            label: "example.com".to_owned(),
            count: 1_234,
            bytes: 958_201_344,
            created_at: 1_797_200_000,
            confirmed_at: None,
            moved: 0,
            gone: 0,
            protected: 0,
            failed: 0,
            native_confirm: true,
        }])
    }

    async fn trash_apply(
        &self,
        account: AccountRef,
        request: TrashApplyRequest,
        confirmer: Arc<dyn MoveConfirmer>,
    ) -> Result<FakeRun, EngineError> {
        lock(&self.0.confirmers).push(confirmer);
        let (batch, dry_run) = (request.batch_id, request.confirm_code.is_none());
        lock(&self.0.applies).push((account.clone(), request));
        if let Some(e) = lock(&self.0.next_error).take() {
            return Err(e);
        }
        let AccountRef::Id(id) = account else {
            return Err(EngineError::AccountNotFound);
        };
        Ok(FakeRun {
            world: Arc::clone(&self.0),
            account: id,
            batch,
            dry_run,
            phase: Mutex::new(ScanPhase::Scanning),
        })
    }
}

struct NoLogin;

impl LoginControl for NoLogin {
    fn status(&self) -> LoginStatus {
        unreachable!("the Trash move tests never log in")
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

fn harness() -> (Arc<World>, AccountsState<FakeEngine>, ScanSlot<FakeRun>) {
    let world = Arc::new(World::default());
    let for_factory = Arc::clone(&world);
    let state = AccountsState::new(move || {
        for_factory.built.fetch_add(1, Ordering::SeqCst);
        Ok(FakeEngine(Arc::clone(&for_factory)))
    });
    (world, state, ScanSlot::new())
}

fn plan() -> TrashPlan {
    TrashPlan {
        batch_id: 7,
        label: "example.com".to_owned(),
        count: 1_234,
        bytes: 958_201_344,
        first_day: 18_000,
        last_day: 20_000,
        exclusions: TrashExclusions::default(),
        sample: Vec::new(),
        confirm_code: "3f9a1c07d2be".to_owned(),
        expires_at: 1_797_300_000,
        stale_days: None,
        needs_typed_count: true,
        native_confirm: true,
    }
}

fn query() -> Query {
    Query {
        surface: Surface::Size,
        box_filter: BoxFilter::All,
        read: ReadFilter::All,
        sources: Vec::new(),
        group_by: vec![Axis::Domain, Axis::Sender],
        path: Vec::new(),
        search: None,
        limit: 50,
        sort: SortKey::Surface,
        descending: true,
        generation: Some(0),
    }
}

fn plan_request() -> TrashPlanRequest {
    TrashPlanRequest {
        account_id: 3,
        query: query(),
        node: PathStep {
            axis: Axis::Domain,
            key: 42,
        },
    }
}

fn apply_request(code: Option<&str>) -> TrashApplyRequest {
    TrashApplyRequest {
        account_id: 3,
        batch_id: 7,
        confirm_code: code.map(str::to_owned),
        language: UiLanguage::Fr,
    }
}

// ----------------------------------------------------------------------------------------------
// trash_plan, trash_batches
// ----------------------------------------------------------------------------------------------

#[tokio::test]
async fn plan_forwards_exactly_the_account_the_query_and_the_node() {
    let (world, accounts, _slot) = harness();
    let got = trash::plan(&accounts, plan_request()).await.expect("plan");
    assert_eq!(got, plan());
    let plans = lock(&world.plans);
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].0, AccountRef::Id(3));
    assert_eq!(plans[0].1, plan_request());
    assert_eq!(world.built.load(Ordering::SeqCst), 1);
    assert!(lock(&world.applies).is_empty(), "a plan never starts a run");
}

#[tokio::test]
async fn batches_forwards_the_account_id_and_is_local() {
    let (world, accounts, slot) = harness();
    let list = trash::batches(&accounts, 3).await.expect("batches");
    assert_eq!(list.len(), 1);
    assert_eq!(lock(&world.batches).as_slice(), [AccountRef::Id(3)]);
    // Nothing started: the scan slot is still idle.
    assert_eq!(scan::status(&slot).phase, ScanPhase::Idle);
}

#[tokio::test]
async fn a_failing_plan_or_listing_is_a_wire_error() {
    let (world, accounts, _slot) = harness();
    *lock(&world.next_error) = Some(EngineError::Trash(TrashProblem::Busy));
    let e = trash::plan(&accounts, plan_request()).await.unwrap_err();
    assert_eq!(e.code, "scanBusy");
    *lock(&world.next_error) = Some(EngineError::AccountNotFound);
    let e = trash::batches(&accounts, 9).await.unwrap_err();
    assert_eq!(e.code, "accountNotFound");
}

// ----------------------------------------------------------------------------------------------
// trash_apply
// ----------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_dry_run_has_no_code_and_a_move_forwards_it_untouched() {
    let (world, accounts, slot) = harness();
    let dry = trash::apply(&accounts, &slot, apply_request(None), confirmer())
        .await
        .expect("dry run");
    assert_eq!(dry.kind, ScanKind::Trash);
    let run = dry.trash.expect("the run block");
    assert!(run.dry_run);
    assert_eq!(run.batch_id, 7);
    let moved = trash::apply(
        &accounts,
        &slot,
        apply_request(Some("3f9a1c07d2be")),
        confirmer(),
    )
    .await
    .expect("move");
    assert!(!moved.trash.expect("the run block").dry_run);
    let applies = lock(&world.applies);
    assert_eq!(applies.len(), 2);
    assert_eq!(applies[0], (AccountRef::Id(3), apply_request(None)));
    assert_eq!(
        applies[1],
        (AccountRef::Id(3), apply_request(Some("3f9a1c07d2be")))
    );
    assert!(lock(&world.scans).is_empty(), "no scan was started");
}

#[tokio::test]
async fn the_run_lives_in_the_scan_slot_for_status_and_cancel() {
    let (world, accounts, slot) = harness();
    assert_eq!(scan::status(&slot).phase, ScanPhase::Idle);
    trash::apply(
        &accounts,
        &slot,
        apply_request(Some("0123456789ab")),
        confirmer(),
    )
    .await
    .expect("move");
    let s = scan::status(&slot);
    assert_eq!((s.phase, s.kind), (ScanPhase::Scanning, ScanKind::Trash));
    assert_eq!(s.account_id, Some(3));
    let stopped = scan::cancel(&slot);
    assert_eq!(stopped.phase, ScanPhase::Stopped);
    assert_eq!(world.cancels.load(Ordering::SeqCst), 1);
    // The terminal snapshot stays readable, with its counters.
    assert_eq!(
        scan::status(&slot).trash.map(|p| p.items_total),
        Some(1_234)
    );
}

#[tokio::test]
async fn a_malformed_request_is_refused_before_the_engine_is_built() {
    let (world, accounts, slot) = harness();
    let bad_codes = [
        "",
        "3F9A1C07D2BE",
        "3f9a1c07d2b",
        "3f9a1c07d2bec",
        "zzzzzzzzzzzz",
        "3f9a1c07d2b\u{e9}",
        " 3f9a1c07d2be",
        "3f9a1c07d2be\n",
        "3f9a1c07d2b'",
    ];
    for code in bad_codes {
        let e = trash::apply(&accounts, &slot, apply_request(Some(code)), confirmer())
            .await
            .unwrap_err();
        assert_eq!(e.code, "badRequest", "{code:?}");
    }
    for batch in [0_i64, -1, i64::MIN] {
        let mut request = apply_request(None);
        request.batch_id = batch;
        let e = trash::apply(&accounts, &slot, request, confirmer())
            .await
            .unwrap_err();
        assert_eq!(e.code, "badRequest", "{batch}");
    }
    assert_eq!(
        world.built.load(Ordering::SeqCst),
        0,
        "the engine was never built"
    );
    assert!(lock(&world.applies).is_empty());
    assert_eq!(scan::status(&slot).phase, ScanPhase::Idle);
}

#[tokio::test]
async fn a_refused_start_leaves_the_running_handle_alone() {
    let (world, accounts, slot) = harness();
    trash::apply(&accounts, &slot, apply_request(None), confirmer())
        .await
        .expect("first");
    *lock(&world.next_error) = Some(EngineError::Trash(TrashProblem::Busy));
    let mut second = apply_request(None);
    second.account_id = 4;
    let e = trash::apply(&accounts, &slot, second, confirmer())
        .await
        .unwrap_err();
    assert_eq!(e.code, "scanBusy");
    assert_eq!(
        scan::status(&slot).account_id,
        Some(3),
        "the first run is untouched"
    );
}

#[tokio::test]
async fn every_refusal_has_its_wire_code_its_reason_and_static_text() {
    let refusals = [
        (TrashProblem::DemoDatabase, "demoDatabase"),
        (TrashProblem::NoCompleteScan, "noCompleteScan"),
        (TrashProblem::FullScanNeeded, "fullScanNeeded"),
        (TrashProblem::PlanEmpty, "planEmpty"),
        (TrashProblem::PlanTooLarge, "planTooLarge"),
        (TrashProblem::PlanExpired, "planExpired"),
        (TrashProblem::PlanChanged, "planChanged"),
        (TrashProblem::ConfirmMismatch, "confirmMismatch"),
        (TrashProblem::BatchNotFound, "batchNotFound"),
        (TrashProblem::AlreadyDone, "alreadyDone"),
        (TrashProblem::AllMailHidden, "allMailHidden"),
        (TrashProblem::TrashHidden, "trashHidden"),
        (TrashProblem::MoveUnsupported, "moveUnsupported"),
    ];
    for (problem, reason) in refusals {
        let (world, accounts, slot) = harness();
        *lock(&world.next_error) = Some(EngineError::Trash(problem));
        let e = trash::apply(&accounts, &slot, apply_request(None), confirmer())
            .await
            .unwrap_err();
        assert_eq!(e.code, "trashRefused", "{problem:?}");
        let details = e.details.expect("a reason");
        assert_eq!(
            details.get("reason"),
            Some(&DetailValue::Text(reason.to_owned())),
            "{problem:?}"
        );
        assert_eq!(scan::status(&slot).phase, ScanPhase::Idle, "nothing kept");
    }
    for (problem, code) in [
        (TrashProblem::Busy, "scanBusy"),
        (TrashProblem::LockHeld, "busy"),
        (TrashProblem::UidValidityChanged, "imapProtocol"),
        (TrashProblem::VerifyMismatch, "imapProtocol"),
        (TrashProblem::MoveRefused, "imapProtocol"),
    ] {
        let (world, accounts, slot) = harness();
        *lock(&world.next_error) = Some(EngineError::Trash(problem));
        let e = trash::apply(&accounts, &slot, apply_request(None), confirmer())
            .await
            .unwrap_err();
        assert_eq!(e.code, code, "{problem:?}");
        assert!(e.details.is_none(), "{problem:?}");
    }
}

// ----------------------------------------------------------------------------------------------
// The wire: unknown fields, and what the shell sets on the engine
// ----------------------------------------------------------------------------------------------

#[test]
fn unknown_fields_are_rejected_when_a_request_is_decoded() {
    let node = serde_json::json!({"axis": "domain", "key": 1});
    let q = serde_json::to_value(query()).unwrap();
    for extra in [
        "includeStarred",
        "limit",
        "maxMessages",
        "path",
        "mailbox",
        "uids",
        "uid",
        "dryRun",
        "force",
    ] {
        let mut plan = serde_json::json!({"accountId": 1, "query": q, "node": node});
        plan[extra] = serde_json::json!(true);
        assert!(
            serde_json::from_value::<TrashPlanRequest>(plan).is_err(),
            "{extra} in a plan request"
        );
        let mut apply = serde_json::json!({"accountId": 1, "batchId": 7, "confirmCode": null, "language": "fr"});
        apply[extra] = serde_json::json!(1);
        assert!(
            serde_json::from_value::<TrashApplyRequest>(apply).is_err(),
            "{extra} in an apply request"
        );
    }
    // The well-formed shapes decode (the UI's `{ accountId, batchId, confirmCode, language }`).
    let ok: TrashApplyRequest = serde_json::from_value(
        serde_json::json!({"accountId": 1, "batchId": 7, "confirmCode": null, "language": "en"}),
    )
    .unwrap();
    assert!(ok.is_dry_run());
}

fn read(rel: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

#[test]
fn the_shell_calls_the_engine_with_the_default_options_and_nothing_from_the_page() {
    let src = read("src/trash.rs");
    for must in ["PlanOptions::default()", "ApplyOptions::default()"] {
        assert!(src.contains(must), "src/trash.rs lost {must}");
    }
    // Code only: the doc comments name the field they promise never to set.
    let code: String = src
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    for forbidden in [
        "include_starred",
        "max_messages",
        "move_chunk",
        "fake",
        "EngineConfig",
    ] {
        assert!(!code.contains(forbidden), "src/trash.rs sets {forbidden}");
    }
    // The commands take the request DTOs and an account id, nothing else, and are tasks, not main-thread calls.
    let commands = read("src/commands.rs");
    for name in ["trash_plan", "trash_batches", "trash_apply"] {
        let at = commands
            .find(&format!("pub async fn {name}("))
            .unwrap_or_else(|| panic!("{name}"));
        assert!(
            commands[at..].contains("task(async move {"),
            "{name} is a task"
        );
    }
}

#[test]
fn the_shell_has_no_fake_endpoint_and_no_new_plugin_for_the_trash() {
    let cargo = read("Cargo.toml");
    assert!(
        cargo.contains("whosmailing-engine"),
        "positive control of the names looked for below (spec 11 I98)"
    );
    assert!(!cargo.contains("fake-endpoints"));
    assert!(!cargo.contains("whosmailing-fake-imap"));
    for forbidden in ["tauri-plugin", "opener", "webbrowser"] {
        assert!(!cargo.contains(forbidden), "{forbidden} in Cargo.toml");
    }
    let conf = read("tauri.conf.json");
    assert!(conf.contains("default-src 'none'") && conf.contains("connect-src ipc:"));
}

// ----------------------------------------------------------------------------------------------
// QA step 7 additions (`make qa-step7`)
// ----------------------------------------------------------------------------------------------

#[test]
fn nested_unknown_fields_and_wrong_types_are_rejected_by_the_decoder() {
    let q = serde_json::to_value(query()).unwrap();
    let node = serde_json::json!({"axis": "domain", "key": 1});
    let decode = |v: serde_json::Value| serde_json::from_value::<TrashPlanRequest>(v).is_err();
    // Unknown field inside the query and inside the node (not only at the top level).
    let mut q2 = q.clone();
    q2["includeStarred"] = serde_json::json!(true);
    assert!(decode(
        serde_json::json!({"accountId": 1, "query": q2, "node": node})
    ));
    assert!(decode(serde_json::json!({
        "accountId": 1, "query": q, "node": {"axis": "domain", "key": 1, "mailbox": 3}
    })));
    // Wrong types and out-of-range numbers.
    for bad in [
        serde_json::json!({"accountId": "1", "query": q, "node": node}),
        serde_json::json!({"accountId": -1, "query": q, "node": node}),
        serde_json::json!({"accountId": 4294967296u64, "query": q, "node": node}),
        serde_json::json!({"accountId": 1, "query": q, "node": {"axis": "domain", "key": -1}}),
        serde_json::json!({"accountId": 1, "query": q, "node": {"axis": "nope", "key": 1}}),
        serde_json::json!({"accountId": 1, "query": q}),
        serde_json::json!({"accountId": 1, "node": node}),
        serde_json::json!([]),
        serde_json::json!(null),
    ] {
        assert!(decode(bad.clone()), "{bad}");
    }
    for bad in [
        serde_json::json!({"accountId": 1, "batchId": 7.5, "confirmCode": null, "language": "fr"}),
        serde_json::json!({"accountId": 1, "batchId": "7", "confirmCode": null, "language": "fr"}),
        serde_json::json!({"accountId": 1, "batchId": 7, "confirmCode": 123456789012u64, "language": "fr"}),
        serde_json::json!({"accountId": 1, "batchId": 7, "confirmCode": ["3f9a1c07d2be"], "language": "fr"}),
        serde_json::json!({"accountId": 1, "batchId": 7, "confirmCode": null}),
        serde_json::json!({"accountId": 1, "batchId": 7, "language": "zz"}),
        serde_json::json!({"accountId": 1, "batchId": 7, "language": 1}),
    ] {
        assert!(
            serde_json::from_value::<TrashApplyRequest>(bad.clone()).is_err(),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn a_huge_but_positive_batch_id_reaches_the_engine_only_as_a_number() {
    let (world, accounts, slot) = harness();
    let mut request = apply_request(Some("3f9a1c07d2be"));
    request.batch_id = i64::MAX;
    let _ = trash::apply(&accounts, &slot, request, confirmer()).await;
    let applies = lock(&world.applies);
    assert!(applies.iter().all(|(_, r)| r.batch_id == i64::MAX));
}

// ----------------------------------------------------------------------------------------------
// The native confirmation window (spec 07 section 11.5, D20, I44)
// ----------------------------------------------------------------------------------------------

#[tokio::test]
async fn every_apply_hands_the_engine_a_confirmer_dry_run_included() {
    let (world, accounts, slot) = harness();
    trash::apply(&accounts, &slot, apply_request(None), confirmer())
        .await
        .expect("dry run");
    trash::apply(
        &accounts,
        &slot,
        apply_request(Some("3f9a1c07d2be")),
        confirmer(),
    )
    .await
    .expect("move");
    assert_eq!(lock(&world.applies).len(), 2);
    assert_eq!(lock(&world.confirmers).len(), 2, "no call goes without one");
}

#[tokio::test]
async fn a_refused_request_never_reaches_the_confirmer() {
    let (world, accounts, slot) = harness();
    let e = trash::apply(&accounts, &slot, apply_request(Some("nope")), confirmer())
        .await
        .unwrap_err();
    assert_eq!(e.code, "badRequest");
    assert!(lock(&world.confirmers).is_empty());
}

#[tokio::test]
async fn an_unprotected_plan_is_refused_with_its_reason_and_no_code() {
    // The engine refuses with `unprotectedPlan` before anything, a dry run included (S7-2): the shell maps it and
    // leaves no run in the slot.
    let (world, accounts, slot) = harness();
    *lock(&world.next_error) = Some(EngineError::Trash(TrashProblem::UnprotectedPlan));
    let e = trash::apply(&accounts, &slot, apply_request(None), confirmer())
        .await
        .unwrap_err();
    assert_eq!(e.code, "trashRefused");
    let details = e.details.expect("a reason");
    assert_eq!(
        details.get("reason"),
        Some(&DetailValue::Text("unprotectedPlan".to_owned()))
    );
    assert_eq!(details.len(), 1, "the reason only: no code, no figure");
    assert_eq!(scan::status(&slot).phase, ScanPhase::Idle);
}

#[tokio::test]
async fn the_awaiting_state_and_a_declined_outcome_reach_scan_status_unchanged() {
    let (world, accounts, slot) = harness();
    trash::apply(
        &accounts,
        &slot,
        apply_request(Some("3f9a1c07d2be")),
        confirmer(),
    )
    .await
    .expect("move");
    world.script.store(1, Ordering::SeqCst);
    let waiting = scan::status(&slot);
    assert_eq!(waiting.phase, ScanPhase::Scanning);
    assert_eq!(
        waiting.trash.map(|p| p.stage),
        Some(TrashStage::AwaitingConfirmation)
    );
    world.script.store(2, Ordering::SeqCst);
    let declined = scan::status(&slot);
    assert_eq!(declined.phase, ScanPhase::Stopped);
    assert_eq!(declined.stop_reason, Some(ScanStopReason::Cancelled));
    let run = declined.trash.expect("the run block");
    assert!(matches!(
        run.outcome,
        Some(TrashOutcome::Summary(TrashSummary {
            state: TrashSummaryState::Declined,
            moved: 0,
            ..
        }))
    ));
}

#[tokio::test]
async fn a_second_apply_while_a_run_is_open_is_the_engines_scan_busy() {
    // One scan slot, one window: the engine answers `scanBusy` to a second start (here scripted), and the first
    // run stays in the slot.
    let (world, accounts, slot) = harness();
    trash::apply(
        &accounts,
        &slot,
        apply_request(Some("3f9a1c07d2be")),
        confirmer(),
    )
    .await
    .expect("first");
    world.script.store(1, Ordering::SeqCst);
    *lock(&world.next_error) = Some(EngineError::Trash(TrashProblem::Busy));
    let e = trash::apply(
        &accounts,
        &slot,
        apply_request(Some("3f9a1c07d2be")),
        confirmer(),
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, "scanBusy");
    assert_eq!(
        scan::status(&slot).trash.map(|p| p.stage),
        Some(TrashStage::AwaitingConfirmation)
    );
}

// ----------------------------------------------------------------------------------------------
// The platform gate (spec 08 D5, invariant I49): the platform is a parameter, so this machine runs both branches
// ----------------------------------------------------------------------------------------------

/// Every `std::env::consts::OS` name the product could meet, and what the gate says about it.
const PLATFORMS: [(&str, bool); 5] = [
    ("windows", true),
    ("linux", false),
    ("macos", false),
    ("freebsd", false),
    ("", false),
];

#[test]
fn only_windows_is_a_verified_platform() {
    assert_eq!(NATIVE_CONFIRM_VERIFIED_PLATFORMS, &["windows"]);
    for (platform, supported) in PLATFORMS {
        assert_eq!(
            native_confirm_supported(platform),
            supported,
            "{platform:?}"
        );
    }
    // Exact names only: no case folding, no prefix, no list syntax.
    for odd in [
        "Windows",
        "WINDOWS",
        "windows ",
        "win",
        "windows,linux",
        "*",
    ] {
        assert!(!native_confirm_supported(odd), "{odd:?}");
    }
    assert!(
        PLATFORMS
            .iter()
            .any(|(p, _)| *p == CURRENT_PLATFORM || CURRENT_PLATFORM == "linux"),
        "this build runs on a platform the table knows"
    );
}

#[tokio::test]
async fn every_listed_batch_says_whether_the_native_window_exists() {
    // A batch resumed from the list has no plan in hand: the list carries the fact (QA-S8-1).
    for (platform, supported) in PLATFORMS {
        let (world, accounts, _slot) = harness();
        let got = trash::batches_on(platform, &accounts, 3)
            .await
            .expect("a listing works on every platform");
        assert_eq!(got.len(), 1, "{platform:?}");
        assert!(
            got.iter().all(|b| b.native_confirm == supported),
            "{platform:?}"
        );
        assert_eq!(lock(&world.batches).as_slice(), [AccountRef::Id(3)]);
    }
}

#[tokio::test]
async fn the_plan_says_whether_the_native_window_exists_and_is_otherwise_the_engines() {
    for (platform, supported) in PLATFORMS {
        let (world, accounts, _slot) = harness();
        let got = trash::plan_on(platform, &accounts, plan_request())
            .await
            .expect("a plan works on every platform");
        assert_eq!(got.native_confirm, supported, "{platform:?}");
        let mut expected = plan();
        expected.native_confirm = supported;
        assert_eq!(
            got, expected,
            "nothing else of the plan changes ({platform:?})"
        );
        assert_eq!(
            lock(&world.plans).len(),
            1,
            "the engine planned ({platform:?})"
        );
    }
}

#[tokio::test]
async fn a_move_with_a_code_is_refused_before_the_engine_on_a_platform_without_the_window() {
    for (platform, supported) in PLATFORMS.into_iter().filter(|(_, ok)| !ok) {
        let (world, accounts, slot) = harness();
        let e = trash::apply_on(
            platform,
            &accounts,
            &slot,
            apply_request(Some("3f9a1c07d2be")),
            confirmer(),
        )
        .await
        .unwrap_err();
        assert!(!supported);
        assert_eq!(e.code, "trashRefused", "{platform:?}");
        assert_eq!(
            e.details.as_ref().and_then(|d| d.get("reason")),
            Some(&DetailValue::Text("unsupportedPlatform".to_owned())),
            "{platform:?}"
        );
        assert_eq!(
            world.built.load(Ordering::SeqCst),
            0,
            "the engine was not even built ({platform:?})"
        );
        assert!(
            lock(&world.applies).is_empty(),
            "no apply reached the engine"
        );
        assert!(
            lock(&world.confirmers).is_empty(),
            "no confirmer was handed over"
        );
        assert_eq!(
            scan::status(&slot).phase,
            ScanPhase::Idle,
            "the slot is untouched"
        );
    }
}

#[tokio::test]
async fn a_dry_run_works_everywhere_and_a_move_works_on_windows() {
    for (platform, supported) in PLATFORMS {
        let (world, accounts, slot) = harness();
        let dry = trash::apply_on(platform, &accounts, &slot, apply_request(None), confirmer())
            .await
            .expect("a dry run is read-only and needs no window");
        assert!(dry.trash.expect("the run block").dry_run, "{platform:?}");
        assert_eq!(lock(&world.applies).len(), 1);
        if supported {
            let (world, accounts, slot) = harness();
            let moved = trash::apply_on(
                platform,
                &accounts,
                &slot,
                apply_request(Some("3f9a1c07d2be")),
                confirmer(),
            )
            .await
            .expect("a move on a verified platform");
            assert!(!moved.trash.expect("the run block").dry_run);
            assert_eq!(
                lock(&world.applies)[0],
                (AccountRef::Id(3), apply_request(Some("3f9a1c07d2be")))
            );
        }
    }
}

#[tokio::test]
async fn a_malformed_request_is_a_bad_request_before_the_platform_is_looked_at() {
    for platform in ["windows", "linux"] {
        let (world, accounts, slot) = harness();
        let e = trash::apply_on(
            platform,
            &accounts,
            &slot,
            apply_request(Some("NOPE")),
            confirmer(),
        )
        .await
        .unwrap_err();
        assert_eq!(e.code, "badRequest", "{platform:?}");
        assert_eq!(world.built.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn the_commands_go_through_the_platform_gate_with_the_real_platform() {
    let commands =
        std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/commands.rs"))
            .expect("commands.rs");
    assert!(commands.contains("trash::plan_on(CURRENT_PLATFORM,"));
    assert!(commands.contains("trash::apply_on("));
    assert!(commands.contains("CURRENT_PLATFORM"));
    assert!(
        !commands.contains("trash::apply(") && !commands.contains("trash::plan("),
        "no way around the gate"
    );
}
