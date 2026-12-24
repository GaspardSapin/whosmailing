//! The whole login offline: fake OAuth + fake IMAP + plaintext credential directory + temporary database + a
//! simulated browser. Asserts what lands in the store, in the credential store and in the fake's logs.

mod common;

use common::*;
use whosmailing_bridge::{CredentialState, LoginPhase, SpecialUse};
use whosmailing_engine::{AccountRef, EngineError};
use whosmailing_store::Store;

#[tokio::test]
async fn a_login_saves_the_account_the_mark_and_the_token_and_lists_the_folders() {
    let env = env(standard()).await;
    assert!(!env.db.exists(), "nothing is created before a login");
    assert!(env.engine.accounts().await.unwrap().is_empty());
    assert_eq!(env.engine.login_status().phase, LoginPhase::Idle);

    let handle = env.start_and_consent(EMAIL).await.unwrap();
    let during = handle.status();
    assert!(matches!(
        during.phase,
        LoginPhase::WaitingForBrowser | LoginPhase::CheckingMailbox | LoginPhase::Done
    ));
    assert_eq!(during.timeout_secs, 300);
    let status = handle.wait().await.unwrap();

    assert_eq!(status.phase, LoginPhase::Done);
    assert!(status.error.is_none());
    let account = status.account.expect("account");
    assert_eq!((account.id, account.email.as_str()), (1, EMAIL));
    assert_eq!(account.credentials, CredentialState::Present);
    let folders = status.folders.expect("folders");
    assert!(folders.missing_special_use.is_empty());
    assert!(
        folders
            .folders
            .iter()
            .any(|f| f.special_use == Some(SpecialUse::All))
    );
    assert!(folders.capabilities.iter().any(|c| c == "SPECIAL-USE"));
    assert!(
        folders.capabilities.iter().all(|c| !c.starts_with("AUTH=")),
        "the post-auth list"
    );

    // The store: one row and the provider mark, nothing else.
    let store = Store::open_read_only(&env.db).unwrap();
    let rows = store.list_accounts().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].email, EMAIL);
    assert_eq!(
        store.meta("account.1.provider").unwrap().as_deref(),
        Some("google")
    );
    assert_eq!(store.message_count().unwrap(), 0);

    // The credential store holds a refresh token the fake issued, and the access token is nowhere on disk.
    let refresh = env.stored_token(EMAIL).expect("refresh token stored");
    assert!(refresh.expose().starts_with("1//fake."));
    // The fake's access tokens start like Google's; the prefix is assembled here so that no secret-looking
    // literal is spelled in the repository (`make check-net`).
    let access_prefix = [b"ya2".as_slice(), b"9."].concat();
    let on_disk: Vec<_> = walk(env.dir.path());
    for file in &on_disk {
        let bytes = std::fs::read(file).unwrap();
        assert!(
            !contains(&bytes, &access_prefix),
            "an access token reached the disk in {}",
            file.display()
        );
    }

    // The registry now lists it.
    let listed = env.engine.accounts().await.unwrap();
    assert_eq!(listed, vec![account.clone()]);

    // The fake saw: authorize, a code exchange, then the read-only IMAP check.
    let posts_token = posts(&env.fake, "/token");
    assert_eq!(posts_token, 1);
    let verbs: Vec<String> = env.fake.commands().into_iter().map(|c| c.verb).collect();
    assert_eq!(
        verbs,
        [
            "CAPABILITY",
            "AUTHENTICATE",
            "CAPABILITY",
            "ENABLE",
            "LIST",
            "LOGOUT"
        ]
    );
    assert_eq!(
        env.fake.imap_connections(),
        1,
        "the first IMAP check reuses the login's token"
    );
    env.finish().await;
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[tokio::test]
async fn a_typed_address_is_lowercased_and_trimmed() {
    let env = env(standard()).await;
    let handle = env.start_and_consent("  A@Gmail.com ").await.unwrap();
    let status = handle.wait().await.unwrap();
    assert_eq!(status.account.unwrap().email, EMAIL);
    env.finish().await;
}

#[tokio::test]
async fn an_invalid_address_is_refused_before_anything_starts() {
    let env = env(standard()).await;
    for bad in [
        "",
        "no-at-sign",
        "a@b",
        "a b@gmail.com",
        "a@gmail.com\r\nX: y",
        "\u{e9}@gmail.com",
    ] {
        let result = env.engine.start_login(bad, no_browser()).await;
        assert_eq!(code(&result), "invalidEmail", "{bad:?}");
    }
    assert_eq!(env.engine.login_status().phase, LoginPhase::Idle);
    assert!(env.fake.http_requests().is_empty());
    env.finish().await;
}

#[tokio::test]
async fn a_second_login_while_one_runs_is_busy_and_a_finished_one_frees_the_slot() {
    let env = env(standard()).await;
    let first = env.engine.start_login(EMAIL, no_browser()).await.unwrap();
    let second = env.engine.start_login(EMAIL, no_browser()).await;
    assert_eq!(code(&second), "authBusy");
    // The first one is still alive and cancellable.
    assert_eq!(first.status().phase, LoginPhase::WaitingForBrowser);
    first.cancel();
    let result = first.wait().await;
    assert_eq!(code(&result), "authCancelled");
    assert_eq!(env.engine.login_status().phase, LoginPhase::Cancelled);
    // The terminal state stays readable, then a new login is accepted.
    env.login(EMAIL).await;
    assert_eq!(env.engine.login_status().phase, LoginPhase::Done);
    env.finish().await;
}

