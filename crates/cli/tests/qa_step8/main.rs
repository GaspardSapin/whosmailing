//! QA step 8 of the CLI (spec `docs/specs/08-polish-packaging.md` P1, P8, D6, D10, I55), black box, written from the
//! spec and the binary: `whosmailing auth client --import FILE`, the long `--version`, the setup hints, and the build
//! script that composes the version text from `WHOSMAILING_REPOSITORY_URL`.
//!
//! What must hold:
//! - `auth client --import` never prints the client secret (stdout, stderr, human and `--json`, success and every
//!   failure), never writes anything when it refuses, and after **every** failure the old `oauth-client.json` is
//!   byte-identical and no temporary file is left in the folder;
//! - hostile files (a BOM, UTF-16, duplicate keys, `installed` and `web` together, a very deep or very large JSON, a
//!   directory, a device, a missing file) are a clean usage error, never a panic and never a crash of the process;
//! - the 64 KiB cap is exact; a destination that is read-only, in use, a directory, or in a folder that is a file fails
//!   cleanly; paths with spaces and accents work; two imports at once leave one valid file;
//! - `--version` and `-V` print what D10 says on stdout only, with no URL unless the build had one, and the build script
//!   refuses an invalid `WHOSMAILING_REPOSITORY_URL` without echoing its value;
//! - a missing OAuth client points to `GOOGLE-SETUP.md` and `whosmailing auth client`, with no secret.
//!
//! Every path has a space (and some an accent) and is a separate argument, never a shell string. No network, no keyring,
//! no fake endpoint. The user's real `oauth-client.json` is never read: `--config-dir` is always a temporary folder, and
//! the commands that would read the default folder are given an incomplete environment so they stop before it.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

const CLIENT_ID: &str = "qa-client-abcdefghijklmnopqrstuvwx.apps.googleusercontent.com";
/// A secret that must never appear in any output.
const SECRET: &str = "SENTINEL_QA8_CLIENT_SECRET_do_not_print";
const OLD_BYTES: &[u8] =
    b"{\"installed\":{\"client_id\":\"old-id\",\"client_secret\":\"OLD_SENTINEL_SECRET\"}}";
const CAP: usize = 64 * 1024;

fn whosmailing(args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_whosmailing"));
    cmd.args(args)
        .env_remove("WHOSMAILING_GOOGLE_CLIENT_ID")
        .env_remove("WHOSMAILING_GOOGLE_CLIENT_SECRET")
        .env_remove("WHOSMAILING_REPOSITORY_URL")
        .stdin(Stdio::null());
    cmd
}

fn code(o: &Output) -> i32 {
    o.status
        .code()
        .expect("the process ended with an exit code, not a signal or a crash")
}

fn text(o: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

/// A temporary tree with a space and accents in its names.
struct Tree {
    _tmp: tempfile::TempDir,
    /// `<tmp>/dossier été & co`, where sources live.
    src: PathBuf,
    /// `<tmp>/config é dir`, the destination folder (not created).
    config: PathBuf,
}

fn tree() -> Tree {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("dossier \u{e9}t\u{e9} & co");
    std::fs::create_dir_all(&src).expect("create the source folder");
    let config = tmp.path().join("config \u{e9} dir");
    Tree {
        _tmp: tmp,
        src,
        config,
    }
}

fn client_json(id: &str, secret: &str) -> String {
    format!(
        r#"{{"installed":{{"client_id":"{id}","project_id":"p","auth_uri":"https://auth.invalid/","token_uri":"https://token.invalid/","client_secret":"{secret}","redirect_uris":["http://localhost"]}}}}"#
    )
}

fn import(file: &Path, config: &Path, extra: &[&str]) -> Output {
    whosmailing(&["auth", "client", "--import"])
        .arg(file)
        .arg("--config-dir")
        .arg(config)
        .args(extra)
        .output()
        .expect("spawn whosmailing")
}

fn put(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).expect("write the source");
    path
}

/// The invariant of every refusal: a clean usage or store error, no secret anywhere, the old file intact and no
/// temporary file left.
fn assert_refused_cleanly(label: &str, o: &Output, config: &Path, old: Option<&[u8]>) {
    let c = code(o);
    assert!(
        c == 2 || c == 3,
        "{label}: exit {c} is neither usage (2) nor store (3): {}",
        text(o)
    );
    let all = text(o);
    assert!(
        !all.contains(SECRET),
        "{label}: the secret was printed: {all}"
    );
    assert!(
        !all.contains("OLD_SENTINEL_SECRET"),
        "{label}: the old secret was printed"
    );
    assert!(
        !all.to_lowercase().contains("panicked"),
        "{label}: a panic message: {all}"
    );
    assert!(o.stdout.is_empty(), "{label}: stdout must be empty: {all}");
    if let Some(old) = old {
        assert_eq!(
            std::fs::read(config.join("oauth-client.json")).expect("the old file is still there"),
            old,
            "{label}: the old file changed"
        );
    } else {
        assert!(
            !config.join("oauth-client.json").exists(),
            "{label}: a file appeared"
        );
    }
    if config.is_dir() {
        for entry in std::fs::read_dir(config).expect("read_dir").flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            assert!(!name.contains(".tmp"), "{label}: leftover {name}");
        }
    }
}

fn with_old_file(config: &Path) {
    std::fs::create_dir_all(config).expect("config dir");
    std::fs::write(config.join("oauth-client.json"), OLD_BYTES).expect("old file");
}

