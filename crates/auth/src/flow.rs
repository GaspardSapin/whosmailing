//! The login flow: PKCE S256, `state`, authorization URL, loopback redirect, code exchange.
//!
//! `LoginFlow::begin` binds the loopback listener and builds the authorization URL; `PendingLogin::complete`
//! waits for the browser redirect, exchanges the code and checks the answer (refresh token present, scope
//! granted). Nothing is retried and no token is ever printed (spec 03 sections 5.2 and 5.4).

use std::fmt;
use std::time::{Duration, Instant};

use oauth2::basic::BasicTokenResponse;
use oauth2::{
    AuthorizationCode, CsrfToken, PkceCodeChallenge, PkceCodeVerifier, Scope, TokenResponse,
};
use tokio_util::sync::CancellationToken;
use url::Url;
use whosmailing_net::{Endpoints, GMAIL_SCOPE, Secret, loopback_url};

use crate::client::{OAuthBasic, OAuthClient};
use crate::email::AccountEmail;
use crate::error::{AuthError, RedirectProblem, TokenProblem};
use crate::http::{self, HttpTimeouts};
use crate::loopback::{CALLBACK_PATH, Callback, Loopback, LoopbackLimits};

/// Random bytes of the PKCE verifier: 64 give an 86-character verifier (RFC 7636 allows 43 to 128).
const PKCE_VERIFIER_BYTES: u32 = 64;
/// Random bytes of the `state` parameter.
const STATE_BYTES: u32 = 32;
/// Lifetime assumed when the token response gives no usable `expires_in`.
const DEFAULT_EXPIRES_IN: Duration = Duration::from_secs(300);
/// Longest lifetime accepted for an access token.
const MAX_EXPIRES_IN: Duration = Duration::from_secs(86_400);

/// An access token and the monotonic instant it expires at. It is never persisted.
#[derive(Clone, Debug)]
pub struct AccessToken {
    /// The token text.
    pub secret: Secret,
    /// When it stops being valid.
    pub expires_at: Instant,
}

/// What a completed login yields.
#[derive(Debug)]
pub struct Grant {
    /// The refresh token, to be stored in the keyring.
    pub refresh_token: Secret,
    /// The first access token.
    pub access_token: AccessToken,
    /// The granted scope string, as returned by Google.
    pub scope: String,
}

/// Starts logins for one OAuth client against one set of endpoints.
pub struct LoginFlow {
    client: OAuthClient,
    endpoints: Endpoints,
    http: reqwest::Client,
    loopback_port: u16,
    limits: LoopbackLimits,
}

impl fmt::Debug for LoginFlow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginFlow")
            .field("client", &self.client)
            .field("production", &self.endpoints.is_production())
            .finish_non_exhaustive()
    }
}

impl LoginFlow {
    /// Builds the flow, HTTP client included.
    ///
    /// Input: the OAuth client and the endpoints. Output: the flow. Errors: `AuthError::Internal` when the
    /// HTTP client cannot be built.
    pub fn new(client: OAuthClient, endpoints: Endpoints) -> Result<LoginFlow, AuthError> {
        let http = http::build_client(&endpoints, HttpTimeouts::default())?;
        Ok(LoginFlow {
            client,
            endpoints,
            http,
            loopback_port: 0,
            limits: LoopbackLimits::default(),
        })
    }

    /// Test hook: binds the loopback listener on this port instead of a free one.
    #[doc(hidden)]
    #[must_use]
    pub fn with_loopback_port(mut self, port: u16) -> LoginFlow {
        self.loopback_port = port;
        self
    }

    /// Test hook: shortens the request deadline and the `/done` window of the loopback listener.
    #[doc(hidden)]
    #[must_use]
    pub fn with_loopback_timeouts(
        mut self,
        io_timeout: Duration,
        done_window: Duration,
    ) -> LoginFlow {
        self.limits.io_timeout = io_timeout;
        self.limits.done_window = done_window;
        self
    }

    /// Test hook: shortens the connect and total timeouts of the HTTP client.
    ///
    /// Errors: `AuthError::Internal` when the HTTP client cannot be rebuilt.
    #[doc(hidden)]
    pub fn with_http_timeouts(
        mut self,
        connect: Duration,
        total: Duration,
    ) -> Result<LoginFlow, AuthError> {
        self.http = http::build_client(&self.endpoints, HttpTimeouts { connect, total })?;
        Ok(self)
    }

