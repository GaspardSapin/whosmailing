//! Helpers of the step-6 suites: a raw `(UID BODYSTRUCTURE)` client that reassembles responses with their
//! literals, and the fakes the suites share.

use whosmailing_fake_imap::{FakeAccount, FakeConfig, FakeGmail, MessageLayout, MessageMix};

use crate::common::{ALL_MAIL, ME, Raw};

/// The one structure command line (after the tag).
pub fn structure_line(set: &str) -> String {
    format!("UID FETCH {set} (UID BODYSTRUCTURE)")
}

/// One `* n FETCH (...)` response, literals included, without the final CRLF.
#[derive(Clone, Debug)]
pub struct Response {
    pub bytes: Vec<u8>,
}

impl Response {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }

    /// The sequence number after `* `.
    pub fn seq(&self) -> Option<u32> {
        let rest = self.bytes.strip_prefix(b"* ")?;
        let end = rest.iter().position(|b| *b == b' ')?;
        std::str::from_utf8(rest.get(..end)?).ok()?.parse().ok()
    }

    /// The number after `(UID `, `None` for a response without a `UID` item.
    pub fn uid(&self) -> Option<u32> {
        let at = find(&self.bytes, b"(UID ")? + 5;
        let rest = self.bytes.get(at..)?;
        let end = rest.iter().position(|b| !b.is_ascii_digit())?;
        std::str::from_utf8(rest.get(..end)?).ok()?.parse().ok()
    }

    /// What follows `BODYSTRUCTURE ` up to the end of the item: the response without its closing parenthesis
    /// and without a trailing ` MODSEQ (n)`.
    pub fn value(&self) -> Option<Vec<u8>> {
        let marker = b"BODYSTRUCTURE ";
        let at = find(&self.bytes, marker)? + marker.len();
        let mut rest = self.bytes.get(at..)?.strip_suffix(b")")?.to_vec();
        if let Some(modseq) = rfind(&rest, b" MODSEQ (") {
            let tail = rest.get(modseq + 9..)?;
            if tail.ends_with(b")") && tail[..tail.len() - 1].iter().all(u8::is_ascii_digit) {
                rest.truncate(modseq);
            }
        }
        Some(rest)
    }

    /// Whether the response carries ` MODSEQ (`.
    pub fn has_modseq(&self) -> bool {
        find(&self.bytes, b" MODSEQ (").is_some()
    }
}

pub fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

pub fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

/// The length announced by a literal marker that ends the bytes, `{n}`.
fn trailing_literal(bytes: &[u8]) -> Option<usize> {
    let inner = bytes.strip_suffix(b"}")?;
    let open = inner.iter().rposition(|b| *b == b'{')?;
    let digits = inner.get(open + 1..)?;
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

/// Reads one response whose first line was already read, following its literals.
pub async fn complete(raw: &mut Raw, first: String) -> Response {
    let mut bytes = first.into_bytes();
    while let Some(n) = trailing_literal(&bytes) {
        bytes.extend_from_slice(b"\r\n");
        bytes.extend(raw.read_exact(n).await);
        let next = raw.line().await;
        bytes.extend_from_slice(next.as_bytes());
    }
    Response { bytes }
}

/// Sends `tag UID FETCH <set> (UID BODYSTRUCTURE)` and reads every response up to the tagged line.
pub async fn fetch_structures(raw: &mut Raw, tag: &str, set: &str) -> (Vec<Response>, String) {
    raw.send(&format!("{tag} {}", structure_line(set))).await;
    read_structures(raw, tag).await
}

/// Reads responses up to the tagged line of `tag`.
pub async fn read_structures(raw: &mut Raw, tag: &str) -> (Vec<Response>, String) {
    let mut found = Vec::new();
    loop {
        let line = raw.line().await;
        if line.starts_with(&format!("{tag} ")) {
            return (found, line);
        }
        found.push(complete(raw, line).await);
    }
}

/// The layout of the suites: sparse UIDs, the default mix, no hostile header.
pub fn layout(exists: u32, uid_next: u32) -> MessageLayout {
    MessageLayout::new(exists, uid_next)
        .seed(7)
        .mix(MessageMix {
            hostile_percent: 0,
            ..MessageMix::default()
        })
}

/// A fake whose All Mail holds `layout`.
pub async fn fake_with(layout: MessageLayout) -> FakeGmail {
    FakeGmail::start(FakeConfig::default().account(FakeAccount::new(ME).with_scan_layout(layout)))
        .await
        .expect("fake starts")
}

/// The ground truth of every message of the fake, by UID.
pub fn truth(fake: &FakeGmail) -> Vec<whosmailing_fake_imap::GeneratedMessage> {
    fake.messages(ALL_MAIL)
}
