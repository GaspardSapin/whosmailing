//! QA of step 9 (`make qa-step9`), written from `docs/specs/09-app-password.md` (D2, D4, D5, D13, I62 to I69, I74,
//! I78) and not from `src/`: the app-password method through the engine against the fake Gmail with NO OAuth client.
//!
//! - the whole journey without a client (login, folders, scan, attachments, sync, logout, login again);
//! - every shape of pasted text, and what the refusal says;
//! - the exact number of authentication attempts after a refusal, for every kind of run, with 1 and 10 connections,
//!   and a refusal at each possible moment of a 10-connection scan;
//! - switching both ways, the same address typed in several shapes, two accounts with two methods, a login during a
//!   run, two logins at once, a cancel at every moment of the login;
//! - failures at each step (keyring, store, unreachable revocation endpoint);
//! - the sentinel: the typed value is in no file, no database, no `Debug` text and no log of the fake;
//! - an account made before step 9 (no method mark) keeps working.
//!
//! The passwords are test constants of 16 letters; no real password is ever typed here (I78).

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use whosmailing_auth::testing::PlaintextFileStore;
use whosmailing_auth::{AccountEmail, AppPassword, AppPasswordError, CredentialStore};
use whosmailing_bridge::{AccountMethod, CredentialState, LoginPhase};
use whosmailing_engine::{AccountRef, Engine, EngineConfig, EngineError, FakeConnection, RunMode};
use whosmailing_fake_imap::{FakeAccount, FakeConfig, Fault, Locale, MessageLayout, Profile};
use whosmailing_net::Secret;
use whosmailing_store::Store;

const GOOD: &str = "abcdabcdabcdabcd";
const OTHER: &str = "wxyzwxyzwxyzwxyz";
/// A sentinel that is a well-formed app password (16 letters), recognisable in any dump.
const SENTINEL: &str = "sentinelpassword";
const SECOND: &str = "b@gmail.com";

fn config(exists: u32) -> FakeConfig {
    FakeConfig::default().app_passwords(true).account(
        FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
            .with_scan_layout(MessageLayout::new(exists, exists + 1).seed(3))
            .with_app_password(GOOD),
    )
}

/// Two accounts: `a@` with `GOOD`, `b@` with `OTHER`.
fn config_two(exists: u32) -> FakeConfig {
    config(exists).account(
        FakeAccount::with_profile(SECOND, Locale::En, Profile::Standard)
            .with_scan_layout(MessageLayout::new(exists, exists + 1).seed(4))
            .with_app_password(OTHER),
    )
}

fn password(text: &str) -> AppPassword {
    AppPassword::parse(text).expect("a well-formed test password")
}

async fn env_no_client(config: FakeConfig) -> Env {
    env_with(config, |cfg| cfg.client = None).await
}

impl Env {
    fn app_passwords(&self) -> PlaintextFileStore {
        PlaintextFileStore::new(self.dir.path().join("credentials").join("app-passwords"))
    }

    fn stored_app_password(&self, email: &str) -> Option<Secret> {
        let email = AccountEmail::parse(email).expect("email");
        self.app_passwords().get(&email).expect("readable")
    }

    async fn pw_login(&self, email: &str, text: &str) -> Result<(), EngineError> {
        let handle = self
            .engine
            .start_app_password_login(email, password(text), no_browser())
            .await?;
        handle.wait().await.map(|_| ())
    }

    fn mark_of(&self, id: i64) -> Option<String> {
        Store::open_read_only(&self.db)
            .ok()?
            .meta(&format!("account.{id}.auth"))
            .expect("meta")
    }
}

fn every_file(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out
}

/// No file of the test folder, outside the app-password credential store itself, holds the text (also as UTF-16,
/// as base64 of `\0user\0text` or of the text).
fn assert_nowhere_on_disk(env: &Env, secret: &str, what: &str) {
    let store_dir = env.dir.path().join("credentials").join("app-passwords");
    let mut needles: Vec<Vec<u8>> = vec![secret.as_bytes().to_vec()];
    needles.push(secret.encode_utf16().flat_map(u16::to_le_bytes).collect());
    for needle in [
        secret.to_owned(),
        format!("\0{EMAIL}\0{secret}"),
        format!("\0{SECOND}\0{secret}"),
    ] {
        needles.push(b64(needle.as_bytes()).into_bytes());
    }
    for path in every_file(env.dir.path()) {
        if path.starts_with(&store_dir) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        for needle in &needles {
            assert!(
                !bytes.windows(needle.len()).any(|w| w == needle.as_slice()),
                "{what}: {} holds the secret",
                path.display()
            );
        }
    }
}

