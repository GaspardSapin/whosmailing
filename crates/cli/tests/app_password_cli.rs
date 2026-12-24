//! Black-box checks of `whosmailing auth login --app-password-stdin` against the fake Gmail (spec 09 section 10,
//! I62, I66, I67): the happy path, one attempt after a refusal, a bad shape that touches nothing, status and
//! logout. The password is always the fake's constant; nothing here reaches the Internet.
//!
//! Built only with the cargo feature `fake-endpoints`.

mod support;

use support::{Harness, code, err_code, files_under, ok_json};
use whosmailing_fake_imap::{FakeAccount, FakeConfig, Locale, Profile};

const EMAIL: &str = "me@gmail.com";
/// The password the fake accepts for `EMAIL`: 16 letters, an obvious constant.
const GOOD: &str = "fakepasswordtest";
/// A well-formed password the fake refuses.
const WRONG: &str = "wrongpasswordtry";

fn harness() -> Harness {
    Harness::start(
        FakeConfig::default()
            .locale(Locale::Fr)
            .app_passwords(true)
            .account(
                FakeAccount::with_profile(EMAIL, Locale::Fr, Profile::Standard)
                    .with_app_password(GOOD),
            ),
    )
}

fn app_password_files(h: &Harness) -> Vec<std::path::PathBuf> {
    files_under(&h.credentials_dir().join("app-passwords"))
}

#[test]
fn a_login_by_stdin_saves_the_account_with_the_app_password_method_and_no_client() {
    let h = harness();
    // Typed the way Google shows it: four groups.
    let o = h.login_with_password(EMAIL, "fake pass word test", &["--json"]);
    let v = ok_json(&o);
    assert_eq!(v["account"]["method"], "appPassword");
    assert_eq!(v["account"]["credentials"], "present");
    assert_eq!(v["clientSource"], "none");
    assert_eq!(v["createdDatabase"], true);
    assert_eq!(h.gmail().auth_attempts(), 1, "one authentication");
    assert_eq!(
        app_password_files(&h).len(),
        1,
        "the entry is in the app-password store"
    );
    h.gmail().assert_no_password_login();
    h.gmail().assert_secret_not_logged(GOOD);

    // `auth status`: the method, and no attempt without --check.
    let before = h.gmail().auth_attempts();
    let status = ok_json(&h.run(&["auth", "status", "--json"]));
    assert_eq!(status["accounts"][0]["account"]["method"], "appPassword");
    assert!(status["accounts"][0]["token"].is_null());
    assert_eq!(
        h.gmail().auth_attempts(),
        before,
        "status alone sends nothing"
    );
    let human = h.run(&["auth", "status"]);
    assert!(String::from_utf8_lossy(&human.stdout).contains("app password"));
    // --check: exactly one authentication, valid, no expiry.
    let checked = ok_json(&h.run(&["auth", "status", "--check", "--json"]));
    assert_eq!(checked["accounts"][0]["token"]["valid"], true);
    assert!(checked["accounts"][0]["token"]["expiresInSecs"].is_null());
    assert_eq!(h.gmail().auth_attempts(), before + 1);
    h.gmail().assert_read_only();
}

#[test]
fn logout_deletes_the_entry_says_it_cannot_revoke_and_names_where_to_remove_it() {
    let h = harness();
    ok_json(&h.login_with_password(EMAIL, GOOD, &["--json"]));
    let o = h.run(&["auth", "logout", "--email", EMAIL, "--json"]);
    let v = ok_json(&o);
    assert_eq!(v["method"], "appPassword");
    assert_eq!(v["revoked"], false);
    assert_eq!(v["credentialsDeleted"], true);
    let note = String::from_utf8_lossy(&o.stderr);
    assert!(note.contains("cannot revoke an app password"), "{note}");
    assert!(note.contains("App passwords"), "{note}");
    assert!(app_password_files(&h).is_empty());
    let human = h.run(&["auth", "logout", "--email", EMAIL]);
    // The account is already signed out; the second run still ends cleanly or says so, never a revoke claim.
    assert!(!String::from_utf8_lossy(&human.stdout).contains("access revoked at Google: yes"));
}

