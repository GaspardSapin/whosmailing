//! Spec 03 invariants I1 and I5, enforced on the source text of the whole workspace.
//!
//! 1. No URL or Google host literal in the non-test code of any `crates/*/src` except
//!    `crates/net/src/endpoints.rs` (and the fake server, whose job is to imitate those hosts): every network
//!    destination goes through `Endpoints`.
//! 2. `Endpoints::production(` and `EngineConfig::production(` appear only at the sites that are allowed to
//!    reach the real Google: no test, no other module can aim at the Internet.
//!
//! The scan is textual on purpose: it needs no build and no other crate, and it fails with `path:line`.
//! `make check-net` (`scripts/check_network_surface.py`) covers the dependency graph and the secret patterns.

use std::fs;
use std::path::{Path, PathBuf};

/// Where the destinations may be spelled.
const ENDPOINTS_FILE: &str = "crates/net/src/endpoints.rs";
/// The fake server imitates Google: its scheme and host strings are its whole point, and it is never shipped.
const FAKE_SERVER_DIR: &str = "crates/fake-imap/";

/// URL schemes that must not appear as literals outside the endpoints file.
const URL_SCHEMES: [&str; 3] = ["https://", "http://", "imaps://"];
/// Google hosts that must not appear as literals outside the endpoints file.
///
/// `accounts.google.com` is not on the list on purpose: it is also a plausible sender domain in demo data
/// (`crates/model/src/demo`), and a URL that targets it is caught by the scheme patterns anyway.
const GOOGLE_HOSTS: [&str; 4] = [
    "imap.gmail.com",
    "googleapis.com",
    "mail.google.com",
    "myaccount.google.com",
];

