//! A small, independent reader of `BODYSTRUCTURE` values, written from spec 06 (sections 6.4 and 8.4, decisions D7,
//! D8 and D9) and sharing no code with the generator, the fake or any WhosMailing crate. It is the test oracle of the
//! recipes: whatever it reads from the wire text must equal the ground truth the generator wrote next to it.
//!
//! It enforces the bounds of section 6.4 (structure 128 KiB outside literals, depth 16, 1,024 nodes, 20 digits per
//! number, 16 KiB of envelope, a media type of 32 and a subtype of 63 characters) so that "unreadable" has the
//! same meaning here as in the engine. Tests may panic freely.
#![allow(dead_code)]

use whosmailing_fake_imap::{ExpectedKind, ExpectedPart};

/// Why a structure is unreadable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreadable {
    TooLong,
    TooDeep,
    TooManyParts,
    Grammar,
}

const MAX_OUTSIDE: usize = 128 * 1024;
const MAX_DEPTH: usize = 16;
const MAX_NODES: usize = 1024;
const MAX_DIGITS: usize = 20;
const MAX_ENVELOPE: usize = 16 * 1024;
const MAX_TYPE: usize = 32;
const MAX_SUBTYPE: usize = 63;
const MAX_PARAMS: usize = 32;
const MAX_NAME: usize = 1024;

#[derive(Clone, Debug)]
enum V {
    Nil,
    Num(u64),
    Str(Vec<u8>),
    /// Items and the bytes of the list outside literals.
    List(Vec<V>, usize),
}

struct Parser<'a> {
    b: &'a [u8],
    pos: usize,
    outside: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.pos).copied()
    }

    fn skip_spaces(&mut self) {
        while self.peek() == Some(b' ') {
            self.pos += 1;
            self.outside += 1;
        }
    }

    fn value(&mut self, depth: usize) -> Result<V, Unreadable> {
        self.skip_spaces();
        if self.outside > MAX_OUTSIDE {
            return Err(Unreadable::TooLong);
        }
        match self.peek() {
            Some(b'(') => {
                if depth >= MAX_DEPTH {
                    return Err(Unreadable::TooDeep);
                }
                let start = self.outside;
                self.pos += 1;
                self.outside += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_spaces();
                    match self.peek() {
                        Some(b')') => {
                            self.pos += 1;
                            self.outside += 1;
                            break;
                        }
                        None => return Err(Unreadable::Grammar),
                        _ => items.push(self.value(depth + 1)?),
                    }
                }
                Ok(V::List(items, self.outside - start))
            }
            Some(b'"') => {
                self.pos += 1;
                self.outside += 1;
                let mut out = Vec::new();
                loop {
                    let c = self.peek().ok_or(Unreadable::Grammar)?;
                    self.pos += 1;
                    self.outside += 1;
                    match c {
                        b'"' => return Ok(V::Str(out)),
                        b'\\' => {
                            let e = self.peek().ok_or(Unreadable::Grammar)?;
                            self.pos += 1;
                            self.outside += 1;
                            out.push(e);
                        }
                        b'\r' | b'\n' | 0 => return Err(Unreadable::Grammar),
                        c => out.push(c),
                    }
                }
            }
            Some(b'{') => {
                let end = self.b[self.pos..]
                    .iter()
                    .position(|c| *c == b'}')
                    .ok_or(Unreadable::Grammar)?;
                let digits = &self.b[self.pos + 1..self.pos + end];
                if digits.is_empty() || digits.len() > 18 || !digits.iter().all(u8::is_ascii_digit)
                {
                    return Err(Unreadable::Grammar);
                }
                let n: usize = std::str::from_utf8(digits)
                    .map_err(|_| Unreadable::Grammar)?
                    .parse()
                    .map_err(|_| Unreadable::Grammar)?;
                let data = self.pos + end + 1;
                if self.b.get(data..data + 2) != Some(b"\r\n") {
                    return Err(Unreadable::Grammar);
                }
                let start = data + 2;
                let bytes = self
                    .b
                    .get(start..start.checked_add(n).ok_or(Unreadable::Grammar)?)
                    .ok_or(Unreadable::Grammar)?;
                self.outside += end + 3;
                self.pos = start + n;
                Ok(V::Str(bytes.to_vec()))
            }
            Some(c) if c.is_ascii_digit() => {
                let start = self.pos;
                while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    self.pos += 1;
                }
                let digits = &self.b[start..self.pos];
                self.outside += digits.len();
                if digits.len() > MAX_DIGITS {
                    return Err(Unreadable::Grammar);
                }
                let mut n: u64 = 0;
                for d in digits {
                    n = n.saturating_mul(10).saturating_add(u64::from(d - b'0'));
                }
                Ok(V::Num(n))
            }
            Some(b'N' | b'n') => {
                let word = self
                    .b
                    .get(self.pos..self.pos + 3)
                    .ok_or(Unreadable::Grammar)?;
                let after = self.b.get(self.pos + 3).copied();
                if !word.eq_ignore_ascii_case(b"nil") || !matches!(after, None | Some(b' ' | b')'))
                {
                    return Err(Unreadable::Grammar);
                }
                self.pos += 3;
                self.outside += 3;
                Ok(V::Nil)
            }
            _ => Err(Unreadable::Grammar),
        }
    }
}

