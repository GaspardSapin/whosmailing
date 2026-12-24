//! The loopback redirect listener of the OAuth installed-app flow (spec 03 section 5.2, step 5).
//!
//! A tiny HTTP/1.1 server on `127.0.0.1` that exists for one purpose: to receive the browser redirect of
//! Google (`GET /callback?code=...&state=...`). Every byte it reads comes from an untrusted local process or
//! from a web page (DNS rebinding), so it is bounded and strict:
//!
//! - at most [`MAX_CONNECTIONS`] connections are served at once, each with a read deadline and an 8 KiB
//!   request cap (slowloris and oversize requests are closed and do not end the flow);
//! - only `GET /callback?...` with `Host: 127.0.0.1:<port>` exactly is a callback; anything else is a bad
//!   request (400, 404 or 405, no body detail) and never ends the flow, whatever their number: any local
//!   process or web page can send them (`fetch` to `127.0.0.1` carries a correct `Host`), so volume must not be
//!   able to cancel a login. The cost of a flood is bounded by the connection cap and the per-request
//!   deadline, and the login timeout ends the wait;
//! - the `state` must equal the issued one (constant time): a mismatch is a bad request and does **not** end
//!   the flow, so a local process cannot cancel a login;
//! - a valid `code` is answered with a `303` to `/done` so it leaves the address bar and the history; the
//!   listener then serves `/done` once, after the code exchange, with a neutral page (no sentence: user-facing
//!   text is French and lives in the locale file, never in the Rust core);
//! - no response ever carries the code or the state.

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use whosmailing_net::{LOOPBACK_ADDR, Secret, loopback_host};

use crate::error::{AuthError, RedirectProblem};

/// Path of the redirect URI.
pub(crate) const CALLBACK_PATH: &str = "/callback";
/// Path the callback is redirected to.
pub(crate) const DONE_PATH: &str = "/done";

/// Connections served at the same time.
const MAX_CONNECTIONS: usize = 4;
/// Largest request (line and headers) read, in bytes.
const MAX_REQUEST_BYTES: usize = 8 * 1024;
/// Authorization code length bounds, in bytes.
const MIN_CODE_BYTES: usize = 1;
const MAX_CODE_BYTES: usize = 2048;
/// Size of one socket read.
const READ_CHUNK_BYTES: usize = 1024;
/// How long the listener waits before accepting again after an `accept` error.
const ACCEPT_ERROR_PAUSE: Duration = Duration::from_millis(20);
/// Default budget to read one request and to write one answer.
pub(crate) const DEFAULT_IO_TIMEOUT: Duration = Duration::from_secs(5);
/// Default time the listener stays open after the exchange to serve `/done`.
pub(crate) const DEFAULT_DONE_WINDOW: Duration = Duration::from_secs(5);

/// The header terminator of an HTTP request head.
const HEAD_END: &[u8] = b"\r\n\r\n";
/// Most header lines parsed (the byte cap bounds the real number far below this).
const MAX_HEADER_LINES: usize = 64;

/// Security headers of every response: no caching, no referrer, no script, no content sniffing.
const SECURITY_HEADERS: &str = "Cache-Control: no-store\r\n\
Referrer-Policy: no-referrer\r\n\
Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\n\
X-Content-Type-Options: nosniff\r\n\
Connection: close\r\n";

/// Deadlines of the listener; tests shorten them through hidden constructors.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LoopbackLimits {
    /// Budget to read one request and, separately, to write one answer.
    pub io_timeout: Duration,
    /// How long `/done` is served after the exchange.
    pub done_window: Duration,
}

impl Default for LoopbackLimits {
    fn default() -> LoopbackLimits {
        LoopbackLimits {
            io_timeout: DEFAULT_IO_TIMEOUT,
            done_window: DEFAULT_DONE_WINDOW,
        }
    }
}

/// What the browser redirect said.
#[derive(Debug)]
pub(crate) enum Callback {
    /// A valid authorization code for the issued state.
    Code(Secret),
    /// The user refused (`error=access_denied`).
    Denied,
    /// Google reported another error.
    Provider,
}

/// The bound listener.
#[derive(Debug)]
pub(crate) struct Loopback {
    listener: TcpListener,
    port: u16,
    limits: LoopbackLimits,
}

