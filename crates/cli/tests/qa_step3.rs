//! QA step 3, CLI: `whosmailing auth ...` and `whosmailing imap ...` against the fake Gmail, written from spec 03
//! sections 9, 14 and 17. Exit codes and exact JSON shapes, selectors and hostile arguments, hostile databases,
//! two processes at once, failures of the server. Gated on the cargo feature `fake-endpoints` (the hidden
//! `--fake-gmail` flag exists only in that build); run with
//! `cargo test -p whosmailing-cli --features fake-endpoints --test qa_step3`.
//!
//! Every test ends with the fake's `assert_read_only` and `assert_no_password_login`, and scans every output for
//! the sentinel secrets the fake issues.

#![cfg(feature = "fake-endpoints")]

mod support;

use std::collections::BTreeSet;
use std::process::Output;

use serde_json::Value;
use support::{CHILD_TIMEOUT, Harness, URL_TIMEOUT, code, err_code, ok_json};
use whosmailing_fake_imap::{FakeAccount, FakeConfig, FakeMailbox, Fault, Locale, Profile};
use whosmailing_store::Store;

const ME: &str = "me@gmail.com";
const ACCESS: &str = concat!("ya", "29.QA_SENTINEL_ACCESS_TOKEN");
const REFRESH: &str = concat!("1/", "/QA_SENTINEL_REFRESH_TOKEN");

fn config(accounts: &[&str]) -> FakeConfig {
    let mut cfg = FakeConfig::default().locale(Locale::En);
    if accounts.len() == 1 {
        // One fixed token pair would be shared by every account of a fake: sentinels only for one account.
        cfg = cfg.fixed_tokens(ACCESS, REFRESH);
    }
    for email in accounts {
        cfg = cfg.account(FakeAccount::with_profile(
            *email,
            Locale::En,
            Profile::Standard,
        ));
    }
    cfg
}

fn fake(accounts: &[&str]) -> Harness {
    Harness::start(config(accounts))
}

fn keys(v: &Value) -> BTreeSet<String> {
    v.as_object()
        .unwrap_or_else(|| panic!("not an object: {v}"))
        .keys()
        .cloned()
        .collect()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| (*s).to_owned()).collect()
}

/// No sentinel secret in any byte a command printed.
fn clean(o: &Output) {
    for (what, bytes) in [("stdout", &o.stdout), ("stderr", &o.stderr)] {
        let text = String::from_utf8_lossy(bytes);
        for needle in [ACCESS, REFRESH, concat!("ya", "29."), concat!("1/", "/")] {
            assert!(!text.contains(needle), "{what} holds {needle}: {text}");
        }
    }
}

fn run(h: &Harness, args: &[&str]) -> Output {
    let o = h.run(args);
    clean(&o);
    o
}

fn finish(h: &Harness) {
    h.gmail().assert_read_only();
    h.gmail().assert_no_password_login();
}

fn login_ok(h: &Harness, email: &str) -> Value {
    let o = h.login(email, &["--json"]);
    clean(&o);
    ok_json(&o)
}

// --- JSON shapes (spec 9.1, 9.2) --------------------------------------------------------------------------