    /// Binds the loopback listener and builds the authorization URL.
    ///
    /// The URL carries `response_type=code`, the client id, the redirect URI
    /// (`http://127.0.0.1:<port>/callback`), the scope `https://mail.google.com/`, a random `state`, a PKCE
    /// S256 challenge, `access_type=offline`, `prompt=consent` and `login_hint=<email>`.
    ///
    /// Input: the account address. Output: the pending login. Errors: `Redirect(BindFailed)`.
    pub async fn begin(&self, email: &AccountEmail) -> Result<PendingLogin, AuthError> {
        let loopback = Loopback::bind(self.loopback_port, self.limits).await?;
        let redirect = loopback_url(loopback.port(), CALLBACK_PATH)
            .map_err(|_| AuthError::Redirect(RedirectProblem::Malformed))?;
        let oauth = self.client.oauth2_client(&self.endpoints, Some(redirect));
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256_len(PKCE_VERIFIER_BYTES);
        let (url, state) = oauth
            .authorize_url(|| CsrfToken::new_random_len(STATE_BYTES))
            .add_scope(Scope::new(GMAIL_SCOPE.to_owned()))
            .set_pkce_challenge(challenge)
            .add_extra_param("access_type", "offline")
            .add_extra_param("prompt", "consent")
            .add_extra_param("login_hint", email.as_str())
            .url();
        Ok(PendingLogin {
            url,
            loopback,
            state: Secret::new(state.secret().clone()),
            verifier,
            oauth,
            http: self.http.clone(),
            limits: self.limits,
        })
    }
}

/// A login waiting for the browser redirect. `Debug` redacts the verifier, the state and the URL.
pub struct PendingLogin {
    url: Url,
    loopback: Loopback,
    state: Secret,
    verifier: PkceCodeVerifier,
    oauth: OAuthBasic,
    http: reqwest::Client,
    limits: LoopbackLimits,
}

impl fmt::Debug for PendingLogin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingLogin")
            .field("port", &self.loopback.port())
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl PendingLogin {
    /// The authorization URL: to print in the CLI and to open in the browser, never to send to the webview.
    pub fn auth_url(&self) -> &Url {
        &self.url
    }

    /// Test hook: shortens the request deadline and the `/done` window of the loopback listener.
    #[doc(hidden)]
    #[must_use]
    pub fn with_loopback_timeouts(
        mut self,
        io_timeout: Duration,
        done_window: Duration,
    ) -> PendingLogin {
        self.limits.io_timeout = io_timeout;
        self.limits.done_window = done_window;
        self.loopback.set_limits(self.limits);
        self
    }

    /// Serves the loopback listener until the first valid callback, the timeout or the cancellation, then
    /// exchanges the code.
    ///
    /// Once the code is received the listener stays open for a few seconds, in the background, to show the
    /// browser a neutral page; that needs the tokio runtime to be alive for a moment after the call.
    ///
    /// Input: the time to wait for the redirect and a cancellation token (it also interrupts the exchange).
    /// Output: the grant. Errors: `Denied`, `Cancelled`, `TimedOut`, `Redirect(..)` (flood, provider error,
    /// malformed callback), `TokenExchange(..)` (rejected, no refresh token, scope missing, too large,
    /// malformed), `Network(..)`.
    pub async fn complete(
        self,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<Grant, AuthError> {
        let PendingLogin {
            loopback,
            state,
            verifier,
            oauth,
            http,
            ..
        } = self;
        let timed_out = AuthError::TimedOut {
            secs: u32::try_from(timeout.as_secs()).unwrap_or(u32::MAX),
        };
        let callback = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(AuthError::Cancelled),
            served = tokio::time::timeout(timeout, loopback.serve_callback(&state)) => {
                served.map_err(|_| timed_out)??
            }
        };
        let code = match callback {
            Callback::Code(code) => code,
            Callback::Denied => return Err(AuthError::Denied),
            Callback::Provider => return Err(AuthError::Redirect(RedirectProblem::Provider)),
        };

        let result = tokio::select! {
            biased;
            () = cancel.cancelled() => Err(AuthError::Cancelled),
            exchanged = exchange(&oauth, &http, &code, verifier) => exchanged,
        };
        // The browser is waiting for `/done`: show it how the exchange ended.
        loopback.serve_done(result.is_ok());
        result
    }
}

/// The code exchange and the checks on its answer.
async fn exchange(
    oauth: &OAuthBasic,
    http: &reqwest::Client,
    code: &Secret,
    verifier: PkceCodeVerifier,
) -> Result<Grant, AuthError> {
    let adapter = |request| {
        let http = http.clone();
        async move { http::execute(&http, request).await }
    };
    let response = oauth
        .exchange_code(AuthorizationCode::new(code.expose().to_owned()))
        .set_pkce_verifier(verifier)
        .request_async(&adapter)
        .await
        .map_err(|e| http::token_error(e, false))?;
    grant_from(&response)
}

