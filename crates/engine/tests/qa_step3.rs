//! QA step 3, engine: races of the login state machine, rollback under a hostile server, the account cap,
//! concurrency of `folders`/`logout`, hostile targets of `examine`. Black-box, written from spec 03 sections 7,
//! 8.2, 14 and 15. Offline: the fake Gmail, a plaintext credential directory, a temporary database.
//!
//! Timing is never an absolute bound: waits poll a condition with a generous ceiling.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use whosmailing_bridge::{LoginPhase, SpecialUse};
use whosmailing_engine::{AccountRef, EngineError, LoginOptions, MailboxTarget};
use whosmailing_fake_imap::{FakeAccount, FakeConfig, FakeMailbox, Fault};
use whosmailing_store::Store;

/// Polls `cond` until it holds; panics after `ceiling`.
async fn wait_until(what: &str, ceiling: Duration, mut cond: impl FnMut() -> bool) {
    let start = Instant::now();
    while !cond() {
        assert!(start.elapsed() < ceiling, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Plays the browser on its own task (a delayed fake would block the caller otherwise).
fn spawn_consent(env: &Env, url: url::Url) -> tokio::task::JoinHandle<()> {
    let endpoints = env.endpoints.clone();
    tokio::spawn(async move {
        let _ = whosmailing_auth::testing::simulate_consent(&url, &endpoints).await;
    })
}

/// What is left of an `Env` once its engine is shared between tasks.
struct Rest {
    fake: whosmailing_fake_imap::FakeGmail,
    _dir: tempfile::TempDir,
    credentials: whosmailing_auth::testing::PlaintextFileStore,
}

fn split(env: Env) -> (Arc<whosmailing_engine::Engine>, Rest) {
    (
        Arc::new(env.engine),
        Rest {
            fake: env.fake,
            _dir: env.dir,
            credentials: env.credentials,
        },
    )
}

impl Rest {
    fn stored(&self, email: &str) -> Option<whosmailing_net::Secret> {
        use whosmailing_auth::CredentialStore;
        self.credentials
            .get(&whosmailing_auth::AccountEmail::parse(email).unwrap())
            .unwrap()
    }

    async fn finish(self) {
        self.fake.assert_read_only();
        self.fake.assert_no_password_login();
        self.fake.shutdown().await;
    }
}

fn two_accounts() -> FakeConfig {
    standard().account(FakeAccount::new("b@gmail.com"))
}

// --- login state machine -----------------------------------------------------------------------------------

#[tokio::test]
async fn cancel_after_success_changes_nothing_and_is_idempotent() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    assert_eq!(env.engine.login_status().phase, LoginPhase::Done);
    let token = env.stored_token(EMAIL).unwrap();
    for _ in 0..3 {
        env.engine.cancel_login();
    }
    let status = env.engine.login_status();
    assert_eq!(
        status.phase,
        LoginPhase::Done,
        "a finished login stays done"
    );
    assert!(status.account.is_some() && status.folders.is_some() && status.error.is_none());
    assert!(env.stored_token(EMAIL).unwrap().ct_eq(token.expose()));
    assert_eq!(env.engine.accounts().await.unwrap().len(), 1);
    assert_eq!(posts(&env.fake, "/revoke"), 0);
    env.finish().await;
}

#[tokio::test]
async fn cancel_without_any_login_is_a_no_op() {
    let env = env(standard()).await;
    env.engine.cancel_login();
    assert_eq!(env.engine.login_status().phase, LoginPhase::Idle);
    assert!(env.fake.http_requests().is_empty());
    env.finish().await;
}

#[tokio::test]
async fn racing_start_login_calls_give_exactly_one_winner() {
    let env = env(two_accounts()).await;
    for round in 0..12 {
        let (a, b) = tokio::join!(
            env.engine.start_login(EMAIL, no_browser()),
            env.engine.start_login("b@gmail.com", no_browser()),
        );
        let (winner, loser) = match (a, b) {
            (Ok(w), Err(l)) | (Err(l), Ok(w)) => (w, l),
            (Ok(_), Ok(_)) => panic!("round {round}: two logins run at once"),
            (Err(a), Err(b)) => panic!("round {round}: nobody won: {a:?} / {b:?}"),
        };
        assert_eq!(loser.code(), "authBusy", "round {round}");
        winner.cancel();
        assert_eq!(code(&winner.wait().await), "authCancelled");
        assert_eq!(env.engine.login_status().phase, LoginPhase::Cancelled);
    }
    env.finish().await;
}

#[tokio::test]
async fn a_login_with_the_same_address_is_busy_too_and_a_login_can_start_right_after_a_cancel() {
    let env = env(standard()).await;
    for _ in 0..5 {
        let first = env.engine.start_login(EMAIL, no_browser()).await.unwrap();
        assert_eq!(
            code(&env.engine.start_login(EMAIL, no_browser()).await),
            "authBusy"
        );
        first.cancel();
        // No need to wait for the handle: the terminal state frees the slot once the task has ended.
        let _ = first.wait().await;
    }
    env.login(EMAIL).await;
    env.finish().await;
}

#[tokio::test]
async fn the_timeout_is_clamped_to_30_to_900_seconds() {
    let env = env(standard()).await;
    for (asked, expected) in [
        (Duration::ZERO, 30),
        (Duration::from_secs(1), 30),
        (Duration::from_secs(29), 30),
        (Duration::from_secs(30), 30),
        (Duration::from_secs(31), 31),
        (Duration::from_secs(900), 900),
        (Duration::from_secs(901), 900),
        (Duration::from_secs(u64::MAX / 4), 900),
        (Duration::MAX, 900),
    ] {
        let opts = LoginOptions {
            timeout: asked,
            ..no_browser()
        };
        let handle = env.engine.start_login(EMAIL, opts).await.unwrap();
        assert_eq!(handle.status().timeout_secs, expected, "{asked:?}");
        handle.cancel();
        let _ = handle.wait().await;
    }
    env.finish().await;
}

#[tokio::test]
async fn elapsed_time_freezes_at_the_terminal_state() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    let first = env.engine.login_status().elapsed_secs;
    tokio::time::sleep(Duration::from_millis(2200)).await;
    assert_eq!(
        env.engine.login_status().elapsed_secs,
        first,
        "a finished login keeps its elapsed time"
    );
    env.finish().await;
}

#[tokio::test]
async fn invalid_addresses_never_touch_the_network_and_never_hold_the_slot() {
    let env = env(standard()).await;
    let long_local = format!("{}@gmail.com", "a".repeat(65));
    let long_all = format!("a@{}.com", "b".repeat(250));
    let hostile: Vec<String> = vec![
        String::new(),
        "   ".into(),
        "a".into(),
        "a@".into(),
        "@gmail.com".into(),
        "a@b".into(),
        "a@@gmail.com".into(),
        "a@gmail.com\r\nBCC: x@y.com".into(),
        "a@gmail.com\0".into(),
        "a@gmail.com\u{1}auth=Bearer x".into(),
        "\u{e9}@gmail.com".into(),
        "a@gm\u{e4}il.com".into(),
        "a@gmail.com\u{202e}".into(),
        "a b@gmail.com".into(),
        "\"a b\"@gmail.com".into(),
        "a..b@gmail.com".into(),
        ".a@gmail.com".into(),
        "a.@gmail.com".into(),
        "a@-gmail.com".into(),
        "a@gmail-.com".into(),
        "a@1.2.3.4".into(),
        "a@[1.2.3.4]".into(),
        long_local,
        long_all,
        "a@gmail.com".repeat(40),
    ];
    for text in &hostile {
        let result = env.engine.start_login(text, no_browser()).await;
        assert_eq!(code(&result), "invalidEmail", "{text:?}");
    }
    assert!(
        env.fake.http_requests().is_empty(),
        "no request for a bad address"
    );
    assert_eq!(env.engine.login_status().phase, LoginPhase::Idle);
    // The slot is free: a valid login still starts.
    env.login(EMAIL).await;
    env.finish().await;
}

#[tokio::test]
async fn the_longest_valid_address_is_accepted_and_one_byte_more_is_not() {
    // 64-byte local part, labels of 63 bytes, 254 bytes in all.
    let local = "l".repeat(64);
    let label = "d".repeat(63);
    let domain_254 = format!("{label}.{label}.{}.com", "e".repeat(57));
    let addr = format!("{local}@{domain_254}");
    assert_eq!(addr.len(), 254, "test fixture");
    let ok =
        whosmailing_auth::AccountEmail::parse(&addr).expect("254 bytes is the limit, inclusive");
    assert_eq!(ok.as_str(), addr);
    let over = format!("{local}@{}x", domain_254);
    assert_eq!(
        whosmailing_auth::AccountEmail::parse(&over).unwrap_err(),
        whosmailing_auth::EmailError::TooLong
    );
}

// --- rollback with a hostile or racing world ---------------------------------------------------------------

#[tokio::test]
async fn cancel_during_the_mailbox_check_revokes_the_grant_and_saves_nothing() {
    let env = env(standard()).await;
    // Every fake answer takes 1.2 s: the code exchange completes, then the IMAP greeting stalls.
    env.fake.set_faults(vec![Fault::Delay(1200)]);
    let handle = env.engine.start_login(EMAIL, no_browser()).await.unwrap();
    let consent = spawn_consent(&env, handle.auth_url().unwrap());
    wait_until("the mailbox check", Duration::from_secs(30), || {
        handle.status().phase == LoginPhase::CheckingMailbox
    })
    .await;
    handle.cancel();
    let result = handle.wait().await;
    assert_eq!(code(&result), "authCancelled");
    let status = env.engine.login_status();
    assert_eq!(status.phase, LoginPhase::Cancelled);
    assert!(status.account.is_none());
    assert!(!env.db.exists(), "no database after a cancelled login");
    assert!(env.stored_token(EMAIL).is_none());
    assert_eq!(posts(&env.fake, "/token"), 1);
    assert_eq!(posts(&env.fake, "/revoke"), 1, "the grant was revoked");
    env.fake.set_faults(Vec::new());
    consent.abort();
    env.finish().await;
}

#[tokio::test]
async fn a_hostile_imap_server_during_the_check_revokes_the_grant_and_saves_nothing() {
    for fault in [
        Fault::OversizeLine,
        Fault::OversizeLiteral,
        Fault::EndlessLine,
        Fault::Truncate,
        Fault::DropAfter(0),
        Fault::DropAfter(3),
        Fault::DropAfter(4),
        Fault::Bye,
    ] {
        let env = env(standard()).await;
        env.fake.set_faults(vec![fault.clone()]);
        let handle = env.start_and_consent(EMAIL).await.unwrap();
        let result = tokio::time::timeout(Duration::from_secs(60), handle.wait())
            .await
            .unwrap_or_else(|_| panic!("{fault:?}: the login hangs"));
        let err = result.expect_err(&format!("{fault:?} must fail the login"));
        assert!(
            ["imapProtocol", "networkUnavailable"].contains(&err.code()),
            "{fault:?}: {}",
            err.code()
        );
        assert!(!env.db.exists(), "{fault:?}: nothing saved");
        assert!(env.stored_token(EMAIL).is_none(), "{fault:?}");
        assert_eq!(posts(&env.fake, "/revoke"), 1, "{fault:?}: grant revoked");
        assert_eq!(env.engine.login_status().phase, LoginPhase::Failed);
        env.finish().await;
    }
}

#[tokio::test]
async fn a_failed_relogin_through_the_store_deletes_the_entry_per_spec_and_the_row_stays() {
    // Spec 03 section 7 step 5: a failing store write deletes the keyring entry and revokes. For a RE-login this
    // also removes the previous (still valid) entry: documented behaviour, pinned here.
    let env = env(standard()).await;
    env.login(EMAIL).await;
    assert!(env.stored_token(EMAIL).is_some());
    // Swap the database for a directory so that `Store::open` refuses it.
    for suffix in ["", "-wal", "-shm"] {
        let mut name = env.db.clone().into_os_string();
        name.push(suffix);
        let _ = std::fs::remove_file(std::path::PathBuf::from(name));
    }
    std::fs::create_dir_all(&env.db).unwrap();
    let handle = env.start_and_consent(EMAIL).await.unwrap();
    let result = handle.wait().await;
    assert!(matches!(result, Err(EngineError::Store(_))), "{result:?}");
    assert!(env.stored_token(EMAIL).is_none());
    assert_eq!(posts(&env.fake, "/revoke"), 1);
    env.finish().await;
}

#[tokio::test]
async fn the_65th_account_is_refused_after_the_grant_and_the_grant_is_revoked() {
    let env = env(standard()).await;
    std::fs::create_dir_all(env.db.parent().unwrap()).unwrap();
    {
        let mut store = Store::open(&env.db).unwrap();
        for i in 0..64 {
            store
                .ensure_account(&format!("filler{i}@example.org"))
                .unwrap();
        }
    }
    let handle = env.start_and_consent(EMAIL).await.unwrap();
    let result = handle.wait().await;
    let err = result.expect_err("64 accounts is the cap");
    assert_eq!(err.code(), "invalidInput", "{err:?}");
    assert!(env.stored_token(EMAIL).is_none(), "the entry was deleted");
    assert_eq!(posts(&env.fake, "/revoke"), 1);
    // The database is still usable and unchanged.
    assert_eq!(
        Store::open_read_only(&env.db)
            .unwrap()
            .list_accounts()
            .unwrap()
            .len(),
        64
    );
    assert!(env.engine.accounts().await.unwrap().is_empty());
    env.finish().await;
}

#[tokio::test]
async fn the_64th_account_is_accepted_and_a_relogin_at_the_cap_still_works() {
    let env = env(standard()).await;
    std::fs::create_dir_all(env.db.parent().unwrap()).unwrap();
    {
        let mut store = Store::open(&env.db).unwrap();
        for i in 0..63 {
            store
                .ensure_account(&format!("filler{i}@example.org"))
                .unwrap();
        }
    }
    env.login(EMAIL).await;
    let listed = env.engine.accounts().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, 64);
    // A known address does not need a new row: the re-login works at the cap.
    env.login(EMAIL).await;
    assert_eq!(env.engine.accounts().await.unwrap().len(), 1);
    env.finish().await;
}

