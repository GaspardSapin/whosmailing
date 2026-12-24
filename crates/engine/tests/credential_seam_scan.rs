//! Source scan of the engine: the credential seam is one place (spec 09 D5, invariant I68).
//!
//! `src/credentials.rs` is the only file that turns a stored credential into IMAP credentials, decides whether a
//! refused authentication is tried again, and remembers an app password that was refused. The scan fails when
//! another file starts to do any of that again (the four retry loops of step 3 to 8 were removed for this):
//!
//! - building `ImapCredentials` or `Xoauth2`;
//! - asking the token provider for an access token for a connection (the forced refresh of `token_status` is the
//!   one exception, it opens no connection);
//! - invalidating a cached token anywhere in a run (`scan/`, `sync/`, `attachments/`, `trash/`, `folders.rs`,
//!   `examine.rs`): a refusal there goes through `Shared::refused`;
//! - naming a credential store (`config.credentials`, `config.app_passwords`) outside the files that save or
//!   delete an entry at login and logout.
//!
//! Whole-line comments are ignored; the scan reads the sources, it does not run anything.

use std::fs;
use std::path::{Path, PathBuf};

/// The seam itself.
const SEAM: &str = "credentials.rs";

/// Files that may save or delete an entry, or build the token provider (not read an entry for a connection).
const STORE_FILES: &[&str] = &[
    "config.rs",
    "credentials.rs",
    "lib.rs",
    "login.rs",
    "login_password.rs",
    "logout.rs",
];

/// Files that may call `invalidate` or `access_token`: the seam, the OAuth login rollback and logout of the
/// grant it owns, and the forced refresh of `token_status`.
const TOKEN_FILES: &[&str] = &["credentials.rs", "login.rs", "logout.rs", "status.rs"];

/// Folders and files where a connection is made or a run is executed: no token handling at all.
const RUN_PARTS: &[&str] = &[
    "scan",
    "sync",
    "attachments",
    "trash",
    "folders.rs",
    "examine.rs",
];

fn sources() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut out = Vec::new();
    walk(&root, &root, &mut out);
    assert!(out.len() > 20, "the scan found only {} files", out.len());
    out
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
    for entry in fs::read_dir(dir).expect("a readable folder") {
        let path: PathBuf = entry.expect("an entry").path();
        if path.is_dir() {
            walk(root, &path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text = fs::read_to_string(&path).expect("a UTF-8 source");
            let relative = path
                .strip_prefix(root)
                .expect("under src")
                .to_string_lossy()
                .replace('\\', "/");
            out.push((relative, code_only(&text)));
        }
    }
}

/// The source without whole-line comments (`//`, `///`, `//!`) and without `#[cfg(test)]` modules at the end.
fn code_only(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    match out.find("#[cfg(test)]\nmod ") {
        Some(at) => out[..at].to_owned(),
        None => out,
    }
}

fn is_seam(file: &str) -> bool {
    file == SEAM
}

fn in_run_part(file: &str) -> bool {
    RUN_PARTS
        .iter()
        .any(|part| file == *part || file.starts_with(&format!("{part}/")))
}

#[test]
fn only_the_seam_builds_imap_credentials() {
    for (file, code) in sources() {
        if is_seam(&file) {
            continue;
        }
        for token in ["ImapCredentials", "Xoauth2"] {
            assert!(
                !code.contains(token),
                "{file} names {token}: go through the seam (I68)"
            );
        }
    }
}

#[test]
fn a_connection_never_asks_the_provider_for_a_token_outside_the_seam() {
    for (file, code) in sources() {
        if TOKEN_FILES.contains(&file.as_str()) {
            continue;
        }
        for token in [".access_token(", ".invalidate(", ".seed("] {
            assert!(
                !code.contains(token),
                "{file} calls `{token}`: go through the seam (I68)"
            );
        }
    }
}

#[test]
fn a_run_never_touches_a_token_a_provider_or_a_credential_store() {
    for (file, code) in sources() {
        if !in_run_part(&file) {
            continue;
        }
        for token in [
            ".provider()",
            "TokenProvider",
            ".invalidate(",
            ".access_token(",
            "config.credentials",
            "config.app_passwords",
            "AppPasswordGate",
        ] {
            assert!(
                !code.contains(token),
                "{file} names `{token}`: a run asks the seam (I68)"
            );
        }
    }
}

#[test]
fn a_refusal_in_a_run_is_decided_by_the_seam() {
    // The two mid-session sites call `refused`, and neither decides a retry on its own.
    let all = sources();
    for file in ["scan/worker.rs", "sync/conn.rs"] {
        let (_, code) = all
            .iter()
            .find(|(f, _)| f == file)
            .expect("the file exists");
        assert!(
            code.contains(".refused("),
            "{file} must ask `Shared::refused` after AuthRejected"
        );
    }
}

#[test]
fn only_the_login_logout_and_seam_files_name_a_credential_store() {
    for (file, code) in sources() {
        if STORE_FILES.contains(&file.as_str()) {
            continue;
        }
        for token in [
            "config.credentials",
            "config.app_passwords",
            "CredentialStore",
            "KeyringStore",
        ] {
            assert!(
                !code.contains(token),
                "{file} names `{token}`: a stored credential is read only by the seam (I68)"
            );
        }
    }
}

#[test]
fn nothing_outside_the_seam_reads_an_app_password_entry_for_a_connection() {
    // The login and logout files write or delete an entry; reading one back belongs to the seam (I64).
    for (file, code) in sources() {
        if is_seam(&file) {
            continue;
        }
        assert!(
            !code.contains("AppPassword::from_secret"),
            "{file} re-parses an entry: only the seam reads one back (I64)"
        );
    }
}
