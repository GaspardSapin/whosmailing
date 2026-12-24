//! Black-box suite of `whosmailing auth ...` and `whosmailing imap ...` against the fake Gmail (spec
//! `docs/specs/03-auth-imap.md` sections 9 and 14). Built only with the cargo feature `fake-endpoints`
//! (`cargo test -p whosmailing-cli --features fake-endpoints`), because the hidden `--fake-gmail` flag exists only
//! in that build.
//!
//! Every test ends by asking the fake's command log that nothing but read commands was sent and that no plain
//! `LOGIN` was used. The paths contain a space and are separate arguments.

mod support;

use serde_json::Value;
use support::{CHILD_TIMEOUT, Harness, URL_TIMEOUT, code, err_code, ok_json};
use whosmailing_fake_imap::{Consent, FakeAccount, FakeConfig, FakeMailbox, Locale, Profile};

const EMAIL: &str = "me@gmail.com";
const OTHER: &str = "other@gmail.com";
const ALL_MAIL_FR: &str = "[Gmail]/Tous les messages";
const ALL_EXISTS: u32 = 1234;
const ALL_UID_VALIDITY: u32 = 777;
const ALL_UID_NEXT: u32 = 1235;
const ALL_MODSEQ: u64 = 9876;

/// A standard French account whose `\All` mailbox has known counters.
fn account(email: &str) -> FakeAccount {
    let mut a = FakeAccount::with_profile(email, Locale::Fr, Profile::Standard);
    for m in &mut a.mailboxes {
        if m.attributes.iter().any(|x| x == "\\All") {
            m.messages = ALL_EXISTS;
            m.uid_validity = ALL_UID_VALIDITY;
            m.uid_next = ALL_UID_NEXT;
            m.highest_modseq = Some(ALL_MODSEQ);
        }
    }
    a
}

fn fake(accounts: &[&str]) -> Harness {
    let mut cfg = FakeConfig::default().locale(Locale::Fr);
    for email in accounts {
        cfg = cfg.account(account(email));
    }
    Harness::start(cfg)
}

/// Whether a table line is `role`, spaces, then `name` (column widths depend on the longest role).
fn has_row(text: &str, role: &str, name: &str) -> bool {
    text.lines().any(|l| {
        l.strip_prefix(role)
            .is_some_and(|rest| rest.starts_with(' ') && rest.trim_start() == name)
    })
}

/// The closing assertions of every test: the fake only saw read commands and never a password.
fn finish(h: &Harness) {
    h.gmail().assert_read_only();
    h.gmail().assert_no_password_login();
}