/// The files allowed to call `Endpoints::production()`.
const PRODUCTION_ENDPOINTS_SITES: [&str; 2] = [ENDPOINTS_FILE, "crates/engine/src/config.rs"];
/// The files allowed to call `EngineConfig::production()` (spec 03 I5).
const PRODUCTION_ENGINE_SITES: [&str; 5] = [
    "crates/engine/src/config.rs",
    "crates/cli/src/cmd/auth/mod.rs",
    "crates/cli/src/cmd/imap.rs",
    "crates/cli/src/cmd/scan.rs",
    "app/src-tauri/src/accounts.rs",
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// Every `.rs` file under `dir`, recursively, as repository-relative POSIX paths. Build output is skipped.
fn rust_files(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if name == "target" || name == "node_modules" || name == ".git" {
            continue;
        }
        if path.is_dir() {
            rust_files(root, &path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs")
            && let Ok(relative) = path.strip_prefix(root)
        {
            out.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
}

fn workspace_sources() -> Vec<(String, String)> {
    let root = repo_root();
    let mut files = Vec::new();
    rust_files(&root, &root.join("crates"), &mut files);
    rust_files(&root, &root.join("app").join("src-tauri"), &mut files);
    files.sort();
    assert!(
        files.len() > 100,
        "the scan found only {} files",
        files.len()
    );
    files
        .into_iter()
        .filter_map(|relative| {
            let text = fs::read_to_string(root.join(&relative)).ok()?;
            Some((relative, text))
        })
        .collect()
}

/// The `(line number, line)` pairs of production code: before the first `#[cfg(test)]`, comments excluded.
fn production_lines(text: &str) -> Vec<(usize, &str)> {
    let mut lines = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let code = line.trim_start();
        if code.starts_with("#[cfg(test)]") {
            break;
        }
        if code.starts_with("//") {
            continue;
        }
        lines.push((index + 1, line));
    }
    lines
}

/// The findings of rule 1 on one file: `line: what`.
fn literal_findings(text: &str) -> Vec<String> {
    let mut findings = Vec::new();
    for (number, line) in production_lines(text) {
        for pattern in URL_SCHEMES.iter().chain(GOOGLE_HOSTS.iter()) {
            if line.contains(pattern) {
                findings.push(format!("{number}: literal `{pattern}`"));
            }
        }
    }
    findings
}

/// Whether `pattern` occurs in `line` as code: a match right after a double quote is a string that talks
/// about the call (a scan test spelling it), not a call.
fn occurs_as_code(line: &str, pattern: &str) -> bool {
    line.match_indices(pattern)
        .any(|(at, _)| !line.get(..at).is_some_and(|before| before.ends_with('"')))
}

fn is_literal_exempt(relative: &str) -> bool {
    relative == ENDPOINTS_FILE || relative.starts_with(FAKE_SERVER_DIR)
}

/// The modules a `lib.rs` or `mod.rs` declares behind `#[cfg(test)]` (`#[cfg(test)]` then `mod name;` on the
/// next line), as repository-relative file and folder prefixes: whole test-support files hold no production
/// code, but have no `#[cfg(test)]` line of their own.
fn test_only_modules(relative: &str, text: &str) -> Vec<String> {
    let Some((folder, file)) = relative.rsplit_once('/') else {
        return Vec::new();
    };
    if file != "lib.rs" && file != "mod.rs" {
        return Vec::new();
    }
    let mut modules = Vec::new();
    let mut previous_is_cfg_test = false;
    for line in text.lines() {
        let code = line.trim();
        if previous_is_cfg_test
            && let Some(name) = code
                .strip_prefix("mod ")
                .or_else(|| code.strip_prefix("pub mod "))
                .or_else(|| code.strip_prefix("pub(crate) mod "))
                .and_then(|rest| rest.strip_suffix(';'))
        {
            modules.push(format!("{folder}/{name}.rs"));
            modules.push(format!("{folder}/{name}/"));
        }
        previous_is_cfg_test = code == "#[cfg(test)]";
    }
    modules
}

#[test]
fn no_url_or_google_host_literal_outside_the_endpoints_file() {
    let mut problems = Vec::new();
    let mut scanned = 0_usize;
    let sources = workspace_sources();
    let test_only: Vec<String> = sources
        .iter()
        .flat_map(|(relative, text)| test_only_modules(relative, text))
        .collect();
    for (relative, text) in sources {
        let in_a_crate_source = relative.starts_with("crates/") && relative.contains("/src/");
        let in_a_test_module = test_only
            .iter()
            .any(|m| relative == *m || relative.starts_with(m.as_str()) && m.ends_with('/'));
        if !in_a_crate_source || is_literal_exempt(&relative) || in_a_test_module {
            continue;
        }
        scanned += 1;
        for finding in literal_findings(&text) {
            problems.push(format!("{relative}:{finding}"));
        }
    }
    assert!(scanned > 0, "the scan found no source file: wrong root?");
    assert!(
        problems.is_empty(),
        "network destinations must live in crates/net/src/endpoints.rs only:\n{}",
        problems.join("\n")
    );
}

#[test]
fn the_endpoints_file_is_where_the_literals_are() {
    let sources = workspace_sources();
    let (_, text) = sources
        .iter()
        .find(|(relative, _)| relative == ENDPOINTS_FILE)
        .expect("endpoints.rs is part of the scanned workspace");
    let findings = literal_findings(text);
    // A scan that cannot see the real literals proves nothing.
    assert!(
        findings.iter().any(|f| f.contains("imap.gmail.com")),
        "the scan does not detect the IMAP host in endpoints.rs: {findings:?}"
    );
    assert!(findings.iter().any(|f| f.contains("https://")));
    assert!(
        findings.iter().any(|f| f.contains("myaccount.google.com")),
        "the scan does not detect the app-passwords host in endpoints.rs: {findings:?}"
    );
}

#[test]
fn production_endpoints_are_only_built_where_allowed() {
    let endpoints_call = format!("{}::{}(", "Endpoints", "production");
    let engine_call = format!("{}::{}(", "EngineConfig", "production");
    let mut problems = Vec::new();
    for (relative, text) in workspace_sources() {
        for (index, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            let number = index + 1;
            if occurs_as_code(line, &endpoints_call)
                && !PRODUCTION_ENDPOINTS_SITES.contains(&relative.as_str())
            {
                problems.push(format!("{relative}:{number}: `{endpoints_call}`"));
            }
            if occurs_as_code(line, &engine_call)
                && !PRODUCTION_ENGINE_SITES.contains(&relative.as_str())
            {
                problems.push(format!("{relative}:{number}: `{engine_call}`"));
            }
        }
    }
    assert!(
        problems.is_empty(),
        "only the sites of spec 03 I5 may aim at the real Google:\n{}",
        problems.join("\n")
    );
}

#[test]
fn the_scan_has_teeth() {
    let sample = "\
let a = \"https://example.org/x\";
// a comment about https://example.org is ignored
let b = \"imap.gmail.com\";
let ok = 1;
#[cfg(test)]
mod tests { const T: &str = \"https://tests.may.name.hosts\"; }
";
    let findings = literal_findings(sample);
    assert_eq!(findings.len(), 2, "{findings:?}");
    assert!(findings[0].starts_with("1:"));
    assert!(findings[1].starts_with("3:"));
    assert!(literal_findings("let scope = \"mail.google.com\";").len() == 1);
    assert!(literal_findings("let page = \"myaccount.google.com\";").len() == 1);
    assert!(literal_findings("let nothing = 1;").is_empty());
    let call = format!("{}::{}(", "Endpoints", "production");
    assert!(occurs_as_code(&format!("let c = {call});"), &call));
    let lib = "#[cfg(test)]
mod testing;
pub mod real;
#[cfg(test)]
pub(crate) mod fixtures;
";
    assert_eq!(
        test_only_modules("crates/x/src/lib.rs", lib),
        [
            "crates/x/src/testing.rs",
            "crates/x/src/testing/",
            "crates/x/src/fixtures.rs",
            "crates/x/src/fixtures/"
        ]
    );
    assert!(test_only_modules("crates/x/src/other.rs", lib).is_empty());
    assert!(!occurs_as_code(&format!("l.contains(\"{call}\")"), &call));
}