/// The facts of one leaf.
#[derive(Clone, Debug)]
struct Leaf {
    media: String,
    disposition: Disp,
    has_filename: bool,
    ext: String,
    has_cid: bool,
    in_related: bool,
    encoding: String,
    octets: u32,
    owner: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Disp {
    None,
    Attachment,
    Inline,
    Other,
}

struct Walk {
    nodes: usize,
    leaves: Vec<Leaf>,
}

fn lower(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_ascii_lowercase()
}

fn string(items: &[V], i: usize) -> Result<&[u8], Unreadable> {
    match items.get(i) {
        Some(V::Str(s)) => Ok(s),
        _ => Err(Unreadable::Grammar),
    }
}

fn number(items: &[V], i: usize) -> Result<u64, Unreadable> {
    match items.get(i) {
        Some(V::Num(n)) => Ok(*n),
        _ => Err(Unreadable::Grammar),
    }
}

/// `NIL` or a list (a parameter list, a disposition), anything else is a grammar error; missing is too.
fn nil_or_list(items: &[V], i: usize) -> Result<Option<&[V]>, Unreadable> {
    match items.get(i) {
        Some(V::Nil) => Ok(None),
        Some(V::List(inner, _)) => Ok(Some(inner)),
        _ => Err(Unreadable::Grammar),
    }
}

/// An optional field: absent, `NIL` or a list is fine (extension data may stop anywhere).
fn optional_list(items: &[V], i: usize) -> Result<Option<&[V]>, Unreadable> {
    match items.get(i) {
        None | Some(V::Nil) => Ok(None),
        Some(V::List(inner, _)) => Ok(Some(inner)),
        Some(_) => Err(Unreadable::Grammar),
    }
}

fn params(list: Option<&[V]>) -> Result<Vec<(String, Vec<u8>)>, Unreadable> {
    let Some(items) = list else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for pair in items.chunks(2).take(MAX_PARAMS) {
        let [V::Str(name), value] = pair else {
            return Err(Unreadable::Grammar);
        };
        match value {
            V::Str(v) => out.push((lower(name), v.clone())),
            _ => return Err(Unreadable::Grammar),
        }
    }
    Ok(out)
}

fn percent_decode(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.len() {
        if text[i] == b'%' && i + 2 < text.len() {
            let hex = std::str::from_utf8(&text[i + 1..i + 3]).unwrap_or("");
            if let Ok(b) = u8::from_str_radix(hex, 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(text[i]);
        i += 1;
    }
    out
}

/// RFC 2047 encoded words in a value (B and Q, charset ignored).
fn decode_words(value: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(value).into_owned();
    let Some(body) = text.strip_prefix("=?").and_then(|t| t.strip_suffix("?=")) else {
        return value.to_vec();
    };
    let mut parts = body.splitn(3, '?');
    let (_charset, encoding, data) = (parts.next(), parts.next(), parts.next());
    match (encoding, data) {
        (Some(e), Some(d)) if e.eq_ignore_ascii_case("B") => {
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD
                .decode(d)
                .unwrap_or_default()
        }
        (Some(e), Some(d)) if e.eq_ignore_ascii_case("Q") => {
            let bytes = d.as_bytes();
            let mut out = Vec::new();
            let mut i = 0;
            while i < bytes.len() {
                match bytes[i] {
                    b'_' => out.push(b' '),
                    b'=' if i + 2 < bytes.len() => {
                        let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                        out.push(u8::from_str_radix(hex, 16).unwrap_or(b'?'));
                        i += 2;
                    }
                    c => out.push(c),
                }
                i += 1;
            }
            out
        }
        _ => value.to_vec(),
    }
}

/// The decoded value of the parameter `key` (RFC 2231 extended and continued forms, then RFC 2047 words), `None`
/// when the parameter is absent. A value longer than the cap is present and empty.
fn parameter(list: &[(String, Vec<u8>)], key: &str) -> Option<Vec<u8>> {
    let present = list
        .iter()
        .any(|(n, _)| n == key || n.starts_with(&format!("{key}*")));
    if !present {
        return None;
    }
    let value = if let Some((_, v)) = list.iter().find(|(n, _)| *n == format!("{key}*")) {
        let rest = v.splitn(3, |c| *c == b'\'').nth(2).unwrap_or(v);
        percent_decode(rest)
    } else if list.iter().any(|(n, _)| n.starts_with(&format!("{key}*0"))) {
        let mut joined = Vec::new();
        for index in 0..8 {
            let plain = format!("{key}*{index}");
            let encoded = format!("{key}*{index}*");
            if let Some((_, v)) = list.iter().find(|(n, _)| *n == encoded) {
                let rest = if index == 0 {
                    v.splitn(3, |c| *c == b'\'').nth(2).unwrap_or(v)
                } else {
                    v
                };
                joined.extend(percent_decode(rest));
            } else if let Some((_, v)) = list.iter().find(|(n, _)| *n == plain) {
                joined.extend(v);
            } else {
                break;
            }
        }
        joined
    } else if let Some((_, v)) = list.iter().find(|(n, _)| n == key) {
        decode_words(v)
    } else {
        Vec::new()
    };
    Some(if value.len() > MAX_NAME {
        Vec::new()
    } else {
        value
    })
}

/// The lower-case extension of a name: the ASCII text after the last dot, at most eight alphanumerics.
fn extension(name: &[u8]) -> String {
    let text = String::from_utf8_lossy(name);
    let Some((_, ext)) = text.rsplit_once('.') else {
        return String::new();
    };
    let ext = ext.trim();
    if ext.len() <= 8 && !ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        ext.to_ascii_lowercase()
    } else {
        String::new()
    }
}

impl Walk {
    fn node(&mut self, v: &V, in_related: bool, owner: Option<usize>) -> Result<(), Unreadable> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(Unreadable::TooManyParts);
        }
        let V::List(items, _) = v else {
            return Err(Unreadable::Grammar);
        };
        if matches!(items.first(), Some(V::List(..))) {
            let children = items
                .iter()
                .take_while(|i| matches!(i, V::List(..)))
                .count();
            let sub = lower(string(items, children)?);
            if sub.len() > MAX_SUBTYPE {
                return Err(Unreadable::TooLong);
            }
            // Extension data: parameters, disposition, language, location: must be lists or NIL when present.
            optional_list(items, children + 1)?;
            optional_list(items, children + 2)?;
            for child in items.iter().take(children) {
                self.node(child, sub == "related", owner)?;
            }
            return Ok(());
        }
        let media = lower(string(items, 0)?);
        let sub = lower(string(items, 1)?);
        if media.len() > MAX_TYPE || sub.len() > MAX_SUBTYPE {
            return Err(Unreadable::TooLong);
        }
        let content_params = params(nil_or_list(items, 2)?)?;
        let has_cid = match items.get(3) {
            Some(V::Str(_)) => true,
            Some(V::Nil) => false,
            _ => return Err(Unreadable::Grammar),
        };
        let encoding = lower(string(items, 5)?).to_ascii_uppercase();
        let octets = u32::try_from(number(items, 6)?).unwrap_or(u32::MAX);
        let disposition_at = if media == "message" && sub == "rfc822" {
            let envelope = match items.get(7) {
                Some(V::List(_, outside)) => *outside,
                _ => return Err(Unreadable::Grammar),
            };
            if envelope > MAX_ENVELOPE {
                return Err(Unreadable::Grammar);
            }
            number(items, 9)?;
            11
        } else if media == "text" {
            number(items, 7)?;
            9
        } else {
            8
        };
        let (kind, disposition_params) = match items.get(disposition_at) {
            None | Some(V::Nil) => (Disp::None, Vec::new()),
            Some(V::List(inner, _)) => {
                let kind = lower(string(inner, 0)?);
                let disp = match kind.as_str() {
                    "attachment" => Disp::Attachment,
                    "inline" => Disp::Inline,
                    _ => Disp::Other,
                };
                (disp, params(nil_or_list(inner, 1)?)?)
            }
            Some(_) => return Err(Unreadable::Grammar),
        };
        let from_disposition = parameter(&disposition_params, "filename");
        let from_type = parameter(&content_params, "name");
        let name = from_disposition.clone().or(from_type.clone());
        let index = self.leaves.len();
        self.leaves.push(Leaf {
            media: format!("{media}/{sub}"),
            disposition: kind,
            has_filename: name.is_some(),
            ext: name.as_deref().map(extension).unwrap_or_default(),
            has_cid,
            in_related,
            encoding,
            octets,
            owner,
        });
        if media == "message" && sub == "rfc822" {
            // The wrapper's body: nested parts belong to it.
            let Some(inner) = items.get(8) else {
                return Err(Unreadable::Grammar);
            };
            self.node(inner, false, Some(index))?;
        }
        Ok(())
    }
}

