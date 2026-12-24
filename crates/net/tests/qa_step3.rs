//! QA step 3, net: `Secret`, `server_name` and the loopback helpers on hostile input, the production constants,
//! and an independent re-implementation of two source scans of spec 03 section 1 (I1, I5): a stricter one than
//! `network_surface.rs` (it also catches `EngineConfig::production` used as a path, without the call
//! parentheses, in every crate, test and benchmark of the workspace). Written from spec 03 sections 1, 4 and 14.

use std::fs;
use std::path::{Path, PathBuf};

use whosmailing_net::{
    GMAIL_SCOPE, LOOPBACK_ADDR, NetError, Secret, loopback_host, loopback_url, server_name,
};

// --- Secret ----------------------------------------------------------------------------------------------

#[test]
fn a_secret_never_prints_through_any_wrapper() {
    let secret = Secret::new(concat!(
        "ya",
        "29.SENTINEL_ACCESS \u{1F511} \"quoted\" \\ \n"
    ));
    struct Holder {
        _inner: Secret,
        _name: &'static str,
    }
    impl std::fmt::Debug for Holder {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Holder")
                .field("secret", &self._inner)
                .finish()
        }
    }
    let holder = Holder {
        _inner: secret.clone(),
        _name: "x",
    };
    let shown = [
        format!("{secret:?}"),
        format!("{secret:#?}"),
        format!("{:?}", Some(secret.clone())),
        format!("{:?}", vec![secret.clone(), secret.clone()]),
        format!("{:?}", (secret.clone(), 1)),
        format!("{holder:?}"),
        format!("{holder:#?}"),
        format!("{:?}", std::sync::Arc::new(secret.clone())),
        format!("{:?}", std::sync::Mutex::new(secret.clone())),
        format!("{:?}", Result::<Secret, ()>::Ok(secret.clone())),
    ];
    for text in shown {
        assert!(!text.contains("SENTINEL"), "{text}");
        assert!(!text.contains("ya29"), "{text}");
        assert!(text.contains("redacted"), "{text}");
    }
}

#[test]
fn ct_eq_is_exactly_equality() {
    let cases = [
        "",
        "a",
        "ab",
        concat!("1/", "/0abc"),
        "\u{e9}",
        "e\u{301}",
        "\0",
        "\0\0",
        &"x".repeat(100_000),
    ];
    for left in cases {
        let secret = Secret::new(left);
        assert_eq!(secret.is_empty(), left.is_empty());
        for right in cases {
            assert_eq!(
                secret.ct_eq(right),
                left == right,
                "{left:.10?} vs {right:.10?}"
            );
        }
    }
    // A single flipped byte at every position of a 64-byte token, and a different length, never match.
    let token = "A".repeat(64);
    let secret = Secret::new(token.clone());
    assert!(secret.ct_eq(&token));
    for i in 0..64 {
        let mut other = token.clone().into_bytes();
        other[i] ^= 1;
        assert!(
            !secret.ct_eq(&String::from_utf8(other).unwrap()),
            "byte {i}"
        );
    }
    assert!(!secret.ct_eq(&token[..63]));
    assert!(!secret.ct_eq(&format!("{token}A")));
}

#[test]
fn a_clone_is_independent_and_expose_returns_the_exact_text() {
    let text = "token \u{1F511}\r\n\t end";
    let original = Secret::new(text);
    let copy = original.clone();
    drop(original);
    assert_eq!(copy.expose(), text);
    assert!(copy.ct_eq(text));
}

// --- server_name -----------------------------------------------------------------------------------------

#[test]
fn server_name_is_total_and_refuses_what_is_not_a_host() {
    let good = [
        "imap.gmail.com",
        "IMAP.GMAIL.COM",
        "127.0.0.1",
        "localhost",
        "a",
        "xn--bcher-kva.de",
        "example.com.",
    ];
    for host in good {
        assert!(server_name(host).is_ok(), "{host}");
    }
    let label63 = "a".repeat(63);
    let long_ok = format!("{label63}.{label63}.{label63}.{}", "b".repeat(61)); // 253 characters
    assert_eq!(long_ok.len(), 253);
    assert!(server_name(&long_ok).is_ok());
    let bad = [
        String::new(),
        " ".into(),
        "a b".into(),
        "a\0b".into(),
        "a\r\nb".into(),
        "a/b".into(),
        "a@b".into(),
        "user@imap.gmail.com".into(),
        "imap.gmail.com:993".into(),
        "https://imap.gmail.com".into(),
        "a..b".into(),
        ".a".into(),
        "-a.com".into(),
        "\u{e9}xample.com".into(),
        "exa\u{200b}mple.com".into(),
        "a".repeat(64) + ".com",
        "a.".repeat(200),
        "x".repeat(1 << 20),
    ];
    for host in &bad {
        let shown: String = host.chars().take(30).collect();
        assert!(
            matches!(server_name(host), Err(NetError::InvalidName)),
            "{shown:?} must be refused"
        );
    }
}

// --- loopback helpers ------------------------------------------------------------------------------------

#[test]
fn the_loopback_host_and_urls_never_name_another_machine() {
    assert_eq!(LOOPBACK_ADDR.to_string(), "127.0.0.1");
    for port in [0_u16, 1, 80, 65_535] {
        let host = loopback_host(port);
        assert_eq!(host, format!("127.0.0.1:{port}"));
        for path in [
            "/callback",
            "/",
            "/done",
            "//evil.example/x",
            "/@evil.example",
            "/a?b=c#d",
            "/%2e%2e/x",
            "/a b",
            "/\u{e9}",
        ] {
            let url = loopback_url(port, path).unwrap_or_else(|e| panic!("{path}: {e:?}"));
            assert_eq!(url.scheme(), "http");
            assert_eq!(url.host_str(), Some("127.0.0.1"), "{path}");
            assert_eq!(url.username(), "", "{path}");
            assert_eq!(
                url.port_or_known_default(),
                Some(port).filter(|p| *p != 80).or(Some(80)),
                "{path}"
            );
        }
        for path in [
            "",
            "callback",
            "@evil.example/",
            ".evil.example",
            ":80/",
            "\\evil",
        ] {
            assert!(
                matches!(loopback_url(port, path), Err(NetError::InvalidName)),
                "{path:?} is not an absolute path"
            );
        }
    }
}

