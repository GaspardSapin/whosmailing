//! Helpers shared by the black-box suites: a TLS client that trusts only the fake's CA, a raw IMAP client, a
//! raw HTTPS client and the PKCE pair of RFC 7636 appendix B. Tests may panic freely.
#![allow(dead_code)]

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rustls::crypto::aws_lc_rs;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, ReadHalf, WriteHalf};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use whosmailing_fake_imap::{ConnectionInfo, FakeGmail};

/// Longest wait for one line or one response in these tests.
pub const STEP: Duration = Duration::from_secs(10);
/// RFC 7636 appendix B verifier and its S256 challenge.
pub const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
pub const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
/// A redirect URI of the shape the real client uses.
pub const REDIRECT: &str = "http://127.0.0.1:54321/callback";

/// A TLS client configuration whose only trust anchor is the fake's CA (certificate chain, name and expiry
/// are all verified, as in production).
pub fn client_config(info: &ConnectionInfo) -> Arc<ClientConfig> {
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from(
            info.ca_der().expect("CA in the connection info"),
        ))
        .expect("CA accepted");
    let config = ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .expect("protocol versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    Arc::new(config)
}

pub async fn tls_connect(info: &ConnectionInfo, port: u16) -> TlsStream<TcpStream> {
    let tcp = tokio::time::timeout(STEP, TcpStream::connect(("127.0.0.1", port)))
        .await
        .expect("connect in time")
        .expect("connect");
    let name = ServerName::try_from("127.0.0.1".to_owned()).expect("server name");
    tokio::time::timeout(
        STEP,
        TlsConnector::from(client_config(info)).connect(name, tcp),
    )
    .await
    .expect("handshake in time")
    .expect("handshake")
}

/// The base64 XOAUTH2 initial response.
pub fn xoauth2(user: &str, token: &str) -> String {
    STANDARD.encode(format!("user={user}\x01auth=Bearer {token}\x01\x01"))
}

/// A line-oriented raw IMAP client.
pub struct Raw {
    reader: BufReader<ReadHalf<TlsStream<TcpStream>>>,
    writer: WriteHalf<TlsStream<TcpStream>>,
}

impl Raw {
    /// Connects and returns the client and the greeting line.
    pub async fn connect(fake: &FakeGmail) -> (Raw, String) {
        Raw::connect_info(&fake.connection_info()).await
    }

    /// Like `connect`, from the connection data alone (a fake running in another process).
    pub async fn connect_info(info: &ConnectionInfo) -> (Raw, String) {
        let (reader, writer) = tokio::io::split(tls_connect(info, info.imap_port).await);
        let mut raw = Raw {
            reader: BufReader::new(reader),
            writer,
        };
        let greeting = raw.line().await;
        (raw, greeting)
    }

    /// Connects, reads the greeting and authenticates `email` with a fresh token.
    pub async fn logged_in(fake: &FakeGmail, email: &str) -> Raw {
        let (mut raw, _) = Raw::connect(fake).await;
        let token = fake.issue_access_token(email);
        let reply = raw
            .cmd(
                "L1",
                &format!("AUTHENTICATE XOAUTH2 {}", xoauth2(email, &token)),
            )
            .await;
        assert!(last(&reply).starts_with("L1 OK"), "{reply:?}");
        raw
    }

    /// Like `logged_in`, but `None` instead of a panic when the server does not answer.
    pub async fn try_logged_in(fake: &FakeGmail, email: &str) -> Option<Raw> {
        let info = fake.connection_info();
        let tcp = TcpStream::connect(("127.0.0.1", info.imap_port))
            .await
            .ok()?;
        let name = ServerName::try_from("127.0.0.1".to_owned()).ok()?;
        let tls = TlsConnector::from(client_config(&info))
            .connect(name, tcp)
            .await
            .ok()?;
        let (reader, writer) = tokio::io::split(tls);
        let mut raw = Raw {
            reader: BufReader::new(reader),
            writer,
        };
        raw.try_line(STEP).await?;
        let token = fake.issue_access_token(email);
        raw.send(&format!(
            "L1 AUTHENTICATE XOAUTH2 {}",
            xoauth2(email, &token)
        ))
        .await;
        let line = raw.try_line(STEP).await?;
        line.starts_with("L1 OK").then_some(raw)
    }