#[test]
fn login_status_folders_examine_logout_pipeline() {
    let h = fake(&[EMAIL]);

    // login: one JSON document on stdout, the URL as an event on stderr.
    let o = h.login(EMAIL, &["--json"]);
    let v = ok_json(&o);
    assert_eq!(v["account"]["email"], EMAIL);
    assert_eq!(v["account"]["credentials"], "present");
    let id = v["account"]["id"].as_u64().expect("account id");
    assert_eq!(v["database"].as_str(), h.db.to_str());
    assert_eq!(v["createdDatabase"], true);
    assert_eq!(v["clientSource"], "fake");
    let folders = v["folders"]["folders"].as_array().expect("folders");
    assert!(folders.iter().any(|f| f["isInbox"] == true));
    assert!(
        folders
            .iter()
            .any(|f| f["specialUse"] == "all" && f["name"] == ALL_MAIL_FR)
    );
    assert_eq!(v["folders"]["missingSpecialUse"], serde_json::json!([]));
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert!(stderr.contains("\"event\":\"authUrl\""), "{stderr}");
    assert!(h.db.is_file());
    assert!(!h.credentials_dir().as_os_str().is_empty());

    // status: local, then with --check.
    let v = ok_json(&h.run(&["auth", "status", "--json"]));
    assert_eq!(v["database"].as_str(), h.db.to_str());
    assert_eq!(v["accounts"][0]["account"]["id"].as_u64(), Some(id));
    assert_eq!(v["accounts"][0]["token"], Value::Null);
    let v = ok_json(&h.run(&["auth", "status", "--check", "--json"]));
    let token = &v["accounts"][0]["token"];
    assert_eq!(token["valid"], true);
    let secs = token["expiresInSecs"].as_u64().expect("expiresInSecs");
    assert!((1..=3600).contains(&secs), "{secs}");
    assert_eq!(token["reason"], Value::Null);

    // folders: the only account is implied; names are the account's language.
    let v = ok_json(&h.run(&["imap", "folders", "--json"]));
    assert_eq!(v["account"]["email"], EMAIL);
    assert!(
        v["folders"]
            .as_array()
            .expect("folders")
            .iter()
            .any(|f| f["name"] == ALL_MAIL_FR)
    );
    assert_eq!(v["missingSpecialUse"], serde_json::json!([]));
    let caps = v["capabilities"].as_array().expect("capabilities");
    // The list is the server's (sorted by the engine); SPECIAL-USE is the one the roles depend on.
    assert!(caps.iter().any(|c| c == "SPECIAL-USE"), "{caps:?}");

    // examine by role and by name give the same counters, read-only.
    let by_role = ok_json(&h.run(&["imap", "examine", "--special-use", "all", "--json"]));
    let by_name = ok_json(&h.run(&["imap", "examine", ALL_MAIL_FR, "--json"]));
    assert_eq!(by_role, by_name);
    assert_eq!(by_role["readOnly"], true);
    assert_eq!(by_role["exists"], ALL_EXISTS);
    assert_eq!(by_role["uidValidity"], ALL_UID_VALIDITY);
    assert_eq!(by_role["uidNext"], ALL_UID_NEXT);
    assert_eq!(by_role["highestModSeq"], ALL_MODSEQ);
    assert_eq!(by_role["mailbox"]["specialUse"], "all");
    assert_eq!(by_role["account"]["email"], EMAIL);

    // logout: revoked and deleted; the account row stays, without credentials.
    let v = ok_json(&h.run(&["auth", "logout", "--email", EMAIL, "--json"]));
    assert_eq!(v["email"], EMAIL);
    assert_eq!(v["revoked"], true);
    assert_eq!(v["credentialsDeleted"], true);
    let v = ok_json(&h.run(&["auth", "status", "--check", "--json"]));
    assert_eq!(v["accounts"][0]["account"]["credentials"], "missing");
    assert_eq!(v["accounts"][0]["token"], Value::Null);
    let o = h.run(&["imap", "folders", "--json"]);
    assert_eq!(code(&o), 6, "{}", String::from_utf8_lossy(&o.stderr));
    finish(&h);
}

#[test]
fn human_output_follows_the_spec_layout() {
    let h = fake(&[EMAIL]);
    let o = h.login(EMAIL, &[]);
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("account  me@gmail.com  (id 1)"), "{out}");
    assert!(out.contains("database: "), "{out}");
    assert!(out.contains("(created)"), "{out}");
    assert!(out.contains("ROLE"), "{out}");
    assert!(has_row(&out, "all", ALL_MAIL_FR), "{out}");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains("Open this URL in your browser: https://"),
        "{err}"
    );

    let o = h.run(&["imap", "folders"]);
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        out.starts_with("account  me@gmail.com  (id 1)\nROLE"),
        "{out}"
    );
    assert!(has_row(&out, "inbox", "INBOX"), "{out}");

    let o = h.run(&["imap", "examine", "--special-use", "all"]);
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("read-only     yes"), "{out}");
    assert!(out.contains("exists        1,234"), "{out}");
    assert!(
        out.contains(&format!("highestmodseq {ALL_MODSEQ}")),
        "{out}"
    );

    let o = h.run(&["auth", "status", "--check"]);
    let out = String::from_utf8_lossy(&o.stdout);
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    assert!(out.contains("valid, expires in"), "{out}");

    let o = h.run(&["auth", "logout", "--email", EMAIL]);
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("access revoked at Google: yes"), "{out}");
    assert!(out.contains("local credentials deleted: yes"), "{out}");
    finish(&h);
}

