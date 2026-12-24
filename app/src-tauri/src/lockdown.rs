//! Window lock-down (spec `docs/specs/02-ui.md` section 5.3).
//!
//! The only window is `main`, created here from `tauri.conf.json` (`"create": false` there) so
//! that two handlers can be attached to it: `on_navigation` allows only the app origin, and
//! `on_new_window` (`window.open`, `target=_blank`) refuses everything. Together with the CSP and
//! the nine-permission capability this keeps the webview on the bundled UI.
//!
//! # The browser itself stays quiet (spec 08 I47)
//! On Windows the page is drawn by WebView2 (Chromium), which by itself talks to Microsoft: a network log of the
//! packaged app on demo data showed configuration fetches (`config.edge.skype.com`), component updates
//! (`edge.microsoft.com`), a reporting endpoint (`ecs.nel.measure.office.net`) and a proxy auto-detection lookup.
//! [`WEBVIEW2_BROWSER_ARGS`] is passed to the one builder below (`additional_browser_args`) and switches all of that
//! off; the last flag maps every host name except loopback to "not found", so a flag a future WebView2 ignores still
//! reaches no host. The page never needs a host: sign-in opens the system browser, and IMAP and OAuth run in Rust,
//! outside the webview. `additional_browser_args` **replaces** wry's own defaults, so the constant repeats the one
//! flag wry sets for this configuration (`--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection`; wry adds
//! autoplay and proxy flags only when the window asks for them, and ours does not). The dev server on `127.0.0.1`
//! stays reachable (excluded from the resolver rule). Every webview of the shell must be built through
//! [`apply_browser_args`]; `tests/lockdown_browser.rs` scans the sources for a webview built without it.
//!
//! General autofill is turned off through `WebviewWindowBuilder::general_autofill_enabled(false)` (tauri 2.13, wry 0.58:
//! `ICoreWebView2Settings4::SetIsGeneralAutofillEnabled`, Windows only, no-op elsewhere). Password autosave
//! (`SetIsPasswordAutosaveEnabled`) has no builder method in tauri or wry: WebView2 documents it as off by default,
//! and turning it off explicitly needs the controller's COM settings, which means `unsafe` and `webview2-com` as a
//! direct dependency, so it is left at the default (unverified by hand; the field also has `autocomplete="off"`).
//!
//! WebRTC ignores both the CSP and the resolver rule (an auditor's probe saw STUN packets leave), so
//! `--webrtc-ip-handling-policy=disable_non_proxied_udp` is passed too, and `examples/webrtc_probe.rs` measures what it
//! does (see its module doc and the README for the numbers). The page does not use WebRTC.
//!
//! Crash reports: WebView2 may send crash dumps to Microsoft depending on the Windows diagnostic setting, and a dump
//! could hold what is on screen. `ICoreWebView2EnvironmentOptions3::IsCustomCrashReportingEnabled` would stop that,
//! but it can only be set on the environment, which wry builds privately (`wry-0.58.2/src/webview2/mod.rs`,
//! `create_environment`, no hook). Supplying our own environment (`WebviewWindowBuilder::with_environment`) means
//! calling `CreateCoreWebView2EnvironmentWithOptions` through COM, which is `unsafe` (denied workspace-wide, the one
//! exception being `crates/cli/src/rss.rs`) and needs `webview2-com` and `windows` as direct dependencies, and it would
//! have to copy every option wry sets (browser arguments, language, scroll bar, extensions, data directory) with no
//! test able to prove the copy. Not done. Measured by hand on the packaged app on 2026-12-22 (WebView2 159.0.4402.72):
//! the `crashpad-handler` process does start, its command line has no `--url` upload address, and neither
//! `--disable-breakpad` nor `--disable-crash-reporter` changes that or stops it. An upload therefore looks unlikely but
//! is not disproven, and Windows' own error reporting is not covered by any of this. Not done; the residual risk is documented in `SECURITY.md` and the user guide. No
//! documented Chromium switch with the same effect for WebView2 was found, so none is passed.
//!
//! Limits: Windows only (WebKitGTK and WKWebView were never observed, and have no such flag); the environment
//! variable `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` lets the local user add flags to those below; the measurement
//! is a network log of one run, not a proof for every WebView2 version.

use tauri::webview::{NewWindowResponse, WebviewWindowBuilder};
use tauri::{App, Runtime, Url};