// --- concurrency of the read-only operations ---------------------------------------------------------------

#[tokio::test]
async fn concurrent_folders_calls_all_succeed_and_stay_read_only() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    let (engine, env) = split(env);
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let engine = Arc::clone(&engine);
        tasks.push(tokio::spawn(async move {
            engine.folders(AccountRef::Id(1)).await
        }));
    }
    for task in tasks {
        let list = task.await.unwrap().expect("folders");
        assert!(!list.folders.is_empty());
    }
    assert_eq!(
        env.fake.commands_with_verb("LIST").len(),
        9,
        "login + 8 calls"
    );
    env.finish().await;
}

#[tokio::test]
async fn concurrent_calls_after_the_server_expired_every_token_all_recover() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    env.fake.expire_access_tokens(EMAIL);
    let (engine, env) = split(env);
    let mut tasks = Vec::new();
    for i in 0..6 {
        let engine = Arc::clone(&engine);
        tasks.push(tokio::spawn(async move {
            if i % 2 == 0 {
                engine.folders(AccountRef::Id(1)).await.map(|_| ())
            } else {
                engine
                    .examine(AccountRef::Id(1), MailboxTarget::Name("INBOX".into()))
                    .await
                    .map(|_| ())
            }
        }));
    }
    for task in tasks {
        task.await
            .unwrap()
            .expect("each caller retries once and recovers");
    }
    env.finish().await;
}

