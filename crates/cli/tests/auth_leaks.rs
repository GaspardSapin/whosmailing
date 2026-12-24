//! The sentinel leak test (spec `docs/specs/03-auth-imap.md` invariant I3 and section 14).
//!
//! The fake Gmail is configured to issue the sentinel tokens `ya29.SENTINEL_ACCESS` and `1//SENTINEL_REFRESH`
//! and to expect the client secret `SENTINEL_CLIENT_SECRET`. A whole session of the real binary then runs
//! (login in both output modes, status, folders, examine, errors, logout) and the bytes of every stdout and
//! stderr, of the database and its `-wal` / `-shm` / `.lock` files, and of every other file the commands left
//! next to it are scanned. The sentinels may appear only in the plaintext test credential store (and, for the
//! client secret, in the connection file the fake writes). A second part formats, with `Debug` and `Display`,
//! every public value and error of the engine API that can hold or carry a secret, built around the sentinels.
//!
//! Built only with the cargo feature `fake-endpoints`.

mod support;

use std::path::PathBuf;
use std::process::Output;
use std::sync::Arc;
use std::time::{Duration, Instant};

use support::{Harness, code, files_under};
use whosmailing_auth::{
    AccessToken, AccountEmail, AuthError, ConfigProblem, Grant, KeyringProblem, MemoryStore,
    OAuthClient, RedirectProblem, TokenProblem,
};
use whosmailing_auth::{ImportError, import_client_file};
use whosmailing_engine::EngineError;
use whosmailing_fake_imap::{FakeAccount, FakeConfig, Locale, Profile};
use whosmailing_imap::{ImapError, Xoauth2};
use whosmailing_net::{NetError, Secret, TlsKind};

const ACCESS: &str = "ya29.SENTINEL_ACCESS";
const REFRESH: &str = "1//SENTINEL_REFRESH";
const CLIENT_SECRET: &str = "SENTINEL_CLIENT_SECRET";
const EMAIL: &str = "me@gmail.com";
/// The fake's app password for `EMAIL` in the app-password tests: 16 letters, an obvious constant.
const APP_PASSWORD: &str = "sentinelpassword";
/// The same, as a user pastes it from Google's page.
const APP_PASSWORD_TYPED: &str = "sentinel pass word";
/// A well-formed password the fake refuses.
const WRONG_APP_PASSWORD: &str = "sentinelwrongpas";

/// What must never appear: the three sentinels and the prefixes of Google's own token formats.
const NEEDLES: [&str; 8] = [
    "SENTINEL_ACCESS",
    "SENTINEL_REFRESH",
    "SENTINEL_CLIENT_SECRET",
    "ya29.",
    "1//0",
    // The fake app passwords (spec 09 I63): the accepted one, the refused one, and the spaced way it is typed.
    "sentinelpassword",
    "sentinelwrongpas",
    "sentinel pass",
];

/// The needles found in `bytes` (empty when clean).
fn leaks_in(bytes: &[u8]) -> Vec<&'static str> {
    let text = String::from_utf8_lossy(bytes);
    NEEDLES.into_iter().filter(|n| text.contains(n)).collect()
}

fn assert_clean(what: &str, bytes: &[u8]) {
    let leaked = leaks_in(bytes);
    assert!(leaked.is_empty(), "{what} leaks {leaked:?}");
}

fn assert_output_clean(what: &str, o: &Output) {
    assert_clean(&format!("{what} stdout"), &o.stdout);
    assert_clean(&format!("{what} stderr"), &o.stderr);
}

fn harness() -> Harness {
    let account = FakeAccount::with_profile(EMAIL, Locale::Fr, Profile::Standard);
    Harness::start(
        FakeConfig::default()
            .locale(Locale::Fr)
            .client("fake-client-id", CLIENT_SECRET)
            .fixed_tokens(ACCESS, REFRESH)
            .account(account),
    )
}

/// Every file next to the commands' outputs that must be clean: the database family and anything else under
/// the working directory except the connection file (public data of the fake, holds the client secret) and the
/// plaintext credential directory (the one place a refresh token may be).
fn files_to_scan(h: &Harness) -> Vec<PathBuf> {
    let creds = h.credentials_dir();
    files_under(&h.dir)
        .into_iter()
        .filter(|p| p != &h.conn && !p.starts_with(&creds))
        .collect()
}