/// The arguments handed to WebView2 (one string, space separated, as Chromium reads a command line): wry's default
/// `--disable-features`, no background networking, no component update, no domain-reliability or ping reports, no
/// proxy (and so no `wpad` lookup), and a resolver rule that maps every name to "not found" except loopback and
/// `*.localhost` (the app origin `tauri.localhost`, `ipc.localhost`, the dev server on `127.0.0.1`).
pub const WEBVIEW2_BROWSER_ARGS: &str = concat!(
    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection ",
    "--disable-background-networking ",
    "--disable-component-update ",
    "--disable-domain-reliability ",
    "--no-pings ",
    "--no-proxy-server ",
    "--webrtc-ip-handling-policy=disable_non_proxied_udp ",
    "--host-resolver-rules=\"MAP * ~NOTFOUND , EXCLUDE localhost , EXCLUDE *.localhost , EXCLUDE 127.0.0.1\""
);

/// Gives a window builder [`WEBVIEW2_BROWSER_ARGS`] on Windows; the identity elsewhere (no equivalent was observed
/// on WebKitGTK or WKWebView). The way a webview of the shell gets its browser arguments.
pub fn apply_browser_args<'a, R: Runtime, M: tauri::Manager<R>>(
    builder: WebviewWindowBuilder<'a, R, M>,
) -> WebviewWindowBuilder<'a, R, M> {
    apply_browser_args_with(builder, WEBVIEW2_BROWSER_ARGS)
}

/// [`apply_browser_args`] with an explicit argument string: the shipped window never calls it with anything but
/// [`WEBVIEW2_BROWSER_ARGS`]; `examples/webrtc_probe.rs` calls it through [`probe_window`] with the same arguments
/// minus one flag, as its positive control.
#[cfg(windows)]
pub fn apply_browser_args_with<'a, R: Runtime, M: tauri::Manager<R>>(
    builder: WebviewWindowBuilder<'a, R, M>,
    args: &str,
) -> WebviewWindowBuilder<'a, R, M> {
    // General autofill (WebView2 "Suggestions") is off for every webview: the app-password field must not be offered
    // stored addresses or contact data (spec 09 D2). It does not cover password or card autofill (wry's own words).
    builder
        .additional_browser_args(args)
        .general_autofill_enabled(false)
}

/// Identity off Windows (see [`apply_browser_args`]).
#[cfg(not(windows))]
pub fn apply_browser_args_with<'a, R: Runtime, M: tauri::Manager<R>>(
    builder: WebviewWindowBuilder<'a, R, M>,
    _args: &str,
) -> WebviewWindowBuilder<'a, R, M> {
    builder
}

/// The WebRTC flag of [`WEBVIEW2_BROWSER_ARGS`], named so that the probe can remove it for its control run.
pub const WEBRTC_POLICY_FLAG: &str = "--webrtc-ip-handling-policy=disable_non_proxied_udp";

/// A throwaway window for `examples/webrtc_probe.rs` (Windows only; never called by the shipped app): `url` loaded in
/// its own window `probe` with the given browser arguments, an isolated profile folder and an optional initialization
/// script run in every frame before any page script. It is the second and last place that builds a webview, and it
/// goes through [`apply_browser_args_with`] like the main window.
///
/// # Errors
/// The window cannot be built.
#[cfg(windows)]
pub fn probe_window<R: Runtime>(
    app: &tauri::AppHandle<R>,
    args: &str,
    data_dir: std::path::PathBuf,
    url: Url,
    script: Option<&str>,
) -> tauri::Result<tauri::WebviewWindow<R>> {
    let mut builder = apply_browser_args_with(
        WebviewWindowBuilder::new(app, "probe", tauri::WebviewUrl::External(url)),
        args,
    )
    .data_directory(data_dir);
    if let Some(script) = script {
        builder = builder.initialization_script_for_all_frames(script);
    }
    builder.build()
}

/// Label of the one window.
pub const MAIN_WINDOW: &str = "main";

/// `true` for the origins the webview may be on: `tauri://localhost` (macOS, Linux),
/// `http(s)://tauri.localhost` (Windows), and in debug builds the dev server URL.
pub fn is_allowed_navigation(url: &Url, dev_url: Option<&Url>) -> bool {
    match url.scheme() {
        "tauri" => url.host_str() == Some("localhost") && url.port().is_none(),
        "http" | "https" => {
            (url.host_str() == Some("tauri.localhost") && url.port().is_none())
                || dev_url.is_some_and(|dev| url.origin() == dev.origin())
        }
        _ => false,
    }
}

