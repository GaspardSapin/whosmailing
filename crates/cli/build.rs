//! Build script: composes the long `--version` text (spec 08 section 8, P1, and D10).
//!
//! The repository URL is never in a versioned file: it is read here from `WHOSMAILING_REPOSITORY_URL` at build time.
//! Unset or empty, the text is the neutral one of D10. A non-empty value that is not valid fails the build (D10:
//! never silently dropped); the message names the rule that failed, never the value.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

/// Environment variable that holds the repository URL for a release build.
const REPOSITORY_ENV: &str = "WHOSMAILING_REPOSITORY_URL";
/// File written in `OUT_DIR` and included by `args.rs` (`include_str!`): an environment variable cannot hold newlines.
const LONG_VERSION_FILE: &str = "long_version.txt";
/// Longest URL accepted.
const MAX_URL_BYTES: usize = 200;
/// Why a URL is refused, `None` when it is valid: `https://`, at most 200 bytes, printable ASCII without a space,
/// no userinfo (an `@` in the authority) and no query.
fn url_problem(url: &str) -> Option<&'static str> {
    let Some(rest) = url.strip_prefix("https://") else {
        return Some("it must start with https://");
    };
    if url.len() > MAX_URL_BYTES {
        return Some("it is longer than 200 bytes");
    }
    if !url.bytes().all(|b| b.is_ascii_graphic()) {
        return Some("it holds a space, a control or a non-ASCII character");
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if rest.is_empty() || authority.is_empty() {
        return Some("it has no host");
    }
    if authority.contains('@') {
        return Some("it holds a userinfo part (user@host)");
    }
    if url.contains('?') {
        return Some("it holds a query (?...)");
    }
    None
}

/// The text of D10 for a build with no URL.
fn neutral_source(version: &str) -> String {
    format!("distributed with this program (whosmailing-{version}-source.tar.gz)")
}

fn main() {
    println!("cargo:rerun-if-env-changed={REPOSITORY_ENV}");
    println!("cargo:rerun-if-changed=build.rs");
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let license = env::var("CARGO_PKG_LICENSE").unwrap_or_default();
    let source = match env::var(REPOSITORY_ENV) {
        Ok(url) if url.trim().is_empty() => neutral_source(&version),
        Ok(url) => match url_problem(url.trim()) {
            None => url.trim().to_owned(),
            Some(why) => panic!("{REPOSITORY_ENV} is not valid: {why}"),
        },
        Err(env::VarError::NotPresent) => neutral_source(&version),
        Err(env::VarError::NotUnicode(_)) => panic!("{REPOSITORY_ENV} is not valid Unicode"),
    };
    let mut text = String::new();
    let _ = writeln!(text, "{version}");
    let _ = writeln!(
        text,
        "whosmailing is free software, license {license} (the text is the file LICENSE)"
    );
    let _ = writeln!(text, "source: {source}");
    let _ = write!(
        text,
        "third-party notices: THIRD-PARTY-NOTICES.md next to this program"
    );
    let out = env::var_os("OUT_DIR")
        .map(PathBuf::from)
        .unwrap_or_default();
    if let Err(e) = fs::write(out.join(LONG_VERSION_FILE), text) {
        panic!("cannot write the long version text: {e}");
    }
}