impl Loopback {
    /// Binds `127.0.0.1:<port>` (`0` picks a free port).
    ///
    /// Errors: `Redirect(BindFailed)`.
    pub(crate) async fn bind(port: u16, limits: LoopbackLimits) -> Result<Loopback, AuthError> {
        let bind_failed = || AuthError::Redirect(RedirectProblem::BindFailed);
        let listener = TcpListener::bind((LOOPBACK_ADDR, port))
            .await
            .map_err(|_| bind_failed())?;
        let port = listener.local_addr().map_err(|_| bind_failed())?.port();
        Ok(Loopback {
            listener,
            port,
            limits,
        })
    }

    /// The port the listener is bound to.
    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    /// Replaces the deadlines (tests only: the defaults are what the application uses).
    pub(crate) fn set_limits(&mut self, limits: LoopbackLimits) {
        self.limits = limits;
    }

    /// Serves until the first valid callback. The caller bounds it with a timeout and a cancellation by
    /// dropping the future (the listener and the connection tasks are closed with it).
    ///
    /// Errors: `Redirect(Malformed)` when the callback holds
    /// the right state but no usable code.
    pub(crate) async fn serve_callback(&self, state: &Secret) -> Result<Callback, AuthError> {
        let ctx = Arc::new(Context {
            port: self.port,
            limits: self.limits,
            mode: Mode::Callback {
                state: state.clone(),
            },
        });
        match run(&self.listener, &ctx).await? {
            Outcome::Code(code) => Ok(Callback::Code(code)),
            Outcome::Denied => Ok(Callback::Denied),
            Outcome::Provider => Ok(Callback::Provider),
            Outcome::MalformedCallback => Err(AuthError::Redirect(RedirectProblem::Malformed)),
            // `run` returns the other outcomes only in the `Done` mode.
            Outcome::Dropped | Outcome::Bad | Outcome::DoneServed => Err(AuthError::Internal(
                "loopback returned a non-terminal outcome",
            )),
        }
    }

    /// Serves `/done` once, in the background, for at most the done window, then closes the listener.
    ///
    /// `succeeded` picks the glyph of the page (a check or a cross). The task needs a running tokio runtime.
    pub(crate) fn serve_done(self, succeeded: bool) {
        let ctx = Arc::new(Context {
            port: self.port,
            limits: self.limits,
            mode: Mode::Done { succeeded },
        });
        let window = self.limits.done_window;
        tokio::spawn(async move {
            // The outcome does not matter: the window ends, or `/done` was served, then the listener drops.
            let _ = tokio::time::timeout(window, run(&self.listener, &ctx)).await;
        });
    }
}

/// What a listener serves.
#[derive(Debug)]
enum Mode {
    /// Waiting for the redirect of Google.
    Callback { state: Secret },
    /// The exchange is over; waiting for the browser to follow the redirect to `/done`.
    Done { succeeded: bool },
}

/// Read-only data shared by the connection tasks.
#[derive(Debug)]
struct Context {
    port: u16,
    limits: LoopbackLimits,
    mode: Mode,
}

/// How one connection ended.
#[derive(Debug)]
enum Outcome {
    /// Closed, silent, oversize or too slow: no verdict, not counted against the flow.
    Dropped,
    /// A request answered 400, 404 or 405: no effect on the flow.
    Bad,
    /// The valid callback.
    Code(Secret),
    /// `error=access_denied` with the right state.
    Denied,
    /// Another `error=` with the right state.
    Provider,
    /// The right state and no usable code.
    MalformedCallback,
    /// `/done` was served.
    DoneServed,
}

/// The accept loop: at most [`MAX_CONNECTIONS`] tasks, bad requests counted, first terminal outcome returned.
async fn run(listener: &TcpListener, ctx: &Arc<Context>) -> Result<Outcome, AuthError> {
    let mut tasks: JoinSet<Outcome> = JoinSet::new();
    loop {
        tokio::select! {
            finished = tasks.join_next(), if !tasks.is_empty() => {
                match finished {
                    // A connection task that panicked or was cancelled has no verdict: it counts as dropped.
                    Some(Ok(Outcome::Dropped) | Err(_)) | None => {}
                    // A bad request is answered and forgotten: it never ends the flow, however many come.
                    Some(Ok(Outcome::Bad)) => {}
                    Some(Ok(terminal)) => return Ok(terminal),
                }
            }
            accepted = listener.accept(), if tasks.len() < MAX_CONNECTIONS => {
                match accepted {
                    Ok((stream, _peer)) => {
                        tasks.spawn(handle(stream, Arc::clone(ctx)));
                    }
                    // A reset before accept, or no file descriptor left: pause, never spin.
                    Err(_) => tokio::time::sleep(ACCEPT_ERROR_PAUSE).await,
                }
            }
        }
    }
}

