//! QA step 3, shell: the account core under concurrency and hostile arguments (spec 03 sections 1 I5/I9, 10.1,
//! 15.10), driven through `whosmailing_app::accounts` over an engine model that behaves like the real one where
//! it matters: one login at a time (`authBusy`), a cancel that settles on its own, a yield inside every call so
//! that interleavings really happen. No webview, no network, no keyring, no database. The shell has no
//! `fake-endpoints` feature, so the real engine cannot be pointed at a fake from here; the real engine against
//! the fake Gmail is covered in `crates/engine/tests/qa_step3.rs` and `crates/cli/tests/qa_step3.rs`.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use whosmailing_app::accounts::{
    self, AccountsEngine, AccountsState, LoginControl, MAX_EMAIL_INPUT_BYTES,
};
use whosmailing_auth::AuthError;
use whosmailing_bridge::{
    AccountMethod, BackendError, ConnectedAccount, FolderList, LoginPhase, LoginRequest,
    LoginStatus, LogoutResult,
};
use whosmailing_engine::{AccountRef, EngineError, LoginOptions};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn status(phase: LoginPhase) -> LoginStatus {
    LoginStatus {
        phase,
        elapsed_secs: 0,
        timeout_secs: 300,
        account: None,
        folders: None,
        error: None,
        replaced: None,
    }
}

#[derive(Default)]
struct Model {
    busy: AtomicBool,
    started: AtomicU32,
    refused: AtomicU32,
    cancels: AtomicU32,
    emails: Mutex<Vec<String>>,
    ids: Mutex<Vec<AccountRef>>,
    /// When set, a cancel does nothing (a login stuck in a blocking call).
    deaf: AtomicBool,
}

struct ModelEngine(Arc<Model>);

struct ModelLogin {
    model: Arc<Model>,
    phase: Mutex<LoginPhase>,
}

impl LoginControl for ModelLogin {
    fn status(&self) -> LoginStatus {
        let phase = *lock(&self.phase);
        let mut s = status(phase);
        if phase == LoginPhase::Cancelled {
            s.error = Some(BackendError::new("authCancelled", "cancelled"));
        }
        s
    }

    fn cancel(&self) {
        self.model.cancels.fetch_add(1, Ordering::SeqCst);
        if self.model.deaf.load(Ordering::SeqCst) {
            return;
        }
        let mut phase = lock(&self.phase);
        if *phase == LoginPhase::WaitingForBrowser {
            *phase = LoginPhase::Cancelled;
            // The engine frees its slot when the login reaches a terminal phase.
            self.model.busy.store(false, Ordering::SeqCst);
        }
    }
}

impl AccountsEngine for ModelEngine {
    type Login = ModelLogin;

    async fn accounts(&self) -> Result<Vec<ConnectedAccount>, EngineError> {
        tokio::task::yield_now().await;
        Ok(Vec::new())
    }

    async fn start_login(
        &self,
        email: &str,
        _opts: LoginOptions,
    ) -> Result<ModelLogin, EngineError> {
        lock(&self.0.emails).push(email.to_owned());
        // The check and the claim are one atomic step, like the engine's slot under its mutex.
        if self
            .0
            .busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            self.0.refused.fetch_add(1, Ordering::SeqCst);
            return Err(EngineError::Auth(AuthError::Busy));
        }
        // The browser step takes a moment: interleave the other commands here.
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(5)).await;
        self.0.started.fetch_add(1, Ordering::SeqCst);
        Ok(ModelLogin {
            model: Arc::clone(&self.0),
            phase: Mutex::new(LoginPhase::WaitingForBrowser),
        })
    }

    async fn start_app_password_login(
        &self,
        _: &str,
        _: whosmailing_auth::AppPassword,
        _: LoginOptions,
    ) -> Result<ModelLogin, EngineError> {
        Err(EngineError::Internal("not used"))
    }

    async fn open_app_password_page(&self) -> Result<(), EngineError> {
        Err(EngineError::Internal("not used"))
    }

    async fn folders(&self, account: AccountRef) -> Result<FolderList, EngineError> {
        lock(&self.0.ids).push(account);
        tokio::task::yield_now().await;
        Ok(FolderList {
            folders: Vec::new(),
            missing_special_use: Vec::new(),
            dropped: 0,
            capabilities: Vec::new(),
        })
    }

    async fn logout(&self, account: AccountRef) -> Result<LogoutResult, EngineError> {
        lock(&self.0.ids).push(account);
        tokio::task::yield_now().await;
        Ok(LogoutResult {
            revoked: true,
            credentials_deleted: true,
            method: AccountMethod::OAuth,
        })
    }
}