#[tokio::test]
async fn two_concurrent_logouts_do_not_panic_and_exactly_one_deletes_the_entry() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    let (engine, env) = split(env);
    let (a, b) = tokio::join!(
        engine.logout(AccountRef::Id(1)),
        engine.logout(AccountRef::Email(EMAIL.into()))
    );
    let (a, b) = (a.expect("first logout"), b.expect("second logout"));
    assert!(env.stored(EMAIL).is_none());
    assert_eq!(
        u8::from(a.credentials_deleted) + u8::from(b.credentials_deleted),
        1,
        "{a:?} {b:?}"
    );
    // The row stays and shows missing credentials.
    let listed = engine.accounts().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        serde_json::to_value(listed[0].credentials).unwrap(),
        serde_json::json!("missing")
    );
    env.finish().await;
}

#[tokio::test]
async fn logout_while_another_login_runs_does_not_disturb_it() {
    let env = env(two_accounts()).await;
    env.login(EMAIL).await;
    let pending = env
        .engine
        .start_login("b@gmail.com", no_browser())
        .await
        .unwrap();
    let out = env.engine.logout(AccountRef::Id(1)).await.unwrap();
    assert!(out.credentials_deleted);
    assert_eq!(pending.status().phase, LoginPhase::WaitingForBrowser);
    pending.cancel();
    let _ = pending.wait().await;
    env.finish().await;
}