const EXCLUDED: [&str; 7] = [
    "application/pgp-signature",
    "application/pkcs7-signature",
    "application/x-pkcs7-signature",
    "message/delivery-status",
    "message/disposition-notification",
    "message/feedback-report",
    "text/rfc822-headers",
];

fn is_attachment(leaves: &[Leaf], i: usize, depth: usize) -> bool {
    let Some(leaf) = leaves.get(i) else {
        return false;
    };
    if EXCLUDED.contains(&leaf.media.as_str()) {
        return false;
    }
    if let Some(owner) = leaf.owner
        && depth < MAX_DEPTH
        && is_attachment(leaves, owner, depth + 1)
    {
        return false;
    }
    if leaf.disposition == Disp::Attachment {
        return true;
    }
    if leaf.has_cid && leaf.in_related {
        return false;
    }
    leaf.has_filename
        && (leaf.disposition == Disp::Inline
            || (leaf.disposition == Disp::None
                && leaf.media != "text/plain"
                && leaf.media != "text/html"))
}

const GENERIC: [&str; 7] = [
    "application/octet-stream",
    "binary/octet-stream",
    "application/x-download",
    "application/download",
    "application/force-download",
    "application/unknown",
    "application/x-unknown",
];
const PDF_TYPES: [&str; 6] = [
    "application/pdf",
    "application/x-pdf",
    "application/acrobat",
    "applications/vnd.pdf",
    "text/pdf",
    "text/x-pdf",
];
const ARCHIVE_TYPES: [&str; 16] = [
    "application/zip",
    "application/x-zip",
    "application/x-zip-compressed",
    "application/x-7z-compressed",
    "application/x-rar-compressed",
    "application/vnd.rar",
    "application/gzip",
    "application/x-gzip",
    "application/x-gtar",
    "application/x-tar",
    "application/x-tar-gz",
    "application/x-bzip",
    "application/x-bzip2",
    "application/x-xz",
    "application/x-compressed",
    "application/zstd",
];

