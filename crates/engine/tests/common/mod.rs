//! Shared rig of the engine integration tests: a fake Gmail, an engine pointed at it, a temporary database and
//! a plaintext credential directory. Nothing here touches the Internet or the real keyring.

#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use whosmailing_auth::testing::{PlaintextFileStore, simulate_consent};
use whosmailing_auth::{AccountEmail, AuthError, CredentialStore};
use whosmailing_engine::{
    AccountRef, BrowserMode, Engine, EngineConfig, EngineError, FakeConnection, LoginHandle,
    LoginOptions, ScanOptions, ScanReport, ScanStatus, ThrottlePolicy,
};
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, FakeGmail, GeneratedMessage, Locale, MessageLayout, Profile,
};
use whosmailing_model::{Flags, Model};
use whosmailing_net::{Endpoints, Secret};
use whosmailing_store::Store;

/// The address the fake knows by default.
pub const EMAIL: &str = "a@gmail.com";

/// A fake Gmail and an engine talking to it.
pub struct Env {
    pub fake: FakeGmail,
    pub engine: Engine,
    pub endpoints: Endpoints,
    pub dir: tempfile::TempDir,
    pub db: PathBuf,
    /// A second handle on the credential directory, to inspect what the engine stored.
    pub credentials: PlaintextFileStore,
}

/// The default fake: one English account with the standard Gmail mailboxes.
pub fn standard() -> FakeConfig {
    FakeConfig::default().account(FakeAccount::with_profile(
        EMAIL,
        Locale::En,
        Profile::Standard,
    ))
}

/// Starts the fake and builds an engine against it; `tweak` may adjust the engine configuration.
pub async fn env_with(config: FakeConfig, tweak: impl FnOnce(&mut EngineConfig)) -> Env {
    let fake = FakeGmail::start(config).await.expect("fake gmail");
    let dir = tempfile::tempdir().expect("temp dir");
    let file = dir.path().join("fake-gmail.json");
    fake.write_connection_file(&file).expect("connection file");
    let conn = FakeConnection::from_file(&file).expect("connection");
    let db = dir.path().join("data").join("whosmailing.db");
    let credentials_dir = dir.path().join("credentials");
    let mut cfg = EngineConfig::fake(&conn, &credentials_dir, db.clone());
    let endpoints = cfg.endpoints.clone();
    // Short budgets: a hostile-server test must not wait a minute.
    cfg.timeouts.command = Duration::from_secs(5);
    tweak(&mut cfg);
    Env {
        fake,
        engine: Engine::new(cfg),
        endpoints,
        dir,
        db,
        credentials: PlaintextFileStore::new(credentials_dir),
    }
}

pub async fn env(config: FakeConfig) -> Env {
    env_with(config, |_| {}).await
}

/// Login options without a browser: the test plays the browser itself.
pub fn no_browser() -> LoginOptions {
    LoginOptions {
        browser: BrowserMode::Skip,
        ..LoginOptions::default()
    }
}

impl Env {
    /// Starts a login and plays the user's consent in the browser.
    pub async fn start_and_consent(&self, email: &str) -> Result<LoginHandle, EngineError> {
        let handle = self.engine.start_login(email, no_browser()).await?;
        let url = handle
            .auth_url()
            .expect("the URL is known once waiting for the browser");
        simulate_consent(&url, &self.endpoints)
            .await
            .expect("simulated consent");
        Ok(handle)
    }

    /// A complete, successful login of `email`.
    pub async fn login(&self, email: &str) {
        let handle = self.start_and_consent(email).await.expect("start");
        handle.wait().await.expect("login");
    }

    /// The refresh token the engine stored for `email`.
    pub fn stored_token(&self, email: &str) -> Option<Secret> {
        let email = AccountEmail::parse(email).expect("email");
        self.credentials.get(&email).expect("readable")
    }

    /// Ends the test: the server saw only reads and no password login.
    pub async fn finish(self) {
        self.fake.assert_read_only();
        self.fake.assert_no_password_login();
        self.fake.shutdown().await;
    }
}

/// A credential store that refuses to write (the keyring is locked, say) and counts the attempts.
#[derive(Debug, Default)]
pub struct FailingStore {
    pub sets: std::sync::atomic::AtomicU32,
}

impl CredentialStore for FailingStore {
    fn kind(&self) -> &'static str {
        "memory"
    }

    fn get(&self, _account: &AccountEmail) -> Result<Option<Secret>, AuthError> {
        Ok(None)
    }

    fn set(&self, _account: &AccountEmail, _refresh_token: &Secret) -> Result<(), AuthError> {
        self.sets.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Err(AuthError::Keyring(
            whosmailing_auth::KeyringProblem::Unavailable,
        ))
    }

    fn delete(&self, _account: &AccountEmail) -> Result<bool, AuthError> {
        Ok(false)
    }
}

/// The wire code of a failed engine call.
pub fn code<T: std::fmt::Debug>(result: &Result<T, EngineError>) -> String {
    match result {
        Err(e) => e.code().to_owned(),
        Ok(v) => panic!("expected an error, got {v:?}"),
    }
}

/// Number of POSTs to `path` the fake received.
pub fn posts(fake: &FakeGmail, path: &str) -> usize {
    fake.http_requests()
        .iter()
        .filter(|r| r.method == "POST" && r.path == path)
        .count()
}