// --- examine targets ---------------------------------------------------------------------------------------

#[tokio::test]
async fn hostile_target_names_are_never_sent_and_never_panic() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    let before = env.fake.commands().len();
    let big = "x".repeat(1 << 20);
    let hostile = [
        String::new(),
        " ".into(),
        " INBOX".into(),
        "INBOX ".into(),
        "INBOX\r\nA9 STORE 1 +FLAGS (\\Deleted)".into(),
        "INBOX\0".into(),
        "\"INBOX\"".into(),
        "INBOX\\".into(),
        "{5}\r\nINBOX".into(),
        "*".into(),
        "%".into(),
        "[Gmail]/*".into(),
        "\u{202e}XOBNI".into(),
        "I\u{200b}NBOX".into(),
        "INB\u{ff2f}X".into(),
        big,
    ];
    for name in hostile {
        let result = env
            .engine
            .examine(AccountRef::Id(1), MailboxTarget::Name(name.clone()))
            .await;
        assert_eq!(
            code(&result),
            "mailboxNotFound",
            "{:?}",
            &name[..name.len().min(40)]
        );
    }
    // Only the connection sequences (CAPABILITY ... LIST ... LOGOUT) happened: no EXAMINE at all.
    assert!(env.fake.commands_with_verb("EXAMINE").is_empty());
    assert!(env.fake.commands().len() > before);
    env.finish().await;
}

