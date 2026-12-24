//! Opening the authorization page in the default browser, from Rust, never from the webview.

use url::Url;
use whosmailing_net::Endpoints;

use crate::error::AuthError;

/// Opens `url` in the default browser after checking that it is the authorization URL of `endpoints`
/// (https, no credentials, same host, port and path).
///
/// The page is opened by the `open` crate, which on Windows hands the URL to PowerShell through an
/// environment variable, so an `&` in the query is not a command-injection vector. The call returns once the
/// launcher has started; it does not wait for the browser.
///
/// Input: the authorization URL of a pending login and the endpoints. Errors: `AuthError::BrowserUnavailable`
/// when the URL is not the authorization URL or no launcher worked.
pub fn open_in_browser(url: &Url, endpoints: &Endpoints) -> Result<(), AuthError> {
    check_authorization_url(url, endpoints.auth_url())?;
    open::that_detached(url.as_str()).map_err(|_| AuthError::BrowserUnavailable)
}

/// Opens Google's app-passwords page in the default browser (spec 09 D8, I71).
///
/// The URL is the constant of `endpoints.rs` (`Endpoints::app_passwords_url`), never a value from the caller, and
/// it is compared for exact equality before it is opened: https, no credentials, no query, no fragment, same host,
/// port and path. WhosMailing never connects to that page. For endpoints that are not Google's (a fake server in a
/// test build) nothing is launched: the check runs and the call succeeds, so a test never starts a browser.
///
/// Errors: `AuthError::BrowserUnavailable` when the check fails or no launcher worked.
pub fn open_app_passwords_page(endpoints: &Endpoints) -> Result<(), AuthError> {
    let url = endpoints.app_passwords_url();
    check_app_passwords_url(url, endpoints.app_passwords_url())?;
    if !endpoints.is_production() {
        return Ok(());
    }
    open::that_detached(url.as_str()).map_err(|_| AuthError::BrowserUnavailable)
}

/// The exact-match check of [`open_app_passwords_page`]: stricter than the authorization one, because the URL has
/// no query to allow.
fn check_app_passwords_url(url: &Url, expected: &Url) -> Result<(), AuthError> {
    let exact = url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.host_str().is_some()
        && url.host_str() == expected.host_str()
        && url.port_or_known_default() == expected.port_or_known_default()
        && url.path() == expected.path();
    if exact {
        Ok(())
    } else {
        Err(AuthError::BrowserUnavailable)
    }
}

/// The check of [`open_in_browser`], separate so that it is testable without opening a browser.
fn check_authorization_url(url: &Url, expected: &Url) -> Result<(), AuthError> {
    let same_target = url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some()
        && url.host_str() == expected.host_str()
        && url.port_or_known_default() == expected.port_or_known_default()
        && url.path() == expected.path();
    if same_target {
        Ok(())
    } else {
        Err(AuthError::BrowserUnavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(url: &str) -> Result<(), AuthError> {
        let expected = Url::parse("https://127.0.0.1:8443/o/oauth2/v2/auth").expect("URL");
        check_authorization_url(&Url::parse(url).expect("URL"), &expected)
    }

    #[test]
    fn the_authorization_url_is_accepted_with_any_query() {
        assert!(check("https://127.0.0.1:8443/o/oauth2/v2/auth").is_ok());
        assert!(
            check("https://127.0.0.1:8443/o/oauth2/v2/auth?client_id=x&state=a%26b#frag").is_ok()
        );
    }

    fn check_page(url: &str) -> Result<(), AuthError> {
        let expected = Url::parse("https://myaccount.google.com/apppasswords").expect("URL");
        check_app_passwords_url(&Url::parse(url).expect("URL"), &expected)
    }

    #[test]
    fn only_the_exact_app_passwords_page_is_accepted() {
        assert!(check_page("https://myaccount.google.com/apppasswords").is_ok());
        for url in [
            "https://myaccount.google.com/apppasswords?x=1",
            "https://myaccount.google.com/apppasswords#frag",
            "https://myaccount.google.com/apppasswords/",
            "https://myaccount.google.com/",
            "http://myaccount.google.com/apppasswords",
            "https://myaccount.google.com:8443/apppasswords",
            "https://user@myaccount.google.com/apppasswords",
            "https://myaccount.google.com.evil.example/apppasswords",
            "https://accounts.google.com/apppasswords",
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
        ] {
            assert!(
                matches!(check_page(url), Err(AuthError::BrowserUnavailable)),
                "{url}"
            );
        }
    }

    #[test]
    fn anything_else_is_refused() {
        for url in [
            "http://127.0.0.1:8443/o/oauth2/v2/auth",
            "https://127.0.0.1:8444/o/oauth2/v2/auth",
            "https://127.0.0.2:8443/o/oauth2/v2/auth",
            "https://127.0.0.1:8443/o/oauth2/v2/other",
            "https://127.0.0.1:8443/",
            "https://user@127.0.0.1:8443/o/oauth2/v2/auth",
            "https://user:pw@127.0.0.1:8443/o/oauth2/v2/auth",
            "https://127.0.0.1.evil.example:8443/o/oauth2/v2/auth",
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "ms-settings:network",
            "mailto:a@b.example",
        ] {
            assert!(
                matches!(check(url), Err(AuthError::BrowserUnavailable)),
                "{url}"
            );
        }
    }
}
