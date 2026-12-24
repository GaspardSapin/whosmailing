//! OAuth client configuration (spec 03 section 5.1): environment beats file, an incomplete environment is an
//! error, Google's download shape is accepted, a `web` client is refused, endpoints in the file are ignored,
//! and the file is bounded and must be a regular file.

mod common;

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use common::{EMAIL, Fixture, account, query_param};
use whosmailing_auth::{
    AuthError, ClientSource, ConfigProblem, ENV_CLIENT_ID, ENV_CLIENT_SECRET, LoginFlow,
    OAuthClient,
};

const GOOD_ID: &str = "1234567890-abcdefghij.apps.example";
const GOOD_SECRET: &str = "SENTINEL_CLIENT_SECRET_VALUE";

fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    move |name| map.get(name).cloned()
}

fn write(dir: &tempfile::TempDir, name: &str, content: &str) -> PathBuf {
    let path = dir.path().join(name);
    fs::write(&path, content).expect("write the client file");
    path
}

fn problem(result: Result<(OAuthClient, ClientSource), AuthError>) -> ConfigProblem {
    match result {
        Err(AuthError::NotConfigured(problem)) => problem,
        Err(other) => panic!("expected NotConfigured, got {other:?}"),
        Ok((client, source)) => panic!("expected a refusal, got {client:?} from {source:?}"),
    }
}

fn flat(id: &str, secret: &str) -> String {
    format!(r#"{{"client_id":"{id}","client_secret":"{secret}"}}"#)
}

#[test]
fn the_environment_wins_over_the_file() {
    let dir = tempfile::tempdir().expect("temp dir");
    let file = write(&dir, "oauth-client.json", &flat("from-file", "file-secret"));
    let env = env_of(&[(ENV_CLIENT_ID, GOOD_ID), (ENV_CLIENT_SECRET, GOOD_SECRET)]);
    let (client, source) = OAuthClient::resolve(&env, Some(&file)).expect("resolved");
    assert_eq!(source, ClientSource::Env);
    assert_eq!(client.id, GOOD_ID);
    assert!(client.secret.ct_eq(GOOD_SECRET));
}

#[test]
fn only_one_variable_is_an_error_never_a_silent_fallback() {
    let dir = tempfile::tempdir().expect("temp dir");
    let file = write(&dir, "oauth-client.json", &flat("from-file", "file-secret"));
    for pairs in [
        vec![(ENV_CLIENT_ID, GOOD_ID)],
        vec![(ENV_CLIENT_SECRET, GOOD_SECRET)],
        vec![(ENV_CLIENT_ID, GOOD_ID), (ENV_CLIENT_SECRET, "")],
        vec![(ENV_CLIENT_ID, ""), (ENV_CLIENT_SECRET, GOOD_SECRET)],
    ] {
        let env = env_of(&pairs);
        assert_eq!(
            problem(OAuthClient::resolve(&env, Some(&file))),
            ConfigProblem::Incomplete,
            "{pairs:?}"
        );
    }
}

#[test]
fn empty_variables_count_as_unset_and_the_file_is_used() {
    let dir = tempfile::tempdir().expect("temp dir");
    let file = write(&dir, "oauth-client.json", &flat("from-file", "file-secret"));
    let env = env_of(&[(ENV_CLIENT_ID, ""), (ENV_CLIENT_SECRET, "")]);
    let (client, source) = OAuthClient::resolve(&env, Some(&file)).expect("resolved");
    assert_eq!(source, ClientSource::File(file));
    assert_eq!(client.id, "from-file");
}

#[test]
fn nothing_configured_is_missing() {
    let none = env_of(&[]);
    assert_eq!(
        problem(OAuthClient::resolve(&none, None)),
        ConfigProblem::Missing
    );
    let dir = tempfile::tempdir().expect("temp dir");
    let absent = dir.path().join("oauth-client.json");
    assert_eq!(
        problem(OAuthClient::resolve(&none, Some(&absent))),
        ConfigProblem::Missing
    );
    assert_eq!(
        AuthError::NotConfigured(ConfigProblem::Missing).code(),
        "authNotConfigured"
    );
}

#[test]
fn the_flat_shape_and_googles_download_are_accepted() {
    let dir = tempfile::tempdir().expect("temp dir");
    let none = env_of(&[]);
    let flat_file = write(&dir, "flat.json", &flat(GOOD_ID, GOOD_SECRET));
    let (client, source) = OAuthClient::resolve(&none, Some(&flat_file)).expect("flat");
    assert_eq!(
        (client.id.as_str(), source),
        (GOOD_ID, ClientSource::File(flat_file))
    );

    let download = format!(
        r#"{{"installed":{{"client_id":"{GOOD_ID}","project_id":"p","auth_uri":"https://accounts.example/auth",
            "token_uri":"https://oauth2.example/token","auth_provider_x509_cert_url":"https://x.example/certs",
            "client_secret":"{GOOD_SECRET}","redirect_uris":["http://localhost"]}}}}"#
    );
    let download_file = write(&dir, "download.json", &download);
    let (client, _) = OAuthClient::resolve(&none, Some(&download_file)).expect("download");
    assert_eq!(client.id, GOOD_ID);
    assert!(client.secret.ct_eq(GOOD_SECRET));
}