// ----------------------------------------------------------------------------------------------
// auth client --import: hostile files
// ----------------------------------------------------------------------------------------------

fn utf16(text: &str, bom: bool, little: bool) -> Vec<u8> {
    let mut out = Vec::new();
    if bom {
        out.extend(if little { [0xFF, 0xFE] } else { [0xFE, 0xFF] });
    }
    for unit in text.encode_utf16() {
        out.extend(if little {
            unit.to_le_bytes()
        } else {
            unit.to_be_bytes()
        });
    }
    out
}

fn hostile_files() -> Vec<(&'static str, Vec<u8>)> {
    let good = client_json(CLIENT_ID, SECRET);
    let mut bom = vec![0xEF, 0xBB, 0xBF];
    bom.extend(good.as_bytes());
    let deep_open = "[".repeat(30_000);
    let deep_close = "]".repeat(30_000);
    let deep_web = format!(r#"{{"web":{deep_open}{deep_close},"installed":null}}"#);
    let long_id = "a".repeat(257);
    let many_keys: String = (0..3_000).map(|i| format!(r#","k{i}":{i}"#)).collect();
    vec![
        ("utf8-bom", bom),
        ("utf16le-bom", utf16(&good, true, true)),
        ("utf16be-bom", utf16(&good, true, false)),
        ("utf16le-no-bom", utf16(&good, false, true)),
        (
            "duplicate-installed",
            format!(
                r#"{{"installed":{{"client_id":"{CLIENT_ID}","client_secret":"{SECRET}"}},"installed":{{"client_id":"{CLIENT_ID}","client_secret":"{SECRET}"}}}}"#
            )
            .into_bytes(),
        ),
        (
            "duplicate-secret-inside",
            format!(
                r#"{{"installed":{{"client_id":"{CLIENT_ID}","client_secret":"{SECRET}","client_secret":"other{SECRET}"}}}}"#
            )
            .into_bytes(),
        ),
        (
            "duplicate-id-inside",
            format!(
                r#"{{"installed":{{"client_id":"a","client_id":"{CLIENT_ID}","client_secret":"{SECRET}"}}}}"#
            )
            .into_bytes(),
        ),
        (
            "web-only",
            format!(r#"{{"web":{{"client_id":"{CLIENT_ID}","client_secret":"{SECRET}"}}}}"#)
                .into_bytes(),
        ),
        (
            "flat-shape",
            format!(r#"{{"client_id":"{CLIENT_ID}","client_secret":"{SECRET}"}}"#).into_bytes(),
        ),
        ("installed-null", br#"{"installed":null}"#.to_vec()),
        ("installed-array", br#"{"installed":[]}"#.to_vec()),
        ("installed-string", br#"{"installed":"x"}"#.to_vec()),
        ("installed-empty-object", br#"{"installed":{}}"#.to_vec()),
        ("top-level-array", b"[]".to_vec()),
        ("top-level-string", b"\"x\"".to_vec()),
        ("empty-file", Vec::new()),
        ("just-whitespace", b"  \n\t ".to_vec()),
        ("nul-bytes", vec![0; 4096]),
        (
            "id-number",
            format!(r#"{{"installed":{{"client_id":123,"client_secret":"{SECRET}"}}}}"#).into_bytes(),
        ),
        (
            "id-empty",
            format!(r#"{{"installed":{{"client_id":"","client_secret":"{SECRET}"}}}}"#).into_bytes(),
        ),
        (
            "secret-empty",
            format!(r#"{{"installed":{{"client_id":"{CLIENT_ID}","client_secret":""}}}}"#).into_bytes(),
        ),
        (
            "id-too-long",
            format!(r#"{{"installed":{{"client_id":"{long_id}","client_secret":"{SECRET}"}}}}"#).into_bytes(),
        ),
        (
            "id-with-space",
            format!(r#"{{"installed":{{"client_id":"a b","client_secret":"{SECRET}"}}}}"#).into_bytes(),
        ),
        (
            "id-with-newline",
            format!(r#"{{"installed":{{"client_id":"a\nb","client_secret":"{SECRET}"}}}}"#).into_bytes(),
        ),
        (
            "id-with-nul",
            format!(r#"{{"installed":{{"client_id":"a\u0000b","client_secret":"{SECRET}"}}}}"#).into_bytes(),
        ),
        (
            "id-non-ascii",
            format!(r#"{{"installed":{{"client_id":"caf\u00e9","client_secret":"{SECRET}"}}}}"#).into_bytes(),
        ),
        (
            "secret-with-space-after-sentinel",
            format!(r#"{{"installed":{{"client_id":"{CLIENT_ID}","client_secret":"{SECRET} x"}}}}"#).into_bytes(),
        ),
        (
            "secret-with-control",
            format!(r#"{{"installed":{{"client_id":"{CLIENT_ID}","client_secret":"{SECRET}\u007f"}}}}"#).into_bytes(),
        ),
        (
            "secret-with-bidi",
            format!(r#"{{"installed":{{"client_id":"{CLIENT_ID}","client_secret":"{SECRET}\u202e"}}}}"#).into_bytes(),
        ),
        ("deep-nesting-in-web", deep_web.into_bytes()),
        (
            "truncated",
            good.as_bytes()[..good.len() / 2].to_vec(),
        ),
        (
            "trailing-garbage",
            format!("{good} garbage").into_bytes(),
        ),
        (
            "two-documents",
            format!("{good}{good}").into_bytes(),
        ),
        (
            "comment-in-json",
            format!("/* c */ {good}").into_bytes(),
        ),
        (
            "single-quotes",
            format!(r"{{'installed':{{'client_id':'{CLIENT_ID}','client_secret':'{SECRET}'}}}}").into_bytes(),
        ),
        (
            "id-but-no-secret-key",
            format!(r#"{{"installed":{{"client_id":"{CLIENT_ID}","client_secret_typo":"{SECRET}"}}}}"#).into_bytes(),
        ),
        (
            "oversized-by-one-byte",
            {
                let mut v = good.clone().into_bytes();
                v.resize(CAP + 1, b' ');
                v
            },
        ),
        (
            "oversized-with-many-keys",
            format!(
                r#"{{"installed":{{"client_id":"{CLIENT_ID}","client_secret":"{SECRET}"{many_keys}{many_keys}}}}}"#
            )
            .into_bytes(),
        ),
    ]
}

#[test]
fn every_hostile_file_is_refused_cleanly_with_no_secret_and_the_old_file_intact() {
    let t = tree();
    with_old_file(&t.config);
    let files = hostile_files();
    // The only files that may be accepted are those whose parse is valid; none of these is.
    for (name, bytes) in &files {
        let src = put(&t.src, &format!("{name}.json"), bytes);
        for extra in [&[][..], &["--json"]] {
            let o = import(&src, &t.config, extra);
            assert_refused_cleanly(&format!("{name} {extra:?}"), &o, &t.config, Some(OLD_BYTES));
        }
    }
    // The same files against a folder that does not exist: nothing is created.
    let fresh = t.config.parent().expect("parent").join("never created");
    for (name, _) in &files {
        let src = t.src.join(format!("{name}.json"));
        let o = import(&src, &fresh, &[]);
        assert_refused_cleanly(name, &o, &fresh, None);
        assert!(
            !fresh.exists(),
            "{name}: a refused import created the folder"
        );
    }
}

#[test]
fn a_refusal_in_json_mode_is_one_error_object_on_stderr_and_nothing_on_stdout() {
    let t = tree();
    let src = put(
        &t.src,
        "web.json",
        format!(r#"{{"web":{{"client_id":"{CLIENT_ID}","client_secret":"{SECRET}"}}}}"#).as_bytes(),
    );
    let o = import(&src, &t.config, &["--json"]);
    assert_eq!(code(&o), 2, "{}", text(&o));
    assert!(o.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&o.stderr);
    let v: Value = serde_json::from_str(stderr.lines().last().unwrap_or("")).expect("error JSON");
    assert!(v["error"]["code"].is_string(), "{v}");
    assert!(
        !stderr.contains(SECRET) && !stderr.contains(CLIENT_ID),
        "{stderr}"
    );
}

#[test]
fn the_64_kib_cap_is_exact_and_a_deep_but_legal_nesting_is_accepted() {
    let t = tree();
    // Exactly 65,536 bytes of valid JSON (padded with trailing whitespace): accepted.
    let mut at_cap = client_json(CLIENT_ID, SECRET).into_bytes();
    at_cap.resize(CAP, b' ');
    let src = put(&t.src, "at-cap.json", &at_cap);
    let o = import(&src, &t.config, &[]);
    assert_eq!(code(&o), 0, "{}", text(&o));
    assert!(!text(&o).contains(SECRET));
    // One byte more: refused, the first import's file untouched.
    let before = std::fs::read(t.config.join("oauth-client.json")).expect("written");
    let mut over = at_cap.clone();
    over.push(b' ');
    let src = put(&t.src, "over-cap.json", &over);
    let o = import(&src, &t.config, &[]);
    assert_refused_cleanly("over cap", &o, &t.config, Some(&before));
    // A nesting of 100 levels in an ignored key is below serde's limit: accepted, and the extra key is not copied.
    let nest = format!("{}{}", "[".repeat(100), "]".repeat(100));
    let json = format!(
        r#"{{"installed":{{"client_id":"{CLIENT_ID}","client_secret":"{SECRET}","x":{nest}}}}}"#
    );
    let src = put(&t.src, "nest100.json", json.as_bytes());
    let o = import(&src, &t.config, &[]);
    assert_eq!(code(&o), 0, "{}", text(&o));
    let written = std::fs::read_to_string(t.config.join("oauth-client.json")).expect("file");
    assert!(!written.contains("[[["), "{written}");
}

#[test]
fn a_very_deep_array_in_an_ignored_key_neither_crashes_the_process_nor_gets_copied() {
    // 30,000 levels in 60,000 bytes: legal JSON under the 64 KiB cap. The reader must not overflow its stack.
    let t = tree();
    let nest = format!("{}{}", "[".repeat(30_000), "]".repeat(30_000));
    let json = format!(
        r#"{{"installed":{{"client_id":"{CLIENT_ID}","client_secret":"{SECRET}","x":{nest}}}}}"#
    );
    let src = put(&t.src, "deep.json", json.as_bytes());
    let o = import(&src, &t.config, &[]);
    assert_eq!(code(&o), 0, "no crash, a clean answer: {}", text(&o));
    assert!(!text(&o).contains(SECRET));
    let written = std::fs::read_to_string(t.config.join("oauth-client.json")).expect("file");
    assert!(!written.contains("[["), "the ignored key is not copied");
}

#[test]
fn what_is_written_is_exactly_the_two_values_and_the_output_shows_only_a_tail_of_the_id() {
    let t = tree();
    let src = put(
        &t.src,
        "good.json",
        client_json(CLIENT_ID, SECRET).as_bytes(),
    );
    let o = import(&src, &t.config, &["--json"]);
    assert_eq!(code(&o), 0, "{}", text(&o));
    let all = text(&o);
    assert!(!all.contains(SECRET), "{all}");
    assert!(
        !all.contains(CLIENT_ID),
        "the whole id is not printed: {all}"
    );
    let v: Value = serde_json::from_slice(&o.stdout).expect("JSON on stdout");
    let keys: std::collections::BTreeSet<&str> = v
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        ["clientIdSuffix", "file", "folder", "imported", "replaced"]
            .into_iter()
            .collect()
    );
    let written: Value =
        serde_json::from_slice(&std::fs::read(t.config.join("oauth-client.json")).expect("file"))
            .expect("JSON");
    assert_eq!(
        written,
        serde_json::json!({"installed": {"client_id": CLIENT_ID, "client_secret": SECRET}})
    );
    // The accented folder name survives into the report.
    assert!(
        v["folder"]
            .as_str()
            .is_some_and(|f| f.contains("config \u{e9} dir")),
        "{v}"
    );
    // The human form: no secret either.
    let o = import(&src, &t.config, &[]);
    assert_eq!(code(&o), 0);
    assert!(!text(&o).contains(SECRET) && !text(&o).contains(CLIENT_ID));
}

#[test]
fn a_file_with_installed_and_web_together_keeps_only_the_desktop_client() {
    // Google's download holds one of the two keys; a hand-merged file holds both. The Desktop client is the one the
    // product can use (spec 08 P8), so it wins; the web client's values must never be written, printed or mixed in.
    const WEB_ID: &str = "qa-web-client-zzzzzzzzzzzzzzzzzzzz.apps.googleusercontent.com";
    const WEB_SECRET: &str = "SENTINEL_QA8_WEB_SECRET_do_not_use";
    let t = tree();
    for (label, body) in [
        (
            "installed-first",
            format!(
                r#"{{"installed":{{"client_id":"{CLIENT_ID}","client_secret":"{SECRET}"}},"web":{{"client_id":"{WEB_ID}","client_secret":"{WEB_SECRET}"}}}}"#
            ),
        ),
        (
            "web-first",
            format!(
                r#"{{"web":{{"client_id":"{WEB_ID}","client_secret":"{WEB_SECRET}"}},"installed":{{"client_id":"{CLIENT_ID}","client_secret":"{SECRET}"}}}}"#
            ),
        ),
    ] {
        let config = t.config.join(label);
        let src = put(&t.src, &format!("{label}.json"), body.as_bytes());
        let o = import(&src, &config, &["--json"]);
        let all = text(&o);
        assert_eq!(code(&o), 0, "{label}: {all}");
        for hidden in [SECRET, WEB_SECRET, WEB_ID, CLIENT_ID] {
            assert!(
                !all.contains(hidden),
                "{label}: printed a client value: {all}"
            );
        }
        let file = std::fs::read(config.join("oauth-client.json")).expect("the client file");
        let written: Value = serde_json::from_slice(&file).expect("JSON");
        assert_eq!(
            written,
            serde_json::json!({"installed": {"client_id": CLIENT_ID, "client_secret": SECRET}}),
            "{label}"
        );
        let raw = String::from_utf8_lossy(&file);
        assert!(
            !raw.contains(WEB_ID) && !raw.contains(WEB_SECRET) && !raw.contains("web"),
            "{label}: the web client leaked into the file: {raw}"
        );
    }
}

#[test]
fn nfc_nfd_and_unicode_paths_work_for_the_source_and_the_folder() {
    let t = tree();
    let nfd = "cle\u{301} client \u{4e2d}\u{6587} \u{1f511}.json";
    let src = put(&t.src, nfd, client_json(CLIENT_ID, SECRET).as_bytes());
    let config = t.config.join("sous dossier").join("\u{fc}ber\u{308} dir");
    let o = import(&src, &config, &[]);
    assert_eq!(code(&o), 0, "{}", text(&o));
    assert!(
        config.join("oauth-client.json").is_file(),
        "created recursively"
    );
    assert!(!text(&o).contains(SECRET));
}

#[test]
fn a_missing_empty_directory_or_device_source_is_a_clean_error() {
    let t = tree();
    with_old_file(&t.config);
    let dir = t.src.join("a folder.json");
    std::fs::create_dir_all(&dir).expect("dir");
    let mut sources = vec![t.src.join("absent.json"), dir, t.src.clone()];
    if cfg!(windows) {
        sources.push(PathBuf::from("NUL"));
        sources.push(PathBuf::from("\\\\.\\NUL"));
    } else {
        sources.push(PathBuf::from("/dev/null"));
        sources.push(PathBuf::from("/dev/zero"));
    }
    for src in sources {
        let o = import(&src, &t.config, &[]);
        assert_refused_cleanly(&format!("{src:?}"), &o, &t.config, Some(OLD_BYTES));
    }
}

// ----------------------------------------------------------------------------------------------
// auth client --import: destinations
// ----------------------------------------------------------------------------------------------

#[test]
fn a_directory_named_like_the_client_file_is_refused_and_left_alone() {
    let t = tree();
    let blocker = t.config.join("oauth-client.json");
    std::fs::create_dir_all(&blocker).expect("a directory in the way");
    std::fs::write(blocker.join("keep.txt"), b"keep").expect("content");
    let src = put(
        &t.src,
        "good.json",
        client_json(CLIENT_ID, SECRET).as_bytes(),
    );
    let o = import(&src, &t.config, &[]);
    let c = code(&o);
    assert!(c == 2 || c == 3, "{}", text(&o));
    assert!(!text(&o).contains(SECRET));
    assert!(blocker.is_dir(), "the directory is still a directory");
    assert_eq!(
        std::fs::read(blocker.join("keep.txt")).expect("kept"),
        b"keep"
    );
}

#[test]
fn a_config_folder_that_is_a_file_fails_cleanly_and_the_file_is_untouched() {
    let t = tree();
    std::fs::write(&t.config, b"i am a file").expect("a file where the folder goes");
    let src = put(
        &t.src,
        "good.json",
        client_json(CLIENT_ID, SECRET).as_bytes(),
    );
    let o = import(&src, &t.config, &[]);
    let c = code(&o);
    assert!(c == 2 || c == 3, "{}", text(&o));
    assert!(o.stdout.is_empty());
    assert!(!text(&o).contains(SECRET));
    assert_eq!(
        std::fs::read(&t.config).expect("still a file"),
        b"i am a file"
    );
}

#[test]
fn a_read_only_destination_is_either_kept_or_replaced_whole_never_half_written() {
    let t = tree();
    with_old_file(&t.config);
    let dest = t.config.join("oauth-client.json");
    let mut perms = std::fs::metadata(&dest).expect("meta").permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&dest, perms).expect("read-only");
    let src = put(
        &t.src,
        "good.json",
        client_json(CLIENT_ID, SECRET).as_bytes(),
    );
    let o = import(&src, &t.config, &[]);
    let now = std::fs::read(&dest).expect("the destination still exists");
    assert!(!text(&o).contains(SECRET));
    if code(&o) == 0 {
        // Replaced whole: the new content, valid JSON.
        let v: Value = serde_json::from_slice(&now).expect("valid JSON");
        assert_eq!(v["installed"]["client_secret"], SECRET);
    } else {
        assert_refused_cleanly("read-only destination", &o, &t.config, Some(OLD_BYTES));
    }
    let mut perms = std::fs::metadata(&dest).expect("meta").permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    std::fs::set_permissions(&dest, perms).expect("restore so the temp dir can be removed");
}

#[cfg(unix)]
#[test]
fn a_read_only_folder_fails_cleanly_on_unix() {
    use std::os::unix::fs::PermissionsExt;
    let t = tree();
    with_old_file(&t.config);
    std::fs::set_permissions(&t.config, std::fs::Permissions::from_mode(0o500)).expect("chmod");
    let src = put(
        &t.src,
        "good.json",
        client_json(CLIENT_ID, SECRET).as_bytes(),
    );
    let o = import(&src, &t.config, &[]);
    let writable = std::fs::write(t.config.join("probe"), b"x").is_ok(); // root ignores the mode
    std::fs::set_permissions(&t.config, std::fs::Permissions::from_mode(0o700))
        .expect("chmod back");
    if !writable {
        assert_refused_cleanly("read-only folder", &o, &t.config, Some(OLD_BYTES));
    }
}

#[cfg(windows)]
#[test]
fn a_destination_open_without_sharing_fails_cleanly_and_keeps_the_old_file() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = tree();
    with_old_file(&t.config);
    let dest = t.config.join("oauth-client.json");
    // Share mode 0: nobody else may open, rename or delete it while this handle lives.
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&dest)
        .expect("hold the destination");
    let src = put(
        &t.src,
        "good.json",
        client_json(CLIENT_ID, SECRET).as_bytes(),
    );
    let o = import(&src, &t.config, &[]);
    drop(held);
    assert_refused_cleanly("destination in use", &o, &t.config, Some(OLD_BYTES));
    // Once released the same command works.
    let o = import(&src, &t.config, &[]);
    assert_eq!(code(&o), 0, "{}", text(&o));
}

#[test]
fn importing_the_file_in_place_keeps_a_valid_client() {
    let t = tree();
    std::fs::create_dir_all(&t.config).expect("dir");
    let dest = put(
        &t.config,
        "oauth-client.json",
        client_json(CLIENT_ID, SECRET).as_bytes(),
    );
    let o = import(&dest, &t.config, &[]);
    assert_eq!(code(&o), 0, "{}", text(&o));
    let v: Value = serde_json::from_slice(&std::fs::read(&dest).expect("file")).expect("JSON");
    assert_eq!(v["installed"]["client_secret"], SECRET);
}

#[test]
fn eight_imports_at_once_leave_one_valid_whole_file_and_no_temporary_file() {
    let t = tree();
    std::fs::create_dir_all(&t.config).expect("dir");
    let secrets: Vec<String> = (0..8)
        .map(|i| format!("SECRET_NUMBER_{i}_xxxxxxxxxxxx"))
        .collect();
    let sources: Vec<PathBuf> = secrets
        .iter()
        .enumerate()
        .map(|(i, s)| {
            put(
                &t.src,
                &format!("c{i}.json"),
                client_json(&format!("id-{i}.example"), s).as_bytes(),
            )
        })
        .collect();
    let children: Vec<_> = sources
        .iter()
        .map(|src| {
            whosmailing(&["auth", "client", "--import"])
                .arg(src)
                .arg("--config-dir")
                .arg(&t.config)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn")
        })
        .collect();
    let mut ok = 0;
    for child in children {
        let o = child.wait_with_output().expect("wait");
        let c = code(&o);
        assert!(c == 0 || c == 2 || c == 3, "exit {c}: {}", text(&o));
        if c == 0 {
            ok += 1;
        }
        for s in &secrets {
            assert!(!text(&o).contains(s.as_str()), "a secret was printed");
        }
    }
    assert!(ok >= 1, "at least one import succeeded");
    let bytes = std::fs::read(t.config.join("oauth-client.json")).expect("file");
    let v: Value = serde_json::from_slice(&bytes).expect("one whole valid document");
    let secret = v["installed"]["client_secret"].as_str().expect("secret");
    let id = v["installed"]["client_id"].as_str().expect("id");
    let i = secrets
        .iter()
        .position(|s| s == secret)
        .expect("one of the secrets");
    assert_eq!(
        id,
        format!("id-{i}.example"),
        "id and secret come from the same file"
    );
    for entry in std::fs::read_dir(&t.config).expect("read_dir").flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        assert_eq!(name, "oauth-client.json", "leftover {name}");
    }
}

#[test]
fn the_import_flag_alone_and_the_hidden_flag_without_it_are_usage_errors() {
    let o = whosmailing(&["auth", "client", "--import"])
        .output()
        .expect("spawn");
    assert_eq!(code(&o), 2, "{}", text(&o));
    let o = whosmailing(&["auth", "client", "--config-dir", "x"])
        .output()
        .expect("spawn");
    assert_eq!(code(&o), 2, "{}", text(&o));
    // Two files: refused by clap (one value).
    let t = tree();
    let a = put(&t.src, "a.json", b"{}");
    let o = whosmailing(&["auth", "client", "--import"])
        .arg(&a)
        .arg(&a)
        .arg("--config-dir")
        .arg(&t.config)
        .output()
        .expect("spawn");
    assert_eq!(code(&o), 2, "{}", text(&o));
    assert!(!t.config.exists());
}

// ----------------------------------------------------------------------------------------------
// --version and -V
// ----------------------------------------------------------------------------------------------

fn root_version() -> String {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
    let text = std::fs::read_to_string(manifest).expect("root Cargo.toml");
    let table = text
        .split("[workspace.package]")
        .nth(1)
        .expect("workspace.package");
    let line = table
        .lines()
        .find(|l| l.trim_start().starts_with("version"))
        .expect("version line");
    line.split('"').nth(1).expect("quoted").to_owned()
}

#[test]
fn the_long_version_is_exactly_what_d10_says_on_stdout_only() {
    let version = root_version();
    assert_eq!(
        version,
        env!("CARGO_PKG_VERSION"),
        "the binary carries the workspace version"
    );
    {
        let flag = "--version";
        let o = whosmailing(&[flag]).output().expect("spawn");
        assert_eq!(code(&o), 0);
        assert!(
            o.stderr.is_empty(),
            "stderr: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        let out = String::from_utf8(o.stdout).expect("UTF-8");
        assert!(!out.contains('\r'), "LF only");
        assert!(out.ends_with('\n'));
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 4, "{out}");
        assert_eq!(lines[0], format!("whosmailing {version}"));
        assert!(
            lines[1].contains("AGPL-3.0-only") && lines[1].contains("LICENSE"),
            "{out}"
        );
        assert!(lines[2].starts_with("source: "), "{out}");
        assert_eq!(
            lines[3],
            "third-party notices: THIRD-PARTY-NOTICES.md next to this program"
        );
        // A plain build has the neutral source line and no URL at all (I55).
        if option_env!("WHOSMAILING_REPOSITORY_URL").is_none() {
            assert_eq!(
                lines[2],
                format!(
                    "source: distributed with this program (whosmailing-{version}-source.tar.gz)"
                )
            );
            assert!(!out.contains("http"), "{out}");
            assert!(!out.to_lowercase().contains("github"), "{out}");
        }
        // No build-machine path, user name or absolute path.
        assert!(
            !out.contains(":\\") && !out.contains("/home/") && !out.contains("/Users/"),
            "{out}"
        );
    }
}

#[test]
fn the_short_flag_is_short_and_both_flags_ignore_what_follows_in_the_usual_clap_way() {
    let version = root_version();
    let o = whosmailing(&["-V"]).output().expect("spawn");
    assert_eq!(code(&o), 0);
    assert_eq!(
        String::from_utf8_lossy(&o.stdout),
        format!("whosmailing {version}\n")
    );
    assert!(o.stderr.is_empty());
    // Version wins over a command that would otherwise need arguments or a database.
    for args in [
        &["--version", "scan"][..],
        &["-V", "demo", "generate"],
        &["scan", "--version"],
        &["trash", "apply", "-V"],
    ] {
        let o = whosmailing(args).output().expect("spawn");
        assert_eq!(code(&o), 0, "{args:?}: {}", text(&o));
        assert!(o.stderr.is_empty(), "{args:?}");
        assert!(
            String::from_utf8_lossy(&o.stdout).contains(&version),
            "{args:?}"
        );
    }
    // A flag that looks like it but is not: a usage error, not a version.
    for args in [&["-v"][..], &["--Version"], &["--versions"]] {
        let o = whosmailing(args).output().expect("spawn");
        assert_eq!(code(&o), 2, "{args:?}: {}", text(&o));
    }
}

#[test]
fn the_version_flags_touch_no_file_and_no_network_even_with_a_poisoned_environment() {
    let t = tree();
    let o = whosmailing(&["--version"])
        .env("WHOSMAILING_DB", t.src.join("must-not-be-created.db"))
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .env("WHOSMAILING_GOOGLE_CLIENT_ID", "x")
        .current_dir(&t.src)
        .output()
        .expect("spawn");
    assert_eq!(code(&o), 0);
    let created: Vec<_> = std::fs::read_dir(&t.src)
        .expect("read_dir")
        .flatten()
        .collect();
    assert!(created.is_empty(), "{created:?}");
}

// ----------------------------------------------------------------------------------------------
// The build script, run as a program (spec D10: an invalid URL fails the build, never silently dropped)
// ----------------------------------------------------------------------------------------------

struct BuildScript {
    _tmp: tempfile::TempDir,
    exe: PathBuf,
    out_dir: PathBuf,
}

fn build_script() -> BuildScript {
    let tmp = tempfile::tempdir().expect("tempdir");
    let exe = tmp.path().join(if cfg!(windows) {
        "build script.exe"
    } else {
        "build_script"
    });
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("build.rs");
    let compiled = Command::new(rustc)
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "bin",
            "--crate-name",
            "qa_build_script",
            "-o",
        ])
        .arg(&exe)
        .arg(&source)
        .output()
        .expect("run rustc");
    assert!(
        compiled.status.success(),
        "build.rs compiles on its own: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let out_dir = tmp.path().join("out dir");
    std::fs::create_dir_all(&out_dir).expect("out dir");
    BuildScript {
        _tmp: tmp,
        exe,
        out_dir,
    }
}

fn run_build(b: &BuildScript, url: Option<&str>) -> (Output, Option<String>) {
    let long = b.out_dir.join("long_version.txt");
    let _ = std::fs::remove_file(&long);
    let mut cmd = Command::new(&b.exe);
    cmd.env_clear()
        .env("CARGO_PKG_VERSION", "9.9.9")
        .env("CARGO_PKG_LICENSE", "AGPL-3.0-only")
        .env("OUT_DIR", &b.out_dir);
    if let Some(url) = url {
        cmd.env("WHOSMAILING_REPOSITORY_URL", url);
    }
    if cfg!(windows) {
        cmd.env(
            "SystemRoot",
            std::env::var("SystemRoot").unwrap_or_default(),
        );
    }
    let o = cmd.output().expect("run the build script");
    let written = std::fs::read_to_string(&long).ok();
    (o, written)
}

#[test]
fn the_build_script_neutral_text_when_the_url_is_unset_empty_or_blank() {
    let b = build_script();
    for url in [None, Some(""), Some("   "), Some("\t\n ")] {
        let (o, text) = run_build(&b, url);
        assert!(
            o.status.success(),
            "{url:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        let text = text.expect("the text was written");
        assert!(
            text.contains(
                "source: distributed with this program (whosmailing-9.9.9-source.tar.gz)"
            ),
            "{url:?}: {text}"
        );
        assert!(!text.contains("http"), "{text}");
        let stdout = String::from_utf8_lossy(&o.stdout);
        assert!(
            stdout.contains("cargo:rerun-if-env-changed=WHOSMAILING_REPOSITORY_URL"),
            "a change of the variable must rebuild the crate: {stdout}"
        );
    }
}

#[test]
fn the_build_script_takes_a_valid_url_trims_it_and_prints_it_once() {
    let b = build_script();
    let at_limit = format!(
        "https://example.org/{}",
        "a".repeat(200 - "https://example.org/".len())
    );
    assert_eq!(at_limit.len(), 200);
    for url in [
        "https://example.org/owner/repo",
        "  https://example.org/owner/repo \n",
        "https://example.org:8443/a/b.c-d_e~f",
        "https://example.org/#fragment",
        at_limit.as_str(),
    ] {
        let (o, text) = run_build(&b, Some(url));
        assert!(
            o.status.success(),
            "{url:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        let text = text.expect("written");
        let source_line = text
            .lines()
            .find(|l| l.starts_with("source: "))
            .expect("source line");
        assert_eq!(source_line, format!("source: {}", url.trim()), "{url:?}");
        assert_eq!(text.lines().count(), 4, "one line, never two: {text:?}");
    }
}

#[test]
fn the_build_script_refuses_every_invalid_url_and_never_echoes_the_value() {
    let b = build_script();
    let too_long = format!(
        "https://example.org/{}",
        "a".repeat(200 - "https://example.org/".len() + 1)
    );
    assert_eq!(too_long.len(), 201);
    let invalid: Vec<(&str, String)> = vec![
        ("http scheme", "http://SENTINELHOST.example/x".to_owned()),
        ("no scheme", "SENTINELHOST.example/x".to_owned()),
        (
            "upper-case scheme",
            "HTTPS://SENTINELHOST.example/x".to_owned(),
        ),
        ("ftp", "ftp://SENTINELHOST.example/x".to_owned()),
        ("javascript", "javascript:SENTINELHOST".to_owned()),
        ("file", "file:///SENTINELHOST".to_owned()),
        (
            "userinfo",
            "https://user:pass@SENTINELHOST.example/".to_owned(),
        ),
        (
            "userinfo only user",
            "https://SENTINELUSER@host.example/".to_owned(),
        ),
        (
            "empty userinfo",
            "https://@SENTINELHOST.example/".to_owned(),
        ),
        (
            "query",
            "https://SENTINELHOST.example/?token=abc".to_owned(),
        ),
        (
            "query after fragment",
            "https://SENTINELHOST.example/#a?b".to_owned(),
        ),
        ("space", "https://SENTINELHOST.example/a b".to_owned()),
        (
            "newline inside",
            "https://SENTINELHOST.example/a\nb".to_owned(),
        ),
        (
            "carriage return inside",
            "https://SENTINELHOST.example/a\rb".to_owned(),
        ),
        ("tab inside", "https://SENTINELHOST.example/a\tb".to_owned()),
        (
            "delete char",
            "https://SENTINELHOST.example/a\u{7f}b".to_owned(),
        ),
        (
            "non-ascii",
            "https://SENTINELHOST.example/caf\u{e9}".to_owned(),
        ),
        (
            "bidi override",
            "https://SENTINELHOST.example/\u{202e}x".to_owned(),
        ),
        (
            "zero width",
            "https://SENTINELHOST.example/\u{200b}x".to_owned(),
        ),
        ("no host", "https://".to_owned()),
        ("no host path", "https:///SENTINELPATH".to_owned()),
        ("host only query", "https://?SENTINELQ".to_owned()),
        ("201 bytes", too_long),
        (
            "backslash userinfo",
            "https://SENTINELHOST.example\\@good.example/".to_owned(),
        ),
    ];
    for (why, url) in invalid {
        let (o, text) = run_build(&b, Some(&url));
        assert!(
            !o.status.success(),
            "{why}: must fail the build, got {text:?}"
        );
        assert!(
            text.is_none(),
            "{why}: no text may be written for an invalid URL"
        );
        let stderr = String::from_utf8_lossy(&o.stderr);
        assert!(
            stderr.contains("WHOSMAILING_REPOSITORY_URL"),
            "{why}: the message names the variable: {stderr}"
        );
        for marker in [
            "SENTINELHOST",
            "SENTINELUSER",
            "SENTINELPATH",
            "SENTINELQ",
            "pass@",
        ] {
            assert!(
                !stderr.contains(marker),
                "{why}: the value was echoed: {stderr}"
            );
        }
        assert!(
            !String::from_utf8_lossy(&o.stdout).contains("SENTINEL"),
            "{why}: the value was echoed on stdout"
        );
    }
}

// ----------------------------------------------------------------------------------------------
// The setup hints
// ----------------------------------------------------------------------------------------------

#[test]
fn a_missing_oauth_client_points_to_the_setup_file_and_the_check_command_with_no_secret() {
    // Only one of the two variables: the command stops before it reads the user's config folder, the keyring or the
    // network (so this never touches the real `oauth-client.json`).
    for (args, json) in [
        (&["auth", "client"][..], false),
        (&["auth", "client", "--json"][..], true),
    ] {
        let o = whosmailing(args)
            .env("WHOSMAILING_GOOGLE_CLIENT_ID", CLIENT_ID)
            .output()
            .expect("spawn");
        assert_eq!(code(&o), 6, "{}", text(&o));
        let all = text(&o);
        assert!(all.contains("GOOGLE-SETUP.md"), "{all}");
        assert!(all.contains("whosmailing auth client"), "{all}");
        assert!(!all.contains(SECRET));
        assert!(
            !all.contains("http"),
            "no URL in the hint (invariant I1): {all}"
        );
        if json {
            let stderr = String::from_utf8_lossy(&o.stderr);
            let v: Value = serde_json::from_str(stderr.lines().last().unwrap_or("")).expect("JSON");
            assert_eq!(v["error"]["code"], "authNotConfigured");
            assert_eq!(v["error"]["exitCode"], 6);
        }
    }
    // The login says the same and creates nothing (no database, no folder).
    let t = tree();
    let db = t.src.join("never.db");
    let o = whosmailing(&[
        "auth",
        "login",
        "--email",
        "a@gmail.com",
        "--no-browser",
        "--db",
    ])
    .arg(&db)
    .env("WHOSMAILING_GOOGLE_CLIENT_SECRET", SECRET)
    .output()
    .expect("spawn");
    assert_eq!(code(&o), 6, "{}", text(&o));
    assert!(text(&o).contains("GOOGLE-SETUP.md"));
    assert!(!text(&o).contains(SECRET));
    assert!(!db.exists(), "a failed login created a database");
}

#[test]
fn a_malformed_environment_client_is_the_same_clean_error_and_never_echoes_the_value() {
    for (id, secret) in [
        ("has a space", SECRET),
        (CLIENT_ID, "line\nbreak SENTINEL_NEWLINE_SECRET"),
        ("caf\u{e9}", SECRET),
    ] {
        let o = whosmailing(&["auth", "client"])
            .env("WHOSMAILING_GOOGLE_CLIENT_ID", id)
            .env("WHOSMAILING_GOOGLE_CLIENT_SECRET", secret)
            .output()
            .expect("spawn");
        assert_eq!(code(&o), 6, "{}", text(&o));
        let all = text(&o);
        assert!(
            !all.contains(SECRET) && !all.contains("SENTINEL_NEWLINE_SECRET"),
            "{all}"
        );
        assert!(!all.contains("has a space"), "{all}");
        assert!(all.contains("GOOGLE-SETUP.md"), "{all}");
    }
}
