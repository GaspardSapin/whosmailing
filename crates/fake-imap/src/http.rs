//! A bounded HTTP/1.1 request parser and response writer for the fake OAuth endpoints.
//!
//! One request per connection (`Connection: close`). Nothing here trusts the peer: the head, the number of
//! headers, the body and the time are all capped, and no function panics or indexes.

use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};

/// Most bytes of the request line and headers.
pub(crate) const MAX_HEAD_BYTES: usize = 16 * 1024;
/// Most headers.
pub(crate) const MAX_HEADERS: usize = 64;
/// Most bytes of the body (a token request is a few hundred bytes).
pub(crate) const MAX_BODY_BYTES: usize = 16 * 1024;
/// Time allowed to receive a whole request.
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Bytes read from the socket at a time.
const READ_CHUNK: usize = 4096;

/// A parsed request.
#[derive(Debug)]
pub(crate) struct Request {
    pub method: String,
    /// The path, without the query.
    pub path: String,
    /// The raw query string (after `?`), empty when absent.
    pub query: String,
    /// Header names lowercased, values trimmed.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    /// The value of a header (name in lowercase).
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Why a request was refused before routing.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum HttpError {
    /// Malformed request line or header (400).
    Malformed,
    /// Head or body over its cap (431 / 413).
    TooLarge,
    /// A transfer coding the fake does not implement (501).
    Unsupported,
    /// The peer closed or stalled.
    Closed,
}

impl HttpError {
    /// The status the fake answers, `None` when the connection is just closed.
    pub(crate) fn status(&self) -> Option<u16> {
        match self {
            HttpError::Malformed => Some(400),
            HttpError::TooLarge => Some(413),
            HttpError::Unsupported => Some(501),
            HttpError::Closed => None,
        }
    }
}

/// Reads one request. Errors: `HttpError` (malformed, too large, unsupported, or the peer went away).
pub(crate) async fn read_request<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> Result<Request, HttpError> {
    match tokio::time::timeout(REQUEST_TIMEOUT, read_request_inner(reader)).await {
        Ok(result) => result,
        Err(_) => Err(HttpError::Closed),
    }
}

async fn read_request_inner<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Request, HttpError> {
    let mut buf: Vec<u8> = Vec::with_capacity(READ_CHUNK);
    let head_end = loop {
        if let Some(pos) = find_head_end(&buf) {
            break pos;
        }
        if buf.len() > MAX_HEAD_BYTES {
            return Err(HttpError::TooLarge);
        }
        let mut chunk = [0u8; READ_CHUNK];
        let n = reader
            .read(&mut chunk)
            .await
            .map_err(|_| HttpError::Closed)?;
        if n == 0 {
            return Err(HttpError::Closed);
        }
        buf.extend_from_slice(chunk.get(..n).unwrap_or_default());
    };
    if head_end > MAX_HEAD_BYTES {
        return Err(HttpError::TooLarge);
    }
    let head = buf.get(..head_end).unwrap_or_default();
    let head = std::str::from_utf8(head).map_err(|_| HttpError::Malformed)?;
    let mut lines = head.split("\r\n");
    let request_line = lines.next().ok_or(HttpError::Malformed)?;
    let mut parts = request_line.split(' ');
    let (method, target, version) = match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(m), Some(t), Some(v), None) => (m, t, v),
        _ => return Err(HttpError::Malformed),
    };
    if !version.starts_with("HTTP/1.")
        || method.is_empty()
        || !method.bytes().all(|b| b.is_ascii_uppercase())
    {
        return Err(HttpError::Malformed);
    }
    if !target.starts_with('/') {
        return Err(HttpError::Malformed);
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut headers = Vec::new();
    for line in lines {
        if headers.len() >= MAX_HEADERS {
            return Err(HttpError::TooLarge);
        }
        let (name, value) = line.split_once(':').ok_or(HttpError::Malformed)?;
        if name.is_empty() || name.bytes().any(|b| b <= b' ' || b == 0x7f) {
            return Err(HttpError::Malformed);
        }
        headers.push((name.to_ascii_lowercase(), value.trim().to_owned()));
    }
    let find = |name: &str| {
        headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    };
    if find("transfer-encoding").is_some() {
        return Err(HttpError::Unsupported);
    }
    let body_len = match find("content-length") {
        None => 0,
        Some(text) => text.parse::<usize>().map_err(|_| HttpError::Malformed)?,
    };
    if body_len > MAX_BODY_BYTES {
        return Err(HttpError::TooLarge);
    }
    let mut body: Vec<u8> = buf.get(head_end + 4..).unwrap_or_default().to_vec();
    if body.len() > body_len {
        body.truncate(body_len);
    }
    while body.len() < body_len {
        let mut chunk = [0u8; READ_CHUNK];
        let want = (body_len - body.len()).min(READ_CHUNK);
        let n = reader
            .read(chunk.get_mut(..want).unwrap_or_default())
            .await
            .map_err(|_| HttpError::Closed)?;
        if n == 0 {
            return Err(HttpError::Closed);
        }
        body.extend_from_slice(chunk.get(..n).unwrap_or_default());
    }
    Ok(Request {
        method: method.to_owned(),
        path: path.to_owned(),
        query: query.to_owned(),
        headers,
        body,
    })
}