/// Serves one connection: read the head, answer, close.
async fn handle(mut stream: TcpStream, ctx: Arc<Context>) -> Outcome {
    let Some(head) = read_head(&mut stream, ctx.limits.io_timeout).await else {
        return Outcome::Dropped;
    };
    let outcome = match parse_request(&head, ctx.port) {
        Err(reject) => {
            write_reply(&mut stream, &reject.reply(), ctx.limits.io_timeout).await;
            Outcome::Bad
        }
        Ok(request) => respond(&mut stream, &ctx, request).await,
    };
    let _ = tokio::time::timeout(ctx.limits.io_timeout, stream.shutdown()).await;
    outcome
}

/// Decides the answer to a well-formed request according to the mode.
async fn respond(stream: &mut TcpStream, ctx: &Context, request: Request) -> Outcome {
    let timeout = ctx.limits.io_timeout;
    match (&ctx.mode, request) {
        (Mode::Callback { state }, Request::Callback(query)) => match judge(query, state) {
            Verdict::BadState => {
                write_reply(stream, &Reject::BadRequest.reply(), timeout).await;
                Outcome::Bad
            }
            // The state is ours: this is the real redirect, but it holds no usable code. The flow ends.
            Verdict::NoCode => {
                write_reply(stream, &Reject::BadRequest.reply(), timeout).await;
                Outcome::MalformedCallback
            }
            Verdict::Denied => {
                write_reply(stream, &Reply::Page(Glyph::Cross), timeout).await;
                Outcome::Denied
            }
            Verdict::Provider => {
                write_reply(stream, &Reply::Page(Glyph::Cross), timeout).await;
                Outcome::Provider
            }
            Verdict::Code(code) => {
                write_reply(stream, &Reply::SeeOther, timeout).await;
                Outcome::Code(code)
            }
        },
        (Mode::Done { succeeded }, Request::Done) => {
            let glyph = if *succeeded {
                Glyph::Check
            } else {
                Glyph::Cross
            };
            write_reply(stream, &Reply::Page(glyph), timeout).await;
            Outcome::DoneServed
        }
        // `/done` before the callback, `/callback` after it: nothing to see here.
        (_, _) => {
            write_reply(stream, &Reject::NotFound.reply(), timeout).await;
            Outcome::Bad
        }
    }
}

/// Reads the request head (up to the blank line) with a total deadline and the size cap.
///
/// Output: the head bytes including the terminator, or `None` when the peer closed first, was too slow, sent
/// more than [`MAX_REQUEST_BYTES`] or hit a socket error.
async fn read_head(stream: &mut TcpStream, timeout: Duration) -> Option<Vec<u8>> {
    let reading = async {
        let mut head: Vec<u8> = Vec::new();
        let mut chunk = [0_u8; READ_CHUNK_BYTES];
        loop {
            let read = stream.read(&mut chunk).await.ok()?;
            if read == 0 {
                return None;
            }
            head.extend_from_slice(chunk.get(..read)?);
            if let Some(end) = find_head_end(&head) {
                return (end <= MAX_REQUEST_BYTES).then_some(head);
            }
            if head.len() > MAX_REQUEST_BYTES {
                return None;
            }
        }
    };
    tokio::time::timeout(timeout, reading).await.ok().flatten()
}

/// The offset just after the first blank line, if the head is complete.
fn find_head_end(head: &[u8]) -> Option<usize> {
    head.windows(HEAD_END.len())
        .position(|window| window == HEAD_END)
        .map(|at| at + HEAD_END.len())
}

/// A request that passed the parser: a callback with its query, or `/done`.
#[derive(Debug)]
enum Request {
    Callback(CallbackQuery),
    Done,
}

/// The authorization code parameter of a callback.
#[derive(Default)]
enum CodeParam {
    /// No `code` parameter.
    #[default]
    Absent,
    /// A `code` that is empty, too long or not visible ASCII.
    Unusable,
    /// A usable code.
    Usable(Secret),
}

/// The parameters of the callback that matter. A repeated one is a bad request (no ambiguity to exploit).
#[derive(Default)]
struct CallbackQuery {
    state: Option<String>,
    code: CodeParam,
    error: Option<String>,
}

impl std::fmt::Debug for CallbackQuery {
    /// Shows which parameters are present, never their values (the state and the code are secrets).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallbackQuery")
            .field("state", &self.state.is_some())
            .field("code", &!matches!(self.code, CodeParam::Absent))
            .field("error", &self.error.is_some())
            .finish()
    }
}

