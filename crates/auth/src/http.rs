//! The one HTTP client of the crate and the glue between it and the `oauth2` crate.
//!
//! Every request to Google (code exchange, refresh, revocation) goes through a client built here:
//! TLS from `Endpoints::tls()` (a build error, never a silent fallback, if reqwest does not recognize the
//! type), HTTPS only, no redirect, no proxy, bounded timeouts, a bounded response body (spec 03 section 5.2).
//!
//! The error type of the adapter carries no text of the peer. `oauth2` errors are never `Debug`-printed: a
//! parse failure holds the raw response body, which can hold tokens (spec 03 section 15, point 13).

use std::time::Duration;

use oauth2::basic::{BasicErrorResponse, BasicErrorResponseType};
use oauth2::{HttpRequest, HttpResponse, RequestTokenError};
use whosmailing_net::{Endpoints, NetError};

use crate::error::{AuthError, TokenProblem};

/// Largest response body read from any endpoint (64 KiB; a token response is under 2 KiB).
pub(crate) const MAX_BODY_BYTES: usize = 64 * 1024;
/// TCP and TLS connection budget.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Budget of a whole request, response body included.
pub(crate) const TOTAL_TIMEOUT: Duration = Duration::from_secs(30);
/// What the server learns about the client: the app name, no version, no operating system.
const USER_AGENT: &str = "whosmailing";
/// The only ALPN protocol offered to the token endpoints.
const ALPN_HTTP1: &[u8] = b"http/1.1";

/// Timeouts of the HTTP client; tests shorten them through hidden constructors.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HttpTimeouts {
    /// Connection budget.
    pub connect: Duration,
    /// Total budget of one request.
    pub total: Duration,
}

impl Default for HttpTimeouts {
    fn default() -> HttpTimeouts {
        HttpTimeouts {
            connect: CONNECT_TIMEOUT,
            total: TOTAL_TIMEOUT,
        }
    }
}

/// Why an HTTP exchange failed. A fixed classification, no text of the peer, no URL.
#[derive(Debug, thiserror::Error)]
pub(crate) enum HttpFailure {
    /// DNS, connect, TLS or timeout.
    #[error("network failure: {0}")]
    Network(NetError),
    /// The response body exceeds the cap.
    #[error("response body too large")]
    TooLarge,
    /// The request could not be built (a bug).
    #[error("request could not be built")]
    Build,
}

impl From<HttpFailure> for AuthError {
    fn from(failure: HttpFailure) -> AuthError {
        match failure {
            HttpFailure::Network(net) => AuthError::Network(net),
            HttpFailure::TooLarge => AuthError::TokenExchange(TokenProblem::TooLarge),
            HttpFailure::Build => AuthError::Internal("HTTP request could not be built"),
        }
    }
}

/// Builds the HTTP client for `endpoints`.
///
/// Errors: `AuthError::Internal` when reqwest cannot build the client (never expected).
pub(crate) fn build_client(
    endpoints: &Endpoints,
    timeouts: HttpTimeouts,
) -> Result<reqwest::Client, AuthError> {
    let mut tls = (*endpoints.tls()).clone();
    tls.alpn_protocols = vec![ALPN_HTTP1.to_vec()];
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(timeouts.connect)
        .timeout(timeouts.total)
        .user_agent(USER_AGENT)
        .build()
        .map_err(|_| AuthError::Internal("HTTP client could not be built"))
}

/// Classifies a reqwest failure without keeping its text (which holds the request URL).
pub(crate) fn classify(err: &reqwest::Error) -> NetError {
    if err.is_timeout() {
        NetError::Timeout
    } else {
        NetError::from_error(err)
    }
}