#[tokio::test]
async fn listed_names_with_wire_metacharacters_are_examined_exactly() {
    let names = [
        // "quote\"in" and "back\\slash": see the ignored QA test in crates/imap/tests/qa_step3.rs.
        "brace{5}",
        "brace{5+}",
        "paren(s)",
        "star*",
        "percent%",
        "sp ace  double",
        "tab-less",
        "&-amp",
        "caf\u{e9}",
        "\u{65e5}\u{672c}\u{8a9e}",
        "emoji-\u{1F4EC}",
        "a/b/c",
    ];
    let mailboxes: Vec<FakeMailbox> =
        std::iter::once(FakeMailbox::new("INBOX").with_attributes(&[]))
            .chain(names.iter().map(|n| FakeMailbox::new(*n).with_messages(3)))
            .collect();
    let config = FakeConfig::default().account(FakeAccount::new(EMAIL).with_mailboxes(mailboxes));
    let env = env(config).await;
    env.login(EMAIL).await;
    let list = env.engine.folders(AccountRef::Id(1)).await.unwrap();
    assert_eq!(list.dropped, 0, "{list:?}");
    for name in names {
        let view = env
            .engine
            .examine(AccountRef::Id(1), MailboxTarget::Name(name.into()))
            .await
            .unwrap_or_else(|e| panic!("{name:?}: {e:?}"));
        assert_eq!(view.mailbox.name, name);
        assert_eq!(view.exists, 3, "{name:?} reached the right mailbox");
        assert!(view.read_only);
    }
    env.finish().await;
}

#[tokio::test]
async fn nfc_and_nfd_names_are_different_exact_names() {
    let nfc = "caf\u{e9}";
    let nfd = "cafe\u{301}";
    let mailboxes = vec![
        FakeMailbox::new("INBOX").with_attributes(&[]),
        FakeMailbox::new(nfc).with_messages(1),
        FakeMailbox::new(nfd).with_messages(2),
    ];
    let env =
        env(FakeConfig::default().account(FakeAccount::new(EMAIL).with_mailboxes(mailboxes))).await;
    env.login(EMAIL).await;
    let a = env
        .engine
        .examine(AccountRef::Id(1), MailboxTarget::Name(nfc.into()))
        .await
        .unwrap();
    let b = env
        .engine
        .examine(AccountRef::Id(1), MailboxTarget::Name(nfd.into()))
        .await
        .unwrap();
    assert_eq!((a.exists, b.exists), (1, 2));
    env.finish().await;
}