pub fn arc<T>(value: T) -> Arc<T> {
    Arc::new(value)
}

// ---------------------------------------------------------------------------------------------------------------
// The scan rig (step 4)
// ---------------------------------------------------------------------------------------------------------------

/// The decoded name of the scanned mailbox in the fake (English profile).
pub const FAKE_ALL_MAIL: &str = "[Gmail]/All Mail";

/// A fake whose `\All` mailbox holds `exists` generated messages among `uid_next - 1` UIDs.
pub fn scan_config(exists: u32, uid_next: u32, seed: u64) -> FakeConfig {
    FakeConfig::default().account(
        FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
            .with_scan_layout(MessageLayout::new(exists, uid_next).seed(seed)),
    )
}

/// A signed-in scan rig: the fake, an engine and a database that holds the account (what `auth login` leaves).
pub async fn scan_env(exists: u32, uid_next: u32, seed: u64) -> Env {
    scan_env_with(scan_config(exists, uid_next, seed), |_| {}).await
}

pub async fn scan_env_with(config: FakeConfig, tweak: impl FnOnce(&mut EngineConfig)) -> Env {
    let env = env_with(config, tweak).await;
    env.login(EMAIL).await;
    env
}

/// Options for a test: small chunks, millisecond waits, a fixed shuffle.
pub fn opts() -> ScanOptions {
    let mut o = ScanOptions {
        connections: 4,
        chunk_messages: 50,
        seed: Some(7),
        ..ScanOptions::default()
    };
    o.timeouts.reconnect_base = Duration::from_millis(5);
    o.throttle = ThrottlePolicy {
        base: Duration::from_millis(10),
        cap: Duration::from_millis(80),
        give_up_after: 8,
    };
    o
}

/// Runs a scan to its end.
pub async fn scan(env: &Env, opts: ScanOptions) -> Result<ScanReport, EngineError> {
    env.engine
        .start_scan(AccountRef::Id(1), opts)
        .await?
        .wait()
        .await
}

/// The database as a reloaded model (read-only).
pub fn reload(env: &Env) -> Model {
    Store::open_read_only(&env.db)
        .expect("open")
        .load_model()
        .expect("load")
}

/// The name of a pool entry.
fn names_of(model: &Model, row: usize) -> (String, Vec<String>) {
    let c = model.columns();
    let party = model.dict().addresses().get(c.sender()[row]).to_owned();
    let labels = model
        .dict()
        .label_sets()
        .get(c.labels()[row])
        .iter()
        .map(|&id| model.dict().labels().get(id).to_owned())
        .collect();
    (party, labels)
}

/// What the model must hold for a generated message: the flag bits.
pub fn expected_flags(m: &GeneratedMessage) -> u16 {
    let has = |f: &str| m.flags.contains(&f);
    let mut bits = 0;
    if has("\\Seen") {
        bits |= Flags::SEEN;
    }
    if has("\\Answered") {
        bits |= Flags::ANSWERED;
    }
    if has("\\Flagged") {
        bits |= Flags::FLAGGED;
    }
    if has("\\Draft") {
        bits |= Flags::DRAFT;
    }
    if m.is_sent() {
        bits |= Flags::SENT;
    }
    if m.labels.iter().any(|l| l == "\\Important") {
        bits |= Flags::IMPORTANT;
    }
    bits
}

/// Compares the model row by row with the fake's ground truth over `uids` (mailbox 0).
pub fn assert_rows_match(env: &Env, model: &Model, uids: &[u32]) {
    let c = model.columns();
    let index: std::collections::HashMap<u32, usize> = c
        .uid()
        .iter()
        .enumerate()
        .filter(|(i, _)| c.src()[*i] == 0)
        .map(|(i, u)| (*u, i))
        .collect();
    assert_eq!(index.len(), uids.len(), "one row per message, no stranger");
    for &uid in uids {
        let truth = env.fake.message(FAKE_ALL_MAIL, uid).expect("ground truth");
        let row = *index
            .get(&uid)
            .unwrap_or_else(|| panic!("uid {uid} missing"));
        assert_eq!(c.size()[row], truth.size, "size of {uid}");
        assert_eq!(c.gm_msgid()[row], truth.gm_msgid, "msgid of {uid}");
        assert_eq!(u64::from(c.day()[row]), truth.utc_day(), "day of {uid}");
        assert_eq!(
            c.flags()[row] & !Flags::DATE_FROM_HEADER,
            expected_flags(&truth),
            "flags of {uid}"
        );
        let (party, mut labels) = names_of(model, row);
        match &truth.expected_party {
            Some(expected) => assert_eq!(&party, expected, "party of {uid}"),
            None => assert_eq!(c.sender()[row], 0, "unknown party of {uid}"),
        }
        let mut want: Vec<String> = truth
            .labels
            .iter()
            .filter_map(|l| match l.as_str() {
                "\\Inbox" => Some("Inbox".to_owned()),
                other if other.starts_with('\\') => None,
                other => Some(other.to_owned()),
            })
            .collect();
        want.sort();
        labels.sort();
        assert_eq!(labels, want, "labels of {uid}");
    }
}

/// The status of the engine, for polling tests.
pub fn status(env: &Env) -> ScanStatus {
    env.engine.scan_status()
}
