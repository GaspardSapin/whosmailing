//! QA step 9, shell (`make qa-step9`): the app-password commands of the account core, written from
//! `docs/specs/09-app-password.md` sections 9, 11 and the invariants I62, I63, I70, I74. Driven through
//! `whosmailing_app::accounts` over an engine model that behaves like the real one where it matters: one login at a
//! time (`authBusy`), the password received by value, a yield inside every call so that interleavings happen.
//! No webview, no network, no keyring, no database.
//!
//! - sixteen simultaneous starts, mixed methods, give exactly one login and fifteen `authBusy`;
//! - every hostile shape of password and address is refused before the engine is built, and nothing of the input
//!   is in the answer (checked on the JSON the webview would receive);
//! - the DTOs the page receives hold no key that could carry a password, a path or a URL;
//! - a cancel at each phase frees the slot; a refused start never claims it.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use whosmailing_app::accounts::{
    self, AccountsEngine, AccountsState, LoginControl, MAX_EMAIL_INPUT_BYTES, PasswordArg,
};
use whosmailing_auth::{AppPassword, AuthError};
use whosmailing_bridge::{
    AccountMethod, BackendError, ConnectedAccount, CredentialState, FolderList, LoginPhase,
    LoginRequest, LoginStatus, LogoutResult,
};
use whosmailing_engine::{AccountRef, EngineError, LoginOptions};
use whosmailing_net::Secret;

const GOOD: &str = "abcdabcdabcdabcd";
const SENTINEL: &str = "sentinelpassword";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn status(phase: LoginPhase) -> LoginStatus {
    LoginStatus {
        phase,
        elapsed_secs: 0,
        timeout_secs: 90,
        account: None,
        folders: None,
        error: None,
        replaced: None,
    }
}

#[derive(Default)]
struct Model {
    busy: AtomicBool,
    built: AtomicU32,
    started: AtomicU32,
    refused: AtomicU32,
    cancels: AtomicU32,
    /// The passwords the engine received (a test fake: never a real one).
    received: Mutex<Vec<String>>,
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
        let mut phase = lock(&self.phase);
        if !accounts::is_terminal(*phase) {
            *phase = LoginPhase::Cancelled;
            self.model.busy.store(false, Ordering::SeqCst);
        }
    }
}

impl ModelEngine {
    fn claim(&self) -> Result<(), EngineError> {
        if self
            .0
            .busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            self.0.refused.fetch_add(1, Ordering::SeqCst);
            return Err(EngineError::Auth(AuthError::Busy));
        }
        Ok(())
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
        _email: &str,
        _opts: LoginOptions,
    ) -> Result<ModelLogin, EngineError> {
        self.claim()?;
        tokio::task::yield_now().await;
        self.0.started.fetch_add(1, Ordering::SeqCst);
        Ok(ModelLogin {
            model: Arc::clone(&self.0),
            phase: Mutex::new(LoginPhase::WaitingForBrowser),
        })
    }

    async fn start_app_password_login(
        &self,
        _email: &str,
        password: AppPassword,
        _opts: LoginOptions,
    ) -> Result<ModelLogin, EngineError> {
        lock(&self.0.received).push(password.into_secret().expose().to_owned());
        self.claim()?;
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(3)).await;
        self.0.started.fetch_add(1, Ordering::SeqCst);
        Ok(ModelLogin {
            model: Arc::clone(&self.0),
            phase: Mutex::new(LoginPhase::CheckingMailbox),
        })
    }

    async fn open_app_password_page(&self) -> Result<(), EngineError> {
        Ok(())
    }

    async fn folders(&self, _account: AccountRef) -> Result<FolderList, EngineError> {
        Ok(FolderList {
            folders: Vec::new(),
            missing_special_use: Vec::new(),
            dropped: 0,
            capabilities: Vec::new(),
        })
    }

    async fn logout(&self, _account: AccountRef) -> Result<LogoutResult, EngineError> {
        Ok(LogoutResult {
            revoked: false,
            credentials_deleted: true,
            method: AccountMethod::AppPassword,
        })
    }
}