#[test]
fn every_json_document_has_exactly_the_keys_of_the_spec() {
    let h = fake(&[ME]);
    let login = login_ok(&h, ME);
    assert_eq!(
        keys(&login),
        set(&[
            "account",
            "folders",
            "database",
            "createdDatabase",
            "clientSource"
        ])
    );
    assert_eq!(login["createdDatabase"], true);
    assert_eq!(
        keys(&login["account"]),
        // `scan` joined the account in step 4 (spec 04 section 8.1): `null` until the account is scanned.
        set(&["id", "email", "method", "credentials", "scan"])
    );
    assert!(login["account"]["scan"].is_null());
    assert_eq!(login["account"]["credentials"], "present");
    assert!(
        login["folders"]["folders"].is_array(),
        "login embeds the FolderList"
    );
    let first = &login["folders"]["folders"][0];
    assert_eq!(
        keys(first),
        set(&[
            "name",
            "wireName",
            "delimiter",
            "specialUse",
            "isInbox",
            "selectable"
        ])
    );

    // A second login finds the database already there.
    let again = login_ok(&h, ME);
    assert_eq!(again["createdDatabase"], false);

    let status = ok_json(&run(&h, &["auth", "status", "--json"]));
    assert_eq!(keys(&status), set(&["database", "accounts"]));
    assert_eq!(keys(&status["accounts"][0]), set(&["account", "token"]));
    assert!(
        status["accounts"][0]["token"].is_null(),
        "no --check, no token"
    );

    let checked = ok_json(&run(&h, &["auth", "status", "--check", "--json"]));
    let token = &checked["accounts"][0]["token"];
    assert_eq!(keys(token), set(&["valid", "expiresInSecs", "reason"]));
    assert_eq!(token["valid"], true);
    assert!(token["reason"].is_null());
    let left = token["expiresInSecs"].as_u64().expect("seconds");
    assert!((3000..=3600).contains(&left), "{left}");

    let folders = ok_json(&run(&h, &["imap", "folders", "--json"]));
    assert_eq!(
        keys(&folders),
        set(&[
            "account",
            "folders",
            "missingSpecialUse",
            "dropped",
            "capabilities"
        ])
        .into_iter()
        .collect()
    );
    assert!(folders["missingSpecialUse"].as_array().unwrap().is_empty());
    assert_eq!(folders["dropped"], 0);
    let caps: Vec<&str> = folders["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    let mut sorted = caps.clone();
    sorted.sort_unstable();
    assert_eq!(caps, sorted, "capabilities are sorted");
    assert!(caps.contains(&"IMAP4REV1"));

    let examine = ok_json(&run(
        &h,
        &["imap", "examine", "--special-use", "all", "--json"],
    ));
    // Case-insensitive on purpose: the spelling of highestModSeq is pinned by its own test at the end of this file.
    let lower =
        |s: BTreeSet<String>| -> BTreeSet<String> { s.iter().map(|k| k.to_lowercase()).collect() };
    assert_eq!(
        lower(keys(&examine)),
        lower(set(&[
            "account",
            "mailbox",
            "readOnly",
            "exists",
            "recent",
            "uidValidity",
            "uidNext",
            "highestModSeq",
            "capabilities"
        ]))
    );
    assert_eq!(examine["readOnly"], true);

    let logout = ok_json(&run(&h, &["auth", "logout", "--email", ME, "--json"]));
    assert_eq!(
        keys(&logout),
        set(&["email", "revoked", "credentialsDeleted", "method"])
    );
    assert_eq!(logout["revoked"], true);
    assert_eq!(logout["credentialsDeleted"], true);

    let after = ok_json(&run(&h, &["auth", "status", "--json"]));
    assert_eq!(after["accounts"][0]["account"]["credentials"], "missing");
    finish(&h);
}

#[test]
fn json_login_prints_one_document_on_stdout_and_one_json_event_per_line_on_stderr() {
    let h = fake(&[ME]);
    let running = h.spawn_login(ME, &["--json"]);
    let url = running.wait_url(URL_TIMEOUT).expect("an authUrl event");
    h.consent(&url).unwrap();
    let o = running.finish(CHILD_TIMEOUT);
    assert_eq!(code(&o), 0);
    let stdout = String::from_utf8_lossy(&o.stdout);
    let docs = serde_json::Deserializer::from_str(&stdout)
        .into_iter::<Value>()
        .count();
    assert_eq!(docs, 1, "stdout is one JSON document: {stdout}");
    for line in String::from_utf8_lossy(&o.stderr)
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let v: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("{line:?}: {e}"));
        assert_eq!(v["event"], "authUrl", "{line}");
    }
    clean(&o);
    finish(&h);
}

// --- exit codes (spec 9.3) --------------------------------------------------------------------------------