#[test]
fn a_web_client_is_refused_for_a_loopback_flow() {
    let dir = tempfile::tempdir().expect("temp dir");
    let web = format!(r#"{{"web":{{"client_id":"{GOOD_ID}","client_secret":"{GOOD_SECRET}"}}}}"#);
    let file = write(&dir, "web.json", &web);
    assert_eq!(
        problem(OAuthClient::resolve(&env_of(&[]), Some(&file))),
        ConfigProblem::WrongClientType
    );
}

#[test]
fn malformed_files_and_values_are_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let none = env_of(&[]);
    let long = "a".repeat(257);
    let cases = [
        "".to_owned(),
        "not json".to_owned(),
        "[]".to_owned(),
        "null".to_owned(),
        "{}".to_owned(),
        r#"{"installed":{}}"#.to_owned(),
        r#"{"installed":null}"#.to_owned(),
        r#"{"client_id":"only-id"}"#.to_owned(),
        r#"{"client_id":1,"client_secret":2}"#.to_owned(),
        flat("", "secret"),
        flat("id", ""),
        flat("white space", "secret"),
        flat("id", "tab\\there"),
        flat("id", "caf\u{e9}"),
        flat(&long, "secret"),
        flat("id", &long),
    ];
    for (index, content) in cases.iter().enumerate() {
        let file = write(&dir, &format!("case-{index}.json"), content);
        assert_eq!(
            problem(OAuthClient::resolve(&none, Some(&file))),
            ConfigProblem::Malformed,
            "{content:?}"
        );
    }
    // Environment values are validated like file values.
    for (id, secret) in [("with space", "s"), ("i", "with space"), ("i", "\u{e9}")] {
        let env = env_of(&[(ENV_CLIENT_ID, id), (ENV_CLIENT_SECRET, secret)]);
        assert_eq!(
            problem(OAuthClient::resolve(&env, None)),
            ConfigProblem::Malformed,
            "{id:?} {secret:?}"
        );
    }
    // 256 characters is the limit.
    let edge = "a".repeat(256);
    let file = write(&dir, "edge.json", &flat(&edge, &edge));
    assert!(OAuthClient::resolve(&none, Some(&file)).is_ok());
}

#[test]
fn the_file_size_is_bounded_at_64_kib() {
    let dir = tempfile::tempdir().expect("temp dir");
    let none = env_of(&[]);
    let valid = flat(GOOD_ID, GOOD_SECRET);
    let at_limit = format!("{valid}{}", " ".repeat(64 * 1024 - valid.len()));
    assert_eq!(at_limit.len(), 64 * 1024);
    let file = write(&dir, "limit.json", &at_limit);
    assert!(OAuthClient::resolve(&none, Some(&file)).is_ok());

    let over = format!("{at_limit} ");
    let file = write(&dir, "over.json", &over);
    assert_eq!(
        problem(OAuthClient::resolve(&none, Some(&file))),
        ConfigProblem::TooLarge
    );
    let huge = write(&dir, "huge.json", &" ".repeat(10 * 1024 * 1024));
    assert_eq!(
        problem(OAuthClient::resolve(&none, Some(&huge))),
        ConfigProblem::TooLarge
    );
}

#[test]
fn a_directory_in_place_of_the_file_is_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("oauth-client.json");
    fs::create_dir(&path).expect("directory");
    assert_eq!(
        problem(OAuthClient::resolve(&env_of(&[]), Some(&path))),
        ConfigProblem::Malformed
    );
}

