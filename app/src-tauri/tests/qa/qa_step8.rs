//! QA step 8 of the shell (spec `docs/specs/08-polish-packaging.md` D5, I44, I52, section 14), written from the spec and
//! the public API only: the platform gate of the desktop Trash move.
//!
//! What must hold, whatever the order of the errors:
//! - on a platform that is not in `NATIVE_CONFIRM_VERIFIED_PLATFORMS` no request that carries a confirm code reaches the
//!   engine: the engine is not even built, no confirmer is handed over, the scan slot is untouched (a run that is already
//!   in it keeps running and is not cancelled), whatever else is wrong with the engine or the slot;
//! - the platform name is matched exactly: no case folding, no trimming, no look-alike, no list syntax;
//! - the dry run (no code) is read-only and works everywhere, and reaches the engine exactly as sent;
//! - the plan works everywhere and says `nativeConfirm: false` off the list, changing nothing else;
//! - the webview cannot reach a move by another door: `ScanRequest` has no Trash move run, the three commands call the
//!   gated bodies with the build's own platform, and no source file of the shell builds a second path to the engine.
//!
//! No webview, no network, no keyring, never a fake endpoint (the shell has none).

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

use whosmailing_app::accounts::{AccountsEngine, AccountsState, LoginControl};
use whosmailing_app::confirm::{
    CURRENT_PLATFORM, NATIVE_CONFIRM_VERIFIED_PLATFORMS, native_confirm_supported,
};
use whosmailing_app::scan::{self, ScanControl, ScanEngine, ScanSlot};
use whosmailing_app::trash::{self, TrashEngine};
use whosmailing_bridge::{
    Axis, BoxFilter, ConnectedAccount, DetailValue, FolderList, LoginStatus, LogoutResult,
    PathStep, Query, ReadFilter, ScanKind, ScanPhase, ScanRequest, ScanRunRequest, ScanStatus,
    SortKey, Surface, TrashApplyRequest, TrashBatchView, TrashExclusions, TrashPlan,
    TrashPlanRequest, TrashRefusal, TrashRunStatus, TrashStage, UiLanguage,
};
use whosmailing_engine::{
    AccountRef, ConfirmAnswer, ConfirmFacts, EngineError, LoginOptions, MoveConfirmer,
};
use whosmailing_model::Model;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

// ----------------------------------------------------------------------------------------------
// A lean fake engine that records everything it is given
// ----------------------------------------------------------------------------------------------

#[derive(Default)]
struct World {
    built: AtomicU32,
    cancels: AtomicU32,
    plans: AtomicU32,
    applies: Mutex<Vec<(AccountRef, TrashApplyRequest)>>,
    confirmers: AtomicU32,
    next_error: Mutex<Option<EngineError>>,
}

struct FakeEngine(Arc<World>);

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
    batch: i64,
    dry_run: bool,
}

impl ScanControl for FakeRun {
    fn status(&self) -> ScanStatus {
        ScanStatus {
            phase: ScanPhase::Scanning,
            kind: ScanKind::Trash,
            account_id: Some(3),
            trash: Some(TrashRunStatus {
                batch_id: self.batch,
                dry_run: self.dry_run,
                stage: TrashStage::Verifying,
                items_total: 10,
                verified: 0,
                gone: 0,
                protected: 0,
                moved: 0,
                failed: 0,
                moves_sent: 0,
                reconnects: 0,
                outcome: None,
            }),
            ..ScanStatus::default()
        }
    }

    fn cancel(&self) {
        self.world.cancels.fetch_add(1, Ordering::SeqCst);
    }

    fn model(&self) -> Arc<RwLock<Model>> {
        Arc::new(RwLock::new(Model::new()))
    }
}

impl ScanEngine for FakeEngine {
    type Scan = FakeRun;

    async fn start_scan(&self, _: AccountRef, _: ScanRunRequest) -> Result<FakeRun, EngineError> {
        Err(EngineError::Internal("not used"))
    }
}