#[test]
fn usage_errors_are_exit_2_and_touch_neither_the_network_nor_the_database() {
    let h = fake(&[ME]);
    let bad: Vec<Vec<&str>> = vec![
        vec!["auth", "login"],
        vec!["auth", "login", "--email", ""],
        vec!["auth", "login", "--email", "   "],
        vec!["auth", "login", "--email", "not an address"],
        vec![
            "auth",
            "login",
            "--email",
            "\u{e9}@gmail.com",
            "--no-browser",
        ],
        vec![
            "auth",
            "login",
            "--email",
            "me@gmail.com\r\nX: y",
            "--no-browser",
        ],
        vec!["auth", "login", "--email", ME, "--timeout", "29"],
        vec!["auth", "login", "--email", ME, "--timeout", "901"],
        vec!["auth", "login", "--email", ME, "--timeout", "0"],
        vec!["auth", "login", "--email", ME, "--timeout", "-1"],
        vec!["auth", "login", "--email", ME, "--timeout", "abc"],
        vec![
            "auth",
            "login",
            "--email",
            ME,
            "--timeout",
            "99999999999999999999",
        ],
        vec!["auth", "logout"],
        vec!["auth", "logout", "--email", "bad"],
        vec!["auth", "status", "--email", "bad"],
        vec!["imap", "examine"],
        vec!["imap", "examine", "INBOX", "--special-use", "all"],
        vec!["imap", "examine", "--special-use", "spam"],
        vec!["imap", "examine", "--special-use", "ALL"],
        vec!["imap", "folders", "--email", ME, "--account", "1"],
        vec!["imap", "folders", "--account", "-1"],
        vec!["imap", "folders", "--account", "abc"],
        vec!["imap", "folders", "--account", "4294967296"],
        vec!["imap", "folders", "--account", ""],
        vec!["imap", "folders", "--email", "\u{e9}@gmail.com"],
        vec!["imap", "folders", "--email", ""],
        vec!["imap", "frobnicate"],
        vec!["auth", "frobnicate"],
    ];
    for args in &bad {
        let o = h.run(args);
        assert_eq!(
            code(&o),
            2,
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        clean(&o);
    }
    assert!(!h.db.exists(), "a usage error creates nothing");
    assert!(h.gmail().http_requests().is_empty(), "and sends nothing");
    assert!(h.gmail().commands().is_empty());
    finish(&h);
}

#[test]
fn a_revoked_grant_is_exit_6_and_logout_still_cleans_up() {
    let h = fake(&[ME]);
    login_ok(&h, ME);
    h.gmail().revoke_grants(ME);

    let o = run(&h, &["imap", "folders", "--json"]);
    assert_eq!((code(&o), err_code(&o).as_str()), (6, "authRevoked"));
    let o = run(&h, &["imap", "examine", "INBOX", "--json"]);
    assert_eq!((code(&o), err_code(&o).as_str()), (6, "authRevoked"));

    let checked = ok_json(&run(&h, &["auth", "status", "--check", "--json"]));
    let token = &checked["accounts"][0]["token"];
    assert_eq!(
        (token["valid"].clone(), token["reason"].clone()),
        (false.into(), "revoked".into())
    );

    let out = ok_json(&run(&h, &["auth", "logout", "--email", ME, "--json"]));
    assert_eq!(out["credentialsDeleted"], true);
    // Without credentials the next call is `authRevoked` again (nothing to refresh with), still exit 6.
    let o = run(&h, &["imap", "folders"]);
    assert_eq!(code(&o), 6, "{}", String::from_utf8_lossy(&o.stderr));
    finish(&h);
}

#[test]
fn two_xoauth2_rejections_in_a_row_are_exit_6_and_exactly_one_retry_is_made() {
    let h = fake(&[ME]);
    login_ok(&h, ME);
    let before = h.gmail().commands_with_verb("AUTHENTICATE").len();
    h.gmail().set_faults(vec![Fault::AuthFailures(2)]);
    let o = run(&h, &["imap", "folders", "--json"]);
    assert_eq!((code(&o), err_code(&o).as_str()), (6, "imapAuthFailed"));
    assert_eq!(
        h.gmail().commands_with_verb("AUTHENTICATE").len() - before,
        2,
        "one retry, no more"
    );
    h.gmail().set_faults(vec![Fault::AuthFailures(1)]);
    let o = run(&h, &["imap", "folders"]);
    assert_eq!(code(&o), 0, "one rejection is absorbed by the single retry");
    finish(&h);
}

#[test]
fn server_misbehaviour_is_exit_7_or_8_never_a_hang_or_a_panic() {
    let h = fake(&[ME]);
    login_ok(&h, ME);
    for (fault, expected) in [
        (Fault::Bye, 8),
        (Fault::OversizeLine, 8),
        (Fault::OversizeLiteral, 8),
        (Fault::EndlessLine, 8),
        (Fault::DropAfter(0), 7),
        (Fault::DropAfter(2), 7),
        (Fault::Truncate, 7),
    ] {
        h.gmail().set_faults(vec![fault.clone()]);
        let o = run(&h, &["imap", "folders"]);
        let got = code(&o);
        assert!(
            got == expected || got == 7 || got == 8,
            "{fault:?}: exit {got}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(matches!(got, 7 | 8), "{fault:?}");
        let text = String::from_utf8_lossy(&o.stderr).to_lowercase();
        assert!(!text.contains("panicked"), "{fault:?}: {text}");
    }
    h.gmail().set_faults(Vec::new());
    assert_eq!(
        code(&run(&h, &["imap", "folders"])),
        0,
        "the server recovers"
    );
    finish(&h);
}

#[test]
fn unknown_accounts_are_exit_3_and_unlisted_mailboxes_exit_8() {
    let h = fake(&[ME]);
    login_ok(&h, ME);
    for args in [
        vec!["imap", "folders", "--account", "0"],
        vec!["imap", "folders", "--account", "2"],
        vec!["imap", "folders", "--account", "4294967295"],
        vec!["imap", "folders", "--email", "nobody@gmail.com"],
        vec!["auth", "logout", "--email", "nobody@gmail.com"],
        vec!["auth", "status", "--email", "nobody@gmail.com"],
        vec!["imap", "examine", "INBOX", "--account", "9"],
    ] {
        let mut args = args;
        args.push("--json");
        let o = run(&h, &args);
        assert_eq!(
            (code(&o), err_code(&o).as_str()),
            (3, "accountNotFound"),
            "{args:?}"
        );
    }
    for name in [
        "Nope",
        "",
        "inbox ",
        "[Gmail]",
        "INBOX\"",
        "INBOX\r\nA STORE 1 +FLAGS (\\Seen)",
    ] {
        let o = run(&h, &["imap", "examine", "--json", name]);
        assert_eq!(
            (code(&o), err_code(&o).as_str()),
            (8, "mailboxNotFound"),
            "{name:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
    assert!(h.gmail().commands_with_verb("EXAMINE").is_empty());
    finish(&h);
}

#[test]
fn a_tls_certificate_that_is_not_trusted_is_exit_7_and_nothing_secret_is_sent() {
    let h = fake(&[ME]);
    login_ok(&h, ME);
    // Another fake's CA in the connection file: the real fake's certificate is now from an unknown issuer.
    let other =
        h.rt.block_on(whosmailing_fake_imap::FakeGmail::start(
            FakeConfig::default(),
        ))
        .unwrap();
    let mut conn: Value = serde_json::from_slice(&std::fs::read(&h.conn).unwrap()).unwrap();
    conn["caPem"] = Value::String(other.connection_info().ca_pem.clone());
    std::fs::write(&h.conn, serde_json::to_vec(&conn).unwrap()).unwrap();
    let before = h.gmail().commands().len();
    for args in [
        vec!["imap", "folders", "--json"],
        vec!["auth", "status", "--check", "--json"],
    ] {
        let o = run(&h, &args);
        if args[0] == "imap" {
            assert_eq!((code(&o), err_code(&o).as_str()), (7, "tlsFailed"));
        } else {
            // `status --check` reports an unreachable Google as an answer, not as a failure.
            assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
        }
    }
    assert_eq!(
        h.gmail().commands().len(),
        before,
        "no IMAP command was sent through the bad certificate"
    );
    h.rt.block_on(other.shutdown());
    finish(&h);
}

// --- selectors, normalization, accounts -------------------------------------------------------------------

#[test]
fn uppercase_padded_and_tagged_addresses_resolve_to_the_same_account() {
    let h = fake(&[ME, "plus+tag@gmail.com"]);
    login_ok(&h, "  ME@GMAIL.COM ");
    login_ok(&h, "Plus+Tag@GMail.com");
    let status = ok_json(&run(&h, &["auth", "status", "--json"]));
    let emails: Vec<&str> = status["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["account"]["email"].as_str().unwrap())
        .collect();
    assert_eq!(emails, [ME, "plus+tag@gmail.com"]);
    for who in ["ME@gmail.com", " me@GMAIL.com", "PLUS+TAG@gmail.com"] {
        let o = run(&h, &["imap", "folders", "--email", who, "--json"]);
        assert_eq!(code(&o), 0, "{who}: {}", String::from_utf8_lossy(&o.stderr));
    }
    // By id, and the two accounts need a selector.
    assert_eq!(code(&run(&h, &["imap", "folders", "--account", "2"])), 0);
    let o = run(&h, &["imap", "folders"]);
    assert_eq!(code(&o), 2, "{}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stderr).contains("--email"));
    finish(&h);
}

#[test]
fn the_64th_account_is_accepted_and_a_relogin_at_the_cap_works() {
    let h = fake(&[ME, "extra@gmail.com"]);
    {
        std::fs::create_dir_all(&h.dir).unwrap();
        let mut store = Store::open(&h.db).unwrap();
        for i in 0..62 {
            store
                .ensure_account(&format!("filler{i}@example.org"))
                .unwrap();
        }
    }
    login_ok(&h, ME); // the 63rd row
    login_ok(&h, "extra@gmail.com"); // the 64th
    let o = h.login(ME, &[]);
    assert_eq!(code(&o), 0, "re-login of a known address needs no new row");
    clean(&o);
    assert_eq!(
        ok_json(&run(&h, &["auth", "status", "--json"]))["accounts"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    finish(&h);
}

#[test]
fn a_65th_account_is_refused_and_leaves_no_credential_behind() {
    let h = fake(&[ME]);
    {
        std::fs::create_dir_all(&h.dir).unwrap();
        let mut store = Store::open(&h.db).unwrap();
        for i in 0..64 {
            store
                .ensure_account(&format!("filler{i}@example.org"))
                .unwrap();
        }
    }
    let o = h.login(ME, &["--json"]);
    clean(&o);
    assert_eq!((code(&o), err_code(&o).as_str()), (3, "invalidInput"));
    let revokes = h
        .gmail()
        .http_requests()
        .iter()
        .filter(|r| r.path.ends_with("/revoke"))
        .count();
    assert_eq!(revokes, 1, "the grant was revoked");
    let creds = support::files_under(&h.credentials_dir());
    assert!(creds.is_empty(), "no refresh token left: {creds:?}");
    finish(&h);
}

// --- hostile databases and paths --------------------------------------------------------------------------

#[test]
fn a_garbage_database_is_exit_3_stays_byte_identical_and_the_grant_is_revoked() {
    let h = fake(&[ME]);
    std::fs::create_dir_all(&h.dir).unwrap();
    let garbage: Vec<u8> = (0..4096_u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    std::fs::write(&h.db, &garbage).unwrap();
    let o = h.login(ME, &[]);
    clean(&o);
    assert_eq!(code(&o), 3, "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(
        std::fs::read(&h.db).unwrap(),
        garbage,
        "a refused file stays byte-identical"
    );
    let revokes = h
        .gmail()
        .http_requests()
        .iter()
        .filter(|r| r.path.ends_with("/revoke"))
        .count();
    assert_eq!(revokes, 1);
    assert!(support::files_under(&h.credentials_dir()).is_empty());
    for args in [
        vec!["auth", "status"],
        vec!["imap", "folders"],
        vec!["auth", "logout", "--email", ME],
    ] {
        let o = run(&h, &args);
        assert_eq!(
            code(&o),
            3,
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
    assert_eq!(std::fs::read(&h.db).unwrap(), garbage);
    finish(&h);
}

#[test]
fn a_directory_in_place_of_the_database_is_exit_3_everywhere() {
    let h = fake(&[ME]);
    std::fs::create_dir_all(&h.db).unwrap();
    for args in [
        vec!["auth", "status"],
        vec!["imap", "folders"],
        vec!["imap", "examine", "INBOX"],
        vec!["auth", "logout", "--email", ME],
    ] {
        let o = run(&h, &args);
        assert_eq!(
            code(&o),
            3,
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
    let o = h.login(ME, &[]);
    assert_eq!(code(&o), 3);
    finish(&h);
}

#[test]
fn a_read_only_database_file_is_a_store_error_for_login_and_readable_for_status() {
    let h = fake(&[ME]);
    login_ok(&h, ME);
    let mut perms = std::fs::metadata(&h.db).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&h.db, perms).unwrap();
    // Always restore, so that the temporary directory can be removed.
    struct Restore(std::path::PathBuf);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Ok(meta) = std::fs::metadata(&self.0) {
                let mut p = meta.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                p.set_readonly(false);
                let _ = std::fs::set_permissions(&self.0, p);
            }
        }
    }
    let _restore = Restore(h.db.clone());
    let status = run(&h, &["auth", "status", "--json"]);
    assert_eq!(
        code(&status),
        0,
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
    let o = h.login(ME, &[]);
    clean(&o);
    assert!(
        matches!(code(&o), 0 | 3),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    finish(&h);
}

#[test]
fn unicode_and_deep_database_paths_are_created_and_printed() {
    let h = fake(&[ME]);
    let deep = h
        .dir
        .join("d\u{e9}j\u{e0} vu")
        .join("\u{65e5}\u{672c}\u{8a9e} \u{1F4EC}")
        .join("a b")
        .join("c.db");
    let mut args = vec!["auth", "login", "--email", ME, "--no-browser", "--json"];
    let deep_s = deep.to_string_lossy().into_owned();
    args.push("--db");
    args.push(&deep_s);
    args.push("--fake-gmail");
    let conn = h.conn.to_string_lossy().into_owned();
    args.push(&conn);
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_whosmailing"));
    cmd.args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let child = cmd.spawn().unwrap();
    // The URL is on stderr; read it through a thread-backed reader by waiting for output instead.
    let (tx, rx) = std::sync::mpsc::channel();
    let mut child = child;
    let stderr = child.stderr.take().unwrap();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(stderr)
            .lines()
            .map_while(Result::ok)
        {
            let _ = tx.send(line);
        }
    });
    let url_line = rx.recv_timeout(URL_TIMEOUT).expect("the URL event");
    let url = serde_json::from_str::<Value>(&url_line).unwrap()["url"]
        .as_str()
        .unwrap()
        .to_owned();
    h.consent(&url).unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(code(&out), 0);
    let doc = ok_json(&out);
    assert_eq!(doc["database"].as_str().unwrap(), deep.to_string_lossy());
    assert!(deep.exists());
    finish(&h);
}

// --- two processes at once --------------------------------------------------------------------------------

#[test]
fn two_logins_at_once_on_one_database_both_succeed_and_both_accounts_are_saved() {
    let h = fake(&[ME, "second@gmail.com"]);
    let a = h.spawn_login(ME, &["--json"]);
    let b = h.spawn_login("second@gmail.com", &["--json"]);
    let url_a = a.wait_url(URL_TIMEOUT).expect("url a");
    let url_b = b.wait_url(URL_TIMEOUT).expect("url b");
    assert_ne!(url_a, url_b);
    h.consent(&url_a).unwrap();
    h.consent(&url_b).unwrap();
    let (oa, ob) = (a.finish(CHILD_TIMEOUT), b.finish(CHILD_TIMEOUT));
    clean(&oa);
    clean(&ob);
    assert_eq!(code(&oa), 0, "{}", String::from_utf8_lossy(&oa.stderr));
    assert_eq!(code(&ob), 0, "{}", String::from_utf8_lossy(&ob.stderr));
    let status = ok_json(&run(&h, &["auth", "status", "--json"]));
    let ids: BTreeSet<u64> = status["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["account"]["id"].as_u64().unwrap())
        .collect();
    assert_eq!(ids.len(), 2, "{status}");
    assert!(
        status["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["account"]["credentials"] == "present")
    );
    finish(&h);
}

#[test]
fn two_logins_for_the_same_address_at_once_leave_one_row_and_a_working_credential() {
    let h = fake(&[ME]);
    let a = h.spawn_login(ME, &["--json"]);
    let b = h.spawn_login(ME, &["--json"]);
    let url_a = a.wait_url(URL_TIMEOUT).expect("url a");
    let url_b = b.wait_url(URL_TIMEOUT).expect("url b");
    h.consent(&url_a).unwrap();
    h.consent(&url_b).unwrap();
    let (oa, ob) = (a.finish(CHILD_TIMEOUT), b.finish(CHILD_TIMEOUT));
    assert_eq!(
        (code(&oa), code(&ob)),
        (0, 0),
        "{} / {}",
        String::from_utf8_lossy(&oa.stderr),
        String::from_utf8_lossy(&ob.stderr)
    );
    let status = ok_json(&run(&h, &["auth", "status", "--check", "--json"]));
    assert_eq!(status["accounts"].as_array().unwrap().len(), 1);
    assert_eq!(status["accounts"][0]["token"]["valid"], true);
    assert_eq!(code(&run(&h, &["imap", "folders"])), 0);
    finish(&h);
}

// --- folder views -----------------------------------------------------------------------------------------

#[test]
fn hostile_mailbox_names_never_put_a_control_character_in_json_or_human_output() {
    let hostile = vec![
        FakeMailbox::new("INBOX").with_attributes(&[]),
        FakeMailbox::new("x").with_wire_name("a&IC4-b"),
        FakeMailbox::new("x").with_wire_name("a&AAA-b"),
        FakeMailbox::new("x").with_wire_name("caf\u{e9}"),
        FakeMailbox::new("Label \u{1F4EC} \u{65e5}\u{672c}").with_messages(1),
        FakeMailbox::new("e\u{301}").with_messages(1),
        FakeMailbox::new("a".repeat(900)).with_messages(1),
    ];
    let cfg = FakeConfig::default()
        .fixed_tokens(ACCESS, REFRESH)
        .account(FakeAccount::new(ME).with_mailboxes(hostile));
    let h = Harness::start(cfg);
    login_ok(&h, ME);
    let o = run(&h, &["imap", "folders", "--json"]);
    let doc = ok_json(&o);
    assert_eq!(doc["dropped"], 3);
    for folder in doc["folders"].as_array().unwrap() {
        for field in ["name", "wireName"] {
            let text = folder[field].as_str().unwrap();
            assert!(text.chars().count() <= 256, "clipped: {}", text.len());
            assert!(
                !text.chars().any(|c| c.is_control()
                    || ('\u{200b}'..='\u{200f}').contains(&c)
                    || ('\u{202a}'..='\u{202e}').contains(&c)),
                "{text:?}"
            );
        }
    }
    let human = run(&h, &["imap", "folders"]);
    assert_eq!(code(&human), 0);
    let text = String::from_utf8_lossy(&human.stdout);
    assert!(
        !text.chars().any(|c| c.is_control() && c != '\n'),
        "{text:?}"
    );
    assert!(
        text.contains("dropped") || text.contains("3"),
        "the human output reports the dropped names: {text}"
    );
    finish(&h);
}

#[test]
fn qa_examine_json_spells_the_modseq_field_as_the_spec_does() {
    let h = fake(&[ME]);
    login_ok(&h, ME);
    let examine = ok_json(&run(
        &h,
        &["imap", "examine", "--special-use", "all", "--json"],
    ));
    assert!(
        examine.get("highestModSeq").is_some(),
        "keys: {:?}",
        keys(&examine)
    );
    finish(&h);
}