/// Why a request is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reject {
    /// Malformed, wrong `Host`, repeated parameter.
    BadRequest,
    /// Unknown path.
    NotFound,
    /// A method other than `GET`.
    MethodNotAllowed,
}

impl Reject {
    fn reply(self) -> Reply {
        match self {
            Reject::BadRequest => Reply::Status(400, "Bad Request"),
            Reject::NotFound => Reply::Status(404, "Not Found"),
            Reject::MethodNotAllowed => Reply::Status(405, "Method Not Allowed"),
        }
    }
}

/// Parses and checks one request head. Pure: it never panics, whatever the bytes.
///
/// Checks, in order: ASCII text, request line `GET <target> HTTP/1.0|1.1`, one `Host` header equal to
/// `127.0.0.1:<port>`, the method, the path (`/callback` or `/done`), the query of the callback.
fn parse_request(head: &[u8], port: u16) -> Result<Request, Reject> {
    if !head.is_ascii() {
        return Err(Reject::BadRequest);
    }
    let text = std::str::from_utf8(head).map_err(|_| Reject::BadRequest)?;
    let mut lines = text.split("\r\n");
    let request_line = lines.next().ok_or(Reject::BadRequest)?;
    let mut parts = request_line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Reject::BadRequest);
    };
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(Reject::BadRequest);
    }

    let mut host: Option<&str> = None;
    for (index, line) in lines.enumerate() {
        if line.is_empty() {
            break;
        }
        if index >= MAX_HEADER_LINES {
            return Err(Reject::BadRequest);
        }
        let (name, value) = line.split_once(':').ok_or(Reject::BadRequest)?;
        if name.trim().eq_ignore_ascii_case("host") {
            if host.is_some() {
                return Err(Reject::BadRequest);
            }
            host = Some(value.trim());
        }
    }
    if host != Some(loopback_host(port).as_str()) {
        return Err(Reject::BadRequest);
    }
    if method != "GET" {
        return Err(Reject::MethodNotAllowed);
    }
    if target.contains('#') {
        return Err(Reject::BadRequest);
    }
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (target, None),
    };
    match (path, query) {
        (CALLBACK_PATH, query) => parse_query(query.unwrap_or_default()).map(Request::Callback),
        (DONE_PATH, _) => Ok(Request::Done),
        _ => Err(Reject::NotFound),
    }
}

/// Extracts `code`, `state` and `error` from the query string. Other parameters (`scope`, `authuser`,
/// `prompt`...) are ignored; a repeated known parameter is refused.
fn parse_query(query: &str) -> Result<CallbackQuery, Reject> {
    let mut parsed = CallbackQuery::default();
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        let repeated = match key.as_ref() {
            "state" => parsed.state.replace(value.into_owned()).is_some(),
            "code" => {
                let usable = code_text_is_usable(&value);
                let new = if usable {
                    CodeParam::Usable(Secret::new(value.into_owned()))
                } else {
                    CodeParam::Unusable
                };
                !matches!(std::mem::replace(&mut parsed.code, new), CodeParam::Absent)
            }
            "error" => parsed.error.replace(value.into_owned()).is_some(),
            _ => false,
        };
        if repeated {
            return Err(Reject::BadRequest);
        }
    }
    Ok(parsed)
}

/// What a callback request amounts to.
#[derive(Debug)]
enum Verdict {
    /// The state is missing or wrong: not the redirect we asked for.
    BadState,
    /// The user refused.
    Denied,
    /// Another provider error.
    Provider,
    /// The state is right and the code is missing, too long or not printable ASCII.
    NoCode,
    /// The authorization code.
    Code(Secret),
}

/// Checks the state first (constant time), then the provider error, then the code.
fn judge(query: CallbackQuery, expected_state: &Secret) -> Verdict {
    let state_ok = query
        .state
        .as_deref()
        .is_some_and(|state| expected_state.ct_eq(state));
    if !state_ok {
        return Verdict::BadState;
    }
    if let Some(error) = query.error.as_deref() {
        return if error == "access_denied" {
            Verdict::Denied
        } else {
            Verdict::Provider
        };
    }
    match query.code {
        CodeParam::Usable(code) => Verdict::Code(code),
        CodeParam::Absent | CodeParam::Unusable => Verdict::NoCode,
    }
}

/// An authorization code is 1 to 2,048 visible ASCII characters.
fn code_text_is_usable(text: &str) -> bool {
    (MIN_CODE_BYTES..=MAX_CODE_BYTES).contains(&text.len())
        && text.bytes().all(|b| b.is_ascii_graphic())
}

