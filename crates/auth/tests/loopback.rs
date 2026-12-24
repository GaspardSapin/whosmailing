//! The loopback redirect listener, through the public API (spec 03 section 5.2, step 5): Host, path and method
//! checks, the state check that cannot cancel a login, the bad-request limit, slow and oversize clients, the
//! 303 to `/done`, and the code that never appears in a response.

mod common;

use std::time::Duration;

use common::{
    EMAIL, Fixture, PATIENCE, account, consent_redirect, get, is_listening, loopback_port, raw,
};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use url::Url;
use whosmailing_auth::{AuthError, Grant, PendingLogin, RedirectProblem};

/// A pending login with short listener deadlines, and what a test needs to talk to its listener.
struct Login {
    port: u16,
    url: Url,
    state: String,
    pending: PendingLogin,
}

async fn begin(fixture: &Fixture) -> Login {
    let pending = fixture
        .flow()
        .begin(&account(EMAIL))
        .await
        .expect("begin")
        .with_loopback_timeouts(Duration::from_millis(400), Duration::from_secs(2));
    let url = pending.auth_url().clone();
    Login {
        port: loopback_port(&url),
        state: common::query_param(&url, "state").expect("state"),
        url,
        pending,
    }
}

/// Runs `complete` in a task (which also proves the future is `Send`).
fn spawn_complete(
    pending: PendingLogin,
    timeout: Duration,
) -> JoinHandle<Result<Grant, AuthError>> {
    tokio::spawn(async move { pending.complete(timeout, &CancellationToken::new()).await })
}

/// The path and query of the callback the fake redirects to, for a raw request.
fn target_of(callback: &Url) -> String {
    format!(
        "{}?{}",
        callback.path(),
        callback.query().unwrap_or_default()
    )
}

#[tokio::test]
async fn a_request_for_another_host_name_is_refused() {
    let fixture = Fixture::start().await;
    let login = begin(&fixture).await;
    let port = login.port;
    let task = spawn_complete(login.pending, PATIENCE);
    for host in [
        "localhost",
        "127.0.0.1",
        "evil.example",
        &format!("localhost:{port}"),
        &format!("127.0.0.1:{}", port + 1),
    ] {
        let request = format!("GET /callback?state=x&code=y HTTP/1.1\r\nHost: {host}\r\n\r\n");
        let reply = raw(port, &request).await;
        assert!(reply.starts_with("HTTP/1.1 400"), "{host}: {reply}");
    }
    assert!(!task.is_finished());
    task.abort();
    fixture.shutdown().await;
}

