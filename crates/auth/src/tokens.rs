//! `TokenProvider`: the access token cache (refresh when under 120 s remain, singleflight) and revocation.
//!
//! The access token lives only in memory (spec 03 section 0, decision 4); the refresh token is read from the
//! credential store at each refresh and never kept here. A refresh costs one HTTPS round trip.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use oauth2::{RefreshToken, TokenResponse};
use serde::Deserialize;
use whosmailing_net::{Endpoints, Secret};

use crate::client::OAuthClient;
use crate::email::AccountEmail;
use crate::error::{AuthError, TokenProblem};
use crate::flow::{AccessToken, access_token_from};
use crate::http::{self, HttpTimeouts};
use crate::store::CredentialStore;

/// A cached token is renewed when fewer than this many seconds remain.
const REFRESH_MARGIN: Duration = Duration::from_secs(120);
/// Budget of the revocation request.
const REVOKE_TIMEOUT: Duration = Duration::from_secs(10);
/// The form content type of the revocation request.
const FORM_CONTENT_TYPE: &str = "application/x-www-form-urlencoded";
/// The OAuth word Google answers when the token is already invalid.
const INVALID_TOKEN: &str = "invalid_token";
/// The word reported for a 5xx answer.
const SERVER_ERROR: &str = "server_error";

/// How a revocation ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevokeOutcome {
    /// Google revoked the grant.
    Revoked,
    /// Google reported the token as already invalid (HTTP 400 `invalid_token`).
    AlreadyInvalid,
}

/// The error body of an OAuth endpoint (only the code word is read).
#[derive(Deserialize)]
struct ErrorBody {
    error: Option<String>,
}

/// One account's cached token. The async mutex is held during a refresh: that is the singleflight.
type Slot = Arc<tokio::sync::Mutex<Option<AccessToken>>>;

/// Hands out access tokens, refreshing from the stored refresh token when needed.
pub struct TokenProvider {
    client: OAuthClient,
    endpoints: Endpoints,
    http: reqwest::Client,
    store: Arc<dyn CredentialStore>,
    slots: Mutex<HashMap<AccountEmail, Slot>>,
    margin: Duration,
    revoke_timeout: Duration,
}

impl fmt::Debug for TokenProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenProvider")
            .field("client", &self.client)
            .field("store", &self.store.kind())
            .finish_non_exhaustive()
    }
}

impl TokenProvider {
    /// Builds the provider, HTTP client included.
    ///
    /// Input: the OAuth client, the endpoints and the credential store. Output: the provider. Errors:
    /// `AuthError::Internal` when the HTTP client cannot be built.
    pub fn new(
        client: OAuthClient,
        endpoints: Endpoints,
        store: Arc<dyn CredentialStore>,
    ) -> Result<TokenProvider, AuthError> {
        let http = http::build_client(&endpoints, HttpTimeouts::default())?;
        Ok(TokenProvider {
            client,
            endpoints,
            http,
            store,
            slots: Mutex::new(HashMap::new()),
            margin: REFRESH_MARGIN,
            revoke_timeout: REVOKE_TIMEOUT,
        })
    }

    /// Test hook: renews a cached token when fewer than `margin` remain (the default is 120 s).
    #[doc(hidden)]
    #[must_use]
    pub fn with_margin(mut self, margin: Duration) -> TokenProvider {
        self.margin = margin;
        self
    }

    /// Test hook: shortens the budget of the revocation request (the default is 10 s).
    #[doc(hidden)]
    #[must_use]
    pub fn with_revoke_timeout(mut self, timeout: Duration) -> TokenProvider {
        self.revoke_timeout = timeout;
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
    ) -> Result<TokenProvider, AuthError> {
        self.http = http::build_client(&self.endpoints, HttpTimeouts { connect, total })?;
        Ok(self)
    }

    /// A valid access token for the account: the cached one while more than 120 s remain, otherwise a fresh
    /// one. Concurrent callers share one refresh (singleflight).
    ///
    /// Errors: `Revoked` (`invalid_grant`, or no refresh token in the store), `Keyring(..)`, `Network(..)`,
    /// `TokenExchange(..)`.
    pub async fn access_token(&self, account: &AccountEmail) -> Result<AccessToken, AuthError> {
        let slot = self.slot(account);
        let mut cached = slot.lock().await;
        if let Some(token) = cached.as_ref().filter(|token| self.is_fresh(token)) {
            return Ok(token.clone());
        }
        let fresh = self.refresh(account).await?;
        *cached = Some(fresh.clone());
        Ok(fresh)
    }

    /// Caches the access token obtained at login, so the first IMAP check does not refresh.
    pub fn seed(&self, account: &AccountEmail, token: AccessToken) {
        let slot: Slot = Arc::new(tokio::sync::Mutex::new(Some(token)));
        self.slots().insert(account.clone(), slot);
    }

    /// Drops the cached token after an IMAP authentication rejection: the next call refreshes.
    pub fn invalidate(&self, account: &AccountEmail) {
        self.slots().remove(account);
    }

