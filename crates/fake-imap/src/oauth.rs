//! The fake OAuth endpoints (HTTPS): authorize, token, revoke (spec 03 section 11.2).
//!
//! The shapes follow Google's: `GET /o/oauth2/v2/auth`, `POST /token`, `POST /revoke`. The authorization
//! endpoint validates what an installed-app client must send (client id, loopback `redirect_uri`, S256 PKCE,
//! scope, `state`); the token endpoint verifies PKCE, single-use codes and the client secret.

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use url::{Host, Url};

use crate::config::{Consent, TokenFault};
use crate::faults::{HUGE_BODY_BYTES, SLOW_BYTE_DELAY};
use crate::http::{self, MAX_BODY_BYTES, Request, Response};
use crate::log::LoggedRequest;
use crate::state::{Shared, lock};
use crate::tokens::CodeError;

/// Path of the authorization endpoint (Google: `accounts.google.com/o/oauth2/v2/auth`).
pub const AUTH_PATH: &str = "/o/oauth2/v2/auth";
/// Path of the token endpoint (Google: `oauth2.googleapis.com/token`).
pub const TOKEN_PATH: &str = "/token";
/// Path of the revocation endpoint (Google: `oauth2.googleapis.com/revoke`).
pub const REVOKE_PATH: &str = "/revoke";
/// The one scope the fake grants.
pub const MAIL_SCOPE: &str = "https://mail.google.com/";
/// A scope that is not the mail scope, for `TokenFault::WrongScope`.
const OTHER_SCOPE: &str = "https://www.googleapis.com/auth/userinfo.email";
/// Where `TokenFault::Redirect` sends the client.
const REDIRECT_FAULT_TARGET: &str = "https://127.0.0.1:1/moved";
/// The path every loopback redirect must have.
const CALLBACK_PATH: &str = "/callback";
/// Longest `state` accepted.
const MAX_STATE_BYTES: usize = 512;
/// Length of an S256 challenge (base64url of 32 bytes, no padding).
const CHALLENGE_LEN: usize = 43;
/// Prefix of the state the fake sends back under `Consent::WrongState`.
const FORGED_STATE_PREFIX: &str = "forged-";
/// Time allowed to write a response to a client that does not read it.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// A response and how to deliver it.
struct Handled {
    response: Response,
    /// Drip the body one byte at a time.
    slow: bool,
}

impl Handled {
    fn plain(response: Response) -> Handled {
        Handled {
            response,
            slow: false,
        }
    }
}

/// The parameters of a request (query and form body), with duplicate detection.
struct Params {
    pairs: Vec<(String, String)>,
}

impl Params {
    /// The only value of `name`: `Ok(None)` when absent, `Err(())` when it appears more than once.
    fn one(&self, name: &str) -> Result<Option<&str>, ()> {
        let mut found = self.pairs.iter().filter(|(n, _)| n == name);
        let first = found.next();
        if found.next().is_some() {
            return Err(());
        }
        Ok(first.map(|(_, v)| v.as_str()))
    }

    /// Like `one`, but a duplicate counts as absent. For optional parameters that carry no security meaning.
    fn get(&self, name: &str) -> Option<&str> {
        self.one(name).ok().flatten()
    }
}

/// Serves one HTTPS connection (already past the TLS handshake): one request, one response, close.
pub(crate) async fn serve_connection<S>(mut stream: S, shared: Arc<Shared>)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let request = match http::read_request(&mut stream).await {
        Ok(request) => request,
        Err(err) => {
            if let Some(status) = err.status() {
                let body = json!({"error": "invalid_request"}).to_string();
                let _ = write_response(&mut stream, &Response::json(status, body), false).await;
            }
            shared.log_request(LoggedRequest::new("?", "?", err.status().unwrap_or(0), &[]));
            return;
        }
    };
    let delay = lock(&shared.behavior).delay();
    if !delay.is_zero() {
        tokio::time::sleep(delay).await;
    }
    let mut pairs: Vec<(String, String)> = url::form_urlencoded::parse(request.query.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if request.method == "POST" {
        pairs.extend(
            url::form_urlencoded::parse(&request.body)
                .map(|(k, v)| (k.into_owned(), v.into_owned())),
        );
    }
    let handled = route(
        &shared,
        &request,
        Params {
            pairs: pairs.clone(),
        },
    );
    shared.log_request(LoggedRequest::new(
        &request.method,
        &request.path,
        handled.response.status,
        &pairs,
    ));
    let _ = write_response(&mut stream, &handled.response, handled.slow).await;
}