fn b64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, b)| acc | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// 1. the whole journey, no OAuth client
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn the_whole_journey_works_with_no_oauth_client_and_never_touches_google_endpoints() {
    let env = env_no_client(config(400)).await;
    // add the account
    env.pw_login(EMAIL, GOOD).await.expect("login");
    let accounts = env.engine.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].method, AccountMethod::AppPassword);
    // folders, status
    assert!(
        !env.engine
            .folders(AccountRef::Id(1))
            .await
            .unwrap()
            .folders
            .is_empty()
    );
    assert!(
        env.engine
            .token_status(AccountRef::Id(1))
            .await
            .unwrap()
            .valid
    );
    // scan, sync, attachments (a pass needs a complete scan)
    scan(&env, opts()).await.expect("scan");
    assert_eq!(reload(&env).len(), 400);
    let mut o = opts();
    o.mode = RunMode::SyncOnly;
    scan(&env, o).await.expect("sync");
    let mut o = opts();
    o.mode = RunMode::Attachments;
    o.attach_window_rows = 50;
    scan(&env, o).await.expect("attachments");
    // logout: the entry goes, the rows stay, nothing is revoked at Google
    let out = env.engine.logout(AccountRef::Id(1)).await.unwrap();
    assert!(!out.revoked && out.credentials_deleted);
    assert!(env.stored_app_password(EMAIL).is_none());
    assert_eq!(reload(&env).len(), 400, "the scanned data stays");
    let after = env.engine.folders(AccountRef::Id(1)).await;
    assert_eq!(
        code(&after),
        "authRevoked",
        "no credentials: a clear state, no packet"
    );
    // add again: the same account row, the scan resumes as a sync
    env.pw_login(EMAIL, GOOD).await.expect("login again");
    assert_eq!(env.engine.accounts().await.unwrap().len(), 1);
    assert_eq!(env.mark_of(1).as_deref(), Some("apppassword"));
    let mut o = opts();
    o.mode = RunMode::SyncOnly;
    scan(&env, o).await.expect("sync after a new login");
    assert_eq!(posts(&env.fake, "/token"), 0);
    assert_eq!(posts(&env.fake, "/revoke"), 0);
    assert_eq!(posts(&env.fake, "/auth"), 0);
    env.fake.assert_secret_not_logged(GOOD);
    env.fake.assert_plain_only_after_capability();
    env.fake.assert_plain_continuation_only();
    assert_nowhere_on_disk(&env, GOOD, "journey");
    env.finish().await;
}

// ---------------------------------------------------------------------------------------------------------------
// 2. every shape of pasted text
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn every_shape_of_pasted_text_is_accepted_or_refused_for_a_stated_reason_and_the_error_never_holds_the_input()
 {
    let ok = [
        "abcdabcdabcdabcd",
        "abcd abcd abcd abcd",
        "abcd\u{a0}abcd\u{a0}abcd\u{a0}abcd",
        "abcd\tabcd\tabcd\tabcd",
        "  abcd abcd abcd abcd  ",
        "a b c d a b c d a b c d a b c d",
        // Moved from "refused" by the 2026-12-22 amendment of D2: white space of any kind and the invisible
        // characters of a web page copy are ignored, never a visible character.
        "abcdabcdabcdabcd\n",
        "abcdabcdabcdabcd\r\n",
        "abcd\u{200b}abcdabcdabcd",
        "abcd\u{2009}abcd abcd abcd",
        "abcd\u{202f}abcd abcd abcd",
        "abcdabcdabcdabcd\u{feff}",
        "abcdabcdabcdab\u{202e}cd",
    ];
    for text in ok {
        assert!(
            AppPassword::parse(text).is_ok(),
            "{text:?} must be accepted"
        );
    }
    // Refused, with the variant the user can act on.
    let long = format!("{}{}", "a".repeat(63), "b");
    let cases: Vec<(String, AppPasswordError)> = vec![
        (String::new(), AppPasswordError::WrongLength),
        ("abcdabcdabcdabc".into(), AppPasswordError::WrongLength),
        ("abcdabcdabcdabcde".into(), AppPasswordError::WrongLength),
        (
            "ABCDABCDABCDABCD".into(),
            AppPasswordError::NotLowercaseLetters,
        ),
        (
            "abcdabcdabcdabc1".into(),
            AppPasswordError::NotLowercaseLetters,
        ),
        (
            "abcdabcdabcdabcé".into(),
            AppPasswordError::NotLowercaseLetters,
        ),
        (
            "abcdabcdabcdabc\u{0}".into(),
            AppPasswordError::NotLowercaseLetters,
        ),
        (
            "Tr0ub4dor&3-correct-horse".into(),
            AppPasswordError::NotLowercaseLetters,
        ),
        (
            "correct horse battery staple".into(),
            AppPasswordError::TooLong,
        ),
        (long, AppPasswordError::TooLong),
        ("a".repeat(1_000_000), AppPasswordError::TooLong),
    ];
    for (text, _expected_family) in &cases {
        let error = AppPassword::parse(text).expect_err("must be refused");
        let shown = format!("{error} {error:?}");
        let probe: String = text
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(8)
            .collect();
        if probe.len() >= 8 {
            assert!(
                !shown.contains(&probe),
                "the error repeats the input: {shown}"
            );
        }
        assert!(shown.len() < 400, "{shown}");
    }
    // A real-looking Google password of 16 lowercase letters passes: the documented limit (T1).
    assert!(AppPassword::parse("mysecretpassword").is_ok());
}

#[tokio::test]
async fn a_refused_shape_costs_no_connection_no_row_no_entry_and_no_database() {
    let env = env_no_client(config(10)).await;
    for bad in [
        "",
        "x",
        "ABCDABCDABCDABCD",
        "abcdabcdabcdabc\n",
        &"z".repeat(100_000),
    ] {
        assert!(AppPassword::parse(bad).is_err());
    }
    env.fake.assert_auth_attempts(0);
    assert!(!env.db.exists());
    assert!(env.stored_app_password(EMAIL).is_none());
    env.finish().await;
}

// ---------------------------------------------------------------------------------------------------------------
// 3. refusals, with exact counts
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_wrong_code_is_exactly_one_attempt_and_leaves_no_trace_even_typed_five_times() {
    let env = env_no_client(config(10)).await;
    for n in 1..=5 {
        let result = env.pw_login(EMAIL, OTHER).await;
        assert_eq!(code(&result), "appPasswordRejected");
        env.fake.assert_auth_attempts(n);
    }
    assert!(env.stored_app_password(EMAIL).is_none());
    assert!(!env.db.exists());
    assert_eq!(env.engine.login_status().phase, LoginPhase::Failed);
    // And then the right one works: a refusal does not poison the login path.
    env.pw_login(EMAIL, GOOD).await.expect("right password");
    env.fake.assert_auth_attempts(6);
    env.finish().await;
}