#[tokio::test]
async fn wrong_paths_methods_and_garbage_are_refused_without_ending_the_flow() {
    let fixture = Fixture::start().await;
    let login = begin(&fixture).await;
    let port = login.port;
    let task = spawn_complete(login.pending, PATIENCE);
    let host = format!("Host: 127.0.0.1:{port}");
    let cases = [
        (get(port, "/"), "404"),
        (get(port, "/favicon.ico"), "404"),
        (get(port, "/done"), "404"),
        (get(port, "/callback/extra"), "404"),
        (
            format!("POST /callback?state=x HTTP/1.1\r\n{host}\r\nContent-Length: 0\r\n\r\n"),
            "405",
        ),
        (
            format!("DELETE /callback HTTP/1.1\r\n{host}\r\n\r\n"),
            "405",
        ),
        (format!("GET /callback HTTP/9.9\r\n{host}\r\n\r\n"), "400"),
        (format!("GET\r\n{host}\r\n\r\n"), "400"),
        (
            "\x16\x03\x01\x02\x00\x01\x00\x01\x7f\x03\x03\r\n\r\n".to_owned(),
            "400",
        ),
        (
            format!(
                "GET /callback?code=a&code=b&state={} HTTP/1.1\r\n{host}\r\n\r\n",
                login.state
            ),
            "400",
        ),
    ];
    for (request, status) in cases {
        let reply = raw(port, &request).await;
        assert!(
            reply.starts_with(&format!("HTTP/1.1 {status}")),
            "{status}: {request:?} -> {reply:?}"
        );
        // Refusals say nothing about why.
        assert!(reply.contains("Content-Length: 0"), "{reply}");
    }
    assert!(
        !task.is_finished(),
        "refused requests must not end the flow"
    );
    task.abort();
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_wrong_state_does_not_cancel_the_login_and_the_real_redirect_still_works() {
    let fixture = Fixture::start().await;
    let login = begin(&fixture).await;
    let port = login.port;
    let url = login.url.clone();
    let task = spawn_complete(login.pending, PATIENCE);

    // A local process throws guesses, a denial included.
    for target in [
        "/callback?state=guess&code=guess".to_owned(),
        "/callback?error=access_denied&state=guess".to_owned(),
        "/callback?error=access_denied".to_owned(),
        "/callback?code=guess".to_owned(),
        format!("/callback?state={}x&code=guess", login.state),
    ] {
        let reply = raw(port, &get(port, &target)).await;
        assert!(reply.starts_with("HTTP/1.1 400"), "{target}: {reply}");
    }
    assert!(!task.is_finished());

    // Then the browser comes back with the real redirect.
    let callback = consent_redirect(&fixture.endpoints, &url).await;
    let reply = raw(port, &get(port, &target_of(&callback))).await;
    assert!(reply.starts_with("HTTP/1.1 303 See Other"), "{reply}");
    let grant = task.await.expect("join").expect("the login still succeeds");
    assert!(!grant.refresh_token.is_empty());
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_flood_of_bad_requests_does_not_cancel_the_login() {
    let fixture = Fixture::start().await;
    let login = begin(&fixture).await;
    let (port, url) = (login.port, login.url.clone());
    let task = spawn_complete(login.pending, PATIENCE);
    // A page in the user's browser (`fetch` to 127.0.0.1) or a local process sends far more than 21 of them.
    for _ in 0..60 {
        let reply = raw(port, &get(port, "/nope")).await;
        assert!(reply.starts_with("HTTP/1.1 404"), "{reply}");
    }
    assert!(!task.is_finished(), "the flow must still be waiting");
    assert!(is_listening(port).await);

    let callback = consent_redirect(&fixture.endpoints, &url).await;
    let reply = raw(port, &get(port, &target_of(&callback))).await;
    assert!(reply.starts_with("HTTP/1.1 303"), "{reply}");
    task.await
        .expect("join")
        .expect("the login still completes");
    fixture.shutdown().await;
}

#[tokio::test]
async fn slow_and_oversize_clients_are_closed_and_the_flow_goes_on() {
    use tokio::io::AsyncWriteExt;
    let fixture = Fixture::start().await;
    let login = begin(&fixture).await;
    let (port, url) = (login.port, login.url.clone());
    let task = spawn_complete(login.pending, PATIENCE);

    // Slowloris: connections that send a partial request and then nothing (deadline 400 ms).
    let mut slow = Vec::new();
    for _ in 0..6 {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        stream
            .write_all(b"GET /callback?sta")
            .await
            .expect("partial write");
        slow.push(stream);
    }
    // An oversize request: the listener gives up without answering.
    let huge = format!(
        "GET /callback?x={} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n",
        "a".repeat(20_000)
    );
    let reply = raw(port, &huge).await;
    assert!(
        reply.is_empty(),
        "no answer to an oversize request: {reply:?}"
    );
    assert!(!task.is_finished());

    // The real redirect is served once the slow clients are gone.
    let callback = consent_redirect(&fixture.endpoints, &url).await;
    let reply = raw(port, &get(port, &target_of(&callback))).await;
    assert!(reply.starts_with("HTTP/1.1 303"), "{reply}");
    task.await.expect("join").expect("the login succeeds");
    drop(slow);
    fixture.shutdown().await;
}

#[tokio::test]
async fn access_denied_with_the_right_state_ends_the_flow_with_a_cross() {
    let fixture = Fixture::start().await;
    let login = begin(&fixture).await;
    let port = login.port;
    let task = spawn_complete(login.pending, PATIENCE);
    let reply = raw(
        port,
        &get(
            port,
            &format!("/callback?error=access_denied&state={}", login.state),
        ),
    )
    .await;
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
    assert!(reply.contains("&#10007;"));
    let error = task.await.expect("join").expect_err("denied");
    assert!(matches!(error, AuthError::Denied), "{error:?}");
    fixture.shutdown().await;
}

#[tokio::test]
async fn another_provider_error_is_a_redirect_failure() {
    let fixture = Fixture::start().await;
    let login = begin(&fixture).await;
    let port = login.port;
    let task = spawn_complete(login.pending, PATIENCE);
    let reply = raw(
        port,
        &get(
            port,
            &format!("/callback?error=server_error&state={}", login.state),
        ),
    )
    .await;
    assert!(reply.contains("&#10007;"), "{reply}");
    let error = task.await.expect("join").expect_err("provider error");
    assert!(
        matches!(error, AuthError::Redirect(RedirectProblem::Provider)),
        "{error:?}"
    );
    assert_eq!(error.code(), "authFailed");
    // The provider's own words are not repeated anywhere.
    assert!(!error.to_string().contains("server_error"));
    fixture.shutdown().await;
}

#[tokio::test]
async fn the_right_state_without_a_usable_code_ends_the_flow_as_malformed() {
    let fixture = Fixture::start().await;
    for query in [
        String::new(),
        "&code=".to_owned(),
        format!("&code={}", "a".repeat(2049)),
        "&code=has%20space".to_owned(),
    ] {
        let login = begin(&fixture).await;
        let port = login.port;
        let task = spawn_complete(login.pending, PATIENCE);
        let target = format!("/callback?state={}{query}", login.state);
        let reply = raw(port, &get(port, &target)).await;
        assert!(reply.starts_with("HTTP/1.1 400"), "{reply:.80}");
        let error = task.await.expect("join").expect_err("malformed");
        assert!(
            matches!(error, AuthError::Redirect(RedirectProblem::Malformed)),
            "{error:?}"
        );
    }
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_valid_code_gets_a_303_then_done_then_the_listener_closes() {
    let fixture = Fixture::start().await;
    let login = begin(&fixture).await;
    let (port, url) = (login.port, login.url.clone());
    let task = spawn_complete(login.pending, PATIENCE);

    let callback = consent_redirect(&fixture.endpoints, &url).await;
    let code = common::query_param(&callback, "code").expect("the fake's code");
    let reply = raw(port, &get(port, &target_of(&callback))).await;
    assert!(
        reply.starts_with("HTTP/1.1 303 See Other\r\nLocation: /done\r\n"),
        "{reply}"
    );
    assert!(!reply.contains(&code), "the code must not be echoed");
    assert!(
        !reply.contains(&login.state),
        "the state must not be echoed"
    );

    // `/done` is answered once the exchange is over, with the check glyph and neither secret.
    let page = raw(port, &get(port, "/done")).await;
    assert!(page.starts_with("HTTP/1.1 200 OK"), "{page}");
    assert!(page.contains("&#10003;") && !page.contains(&code) && !page.contains(&login.state));
    for header in [
        "Cache-Control: no-store",
        "Referrer-Policy: no-referrer",
        "Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'",
    ] {
        assert!(page.contains(header), "{header}");
    }
    task.await.expect("join").expect("grant");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!is_listening(port).await);
    fixture.shutdown().await;
}

#[tokio::test]
async fn the_listener_binds_loopback_only() {
    let fixture = Fixture::start().await;
    let login = begin(&fixture).await;
    // Another interface of this machine must not reach the listener.
    let reachable_on_loopback = tokio::net::TcpStream::connect(("127.0.0.1", login.port))
        .await
        .is_ok();
    assert!(reachable_on_loopback);
    let redirect = common::query_param(&login.url, "redirect_uri").expect("redirect_uri");
    assert!(redirect.starts_with("http://127.0.0.1:"), "{redirect}");
    assert!(
        !redirect.contains("localhost")
            && !redirect.contains("0.0.0.0")
            && !redirect.contains("::1")
    );
    if let Some(other) = non_loopback_address() {
        let attempt = tokio::time::timeout(
            Duration::from_secs(2),
            tokio::net::TcpStream::connect((other, login.port)),
        )
        .await;
        assert!(!matches!(attempt, Ok(Ok(_))), "reachable on {other}");
    }
    fixture.shutdown().await;
}

/// The local address of this machine on its default route, when there is one (a UDP "connect" sends nothing).
fn non_loopback_address() -> Option<std::net::IpAddr> {
    let socket = std::net::UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    socket.connect(("192.0.2.1", 9)).ok()?;
    let address = socket.local_addr().ok()?.ip();
    (!address.is_loopback() && !address.is_unspecified()).then_some(address)
}