fn classify(media: &str, ext: &str) -> ExpectedKind {
    let by_type = if PDF_TYPES.contains(&media) {
        Some(ExpectedKind::Pdf)
    } else if media.starts_with("image/") {
        Some(ExpectedKind::Image)
    } else if ARCHIVE_TYPES.contains(&media) {
        Some(ExpectedKind::Archive)
    } else if GENERIC.contains(&media) || media.is_empty() {
        None
    } else {
        Some(ExpectedKind::Other)
    };
    by_type.unwrap_or(match ext {
        "pdf" => ExpectedKind::Pdf,
        "png" | "jpg" | "jpeg" | "jpe" | "gif" | "webp" | "heic" | "heif" | "bmp" | "tif"
        | "tiff" | "svg" | "avif" | "ico" => ExpectedKind::Image,
        "zip" | "7z" | "rar" | "gz" | "tgz" | "tar" | "bz2" | "tbz2" | "xz" | "txz" | "zst" => {
            ExpectedKind::Archive
        }
        _ => ExpectedKind::Other,
    })
}

fn decoded(octets: u32, encoding: &str) -> u32 {
    let o = u64::from(octets);
    u32::try_from(match encoding {
        "BASE64" => o * 57 / 78,
        "UUENCODE" => o * 45 / 62,
        _ => o,
    })
    .unwrap_or(u32::MAX)
}