/// The dev server URL the webview may navigate to: the configured `devUrl` only in a dev build.
///
/// `is_dev` is Tauri's `cfg(dev)` (set by `tauri-build`; true unless the `custom-protocol` feature
/// is on), not `debug_assertions`: a `tauri build --debug` binary has debug assertions but is a
/// production build and must not allow `http://127.0.0.1:5173`.
fn navigable_dev_url(is_dev: bool, configured: Option<Url>) -> Option<Url> {
    if is_dev { configured } else { None }
}

/// Creates the `main` window from the configuration with the lock-down handlers. `web_data` is the web view's profile
/// folder of the Store version (spec 10 section 2.3); `None` keeps Tauri's default.
///
/// # Errors
/// The window configuration is missing or the window cannot be built.
pub fn create_main_window<R: Runtime>(
    app: &App<R>,
    web_data: Option<std::path::PathBuf>,
) -> tauri::Result<()> {
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == MAIN_WINDOW)
        .cloned()
        .ok_or(tauri::Error::WindowNotFound)?;
    let dev_url = navigable_dev_url(cfg!(dev), app.config().build.dev_url.clone());
    let mut builder = apply_browser_args(WebviewWindowBuilder::from_config(app.handle(), &config)?)
        .on_navigation(move |url| is_allowed_navigation(url, dev_url.as_ref()))
        .on_new_window(|_url, _features| NewWindowResponse::Deny);
    if let Some(folder) = web_data {
        builder = builder.data_directory(folder);
    }
    builder.build()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        s.parse().expect("url")
    }

    #[test]
    fn the_browser_arguments_hold_every_flag() {
        for flag in [
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection",
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-domain-reliability",
            "--no-pings",
            "--no-proxy-server",
            "--webrtc-ip-handling-policy=disable_non_proxied_udp",
            "--host-resolver-rules=\"MAP * ~NOTFOUND , EXCLUDE localhost , EXCLUDE *.localhost , EXCLUDE 127.0.0.1\"",
        ] {
            assert!(WEBVIEW2_BROWSER_ARGS.contains(flag), "{flag}");
        }
        assert!(!WEBVIEW2_BROWSER_ARGS.contains('\n'));
        assert_eq!(
            WEBVIEW2_BROWSER_ARGS
                .matches("--host-resolver-rules")
                .count(),
            1
        );
    }

    #[test]
    fn app_origins_are_allowed() {
        for ok in [
            "tauri://localhost",
            "tauri://localhost/index.html",
            "http://tauri.localhost/",
            "https://tauri.localhost/index.html",
        ] {
            assert!(is_allowed_navigation(&url(ok), None), "{ok}");
        }
    }

    #[test]
    fn everything_else_is_refused() {
        for bad in [
            "https://example.com/",
            "http://localhost:5173/",
            "http://127.0.0.1:5173/",
            "http://tauri.localhost.evil.com/",
            "http://tauri.localhost:8080/",
            "tauri://evil/",
            "tauri://localhost:1234/",
            "file:///C:/Windows/win.ini",
            "about:blank",
            "javascript:alert(1)",
            "data:text/html,<script>1</script>",
            "ipc://localhost/x",
            "blob:http://tauri.localhost/abc",
        ] {
            assert!(!is_allowed_navigation(&url(bad), None), "{bad}");
        }
    }

    #[test]
    fn only_a_dev_build_keeps_the_dev_url() {
        let dev = url("http://127.0.0.1:5173");
        // A production build (`cfg(dev)` false, even with debug assertions) drops it...
        let prod = navigable_dev_url(false, Some(dev.clone()));
        assert!(prod.is_none());
        assert!(!is_allowed_navigation(
            &url("http://127.0.0.1:5173/"),
            prod.as_ref()
        ));
        // ...a dev build keeps it, and keeps `None` when no devUrl is configured.
        let kept = navigable_dev_url(true, Some(dev.clone()));
        assert_eq!(kept.as_ref(), Some(&dev));
        assert!(is_allowed_navigation(
            &url("http://127.0.0.1:5173/"),
            kept.as_ref()
        ));
        assert!(navigable_dev_url(true, None).is_none());
    }

    #[test]
    fn the_dev_url_is_allowed_only_when_given() {
        let dev = url("http://127.0.0.1:5173");
        assert!(is_allowed_navigation(
            &url("http://127.0.0.1:5173/index.html"),
            Some(&dev)
        ));
        assert!(!is_allowed_navigation(
            &url("http://127.0.0.1:5174/"),
            Some(&dev)
        ));
        assert!(!is_allowed_navigation(
            &url("http://localhost:5173/"),
            Some(&dev)
        ));
        assert!(!is_allowed_navigation(&url("http://127.0.0.1:5173/"), None));
    }
}