/// The glyph of the neutral page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Glyph {
    Check,
    Cross,
}

/// An answer.
#[derive(Debug, PartialEq, Eq)]
enum Reply {
    /// `303 See Other` to `/done`.
    SeeOther,
    /// `200` with the neutral page.
    Page(Glyph),
    /// An empty-bodied status.
    Status(u16, &'static str),
}

impl Reply {
    fn to_bytes(&self) -> Vec<u8> {
        match self {
            Reply::SeeOther => format!(
                "HTTP/1.1 303 See Other\r\nLocation: {DONE_PATH}\r\nContent-Length: 0\r\n{SECURITY_HEADERS}\r\n"
            )
            .into_bytes(),
            Reply::Status(code, reason) => format!(
                "HTTP/1.1 {code} {reason}\r\nContent-Length: 0\r\n{SECURITY_HEADERS}\r\n"
            )
            .into_bytes(),
            Reply::Page(glyph) => {
                let body = page(*glyph);
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n{SECURITY_HEADERS}\r\n{body}",
                    body.len()
                )
                .into_bytes()
            }
        }
    }
}

/// The neutral page: the application name and a glyph, no sentence.
fn page(glyph: Glyph) -> String {
    let (symbol, color) = match glyph {
        Glyph::Check => ("&#10003;", "#2e7d32"),
        Glyph::Cross => ("&#10007;", "#c62828"),
    };
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>WhosMailing</title>\
<style>body{{font-family:system-ui,sans-serif;text-align:center;margin-top:20vh;color:#222}}\
p{{font-size:4rem;margin:0;color:{color}}}</style></head>\
<body><h1>WhosMailing</h1><p>{symbol}</p></body></html>"
    )
}

/// Writes an answer within the timeout; a failure (the peer left) is not an error for the flow.
async fn write_reply(stream: &mut TcpStream, reply: &Reply, timeout: Duration) {
    let bytes = reply.to_bytes();
    let _ = tokio::time::timeout(timeout, stream.write_all(&bytes)).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const PORT: u16 = 50_000;

    fn head(request_line: &str, extra: &str) -> Vec<u8> {
        format!("{request_line}\r\nHost: 127.0.0.1:{PORT}\r\n{extra}\r\n").into_bytes()
    }

    fn state() -> Secret {
        Secret::new("STATE_VALUE_0123456789")
    }

    #[test]
    fn a_callback_with_every_parameter_parses() {
        let request = parse_request(
            &head(
                "GET /callback?code=4%2F0AbC&state=STATE&scope=x&authuser=0 HTTP/1.1",
                "",
            ),
            PORT,
        )
        .expect("valid callback");
        let Request::Callback(query) = request else {
            panic!("expected a callback");
        };
        assert_eq!(query.state.as_deref(), Some("STATE"));
        assert!(matches!(&query.code, CodeParam::Usable(c) if c.ct_eq("4/0AbC")));
        assert!(query.error.is_none());
    }

    #[test]
    fn done_and_unknown_paths() {
        assert!(matches!(
            parse_request(&head("GET /done HTTP/1.1", ""), PORT),
            Ok(Request::Done)
        ));
        for target in [
            "/",
            "/callback/",
            "/Callback",
            "/favicon.ico",
            "/done/x",
            "//callback",
        ] {
            let result = parse_request(&head(&format!("GET {target} HTTP/1.1"), ""), PORT);
            assert_eq!(result.err(), Some(Reject::NotFound), "{target}");
        }
    }

    #[test]
    fn host_must_be_exact() {
        let with_host = |host: &str| {
            format!("GET /callback?state=x HTTP/1.1\r\nHost: {host}\r\n\r\n").into_bytes()
        };
        for host in [
            "localhost:50000",
            "127.0.0.1",
            "127.0.0.1:50001",
            "127.0.0.1:50000.evil.example",
            "evil.example",
            "[::1]:50000",
            "",
        ] {
            assert_eq!(
                parse_request(&with_host(host), PORT).err(),
                Some(Reject::BadRequest),
                "{host:?}"
            );
        }
        assert!(parse_request(&with_host("127.0.0.1:50000"), PORT).is_ok());
        // No Host header, and two Host headers, are refused.
        assert_eq!(
            parse_request(b"GET /callback HTTP/1.1\r\n\r\n", PORT).err(),
            Some(Reject::BadRequest)
        );
        let twice = format!(
            "GET /callback HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\nhost: 127.0.0.1:{PORT}\r\n\r\n"
        );
        assert_eq!(
            parse_request(twice.as_bytes(), PORT).err(),
            Some(Reject::BadRequest)
        );
    }

    #[test]
    fn method_version_and_syntax() {
        for method in ["POST", "PUT", "DELETE", "HEAD", "OPTIONS", "get"] {
            let result = parse_request(&head(&format!("{method} /callback HTTP/1.1"), ""), PORT);
            assert_eq!(result.err(), Some(Reject::MethodNotAllowed), "{method}");
        }
        for line in [
            "GET /callback",
            "GET /callback HTTP/2.0",
            "GET /callback HTTP/1.1 extra",
            "GET  /callback HTTP/1.1",
            "",
            "GET /callback#frag HTTP/1.1",
        ] {
            assert_eq!(
                parse_request(&head(line, ""), PORT).err(),
                Some(Reject::BadRequest),
                "{line:?}"
            );
        }
        assert!(parse_request(&head("GET /done HTTP/1.0", ""), PORT).is_ok());
        assert_eq!(
            parse_request(&head("GET /callback HTTP/1.1", "no-colon-header\r\n"), PORT).err(),
            Some(Reject::BadRequest)
        );
        assert_eq!(
            parse_request(&head("GET /callback HTTP/1.1", "X: \u{e9}\r\n"), PORT).err(),
            Some(Reject::BadRequest)
        );
    }

    #[test]
    fn a_repeated_parameter_is_refused() {
        for query in ["code=a&code=b", "state=a&state=b", "error=x&error=y"] {
            let result = parse_request(&head(&format!("GET /callback?{query} HTTP/1.1"), ""), PORT);
            assert_eq!(result.err(), Some(Reject::BadRequest), "{query}");
        }
        // An unknown parameter may repeat: it is ignored.
        assert!(parse_request(&head("GET /callback?x=1&x=2 HTTP/1.1", ""), PORT).is_ok());
    }

    fn query(state: Option<&str>, code: Option<&str>, error: Option<&str>) -> CallbackQuery {
        CallbackQuery {
            state: state.map(str::to_owned),
            code: code.map_or(CodeParam::Absent, |c| {
                if code_text_is_usable(c) {
                    CodeParam::Usable(Secret::new(c))
                } else {
                    CodeParam::Unusable
                }
            }),
            error: error.map(str::to_owned),
        }
    }

    #[test]
    fn the_verdict_checks_state_first() {
        let expected = state();
        let good = "STATE_VALUE_0123456789";
        assert!(matches!(
            judge(query(Some(good), Some("code"), None), &expected),
            Verdict::Code(_)
        ));
        // A wrong or missing state beats everything else, an error included: a local process must not be
        // able to deny the login on behalf of the user.
        for state in [
            None,
            Some("wrong"),
            Some(""),
            Some("STATE_VALUE_0123456780"),
        ] {
            assert!(matches!(
                judge(query(state, Some("code"), None), &expected),
                Verdict::BadState
            ));
            assert!(matches!(
                judge(query(state, None, Some("access_denied")), &expected),
                Verdict::BadState
            ));
        }
        assert!(matches!(
            judge(query(Some(good), None, Some("access_denied")), &expected),
            Verdict::Denied
        ));
        assert!(matches!(
            judge(query(Some(good), None, Some("server_error")), &expected),
            Verdict::Provider
        ));
        assert!(matches!(
            judge(
                query(Some(good), Some("code"), Some("access_denied")),
                &expected
            ),
            Verdict::Denied
        ));
        assert!(matches!(
            judge(query(Some(good), None, None), &expected),
            Verdict::NoCode
        ));
    }

    #[test]
    fn the_code_is_bounded_visible_ascii() {
        let expected = state();
        let good = "STATE_VALUE_0123456789";
        let verdict = |code: &str| judge(query(Some(good), Some(code), None), &expected);
        assert!(matches!(verdict("a"), Verdict::Code(_)));
        assert!(matches!(verdict(&"a".repeat(2048)), Verdict::Code(_)));
        assert!(matches!(verdict(&"a".repeat(2049)), Verdict::NoCode));
        assert!(matches!(verdict(""), Verdict::NoCode));
        assert!(matches!(verdict("with space"), Verdict::NoCode));
        assert!(matches!(verdict("\u{e9}"), Verdict::NoCode));
        assert!(matches!(verdict("a\u{1}b"), Verdict::NoCode));
    }

    #[test]
    fn replies_carry_the_security_headers_and_never_a_code() {
        for reply in [
            Reply::SeeOther,
            Reply::Page(Glyph::Check),
            Reply::Page(Glyph::Cross),
            Reply::Status(400, "Bad Request"),
        ] {
            let text = String::from_utf8(reply.to_bytes()).expect("ASCII reply");
            assert!(text.contains("Cache-Control: no-store"));
            assert!(text.contains("Referrer-Policy: no-referrer"));
            assert!(text.contains(
                "Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'"
            ));
            assert!(text.contains("Connection: close"));
            assert!(text.is_ascii());
        }
        let see_other = String::from_utf8(Reply::SeeOther.to_bytes()).expect("ASCII");
        assert!(see_other.starts_with("HTTP/1.1 303 See Other\r\nLocation: /done\r\n"));
    }

    #[test]
    fn the_page_has_no_sentence_and_no_script() {
        for (glyph, entity) in [(Glyph::Check, "&#10003;"), (Glyph::Cross, "&#10007;")] {
            let html = page(glyph);
            assert!(!html.contains("<script"));
            // Remove the style block, then the tags: what is left is the whole visible text.
            let (before, after) = html.split_once("<style>").expect("style block");
            let (_, after) = after.split_once("</style>").expect("end of style block");
            let mut visible = String::new();
            let mut in_tag = false;
            for c in format!("{before}{after}").chars() {
                match c {
                    '<' => in_tag = true,
                    '>' => in_tag = false,
                    c if !in_tag => visible.push(c),
                    _ => {}
                }
            }
            // The title and the heading (the application name, twice) and the glyph: no sentence.
            assert_eq!(visible, format!("WhosMailingWhosMailing{entity}"));
        }
    }

    #[test]
    fn head_end_is_found_only_when_complete() {
        assert_eq!(find_head_end(b"GET / HTTP/1.1\r\n"), None);
        assert_eq!(find_head_end(b"GET / HTTP/1.1\r\n\r\n"), Some(18));
        assert_eq!(find_head_end(b""), None);
    }

    proptest! {
        #[test]
        fn the_parser_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..600)) {
            let _ = parse_request(&bytes, PORT);
        }

        #[test]
        fn the_parser_never_panics_on_request_shaped_text(
            method in "[A-Za-z]{0,8}",
            target in "[ -~]{0,200}",
            host in "[ -~]{0,40}",
        ) {
            let raw = format!("{method} {target} HTTP/1.1\r\nHost: {host}\r\n\r\n");
            let _ = parse_request(raw.as_bytes(), PORT);
        }

        #[test]
        fn no_other_host_ever_gets_through(host in "[ -~]{0,40}") {
            prop_assume!(host.trim() != format!("127.0.0.1:{PORT}"));
            let raw = format!("GET /callback?state=x HTTP/1.1\r\nHost: {host}\r\n\r\n");
            prop_assert!(parse_request(raw.as_bytes(), PORT).is_err());
        }
    }

    // --- sockets -------------------------------------------------------------------------------------------

    fn fast() -> LoopbackLimits {
        LoopbackLimits {
            io_timeout: Duration::from_millis(300),
            done_window: Duration::from_millis(600),
        }
    }

    async fn exchange(port: u16, raw: &str) -> String {
        let mut stream = TcpStream::connect((LOOPBACK_ADDR, port))
            .await
            .expect("connect");
        // The server may close an oversize request before it is written entirely: not an error here.
        let _ = stream.write_all(raw.as_bytes()).await;
        let mut reply = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(3), stream.read_to_end(&mut reply)).await;
        String::from_utf8_lossy(&reply).into_owned()
    }

    fn get(port: u16, target: &str) -> String {
        format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n")
    }

    #[tokio::test]
    async fn serve_returns_the_code_after_a_303_and_then_serves_done() {
        let listener = Loopback::bind(0, fast()).await.expect("bind");
        let port = listener.port();
        let expected = state();
        let server = tokio::spawn(async move {
            let callback = listener.serve_callback(&expected).await;
            (callback, listener)
        });
        let reply = exchange(
            port,
            &get(
                port,
                "/callback?code=SECRET_CODE&state=STATE_VALUE_0123456789",
            ),
        )
        .await;
        assert!(reply.starts_with("HTTP/1.1 303 See Other"), "{reply}");
        assert!(reply.contains("Location: /done"));
        assert!(!reply.contains("SECRET_CODE"));
        let (callback, listener) = server.await.expect("join");
        let Ok(Callback::Code(code)) = callback else {
            panic!("expected a code");
        };
        assert!(code.ct_eq("SECRET_CODE"));

        listener.serve_done(true);
        let page = exchange(port, &get(port, "/done")).await;
        assert!(page.starts_with("HTTP/1.1 200 OK"), "{page}");
        assert!(page.contains("&#10003;"));
        assert!(!page.contains("SECRET_CODE"));
        // `/done` was served once: the listener is closed shortly after.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(TcpStream::connect((LOOPBACK_ADDR, port)).await.is_err());
    }

    #[tokio::test]
    async fn any_number_of_bad_requests_never_ends_the_flow() {
        let listener = Loopback::bind(0, fast()).await.expect("bind");
        let port = listener.port();
        let expected = state();
        let server = tokio::spawn(async move { listener.serve_callback(&expected).await });
        for index in 0..100 {
            let target = if index % 2 == 0 {
                "/callback?state=wrong&code=x"
            } else {
                "/nothing-here"
            };
            let reply = exchange(port, &get(port, target)).await;
            assert!(reply.starts_with("HTTP/1.1 4"), "{reply}");
        }
        assert!(!server.is_finished(), "volume must not cancel a login");
        let reply = exchange(
            port,
            &get(port, "/callback?code=GOOD&state=STATE_VALUE_0123456789"),
        )
        .await;
        assert!(reply.starts_with("HTTP/1.1 303"), "{reply}");
        assert!(matches!(server.await.expect("join"), Ok(Callback::Code(_))));
    }

    #[tokio::test]
    async fn a_silent_or_oversize_client_is_dropped_and_the_flow_goes_on() {
        let listener = Loopback::bind(0, fast()).await.expect("bind");
        let port = listener.port();
        let expected = state();
        let server = tokio::spawn(async move { listener.serve_callback(&expected).await });

        // Four silent connections hold every slot until their read deadline passes.
        let mut idle = Vec::new();
        for _ in 0..MAX_CONNECTIONS {
            idle.push(
                TcpStream::connect((LOOPBACK_ADDR, port))
                    .await
                    .expect("connect"),
            );
        }
        // One oversize request: closed without an answer.
        let oversize = format!(
            "GET /callback?{} HTTP/1.1\r\n",
            "a".repeat(MAX_REQUEST_BYTES * 2)
        );
        let reply = exchange(port, &oversize).await;
        assert!(
            reply.is_empty(),
            "no answer to an oversize request: {reply:?}"
        );

        let reply = exchange(
            port,
            &get(port, "/callback?code=GOOD&state=STATE_VALUE_0123456789"),
        )
        .await;
        assert!(reply.starts_with("HTTP/1.1 303"), "{reply}");
        assert!(matches!(server.await.expect("join"), Ok(Callback::Code(_))));
        drop(idle);
    }

    #[tokio::test]
    async fn denied_and_provider_errors_end_the_flow_with_a_cross() {
        for (error, expect_denied) in [("access_denied", true), ("server_error", false)] {
            let listener = Loopback::bind(0, fast()).await.expect("bind");
            let port = listener.port();
            let expected = state();
            let server = tokio::spawn(async move { listener.serve_callback(&expected).await });
            let reply = exchange(
                port,
                &get(
                    port,
                    &format!("/callback?error={error}&state=STATE_VALUE_0123456789"),
                ),
            )
            .await;
            assert!(reply.contains("&#10007;"), "{reply}");
            let result = server.await.expect("join");
            assert_eq!(matches!(result, Ok(Callback::Denied)), expect_denied);
            assert_eq!(matches!(result, Ok(Callback::Provider)), !expect_denied);
        }
    }

    #[tokio::test]
    async fn a_callback_with_the_right_state_and_no_code_is_malformed() {
        let listener = Loopback::bind(0, fast()).await.expect("bind");
        let port = listener.port();
        let expected = state();
        let server = tokio::spawn(async move { listener.serve_callback(&expected).await });
        let reply = exchange(port, &get(port, "/callback?state=STATE_VALUE_0123456789")).await;
        assert!(reply.starts_with("HTTP/1.1 400"));
        assert!(matches!(
            server.await.expect("join"),
            Err(AuthError::Redirect(RedirectProblem::Malformed))
        ));
    }

    #[tokio::test]
    async fn binding_a_busy_port_fails() {
        let first = Loopback::bind(0, fast()).await.expect("bind");
        let second = Loopback::bind(first.port(), fast()).await;
        assert!(matches!(
            second,
            Err(AuthError::Redirect(RedirectProblem::BindFailed))
        ));
    }
}