/// Writes a response, optionally dripping the body.
async fn write_response<S: AsyncWrite + Unpin>(
    stream: &mut S,
    response: &Response,
    slow: bool,
) -> std::io::Result<()> {
    let work = async {
        if slow {
            stream.write_all(&response.head_bytes()).await?;
            stream.flush().await?;
            for byte in &response.body {
                stream.write_all(std::slice::from_ref(byte)).await?;
                stream.flush().await?;
                tokio::time::sleep(SLOW_BYTE_DELAY).await;
            }
        } else {
            stream.write_all(&response.to_bytes()).await?;
        }
        stream.flush().await?;
        stream.shutdown().await
    };
    // A slow body is slow on purpose and is not cut by the write timeout.
    if slow {
        work.await
    } else {
        match tokio::time::timeout(WRITE_TIMEOUT, work).await {
            Ok(result) => result,
            Err(_) => Err(std::io::ErrorKind::TimedOut.into()),
        }
    }
}

fn route(shared: &Shared, request: &Request, params: Params) -> Handled {
    let method = request.method.as_str();
    match (method, request.path.as_str()) {
        ("GET", AUTH_PATH) => Handled::plain(authorize(shared, &params)),
        ("POST", TOKEN_PATH) => token(shared, request, &params),
        ("POST", REVOKE_PATH) => Handled::plain(revoke(shared, &params)),
        (_, AUTH_PATH | TOKEN_PATH | REVOKE_PATH) => {
            Handled::plain(error_json(405, "invalid_request", "Method not allowed"))
        }
        _ => Handled::plain(error_json(404, "not_found", "Unknown endpoint")),
    }
}

/// An OAuth error body: `{"error": ..., "error_description": ...}`.
fn error_json(status: u16, error: &str, description: &str) -> Response {
    Response::json(
        status,
        json!({"error": error, "error_description": description}).to_string(),
    )
}

/// Checks that `redirect_uri` is exactly `http://127.0.0.1:<port>/callback`.
fn is_loopback_redirect(uri: &str) -> Option<Url> {
    let url = Url::parse(uri).ok()?;
    let ok = url.scheme() == "http"
        && url.host() == Some(Host::Ipv4(Ipv4Addr::LOCALHOST))
        && url.port().is_some_and(|p| p != 0)
        && url.path() == CALLBACK_PATH
        && url.query().is_none()
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none();
    ok.then_some(url)
}

/// Whether a space-separated scope list contains the mail scope.
fn has_mail_scope(scope: &str) -> bool {
    scope.split(' ').any(|s| s == MAIL_SCOPE)
}