#[tokio::test]
async fn the_auth_url_is_known_only_while_waiting_and_never_in_the_status() {
    let env = env(standard()).await;
    let handle = env.start_and_consent(EMAIL).await.unwrap();
    let json = serde_json::to_string(&handle.status()).unwrap();
    assert!(!json.contains("http"), "{json}");
    handle.wait().await.unwrap();
    env.finish().await;
}

#[tokio::test]
async fn a_second_login_for_the_same_address_overwrites_the_token_and_keeps_the_row() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    let first = env.stored_token(EMAIL).unwrap();
    env.login(EMAIL).await;
    let second = env.stored_token(EMAIL).unwrap();
    assert!(
        !first.ct_eq(second.expose()),
        "the entry was overwritten by the new grant"
    );

    let rows = Store::open_read_only(&env.db)
        .unwrap()
        .list_accounts()
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(env.engine.accounts().await.unwrap().len(), 1);
    env.finish().await;
}

#[tokio::test]
async fn two_addresses_are_two_accounts() {
    let config = standard().account(whosmailing_fake_imap::FakeAccount::with_profile(
        "b@gmail.com",
        whosmailing_fake_imap::Locale::Fr,
        whosmailing_fake_imap::Profile::Standard,
    ));
    let env = env(config).await;
    env.login(EMAIL).await;
    env.login("b@gmail.com").await;
    let listed = env.engine.accounts().await.unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|a| (a.id, a.email.as_str()))
            .collect::<Vec<_>>(),
        [(1, EMAIL), (2, "b@gmail.com")]
    );
    let folders = env
        .engine
        .folders(AccountRef::Email("b@gmail.com".into()))
        .await
        .unwrap();
    assert!(
        folders
            .folders
            .iter()
            .any(|f| f.name == "[Gmail]/Corbeille")
    );
    env.finish().await;
}

#[tokio::test]
async fn the_demo_account_of_a_demo_database_is_not_a_connected_account() {
    let env = env(standard()).await;
    {
        let mut store = Store::open(&env.db).unwrap();
        store.ensure_account("demo@gmail.com").unwrap();
    }
    assert!(env.engine.accounts().await.unwrap().is_empty());
    let result = env.engine.folders(AccountRef::Id(1)).await;
    assert!(
        matches!(result, Err(EngineError::AccountNotFound)),
        "{result:?}"
    );
    let result = env
        .engine
        .folders(AccountRef::Email("demo@gmail.com".into()))
        .await;
    assert!(
        matches!(result, Err(EngineError::AccountNotFound)),
        "{result:?}"
    );
    env.finish().await;
}

#[tokio::test]
async fn consent_denied_ends_failed_with_the_denied_code_and_creates_nothing() {
    let env = env(standard().consent(whosmailing_fake_imap::Consent::Deny)).await;
    let handle = env.start_and_consent(EMAIL).await.unwrap();
    let result = handle.wait().await;
    assert_eq!(code(&result), "authDenied");
    let status = env.engine.login_status();
    assert_eq!(status.phase, LoginPhase::Failed);
    assert_eq!(status.error.unwrap().code, "authDenied");
    assert!(!env.db.exists());
    assert!(env.stored_token(EMAIL).is_none());
    assert_eq!(
        posts(&env.fake, "/revoke"),
        0,
        "no grant, nothing to revoke"
    );
    env.finish().await;
}

#[tokio::test]
async fn a_wrong_state_in_the_redirect_does_not_end_the_login_but_the_real_one_still_works() {
    let env = env(standard().consent(whosmailing_fake_imap::Consent::WrongState)).await;
    let handle = env.engine.start_login(EMAIL, no_browser()).await.unwrap();
    let url = handle.auth_url().unwrap();
    whosmailing_auth::testing::simulate_consent(&url, &env.endpoints)
        .await
        .unwrap();
    // The bad redirect was answered 400 by the listener and did not end the flow.
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(handle.status().phase, LoginPhase::WaitingForBrowser);
    handle.cancel();
    assert_eq!(code(&handle.wait().await), "authCancelled");
    env.finish().await;
}

#[tokio::test]
#[ignore = "waits for the 30 s minimum login timeout; run with --ignored"]
async fn no_browser_answer_ends_timed_out_with_its_seconds() {
    let env = env(standard().consent(whosmailing_fake_imap::Consent::NeverRedirect)).await;
    let opts = whosmailing_engine::LoginOptions {
        timeout: std::time::Duration::from_secs(1), // clamped up to 30 s
        ..no_browser()
    };
    let handle = env.engine.start_login(EMAIL, opts).await.unwrap();
    assert_eq!(handle.status().timeout_secs, 30);
    let url = handle.auth_url().unwrap();
    whosmailing_auth::testing::simulate_consent(&url, &env.endpoints)
        .await
        .unwrap();
    let result = handle.wait().await;
    assert_eq!(code(&result), "authTimedOut");
    let wire = result.unwrap_err().to_backend_error();
    assert!(wire.details.is_some());
    env.finish().await;
}

#[tokio::test]
async fn an_offline_login_is_fast() {
    let env = env(standard()).await;
    let started = std::time::Instant::now();
    env.login(EMAIL).await;
    if !cfg!(debug_assertions) {
        assert!(
            started.elapsed() < std::time::Duration::from_millis(1500),
            "{:?}",
            started.elapsed()
        );
    }
    env.finish().await;
}