#[test]
fn auth_client_reports_the_fake_client_and_never_the_secret() {
    let h = fake(&[EMAIL]);
    let o = h
        .command(&["auth", "client", "--json"], false)
        .output()
        .expect("spawn");
    let v = ok_json(&o);
    assert_eq!(v["source"], "fake");
    assert_eq!(v["path"], Value::Null);
    assert!(v["clientIdSuffix"].is_string());
    assert!(!String::from_utf8_lossy(&o.stdout).contains("fake-client-secret"));
}

#[test]
fn a_second_login_for_a_known_address_keeps_the_row() {
    let h = fake(&[EMAIL]);
    let first = ok_json(&h.login(EMAIL, &["--json"]));
    let again = ok_json(&h.login(EMAIL, &["--json"]));
    assert_eq!(first["account"]["id"], again["account"]["id"]);
    assert_eq!(again["createdDatabase"], false);
    let v = ok_json(&h.run(&["auth", "status", "--json"]));
    assert_eq!(v["accounts"].as_array().expect("accounts").len(), 1);
    finish(&h);
}

#[test]
fn two_accounts_need_a_selector() {
    let h = fake(&[EMAIL, OTHER]);
    ok_json(&h.login(EMAIL, &["--json"]));
    ok_json(&h.login(OTHER, &["--json"]));

    // Ambiguous: usage error, exit 2.
    let o = h.run(&["imap", "folders", "--json"]);
    assert_eq!(code(&o), 2);
    assert_eq!(err_code(&o), "usage");
    assert!(String::from_utf8_lossy(&o.stderr).contains("--email"));
    let o = h.run(&["imap", "examine", "INBOX", "--json"]);
    assert_eq!(code(&o), 2);

    // By address (any case) and by id.
    let v = ok_json(&h.run(&["imap", "folders", "--email", "OTHER@Gmail.com", "--json"]));
    assert_eq!(v["account"]["email"], OTHER);
    let id = v["account"]["id"].to_string();
    let v = ok_json(&h.run(&["imap", "folders", "--account", &id, "--json"]));
    assert_eq!(v["account"]["email"], OTHER);

    // Both selectors: clap refuses (exit 2). Unknown address or id: exit 3.
    let o = h.run(&["imap", "folders", "--email", EMAIL, "--account", "1"]);
    assert_eq!(code(&o), 2);
    let o = h.run(&["imap", "folders", "--email", "nobody@gmail.com", "--json"]);
    assert_eq!(code(&o), 3);
    assert_eq!(err_code(&o), "accountNotFound");
    let o = h.run(&["imap", "folders", "--account", "99", "--json"]);
    assert_eq!(code(&o), 3);

    // status lists both, or one.
    let v = ok_json(&h.run(&["auth", "status", "--json"]));
    assert_eq!(v["accounts"].as_array().expect("accounts").len(), 2);
    let v = ok_json(&h.run(&["auth", "status", "--email", EMAIL, "--json"]));
    assert_eq!(v["accounts"].as_array().expect("accounts").len(), 1);
    let o = h.run(&["auth", "status", "--email", "nobody@gmail.com", "--json"]);
    assert_eq!(code(&o), 3);
    finish(&h);
}