#[test]
fn a_link_in_place_of_the_file_is_refused_never_followed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let target = write(&dir, "real.json", &flat(GOOD_ID, GOOD_SECRET));
    let link = dir.path().join("oauth-client.json");
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&target, &link).is_ok();
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_file(&target, &link).is_ok();
    #[cfg(not(any(unix, windows)))]
    let linked = false;
    if !linked {
        // Creating a symbolic link needs a privilege on Windows (developer mode); without it there is
        // nothing to refuse.
        eprintln!("skipped: symbolic links cannot be created here");
        return;
    }
    assert_eq!(
        problem(OAuthClient::resolve(&env_of(&[]), Some(&link))),
        ConfigProblem::Malformed
    );
}

#[test]
fn deeply_nested_json_cannot_overflow_the_stack() {
    let dir = tempfile::tempdir().expect("temp dir");
    let depth = 30_000;
    let nested = format!(
        r#"{{"installed":{{"client_id":"a","client_secret":"b","junk":{}{}}}}}"#,
        "[".repeat(depth),
        "]".repeat(depth)
    );
    assert!(nested.len() < 64 * 1024);
    let file = write(&dir, "deep.json", &nested);
    // serde_json skips an unknown value without recursing, so the client is read; the point is that a hostile
    // file of at most 64 KiB can neither overflow the stack nor panic. Either answer is acceptable.
    let result = OAuthClient::resolve(&env_of(&[]), Some(&file));
    assert!(
        matches!(
            result,
            Ok(_) | Err(AuthError::NotConfigured(ConfigProblem::Malformed))
        ),
        "{result:?}"
    );
    // The same depth as the whole document is refused: it is not an object.
    let array = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
    let file = write(&dir, "array.json", &array);
    assert_eq!(
        problem(OAuthClient::resolve(&env_of(&[]), Some(&file))),
        ConfigProblem::Malformed
    );
}

#[tokio::test]
async fn endpoints_in_the_file_are_ignored() {
    // Google's download names an authorization and a token URL. A planted file must not be able to send the
    // authorization request or the code anywhere but the endpoints of the application.
    let fixture = Fixture::start().await;
    let dir = tempfile::tempdir().expect("temp dir");
    let planted = format!(
        r#"{{"installed":{{"client_id":"{}","client_secret":"{}",
            "auth_uri":"https://evil.example/o/oauth2/auth","token_uri":"https://evil.example/token"}}}}"#,
        fixture.info.client_id, fixture.info.client_secret
    );
    let file = write(&dir, "oauth-client.json", &planted);
    let (client, _) = OAuthClient::resolve(&env_of(&[]), Some(&file)).expect("resolved");
    let flow = LoginFlow::new(client, fixture.endpoints.clone()).expect("flow");
    let pending = flow.begin(&account(EMAIL)).await.expect("begin");
    let url = pending.auth_url();
    assert_eq!(url.host_str(), Some("127.0.0.1"));
    assert!(!url.as_str().contains("evil.example"));
    assert_eq!(
        url.as_str().split('?').next(),
        Some(fixture.info.auth_url().as_str())
    );
    assert_eq!(
        query_param(url, "client_id").as_deref(),
        Some(fixture.info.client_id.as_str())
    );
    fixture.shutdown().await;
}

#[test]
fn debug_never_shows_the_secret_or_the_whole_id() {
    let env = env_of(&[(ENV_CLIENT_ID, GOOD_ID), (ENV_CLIENT_SECRET, GOOD_SECRET)]);
    let (client, source) = OAuthClient::resolve(&env, None).expect("resolved");
    let shown = format!("{client:?} {source:?}");
    assert!(!shown.contains(GOOD_SECRET) && !shown.contains("SENTINEL"));
    assert!(!shown.contains("1234567890"));
    assert!(shown.contains("redacted"));
}

#[test]
fn the_default_file_lives_in_the_per_user_config_folder() {
    let path = OAuthClient::default_file().expect("a config directory on this machine");
    assert_eq!(
        path.file_name().and_then(|n| n.to_str()),
        Some("oauth-client.json")
    );
    // The folder documented in docs/GOOGLE-SETUP.md, exactly, per OS (component-wise, case-sensitive).
    let dir = path.parent().expect("a parent folder");
    #[cfg(windows)]
    assert!(dir.ends_with("WhosMailing/WhosMailing/config"), "{dir:?}");
    #[cfg(target_os = "macos")]
    assert!(
        dir.ends_with("Library/Application Support/app.WhosMailing.WhosMailing"),
        "{dir:?}"
    );
    #[cfg(not(any(windows, target_os = "macos")))]
    assert!(dir.ends_with("whosmailing"), "{dir:?}");
}