    /// Writes a chunk and reports whether the server was still there; a failed write is `false`.
    pub async fn send_bytes_lossy(&mut self, bytes: &[u8]) -> bool {
        self.writer.write_all(bytes).await.is_ok() && self.writer.flush().await.is_ok()
    }

    /// One raw read of whatever is available (0 on EOF or error).
    pub async fn read_some(&mut self, buf: &mut [u8]) -> usize {
        match tokio::time::timeout(STEP, self.reader.read(buf)).await {
            Ok(Ok(n)) => n,
            _ => 0,
        }
    }

    /// One line without CRLF, or panics after `STEP`.
    pub async fn line(&mut self) -> String {
        let mut text = String::new();
        let n = tokio::time::timeout(STEP, self.reader.read_line(&mut text))
            .await
            .expect("a line in time")
            .expect("read");
        assert!(n > 0, "connection closed");
        text.trim_end_matches(['\r', '\n']).to_owned()
    }

    /// Exactly `n` bytes (a literal), or panics after `STEP`.
    pub async fn read_exact(&mut self, n: usize) -> Vec<u8> {
        let mut bytes = vec![0u8; n];
        tokio::time::timeout(STEP, self.reader.read_exact(&mut bytes))
            .await
            .expect("a literal in time")
            .expect("read");
        bytes
    }

    /// One line, or `None` when the peer closed or the wait ran out.
    pub async fn try_line(&mut self, wait: Duration) -> Option<String> {
        let mut text = String::new();
        match tokio::time::timeout(wait, self.reader.read_line(&mut text)).await {
            Ok(Ok(n)) if n > 0 => Some(text.trim_end_matches(['\r', '\n']).to_owned()),
            _ => None,
        }
    }

    pub async fn send(&mut self, text: &str) {
        self.send_bytes(format!("{text}\r\n").as_bytes()).await;
    }

    pub async fn send_bytes(&mut self, bytes: &[u8]) {
        self.writer.write_all(bytes).await.expect("write");
        self.writer.flush().await.expect("flush");
    }

    /// Sends `tag command` and returns every line up to and including the tagged one.
    pub async fn cmd(&mut self, tag: &str, command: &str) -> Vec<String> {
        self.send(&format!("{tag} {command}")).await;
        self.until(tag).await
    }

    /// Reads lines up to and including the one that starts with `tag `.
    pub async fn until(&mut self, tag: &str) -> Vec<String> {
        let mut lines = Vec::new();
        loop {
            let line = self.line().await;
            let done = line.starts_with(&format!("{tag} "));
            lines.push(line);
            if done {
                return lines;
            }
        }
    }

    /// Whether the peer closes within `wait` (reads and discards until EOF).
    pub async fn closes_within(&mut self, wait: Duration) -> bool {
        let mut sink = [0u8; 4096];
        let work = async {
            loop {
                match self.reader.read(&mut sink).await {
                    Ok(0) | Err(_) => return true,
                    Ok(_) => {}
                }
            }
        };
        tokio::time::timeout(wait, work).await.unwrap_or(false)
    }
}

pub fn last(lines: &[String]) -> &str {
    lines.last().map(String::as_str).unwrap_or_default()
}

/// A parsed HTTP reply.
#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or(serde_json::Value::Null)
    }
}