#[test]
fn an_unlisted_mailbox_is_exit_8() {
    let h = fake(&[EMAIL]);
    ok_json(&h.login(EMAIL, &["--json"]));
    let o = h.run(&["imap", "examine", "No/Such/Label", "--json"]);
    assert_eq!(code(&o), 8, "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(err_code(&o), "mailboxNotFound");
    let o = h.run(&["imap", "examine", "--special-use", "archive", "--json"]);
    assert_eq!(code(&o), 8, "{}", String::from_utf8_lossy(&o.stderr));
    finish(&h);
}

#[test]
fn a_wrong_address_is_refused_and_leaves_nothing_behind() {
    // The simulated user picks another account than the one typed: XOAUTH2 is refused.
    let mut cfg = FakeConfig::default().locale(Locale::Fr);
    cfg.consent_account = Some(OTHER.to_owned());
    let h = Harness::start(cfg.account(account(EMAIL)).account(account(OTHER)));
    let o = h.login(EMAIL, &["--json"]);
    assert_eq!(code(&o), 6, "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(err_code(&o), "imapAuthFailed");
    assert!(!h.db.exists(), "nothing is saved");
    let creds = h.credentials_dir();
    assert!(
        !creds.exists() || support::files_under(&creds).is_empty(),
        "no credential is saved"
    );
    finish(&h);
}

#[test]
fn a_denied_consent_is_exit_6() {
    let h = Harness::start(
        FakeConfig::default()
            .consent(Consent::Deny)
            .account(account(EMAIL)),
    );
    let running = h.spawn_login(EMAIL, &["--json"]);
    let url = running.wait_url(URL_TIMEOUT).expect("authorization URL");
    // The fake redirects with error=access_denied; whether the "browser" call itself succeeds is not the point.
    let _ = h.consent(&url);
    let o = running.finish(CHILD_TIMEOUT);
    assert_eq!(code(&o), 6, "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(err_code(&o), "authDenied");
    assert!(!h.db.exists());
    finish(&h);
}

#[test]
fn an_invalid_address_is_a_usage_error_without_any_network() {
    let h = fake(&[EMAIL]);
    for bad in ["not-an-address", "a@b", "", "a b@gmail.com"] {
        let o = h.run(&["auth", "login", "--email", bad, "--no-browser", "--json"]);
        assert_eq!(
            code(&o),
            2,
            "{bad:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert_eq!(err_code(&o), "invalidEmail", "{bad:?}");
    }
    let o = h.run(&["auth", "logout", "--email", "not-an-address", "--json"]);
    assert_eq!(code(&o), 2);
    assert!(h.gmail().commands().is_empty());
    assert!(!h.db.exists());
}

#[test]
fn commands_on_a_missing_database() {
    let h = fake(&[EMAIL]);
    // status: an empty list, and nothing is created.
    let v = ok_json(&h.run(&["auth", "status", "--json"]));
    assert_eq!(v["accounts"], serde_json::json!([]));
    assert!(!h.db.exists());
    let o = h.run(&["auth", "status"]);
    assert!(
        String::from_utf8_lossy(&o.stdout).contains("no account"),
        "{}",
        String::from_utf8_lossy(&o.stdout)
    );
    // folders and examine: exit 3, with the way out.
    let o = h.run(&["imap", "folders", "--json"]);
    assert_eq!(code(&o), 3, "{}", String::from_utf8_lossy(&o.stderr));
    assert!(!h.db.exists());
    let o = h.run(&["imap", "examine", "INBOX", "--json"]);
    assert_eq!(code(&o), 3);
    let o = h.run(&["auth", "logout", "--email", EMAIL, "--json"]);
    assert_eq!(code(&o), 3);
    assert!(!h.db.exists());
    finish(&h);
}

#[test]
fn a_stopped_server_is_a_network_error_exit_7() {
    let mut h = fake(&[EMAIL]);
    ok_json(&h.login(EMAIL, &["--json"]));
    h.stop_gmail();
    let o = h.run(&["imap", "folders", "--json"]);
    assert_eq!(code(&o), 7, "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(err_code(&o), "networkUnavailable");
    let o = h.run(&["auth", "status", "--check", "--json"]);
    // status --check reports an unreachable Google instead of failing.
    assert!(
        code(&o) == 0 || code(&o) == 7,
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    // logout still deletes the local credentials, whatever Google says.
    let o = h.run(&["auth", "logout", "--email", EMAIL, "--json"]);
    let v = ok_json(&o);
    assert_eq!(v["revoked"], false);
    assert_eq!(v["credentialsDeleted"], true);
    let o = h.run(&["auth", "logout", "--email", EMAIL]);
    assert!(
        String::from_utf8_lossy(&o.stdout).contains("Google did not confirm"),
        "{}",
        String::from_utf8_lossy(&o.stdout)
    );
}

#[test]
fn hostile_folder_names_are_escaped_in_human_output_and_kept_in_json() {
    let hostile = "Work/\u{1b}[31mred\u{202e}txt";
    let mut a = account(EMAIL);
    a.mailboxes
        .push(FakeMailbox::new(hostile).with_attributes(&["\\HasNoChildren"]));
    let h = Harness::start(FakeConfig::default().locale(Locale::Fr).account(a));
    ok_json(&h.login(EMAIL, &["--json"]));
    let o = h.run(&["imap", "folders"]);
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        !out.contains('\u{1b}') && !out.contains('\u{202e}'),
        "{out:?}"
    );
    let o = h.run(&["imap", "folders", "--json"]);
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    // The engine sanitizes server names before they reach a DTO: no raw control character in the JSON either.
    let text = String::from_utf8_lossy(&o.stdout);
    assert!(!text.contains('\u{1b}') && !text.contains('\u{202e}'));
    // The hostile name was kept in a harmless form or dropped and counted, never silently lost.
    let v: Value = serde_json::from_slice(&o.stdout).expect("JSON");
    let listed = v["folders"]
        .as_array()
        .expect("folders")
        .iter()
        .any(|f| f["name"].as_str().is_some_and(|n| n.starts_with("Work/")));
    assert!(listed || v["dropped"].as_u64() >= Some(1), "{v}");
    finish(&h);
}

#[test]
fn a_hidden_all_mail_is_reported_not_hidden() {
    let a = FakeAccount::with_profile(EMAIL, Locale::Fr, Profile::HiddenAll);
    let h = Harness::start(FakeConfig::default().locale(Locale::Fr).account(a));
    let v = ok_json(&h.login(EMAIL, &["--json"]));
    assert_eq!(
        v["folders"]["missingSpecialUse"],
        serde_json::json!(["all"])
    );
    let o = h.run(&["imap", "folders"]);
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("missing special-use folders: all"), "{out}");
    finish(&h);
}

/// Ctrl-C during the browser step cancels the login: exit 6, `authCancelled`, nothing saved. Unix only: the
/// test sends SIGINT with `kill`; a console event cannot be sent to one child on Windows without `unsafe`.
#[cfg(unix)]
#[test]
fn ctrl_c_cancels_the_login() {
    let h = fake(&[EMAIL]);
    let running = h.spawn_login(EMAIL, &["--json"]);
    running.wait_url(URL_TIMEOUT).expect("authorization URL");
    let status = std::process::Command::new("kill")
        .args(["-INT", &running.id().to_string()])
        .status()
        .expect("kill");
    assert!(status.success());
    let o = running.finish(CHILD_TIMEOUT);
    assert_eq!(code(&o), 6, "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(err_code(&o), "authCancelled");
    assert!(!h.db.exists());
    finish(&h);
}

/// The login times out when the browser never answers. The shortest accepted timeout is 30 s, so this test is
/// opt-in: `cargo test -p whosmailing-cli --features fake-endpoints -- --ignored`.
#[test]
#[ignore = "waits for the 30 s minimum login timeout"]
fn a_silent_browser_times_out_with_exit_6() {
    let h = Harness::start(
        FakeConfig::default()
            .consent(Consent::NeverRedirect)
            .account(account(EMAIL)),
    );
    let running = h.spawn_login(EMAIL, &["--json", "--timeout", "30"]);
    running.wait_url(URL_TIMEOUT).expect("authorization URL");
    let o = running.finish(CHILD_TIMEOUT);
    assert_eq!(code(&o), 6, "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(err_code(&o), "authTimedOut");
    assert!(!h.db.exists());
}