/// Reads a response body in chunks, failing as soon as it exceeds [`MAX_BODY_BYTES`].
///
/// Input: a response whose body has not been read. Output: the status and the body. Errors: `TooLarge`
/// (announced or actual size), `Network`.
pub(crate) async fn read_bounded(
    mut response: reqwest::Response,
) -> Result<(reqwest::StatusCode, reqwest::header::HeaderMap, Vec<u8>), HttpFailure> {
    let too_large = |len: u64| len > MAX_BODY_BYTES as u64;
    if response.content_length().is_some_and(too_large) {
        return Err(HttpFailure::TooLarge);
    }
    let status = response.status();
    let headers = response.headers().clone();
    let mut body: Vec<u8> = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| HttpFailure::Network(classify(&e)))?
    {
        if too_large((body.len() + chunk.len()) as u64) {
            return Err(HttpFailure::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok((status, headers, body))
}

/// The adapter between `oauth2` and reqwest: performs one request, bounded.
pub(crate) async fn execute(
    client: &reqwest::Client,
    request: HttpRequest,
) -> Result<HttpResponse, HttpFailure> {
    let request = reqwest::Request::try_from(request).map_err(|_| HttpFailure::Build)?;
    let response = client
        .execute(request)
        .await
        .map_err(|e| HttpFailure::Network(classify(&e)))?;
    let (status, headers, body) = read_bounded(response).await?;
    let mut out = HttpResponse::new(body);
    *out.status_mut() = status;
    *out.headers_mut() = headers;
    Ok(out)
}

/// The OAuth error words (RFC 6749 sections 4.1.2.1, 5.2 and 7.2.1, plus Google's) that are kept in an error.
/// Anything else is reported as [`UNKNOWN_ERROR_WORD`], so the text of the peer never reaches an error.
const ERROR_WORDS: [&str; 13] = [
    "invalid_request",
    "invalid_client",
    "invalid_grant",
    "unauthorized_client",
    "unsupported_grant_type",
    "invalid_scope",
    "access_denied",
    "server_error",
    "temporarily_unavailable",
    "invalid_token",
    "unsupported_token_type",
    "redirect_uri_mismatch",
    "unsupported_response_type",
];
/// The word reported when the peer's error code is not in [`ERROR_WORDS`].
pub(crate) const UNKNOWN_ERROR_WORD: &str = "other";
/// The OAuth word of a refresh token that is expired or revoked.
pub(crate) const INVALID_GRANT: &str = "invalid_grant";

/// Maps an OAuth error code to the whitelisted static word.
pub(crate) fn error_word(code: &str) -> &'static str {
    ERROR_WORDS
        .iter()
        .copied()
        .find(|word| *word == code)
        .unwrap_or(UNKNOWN_ERROR_WORD)
}

/// The whitelisted word of an `oauth2` error type.
fn error_type_word(error: &BasicErrorResponseType) -> &'static str {
    match error {
        BasicErrorResponseType::InvalidClient => "invalid_client",
        BasicErrorResponseType::InvalidGrant => INVALID_GRANT,
        BasicErrorResponseType::InvalidRequest => "invalid_request",
        BasicErrorResponseType::InvalidScope => "invalid_scope",
        BasicErrorResponseType::UnauthorizedClient => "unauthorized_client",
        BasicErrorResponseType::UnsupportedGrantType => "unsupported_grant_type",
        BasicErrorResponseType::Extension(word) => error_word(word),
    }
}

/// Maps an `oauth2` token-request error to a fixed [`AuthError`], never formatting the error itself.
///
/// With `refreshing`, `invalid_grant` is [`AuthError::Revoked`] (the refresh token is dead); in a code
/// exchange it is a rejected exchange.
pub(crate) fn token_error(
    error: RequestTokenError<HttpFailure, BasicErrorResponse>,
    refreshing: bool,
) -> AuthError {
    match error {
        RequestTokenError::ServerResponse(response) => {
            let word = error_type_word(response.error());
            if refreshing && word == INVALID_GRANT {
                AuthError::Revoked
            } else {
                AuthError::TokenExchange(TokenProblem::Rejected(word))
            }
        }
        RequestTokenError::Request(failure) => AuthError::from(failure),
        // `Parse` holds the raw response body and `Other` free text: neither is ever shown.
        _ => AuthError::TokenExchange(TokenProblem::Malformed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_words_are_whitelisted() {
        assert_eq!(error_word("invalid_grant"), "invalid_grant");
        assert_eq!(error_word("access_denied"), "access_denied");
        assert_eq!(error_word("tok.SENTINEL_TOKEN"), UNKNOWN_ERROR_WORD);
        assert_eq!(error_word(""), UNKNOWN_ERROR_WORD);
        assert_eq!(error_word("INVALID_GRANT"), UNKNOWN_ERROR_WORD);
    }

    #[test]
    fn an_extension_error_type_never_echoes_the_peer() {
        let hostile = BasicErrorResponseType::Extension("tok.SENTINEL".to_owned());
        assert_eq!(error_type_word(&hostile), UNKNOWN_ERROR_WORD);
        let known = BasicErrorResponseType::Extension("server_error".to_owned());
        assert_eq!(error_type_word(&known), "server_error");
    }

    #[test]
    fn invalid_grant_is_revoked_only_when_refreshing() {
        let response = || {
            RequestTokenError::<HttpFailure, BasicErrorResponse>::ServerResponse(
                serde_json::from_str(r#"{"error":"invalid_grant","error_description":"Bad"}"#)
                    .expect("error response"),
            )
        };
        assert!(matches!(token_error(response(), true), AuthError::Revoked));
        assert!(matches!(
            token_error(response(), false),
            AuthError::TokenExchange(TokenProblem::Rejected("invalid_grant"))
        ));
    }

    #[test]
    fn transport_failures_keep_their_class() {
        let net = RequestTokenError::<HttpFailure, BasicErrorResponse>::Request(
            HttpFailure::Network(NetError::Timeout),
        );
        assert!(matches!(
            token_error(net, true),
            AuthError::Network(NetError::Timeout)
        ));
        let big =
            RequestTokenError::<HttpFailure, BasicErrorResponse>::Request(HttpFailure::TooLarge);
        assert!(matches!(
            token_error(big, false),
            AuthError::TokenExchange(TokenProblem::TooLarge)
        ));
        let other =
            RequestTokenError::<HttpFailure, BasicErrorResponse>::Other("SENTINEL".to_owned());
        let mapped = token_error(other, false);
        assert!(!format!("{mapped} {mapped:?}").contains("SENTINEL"));
    }
}