/// One HTTPS request over a fresh connection that trusts only the fake's CA.
pub async fn https(info: &ConnectionInfo, method: &str, target: &str, form: Option<&str>) -> Reply {
    let port: u16 = info
        .oauth_base_url
        .rsplit(':')
        .next()
        .and_then(|p| p.parse().ok())
        .expect("port in the base URL");
    let mut stream = tls_connect(info, port).await;
    let body = form.unwrap_or_default();
    let mut request =
        format!("{method} {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    if form.is_some() {
        request.push_str("Content-Type: application/x-www-form-urlencoded\r\n");
    }
    request.push_str(&format!("Content-Length: {}\r\n\r\n{body}", body.len()));
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut raw = Vec::new();
    // A close without close_notify still leaves what was read in `raw`.
    let _ = tokio::time::timeout(STEP, stream.read_to_end(&mut raw)).await;
    parse_reply(&raw)
}

pub fn parse_reply(raw: &[u8]) -> Reply {
    let text = String::from_utf8_lossy(raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|l| l.split(' ').nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(n, v)| (n.trim().to_owned(), v.trim().to_owned()))
        .collect();
    Reply {
        status,
        headers,
        body: body.to_owned(),
    }
}

/// The authorization URL path and query for a well-formed request.
pub fn auth_query(info: &ConnectionInfo, state: &str, hint: &str) -> String {
    let mut url = url::Url::parse(&info.auth_url()).expect("auth url");
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &info.client_id)
        .append_pair("redirect_uri", REDIRECT)
        .append_pair("scope", "https://mail.google.com/")
        .append_pair("code_challenge", CHALLENGE)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state)
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent")
        .append_pair("login_hint", hint);
    format!("{}?{}", url.path(), url.query().unwrap_or_default())
}

/// `application/x-www-form-urlencoded` from pairs.
pub fn form(pairs: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish()
}

/// Asks for consent and returns `(code, state)` from the redirect.
pub async fn consent(info: &ConnectionInfo, state: &str, hint: &str) -> (String, String) {
    let reply = https(info, "GET", &auth_query(info, state, hint), None).await;
    assert_eq!(reply.status, 302, "{reply:?}");
    let location = reply.header("location").expect("Location");
    let url = url::Url::parse(location).expect("redirect URL");
    let get = |name: &str| {
        url.query_pairs()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default()
    };
    (get("code"), get("state"))
}

/// Exchanges a code (the RFC verifier, the default client).
pub async fn exchange(info: &ConnectionInfo, code: &str) -> Reply {
    let body = form(&[
        ("grant_type", "authorization_code"),
        ("code", code),
        ("code_verifier", VERIFIER),
        ("redirect_uri", REDIRECT),
        ("client_id", &info.client_id),
        ("client_secret", &info.client_secret),
    ]);
    https(info, "POST", "/token", Some(&body)).await
}

// ---- the scan fake (spec 04 section 12) -------------------------------------------------------------------

use whosmailing_fake_imap::{FakeAccount, FakeConfig, MessageLayout};

/// The account of the scan fakes.
pub const ME: &str = "a@gmail.com";
/// The decoded name of the mailbox that holds the scan layout (English locale).
pub const ALL_MAIL: &str = "[Gmail]/All Mail";
/// The one item list the scan sends.
pub const SCAN_ITEMS: &str = "(UID RFC822.SIZE INTERNALDATE FLAGS X-GM-LABELS X-GM-MSGID X-GM-THRID BODY.PEEK[HEADER.FIELDS (FROM TO DATE)])";

/// A fake whose All Mail holds the generated messages of `layout`.
pub async fn scan_fake(layout: MessageLayout) -> FakeGmail {
    FakeGmail::start(FakeConfig::default().account(FakeAccount::new(ME).with_scan_layout(layout)))
        .await
        .expect("fake starts")
}

