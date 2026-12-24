//! Black-box checks of `whosmailing auth ...` and `whosmailing imap ...` that need neither the fake Gmail nor the
//! network (spec `docs/specs/03-auth-imap.md` section 9): usage errors, the OAuth client report, the refusal of
//! the hidden `--fake-gmail` flag in a build without it, empty and missing databases.
//!
//! Every command here ends before any network access or keyring read: an address is refused, an argument is
//! refused, or the database holds no account. Production endpoints are never contacted. Paths contain a space
//! and are separate arguments.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

/// A client id that is not a real-looking Google id (`make check-net`), with a tail longer than the cut.
const CLIENT_ID: &str = "test-client-abcdefghijklmnopqrstuvwx.apps.googleusercontent.com";
/// A secret that must never appear in any output.
const CLIENT_SECRET: &str = "SENTINEL_CLI_CLIENT_SECRET";

fn whosmailing(args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_whosmailing"));
    cmd.args(args)
        .env_remove("WHOSMAILING_GOOGLE_CLIENT_ID")
        .env_remove("WHOSMAILING_GOOGLE_CLIENT_SECRET")
        .stdin(Stdio::null());
    cmd
}

fn run(args: &[&str]) -> Output {
    whosmailing(args).output().expect("spawn whosmailing")
}

fn code(o: &Output) -> i32 {
    o.status.code().expect("exit code")
}

fn err_json(o: &Output) -> Value {
    let text = String::from_utf8_lossy(&o.stderr);
    serde_json::from_str(text.lines().last().unwrap_or("")).unwrap_or_else(|e| {
        panic!("stderr is not error JSON ({e}): {text}");
    })
}

fn dir_with_space() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("dir with space");
    std::fs::create_dir_all(&dir).expect("create dir");
    (tmp, dir)
}

fn with_db(args: &[&str], db: &Path) -> Output {
    whosmailing(args)
        .arg("--db")
        .arg(db)
        .output()
        .expect("spawn whosmailing")
}

#[test]
fn auth_client_reports_the_environment_and_never_prints_the_secret() {
    let o = whosmailing(&["auth", "client", "--json"])
        .env("WHOSMAILING_GOOGLE_CLIENT_ID", CLIENT_ID)
        .env("WHOSMAILING_GOOGLE_CLIENT_SECRET", CLIENT_SECRET)
        .output()
        .expect("spawn");
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    let v: Value = serde_json::from_slice(&o.stdout).expect("stdout is JSON");
    assert_eq!(v["source"], "env");
    assert_eq!(v["path"], Value::Null);
    let suffix = v["clientIdSuffix"].as_str().expect("clientIdSuffix");
    assert!(suffix.starts_with("..."), "{suffix}");
    assert!(suffix.ends_with(".apps.googleusercontent.com"), "{suffix}");
    assert!(!suffix.contains("test-client-abcdefgh"), "{suffix}");
    assert_eq!(v.as_object().map(serde_json::Map::len), Some(3), "{v}");
    assert!(!String::from_utf8_lossy(&o.stdout).contains(CLIENT_SECRET));
    assert!(!String::from_utf8_lossy(&o.stderr).contains(CLIENT_SECRET));

    // Human form: the same facts, still no secret.
    let o = whosmailing(&["auth", "client"])
        .env("WHOSMAILING_GOOGLE_CLIENT_ID", CLIENT_ID)
        .env("WHOSMAILING_GOOGLE_CLIENT_SECRET", CLIENT_SECRET)
        .output()
        .expect("spawn");
    assert_eq!(code(&o), 0);
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("environment"), "{out}");
    assert!(out.contains(".apps.googleusercontent.com"), "{out}");
    assert!(!out.contains(CLIENT_SECRET), "{out}");
}

#[test]
fn only_one_of_the_two_variables_is_not_configured_not_a_fallback() {
    for var in [
        "WHOSMAILING_GOOGLE_CLIENT_ID",
        "WHOSMAILING_GOOGLE_CLIENT_SECRET",
    ] {
        let o = whosmailing(&["auth", "client", "--json"])
            .env(var, "x")
            .output()
            .expect("spawn");
        assert_eq!(code(&o), 6, "{var}: {}", String::from_utf8_lossy(&o.stderr));
        let v = err_json(&o);
        assert_eq!(v["error"]["code"], "authNotConfigured");
        assert_eq!(v["error"]["exitCode"], 6);
        assert!(
            v["error"]["message"]
                .as_str()
                .unwrap_or("")
                .contains("GOOGLE-SETUP.md")
        );
    }
}