#[tokio::test]
async fn duplicate_roles_first_wins_and_a_noselect_role_is_not_examinable() {
    let mailboxes = vec![
        FakeMailbox::new("INBOX").with_attributes(&[]),
        FakeMailbox::new("First")
            .with_attributes(&["\\Sent"])
            .with_messages(1),
        FakeMailbox::new("Second")
            .with_attributes(&["\\Sent"])
            .with_messages(2),
        FakeMailbox::new("Both")
            .with_attributes(&["\\Trash", "\\Junk"])
            .with_messages(3),
        FakeMailbox::new("Ghost").with_attributes(&["\\All", "\\Noselect"]),
        FakeMailbox::new("Unknown")
            .with_attributes(&["\\Foo", "\\Bar", "\\drafts"])
            .with_messages(4),
    ];
    let env =
        env(FakeConfig::default().account(FakeAccount::new(EMAIL).with_mailboxes(mailboxes))).await;
    env.login(EMAIL).await;
    let sent = env
        .engine
        .examine(
            AccountRef::Id(1),
            MailboxTarget::Special(whosmailing_imap::SpecialUse::Sent),
        )
        .await
        .unwrap();
    assert_eq!(sent.mailbox.name, "First");
    assert_eq!(sent.exists, 1);
    let list = env.engine.folders(AccountRef::Id(1)).await.unwrap();
    let both = list.folders.iter().find(|f| f.name == "Both").unwrap();
    assert_eq!(
        both.special_use,
        Some(SpecialUse::Trash),
        "the first role attribute wins"
    );
    let drafts = list.folders.iter().find(|f| f.name == "Unknown").unwrap();
    assert_eq!(
        drafts.special_use,
        Some(SpecialUse::Drafts),
        "lowercase attribute, unknown ones ignored"
    );
    // A role carried only by a \Noselect mailbox cannot be examined (and is not "missing" either).
    let all = env
        .engine
        .examine(
            AccountRef::Id(1),
            MailboxTarget::Special(whosmailing_imap::SpecialUse::All),
        )
        .await;
    assert_eq!(code(&all), "mailboxNotFound");
    env.finish().await;
}

#[tokio::test]
async fn counters_at_their_limits_are_accepted_and_one_past_is_refused() {
    let ok = FakeMailbox::new("Edge")
        .with_messages(50_000_000)
        .with_uid_validity(u32::MAX)
        .with_uid_next(u32::MAX)
        .with_highest_modseq(Some((1 << 53) - 1));
    let mut ok = ok;
    ok.recent = 50_000_000;
    let past_recent = {
        let mut m = FakeMailbox::new("Recent").with_messages(1);
        m.recent = 50_000_001;
        m
    };
    let past_exists = FakeMailbox::new("Exists").with_messages(50_000_001);
    let past_modseq = FakeMailbox::new("Modseq").with_highest_modseq(Some(1 << 53));
    let huge_modseq = FakeMailbox::new("Huge").with_highest_modseq(Some(u64::MAX));
    let config = FakeConfig::default().account(FakeAccount::new(EMAIL).with_mailboxes(vec![
        FakeMailbox::new("INBOX").with_attributes(&[]),
        ok,
        past_recent,
        past_exists,
        past_modseq,
        huge_modseq,
    ]));
    let env = env(config).await;
    env.login(EMAIL).await;
    let view = env
        .engine
        .examine(AccountRef::Id(1), MailboxTarget::Name("Edge".into()))
        .await
        .expect("limits are inclusive");
    assert_eq!(view.exists, 50_000_000);
    assert_eq!(view.recent, 50_000_000);
    assert_eq!((view.uid_validity, view.uid_next), (u32::MAX, u32::MAX));
    assert_eq!(view.highest_modseq, Some((1 << 53) - 1));
    // The JSON number is exact for a JavaScript consumer (2^53 - 1 is the largest safe integer).
    let json = serde_json::to_string(&view).unwrap();
    assert!(json.contains("9007199254740991"), "{json}");
    for name in ["Recent", "Exists", "Modseq", "Huge"] {
        let result = env
            .engine
            .examine(AccountRef::Id(1), MailboxTarget::Name(name.into()))
            .await;
        assert_eq!(code(&result), "imapProtocol", "{name}");
    }
    env.finish().await;
}