fn assert_files_clean(h: &Harness, when: &str) {
    let files = files_to_scan(h);
    assert!(
        files.iter().any(|p| p == &h.db),
        "{when}: the database is among the scanned files: {files:?}"
    );
    for p in files {
        let bytes = std::fs::read(&p).expect("read a file left by the commands");
        assert_clean(&format!("{when}: {}", p.display()), &bytes);
    }
}

fn credential_files_holding(h: &Harness, needle: &str) -> Vec<PathBuf> {
    files_under(&h.credentials_dir())
        .into_iter()
        .filter(|p| {
            std::fs::read(p)
                .map(|b| String::from_utf8_lossy(&b).contains(needle))
                .unwrap_or(false)
        })
        .collect()
}

#[test]
fn the_scanner_sees_a_planted_sentinel() {
    // A negative control: a scan that cannot fail proves nothing.
    for needle in NEEDLES {
        assert_eq!(leaks_in(format!("x {needle} y").as_bytes()), vec![needle]);
    }
    assert!(leaks_in(b"clean text, 1/2 and ya29").is_empty());
}

#[test]
fn a_whole_session_leaks_no_token_and_no_client_secret() {
    let mut h = harness();
    let mut seen = 0_usize;
    let mut keep = |label: &str, o: Output| {
        assert_output_clean(label, &o);
        seen += 1;
    };

    // Login, human then JSON (the second one overwrites the credential, as a re-login does).
    let o = h.login(EMAIL, &[]);
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    keep("login", o);
    assert_files_clean(&h, "after the first login");
    let o = h.login(EMAIL, &["--json"]);
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    keep("login --json", o);

    // The refresh token is where it belongs, and the access token was never persisted.
    assert!(
        !credential_files_holding(&h, REFRESH).is_empty(),
        "the sentinel refresh token must reach the plaintext test store (else this test proves nothing)"
    );
    assert!(
        credential_files_holding(&h, "SENTINEL_ACCESS").is_empty(),
        "the access token is never persisted (spec 03 section 0.4)"
    );
    assert!(credential_files_holding(&h, CLIENT_SECRET).is_empty());

    // The read commands, both modes.
    for (label, args) in [
        ("status", vec!["auth", "status"]),
        ("status --check", vec!["auth", "status", "--check"]),
        (
            "status --check --json",
            vec!["auth", "status", "--check", "--json"],
        ),
        ("folders", vec!["imap", "folders"]),
        ("folders --json", vec!["imap", "folders", "--json"]),
        ("examine", vec!["imap", "examine", "--special-use", "all"]),
        (
            "examine --json",
            vec!["imap", "examine", "--special-use", "all", "--json"],
        ),
    ] {
        let o = h.run(&args);
        assert_eq!(
            code(&o),
            0,
            "{label}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        keep(label, o);
    }
    let o = h
        .command(&["auth", "client", "--json"], false)
        .output()
        .expect("spawn");
    assert_eq!(code(&o), 0);
    keep("client --json", o);
    assert_files_clean(&h, "after the read commands");

    // Failures print errors: none of them may echo a credential.
    for (label, args) in [
        (
            "unknown mailbox",
            vec!["imap", "examine", "No/Such/Label", "--json"],
        ),
        (
            "unknown account",
            vec!["imap", "folders", "--email", "nobody@gmail.com", "--json"],
        ),
        (
            "invalid address",
            vec!["auth", "login", "--email", "nope", "--no-browser", "--json"],
        ),
        (
            "invalid address, human",
            vec!["auth", "logout", "--email", "nope"],
        ),
    ] {
        let o = h.run(&args);
        assert_ne!(code(&o), 0, "{label}");
        keep(label, o);
    }

    // Logout deletes the credential; later commands fail without echoing anything.
    let o = h.run(&["auth", "logout", "--email", EMAIL, "--json"]);
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    keep("logout --json", o);
    assert!(
        credential_files_holding(&h, REFRESH).is_empty(),
        "logout deletes the refresh token"
    );
    let o = h.run(&["imap", "folders", "--json"]);
    assert_eq!(code(&o), 6);
    keep("folders after logout", o);
    let o = h.run(&["imap", "folders"]);
    assert_eq!(code(&o), 6);
    keep("folders after logout, human", o);

    // And with the server gone.
    h.stop_gmail();
    let o = h.run(&["auth", "status", "--check", "--json"]);
    keep("status --check, server gone", o);
    assert_files_clean(&h, "at the end");
    drop(keep);
    assert!(seen >= 17, "{seen}");
}

#[test]
fn a_failed_login_leaks_nothing_either() {
    // The simulated browser never comes: the child is cancelled by its own timeout? No, too slow. Instead the
    // typed address differs from the account the user picks, which fails after the code exchange, when the
    // sentinel tokens already exist in the process.
    let mut cfg = FakeConfig::default()
        .locale(Locale::Fr)
        .client("fake-client-id", CLIENT_SECRET)
        .fixed_tokens(ACCESS, REFRESH)
        .account(FakeAccount::new(EMAIL))
        .account(FakeAccount::new("other@gmail.com"));
    cfg.consent_account = Some("other@gmail.com".to_owned());
    let h = Harness::start(cfg);
    for extra in [&[][..], &["--json"]] {
        let o = h.login(EMAIL, extra);
        assert_eq!(code(&o), 6, "{}", String::from_utf8_lossy(&o.stderr));
        assert_output_clean("failed login", &o);
    }
    assert!(!h.db.exists(), "nothing is saved");
    assert!(credential_files_holding(&h, REFRESH).is_empty());
    assert!(credential_files_holding(&h, "SENTINEL").is_empty());
}

fn app_password_harness() -> Harness {
    let account = FakeAccount::with_profile(EMAIL, Locale::Fr, Profile::Standard)
        .with_app_password(APP_PASSWORD);
    Harness::start(
        FakeConfig::default()
            .locale(Locale::Fr)
            .client("fake-client-id", CLIENT_SECRET)
            .app_passwords(true)
            .account(account),
    )
}

/// The files that must not hold the password: everything except the connection file and the plaintext test
/// credential folder (the one place the fake build keeps an app password, like the refresh token).
fn assert_app_password_files_clean(h: &Harness, when: &str) {
    for p in files_to_scan(h) {
        let bytes = std::fs::read(&p).expect("read a file left by the commands");
        assert_clean(&format!("{when}: {}", p.display()), &bytes);
    }
}

/// Spec 09 I63: an app password reaches the command through stdin and leaves nothing in an output, the
/// database or a side file, for a success, a refusal, a failed keyring, a bad shape, a crash and the later
/// commands (status, status --check, logout), in both output modes.
#[test]
fn an_app_password_login_leaks_the_password_nowhere_but_the_credential_store() {
    let h = app_password_harness();
    // Success, human then JSON (the second replaces the entry).
    for extra in [&[][..], &["--json"]] {
        let o = h.login_with_password(EMAIL, APP_PASSWORD_TYPED, extra);
        assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
        assert_output_clean("app-password login", &o);
    }
    assert_app_password_files_clean(&h, "after the login");
    assert!(
        !credential_files_holding(&h, APP_PASSWORD).is_empty(),
        "the fake password must reach the plaintext test store (else this test proves nothing)"
    );
    for args in [
        &["auth", "status"][..],
        &["auth", "status", "--check", "--json"],
        &["auth", "status", "--check"],
        &["imap", "folders", "--json"],
    ] {
        let o = h.run(args);
        assert_eq!(
            code(&o),
            0,
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert_output_clean(&format!("{args:?}"), &o);
    }
    h.gmail().assert_secret_not_logged(APP_PASSWORD);
    h.gmail().assert_no_password_login();
    assert_app_password_files_clean(&h, "after the commands");
    for args in [
        &["auth", "logout", "--email", EMAIL][..],
        &["auth", "logout", "--email", EMAIL, "--json"],
    ] {
        let o = h.run(args);
        assert_output_clean("logout", &o);
    }
    assert!(credential_files_holding(&h, APP_PASSWORD).is_empty());
}

#[test]
fn a_refused_or_malformed_app_password_leaks_nothing_either() {
    let h = app_password_harness();
    for extra in [&[][..], &["--json"]] {
        let o = h.login_with_password(EMAIL, WRONG_APP_PASSWORD, extra);
        assert_eq!(code(&o), 6, "{}", String::from_utf8_lossy(&o.stderr));
        assert_output_clean("refused password", &o);
    }
    // A bad shape that still holds the needle's text (a capital) and one that is too long.
    for line in [
        "SENTINELpassword1",
        &format!("{APP_PASSWORD}{}", "x".repeat(300)),
    ] {
        let o = h.login_with_password(EMAIL, line, &["--json"]);
        assert_eq!(code(&o), 2);
        assert_output_clean("bad shape", &o);
    }
    // A password as an argument: refused before clap, never echoed.
    let o = h.run(&[
        "auth",
        "login",
        "--email",
        EMAIL,
        "--app-password",
        APP_PASSWORD,
    ]);
    assert_eq!(code(&o), 2);
    assert_output_clean("argument", &o);
    h.gmail().assert_secret_not_logged(WRONG_APP_PASSWORD);
    assert_app_password_files_clean(&h, "after the refusals");
    assert!(!h.db.exists() || credential_files_holding(&h, WRONG_APP_PASSWORD).is_empty());
    assert!(credential_files_holding(&h, WRONG_APP_PASSWORD).is_empty());
}

#[test]
fn a_failed_keyring_write_leaks_nothing_and_keeps_nothing() {
    let h = app_password_harness();
    // A regular file where the store wants its folder: the write fails after the mailbox check passed.
    let folder = h.credentials_dir().join("app-passwords");
    std::fs::create_dir_all(h.credentials_dir()).expect("credentials folder");
    std::fs::write(&folder, b"not a folder").expect("blocker");
    for extra in [&[][..], &["--json"]] {
        let o = h.login_with_password(EMAIL, APP_PASSWORD, extra);
        assert_eq!(code(&o), 6, "{}", String::from_utf8_lossy(&o.stderr));
        assert_output_clean("failed keyring", &o);
    }
    assert_app_password_files_clean(&h, "after the failed keyring write");
    assert!(credential_files_holding(&h, APP_PASSWORD).is_empty());
    // The account row was not kept either.
    let accounts = h.run(&["auth", "status", "--json"]);
    assert_output_clean("status after the failure", &accounts);
}

#[test]
fn a_crash_in_the_middle_of_a_login_leaves_no_password_behind() {
    let cfg = FakeConfig::default()
        .locale(Locale::Fr)
        .app_passwords(true)
        .account(
            FakeAccount::with_profile(EMAIL, Locale::Fr, Profile::Standard)
                .with_app_password(APP_PASSWORD),
        );
    // Every answer waits, so the child is killed while the password is in its memory and on the wire.
    let h = Harness::start(cfg);
    h.gmail()
        .set_faults(vec![whosmailing_fake_imap::Fault::Delay(20_000)]);
    let running = h.spawn_password_login(EMAIL, APP_PASSWORD_TYPED, &["--json"]);
    std::thread::sleep(Duration::from_millis(1_500));
    let o = running.kill();
    assert_output_clean("killed login", &o);
    assert_app_password_files_clean(&h, "after the crash");
    assert!(credential_files_holding(&h, APP_PASSWORD).is_empty());
}

/// `auth client --import` (spec 08 P8): the client secret of the downloaded file reaches the one output file and
/// nothing else, whatever the outcome, in both output modes.
#[test]
fn importing_a_client_file_leaks_the_secret_nowhere_but_its_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let work = tmp.path().join("work dir");
    std::fs::create_dir_all(&work).expect("dir");
    let config = work.join("config");
    let good = work.join("good.json");
    let web = work.join("web.json");
    let flat = work.join("flat.json");
    std::fs::write(
        &good,
        format!(r#"{{"installed":{{"client_id":"id-1.apps.example","client_secret":"{CLIENT_SECRET}"}}}}"#),
    )
    .expect("write");
    std::fs::write(
        &web,
        format!(
            r#"{{"web":{{"client_id":"id-1.apps.example","client_secret":"{CLIENT_SECRET}"}}}}"#
        ),
    )
    .expect("write");
    std::fs::write(
        &flat,
        format!(r#"{{"client_id":"id-1.apps.example","client_secret":"{CLIENT_SECRET}"}}"#),
    )
    .expect("write");
    let run = |file: &std::path::Path, extra: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_whosmailing"))
            .args(["auth", "client", "--import"])
            .arg(file)
            .arg("--config-dir")
            .arg(&config)
            .args(extra)
            .env_remove("WHOSMAILING_GOOGLE_CLIENT_ID")
            .env_remove("WHOSMAILING_GOOGLE_CLIENT_SECRET")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("spawn")
    };
    for extra in [&[][..], &["--json"]] {
        assert_eq!(code(&run(&good, extra)), 0);
        assert_output_clean("import", &run(&good, extra));
        for refused in [&web, &flat] {
            let o = run(refused, extra);
            assert_eq!(code(&o), 2);
            assert_output_clean("refused import", &o);
        }
    }
    // The secret is in the one destination file and in the files the test wrote itself, nowhere else.
    let holders: Vec<PathBuf> = files_under(&work)
        .into_iter()
        .filter(|p| {
            std::fs::read(p).is_ok_and(|b| String::from_utf8_lossy(&b).contains(CLIENT_SECRET))
        })
        .collect();
    let expected = [good.clone(), web, flat, config.join("oauth-client.json")];
    for p in &holders {
        assert!(
            expected.contains(p),
            "unexpected file holds the secret: {}",
            p.display()
        );
    }
    assert!(holders.contains(&config.join("oauth-client.json")));
    // Debug and Display of the import API.
    let e = import_client_file(&good, &work.join("good.json").join("nope")).unwrap_err();
    let text = format!("{e} {e:?} {:?}", ImportError::Malformed);
    assert_clean("ImportError", text.as_bytes());
    let report = import_client_file(&good, &config).expect("import");
    assert_clean("ImportReport", format!("{report:?}").as_bytes());
}

/// Every `Debug` and `Display` text of the engine API's values built around the sentinels.
fn formatted_values(h: &Harness) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut add = |name: &str, text: String| out.push((name.to_owned(), text));

    let secret = Secret::new(ACCESS);
    add("Secret", format!("{secret:?}"));
    let client = OAuthClient {
        id: "0123456789-abcdefgh.example".to_owned(),
        secret: Secret::new(CLIENT_SECRET),
    };
    add("OAuthClient", format!("{client:?}"));
    let token = AccessToken {
        secret: Secret::new(ACCESS),
        expires_at: Instant::now() + Duration::from_secs(3599),
    };
    add("AccessToken", format!("{token:?}"));
    let grant = Grant {
        refresh_token: Secret::new(REFRESH),
        access_token: token.clone(),
        scope: "https://mail.google.com/".to_owned(),
    };
    add("Grant", format!("{grant:?}"));
    let xoauth2 = Xoauth2 {
        user: EMAIL.to_owned(),
        access_token: Secret::new(ACCESS),
    };
    add("Xoauth2", format!("{xoauth2:?}"));
    // Step 9: the app password and everything that can hold it.
    let app_password = whosmailing_auth::AppPassword::parse(APP_PASSWORD).expect("16 letters");
    add("AppPassword", format!("{app_password:?}"));
    let app_secret = app_password.into_secret();
    add("AppPassword Secret", format!("{app_secret:?}"));
    let plain = whosmailing_imap::ImapCredentials::AppPassword {
        user: EMAIL.to_owned(),
        password: app_secret,
    };
    add("ImapCredentials", format!("{plain:?}"));
    add(
        "KeyringStore app passwords",
        format!("{:?}", whosmailing_auth::KeyringStore::for_app_passwords()),
    );
    for e in [
        whosmailing_auth::AppPasswordError::TooLong,
        whosmailing_auth::AppPasswordError::WrongLength,
        whosmailing_auth::AppPasswordError::NotLowercaseLetters,
    ] {
        add("AppPasswordError", format!("{e:?} {e}"));
        let engine = EngineError::AppPasswordFormat(e);
        add(
            "EngineError AppPasswordFormat",
            format!("{engine:?} {engine}"),
        );
        let wire = engine.to_backend_error();
        add("BackendError AppPasswordFormat", format!("{wire:?}"));
    }
    let rejected = EngineError::AppPasswordRejected;
    add(
        "EngineError AppPasswordRejected",
        format!("{rejected:?} {rejected}"),
    );
    add(
        "BackendError AppPasswordRejected",
        format!("{:?}", rejected.to_backend_error()),
    );

    let endpoints = h.endpoints();
    add("Endpoints", format!("{endpoints:?}"));
    if let Ok(flow) = whosmailing_auth::LoginFlow::new(client.clone(), endpoints.clone()) {
        add("LoginFlow", format!("{flow:?}"));
        if let Ok(email) = AccountEmail::parse(EMAIL)
            && let Ok(pending) = h.rt.block_on(flow.begin(&email))
        {
            add("PendingLogin", format!("{pending:?}"));
        }
    }
    if let Ok(provider) =
        whosmailing_auth::TokenProvider::new(client, endpoints, Arc::new(MemoryStore::new()))
    {
        add("TokenProvider", format!("{provider:?}"));
    }
    add("MemoryStore", format!("{:?}", MemoryStore::new()));
    add(
        "PlaintextFileStore",
        format!(
            "{:?}",
            whosmailing_auth::testing::PlaintextFileStore::new(h.credentials_dir())
        ),
    );

    // The error enums: every known variant, Debug and Display.
    let auth_errors = [
        AuthError::NotConfigured(ConfigProblem::Missing),
        AuthError::NotConfigured(ConfigProblem::Incomplete),
        AuthError::NotConfigured(ConfigProblem::WrongClientType),
        AuthError::NotConfigured(ConfigProblem::Malformed),
        AuthError::NotConfigured(ConfigProblem::TooLarge),
        AuthError::Busy,
        AuthError::BrowserUnavailable,
        AuthError::Denied,
        AuthError::Cancelled,
        AuthError::TimedOut { secs: 300 },
        AuthError::Redirect(RedirectProblem::BindFailed),
        AuthError::Redirect(RedirectProblem::Flooded),
        AuthError::Redirect(RedirectProblem::Provider),
        AuthError::Redirect(RedirectProblem::Malformed),
        AuthError::TokenExchange(TokenProblem::Rejected("invalid_grant")),
        AuthError::TokenExchange(TokenProblem::MissingRefreshToken),
        AuthError::TokenExchange(TokenProblem::MissingScope),
        AuthError::TokenExchange(TokenProblem::TooLarge),
        AuthError::TokenExchange(TokenProblem::Malformed),
        AuthError::Revoked,
        AuthError::Network(NetError::Dns),
        AuthError::Network(NetError::Connect),
        AuthError::Network(NetError::Timeout),
        AuthError::Network(NetError::Tls(TlsKind::UnknownIssuer)),
        AuthError::Keyring(KeyringProblem::Unavailable),
        AuthError::Keyring(KeyringProblem::BadValue),
        AuthError::Keyring(KeyringProblem::TooLong),
        AuthError::Keyring(KeyringProblem::Other),
    ];
    for e in auth_errors {
        let name = format!("AuthError {}", e.code());
        add(&format!("{name} Debug"), format!("{e:?}"));
        add(&format!("{name} Display"), e.to_string());
        let engine = EngineError::Auth(e);
        add(&format!("{name} EngineError Debug"), format!("{engine:?}"));
        add(&format!("{name} EngineError Display"), engine.to_string());
        let wire = engine.to_backend_error();
        add(&format!("{name} BackendError"), format!("{wire:?}"));
    }
    let imap_errors = [
        ImapError::Network(NetError::Closed),
        ImapError::Network(NetError::InvalidName),
        ImapError::Timeout { op: "command" },
        ImapError::AuthRejected,
        ImapError::MissingCapability("SPECIAL-USE"),
        ImapError::Protocol("unexpected response"),
        ImapError::TooLarge("line"),
        ImapError::ServerBye,
        ImapError::No,
        ImapError::Refused("write"),
    ];
    for e in imap_errors {
        let name = format!("ImapError {}", e.code());
        add(&format!("{name} Debug"), format!("{e:?}"));
        add(&format!("{name} Display"), e.to_string());
        let engine = EngineError::Imap(e);
        add(&format!("{name} EngineError Debug"), format!("{engine:?}"));
        add(&format!("{name} EngineError Display"), engine.to_string());
    }
    for e in [
        EngineError::AccountNotFound,
        EngineError::InvalidEmail,
        EngineError::Internal("a static text"),
    ] {
        add(&format!("EngineError {}", e.code()), format!("{e:?} / {e}"));
    }
    out
}

#[test]
fn debug_and_display_of_the_engine_api_never_show_a_secret() {
    let h = harness();
    let values = formatted_values(&h);
    assert!(
        values.len() >= 100,
        "the list of formatted values shrank: {}",
        values.len()
    );
    for (name, text) in &values {
        assert_clean(name, text.as_bytes());
    }
    // The control: the redacted forms really are what is printed, not an empty string.
    let secret = values
        .iter()
        .find(|(n, _)| n == "Secret")
        .map(|(_, t)| t.as_str());
    assert_eq!(secret, Some("Secret(<redacted>)"));
}