#[test]
fn usage_errors_are_exit_2() {
    let cases: &[&[&str]] = &[
        &["auth"],
        &["imap"],
        &["auth", "login"],
        &["auth", "logout"],
        &["auth", "login", "--email", "a@gmail.com", "--timeout", "29"],
        &[
            "auth",
            "login",
            "--email",
            "a@gmail.com",
            "--timeout",
            "901",
        ],
        &[
            "auth",
            "login",
            "--email",
            "a@gmail.com",
            "--timeout",
            "soon",
        ],
        &["imap", "examine"],
        &["imap", "examine", "INBOX", "--special-use", "all"],
        &["imap", "examine", "--special-use", "spam"],
        &[
            "imap",
            "folders",
            "--email",
            "a@gmail.com",
            "--account",
            "1",
        ],
        &["imap", "folders", "--account", "x"],
    ];
    for args in cases {
        let o = run(args);
        assert_eq!(
            code(&o),
            2,
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(o.stdout.is_empty(), "{args:?}");
    }
}

#[test]
fn an_invalid_address_is_exit_2_before_anything_else() {
    let (_tmp, dir) = dir_with_space();
    let db = dir.join("never created.db");
    for args in [
        &[
            "auth",
            "login",
            "--email",
            "not-an-address",
            "--no-browser",
            "--json",
        ][..],
        &["auth", "logout", "--email", "not-an-address", "--json"],
        &["auth", "status", "--email", "not-an-address", "--json"],
        &["imap", "folders", "--email", "not-an-address", "--json"],
        &[
            "imap",
            "examine",
            "INBOX",
            "--email",
            "not-an-address",
            "--json",
        ],
    ] {
        let o = with_db(args, &db);
        assert_eq!(
            code(&o),
            2,
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        let v = err_json(&o);
        assert_eq!(v["error"]["code"], "invalidEmail", "{args:?}");
        assert_eq!(v["error"]["exitCode"], 2);
    }
    assert!(!db.exists(), "a refused address creates nothing");
}

#[test]
fn a_missing_database_has_no_accounts_and_is_never_created() {
    let (_tmp, dir) = dir_with_space();
    let db = dir.join("absent.db");

    let o = with_db(&["auth", "status", "--json"], &db);
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    let v: Value = serde_json::from_slice(&o.stdout).expect("JSON");
    assert_eq!(v["accounts"], serde_json::json!([]));
    assert_eq!(v["database"].as_str(), db.to_str());

    let o = with_db(&["auth", "status"], &db);
    assert_eq!(code(&o), 0);
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("no account"), "{out}");
    assert!(out.contains("whosmailing auth login"), "{out}");

    // Nothing to connect to: exit 3 (accountNotFound), still without a network access.
    for args in [
        &["imap", "folders", "--json"][..],
        &["imap", "examine", "INBOX", "--json"],
        &["imap", "folders", "--account", "1", "--json"],
    ] {
        let o = with_db(args, &db);
        assert_eq!(
            code(&o),
            3,
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert_eq!(err_json(&o)["error"]["code"], "accountNotFound", "{args:?}");
    }
    assert!(!db.exists(), "only `auth login` creates the database");
}

/// A build without the feature refuses the hidden flag on every `auth` and `imap` command, with a usage error
/// that tells why (spec 03 section 9.1).
#[cfg(not(feature = "fake-endpoints"))]
#[test]
fn a_release_style_build_refuses_the_fake_gmail_flag() {
    let (_tmp, dir) = dir_with_space();
    let conn = dir.join("fake.json");
    let db = dir.join("x.db");
    std::fs::write(&conn, "{}").expect("write");
    let conn_s = conn.to_string_lossy().into_owned();
    for args in [
        &["auth", "client", "--fake-gmail", conn_s.as_str()][..],
        &[
            "auth",
            "login",
            "--email",
            "a@gmail.com",
            "--fake-gmail",
            conn_s.as_str(),
        ],
        &["auth", "status", "--fake-gmail", conn_s.as_str()],
        &[
            "auth",
            "logout",
            "--email",
            "a@gmail.com",
            "--fake-gmail",
            conn_s.as_str(),
        ],
        &["imap", "folders", "--fake-gmail", conn_s.as_str()],
        &["imap", "examine", "INBOX", "--fake-gmail", conn_s.as_str()],
    ] {
        let o = with_db(args, &db);
        // `auth client` has no --db: clap refuses the extra flag, which is also exit 2.
        assert_eq!(
            code(&o),
            2,
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(o.stdout.is_empty());
    }
    let o = run(&["auth", "client", "--fake-gmail", &conn_s, "--json"]);
    assert_eq!(code(&o), 2);
    let msg = String::from_utf8_lossy(&o.stderr);
    assert!(msg.contains("--fake-gmail"), "{msg}");
    assert_eq!(err_json(&o)["error"]["code"], "usage");
    assert!(!dir.join("fake.json.credentials").exists());
    assert!(!db.exists());
}

/// A build with the feature reports an unusable connection file as a usage error, not a crash.
#[cfg(feature = "fake-endpoints")]
#[test]
fn an_unusable_connection_file_is_a_usage_error() {
    let (_tmp, dir) = dir_with_space();
    let missing = dir.join("absent.json");
    let garbage = dir.join("garbage.json");
    std::fs::write(&garbage, b"\xff\xfe not json").expect("write");
    for conn in [&missing, &garbage] {
        let o = whosmailing(&["auth", "client", "--json"])
            .arg("--fake-gmail")
            .arg(conn)
            .output()
            .expect("spawn");
        assert_eq!(code(&o), 2, "{}", String::from_utf8_lossy(&o.stderr));
        assert_eq!(err_json(&o)["error"]["code"], "usage");
    }
}

#[test]
fn the_fake_flag_is_not_advertised() {
    for sub in [
        &["auth", "login", "--help"][..],
        &["auth", "client", "--help"],
        &["imap", "folders", "--help"],
    ] {
        let o = run(sub);
        assert_eq!(code(&o), 0);
        let text = String::from_utf8_lossy(&o.stdout);
        assert!(!text.contains("fake-gmail"), "{sub:?}: {text}");
    }
}

/// A downloaded Desktop-app client file, with the extra keys Google adds.
fn desktop_client_json(secret: &str) -> String {
    format!(
        r#"{{"installed":{{"client_id":"{CLIENT_ID}","project_id":"p","auth_uri":"https://auth.invalid/","token_uri":"https://token.invalid/","client_secret":"{secret}","redirect_uris":["http://localhost"]}}}}"#
    )
}

fn run_import(file: &Path, config: &Path, extra: &[&str]) -> Output {
    whosmailing(&["auth", "client", "--import"])
        .arg(file)
        .arg("--config-dir")
        .arg(config)
        .args(extra)
        .output()
        .expect("spawn whosmailing")
}

#[test]
fn import_saves_the_client_prints_the_folder_and_never_the_secret() {
    let (tmp, dir) = dir_with_space();
    let src = dir.join("client_secret_1.json");
    std::fs::write(&src, desktop_client_json(CLIENT_SECRET)).expect("write");
    let config = tmp.path().join("config dir");
    for extra in [&[][..], &["--json"]] {
        let o = run_import(&src, &config, extra);
        assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
        if extra.is_empty() {
            // S8-11: the human text must not claim the secret is only in the new file.
            let text = String::from_utf8_lossy(&o.stdout);
            assert!(!text.contains("that file only"), "{text}");
            assert!(
                text.contains("downloaded still holds it") && text.contains("delete that download"),
                "{text}"
            );
        }
        let all = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(!all.contains(CLIENT_SECRET), "the secret was printed");
        assert!(all.contains("config dir"), "the folder is printed: {all}");
    }
    let written = std::fs::read_to_string(config.join("oauth-client.json")).expect("file");
    assert!(written.contains(CLIENT_SECRET) && written.contains(CLIENT_ID));
    assert!(
        !written.contains("auth.invalid"),
        "endpoints are not copied"
    );
    // The second run replaced the first, and `--json` says so.
    let o = run_import(&src, &config, &["--json"]);
    let v: Value = serde_json::from_slice(&o.stdout).expect("json");
    assert_eq!(v["imported"], true);
    assert_eq!(v["replaced"], true);
    assert!(
        v["clientIdSuffix"]
            .as_str()
            .is_some_and(|s| !s.contains("test-client"))
    );
    assert!(!String::from_utf8_lossy(&o.stdout).contains(CLIENT_SECRET));
}

#[test]
fn import_refuses_a_web_client_a_flat_file_garbage_and_a_huge_file() {
    let (tmp, dir) = dir_with_space();
    let config = tmp.path().join("cfg");
    let cases: [(&str, Vec<u8>); 4] = [
        (
            "web.json",
            format!(r#"{{"web":{{"client_id":"{CLIENT_ID}","client_secret":"{CLIENT_SECRET}"}}}}"#)
                .into_bytes(),
        ),
        (
            "flat.json",
            format!(r#"{{"client_id":"{CLIENT_ID}","client_secret":"{CLIENT_SECRET}"}}"#)
                .into_bytes(),
        ),
        ("garbage.json", b"not json at all".to_vec()),
        ("huge.json", vec![b' '; 10 * 1024 * 1024]),
    ];
    for (name, bytes) in cases {
        let src = dir.join(name);
        std::fs::write(&src, bytes).expect("write");
        let o = run_import(&src, &config, &[]);
        assert_eq!(
            code(&o),
            2,
            "{name}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        let all = String::from_utf8_lossy(&o.stderr).into_owned();
        assert!(!all.contains(CLIENT_SECRET), "{name} printed the secret");
        assert!(all.contains("nothing was written"), "{name}: {all}");
    }
    assert!(!config.exists(), "a refused file creates nothing");
    // A missing file and the hidden flag without --import.
    let o = run_import(&dir.join("absent.json"), &config, &[]);
    assert_eq!(code(&o), 2);
    let o = run(&["auth", "client", "--config-dir", "x"]);
    assert_eq!(code(&o), 2);
}

#[cfg(unix)]
#[test]
fn import_writes_a_private_file() {
    use std::os::unix::fs::PermissionsExt;
    let (tmp, dir) = dir_with_space();
    let src = dir.join("c.json");
    std::fs::write(&src, desktop_client_json(CLIENT_SECRET)).expect("write");
    let config = tmp.path().join("cfg");
    assert_eq!(code(&run_import(&src, &config, &[])), 0);
    let mode = |p: &Path| std::fs::metadata(p).expect("meta").permissions().mode() & 0o777;
    assert_eq!(mode(&config.join("oauth-client.json")), 0o600);
    assert_eq!(mode(&config), 0o700);
}

#[test]
fn the_long_version_names_the_license_the_source_and_the_notices_file() {
    let o = run(&["--version"]);
    assert_eq!(code(&o), 0);
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(
        text.starts_with(&format!("whosmailing {}", env!("CARGO_PKG_VERSION"))),
        "{text}"
    );
    assert!(text.contains("AGPL-3.0-only"), "{text}");
    assert!(text.contains("source: "), "{text}");
    assert!(text.contains("THIRD-PARTY-NOTICES.md"), "{text}");
    assert!(text.contains("next to this program"), "{text}");
    // The repository URL comes from the build environment, never from a versioned file: a plain test build has
    // the neutral text, a build with WHOSMAILING_REPOSITORY_URL has that URL.
    match option_env!("WHOSMAILING_REPOSITORY_URL") {
        Some(url) if url.starts_with("https://") => assert!(text.contains(url), "{text}"),
        _ => assert!(
            text.contains(&format!(
                "source: distributed with this program (whosmailing-{}-source.tar.gz)",
                env!("CARGO_PKG_VERSION")
            )),
            "{text}"
        ),
    }
    // The short flag stays short.
    let short = run(&["-V"]);
    assert_eq!(
        String::from_utf8_lossy(&short.stdout).trim(),
        format!("whosmailing {}", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn an_app_password_is_never_an_argument_and_never_echoed() {
    // 16 lowercase letters: an obvious fake, never a real password.
    let fake = "abcdefghijklmnop";
    for args in [
        vec![
            "auth",
            "login",
            "--email",
            "a@b.example",
            "--app-password",
            fake,
        ],
        vec!["auth", "login", "--app-password=abcdefghijklmnop"],
        vec!["auth", "login", "--email", "a@b.example", fake],
    ] {
        let o = run(&args);
        assert_eq!(code(&o), 2, "{args:?}");
        let all = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(!all.contains(fake), "echoed: {all}");
        assert!(all.contains("--app-password-stdin"), "{all}");
    }
    // The two real flags exclude each other and `--no-browser` (clap), exit 2.
    for args in [
        vec![
            "auth",
            "login",
            "--email",
            "a@b.example",
            "--app-password-stdin",
            "--app-password-prompt",
        ],
        vec![
            "auth",
            "login",
            "--email",
            "a@b.example",
            "--app-password-stdin",
            "--no-browser",
        ],
        vec![
            "auth",
            "login",
            "--email",
            "a@b.example",
            "--app-password-prompt",
            "--no-browser",
        ],
    ] {
        assert_eq!(code(&run(&args)), 2, "{args:?}");
    }
}

#[test]
fn a_bad_app_password_on_stdin_is_exit_2_before_the_database_is_touched() {
    use std::io::Write as _;
    let (_tmp, dir) = dir_with_space();
    let db = dir.join("never.db");
    let mut child = whosmailing(&[
        "auth",
        "login",
        "--email",
        "a@b.example",
        "--app-password-stdin",
        "--json",
    ])
    .arg("--db")
    .arg(&db)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .expect("spawn");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(b"NOT-A-PASSWORD-1234\n")
        .expect("write");
    let o = child.wait_with_output().expect("wait");
    assert_eq!(code(&o), 2);
    assert_eq!(err_json(&o)["error"]["code"], "appPasswordFormat");
    assert!(!String::from_utf8_lossy(&o.stderr).contains("NOT-A-PASSWORD"));
    assert!(!db.exists(), "no database was created");
}