#[test]
fn a_refused_password_is_exit_6_after_exactly_one_attempt_and_saves_nothing() {
    let h = harness();
    let o = h.login_with_password(EMAIL, WRONG, &["--json"]);
    assert_eq!(code(&o), 6, "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(err_code(&o), "appPasswordRejected");
    assert_eq!(h.gmail().auth_attempts(), 1, "no retry");
    assert!(app_password_files(&h).is_empty(), "nothing was kept");
    h.gmail().assert_no_password_login();
    h.gmail().assert_secret_not_logged(WRONG);
    let accounts = ok_json(&h.run(&["auth", "status", "--json"]));
    assert!(accounts["accounts"].as_array().is_some_and(Vec::is_empty));
}

#[test]
fn a_bad_shape_is_exit_2_and_touches_nothing() {
    let h = harness();
    for line in [
        "ABCDEFGHIJKLMNOP",
        "short",
        "abcdefghijklmno1",
        &"a".repeat(300),
    ] {
        let o = h.login_with_password(EMAIL, line, &["--json"]);
        assert_eq!(code(&o), 2, "{}", String::from_utf8_lossy(&o.stderr));
        assert_eq!(err_code(&o), "appPasswordFormat");
        let stderr = String::from_utf8_lossy(&o.stderr);
        assert!(
            stderr.contains("never type your real Google password"),
            "{stderr}"
        );
        assert!(!stderr.contains("ABCDEFGHIJKLMNOP") && !stderr.contains("abcdefghijklmno1"));
    }
    assert_eq!(h.gmail().auth_attempts(), 0, "nothing was sent");
    assert!(!h.db.exists(), "no database was created");
    assert!(app_password_files(&h).is_empty());
    // No line at all.
    let o = h.login_with_password(EMAIL, "", &["--json"]);
    assert_eq!(code(&o), 2);
}

#[test]
fn the_flags_exclude_each_other_and_a_password_is_never_an_argument() {
    let h = harness();
    for extra in [&["--app-password-prompt"][..], &["--no-browser"]] {
        let o = h.login_with_password(EMAIL, GOOD, extra);
        assert_eq!(code(&o), 2, "{extra:?}");
    }
    let o = h.run(&["auth", "login", "--email", EMAIL, "--app-password", GOOD]);
    assert_eq!(code(&o), 2);
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(!all.contains(GOOD), "the typed password was echoed: {all}");
    let o = h.run(&[
        "auth",
        "login",
        "--email",
        EMAIL,
        &format!("--app-password={GOOD}"),
    ]);
    assert_eq!(code(&o), 2);
    assert!(!String::from_utf8_lossy(&o.stderr).contains(GOOD));
    let o = h.run(&["auth", "login", "--email", EMAIL, GOOD]);
    assert_eq!(code(&o), 2);
    assert!(!String::from_utf8_lossy(&o.stderr).contains(GOOD));
    assert_eq!(h.gmail().auth_attempts(), 0);
}

#[test]
fn a_terminal_is_refused_by_stdin_mode_and_a_pipe_by_prompt_mode() {
    // Without a terminal (the tests' stdin is a pipe or null) the prompt cannot run: exit 2, nothing sent.
    let h = harness();
    let o = h.run(&["auth", "login", "--email", EMAIL, "--app-password-prompt"]);
    assert_eq!(code(&o), 2, "{}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stderr).contains("needs a terminal"));
    assert_eq!(h.gmail().auth_attempts(), 0);
}

#[test]
fn a_missing_app_password_is_not_explained_as_an_expired_google_sign_in() {
    let h = harness();
    ok_json(&h.login_with_password(EMAIL, GOOD, &["--json"]));
    for file in app_password_files(&h) {
        std::fs::remove_file(file).expect("remove the saved password");
    }
    for args in [
        &["scan", "--json"][..],
        &["imap", "folders", "--json"],
        &["imap", "examine", "INBOX", "--json"],
    ] {
        let o = h.run(args);
        assert_eq!(
            code(&o),
            6,
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert_eq!(err_code(&o), "authRevoked", "{args:?}");
        let text = String::from_utf8_lossy(&o.stderr);
        assert!(text.contains("--app-password-prompt"), "{args:?}: {text}");
        assert!(
            !text.contains("7 days") && !text.contains("Testing"),
            "{args:?}: {text}"
        );
    }
}

#[test]
fn a_database_file_that_does_not_exist_is_named_as_such() {
    let h = harness();
    assert!(!h.db.exists());
    for args in [
        &["scan", "--json"][..],
        &["sync", "--json"],
        &["attachments", "--json"],
        &["trash", "status", "--json"],
        &["trash", "apply", "--batch", "1", "--json"],
        &["trash", "discard", "--batch", "1", "--json"],
    ] {
        let o = h.run(args);
        assert_eq!(
            code(&o),
            3,
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        let text = String::from_utf8_lossy(&o.stderr);
        assert!(
            text.contains("database file does not exist"),
            "{args:?}: {text}"
        );
        assert!(text.contains("auth login"), "{args:?}: {text}");
        assert!(!h.db.exists(), "{args:?} created a database");
    }
}
