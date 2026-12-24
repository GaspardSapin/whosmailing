//! The connection sequence (spec 03 section 6.1, spec 09 section 6): DNS, TCP, TLS, greeting, `CAPABILITY`,
//! `AUTHENTICATE XOAUTH2` or `AUTHENTICATE PLAIN` (the mechanism of the credentials), `CAPABILITY` again,
//! `ENABLE CONDSTORE`.
//!
//! Implicit TLS on the endpoint's port only: there is no STARTTLS, no port 143, no plaintext. Every step runs
//! under its own time budget (`Timeouts`), and a hostile or silent server ends in a typed error, never a hang.

use std::fmt;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use async_imap::Client;
use async_imap::error::Error as ClientError;
use async_imap::imap_proto::{Response, Status};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use whosmailing_net::{ClientConfig, Endpoint, NetError, server_name};

use crate::capability::{Capabilities, wire_text};
use crate::command::ReadOnlyCommand;
use crate::error::{Context as ErrorContext, ImapError};
use crate::options::{ConnectOptions, ImapCredentials};
use crate::plain::{PlainAuthenticator, response as plain_response};
use crate::raw;
use crate::session::ReadOnlySession;
use crate::wire::{GuardedStream, Policy};
use crate::xoauth2::{XoauthAuthenticator, initial_response};

/// The tag of the `CAPABILITY` sent before authentication (the session's own tags start with `A`).
const PRE_AUTH_TAG: &str = "PRE1";
/// Most responses read while waiting for the answer to the pre-authentication `CAPABILITY`.
const MAX_PRE_AUTH_RESPONSES: usize = 64;

/// The byte stream under the guard: TLS over TCP, or (unit tests only) an in-memory pipe.
pub(crate) enum Transport {
    /// The production transport.
    Tls(Box<TlsStream<TcpStream>>),
    /// A scripted peer in unit tests.
    #[cfg(test)]
    Duplex(tokio::io::DuplexStream),
}

impl fmt::Debug for Transport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Transport")
    }
}