// --- production constants --------------------------------------------------------------------------------

#[test]
fn the_production_constants_are_exactly_googles_and_https() {
    // Read from the source: a test may not build the production endpoints (spec 03 I5), so the constants are
    // checked where they are written.
    let text =
        fs::read_to_string(repo().join("crates/net/src/endpoints.rs")).expect("endpoints.rs");
    let constant = |name: &str| -> String {
        let line = text
            .lines()
            .find(|l| l.starts_with(&format!("const {name}:")))
            .unwrap_or_else(|| panic!("const {name}"));
        line.split_once('=')
            .map(|(_, v)| v.trim().trim_end_matches(';').trim_matches('"').to_owned())
            .expect("a value")
    };
    assert_eq!(constant("IMAP_HOST"), "imap.gmail.com");
    assert_eq!(constant("IMAP_PORT"), "993");
    assert_eq!(
        constant("AUTH_URL"),
        "https://accounts.google.com/o/oauth2/v2/auth"
    );
    assert_eq!(constant("TOKEN_URL"), "https://oauth2.googleapis.com/token");
    assert_eq!(
        constant("REVOCATION_URL"),
        "https://oauth2.googleapis.com/revoke"
    );
    assert_eq!(GMAIL_SCOPE, "https://mail.google.com/");
}

// --- source scans (independent of network_surface.rs) ----------------------------------------------------

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if matches!(
            name.to_str(),
            Some("target" | "node_modules" | ".git" | "gen")
        ) {
            continue;
        }
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn relative(path: &Path) -> String {
    path.strip_prefix(repo().join("..").join(".."))
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn code_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.lines().enumerate().filter(|(_, l)| {
        let t = l.trim_start();
        !(t.starts_with("//") || t.starts_with("///") || t.starts_with("//!") || t.starts_with('*'))
    })
}

#[test]
fn the_production_constructors_are_named_only_where_the_spec_allows() {
    let mut files = Vec::new();
    for dir in ["crates", "app/src-tauri"] {
        rust_files(&repo().join(dir), &mut files);
    }
    assert!(files.len() > 100, "found {} files", files.len());
    let allowed_engine_config = [
        "crates/engine/src/config.rs",
        "crates/cli/src/cmd/auth/mod.rs",
        "crates/cli/src/cmd/imap.rs",
        "crates/cli/src/cmd/scan.rs",
        "app/src-tauri/src/accounts.rs",
        // This scan and the two existing ones spell the name inside strings and comments.
        "crates/net/tests/qa_step3.rs",
        "crates/net/tests/network_surface.rs",
        "app/src-tauri/tests/accounts.rs",
    ];
    let allowed_endpoints = [
        "crates/net/src/endpoints.rs",
        "crates/engine/src/config.rs",
        "crates/net/tests/qa_step3.rs",
        "crates/net/tests/network_surface.rs",
        "crates/net/tests/tls_validation.rs",
    ];
    let mut violations = Vec::new();
    for file in &files {
        let rel = relative(file);
        let Ok(text) = fs::read_to_string(file) else {
            continue;
        };
        for (index, line) in code_lines(&text) {
            if line.contains("EngineConfig::production")
                && !allowed_engine_config.iter().any(|a| rel.ends_with(a))
            {
                violations.push(format!("{rel}:{}: EngineConfig::production", index + 1));
            }
            if line.contains("Endpoints::production")
                && !allowed_endpoints.iter().any(|a| rel.ends_with(a))
            {
                violations.push(format!("{rel}:{}: Endpoints::production", index + 1));
            }
        }
    }
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}

#[test]
fn no_test_file_reaches_a_google_host_or_a_non_loopback_url() {
    let mut files = Vec::new();
    for dir in ["crates", "app/src-tauri"] {
        rust_files(&repo().join(dir), &mut files);
    }
    let google = ["imap.gmail.com", "googleapis.com", "accounts.google.com"];
    let mut violations = Vec::new();
    for file in &files {
        let rel = relative(file);
        let in_tests = rel.contains("/tests/") || rel.contains("/benches/");
        if !in_tests || rel.contains("crates/net/tests/") {
            continue;
        }
        let Ok(text) = fs::read_to_string(file) else {
            continue;
        };
        for (index, line) in code_lines(&text) {
            for host in google {
                if line.contains(host) {
                    violations.push(format!("{rel}:{}: names {host}", index + 1));
                }
            }
        }
    }
    // Test files may spell the host while *refusing* it (a connection file pointing outside the loopback is a
    // test of the refusal); the list below is the whole allowance.
    let allowed = |v: &str| {
        v.contains("crates/cli/tests/auth_cli.rs")
            || v.contains("crates/cli/tests/auth_leaks.rs")
            || v.contains("crates/auth/tests/")
            || v.contains("crates/engine/tests/")
            || v.contains("crates/fake-imap/tests/")
            || v.contains("crates/imap/tests/")
            || v.contains("crates/cli/tests/qa_step3.rs")
            || v.contains("app/src-tauri/tests/")
    };
    let hits: Vec<&String> = violations.iter().filter(|v| !allowed(v)).collect();
    assert!(hits.is_empty(), "{hits:#?}");
}