/// `GET /o/oauth2/v2/auth`.
fn authorize(shared: &Shared, params: &Params) -> Response {
    let bad = |what: &str| error_json(400, "invalid_request", what);
    let get = |name: &str| params.one(name);
    let required = |name: &str| match get(name) {
        Ok(Some(v)) if !v.is_empty() => Ok(v),
        _ => Err(()),
    };

    if required("client_id") != Ok(shared.client_id.as_str()) {
        return error_json(400, "invalid_client", "Unknown client_id");
    }
    if required("response_type") != Ok("code") {
        return bad("response_type must be code");
    }
    let Ok(redirect_uri) = required("redirect_uri") else {
        return bad("redirect_uri is required");
    };
    let Some(redirect) = is_loopback_redirect(redirect_uri) else {
        return bad("redirect_uri must be http://127.0.0.1:<port>/callback");
    };
    match required("scope") {
        Ok(scope) if has_mail_scope(scope) => {}
        _ => return bad("scope must include https://mail.google.com/"),
    }
    if required("code_challenge_method") != Ok("S256") {
        return bad("code_challenge_method must be S256");
    }
    let challenge_ok = match required("code_challenge") {
        Ok(c) => {
            c.len() == CHALLENGE_LEN
                && c.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        }
        Err(()) => false,
    };
    if !challenge_ok {
        return bad("code_challenge must be a base64url S256 digest");
    }
    let state = match required("state") {
        Ok(s) if s.len() <= MAX_STATE_BYTES => s,
        _ => return bad("state is required"),
    };
    let challenge = required("code_challenge").unwrap_or_default();

    let consent = lock(&shared.behavior).consent();
    let target = {
        let mut url = redirect;
        match consent {
            Consent::NeverRedirect => {
                return Response::html(200, "<html><body>consent pending</body></html>");
            }
            Consent::Deny => {
                url.query_pairs_mut()
                    .append_pair("error", "access_denied")
                    .append_pair("state", state);
            }
            Consent::Approve | Consent::WrongState => {
                let Some(email) = chosen_account(shared, params.get("login_hint")) else {
                    return error_json(503, "server_error", "No account to pick");
                };
                let Some(code) = lock(&shared.tokens).issue_code(&email, challenge, redirect_uri)
                else {
                    return error_json(503, "temporarily_unavailable", "Too many pending codes");
                };
                let sent_state = if consent == Consent::WrongState {
                    format!("{FORGED_STATE_PREFIX}{state}")
                } else {
                    state.to_owned()
                };
                url.query_pairs_mut()
                    .append_pair("code", &code)
                    .append_pair("state", &sent_state)
                    .append_pair("scope", MAIL_SCOPE);
            }
        }
        url
    };
    Response::redirect(302, target.as_str())
}

/// The account the simulated user picks: the configured one, else the one in `login_hint`, else the first.
fn chosen_account(shared: &Shared, login_hint: Option<&str>) -> Option<String> {
    let by_config = shared
        .consent_account
        .as_deref()
        .and_then(|e| shared.account(e));
    let by_hint = login_hint.and_then(|e| shared.account(e));
    by_config
        .or(by_hint)
        .or_else(|| shared.accounts.first())
        .map(|a| a.email.clone())
}

/// `POST /token`.
fn token(shared: &Shared, request: &Request, params: &Params) -> Handled {
    let faults = lock(&shared.behavior).token_faults();
    let presented = params
        .get("refresh_token")
        .or_else(|| params.get("code"))
        .unwrap_or_default();
    for fault in &faults {
        match fault {
            TokenFault::Redirect => {
                return Handled::plain(Response::redirect(301, REDIRECT_FAULT_TARGET));
            }
            TokenFault::HugeBody => {
                let pad = "a".repeat(HUGE_BODY_BYTES);
                let body = json!({"access_token": "x", "pad": pad}).to_string();
                return Handled::plain(Response::json(200, body));
            }
            TokenFault::MalformedJson => {
                return Handled::plain(Response::json(200, "this is {not json".to_owned()));
            }
            TokenFault::ErrorEchoesSecret => {
                let text = format!("Bad Request: {presented}");
                return Handled::plain(error_json(400, "invalid_grant", &text));
            }
            _ => {}
        }
    }
    let slow = faults.contains(&TokenFault::SlowBody);

    if request
        .header("content-type")
        .is_none_or(|ct| !ct.starts_with("application/x-www-form-urlencoded"))
    {
        return Handled::plain(error_json(
            400,
            "invalid_request",
            "Content-Type must be a form",
        ));
    }
    if request.body.len() > MAX_BODY_BYTES {
        return Handled::plain(error_json(400, "invalid_request", "Body too large"));
    }
    let client_ok = params.get("client_id") == Some(shared.client_id.as_str())
        && params.get("client_secret") == Some(shared.client_secret.as_str());
    if !client_ok {
        return Handled::plain(error_json(
            401,
            "invalid_client",
            "The OAuth client was not found.",
        ));
    }

    let issued = match params.get("grant_type") {
        Some("authorization_code") => authorization_code_grant(shared, params),
        Some("refresh_token") => refresh_token_grant(shared, params),
        _ => Err(error_json(
            400,
            "unsupported_grant_type",
            "Unsupported grant_type",
        )),
    };
    match issued {
        Err(response) => Handled::plain(response),
        Ok(body) => Handled {
            response: Response::json(200, shape_success(body, &faults).to_string()),
            slow,
        },
    }
}