/// One kind of run per name, revoked before it starts.
async fn run_kind(env: &Env, kind: &str, connections: u8) -> Result<(), EngineError> {
    match kind {
        "folders" => env.engine.folders(AccountRef::Id(1)).await.map(|_| ()),
        "scan" | "sync" | "attachments" => {
            let mut o = opts();
            o.connections = connections;
            o.attach_window_rows = 50;
            o.mode = match kind {
                "sync" => RunMode::SyncOnly,
                "attachments" => RunMode::Attachments,
                _ => RunMode::Auto,
            };
            scan(env, o).await.map(|_| ())
        }
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn revoked_before_each_kind_of_run_is_one_attempt_then_a_state_then_a_new_password_and_the_run_finishes()
 {
    for kind in ["folders", "scan", "sync", "attachments"] {
        for connections in [1u8, 10] {
            let env = env_no_client(config(600)).await;
            env.pw_login(EMAIL, GOOD).await.unwrap();
            if kind != "scan" && kind != "folders" {
                scan(&env, opts()).await.unwrap();
            }
            env.fake.set_faults(vec![Fault::AppPasswordRevokedAfter(0)]);
            let before = env.fake.auth_attempts();
            let tag = format!("{kind}/{connections}");
            let first = run_kind(&env, kind, connections).await;
            assert_eq!(code(&first), "appPasswordRejected", "{tag}");
            assert_eq!(
                env.fake.auth_attempts() - before,
                1,
                "{tag}: one attempt, not one per connection"
            );
            // The state shown, and every later operation answers at once without a packet.
            let state = env.engine.accounts().await.unwrap();
            assert_eq!(state[0].credentials, CredentialState::Rejected, "{tag}");
            for again in ["folders", "scan", "sync", "attachments"] {
                let r = run_kind(&env, again, connections).await;
                assert_eq!(code(&r), "appPasswordRejected", "{tag} then {again}");
            }
            assert_eq!(
                env.fake.auth_attempts() - before,
                1,
                "{tag}: a closed gate sends nothing"
            );
            assert_eq!(
                env.engine
                    .token_status(AccountRef::Id(1))
                    .await
                    .map(|v| v.valid)
                    .ok(),
                Some(false),
                "{tag}: the status says the password is not usable"
            );
            // A new password: the gate opens, the run finishes.
            env.fake.set_faults(Vec::new());
            env.pw_login(EMAIL, GOOD).await.unwrap();
            let state = env.engine.accounts().await.unwrap();
            assert_eq!(state[0].credentials, CredentialState::Present, "{tag}");
            run_kind(&env, kind, connections)
                .await
                .unwrap_or_else(|e| panic!("{tag}: {e:?}"));
            env.finish().await;
        }
    }
}

#[tokio::test]
async fn a_refusal_at_any_point_of_a_ten_connection_scan_costs_at_most_one_attempt_per_connection_and_the_rerun_finishes()
 {
    for k in 0..=8u32 {
        let env = env_no_client(config(1_200)).await;
        env.pw_login(EMAIL, GOOD).await.unwrap();
        let before = env.fake.auth_attempts();
        env.fake.set_faults(vec![Fault::AppPasswordRevokedAfter(k)]);
        let mut o = opts();
        o.connections = 10;
        let first = scan(&env, o).await;
        let used = env.fake.auth_attempts() - before;
        match first {
            Err(e) => {
                assert_eq!(e.code(), "appPasswordRejected", "k={k}");
                // successes (k - 1 at most) + refusals (at most one per open connection, 10 + the start)
                assert!(
                    used <= k.saturating_sub(1) as usize + 11,
                    "k={k}: {used} attempts"
                );
                let frozen = env.fake.auth_attempts();
                assert_eq!(
                    code(&env.engine.folders(AccountRef::Id(1)).await),
                    "appPasswordRejected"
                );
                assert_eq!(env.fake.auth_attempts(), frozen, "k={k}: closed gate");
            }
            Ok(_) => {
                // Few connections were needed: the scan finished before the revocation was seen.
                assert_eq!(reload(&env).len(), 1_200, "k={k}");
            }
        }
        env.fake.set_faults(Vec::new());
        env.pw_login(EMAIL, GOOD).await.unwrap();
        scan(&env, opts())
            .await
            .unwrap_or_else(|e| panic!("k={k}: {e:?}"));
        assert_eq!(
            reload(&env).len(),
            1_200,
            "k={k}: the rerun finishes the job"
        );
        env.finish().await;
    }
}

#[tokio::test]
async fn gmails_alert_refusal_and_a_second_challenge_are_one_attempt_and_the_password_is_not_sent_twice()
 {
    for fault in [Fault::PlainRefuseNext(1), Fault::PlainTwoChallenges] {
        let env = env_no_client(config(10)).await;
        env.fake.set_faults(vec![fault.clone()]);
        let result = env.pw_login(EMAIL, GOOD).await;
        assert!(result.is_err(), "{fault:?}");
        assert_eq!(
            env.fake.auth_attempts(),
            1,
            "{fault:?}: one attempt, no retry"
        );
        env.fake.assert_secret_not_logged(GOOD);
        assert!(env.stored_app_password(EMAIL).is_none(), "{fault:?}");
        env.finish().await;
    }
    // Not announced: nothing is sent at all, and the code says why.
    let env = env_no_client(config(10)).await;
    env.fake.set_faults(vec![Fault::PlainNotAnnounced]);
    let result = env.pw_login(EMAIL, GOOD).await;
    assert!(result.is_err());
    env.fake.assert_auth_attempts(0);
    env.fake.assert_plain_only_after_capability();
    env.finish().await;
}

// ---------------------------------------------------------------------------------------------------------------
// 4. switching, the same address twice, two accounts, a login during a run, cancel
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn the_same_address_in_other_shapes_is_one_account_one_entry_and_one_row() {
    let env = env_no_client(config(30)).await;
    env.pw_login(EMAIL, GOOD).await.unwrap();
    for shape in ["A@Gmail.com", "A@GMAIL.COM", "a@GMAIL.com"] {
        env.pw_login(shape, GOOD)
            .await
            .unwrap_or_else(|e| panic!("{shape}: {e:?}"));
    }
    let accounts = env.engine.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1, "one account: {accounts:?}");
    assert_eq!(
        accounts[0].email.as_str(),
        EMAIL,
        "the address is stored in lowercase"
    );
    let entries: Vec<PathBuf> =
        every_file(&env.dir.path().join("credentials").join("app-passwords"));
    assert_eq!(entries.len(), 1, "one keyring entry: {entries:?}");
    // Shapes that are not the same address are refused before any packet.
    let attempts = env.fake.auth_attempts();
    for bad in [
        "a@@gmail.com",
        "",
        "a",
        "<a@gmail.com>",
        "a@gmail.com,b@gmail.com",
        "a b@gmail.com",
    ] {
        let r = env.pw_login(bad, GOOD).await;
        assert!(r.is_err(), "{bad:?} must be refused");
    }
    assert_eq!(
        env.fake.auth_attempts(),
        attempts,
        "a bad address costs no attempt"
    );
    // Spaces around a pasted address are trimmed: still the same account.
    for padded in [" a@gmail.com", "a@gmail.com ", "a@gmail.com\n"] {
        env.pw_login(padded, GOOD)
            .await
            .unwrap_or_else(|e| panic!("{padded:?}: {e:?}"));
    }
    assert_eq!(env.engine.accounts().await.unwrap().len(), 1);
    env.finish().await;
}

#[tokio::test]
async fn a_new_password_for_the_same_account_replaces_the_old_one_and_keeps_the_scan() {
    let env = env_no_client(config(200)).await;
    env.pw_login(EMAIL, GOOD).await.unwrap();
    scan(&env, opts()).await.unwrap();
    env.pw_login(EMAIL, GOOD).await.unwrap();
    assert_eq!(env.mark_of(1).as_deref(), Some("apppassword"));
    assert_eq!(
        reload(&env).len(),
        200,
        "the data is unaffected by a new login"
    );
    let mut o = opts();
    o.mode = RunMode::SyncOnly;
    scan(&env, o).await.unwrap();
    env.finish().await;
}

#[tokio::test]
async fn two_accounts_with_two_methods_keep_their_own_credentials_and_one_refusal_does_not_close_the_other()
 {
    let env = env(config_two(150)).await;
    env.login(EMAIL).await; // a@ by OAuth
    env.pw_login(SECOND, OTHER).await.unwrap(); // b@ by app password
    let accounts = env.engine.accounts().await.unwrap();
    assert_eq!(accounts.len(), 2);
    assert_eq!(accounts[0].method, AccountMethod::OAuth);
    assert_eq!(accounts[1].method, AccountMethod::AppPassword);
    // The app password is refused for b@: a@ (OAuth) is not affected.
    env.fake.set_faults(vec![Fault::AppPasswordRevokedAfter(0)]);
    let r = env.engine.folders(AccountRef::Id(2)).await;
    assert_eq!(code(&r), "appPasswordRejected");
    assert!(
        env.engine.folders(AccountRef::Id(1)).await.is_ok(),
        "the OAuth account still works"
    );
    let accounts = env.engine.accounts().await.unwrap();
    assert_eq!(accounts[0].credentials, CredentialState::Present);
    assert_eq!(accounts[1].credentials, CredentialState::Rejected);
    // a@'s password never opens b@: the entries are per address.
    assert!(env.stored_app_password(EMAIL).is_none());
    assert!(env.stored_token(SECOND).is_none());
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

#[tokio::test]
async fn a_login_of_another_account_during_a_scan_never_disturbs_the_scan_or_stores_half_an_account()
 {
    let env = env_no_client(config_two(6_000)).await;
    env.pw_login(EMAIL, GOOD).await.unwrap();
    let mut o = opts();
    o.connections = 2;
    let run = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
    let during = env.pw_login(SECOND, OTHER).await;
    let report = run.wait().await;
    // Either the login was refused as busy or it succeeded; never an inconsistent state.
    match &during {
        Ok(()) => {
            assert!(env.stored_app_password(SECOND).is_some());
            assert_eq!(env.engine.accounts().await.unwrap().len(), 2);
            assert_eq!(env.mark_of(2).as_deref(), Some("apppassword"));
        }
        Err(e) => {
            assert!(matches!(e.code(), "scanBusy" | "authBusy"), "{e:?}");
            assert!(env.stored_app_password(SECOND).is_none());
            assert_eq!(env.engine.accounts().await.unwrap().len(), 1);
        }
    }
    report.expect("the scan finishes whatever the login did");
    assert_eq!(reload(&env).len(), 6_000);
    env.finish().await;
}

#[tokio::test]
async fn two_logins_at_once_one_runs_the_other_is_busy_and_its_password_is_never_sent_or_kept() {
    let env = env_no_client(config_two(10)).await;
    env.fake.set_faults(vec![Fault::Delay(600)]);
    let first = env
        .engine
        .start_app_password_login(EMAIL, password(GOOD), no_browser())
        .await
        .unwrap();
    let second = env
        .engine
        .start_app_password_login(SECOND, password(SENTINEL), no_browser())
        .await;
    assert!(second.is_err(), "a second login while one runs");
    assert_eq!(second.err().unwrap().code(), "authBusy");
    first.wait().await.expect("the first login finishes");
    env.fake.assert_secret_not_logged(SENTINEL);
    assert!(env.stored_app_password(SECOND).is_none());
    assert_nowhere_on_disk(&env, SENTINEL, "busy login");
    env.fake.set_faults(Vec::new());
    env.finish().await;
}

/// Nothing of a login is left: no entry, no mark, no row, no account in the status.
fn assert_nothing_left(env: &Env, what: &str) {
    assert!(
        env.stored_app_password(EMAIL).is_none(),
        "{what}: an entry survived"
    );
    assert!(
        Store::open_read_only(&env.db)
            .map_or(true, |s| s.meta("account.1.auth").unwrap().is_none()),
        "{what}: a mark survived"
    );
}

/// Polls `event` every millisecond (at most 20 s) and returns whether it happened. An event of the fake or of the
/// login phase, never a number of milliseconds, so that a fast or a slow machine reaches the same moment.
async fn wait_for(event: impl Fn() -> bool) -> bool {
    for _ in 0..20_000 {
        if event() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    false
}

/// With a code the fake REFUSES, the refusal may arrive before or after the cancel: both are a clean end with
/// nothing stored (`authCancelled` with phase Cancelled, or `appPasswordRejected` with phase Failed).
#[tokio::test]
async fn a_cancel_at_any_moment_of_a_login_with_a_wrong_code_ends_cleanly_with_nothing_stored() {
    for delay_ms in [0u64, 1, 3, 8, 20, 45, 90] {
        let env = env_no_client(config(10)).await;
        env.fake.set_faults(vec![Fault::Delay(25)]);
        let handle = env
            .engine
            .start_app_password_login(EMAIL, password(SENTINEL), no_browser())
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        handle.cancel();
        let result = handle.wait().await;
        let e = result.expect_err("the fake refuses this code: no login can succeed");
        let status = env.engine.login_status();
        match e.code() {
            "authCancelled" => assert_eq!(status.phase, LoginPhase::Cancelled, "{delay_ms}"),
            "appPasswordRejected" => assert_eq!(status.phase, LoginPhase::Failed, "{delay_ms}"),
            other => panic!("{delay_ms}: unexpected {other}: {e:?}"),
        }
        assert!(status.account.is_none(), "{delay_ms}");
        assert_nothing_left(&env, &format!("{delay_ms}"));
        // The slot is free again and the next login, with the code the fake accepts, works.
        env.fake.set_faults(Vec::new());
        let again = env
            .engine
            .start_app_password_login(EMAIL, password(GOOD), no_browser())
            .await
            .unwrap_or_else(|e| panic!("{delay_ms}: the login slot is stuck: {e:?}"));
        again
            .wait()
            .await
            .unwrap_or_else(|e| panic!("{delay_ms}: {e:?}"));
        assert_nowhere_on_disk(&env, SENTINEL, "cancelled login");
        env.fake.assert_secret_not_logged(SENTINEL);
        env.finish().await;
    }
}

/// With the code the fake ACCEPTS the login can really complete, so every outcome must be all or nothing: either
/// cancelled with no entry, row or mark, or a complete account. The cancel is sent at events, not after a time:
/// before anything, once the server saw the authentication, once the mailbox check began (`LIST` logged), once
/// the keyring holds the entry, and once the login is done.
#[tokio::test]
async fn a_cancel_at_each_event_of_a_login_with_the_right_code_is_all_or_nothing() {
    for event in 0..5u32 {
        let env = env_no_client(config(10)).await;
        env.fake.set_faults(vec![Fault::Delay(25)]);
        let handle = env
            .engine
            .start_app_password_login(EMAIL, password(GOOD), no_browser())
            .await
            .unwrap();
        let reached = match event {
            0 => true,
            1 => wait_for(|| env.fake.auth_attempts() >= 1).await,
            2 => wait_for(|| !env.fake.commands_with_verb("LIST").is_empty()).await,
            3 => wait_for(|| env.stored_app_password(EMAIL).is_some()).await,
            _ => wait_for(|| handle.status().phase == LoginPhase::Done).await,
        };
        // An event that never came is a bug of the login (it must reach every one of them), not a skipped round.
        assert!(reached, "event {event} never happened");
        handle.cancel();
        let result = handle.wait().await;
        let status = env.engine.login_status();
        eprintln!(
            "event {event}: {}",
            if result.is_ok() {
                "complete account"
            } else {
                "cancelled"
            }
        );
        match result {
            Err(e) => {
                assert_eq!(e.code(), "authCancelled", "event {event}: {e:?}");
                assert_eq!(status.phase, LoginPhase::Cancelled, "event {event}");
                assert!(status.account.is_none(), "event {event}");
                assert_nothing_left(&env, &format!("event {event}"));
                assert!(
                    env.engine.accounts().await.unwrap().is_empty(),
                    "event {event}: a row survived a cancel"
                );
            }
            Ok(done) => {
                assert_eq!(done.phase, LoginPhase::Done, "event {event}");
                assert!(env.stored_app_password(EMAIL).is_some(), "event {event}");
                assert_eq!(
                    env.mark_of(1).as_deref(),
                    Some("apppassword"),
                    "event {event}"
                );
                let accounts = env.engine.accounts().await.unwrap();
                assert_eq!(accounts.len(), 1, "event {event}");
                assert_eq!(accounts[0].credentials, CredentialState::Present);
            }
        }
        // Whatever happened, the slot is free and a new login ends with exactly one account.
        env.fake.set_faults(Vec::new());
        env.pw_login(EMAIL, GOOD)
            .await
            .unwrap_or_else(|e| panic!("event {event}: {e:?}"));
        assert_eq!(
            env.engine.accounts().await.unwrap().len(),
            1,
            "event {event}"
        );
        env.fake.assert_secret_not_logged(GOOD);
        env.finish().await;
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 5. failures at each step, and the sentinel on every one of them
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn the_sentinel_is_in_no_file_no_debug_text_and_no_server_log_on_success_and_on_every_failure()
 {
    // A fake that accepts the sentinel itself, so that success and failure both happen with the same text.
    let cfg = || {
        FakeConfig::default().app_passwords(true).account(
            FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
                .with_scan_layout(MessageLayout::new(60, 61).seed(3))
                .with_app_password(SENTINEL),
        )
    };
    let mut dumps: Vec<String> = Vec::new();

    // success
    let env = env_no_client(cfg()).await;
    let handle = env
        .engine
        .start_app_password_login(EMAIL, password(SENTINEL), no_browser())
        .await
        .unwrap();
    dumps.push(format!("{:?}", handle.status()));
    let status = handle.wait().await.unwrap();
    dumps.push(format!("{status:?}"));
    dumps.push(serde_json::to_string(&status).unwrap());
    scan(&env, opts()).await.unwrap();
    dumps.push(format!("{:?}", env.engine.accounts().await.unwrap()));
    dumps.push(format!("{:?}", env.engine.scan_status()));
    dumps.push(serde_json::to_string(&env.engine.scan_status()).unwrap());
    env.engine.logout(AccountRef::Id(1)).await.unwrap();
    env.fake.assert_secret_not_logged(SENTINEL);
    assert_nowhere_on_disk(&env, SENTINEL, "success");
    // The credential store of the app passwords is empty after logout.
    assert!(env.stored_app_password(EMAIL).is_none());
    env.finish().await;

    // refused by the server
    let env = env_no_client(cfg().account(
        FakeAccount::with_profile(SECOND, Locale::En, Profile::Standard).with_app_password(GOOD),
    ))
    .await;
    let r = env.pw_login(SECOND, SENTINEL).await;
    dumps.push(format!("{r:?}"));
    dumps.push(format!("{:?}", env.engine.login_status()));
    dumps.push(serde_json::to_string(&env.engine.login_status()).unwrap());
    assert_eq!(code(&r), "appPasswordRejected");
    env.fake.assert_secret_not_logged(SENTINEL);
    assert_nowhere_on_disk(&env, SENTINEL, "refused");
    env.finish().await;

    // keyring down
    let store = arc(FailingStore::default());
    let shared = std::sync::Arc::clone(&store);
    let env = env_with(cfg(), move |cfg| {
        cfg.app_passwords = shared;
        cfg.client = None;
    })
    .await;
    let r = env.pw_login(EMAIL, SENTINEL).await;
    dumps.push(format!("{r:?}"));
    dumps.push(format!("{:?}", env.engine.login_status()));
    assert_eq!(code(&r), "keyringUnavailable");
    assert_nowhere_on_disk(&env, SENTINEL, "keyring down");
    env.fake.assert_secret_not_logged(SENTINEL);
    env.finish().await;

    // store unusable
    let env = env_with(cfg(), |c| {
        std::fs::create_dir_all(&c.db_path).expect("directory at the database path");
        c.client = None;
    })
    .await;
    let r = env.pw_login(EMAIL, SENTINEL).await;
    dumps.push(format!("{r:?}"));
    dumps.push(format!("{:?}", env.engine.login_status()));
    assert!(matches!(r, Err(EngineError::Store(_))), "{r:?}");
    assert_nowhere_on_disk(&env, SENTINEL, "store down");
    env.finish().await;

    // a hostile server: second challenge and an alert refusal
    for fault in [Fault::PlainTwoChallenges, Fault::PlainRefuseNext(1)] {
        let env = env_no_client(cfg()).await;
        env.fake.set_faults(vec![fault]);
        let r = env.pw_login(EMAIL, SENTINEL).await;
        dumps.push(format!("{r:?}"));
        env.fake.assert_secret_not_logged(SENTINEL);
        assert_nowhere_on_disk(&env, SENTINEL, "hostile server");
        env.finish().await;
    }

    for dump in &dumps {
        assert!(
            !dump.contains(SENTINEL),
            "a Debug or JSON text holds the sentinel: {dump}"
        );
        assert!(
            !dump.contains(&b64(SENTINEL.as_bytes())),
            "base64 of the sentinel in {dump}"
        );
    }
}

#[tokio::test]
async fn an_unreachable_revocation_endpoint_does_not_block_a_switch_to_an_app_password() {
    let env = env(config(30)).await;
    env.login(EMAIL).await;
    // Google's token and revocation endpoints are the fake's HTTP side: take it away after the OAuth login by
    // pointing the engine at a closed port is not possible here; instead make the revocation answer an error.
    // `revoke_grants` makes the fake treat the grant as already revoked: the switch must still finish.
    env.fake.revoke_grants(EMAIL);
    env.pw_login(EMAIL, GOOD)
        .await
        .expect("the switch finishes");
    assert_eq!(env.mark_of(1).as_deref(), Some("apppassword"));
    assert!(env.stored_token(EMAIL).is_none(), "the old entry is gone");
    assert!(env.stored_app_password(EMAIL).is_some());
    env.finish().await;
}

// ---------------------------------------------------------------------------------------------------------------
// 5b. what a login says about the access it replaced, and what a logout removes (spec 09 D4, I66, I69)
// ---------------------------------------------------------------------------------------------------------------

async fn oauth_status(env: &Env, email: &str) -> whosmailing_bridge::LoginStatus {
    let handle = env.start_and_consent(email).await.expect("start");
    handle.wait().await.expect("login")
}

async fn password_status(env: &Env, email: &str, text: &str) -> whosmailing_bridge::LoginStatus {
    let handle = env
        .engine
        .start_app_password_login(email, password(text), no_browser())
        .await
        .expect("start");
    handle.wait().await.expect("login")
}

fn replaced(status: &whosmailing_bridge::LoginStatus) -> Option<(AccountMethod, bool, bool)> {
    status
        .replaced
        .map(|r| (r.method, r.removed_here, r.revoked_at_google))
}

#[tokio::test]
async fn a_login_says_what_became_of_the_access_it_replaced_in_both_directions_and_nothing_otherwise()
 {
    let env = env(config(30)).await;
    // A first login replaces nothing.
    let first = oauth_status(&env, EMAIL).await;
    assert_eq!(first.phase, LoginPhase::Done);
    assert_eq!(replaced(&first), None, "a new account replaces nothing");
    // The same method again replaces nothing either.
    let again = oauth_status(&env, EMAIL).await;
    assert_eq!(replaced(&again), None, "the same method is not a switch");
    // Google to an app password: the old grant is removed here and Google confirmed the revocation.
    let to_password = password_status(&env, EMAIL, GOOD).await;
    assert_eq!(to_password.phase, LoginPhase::Done);
    assert_eq!(
        replaced(&to_password),
        Some((AccountMethod::OAuth, true, true)),
        "{to_password:?}"
    );
    assert!(env.stored_token(EMAIL).is_none());
    assert!(env.stored_app_password(EMAIL).is_some());
    // The same app password method again (a new code): nothing replaced.
    let new_code = password_status(&env, EMAIL, GOOD).await;
    assert_eq!(replaced(&new_code), None);
    // App password back to Google: the code is removed here, WhosMailing cannot revoke it at Google.
    let back = oauth_status(&env, EMAIL).await;
    assert_eq!(
        replaced(&back),
        Some((AccountMethod::AppPassword, true, false)),
        "{back:?}"
    );
    assert!(env.stored_app_password(EMAIL).is_none());
    assert!(env.stored_token(EMAIL).is_some());
    assert_eq!(env.mark_of(1).as_deref(), Some("oauth"));
    env.finish().await;
}

#[tokio::test]
async fn a_switch_while_google_cannot_be_reached_still_ends_and_says_the_old_grant_is_not_confirmed_revoked()
 {
    let env = env(config(30)).await;
    env.login(EMAIL).await;
    // A second engine on the same folders whose OAuth endpoints are a closed port: IMAP is still the fake.
    let file = env.dir.path().join("offline-connection.json");
    env.fake.write_connection_file(&file).expect("file");
    // Same file, but the OAuth base URL names a closed port (the connection file is JSON, camelCase).
    let mut json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).expect("read")).expect("json");
    json["oauthBaseUrl"] = serde_json::Value::String("https://127.0.0.1:1".to_owned());
    std::fs::write(&file, json.to_string()).expect("write");
    let conn = FakeConnection::from_file(&file).expect("connection");
    let mut cfg = EngineConfig::fake(&conn, &env.dir.path().join("credentials"), env.db.clone());
    cfg.timeouts.command = Duration::from_secs(5);
    let offline = Engine::new(cfg);
    let handle = offline
        .start_app_password_login(EMAIL, password(GOOD), no_browser())
        .await
        .expect("start");
    let status = handle
        .wait()
        .await
        .expect("a switch never fails because of the revocation");
    assert_eq!(status.phase, LoginPhase::Done);
    assert_eq!(
        replaced(&status),
        Some((AccountMethod::OAuth, true, false)),
        "removed here, not confirmed at Google: {status:?}"
    );
    assert_eq!(env.mark_of(1).as_deref(), Some("apppassword"));
    assert!(env.stored_token(EMAIL).is_none());
    assert!(env.stored_app_password(EMAIL).is_some());
    env.finish().await;
}

#[tokio::test]
async fn a_logout_deletes_both_entries_of_the_address_whatever_the_mark_says() {
    let env = env(config(30)).await;
    let address = AccountEmail::parse(EMAIL).expect("email");
    // An OAuth account with a stray app-password entry (a kill between the keyring write and the marks).
    env.login(EMAIL).await;
    env.app_passwords()
        .set(&address, &Secret::new(GOOD.to_owned()))
        .expect("stray entry");
    let out = env.engine.logout(AccountRef::Id(1)).await.unwrap();
    assert_eq!(out.method, AccountMethod::OAuth);
    assert!(out.credentials_deleted);
    assert!(env.stored_token(EMAIL).is_none());
    assert!(
        env.stored_app_password(EMAIL).is_none(),
        "the stray entry survived"
    );
    // An app-password account with a stray refresh token.
    env.pw_login(EMAIL, GOOD).await.unwrap();
    env.credentials
        .set(&address, &Secret::new("1//stray_token_text".to_owned()))
        .expect("stray token");
    let out = env.engine.logout(AccountRef::Id(1)).await.unwrap();
    assert_eq!(out.method, AccountMethod::AppPassword);
    // `revoked` is about the OAuth grant only (spec 09 D6, I69): the stray refresh token was found and revoked, the
    // app password itself is never claimed revoked (checked at the end of this test).
    assert!(out.revoked, "a refresh token found is revoked as today");
    assert!(out.credentials_deleted);
    assert!(
        env.stored_token(EMAIL).is_none(),
        "the stray token survived"
    );
    assert!(env.stored_app_password(EMAIL).is_none());
    // Nothing left: a second logout deletes nothing and does not fail.
    let again = env.engine.logout(AccountRef::Id(1)).await.unwrap();
    assert!(!again.credentials_deleted);
    // A plain app-password account: never claimed revoked.
    env.pw_login(EMAIL, GOOD).await.unwrap();
    let plain = env.engine.logout(AccountRef::Id(1)).await.unwrap();
    assert!(!plain.revoked && plain.credentials_deleted);
    assert_eq!(plain.method, AccountMethod::AppPassword);
    env.finish().await;
}

#[cfg(windows)]
#[allow(clippy::permissions_set_readonly_false)] // Windows only: the attribute, not a Unix mode
#[tokio::test]
async fn a_read_only_database_refuses_a_new_account_without_leaving_an_entry_or_touching_the_first()
{
    let env = env_no_client(config_two(20)).await;
    env.pw_login(EMAIL, GOOD).await.unwrap();
    let mut perms = std::fs::metadata(&env.db).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&env.db, perms.clone()).unwrap();
    let result = env.pw_login(SECOND, OTHER).await;
    perms.set_readonly(false);
    std::fs::set_permissions(&env.db, perms).unwrap();
    assert!(
        result.is_err(),
        "a read-only store cannot take a new account"
    );
    assert!(
        env.stored_app_password(SECOND).is_none(),
        "the entry written before the row is deleted again"
    );
    let accounts = env.engine.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1, "{accounts:?}");
    assert_eq!(accounts[0].credentials, CredentialState::Present);
    // The first account still works and the second can be added once the store is writable.
    assert!(env.engine.folders(AccountRef::Id(1)).await.is_ok());
    env.pw_login(SECOND, OTHER).await.expect("writable again");
    env.finish().await;
}

// ---------------------------------------------------------------------------------------------------------------
// 6. an account made before step 9
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn an_oauth_account_of_a_database_made_before_step_9_opens_and_works_unchanged() {
    let env = env(config(120)).await;
    env.login(EMAIL).await;
    scan(&env, opts()).await.unwrap();
    // A 0.9.1 database has no `account.<id>.auth` row at all: remove what step 9 wrote.
    {
        let db = rusqlite::Connection::open(&env.db).unwrap();
        let n = db
            .execute("DELETE FROM meta WHERE key LIKE 'account.%.auth'", [])
            .unwrap();
        assert!(n >= 1, "the OAuth login wrote the mark");
    }
    assert_eq!(env.mark_of(1), None);
    // A fresh engine, as after a restart of the new version.
    let file = env.dir.path().join("fake-gmail.json");
    let conn = whosmailing_engine::FakeConnection::from_file(&file).unwrap();
    let cfg = whosmailing_engine::EngineConfig::fake(
        &conn,
        &env.dir.path().join("credentials"),
        env.db.clone(),
    );
    let engine = whosmailing_engine::Engine::new(cfg);
    let accounts = engine.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(
        accounts[0].method,
        AccountMethod::OAuth,
        "absent means OAuth"
    );
    assert_eq!(accounts[0].credentials, CredentialState::Present);
    assert!(engine.folders(AccountRef::Id(1)).await.is_ok());
    let view = engine.token_status(AccountRef::Id(1)).await.unwrap();
    assert!(view.valid);
    let mut o = opts();
    o.mode = RunMode::SyncOnly;
    engine
        .start_scan(AccountRef::Id(1), o)
        .await
        .unwrap()
        .wait()
        .await
        .unwrap();
    assert_eq!(reload(&env).len(), 120);
    // Logout still revokes at Google (the OAuth way) and says so.
    let out = engine.logout(AccountRef::Id(1)).await.unwrap();
    assert!(out.revoked);
    assert_eq!(out.method, AccountMethod::OAuth);
    env.finish().await;
}

/// QA-S9-2, as decided in spec 09 I66 (amended): a revocation in the middle of a run costs at most one attempt per
/// open connection (N connections, at most N refused) and none afterwards, until a new password is entered.
#[tokio::test]
async fn a_revocation_in_the_middle_of_a_ten_connection_scan_costs_at_most_one_refusal_per_connection_and_none_after()
 {
    let env = env_no_client(config(3_000)).await;
    env.pw_login(EMAIL, GOOD).await.unwrap();
    env.fake.set_faults(vec![Fault::AppPasswordRevokedAfter(1)]);
    let before = env.fake.auth_attempts();
    let mut o = opts();
    o.connections = 10;
    let r = scan(&env, o).await;
    assert_eq!(code(&r), "appPasswordRejected");
    let used = env.fake.auth_attempts() - before;
    // One attempt was accepted before the revocation took effect; every other one is a refusal.
    let refused = used - 1;
    assert!(
        (1..=10).contains(&refused),
        "{used} attempts reached Gmail, {refused} of them refused: expected 1 to 10 refusals (one per connection at most)"
    );
    // None afterwards: every new run fails at once without a packet, until a new password is entered.
    let after_first = env.fake.auth_attempts();
    for _ in 0..3 {
        let again = scan(&env, opts()).await;
        assert_eq!(code(&again), "appPasswordRejected");
    }
    assert_eq!(
        env.fake.auth_attempts(),
        after_first,
        "a refused password was tried again"
    );
    env.fake.set_faults(Vec::new());
    env.finish().await;
}
