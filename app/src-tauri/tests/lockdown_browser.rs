//! WebView2 must not talk to Microsoft (spec `docs/specs/08-polish-packaging.md` I47): every webview of the shell is
//! built through `lockdown::apply_browser_args`, which passes `WEBVIEW2_BROWSER_ARGS`. Source scans, no window.

use std::path::{Path, PathBuf};

use whosmailing_app::lockdown::WEBVIEW2_BROWSER_ARGS;

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn rust_files(dir: &Path, out: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).expect("read_dir").flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|x| x == "rs") {
            let rel = path
                .strip_prefix(manifest_dir())
                .expect("inside")
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, std::fs::read_to_string(&path).expect("read")));
        }
    }
}

/// The code of a file: no comment lines, no `#[cfg(test)]` module.
fn code(text: &str) -> String {
    let cut = text.find("#[cfg(test)]").map_or(text, |i| &text[..i]);
    cut.lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_constant_has_every_flag_once_and_the_resolver_rule_keeps_loopback() {
    for flag in [
        "--disable-background-networking",
        "--disable-component-update",
        "--disable-domain-reliability",
        "--no-pings",
        "--no-proxy-server",
        "--webrtc-ip-handling-policy=disable_non_proxied_udp",
    ] {
        assert_eq!(WEBVIEW2_BROWSER_ARGS.matches(flag).count(), 1, "{flag}");
    }
    assert!(
        WEBVIEW2_BROWSER_ARGS
            .starts_with("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection ")
    );
    let rule = WEBVIEW2_BROWSER_ARGS
        .split("--host-resolver-rules=")
        .nth(1)
        .expect("the rule");
    assert!(rule.starts_with("\"MAP * ~NOTFOUND , ") && rule.ends_with('"'));
    for kept in ["localhost", "*.localhost", "127.0.0.1"] {
        assert!(rule.contains(&format!("EXCLUDE {kept}")), "{kept}");
    }
    assert!(!rule.contains("EXCLUDE *.com") && rule.matches("EXCLUDE").count() == 3);
}

#[test]
fn the_one_builder_uses_the_constant_and_no_other_file_builds_a_webview() {
    let mut files = Vec::new();
    rust_files(&manifest_dir().join("src"), &mut files);
    rust_files(&manifest_dir().join("examples"), &mut files);
    let mut builders = Vec::new();
    for (rel, text) in &files {
        let c = code(text);
        for token in [
            "WebviewWindowBuilder",
            "WebviewBuilder",
            "WebviewWindow::builder",
            "WindowBuilder",
            ".add_child(",
        ] {
            if c.contains(token) && !rel.ends_with("lockdown.rs") {
                builders.push(format!("{rel}: {token}"));
            }
        }
    }
    assert!(
        builders.is_empty(),
        "a webview is built outside lockdown.rs: {builders:?}"
    );
    let lockdown = files
        .iter()
        .find(|(rel, _)| rel == "src/lockdown.rs")
        .map(|(_, t)| code(t))
        .expect("lockdown.rs");
    assert_eq!(
        lockdown
            .matches("WebviewWindowBuilder::from_config(")
            .count(),
        1
    );
    assert!(lockdown.contains("apply_browser_args(WebviewWindowBuilder::from_config("));
    // The one `additional_browser_args(` call is in `apply_browser_args_with`; the shipped window reaches it only with
    // the constant, and the probe window (an example's helper) through the same function.
    assert_eq!(lockdown.matches("additional_browser_args(").count(), 1);
    assert!(lockdown.contains("apply_browser_args_with(builder, WEBVIEW2_BROWSER_ARGS)"));
    assert_eq!(lockdown.matches("WebviewWindowBuilder::new(").count(), 1);
    assert!(lockdown.contains("apply_browser_args_with(\n        WebviewWindowBuilder::new("));
    assert_eq!(
        lockdown.matches("apply_browser_args_with(").count(),
        2,
        "two calls (the shipped window, the probe window); the definitions are generic and not counted"
    );
}

#[test]
fn the_config_declares_no_window_that_tauri_would_build_without_the_arguments() {
    // Tauri builds a window listed in `app.windows` itself unless `create` is false: such a window would not get the
    // arguments. The only window is `main`, built in code.
    let conf: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(manifest_dir().join("tauri.conf.json")).expect("conf"),
    )
    .expect("json");
    let windows = conf["app"]["windows"].as_array().expect("windows");
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0]["create"], false);
}

#[test]
fn general_autofill_is_off_for_every_webview_and_never_turned_on() {
    let text =
        std::fs::read_to_string(manifest_dir().join("src/lockdown.rs")).expect("lockdown.rs");
    let lockdown = code(&text);
    // Set once, in the function every window goes through (`additional_browser_args` is called there too).
    assert_eq!(
        lockdown.matches(".general_autofill_enabled(false)").count(),
        1
    );
    assert_eq!(lockdown.matches("general_autofill_enabled(").count(), 1);
    let at = lockdown
        .find(".additional_browser_args(")
        .expect("the call");
    let around = &lockdown[at.saturating_sub(80)..(at + 120).min(lockdown.len())];
    assert!(
        around.contains(".general_autofill_enabled(false)"),
        "{around}"
    );
    // The configuration file does not switch it back on.
    let conf = std::fs::read_to_string(manifest_dir().join("tauri.conf.json")).expect("conf");
    assert!(
        !conf.contains("generalAutofillEnabled"),
        "the config must not set it"
    );
}