/// Checks a token response and turns it into a [`Grant`].
///
/// The response must carry a refresh token and a scope that includes `https://mail.google.com/`.
fn grant_from(response: &BasicTokenResponse) -> Result<Grant, AuthError> {
    let refresh_token = response
        .refresh_token()
        .map(|token| Secret::new(token.secret().clone()))
        .ok_or(AuthError::TokenExchange(TokenProblem::MissingRefreshToken))?;
    let scopes = response
        .scopes()
        .ok_or(AuthError::TokenExchange(TokenProblem::MissingScope))?;
    if !scopes.iter().any(|scope| scope.as_str() == GMAIL_SCOPE) {
        return Err(AuthError::TokenExchange(TokenProblem::MissingScope));
    }
    let scope = scopes
        .iter()
        .map(|scope| scope.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    Ok(Grant {
        refresh_token,
        access_token: access_token_from(response),
        scope,
    })
}

/// The access token of a response, with its expiry: a missing or zero `expires_in` is 300 s, more than 86,400 s
/// is clamped to that.
pub(crate) fn access_token_from(response: &BasicTokenResponse) -> AccessToken {
    let lifetime = response
        .expires_in()
        .filter(|lifetime| !lifetime.is_zero())
        .unwrap_or(DEFAULT_EXPIRES_IN)
        .min(MAX_EXPIRES_IN);
    AccessToken {
        secret: Secret::new(response.access_token().secret().clone()),
        expires_at: Instant::now() + lifetime,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(json: &str) -> BasicTokenResponse {
        serde_json::from_str(json).expect("token response")
    }

    const FULL: &str = r#"{"access_token":"AT","token_type":"Bearer","expires_in":3599,
        "refresh_token":"RT","scope":"https://mail.google.com/"}"#;

    #[test]
    fn a_complete_response_makes_a_grant() {
        let grant = grant_from(&response(FULL)).expect("grant");
        assert!(grant.refresh_token.ct_eq("RT"));
        assert!(grant.access_token.secret.ct_eq("AT"));
        assert_eq!(grant.scope, GMAIL_SCOPE);
        let left = grant
            .access_token
            .expires_at
            .saturating_duration_since(Instant::now());
        assert!(left > Duration::from_secs(3590) && left <= Duration::from_secs(3599));
    }

    #[test]
    fn a_response_without_refresh_token_is_refused() {
        let json = r#"{"access_token":"AT","token_type":"Bearer","expires_in":3599,
            "scope":"https://mail.google.com/"}"#;
        assert!(matches!(
            grant_from(&response(json)),
            Err(AuthError::TokenExchange(TokenProblem::MissingRefreshToken))
        ));
    }

    #[test]
    fn a_response_without_the_imap_scope_is_refused() {
        for scope in [
            r#""scope":"https://www.googleapis.com/auth/gmail.readonly""#,
            r#""scope":"openid email""#,
            r#""scope":"https://mail.google.com/x""#,
            r#""scope":"""#,
        ] {
            let json = format!(
                r#"{{"access_token":"AT","token_type":"Bearer","expires_in":10,"refresh_token":"RT",{scope}}}"#
            );
            assert!(
                matches!(
                    grant_from(&response(&json)),
                    Err(AuthError::TokenExchange(TokenProblem::MissingScope))
                ),
                "{scope}"
            );
        }
        let none = r#"{"access_token":"AT","token_type":"Bearer","refresh_token":"RT"}"#;
        assert!(matches!(
            grant_from(&response(none)),
            Err(AuthError::TokenExchange(TokenProblem::MissingScope))
        ));
    }

    #[test]
    fn the_imap_scope_among_others_is_accepted() {
        let json = r#"{"access_token":"AT","token_type":"Bearer","expires_in":10,"refresh_token":"RT",
            "scope":"openid https://mail.google.com/"}"#;
        let grant = grant_from(&response(json)).expect("grant");
        assert_eq!(grant.scope, "openid https://mail.google.com/");
    }

    #[test]
    fn expiry_is_defaulted_and_clamped() {
        let lifetime = |json: &str| {
            access_token_from(&response(json))
                .expires_at
                .saturating_duration_since(Instant::now())
        };
        let missing = lifetime(r#"{"access_token":"AT","token_type":"Bearer"}"#);
        assert!(missing > Duration::from_secs(295) && missing <= DEFAULT_EXPIRES_IN);
        let zero = lifetime(r#"{"access_token":"AT","token_type":"Bearer","expires_in":0}"#);
        assert!(zero > Duration::from_secs(295) && zero <= DEFAULT_EXPIRES_IN);
        let huge = lifetime(r#"{"access_token":"AT","token_type":"Bearer","expires_in":99999999}"#);
        assert!(huge > Duration::from_secs(86_390) && huge <= MAX_EXPIRES_IN);
        let normal = lifetime(r#"{"access_token":"AT","token_type":"Bearer","expires_in":3599}"#);
        assert!(normal > Duration::from_secs(3590) && normal <= Duration::from_secs(3599));
    }

    #[test]
    fn debug_never_shows_a_token() {
        let grant = grant_from(&response(
            r#"{"access_token":"SENTINEL_AT","token_type":"Bearer","expires_in":10,
                "refresh_token":"SENTINEL_RT","scope":"https://mail.google.com/"}"#,
        ))
        .expect("grant");
        let shown = format!("{grant:?}");
        assert!(!shown.contains("SENTINEL"), "{shown}");
    }
}
