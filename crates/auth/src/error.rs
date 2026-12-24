//! `AuthError`: every failure of the OAuth layer, as a fixed classification.
//!
//! Display texts are static English. They never contain a token, a code, a verifier, a URL query or text from
//! the peer (invariant I3).

use whosmailing_net::NetError;

/// What is wrong with the OAuth client configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConfigProblem {
    /// Neither the environment nor the file provides a client.
    Missing,
    /// Only one of the client id and the client secret is set.
    Incomplete,
    /// The downloaded file is a `web` client, which cannot use a loopback redirect.
    WrongClientType,
    /// The file or a value is not valid (JSON, length, characters, not a regular file).
    Malformed,
    /// The file exceeds the size bound.
    TooLarge,
}

/// What went wrong on the loopback redirect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RedirectProblem {
    /// The loopback listener could not be bound.
    BindFailed,
    /// Too many bad requests hit the listener. No longer produced: a flood of bad requests never ends a
    /// login (a local process or a web page could cancel it), the login timeout does. Kept so that existing
    /// matches keep compiling.
    Flooded,
    /// Google answered with an `error=` other than `access_denied`.
    Provider,
    /// The callback request is malformed.
    Malformed,
}

/// What went wrong with the token endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TokenProblem {
    /// The endpoint answered with an OAuth error; the payload is a whitelisted error word (`invalid_grant`...).
    Rejected(&'static str),
    /// The response holds no refresh token.
    MissingRefreshToken,
    /// The granted scope does not include `https://mail.google.com/`.
    MissingScope,
    /// The response body exceeds the size bound.
    TooLarge,
    /// The response is not valid.
    Malformed,
}

/// What went wrong with the OS keyring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeyringProblem {
    /// No keyring service is reachable (no Secret Service, access denied).
    Unavailable,
    /// The stored value is not a printable-ASCII token of the allowed length.
    BadValue,
    /// The value is too long for the platform.
    TooLong,
    /// Any other keyring failure.
    Other,
}

/// A failure of the OAuth layer.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AuthError {
    /// The OAuth client is not configured.
    #[error("OAuth client not configured: {0:?}")]
    NotConfigured(ConfigProblem),
    /// Another login is running.
    #[error("another login is already running")]
    Busy,
    /// The default browser could not be opened.
    #[error("the default browser could not be opened")]
    BrowserUnavailable,
    /// The user denied the access (`access_denied`).
    #[error("access denied by the user")]
    Denied,
    /// The login was cancelled.
    #[error("login cancelled")]
    Cancelled,
    /// No redirect before the timeout.
    #[error("no browser answer after {secs} s")]
    TimedOut {
        /// The timeout that elapsed, in seconds.
        secs: u32,
    },
    /// The loopback redirect failed.
    #[error("redirect failure: {0:?}")]
    Redirect(RedirectProblem),
    /// The code exchange or a refresh failed.
    #[error("token exchange failure: {0:?}")]
    TokenExchange(TokenProblem),
    /// The refresh token is expired or revoked (`invalid_grant`).
    #[error("authorization expired or revoked")]
    Revoked,
    /// DNS, connect, timeout or TLS failure.
    #[error("network failure: {0}")]
    Network(#[from] NetError),
    /// The OS keyring failed.
    #[error("keyring failure: {0:?}")]
    Keyring(KeyringProblem),
    /// A failure that is a bug or an environment fault, not an input problem (the HTTP client could not be
    /// built, a blocking task failed). The text is a fixed explanation.
    #[error("internal error: {0}")]
    Internal(&'static str),
}

impl AuthError {
    /// The stable wire code of the error (`authNotConfigured`, `authBusy`, ...; spec 03 section 8.2).
    ///
    /// `Internal` maps to `internal`.
    pub fn code(&self) -> &'static str {
        match self {
            AuthError::NotConfigured(_) => "authNotConfigured",
            AuthError::Busy => "authBusy",
            AuthError::BrowserUnavailable => "browserUnavailable",
            AuthError::Denied => "authDenied",
            AuthError::Cancelled => "authCancelled",
            AuthError::TimedOut { .. } => "authTimedOut",
            AuthError::Redirect(_) | AuthError::TokenExchange(_) => "authFailed",
            AuthError::Revoked => "authRevoked",
            AuthError::Network(NetError::Tls(_)) => "tlsFailed",
            AuthError::Network(_) => "networkUnavailable",
            AuthError::Keyring(_) => "keyringUnavailable",
            AuthError::Internal(_) => "internal",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use whosmailing_net::TlsKind;

    #[test]
    fn codes_follow_the_spec_table() {
        assert_eq!(
            AuthError::NotConfigured(ConfigProblem::Missing).code(),
            "authNotConfigured"
        );
        assert_eq!(AuthError::TimedOut { secs: 5 }.code(), "authTimedOut");
        assert_eq!(
            AuthError::Network(NetError::Tls(TlsKind::BadName)).code(),
            "tlsFailed"
        );
        assert_eq!(
            AuthError::Network(NetError::Timeout).code(),
            "networkUnavailable"
        );
        assert_eq!(
            AuthError::Redirect(RedirectProblem::Flooded).code(),
            "authFailed"
        );
        assert_eq!(AuthError::Internal("x").code(), "internal");
    }

    #[test]
    fn every_variant_has_a_code_from_the_spec_table() {
        let all = [
            (
                AuthError::NotConfigured(ConfigProblem::TooLarge),
                "authNotConfigured",
            ),
            (AuthError::Busy, "authBusy"),
            (AuthError::BrowserUnavailable, "browserUnavailable"),
            (AuthError::Denied, "authDenied"),
            (AuthError::Cancelled, "authCancelled"),
            (AuthError::TimedOut { secs: 1 }, "authTimedOut"),
            (AuthError::Redirect(RedirectProblem::Provider), "authFailed"),
            (
                AuthError::TokenExchange(TokenProblem::Rejected("invalid_grant")),
                "authFailed",
            ),
            (AuthError::Revoked, "authRevoked"),
            (AuthError::Network(NetError::Dns), "networkUnavailable"),
            (
                AuthError::Keyring(KeyringProblem::BadValue),
                "keyringUnavailable",
            ),
        ];
        for (error, code) in all {
            assert_eq!(error.code(), code, "{error}");
        }
    }

    #[test]
    fn display_texts_are_static_english() {
        let shown = [
            AuthError::Revoked.to_string(),
            AuthError::TokenExchange(TokenProblem::Rejected("invalid_client")).to_string(),
            AuthError::Network(NetError::Tls(TlsKind::Expired)).to_string(),
            AuthError::TimedOut { secs: 30 }.to_string(),
        ];
        for text in shown {
            assert!(text.is_ascii() && !text.contains("http"), "{text}");
        }
    }
}