/// Position of the `\r\n\r\n` that ends the head.
fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

/// A response to serialize.
#[derive(Debug)]
pub(crate) struct Response {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

impl Response {
    /// A JSON response. Inputs: status and the serialized body.
    pub(crate) fn json(status: u16, body: String) -> Response {
        Response {
            status,
            headers: vec![("Content-Type", "application/json; charset=utf-8".to_owned())],
            body: body.into_bytes(),
        }
    }

    /// A plain HTML page.
    pub(crate) fn html(status: u16, body: &str) -> Response {
        Response {
            status,
            headers: vec![("Content-Type", "text/html; charset=utf-8".to_owned())],
            body: body.as_bytes().to_vec(),
        }
    }

    /// A redirect (`302` or `301`) with an empty body.
    pub(crate) fn redirect(status: u16, location: &str) -> Response {
        Response {
            status,
            headers: vec![("Location", location.to_owned())],
            body: Vec::new(),
        }
    }

    /// The bytes of the status line and headers (no body), with `Content-Length` of the real body.
    pub(crate) fn head_bytes(&self) -> Vec<u8> {
        let mut out = format!("HTTP/1.1 {} {}\r\n", self.status, reason(self.status));
        for (name, value) in &self.headers {
            // A value built from the peer's text must not split the head.
            let clean: String = value.chars().filter(|c| *c != '\r' && *c != '\n').collect();
            out.push_str(&format!("{name}: {clean}\r\n"));
        }
        out.push_str(&format!("Content-Length: {}\r\n", self.body.len()));
        out.push_str("Cache-Control: no-store\r\nConnection: close\r\n\r\n");
        out.into_bytes()
    }

    /// The whole response.
    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.head_bytes();
        out.extend_from_slice(&self.body);
        out
    }
}

/// The reason phrase of the statuses the fake sends.
fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        301 => "Moved Permanently",
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Content Too Large",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn parse(raw: &[u8]) -> Result<Request, HttpError> {
        let mut cursor = raw;
        read_request(&mut cursor).await
    }

    #[tokio::test]
    async fn parses_a_post_with_a_body() {
        let raw = b"POST /token?x=1 HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 5\r\n\r\nhello";
        let req = parse(raw).await.expect("parses");
        assert_eq!(req.method, "POST");
        assert_eq!(req.path, "/token");
        assert_eq!(req.query, "x=1");
        assert_eq!(req.body, b"hello");
        assert_eq!(req.header("host"), Some("127.0.0.1"));
    }

    #[tokio::test]
    async fn refuses_garbage_without_panicking() {
        for raw in [
            &b""[..],
            b"\xff\xfe\x00garbage\r\n\r\n",
            b"GET\r\n\r\n",
            b"GET / HTTP/1.1 extra\r\n\r\n",
            b"GET nope HTTP/1.1\r\n\r\n",
            b"GET / HTTP/1.1\r\nno colon\r\n\r\n",
            b"GET / HTTP/1.1\r\nContent-Length: abc\r\n\r\n",
            b"POST / HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n",
            b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
            b"POST / HTTP/1.1\r\nContent-Length: 10\r\n\r\nshort",
        ] {
            assert!(parse(raw).await.is_err(), "{raw:?}");
        }
    }

    #[tokio::test]
    async fn caps_the_head() {
        let mut raw = b"GET / HTTP/1.1\r\nX: ".to_vec();
        raw.extend(std::iter::repeat_n(b'a', MAX_HEAD_BYTES + 100));
        assert_eq!(parse(&raw).await.err(), Some(HttpError::TooLarge));
    }

    #[tokio::test]
    async fn caps_the_header_count() {
        let mut raw = String::from("GET / HTTP/1.1\r\n");
        for i in 0..=MAX_HEADERS {
            raw.push_str(&format!("H{i}: v\r\n"));
        }
        raw.push_str("\r\n");
        assert_eq!(parse(raw.as_bytes()).await.err(), Some(HttpError::TooLarge));
    }

    #[test]
    fn response_head_cannot_be_split_by_a_value() {
        let r = Response::redirect(302, "http://x/\r\nSet-Cookie: a=b");
        let head = String::from_utf8(r.head_bytes()).unwrap_or_default();
        assert!(!head.contains("\r\nSet-Cookie"));
        assert!(head.starts_with("HTTP/1.1 302 Found\r\n"));
        assert!(head.contains("Content-Length: 0\r\n"));
        assert!(head.contains("Connection: close"));
    }
}