fn harness() -> (Arc<Model>, Arc<AccountsState<ModelEngine>>) {
    let model = Arc::new(Model::default());
    let for_factory = Arc::clone(&model);
    let state = AccountsState::new(move || {
        for_factory.built.fetch_add(1, Ordering::SeqCst);
        Ok(ModelEngine(Arc::clone(&for_factory)))
    });
    (model, Arc::new(state))
}

fn password(text: &str) -> PasswordArg {
    PasswordArg::from_secret(Secret::new(text.to_owned()))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sixteen_simultaneous_starts_of_both_methods_give_one_login_and_fifteen_authbusy() {
    for round in 0..10 {
        let (model, state) = harness();
        let mut tasks = Vec::new();
        for i in 0..16 {
            let state = Arc::clone(&state);
            tasks.push(tokio::spawn(async move {
                if i % 2 == 0 {
                    accounts::login_app_password(&state, format!("u{i}@gmail.com"), password(GOOD))
                        .await
                } else {
                    accounts::login_start(
                        &state,
                        LoginRequest {
                            email: format!("u{i}@gmail.com"),
                        },
                    )
                    .await
                }
            }));
        }
        let (mut ok, mut busy) = (0, 0);
        for task in tasks {
            match task.await.expect("no panic") {
                Ok(_) => ok += 1,
                Err(e) => {
                    assert_eq!(e.code, "authBusy", "round {round}: {e:?}");
                    busy += 1;
                }
            }
        }
        assert_eq!((ok, busy), (1, 15), "round {round}");
        assert_eq!(model.started.load(Ordering::SeqCst), 1, "round {round}");
        // The slot holds the running login, never a refused starter.
        let phase = accounts::login_status(&state).phase;
        assert!(
            matches!(
                phase,
                LoginPhase::CheckingMailbox | LoginPhase::WaitingForBrowser
            ),
            "round {round}: {phase:?}"
        );
        let after = accounts::login_cancel(&state).await;
        assert_eq!(after.phase, LoginPhase::Cancelled, "round {round}");
        assert_eq!(model.cancels.load(Ordering::SeqCst), 1);
        // The slot is free: the next start works.
        accounts::login_app_password(&state, "next@gmail.com".to_owned(), password(GOOD))
            .await
            .expect("the next login starts");
    }
}

#[tokio::test]
async fn every_hostile_shape_of_password_is_refused_before_the_engine_is_built_and_is_never_echoed()
{
    let (model, state) = harness();
    let huge = "q".repeat(1_000_000);
    let shapes: Vec<String> = vec![
        String::new(),
        " ".repeat(500),
        "abcdabcdabcdabc".into(),
        "abcdabcdabcdabcde".into(),
        "ABCDABCDABCDABCD".into(),
        "abcdabcdabcdabc1".into(),
        "abcdabcdabcdabcé".into(),
        "abcdabcdabcdabc\0".into(),
        "sentinelpasswordx".into(),
        "SENTINELPASSWORD".into(),
        "Tr0ub4dor&3-sentinel-horse".into(),
        format!("{SENTINEL}{SENTINEL}{SENTINEL}{SENTINEL}"),
        huge,
    ];
    for shape in shapes {
        let probe: String = shape
            .chars()
            .filter(char::is_ascii_alphabetic)
            .take(8)
            .collect();
        let err = accounts::login_app_password(&state, "me@gmail.com".to_owned(), password(&shape))
            .await
            .expect_err("refused");
        assert_eq!(err.code, "appPasswordFormat", "{probe}");
        // What the webview would receive.
        let json = serde_json::to_string(&err).expect("serializes");
        if probe.len() == 8 {
            assert!(
                !json.to_lowercase().contains(&probe.to_lowercase()),
                "the answer repeats the input: {json}"
            );
        }
        assert!(json.len() < 600, "{} bytes", json.len());
    }
    assert_eq!(
        model.built.load(Ordering::SeqCst),
        0,
        "the engine was built"
    );
    assert!(
        lock(&model.received).is_empty(),
        "the engine received a value"
    );
}

/// The password in four groups padded with spaces to exactly `total` bytes.
fn padded(total: usize) -> String {
    let core = "abcd efgh ijkl mnop";
    format!("{}{core}", " ".repeat(total - core.len()))
}

#[tokio::test]
async fn every_way_a_beginner_pastes_the_password_reaches_the_engine_as_the_sixteen_letters_and_257_bytes_do_not()
 {
    let accepted: Vec<(&str, String)> = vec![
        ("plain", "abcdefghijklmnop".into()),
        ("four groups", "abcd efgh ijkl mnop".into()),
        ("tabs and NBSP", "abcd\tefgh\u{a0}ijkl\tmnop".into()),
        (
            "zero-width characters",
            "abcd\u{200b}efgh\u{200c}ijkl\u{200d}mnop\u{2060}".into(),
        ),
        (
            "thin spaces",
            "abcd\u{2009}efgh\u{2009}ijkl\u{2009}mnop".into(),
        ),
        (
            "narrow no-break spaces",
            "abcd\u{202f}efgh\u{202f}ijkl\u{202f}mnop".into(),
        ),
        ("a byte order mark", "\u{feff}abcdefghijklmnop".into()),
        (
            "a bidi override",
            "\u{202e}abcd efgh\u{202c} \u{2066}ijkl mnop\u{2069}".into(),
        ),
        ("256 bytes", padded(256)),
    ];
    for (name, text) in accepted {
        let (model, state) = harness();
        let r =
            accounts::login_app_password(&state, "me@gmail.com".to_owned(), password(&text)).await;
        assert!(r.is_ok(), "{name}: {r:?}");
        assert_eq!(model.built.load(Ordering::SeqCst), 1, "{name}");
        let received = lock(&model.received).clone();
        assert_eq!(received.len(), 1, "{name}");
        // The engine got the password, never the pasted text with its invisible characters.
        assert_eq!(
            received
                .first()
                .map(|p| p.chars().filter(|c| c.is_ascii_lowercase()).count()),
            Some(16),
            "{name}: {received:?}"
        );
    }
    let (model, state) = harness();
    let err =
        accounts::login_app_password(&state, "me@gmail.com".to_owned(), password(&padded(257)))
            .await
            .expect_err("257 bytes");
    assert_eq!(err.code, "appPasswordFormat");
    assert_eq!(model.built.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn the_address_bounds_are_exact_and_checked_before_the_password() {
    let (model, state) = harness();
    // One byte over the cap: refused as an address, with a password that is itself wrong (the address goes first).
    let long = format!("{}@gmail.com", "a".repeat(MAX_EMAIL_INPUT_BYTES));
    let err = accounts::login_app_password(&state, long, password("short"))
        .await
        .expect_err("oversized");
    assert_eq!(err.code, "invalidEmail");
    assert_eq!(model.built.load(Ordering::SeqCst), 0);
    // At the cap exactly the address reaches the engine (which judges it).
    let at_cap = "b".repeat(MAX_EMAIL_INPUT_BYTES);
    let r = accounts::login_app_password(&state, at_cap, password(GOOD)).await;
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(lock(&model.received).len(), 1);
}

#[tokio::test]
async fn a_refused_start_never_claims_the_slot_and_the_password_text_is_not_kept_anywhere_the_page_can_read()
 {
    let (model, state) = harness();
    // The first login runs; the second is refused as busy.
    accounts::login_app_password(&state, "a@gmail.com".to_owned(), password(GOOD))
        .await
        .expect("first");
    let busy = accounts::login_app_password(&state, "b@gmail.com".to_owned(), password(SENTINEL))
        .await
        .expect_err("busy");
    assert_eq!(busy.code, "authBusy");
    // What the page can read: the status, the error and the account list. None holds the sentinel or the password.
    let mut texts: Vec<String> = Vec::new();
    texts.push(serde_json::to_string(&accounts::login_status(&state)).expect("json"));
    texts.push(serde_json::to_string(&busy).expect("json"));
    texts.push(format!("{:?}", accounts::login_status(&state)));
    texts.push(format!("{busy:?}"));
    for text in &texts {
        assert!(!text.contains(SENTINEL) && !text.contains(GOOD), "{text}");
    }
    // A cancel settles, and the slot's status never carries a refused starter's address.
    let after = accounts::login_cancel(&state).await;
    assert_eq!(after.phase, LoginPhase::Cancelled);
    assert!(!model.busy.load(Ordering::SeqCst));
}

#[tokio::test]
async fn a_cancel_with_nothing_running_is_idle_and_a_cancel_in_each_phase_frees_the_slot() {
    let (model, state) = harness();
    let idle = accounts::login_cancel(&state).await;
    assert!(
        accounts::is_terminal(idle.phase) || idle.phase == LoginPhase::Idle,
        "{idle:?}"
    );
    for round in 0..5 {
        accounts::login_app_password(&state, format!("c{round}@gmail.com"), password(GOOD))
            .await
            .expect("start");
        if round % 2 == 0 {
            // cancel while checking
            let s = accounts::login_cancel(&state).await;
            assert_eq!(s.phase, LoginPhase::Cancelled, "{round}");
        } else {
            // cancel twice: the second is harmless
            accounts::login_cancel(&state).await;
            let s = accounts::login_cancel(&state).await;
            assert!(accounts::is_terminal(s.phase), "{round}: {s:?}");
        }
        assert!(
            !model.busy.load(Ordering::SeqCst),
            "round {round}: the slot is stuck"
        );
    }
}

/// The names of every key of a JSON value, recursively.
fn keys(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                out.push(k.clone());
                keys(v, out);
            }
        }
        serde_json::Value::Array(items) => items.iter().for_each(|v| keys(v, out)),
        _ => {}
    }
}