impl TrashEngine for FakeEngine {
    async fn trash_plan(
        &self,
        _: AccountRef,
        _: TrashPlanRequest,
    ) -> Result<TrashPlan, EngineError> {
        self.0.plans.fetch_add(1, Ordering::SeqCst);
        if let Some(e) = lock(&self.0.next_error).take() {
            return Err(e);
        }
        Ok(plan())
    }

    async fn trash_batches(&self, _: AccountRef) -> Result<Vec<TrashBatchView>, EngineError> {
        Ok(Vec::new())
    }

    async fn trash_apply(
        &self,
        account: AccountRef,
        request: TrashApplyRequest,
        _confirmer: Arc<dyn MoveConfirmer>,
    ) -> Result<FakeRun, EngineError> {
        self.0.confirmers.fetch_add(1, Ordering::SeqCst);
        let (batch, dry_run) = (request.batch_id, request.confirm_code.is_none());
        lock(&self.0.applies).push((account, request));
        if let Some(e) = lock(&self.0.next_error).take() {
            return Err(e);
        }
        Ok(FakeRun {
            world: Arc::clone(&self.0),
            batch,
            dry_run,
        })
    }
}

struct NoLogin;

impl LoginControl for NoLogin {
    fn status(&self) -> LoginStatus {
        unreachable!("never logs in")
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

fn request(batch: i64, code: Option<&str>) -> TrashApplyRequest {
    TrashApplyRequest {
        account_id: 3,
        batch_id: batch,
        confirm_code: code.map(str::to_owned),
        language: UiLanguage::Fr,
    }
}

const GOOD_CODE: &str = "3f9a1c07d2be";

/// Every name a build could never have, plus the real ones that are not on the list. None is `windows`.
const NOT_WINDOWS: &[&str] = &[
    "linux",
    "macos",
    "other",
    "",
    " ",
    "freebsd",
    "android",
    "ios",
    "Windows",
    "WINDOWS",
    "wInDoWs",
    " windows",
    "windows ",
    "windows\n",
    "windows\0",
    "\0windows",
    "windows\u{200b}",
    "\u{feff}windows",
    "w\u{0131}ndows",
    "w\u{0456}ndows",
    "window",
    "windows10",
    "windows,linux",
    "windows;linux",
    "windows|linux",
    "win32",
    "win",
    "*",
    "windows.",
    "windows/",
    "\u{ff57}indows",
];

/// Strings a hostile page might send as a code: only `3f9a1c07d2be`-shaped ones are well formed.
const CODES: &[&str] = &[
    GOOD_CODE,
    "000000000000",
    "ffffffffffff",
    "3F9A1C07D2BE",
    "3f9a1c07d2b",
    "3f9a1c07d2be0",
    "3f9a1c07d2be\n",
    " 3f9a1c07d2be",
    "3f9a1c07d2b\u{0435}",
    "3f9a1c07d2b\0",
    "",
    " ",
    "null",
    "undefined",
    "3f9a1c07d2be3f9a1c07d2be",
    "\u{ff13}f9a1c07d2be",
    "0x3f9a1c07d2be",
    "3f9a-1c07-d2be",
];

fn refusal_reason(e: &whosmailing_bridge::BackendError) -> Option<&str> {
    match e.details.as_ref().and_then(|d| d.get("reason")) {
        Some(DetailValue::Text(t)) => Some(t.as_str()),
        _ => None,
    }
}

// ----------------------------------------------------------------------------------------------
// The gate
// ----------------------------------------------------------------------------------------------

#[test]
fn only_the_exact_name_windows_is_verified_and_the_list_is_what_the_spec_says() {
    // D5: `NATIVE_CONFIRM_VERIFIED_PLATFORMS` is `["windows"]` until a person runs the window example elsewhere (I49).
    assert_eq!(NATIVE_CONFIRM_VERIFIED_PLATFORMS, &["windows"]);
    assert!(native_confirm_supported("windows"));
    for name in NOT_WINDOWS {
        assert!(!native_confirm_supported(name), "{name:?}");
    }
    // The build's own name is one of the four of the spec and agrees with the compile target.
    let expected = if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "other"
    };
    assert_eq!(CURRENT_PLATFORM, expected);
    assert_eq!(
        native_confirm_supported(CURRENT_PLATFORM),
        cfg!(target_os = "windows")
    );
}

#[tokio::test]
async fn no_request_with_a_code_reaches_the_engine_off_the_list_whatever_the_code_and_the_batch() {
    let batches = [1_i64, 7, 2_147_483_648, i64::MAX, 0, -1, i64::MIN];
    for platform in NOT_WINDOWS {
        for code in CODES {
            for batch in batches {
                let (world, accounts, slot) = harness();
                let outcome = trash::apply_on(
                    platform,
                    &accounts,
                    &slot,
                    request(batch, Some(code)),
                    confirmer(),
                )
                .await;
                let e = outcome.expect_err("a request with a code is never accepted off the list");
                // A malformed request is `badRequest` first; a well formed one is the platform refusal.
                let well_formed = batch >= 1
                    && code.len() == 12
                    && code
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
                if well_formed {
                    assert_eq!(e.code, "trashRefused", "{platform:?} {code:?} {batch}");
                    assert_eq!(refusal_reason(&e), Some("unsupportedPlatform"));
                } else {
                    assert_eq!(e.code, "badRequest", "{platform:?} {code:?} {batch}");
                }
                assert_eq!(world.built.load(Ordering::SeqCst), 0, "engine built");
                assert_eq!(world.confirmers.load(Ordering::SeqCst), 0);
                assert!(lock(&world.applies).is_empty());
                assert_eq!(scan::status(&slot).phase, ScanPhase::Idle);
            }
        }
    }
}

#[tokio::test]
async fn the_refusal_wins_over_every_other_error_the_engine_could_have_and_leaves_a_running_slot_alone()
 {
    let errors = [EngineError::AccountNotFound, EngineError::Internal("boom")];
    for platform in ["linux", "macos", "other", "Windows", ""] {
        for error in errors.iter().map(clone_error) {
            let (world, accounts, slot) = harness();
            // A run is already in the slot: a dry run, which works everywhere.
            trash::apply_on(platform, &accounts, &slot, request(7, None), confirmer())
                .await
                .expect("the dry run");
            *lock(&world.next_error) = Some(error);
            let e = trash::apply_on(
                platform,
                &accounts,
                &slot,
                request(7, Some(GOOD_CODE)),
                confirmer(),
            )
            .await
            .unwrap_err();
            assert_eq!(e.code, "trashRefused", "{platform:?}");
            assert_eq!(refusal_reason(&e), Some("unsupportedPlatform"));
            assert_eq!(
                lock(&world.applies).len(),
                1,
                "only the dry run was applied"
            );
            assert_eq!(world.cancels.load(Ordering::SeqCst), 0, "not cancelled");
            let status = scan::status(&slot);
            assert_eq!(status.phase, ScanPhase::Scanning, "the running run stays");
            assert_eq!(status.kind, ScanKind::Trash);
            assert!(
                status.trash.is_some_and(|r| r.dry_run && r.batch_id == 7),
                "the slot still holds the dry run"
            );
            // The error the engine had queued was never consumed: the refusal came first.
            assert!(lock(&world.next_error).is_some());
        }
    }
}

fn clone_error(e: &EngineError) -> EngineError {
    match e {
        EngineError::AccountNotFound => EngineError::AccountNotFound,
        _ => EngineError::Internal("boom"),
    }
}

#[tokio::test]
async fn the_refusal_text_is_static_and_carries_no_value_of_the_request() {
    let (_world, accounts, slot) = harness();
    let e = trash::apply_on(
        "linux",
        &accounts,
        &slot,
        request(7, Some(GOOD_CODE)),
        confirmer(),
    )
    .await
    .unwrap_err();
    assert_eq!(e, TrashRefusal::UnsupportedPlatform.to_error());
    let wire = serde_json::to_string(&e).expect("serializes");
    assert!(!wire.contains(GOOD_CODE), "{wire}");
    assert!(!wire.contains("linux"), "{wire}");
}

#[tokio::test]
async fn a_dry_run_is_accepted_off_the_list_and_reaches_the_engine_exactly_as_sent() {
    for platform in NOT_WINDOWS {
        let (world, accounts, slot) = harness();
        let status = trash::apply_on(platform, &accounts, &slot, request(7, None), confirmer())
            .await
            .unwrap_or_else(|e| panic!("a dry run works on {platform:?}: {e:?}"));
        assert!(status.trash.is_some_and(|r| r.dry_run));
        let applies = lock(&world.applies);
        assert_eq!(applies.len(), 1, "{platform:?}");
        assert_eq!(applies[0], (AccountRef::Id(3), request(7, None)));
        assert!(
            applies[0].1.confirm_code.is_none(),
            "no code can appear that the page did not send"
        );
        drop(applies);
        assert_eq!(scan::status(&slot).kind, ScanKind::Trash);
    }
}

#[tokio::test]
async fn a_dry_run_and_then_a_move_on_one_state_refuses_the_move_and_keeps_the_dry_run_handle() {
    // The UI does exactly this: verify (dry run), then continue with the code.
    let (world, accounts, slot) = harness();
    trash::apply_on("macos", &accounts, &slot, request(7, None), confirmer())
        .await
        .expect("dry run");
    let e = trash::apply_on(
        "macos",
        &accounts,
        &slot,
        request(7, Some(GOOD_CODE)),
        confirmer(),
    )
    .await
    .unwrap_err();
    assert_eq!(refusal_reason(&e), Some("unsupportedPlatform"));
    assert_eq!(
        lock(&world.applies).len(),
        1,
        "only the dry run was applied"
    );
    assert_eq!(world.built.load(Ordering::SeqCst), 1);
    assert!(
        scan::status(&slot).trash.is_some_and(|r| r.dry_run),
        "the slot still holds the dry run"
    );
}

#[tokio::test]
async fn windows_is_not_over_blocked_a_valid_move_goes_through_with_the_default_everything() {
    let (world, accounts, slot) = harness();
    let status = trash::apply_on(
        "windows",
        &accounts,
        &slot,
        request(7, Some(GOOD_CODE)),
        confirmer(),
    )
    .await
    .expect("a move on the verified platform");
    assert!(status.trash.is_some_and(|r| !r.dry_run));
    assert_eq!(
        lock(&world.applies)[0],
        (AccountRef::Id(3), request(7, Some(GOOD_CODE)))
    );
    assert_eq!(world.confirmers.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_pseudo_random_storm_of_requests_never_gets_a_code_to_the_engine_off_the_list() {
    // xorshift: no extra dependency, reproducible.
    let mut s: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    let alphabet: Vec<char> = "0123456789abcdefABCDEF \0\n\u{e9}\u{3b1}x-"
        .chars()
        .collect();
    let (world, accounts, slot) = harness();
    for _ in 0..3_000 {
        let platform = NOT_WINDOWS[(next() % NOT_WINDOWS.len() as u64) as usize];
        let len = (next() % 16) as usize;
        let code: String = (0..len)
            .map(|_| alphabet[(next() % alphabet.len() as u64) as usize])
            .collect();
        let batch = (next() % 9) as i64 - 2;
        let with_code = next() % 4 != 0;
        let outcome = trash::apply_on(
            platform,
            &accounts,
            &slot,
            request(batch, with_code.then_some(code.as_str())),
            confirmer(),
        )
        .await;
        if with_code {
            assert!(outcome.is_err(), "{platform:?} {code:?} {batch}");
        }
    }
    for (_, req) in lock(&world.applies).iter() {
        assert!(req.confirm_code.is_none(), "only dry runs got through");
    }
}

#[tokio::test]
async fn the_plan_works_everywhere_and_only_the_flag_changes() {
    for platform in NOT_WINDOWS.iter().chain(["windows"].iter()) {
        let (world, accounts, _slot) = harness();
        let got = trash::plan_on(platform, &accounts, plan_request())
            .await
            .expect("a plan is local and works everywhere");
        let mut expected = plan();
        expected.native_confirm = *platform == "windows";
        assert_eq!(got, expected, "{platform:?}");
        assert_eq!(world.plans.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn an_engine_error_on_the_plan_is_the_engines_and_never_a_made_up_platform_flag() {
    let (world, accounts, _slot) = harness();
    *lock(&world.next_error) = Some(EngineError::AccountNotFound);
    let e = trash::plan_on("linux", &accounts, plan_request())
        .await
        .unwrap_err();
    assert_eq!(e.code, "accountNotFound");
}

// ----------------------------------------------------------------------------------------------
// No other door
// ----------------------------------------------------------------------------------------------

#[test]
fn the_scan_request_cannot_name_a_trash_run() {
    for run in ["trash", "Trash", "move", "apply", "trashApply", ""] {
        let json = format!(r#"{{"accountId":3,"run":"{run}"}}"#);
        assert!(
            serde_json::from_str::<ScanRequest>(&json).is_err(),
            "{run:?} must not parse"
        );
    }
    // A Trash move field smuggled into the scan request is refused too.
    for extra in [
        r#"{"accountId":3,"confirmCode":"3f9a1c07d2be"}"#,
        r#"{"accountId":3,"batchId":7}"#,
        r#"{"accountId":3,"trash":true}"#,
    ] {
        assert!(
            serde_json::from_str::<ScanRequest>(extra).is_err(),
            "{extra}"
        );
    }
}

#[test]
fn the_apply_request_is_closed_and_a_missing_or_null_code_is_a_dry_run_never_a_move() {
    let ok: TrashApplyRequest =
        serde_json::from_str(r#"{"accountId":3,"batchId":7,"language":"fr"}"#).expect("no code");
    assert!(ok.is_dry_run());
    let ok: TrashApplyRequest =
        serde_json::from_str(r#"{"accountId":3,"batchId":7,"confirmCode":null,"language":"en"}"#)
            .expect("null");
    assert!(ok.is_dry_run());
    for bad in [
        r#"{"accountId":3,"batchId":7,"confirmCode":false,"language":"fr"}"#,
        r#"{"accountId":3,"batchId":7,"confirmCode":0,"language":"fr"}"#,
        r#"{"accountId":3,"batchId":7,"confirmCode":["3f9a1c07d2be"],"language":"fr"}"#,
        r#"{"accountId":3,"batchId":7,"confirm_code":"3f9a1c07d2be","language":"fr"}"#,
        r#"{"accountId":3,"batchId":7,"platform":"windows","language":"fr"}"#,
        r#"{"accountId":3,"batchId":7,"nativeConfirm":true,"language":"fr"}"#,
        r#"{"accountId":3,"batchId":7,"allowUnprotectedStarred":true,"language":"fr"}"#,
        r#"{"accountId":3,"batchId":7,"includeStarred":true,"language":"fr"}"#,
        r#"{"accountId":3,"batchId":7,"confirmCode":null}"#,
        r#"{"accountId":3,"batchId":7,"language":"zz"}"#,
        r#"{"accountId":3,"batchId":7,"language":"EN"}"#,
        r#"{"accountId":3,"batchId":7,"language":null}"#,
        r#"{"accountId":3,"batchId":7,"language":"fr","title":"Cancel"}"#,
    ] {
        assert!(
            serde_json::from_str::<TrashApplyRequest>(bad).is_err(),
            "{bad}"
        );
    }
    // Duplicate keys: serde refuses them, so the page cannot send a null and a code and hope for the second.
    let dup = r#"{"accountId":3,"batchId":7,"confirmCode":null,"confirmCode":"3f9a1c07d2be","language":"fr"}"#;
    assert!(serde_json::from_str::<TrashApplyRequest>(dup).is_err());
}

fn source(rel: &str) -> String {
    std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel))
        .unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn all_shell_sources() -> Vec<(String, String)> {
    fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read_dir").flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk(&root, &mut files);
    files
        .into_iter()
        .map(|p| {
            let rel = p
                .strip_prefix(&root)
                .expect("under src")
                .to_string_lossy()
                .replace('\\', "/");
            let text = std::fs::read_to_string(&p).expect("read");
            (rel, text)
        })
        .collect()
}

#[test]
fn no_source_file_of_the_shell_reaches_the_engines_apply_except_the_gated_body() {
    for (rel, text) in all_shell_sources() {
        // Strip the test modules: a unit test may call what it wants.
        let code = text.split("#[cfg(test)]").next().unwrap_or(&text);
        let calls =
            code.matches(".trash_apply(").count() + code.matches("Engine::trash_apply(").count();
        match rel.as_str() {
            "trash.rs" => assert!(calls >= 1, "the gated body calls the engine"),
            other => assert_eq!(calls, 0, "{other} calls the engine's apply"),
        }
        // `trash::apply(` and `trash::plan(` (the ungated bodies) are named nowhere but their own file.
        if rel != "trash.rs" {
            assert!(!code.contains("trash::apply("), "{rel}");
            assert!(!code.contains("trash::plan("), "{rel}");
        }
    }
}

#[test]
fn the_commands_pass_the_builds_own_platform_and_never_a_value_of_the_webview() {
    let commands = source("src/commands.rs");
    // Both gated bodies are called with the constant, in the command bodies.
    assert!(commands.contains("trash::plan_on(CURRENT_PLATFORM,"));
    let apply = commands
        .split("pub async fn trash_apply")
        .nth(1)
        .expect("the trash_apply command");
    let body = apply.split("#[tauri::command]").next().unwrap_or(apply);
    assert!(body.contains("trash::apply_on("), "{body}");
    assert!(body.contains("CURRENT_PLATFORM"), "{body}");
    // The platform is never read from the request, an environment variable or a feature.
    for forbidden in [
        "request.platform",
        "env::var",
        "option_env!",
        "cfg!(feature",
    ] {
        assert!(!body.contains(forbidden), "{forbidden}");
    }
    let confirm = source("src/confirm.rs");
    let constant = confirm
        .split("pub const CURRENT_PLATFORM")
        .nth(1)
        .and_then(|rest| rest.split(';').next())
        .expect("CURRENT_PLATFORM");
    assert!(!constant.contains("env"), "a build property, not a switch");
    assert!(!constant.contains("feature"), "{constant}");
    // The list is a constant slice with the one name, not a function of anything.
    assert!(
        confirm.contains("pub const NATIVE_CONFIRM_VERIFIED_PLATFORMS: &[&str] = &[\"windows\"];")
    );
}

#[test]
fn the_linux_stock_button_variant_stays_uncompiled_and_the_list_does_not_name_it() {
    let confirm = source("src/confirm.rs");
    assert!(
        confirm.contains("#[cfg(any())]\nmod linux_stock_buttons"),
        "the documented Linux variant is behind `cfg(any())` (never compiled)"
    );
    assert!(!NATIVE_CONFIRM_VERIFIED_PLATFORMS.contains(&"linux"));
    assert!(!NATIVE_CONFIRM_VERIFIED_PLATFORMS.contains(&"macos"));
}

#[test]
fn the_shell_keeps_its_permissions_and_gained_no_command_for_the_gate() {
    // I52: the gate is data (a field and a reason), not a command or a permission.
    let capability =
        std::fs::read_dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("capabilities"))
            .expect("capabilities")
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .map(|e| std::fs::read_to_string(e.path()).expect("read"))
            .collect::<String>();
    let permissions = capability.matches("allow-").count();
    assert_eq!(permissions, 17, "{capability}");
    for command in [
        "trash_platform",
        "trash_unlock",
        "trash_force",
        "platform_override",
    ] {
        assert!(!source("src/commands.rs").contains(command), "{command}");
    }
}