/// The success body before the faults reshape it.
fn authorization_code_grant(shared: &Shared, params: &Params) -> Result<Value, Response> {
    let invalid = || error_json(400, "invalid_grant", "Bad Request");
    let (Some(code), Some(redirect_uri), Some(verifier)) = (
        params.get("code"),
        params.get("redirect_uri"),
        params.get("code_verifier"),
    ) else {
        return Err(invalid());
    };
    let mut tokens = lock(&shared.tokens);
    let email = match tokens.redeem_code(code, redirect_uri, verifier) {
        Ok(email) => email,
        Err(CodeError::Invalid | CodeError::Mismatch) => return Err(invalid()),
    };
    let ttl = lock(&shared.behavior).token_ttl();
    let refresh = tokens.issue_refresh(&email);
    let access = tokens.issue_access(&email, ttl, Some(&refresh));
    Ok(json!({
        "access_token": access,
        "expires_in": ttl.as_secs(),
        "refresh_token": refresh,
        "scope": MAIL_SCOPE,
        "token_type": "Bearer",
    }))
}

/// The refresh grant: a new access token, no new refresh token (as Google).
fn refresh_token_grant(shared: &Shared, params: &Params) -> Result<Value, Response> {
    let invalid = || error_json(400, "invalid_grant", "Token has been expired or revoked.");
    let Some(refresh) = params.get("refresh_token") else {
        return Err(invalid());
    };
    let mut tokens = lock(&shared.tokens);
    let Some(email) = tokens.refresh_owner(refresh) else {
        return Err(invalid());
    };
    let ttl = lock(&shared.behavior).token_ttl();
    let access = tokens.issue_access(&email, ttl, Some(refresh));
    Ok(json!({
        "access_token": access,
        "expires_in": ttl.as_secs(),
        "scope": MAIL_SCOPE,
        "token_type": "Bearer",
    }))
}

/// Applies the success-shape faults.
fn shape_success(mut body: Value, faults: &[TokenFault]) -> Value {
    if let Some(map) = body.as_object_mut() {
        if faults.contains(&TokenFault::OmitRefreshToken) {
            map.remove("refresh_token");
        }
        if faults.contains(&TokenFault::OmitScope) {
            map.remove("scope");
        }
        if faults.contains(&TokenFault::WrongScope) {
            map.insert("scope".to_owned(), Value::String(OTHER_SCOPE.to_owned()));
        }
        if faults.contains(&TokenFault::OmitExpiresIn) {
            map.remove("expires_in");
        }
    }
    body
}

/// `POST /revoke`: a live refresh or access token is revoked (`200 {}`), anything else is `invalid_token`.
fn revoke(shared: &Shared, params: &Params) -> Response {
    let Some(token) = params.get("token").filter(|t| !t.is_empty()) else {
        return error_json(400, "invalid_request", "Missing required parameter: token");
    };
    if lock(&shared.tokens).revoke(token) {
        Response::json(200, "{}".to_owned())
    } else {
        error_json(400, "invalid_token", "Token expired or revoked")
    }
}