    /// Revokes a refresh token at Google (`POST` of `token=<refresh token>`, 10 s budget).
    ///
    /// HTTP 400 `invalid_token` is [`RevokeOutcome::AlreadyInvalid`]. The caller deletes the local entry
    /// whatever the outcome: local deletion never waits on Google being reachable.
    ///
    /// Errors: `Network(..)`, `TokenExchange(Rejected(word) | TooLarge)`.
    pub async fn revoke(&self, refresh_token: &Secret) -> Result<RevokeOutcome, AuthError> {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("token", refresh_token.expose())
            .finish();
        let response = self
            .http
            .post(self.endpoints.revocation_url().clone())
            .timeout(self.revoke_timeout)
            .header(reqwest::header::CONTENT_TYPE, FORM_CONTENT_TYPE)
            .body(body)
            .send()
            .await
            .map_err(|e| AuthError::Network(http::classify(&e)))?;
        let (status, _headers, body) = http::read_bounded(response).await?;
        revocation_outcome(status.as_u16(), &body)
    }

    fn is_fresh(&self, token: &AccessToken) -> bool {
        token
            .expires_at
            .checked_duration_since(Instant::now())
            .is_some_and(|left| left > self.margin)
    }

    /// The account's slot, created on first use.
    fn slot(&self, account: &AccountEmail) -> Slot {
        Arc::clone(
            self.slots()
                .entry(account.clone())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(None))),
        )
    }

    /// The slot map, tolerating a poisoned lock (the map is always consistent).
    fn slots(&self) -> std::sync::MutexGuard<'_, HashMap<AccountEmail, Slot>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One refresh: read the refresh token, call the token endpoint, store a rotated token if any.
    async fn refresh(&self, account: &AccountEmail) -> Result<AccessToken, AuthError> {
        let refresh = {
            let (store, account) = (Arc::clone(&self.store), account.clone());
            tokio::task::spawn_blocking(move || store.get(&account))
                .await
                .map_err(|_| AuthError::Internal("credential store task failed"))??
        };
        // No entry: the account was logged out or never connected. The user must sign in again.
        let Some(refresh) = refresh else {
            return Err(AuthError::Revoked);
        };

        let oauth = self.client.oauth2_client(&self.endpoints, None);
        let adapter = |request| {
            let http = self.http.clone();
            async move { http::execute(&http, request).await }
        };
        let response = oauth
            .exchange_refresh_token(&RefreshToken::new(refresh.expose().to_owned()))
            .request_async(&adapter)
            .await
            .map_err(|e| http::token_error(e, true))?;

        if let Some(rotated) = response.refresh_token()
            && !refresh.ct_eq(rotated.secret())
        {
            let rotated = Secret::new(rotated.secret().clone());
            let (store, account) = (Arc::clone(&self.store), account.clone());
            tokio::task::spawn_blocking(move || store.set(&account, &rotated))
                .await
                .map_err(|_| AuthError::Internal("credential store task failed"))??;
        }
        Ok(access_token_from(&response))
    }
}

/// Interprets the answer of the revocation endpoint.
fn revocation_outcome(status: u16, body: &[u8]) -> Result<RevokeOutcome, AuthError> {
    match status {
        200..=299 => Ok(RevokeOutcome::Revoked),
        400 => {
            let word = serde_json::from_slice::<ErrorBody>(body)
                .ok()
                .and_then(|parsed| parsed.error)
                .map_or(http::UNKNOWN_ERROR_WORD, |code| http::error_word(&code));
            if word == INVALID_TOKEN {
                Ok(RevokeOutcome::AlreadyInvalid)
            } else {
                Err(AuthError::TokenExchange(TokenProblem::Rejected(word)))
            }
        }
        500..=599 => Err(AuthError::TokenExchange(TokenProblem::Rejected(
            SERVER_ERROR,
        ))),
        _ => Err(AuthError::TokenExchange(TokenProblem::Rejected(
            http::UNKNOWN_ERROR_WORD,
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revocation_answers() {
        assert!(matches!(
            revocation_outcome(200, b""),
            Ok(RevokeOutcome::Revoked)
        ));
        assert!(matches!(
            revocation_outcome(
                400,
                br#"{"error":"invalid_token","error_description":"Token expired or revoked"}"#
            ),
            Ok(RevokeOutcome::AlreadyInvalid)
        ));
        assert!(matches!(
            revocation_outcome(400, br#"{"error":"invalid_request"}"#),
            Err(AuthError::TokenExchange(TokenProblem::Rejected(
                "invalid_request"
            )))
        ));
        assert!(matches!(
            revocation_outcome(400, b"<html>not json</html>"),
            Err(AuthError::TokenExchange(TokenProblem::Rejected("other")))
        ));
        assert!(matches!(
            revocation_outcome(503, b""),
            Err(AuthError::TokenExchange(TokenProblem::Rejected(
                "server_error"
            )))
        ));
        assert!(matches!(
            revocation_outcome(302, b""),
            Err(AuthError::TokenExchange(TokenProblem::Rejected("other")))
        ));
    }

    #[test]
    fn a_hostile_error_word_is_never_echoed() {
        let result = revocation_outcome(400, br#"{"error":"tok.SENTINEL_ACCESS"}"#);
        let shown = format!("{result:?}");
        assert!(!shown.contains("SENTINEL"), "{shown}");
    }
}