#[test]
fn the_dtos_the_page_receives_have_no_key_that_could_carry_a_password_a_path_or_a_url() {
    let account = ConnectedAccount {
        id: 1,
        email: "a@gmail.com".to_owned(),
        method: AccountMethod::AppPassword,
        credentials: CredentialState::Rejected,
        scan: None,
    };
    let mut done = status(LoginPhase::Done);
    done.account = Some(account.clone());
    let logout = LogoutResult {
        revoked: false,
        credentials_deleted: true,
        method: AccountMethod::AppPassword,
    };
    let failed = {
        let mut s = status(LoginPhase::Failed);
        s.error = Some(BackendError::new("appPasswordRejected", "rejected"));
        s
    };
    let docs = [
        serde_json::to_value(&account).expect("json"),
        serde_json::to_value(&done).expect("json"),
        serde_json::to_value(logout).expect("json"),
        serde_json::to_value(&failed).expect("json"),
    ];
    for doc in &docs {
        let mut names = Vec::new();
        keys(doc, &mut names);
        for name in names {
            let lower = name.to_lowercase();
            for forbidden in ["password", "secret", "token", "url", "path", "credential"] {
                // `credentials` (a state word) and `credentialsDeleted` (a flag) never carry a value.
                if forbidden == "credential"
                    && matches!(lower.as_str(), "credentials" | "credentialsdeleted")
                {
                    continue;
                }
                assert!(!lower.contains(forbidden), "key {name:?} in {doc}");
            }
        }
        let text = doc.to_string();
        assert!(!text.contains("http"), "{text}");
    }
    // The method and state are closed words, not free text.
    assert_eq!(docs[0]["method"], "appPassword");
    assert_eq!(docs[0]["credentials"], "rejected");
}

#[tokio::test]
async fn a_login_started_for_an_app_password_is_polled_by_the_same_status_and_ends_cleanly() {
    let (_model, state) = harness();
    let started = accounts::login_app_password(&state, "a@gmail.com".to_owned(), password(GOOD))
        .await
        .expect("start");
    assert_eq!(started.phase, LoginPhase::CheckingMailbox);
    let begun = Instant::now();
    let _ = accounts::login_cancel(&state).await;
    assert!(
        begun.elapsed() < Duration::from_secs(5),
        "a cancel must settle promptly"
    );
    let polled = accounts::login_status(&state);
    assert!(accounts::is_terminal(polled.phase));
}