/// A logged-in connection that has `EXAMINE`d All Mail (and, when asked, enabled CONDSTORE first).
pub async fn examined(fake: &FakeGmail, condstore: bool) -> Raw {
    let mut raw = Raw::logged_in(fake, ME).await;
    if condstore {
        let reply = raw.cmd("E0", "ENABLE CONDSTORE").await;
        assert!(last(&reply).starts_with("E0 OK"), "{reply:?}");
    }
    let reply = raw.cmd("E1", &format!("EXAMINE \"{ALL_MAIL}\"")).await;
    assert!(last(&reply).starts_with("E1 OK [READ-ONLY]"), "{reply:?}");
    raw
}

/// One `* n FETCH` response: the line up to the header literal, and the literal.
#[derive(Clone, Debug)]
pub struct Fetched {
    pub seq: u32,
    pub uid: u32,
    /// The response line, without CRLF, ending at the literal marker.
    pub head: String,
    pub header: Vec<u8>,
}

impl Fetched {
    /// The text after `name ` up to the next space (a number, a quoted date has spaces: see `between`).
    pub fn word(&self, name: &str) -> Option<&str> {
        let start = self.head.find(&format!(" {name} "))? + name.len() + 2;
        self.head.get(start..)?.split(' ').next()
    }

    /// The text between `open` and `close` in the head.
    pub fn between(&self, open: &str, close: &str) -> Option<&str> {
        let start = self.head.find(open)? + open.len();
        let rest = self.head.get(start..)?;
        rest.get(..rest.find(close)?)
    }
}

/// Reads every untagged line up to the tagged one of `tag`. Literals are read by size.
pub async fn read_fetch(raw: &mut Raw, tag: &str) -> (Vec<Fetched>, String) {
    let mut found = Vec::new();
    loop {
        let line = raw.line().await;
        if line.starts_with(&format!("{tag} ")) {
            return (found, line);
        }
        let size = line
            .strip_suffix('}')
            .and_then(|l| l.rsplit_once('{'))
            .and_then(|(_, n)| n.parse::<usize>().ok());
        let header = match size {
            Some(n) => {
                let bytes = raw.read_exact(n).await;
                // The rest of the response after the literal: `)`.
                let rest = raw.line().await;
                assert_eq!(rest, ")", "after the literal of {line}");
                bytes
            }
            None => Vec::new(),
        };
        let seq = line
            .strip_prefix("* ")
            .and_then(|l| l.split(' ').next())
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        let uid = line
            .split_once("(UID ")
            .and_then(|(_, r)| r.split(' ').next())
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        found.push(Fetched {
            seq,
            uid,
            head: line,
            header,
        });
    }
}

/// `UID FETCH <set> <the scan items>`; returns the responses and the tagged line.
pub async fn uid_fetch(raw: &mut Raw, tag: &str, set: &str) -> (Vec<Fetched>, String) {
    raw.send(&format!("{tag} UID FETCH {set} {SCAN_ITEMS}"))
        .await;
    read_fetch(raw, tag).await
}