impl AsyncRead for Transport {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match &mut *self {
            Transport::Tls(s) => Pin::new(&mut **s).poll_read(cx, buf),
            #[cfg(test)]
            Transport::Duplex(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Transport {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match &mut *self {
            Transport::Tls(s) => Pin::new(&mut **s).poll_write(cx, buf),
            #[cfg(test)]
            Transport::Duplex(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut *self {
            Transport::Tls(s) => Pin::new(&mut **s).poll_flush(cx),
            #[cfg(test)]
            Transport::Duplex(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut *self {
            Transport::Tls(s) => Pin::new(&mut **s).poll_shutdown(cx),
            #[cfg(test)]
            Transport::Duplex(s) => Pin::new(s).poll_shutdown(cx),
        }
    }
}

/// Resolves, connects and runs the TLS handshake. The certificate name is always checked against the endpoint
/// host (`whosmailing_net::server_name`).
///
/// Errors: `Network(Dns | Connect | Tls(..) | InvalidName)`, `Timeout { op: "connect" | "tls" }`.
pub(crate) async fn open_transport(
    endpoint: &Endpoint,
    tls: Arc<ClientConfig>,
    opts: &ConnectOptions,
) -> Result<Transport, ImapError> {
    let name = server_name(&endpoint.host)?;
    let tcp = within(opts.timeouts.connect, "connect", tcp_connect(endpoint)).await??;
    tcp.set_nodelay(true)
        .map_err(|e| ImapError::Network(NetError::from_io(&e)))?;
    let handshake = TlsConnector::from(tls).connect(name, tcp);
    let stream = within(opts.timeouts.tls, "tls", handshake)
        .await?
        .map_err(|e| ImapError::Network(NetError::from_io(&e)))?;
    Ok(Transport::Tls(Box::new(stream)))
}

/// DNS lookup, then the first address that accepts the connection.
async fn tcp_connect(endpoint: &Endpoint) -> Result<TcpStream, ImapError> {
    let addrs = tokio::net::lookup_host((endpoint.host.as_str(), endpoint.port))
        .await
        .map_err(|_| ImapError::Network(NetError::Dns))?;
    let mut tried = false;
    for addr in addrs {
        tried = true;
        if let Ok(stream) = TcpStream::connect(addr).await {
            return Ok(stream);
        }
    }
    Err(ImapError::Network(if tried {
        NetError::Connect
    } else {
        NetError::Dns
    }))
}

/// Runs `fut` under `budget`; an elapsed budget is `Timeout { op }`.
pub(crate) async fn within<F: std::future::Future>(
    budget: Duration,
    op: &'static str,
    fut: F,
) -> Result<F::Output, ImapError> {
    tokio::time::timeout(budget, fut)
        .await
        .map_err(|_| ImapError::Timeout { op })
}

/// Everything after the transport: greeting, capabilities, authentication, `ENABLE CONDSTORE`.
///
/// `policy` is the one of the write guard under the stream. A `TrashMove` connection never sends `ENABLE`
/// (its grammar has no such line, spec 07 section 5.1) and so never reads a mod-sequence.
///
/// Errors: `ServerBye`, `Protocol`, `MissingCapability`, `AuthRejected`, `Timeout`, `Network`, `TooLarge`.
pub(crate) async fn handshake(
    transport: Transport,
    creds: &ImapCredentials,
    opts: &ConnectOptions,
    policy: Policy,
) -> Result<ReadOnlySession, ImapError> {
    let mechanism = creds.mechanism();
    // An OAuth credential is checked before anything is sent. A PLAIN response is built only after the server
    // announced `AUTH=PLAIN` (spec 09 I60): no password byte is even assembled for a server that did not ask.
    let initial = match creds {
        ImapCredentials::Xoauth2(token) => Some(initial_response(token)?),
        ImapCredentials::AppPassword { .. } => None,
    };
    let (stream, wire) = GuardedStream::with_response_cap(
        transport,
        policy,
        mechanism,
        opts.limits.max_line,
        opts.limits.max_literal,
        opts.limits.max_response,
    );
    let mut client = Client::new(stream);

    within(
        opts.timeouts.greeting,
        "greeting",
        read_greeting(&mut client),
    )
    .await??;

    let before = within(
        opts.timeouts.command,
        "command",
        capability_before_auth(&mut client),
    )
    .await??;
    if !before.contains("IMAP4REV1") {
        return Err(ImapError::MissingCapability("IMAP4rev1"));
    }
    let authenticated = match (creds, initial) {
        (ImapCredentials::Xoauth2(_), Some(initial)) => {
            if !before.contains("AUTH=XOAUTH2") {
                return Err(ImapError::MissingCapability("AUTH=XOAUTH2"));
            }
            within(
                opts.timeouts.command,
                "command",
                client.authenticate("XOAUTH2", XoauthAuthenticator::new(initial)),
            )
            .await?
        }
        (ImapCredentials::AppPassword { user, password }, None) => {
            if !before.contains("AUTH=PLAIN") {
                return Err(ImapError::MissingCapability("AUTH=PLAIN"));
            }
            let line = plain_response(user, password)?;
            within(
                opts.timeouts.command,
                "command",
                client.authenticate("PLAIN", PlainAuthenticator::new(line)),
            )
            .await?
        }
        // `initial` is built from `creds` a few lines above: the two never disagree.
        _ => return Err(ImapError::Protocol("credentials and mechanism disagree")),
    };
    let mut session = match authenticated {
        Ok(session) => session,
        Err((error, _client)) => {
            return Err(ImapError::from_async(error, ErrorContext::Authenticate));
        }
    };
    wire.authenticated();

    let capabilities = within(opts.timeouts.command, "command", session.capabilities())
        .await?
        .map_err(|e| ImapError::from_async(e, ErrorContext::Other))?;
    let capabilities = Capabilities::from_items(capabilities.iter().map(|c| match c {
        async_imap::types::Capability::Imap4rev1 => "IMAP4rev1".to_owned(),
        async_imap::types::Capability::Auth(m) => format!("AUTH={m}"),
        async_imap::types::Capability::Atom(a) => a.clone(),
    }));
    if !capabilities.contains("IMAP4REV1") {
        return Err(ImapError::MissingCapability("IMAP4rev1"));
    }

    if policy == Policy::ReadOnly
        && capabilities.contains("ENABLE")
        && capabilities.contains("CONDSTORE")
    {
        match within(
            opts.timeouts.command,
            "command",
            raw::enable_condstore(&mut session),
        )
        .await?
        {
            Ok(()) | Err(ClientError::No(_)) => {}
            Err(e) => return Err(ImapError::from_async(e, ErrorContext::Other)),
        }
    }
    while session.unsolicited_responses.try_recv().is_ok() {}
    if wire.eof_seen() {
        return Err(ImapError::Network(NetError::Closed));
    }
    Ok(ReadOnlySession::new(session, wire, capabilities, *opts))
}

/// Reads `* OK ...`; `* BYE` and `* PREAUTH` are refused.
async fn read_greeting(client: &mut Client<GuardedStream<Transport>>) -> Result<(), ImapError> {
    let response = client
        .read_response()
        .await
        .map_err(|e| ImapError::from_io(&e))?
        .ok_or(ImapError::Network(NetError::Closed))?;
    match response.parsed() {
        Response::Data {
            status: Status::Ok, ..
        } => Ok(()),
        Response::Data {
            status: Status::Bye,
            ..
        } => Err(ImapError::ServerBye),
        Response::Data {
            status: Status::PreAuth,
            ..
        } => Err(ImapError::Protocol("unexpected PREAUTH greeting")),
        _ => Err(ImapError::Protocol("unexpected greeting")),
    }
}

/// Sends `CAPABILITY` through the guarded stream (`Client` has no such method before authentication) and reads
/// the answer.
async fn capability_before_auth(
    client: &mut Client<GuardedStream<Transport>>,
) -> Result<Capabilities, ImapError> {
    let line = format!("{}\r\n", ReadOnlyCommand::Capability.encode(PRE_AUTH_TAG));
    let stream = client.get_mut();
    stream
        .write_all(line.as_bytes())
        .await
        .map_err(|e| ImapError::from_io(&e))?;
    stream.flush().await.map_err(|e| ImapError::from_io(&e))?;

    let mut items: Vec<String> = Vec::new();
    for _ in 0..MAX_PRE_AUTH_RESPONSES {
        let response = client
            .read_response()
            .await
            .map_err(|e| ImapError::from_io(&e))?
            .ok_or(ImapError::Network(NetError::Closed))?;
        match response.parsed() {
            Response::Capabilities(list) => items.extend(list.iter().map(wire_text)),
            Response::Data {
                status: Status::Bye,
                ..
            } => return Err(ImapError::ServerBye),
            Response::Done { tag, status, .. } if tag.0 == PRE_AUTH_TAG => {
                return match status {
                    Status::Ok => Ok(Capabilities::from_items(items)),
                    _ => Err(ImapError::Protocol("CAPABILITY was refused")),
                };
            }
            _ => {}
        }
    }
    Err(ImapError::Protocol("no answer to CAPABILITY"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::Xoauth2;
    use crate::testing::{
        APP_PASSWORD, Behavior, CAPS_BEFORE_PLAIN, GREETING, PlainMode, USER, connect_with,
        fast_options, gmail, lines, plain_creds, plain_gmail,
    };
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use whosmailing_net::Secret;

    fn plain_behavior() -> Behavior {
        Behavior {
            caps_before: CAPS_BEFORE_PLAIN,
            ..Behavior::default()
        }
    }

    fn authenticate_lines(log: &[String]) -> usize {
        log.iter().filter(|l| l.contains("AUTHENTICATE")).count()
    }

    fn assert_no_secret(log: &[String]) {
        for line in log {
            assert!(!line.contains(APP_PASSWORD), "{line}");
            assert!(!line.to_ascii_uppercase().contains(" LOGIN"), "{line}");
        }
    }

    #[tokio::test]
    async fn an_app_password_authenticates_with_plain_in_the_continuation_form_and_never_login() {
        for policy in [Policy::ReadOnly, Policy::TrashMove] {
            let (result, log, _task) = connect_with(
                GREETING,
                plain_gmail(plain_behavior(), PlainMode::Normal),
                &plain_creds(),
                policy,
                fast_options(),
            )
            .await;
            let session = result.expect("connected");
            assert!(session.capabilities().contains("IMAP4REV1"));
            let log = lines(&log);
            // CAPABILITY, then AUTHENTICATE PLAIN on a line of its own, then the one SASL line.
            assert!(
                log.first().is_some_and(|l| l.ends_with("CAPABILITY")),
                "{log:?}"
            );
            let auth = log.get(1).expect("authenticate line");
            assert!(auth.ends_with(" AUTHENTICATE PLAIN"), "{auth}");
            let want = STANDARD.encode(format!("\0{USER}\0{APP_PASSWORD}"));
            assert_eq!(log.get(2), Some(&want));
            assert_eq!(authenticate_lines(&log), 1);
            assert!(
                !log.iter()
                    .any(|l| l.to_ascii_uppercase().contains(" LOGIN "))
            );
            if policy == Policy::TrashMove {
                assert!(!log.iter().any(|l| l.contains("ENABLE")), "{log:?}");
            }
        }
    }

    #[tokio::test]
    async fn a_server_that_does_not_announce_auth_plain_gets_nothing_and_no_password_is_built() {
        for caps in [
            // XOAUTH2 only (the capability list of today's tests).
            crate::testing::CAPS_BEFORE,
            // PLAIN spelled in another way, and a login-disabled server.
            "IMAP4rev1 AUTH=PLAINX LOGINDISABLED",
            "IMAP4rev1 PLAIN",
        ] {
            let behavior = Behavior {
                caps_before: caps,
                ..Behavior::default()
            };
            let (result, log, _task) = connect_with(
                GREETING,
                plain_gmail(behavior, PlainMode::Normal),
                &plain_creds(),
                Policy::ReadOnly,
                fast_options(),
            )
            .await;
            assert!(
                matches!(result, Err(ImapError::MissingCapability("AUTH=PLAIN"))),
                "{caps}: {result:?}"
            );
            let log = lines(&log);
            assert_eq!(authenticate_lines(&log), 0, "{log:?}");
            assert_eq!(log.len(), 1, "only the CAPABILITY: {log:?}");
        }
    }

    #[tokio::test]
    async fn a_refused_app_password_is_auth_rejected_after_one_attempt_whatever_the_text() {
        for mode in [PlainMode::Refuse, PlainMode::RefuseWithAlert] {
            let (result, log, _task) = connect_with(
                GREETING,
                plain_gmail(plain_behavior(), mode),
                &plain_creds(),
                Policy::ReadOnly,
                fast_options(),
            )
            .await;
            let error = result.expect_err("refused");
            assert!(matches!(error, ImapError::AuthRejected), "{error:?}");
            let text = format!("{error} {error:?}");
            for leaked in ["ALERT", "Application", "google", "AUTHENTICATIONFAILED"] {
                assert!(!text.contains(leaked), "{text}");
            }
            assert_eq!(authenticate_lines(&lines(&log)), 1);
            assert_no_secret(&lines(&log).iter().skip(2).cloned().collect::<Vec<_>>());
        }
    }

    #[tokio::test]
    async fn a_wrong_password_is_refused_by_the_peer_and_a_second_challenge_gets_an_empty_line() {
        let wrong = ImapCredentials::AppPassword {
            user: USER.to_owned(),
            password: Secret::new("zzzzzzzzzzzzzzzz"),
        };
        let (result, _log, _task) = connect_with(
            GREETING,
            plain_gmail(plain_behavior(), PlainMode::Normal),
            &wrong,
            Policy::ReadOnly,
            fast_options(),
        )
        .await;
        assert!(matches!(result, Err(ImapError::AuthRejected)), "{result:?}");

        let (result, log, _task) = connect_with(
            GREETING,
            plain_gmail(plain_behavior(), PlainMode::TwoChallenges),
            &plain_creds(),
            Policy::ReadOnly,
            fast_options(),
        )
        .await;
        assert!(matches!(result, Err(ImapError::AuthRejected)), "{result:?}");
        let log = lines(&log);
        let password_lines = log
            .iter()
            .filter(|l| {
                STANDARD
                    .decode(l.as_bytes())
                    .is_ok_and(|b| b.starts_with(b"\0"))
            })
            .count();
        assert_eq!(password_lines, 1, "the password goes out once: {log:?}");
        assert_eq!(log.get(3).map(String::as_str), Some(""), "{log:?}");
    }

    #[tokio::test]
    async fn an_oversized_challenge_is_too_large_and_the_password_is_never_sent() {
        let (result, log, _task) = connect_with(
            GREETING,
            plain_gmail(plain_behavior(), PlainMode::HugeChallenge(300_000)),
            &plain_creds(),
            Policy::ReadOnly,
            fast_options(),
        )
        .await;
        assert!(matches!(result, Err(ImapError::TooLarge(_))), "{result:?}");
        let log = lines(&log);
        assert!(
            !log.iter().any(|l| STANDARD
                .decode(l.as_bytes())
                .is_ok_and(|b| b.starts_with(b"\0"))),
            "{log:?}"
        );
    }

    #[tokio::test]
    async fn credentials_that_could_inject_a_field_never_reach_the_wire_on_plain() {
        for (user, password) in [
            (USER, "abcd\0efghijklmnop"),
            (USER, "abcd efghijklmnop"),
            ("me@gmail.com\0x", APP_PASSWORD),
            (USER, ""),
            (USER, "ab\u{e9}defghijklmnop"),
        ] {
            let creds = ImapCredentials::AppPassword {
                user: user.to_owned(),
                password: Secret::new(password),
            };
            let (result, log, _task) = connect_with(
                GREETING,
                plain_gmail(plain_behavior(), PlainMode::Normal),
                &creds,
                Policy::ReadOnly,
                fast_options(),
            )
            .await;
            assert!(matches!(result, Err(ImapError::Refused(_))), "{result:?}");
            assert_eq!(authenticate_lines(&lines(&log)), 0);
        }
    }

    #[tokio::test]
    async fn an_oauth_connection_still_sends_xoauth2_even_when_plain_is_announced() {
        let creds = ImapCredentials::Xoauth2(Xoauth2 {
            user: USER.to_owned(),
            access_token: Secret::new(crate::testing::TOKEN),
        });
        let (result, log, _task) = connect_with(
            GREETING,
            gmail(plain_behavior()),
            &creds,
            Policy::ReadOnly,
            fast_options(),
        )
        .await;
        result.expect("connected");
        let log = lines(&log);
        assert!(
            log.iter().any(|l| l.ends_with(" AUTHENTICATE XOAUTH2")),
            "{log:?}"
        );
        assert!(!log.iter().any(|l| l.contains("PLAIN")), "{log:?}");
    }
}