#[tokio::test]
async fn a_hostile_modseq_from_the_status_fallback_is_refused_too() {
    let mut config = FakeConfig::default().account(FakeAccount::new(EMAIL).with_mailboxes(vec![
        FakeMailbox::new("INBOX")
            .with_attributes(&[])
            .with_highest_modseq(Some(1 << 53)),
    ]));
    config.examine_reports_modseq = false;
    let env = env(config).await;
    env.login(EMAIL).await;
    let result = env
        .engine
        .examine(AccountRef::Id(1), MailboxTarget::Name("INBOX".into()))
        .await;
    assert_eq!(code(&result), "imapProtocol");
    env.finish().await;
}

#[tokio::test]
async fn a_mailbox_without_modseq_reports_null() {
    let config = FakeConfig::default().account(FakeAccount::new(EMAIL).with_mailboxes(vec![
        FakeMailbox::new("INBOX")
            .with_attributes(&[])
            .with_highest_modseq(None),
    ]));
    let env = env(config).await;
    env.login(EMAIL).await;
    let view = env
        .engine
        .examine(AccountRef::Id(1), MailboxTarget::Name("INBOX".into()))
        .await
        .unwrap();
    assert_eq!(view.highest_modseq, None);
    let json: serde_json::Value = serde_json::to_value(&view).unwrap();
    let modseq_key = json
        .as_object()
        .unwrap()
        .keys()
        .find(|k| k.eq_ignore_ascii_case("highestModSeq"))
        .unwrap_or_else(|| panic!("the modseq key is serialized even when null: {json}"));
    assert!(json[modseq_key.as_str()].is_null(), "{json}");
    env.finish().await;
}

#[tokio::test]
async fn faults_on_folders_never_hang_and_the_next_call_works() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    for fault in [
        Fault::Bye,
        Fault::Truncate,
        Fault::OversizeLine,
        Fault::OversizeLiteral,
        Fault::EndlessLine,
        Fault::DropAfter(0),
        Fault::DropAfter(1),
        Fault::DropAfter(2),
        Fault::DropAfter(3),
        Fault::DropAfter(4),
    ] {
        env.fake.set_faults(vec![fault.clone()]);
        let result = tokio::time::timeout(
            Duration::from_secs(60),
            env.engine.folders(AccountRef::Id(1)),
        )
        .await
        .unwrap_or_else(|_| panic!("{fault:?}: hangs"));
        let err = result.expect_err(&format!("{fault:?}"));
        assert!(
            ["imapProtocol", "networkUnavailable"].contains(&err.code()),
            "{fault:?}: {}",
            err.code()
        );
        env.fake.set_faults(Vec::new());
        env.engine
            .folders(AccountRef::Id(1))
            .await
            .unwrap_or_else(|e| panic!("after {fault:?}: {e:?}"));
    }
    env.finish().await;
}

#[tokio::test]
async fn token_status_never_calls_imap_and_logout_keeps_working_with_no_client_secret_match() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    let imap_before = env.fake.commands().len();
    let status = env.engine.token_status(AccountRef::Id(1)).await.unwrap();
    assert!(status.valid);
    assert_eq!(env.fake.commands().len(), imap_before);
    // The refresh token revoked behind our back: valid=false/revoked, and logout still deletes locally.
    env.fake.revoke_grants(EMAIL);
    let status = env.engine.token_status(AccountRef::Id(1)).await.unwrap();
    assert!(!status.valid);
    let out = env.engine.logout(AccountRef::Id(1)).await.unwrap();
    assert!(out.credentials_deleted);
    env.finish().await;
}