/// Reads the value of a `BODYSTRUCTURE` (what follows `BODYSTRUCTURE ` up to the next item) and returns the parts
/// it counts as attachments, in order. Errors: the bound or grammar rule it breaks.
pub fn read(structure: &[u8]) -> Result<Vec<ExpectedPart>, Unreadable> {
    let mut parser = Parser {
        b: structure,
        pos: 0,
        outside: 0,
    };
    let value = parser.value(0)?;
    parser.skip_spaces();
    if parser.pos != structure.len() {
        return Err(Unreadable::Grammar);
    }
    let mut walk = Walk {
        nodes: 0,
        leaves: Vec::new(),
    };
    walk.node(&value, false, None)?;
    Ok((0..walk.leaves.len())
        .filter(|i| is_attachment(&walk.leaves, *i, 0))
        .filter_map(|i| walk.leaves.get(i))
        .map(|leaf| ExpectedPart {
            kind: classify(&leaf.media, &leaf.ext),
            decoded_bytes: decoded(leaf.octets, &leaf.encoding),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(text: &str) -> Result<Vec<ExpectedPart>, Unreadable> {
        read(text.as_bytes())
    }

    #[test]
    fn reads_the_example_of_the_spec() {
        let text = "((\"TEXT\" \"PLAIN\" (\"CHARSET\" \"UTF-8\") NIL NIL \"7BIT\" 120 4 NIL NIL NIL NIL)(\"APPLICATION\" \"PDF\" (\"NAME\" \"facture.pdf\") NIL NIL \"BASE64\" 91234 NIL (\"ATTACHMENT\" (\"FILENAME\" \"facture.pdf\")) NIL NIL) \"MIXED\" (\"BOUNDARY\" \"y\") NIL NIL NIL)";
        assert_eq!(
            one(text).expect("readable"),
            vec![ExpectedPart {
                kind: ExpectedKind::Pdf,
                decoded_bytes: 91_234 * 57 / 78
            }]
        );
    }

    #[test]
    fn a_nameless_pdf_counts_for_nothing_and_a_named_octet_stream_goes_by_extension() {
        let bare = "(\"APPLICATION\" \"PDF\" NIL NIL NIL \"BASE64\" 100 NIL NIL NIL NIL)";
        assert_eq!(one(bare).expect("readable"), vec![]);
        let named = "(\"application\" \"octet-stream\" (\"name\" \"=?UTF-8?B?ZmFjdHVyZS5wZGY=?=\") NIL NIL \"base64\" 78 NIL NIL NIL NIL)";
        assert_eq!(
            one(named).expect("readable"),
            vec![ExpectedPart {
                kind: ExpectedKind::Pdf,
                decoded_bytes: 57
            }]
        );
    }

    #[test]
    fn the_bounds_make_a_structure_unreadable() {
        assert_eq!(one("NIL"), Err(Unreadable::Grammar));
        assert_eq!(one("(((((((((((((((((("), Err(Unreadable::TooDeep));
        assert_eq!(
            one("((\"A\" \"B\" NIL NIL NIL \"7BIT\" 999999999999999999999)"),
            Err(Unreadable::Grammar)
        );
        let long = format!("(\"{}\" \"B\" NIL NIL NIL \"7BIT\" 1)", "A".repeat(40));
        assert_eq!(one(&long), Err(Unreadable::TooLong));
        assert_eq!(
            one("(\"A\" \"B\" NIL NIL NIL \"7BIT\" 99999999999999999999)"),
            Ok(vec![]),
            "20 digits saturate and the part has nothing to count"
        );
    }
}