/// Decodes modified UTF-7 (RFC 3501 section 5.1.3). Panics on invalid input: the fake never writes any.
pub fn decode_utf7(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let end = rest[start..].find('-').expect("a closing dash") + start;
        let body = &rest[start + 1..end];
        if body.is_empty() {
            out.push('&');
        } else {
            let bytes = STANDARD
                .decode(format!(
                    "{}{}",
                    body.replace(',', "/"),
                    "=".repeat((4 - body.len() % 4) % 4)
                ))
                .expect("base64");
            let units: Vec<u16> = bytes
                .chunks(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            out.push_str(&String::from_utf16(&units).expect("UTF-16"));
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Splits the content of `X-GM-LABELS (...)` into labels: atoms, and quoted strings (unescaped), decoded.
pub fn parse_labels(list: &str) -> Vec<String> {
    let mut labels = Vec::new();
    let mut chars = list.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c == ' ' {
            chars.next();
        } else if c == '"' {
            chars.next();
            let mut raw = String::new();
            while let Some(c) = chars.next() {
                match c {
                    '\\' => raw.push(chars.next().expect("an escaped char")),
                    '"' => break,
                    other => raw.push(other),
                }
            }
            labels.push(decode_utf7(&raw));
        } else {
            let mut atom = String::new();
            while let Some(&c) = chars.peek() {
                if c == ' ' {
                    break;
                }
                atom.push(c);
                chars.next();
            }
            labels.push(decode_utf7(&atom));
        }
    }
    labels
}

// ---- the sync fake (spec 05 section 12) --------------------------------------------------------------------

/// One `* n FETCH (UID u FLAGS (..) X-GM-LABELS (..) MODSEQ (m))` response of a `CHANGEDSINCE` fetch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub seq: u32,
    pub uid: u32,
    pub flags: Vec<String>,
    pub labels: Vec<String>,
    pub modseq: u64,
}

/// Parses one change line, `None` when it has another shape.
pub fn parse_change(line: &str) -> Option<Change> {
    let seq = line.strip_prefix("* ")?.split(' ').next()?.parse().ok()?;
    let rest = line.split_once(" FETCH (UID ")?.1;
    let uid = rest.split(' ').next()?.parse().ok()?;
    let flags = rest
        .split_once(" FLAGS (")?
        .1
        .split_once(") X-GM-LABELS (")?
        .0
        .split(' ')
        .filter(|f| !f.is_empty())
        .map(str::to_owned)
        .collect();
    let after_labels = rest.split_once(") X-GM-LABELS (")?.1;
    let (labels, tail) = after_labels.rsplit_once(") MODSEQ (")?;
    let modseq = tail.strip_suffix("))")?.parse().ok()?;
    Some(Change {
        seq,
        uid,
        flags,
        labels: parse_labels(labels),
        modseq,
    })
}

/// The exact changes command line (after the tag).
pub fn changes_line(set: &str, since: u64) -> String {
    format!("UID FETCH {set} (UID FLAGS X-GM-LABELS) (CHANGEDSINCE {since})")
}

/// `UID FETCH lo:hi (UID FLAGS X-GM-LABELS) (CHANGEDSINCE since)`: every line up to the tagged one.
pub async fn changes_lines(raw: &mut Raw, tag: &str, set: &str, since: u64) -> Vec<String> {
    raw.cmd(tag, &changes_line(set, since)).await
}

/// The parsed changes of a window and the tagged line.
pub async fn changes(raw: &mut Raw, tag: &str, set: &str, since: u64) -> (Vec<Change>, String) {
    let mut lines = changes_lines(raw, tag, set, since).await;
    let tagged = lines.pop().expect("a tagged line");
    let parsed = lines
        .iter()
        .map(|l| parse_change(l).unwrap_or_else(|| panic!("a change line, got {l:?}")))
        .collect();
    (parsed, tagged)
}

/// The numbers of the `* SEARCH` lines of an answer (every line must be one, or an unsolicited update the
/// caller filtered out) and the tagged line.
pub fn search_numbers(lines: &[String]) -> Vec<u32> {
    lines
        .iter()
        .filter_map(|l| l.strip_prefix("* SEARCH"))
        .flat_map(|rest| {
            rest.split_whitespace()
                .map(|n| n.parse().expect("a number"))
        })
        .collect()
}

/// `UID SEARCH UID lo:hi`: every line up to the tagged one.
pub async fn uid_search(raw: &mut Raw, tag: &str, lo: u32, hi: u32) -> Vec<String> {
    raw.cmd(tag, &format!("UID SEARCH UID {lo}:{hi}")).await
}

/// A fake with `layout` and the `a@gmail.com` account, with the expunge-moves-modseq switch.
pub async fn scan_fake_with(layout: MessageLayout, expunge_bumps_modseq: bool) -> FakeGmail {
    FakeGmail::start(
        FakeConfig::default()
            .expunge_bumps_modseq(expunge_bumps_modseq)
            .account(FakeAccount::new(ME).with_scan_layout(layout)),
    )
    .await
    .expect("fake starts")
}