fn harness() -> (Arc<Model>, Arc<AccountsState<ModelEngine>>) {
    let model = Arc::new(Model::default());
    let for_factory = Arc::clone(&model);
    let state = AccountsState::new(move || Ok(ModelEngine(Arc::clone(&for_factory))));
    (model, Arc::new(state))
}

fn request(email: &str) -> LoginRequest {
    LoginRequest {
        email: email.to_owned(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sixteen_simultaneous_starts_give_one_login_and_fifteen_authbusy() {
    for round in 0..10 {
        let (model, state) = harness();
        let mut tasks = Vec::new();
        for i in 0..16 {
            let state = Arc::clone(&state);
            tasks.push(tokio::spawn(async move {
                accounts::login_start(&state, request(&format!("u{i}@gmail.com"))).await
            }));
        }
        let mut ok = 0;
        let mut busy = 0;
        for task in tasks {
            match task.await.expect("no panic") {
                Ok(status) => {
                    assert_eq!(status.phase, LoginPhase::WaitingForBrowser);
                    ok += 1;
                }
                Err(e) => {
                    assert_eq!(e.code, "authBusy", "round {round}");
                    busy += 1;
                }
            }
        }
        assert_eq!((ok, busy), (1, 15), "round {round}");
        assert_eq!(model.started.load(Ordering::SeqCst), 1);
        // The slot holds the one running login, never a refused starter.
        assert_eq!(
            accounts::login_status(&state).phase,
            LoginPhase::WaitingForBrowser
        );
        // A cancel reaches that login.
        let after = accounts::login_cancel(&state).await;
        assert_eq!(after.phase, LoginPhase::Cancelled);
        assert_eq!(model.cancels.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_storm_of_cancels_and_polls_never_deadlocks_and_cancels_the_running_login() {
    let (model, state) = harness();
    accounts::login_start(&state, request("a@gmail.com"))
        .await
        .unwrap();
    let mut tasks = Vec::new();
    for i in 0..32 {
        let state = Arc::clone(&state);
        tasks.push(tokio::spawn(async move {
            if i % 2 == 0 {
                accounts::login_cancel(&state).await.phase
            } else {
                accounts::login_status(&state).phase
            }
        }));
    }
    let all = tokio::time::timeout(Duration::from_secs(20), async {
        let mut phases = Vec::new();
        for t in tasks {
            phases.push(t.await.expect("no panic"));
        }
        phases
    })
    .await
    .expect("no deadlock");
    assert!(
        all.iter()
            .all(|p| matches!(p, LoginPhase::WaitingForBrowser | LoginPhase::Cancelled))
    );
    assert_eq!(accounts::login_status(&state).phase, LoginPhase::Cancelled);
    assert!(model.cancels.load(Ordering::SeqCst) >= 1);
    // The slot is free again.
    assert_eq!(
        accounts::login_start(&state, request("a@gmail.com"))
            .await
            .unwrap()
            .phase,
        LoginPhase::WaitingForBrowser
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn start_cancel_start_twenty_times_never_leaks_the_slot() {
    let (model, state) = harness();
    for i in 0..20 {
        let started = accounts::login_start(&state, request("a@gmail.com")).await;
        assert!(started.is_ok(), "round {i}: {started:?}");
        let cancelled = accounts::login_cancel(&state).await;
        assert_eq!(cancelled.phase, LoginPhase::Cancelled, "round {i}");
        // A second cancel of a finished login is a pure read.
        let again = accounts::login_cancel(&state).await;
        assert_eq!(again.phase, LoginPhase::Cancelled);
    }
    assert_eq!(model.started.load(Ordering::SeqCst), 20);
}

#[tokio::test]
async fn a_cancel_that_is_never_heard_answers_within_the_settle_bound_and_keeps_the_login() {
    let (model, state) = harness();
    model.deaf.store(true, Ordering::SeqCst);
    accounts::login_start(&state, request("a@gmail.com"))
        .await
        .unwrap();
    let started = std::time::Instant::now();
    let answer = accounts::login_cancel(&state).await;
    let took = started.elapsed();
    assert_eq!(
        answer.phase,
        LoginPhase::WaitingForBrowser,
        "the truth, not a made-up cancelled"
    );
    assert!(took >= accounts::CANCEL_SETTLE.mul_f32(0.8), "{took:?}");
    assert!(
        took < accounts::CANCEL_SETTLE + Duration::from_secs(5),
        "{took:?}"
    );
    // And a new start is refused while the old one still holds the slot.
    let e = accounts::login_start(&state, request("b@gmail.com"))
        .await
        .unwrap_err();
    assert_eq!(e.code, "authBusy");
}

#[tokio::test]
async fn the_address_reaches_the_engine_byte_for_byte_and_the_cap_counts_bytes() {
    let (model, state) = harness();
    let texts = [
        " me@gmail.com ".to_owned(),
        "ME@GMAIL.COM".to_owned(),
        "me@gmail.com\r\nX".to_owned(),
        "me\u{0}@gmail.com".to_owned(),
        "\u{202e}me@gmail.com".to_owned(),
        "\u{e9}".repeat(MAX_EMAIL_INPUT_BYTES / 2), // exactly 1,024 bytes
        String::new(),
    ];
    for text in &texts {
        // Cancel between starts so the model never answers authBusy.
        let _ = accounts::login_start(&state, request(text)).await;
        let _ = accounts::login_cancel(&state).await;
    }
    assert_eq!(lock(&model.emails).as_slice(), texts.as_slice());

    // 512 two-byte characters fit; one more byte does not, although it is far fewer than 1,024 characters.
    let over = format!("{}a", "\u{e9}".repeat(MAX_EMAIL_INPUT_BYTES / 2));
    assert_eq!(over.len(), MAX_EMAIL_INPUT_BYTES + 1);
    let before = lock(&model.emails).len();
    let e = accounts::login_start(&state, request(&over))
        .await
        .unwrap_err();
    assert_eq!(e.code, "invalidEmail");
    assert_eq!(
        lock(&model.emails).len(),
        before,
        "refused before the engine"
    );
}

#[tokio::test]
async fn account_ids_are_forwarded_unchanged_including_the_extremes() {
    let (model, state) = harness();
    for id in [0_u32, 1, u32::MAX, u32::MAX - 1, 1 << 31] {
        accounts::folders(&state, id).await.unwrap();
        accounts::logout(&state, id).await.unwrap();
    }
    let seen = lock(&model.ids).clone();
    assert_eq!(seen.len(), 10);
    assert!(seen.contains(&AccountRef::Id(u32::MAX)));
    assert!(
        seen.iter().all(|r| matches!(r, AccountRef::Id(_))),
        "never an address from the webview"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn folders_and_logout_run_in_parallel_with_the_login_commands() {
    let (_model, state) = harness();
    accounts::login_start(&state, request("a@gmail.com"))
        .await
        .unwrap();
    let mut tasks = Vec::new();
    for i in 0..24_u32 {
        let state = Arc::clone(&state);
        tasks.push(tokio::spawn(async move {
            match i % 4 {
                0 => accounts::folders(&state, i).await.map(|_| ()),
                1 => accounts::logout(&state, i).await.map(|_| ()),
                2 => accounts::list(&state).await.map(|_| ()),
                _ => {
                    let _ = accounts::login_status(&state);
                    Ok(())
                }
            }
        }));
    }
    for t in tasks {
        t.await.unwrap().unwrap();
    }
    assert_eq!(
        accounts::login_status(&state).phase,
        LoginPhase::WaitingForBrowser
    );
}

#[tokio::test]
async fn a_failed_factory_never_poisons_the_state_for_later_calls() {
    let flip = Arc::new(AtomicU32::new(0));
    let model = Arc::new(Model::default());
    let (flip2, model2) = (Arc::clone(&flip), Arc::clone(&model));
    let state = AccountsState::new(move || {
        if flip2.fetch_add(1, Ordering::SeqCst) < 4 {
            Err(BackendError::new("io", "no data directory"))
        } else {
            Ok(ModelEngine(Arc::clone(&model2)))
        }
    });
    {
        assert_eq!(accounts::list(&state).await.unwrap_err().code, "io");
        assert_eq!(
            accounts::login_start(&state, request("a@gmail.com"))
                .await
                .unwrap_err()
                .code,
            "io"
        );
        assert_eq!(accounts::folders(&state, 1).await.unwrap_err().code, "io");
        assert_eq!(accounts::logout(&state, 1).await.unwrap_err().code, "io");
    }
    assert!(accounts::list(&state).await.is_ok());
    // Status and cancel never need the engine.
    assert_eq!(accounts::login_status(&state).phase, LoginPhase::Idle);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qa_a_cancel_during_a_start_in_flight_still_cancels_that_login() {
    let (model, state) = harness();
    let starter = {
        let state = Arc::clone(&state);
        tokio::spawn(async move { accounts::login_start(&state, request("a@gmail.com")).await })
    };
    // The model's start takes about 5 ms (the browser step): cancel in the middle of it.
    tokio::time::sleep(Duration::from_millis(1)).await;
    let _ = accounts::login_cancel(&state).await;
    let started = starter.await.expect("no panic");
    let _ = started;
    let after = accounts::login_status(&state);
    assert!(
        !matches!(after.phase, LoginPhase::WaitingForBrowser),
        "the login the user cancelled is still waiting for the browser: {after:?} (cancels reaching it: {})",
        model.cancels.load(Ordering::SeqCst)
    );
}
