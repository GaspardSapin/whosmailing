//! RFC 2231 and RFC 2047 decoding of a file name into a 1 KiB buffer, only to obtain its extension
//! (spec `docs/specs/06-attachments.md` decision D19, invariant I26).
//!
//! The name itself is never kept (invariant I28): the output is at most 8 lower-case ASCII alphanumerics, or
//! nothing, and a flag that says a non-empty name parameter existed. [`NameAsm`] is fed the parameters of one
//! list (`name` of the content type, `filename` of the disposition) in arrival order:
//!
//! * a plain value (`name="..."`) is decoded for RFC 2047 words (`=?charset?B?...?=`, `=?charset?Q?...?=`, the
//!   charset ignored, whitespace between two adjacent words dropped);
//! * an extended value (`name*=utf-8''..`) or continuations (`name*0*=`, `name*1=`, at most 8 segments, in order)
//!   are percent-decoded into the buffer; out of order, more than 8 segments or more than 1 KiB assembled: the
//!   name counts as present with an empty extension;
//! * an extended value wins over a plain one, whatever the order.
//!
//! Nothing here allocates, indexes or panics.

use super::InlineStr;

/// Size of the buffer a name is decoded into, and the longest parameter value that is examined.
pub(crate) const NAME_BUFFER_BYTES: usize = 1024;
/// Most RFC 2231 segments of one name.
const MAX_SEGMENTS: usize = 8;
/// Longest extension kept.
const MAX_EXT_BYTES: usize = 8;
/// Longest charset name of an RFC 2047 word.
const MAX_CHARSET_BYTES: usize = 64;

/// Longest RFC 2047 encoded word, delimiters included (RFC 2047 section 2); a longer one is copied literally.
const MAX_ENCODED_WORD_BYTES: usize = 75;

/// What the name parameters of one list say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NameFacts {
    /// A non-empty parameter of that name exists.
    pub(crate) present: bool,
    /// Its extension: at most 8 lower-case ASCII alphanumerics, or empty.
    pub(crate) ext: InlineStr<8>,
}

/// A parameter value as the structure walk saw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Value<'a> {
    /// `NIL`.
    Nil,
    /// The bytes of a quoted string or a literal, at most [`NAME_BUFFER_BYTES`].
    Text(&'a [u8]),
    /// A value over the bound: it exists but is not examined.
    Oversized,
}

/// What kind of parameter a name is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// `name`.
    Plain,
    /// `name*` (index 0, encoded), `name*N` (plain segment) or `name*N*` (encoded segment).
    Segment { index: usize, encoded: bool },
}

/// Collects the name parameters of one list. Create one per list, feed every pair, then [`NameAsm::finish`].
pub(crate) struct NameAsm<'b> {
    buf: &'b mut [u8],
    /// The base name to look for, lower case (`name` or `filename`).
    base: &'static [u8],
    present: bool,
    plain_ext: Option<InlineStr<8>>,
    star_started: bool,
    star_len: usize,
    star_next: usize,
    broken: bool,
}

impl<'b> NameAsm<'b> {
    /// A collector for the parameter `base` (lower case), using `buf` (at least [`NAME_BUFFER_BYTES`] bytes
    /// for full decoding; a shorter buffer only makes long names count as present with an empty extension).
    pub(crate) fn new(base: &'static [u8], buf: &'b mut [u8]) -> NameAsm<'b> {
        NameAsm {
            buf,
            base,
            present: false,
            plain_ext: None,
            star_started: false,
            star_len: 0,
            star_next: 0,
            broken: false,
        }
    }

    /// Reads one `name value` pair of the list; pairs of another name are ignored.
    pub(crate) fn feed(&mut self, name: &[u8], value: Value<'_>) {
        let Some(kind) = self.classify(name) else {
            return;
        };
        let text = match value {
            Value::Nil => return,
            Value::Text([]) => return,
            Value::Text(text) => text,
            Value::Oversized => {
                self.present = true;
                match kind {
                    Kind::Plain => {
                        if !self.star_started {
                            self.plain_ext = Some(InlineStr::new());
                        }
                    }
                    Kind::Segment { .. } => {
                        self.star_started = true;
                        self.broken = true;
                    }
                }
                return;
            }
        };
        self.present = true;
        match kind {
            Kind::Plain => {
                // An extended value wins; the buffer is free only while none has started.
                if !self.star_started {
                    let ext = decode_words(text, self.buf)
                        .and_then(|len| self.buf.get(..len))
                        .map_or_else(InlineStr::new, ext_of);
                    self.plain_ext = Some(ext);
                }
            }
            Kind::Segment { index, encoded } => self.segment(index, encoded, text),
        }
    }

    /// What the list said.
    pub(crate) fn finish(&self) -> NameFacts {
        let ext = if !self.present {
            InlineStr::new()
        } else if self.star_started {
            if self.broken {
                InlineStr::new()
            } else {
                self.buf
                    .get(..self.star_len)
                    .map_or_else(InlineStr::new, ext_of)
            }
        } else {
            self.plain_ext.unwrap_or_default()
        };
        NameFacts {
            present: self.present,
            ext,
        }
    }

    /// `name`, `name*`, `name*N`, `name*N*` for this collector's base name; `None` for anything else.
    fn classify(&self, name: &[u8]) -> Option<Kind> {
        let star = name.iter().position(|&b| b == b'*').unwrap_or(name.len());
        let (base, suffix) = (name.get(..star)?, name.get(star..)?);
        if !base.eq_ignore_ascii_case(self.base) {
            return None;
        }
        let Some(after) = suffix.strip_prefix(b"*") else {
            return suffix.is_empty().then_some(Kind::Plain);
        };
        if after.is_empty() {
            return Some(Kind::Segment {
                index: 0,
                encoded: true,
            });
        }
        let (digits, encoded) = match after.strip_suffix(b"*") {
            Some(digits) => (digits, true),
            None => (after, false),
        };
        if digits.is_empty() || digits.len() > 3 || !digits.iter().all(u8::is_ascii_digit) {
            return None;
        }
        let index = digits
            .iter()
            .fold(0_usize, |n, &b| n * 10 + usize::from(b - b'0'));
        Some(Kind::Segment { index, encoded })
    }

    /// Appends one RFC 2231 segment to the assembled name.
    fn segment(&mut self, index: usize, encoded: bool, text: &[u8]) {
        self.star_started = true;
        if self.broken {
            return;
        }
        if index != self.star_next || index >= MAX_SEGMENTS {
            self.broken = true;
            return;
        }
        self.star_next += 1;
        let mut text = text;
        if index == 0 && encoded {
            text = strip_charset_prefix(text);
        }
        let appended = if encoded {
            percent_decode_into(text, self.buf, self.star_len)
        } else {
            copy_into(text, self.buf, self.star_len)
        };
        match appended {
            Some(len) => self.star_len = len,
            None => self.broken = true,
        }
    }
}

/// `charset'language'rest` to `rest`; text without two quotes is returned whole.
fn strip_charset_prefix(text: &[u8]) -> &[u8] {
    let Some(first) = text.iter().position(|&b| b == b'\'') else {
        return text;
    };
    let after_first = text.get(first + 1..).unwrap_or_default();
    match after_first.iter().position(|&b| b == b'\'') {
        Some(second) => after_first.get(second + 1..).unwrap_or_default(),
        None => text,
    }
}

/// The extension of a decoded name: the ASCII text after the last `.`, whitespace trimmed, at most 8
/// alphanumerics, lower case; empty otherwise.
pub(crate) fn ext_of(name: &[u8]) -> InlineStr<8> {
    let name = name.trim_ascii();
    let Some(dot) = name.iter().rposition(|&b| b == b'.') else {
        return InlineStr::new();
    };
    let ext = name.get(dot + 1..).unwrap_or_default().trim_ascii();
    if ext.is_empty() || ext.len() > MAX_EXT_BYTES || !ext.iter().all(u8::is_ascii_alphanumeric) {
        return InlineStr::new();
    }
    InlineStr::from_lower_parts(&[ext]).unwrap_or_default()
}

/// Copies `text` to `out` at `at`. Output: the new length, `None` when it does not fit.
fn copy_into(text: &[u8], out: &mut [u8], at: usize) -> Option<usize> {
    let end = at.checked_add(text.len())?;
    out.get_mut(at..end)?.copy_from_slice(text);
    Some(end)
}

/// Percent-decodes `text` into `out` at `at` (`%XX`; a `%` not followed by two hex digits is copied).
fn percent_decode_into(text: &[u8], out: &mut [u8], at: usize) -> Option<usize> {
    let mut len = at;
    let mut i = 0;
    while let Some(&b) = text.get(i) {
        let decoded = match (b, text.get(i + 1), text.get(i + 2)) {
            (b'%', Some(&h), Some(&l)) => hex(h).zip(hex(l)).map(|(h, l)| (h << 4) | l),
            _ => None,
        };
        *out.get_mut(len)? = decoded.unwrap_or(b);
        len += 1;
        i += if decoded.is_some() { 3 } else { 1 };
    }
    Some(len)
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Decodes the RFC 2047 words of `input` into `out`, copying everything else. Output: the length written,
/// `None` when `out` is too small (it cannot be when it is as long as `input`).
fn decode_words(input: &[u8], out: &mut [u8]) -> Option<usize> {
    decode_words_with(input, out, MAX_ENCODED_WORD_BYTES)
}

/// [`decode_words`] with an explicit longest word (the tests compare against an effectively unbounded search).
fn decode_words_with(input: &[u8], out: &mut [u8], max_word: usize) -> Option<usize> {
    let mut len = 0_usize;
    let mut i = 0_usize;
    // Output length right after the last decoded word, while only whitespace was copied since.
    let mut after_word: Option<usize> = None;
    while let Some(&b) = input.get(i) {
        if b == b'='
            && input.get(i + 1) == Some(&b'?')
            && let Some((consumed, written)) =
                decode_word(input.get(i..)?, out, after_word.unwrap_or(len), max_word)
        {
            let start = after_word.unwrap_or(len);
            len = start + written;
            after_word = Some(len);
            i += consumed;
            continue;
        }
        *out.get_mut(len)? = b;
        len += 1;
        i += 1;
        if !b.is_ascii_whitespace() {
            after_word = None;
        }
    }
    Some(len)
}

/// Decodes one word at the start of `s` (`=?charset?B|Q?text?=`) into `out` at `at`. Output: the bytes of `s`
/// consumed and the bytes written; `None` when the word is not well formed.
fn decode_word(s: &[u8], out: &mut [u8], at: usize, max_word: usize) -> Option<(usize, usize)> {
    let rest = s.strip_prefix(b"=?")?;
    // The charset search is bounded too: a longer charset is refused anyway.
    let charset_scan = rest.get(..MAX_CHARSET_BYTES + 1).unwrap_or(rest);
    let charset_len = charset_scan.iter().position(|&b| b == b'?')?;
    let charset = rest.get(..charset_len)?;
    if charset.is_empty()
        || charset.len() > MAX_CHARSET_BYTES
        || !charset.iter().all(|&b| b.is_ascii_graphic())
    {
        return None;
    }
    let after = rest.get(charset_len + 1..)?;
    let (&encoding, after) = after.split_first()?;
    let text = after.strip_prefix(b"?")?;
    // RFC 2047 section 2: a whole encoded word is at most 75 bytes, so the terminator lies within a bounded
    // window. Without the bound every unterminated `=?` scanned to the end of the value (quadratic).
    let overhead = 2 + charset_len + 1 + 1 + 1 + 2;
    let max_text = max_word.saturating_sub(overhead);
    let window = text.get(..max_text.saturating_add(2)).unwrap_or(text);
    let text_len = window.windows(2).position(|w| w == b"?=")?;
    let payload = text.get(..text_len)?;
    if payload.iter().any(|&b| b == b' ' || !b.is_ascii_graphic()) {
        return None;
    }
    let consumed = 2 + charset_len + 1 + 1 + 1 + text_len + 2;
    let written = match encoding {
        b'B' | b'b' => base64_into(payload, out, at)?,
        b'Q' | b'q' => q_into(payload, out, at)?,
        _ => return None,
    };
    Some((consumed, written - at))
}

/// Base64 (padding optional) into `out` at `at`. Output: the new length.
fn base64_into(text: &[u8], out: &mut [u8], at: usize) -> Option<usize> {
    let mut len = at;
    let mut acc = 0_u32;
    let mut bits = 0_u32;
    for &c in text {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            *out.get_mut(len)? = u8::try_from((acc >> bits) & 0xFF).ok()?;
            len += 1;
            acc &= (1 << bits) - 1;
        }
    }
    Some(len)
}

/// The `Q` encoding (`_` is a space, `=XX` a byte) into `out` at `at`. Output: the new length.
fn q_into(text: &[u8], out: &mut [u8], at: usize) -> Option<usize> {
    let mut len = at;
    let mut i = 0;
    while let Some(&b) = text.get(i) {
        let (byte, step) = match b {
            b'_' => (b' ', 1),
            b'=' => {
                let h = hex(*text.get(i + 1)?)?;
                let l = hex(*text.get(i + 2)?)?;
                ((h << 4) | l, 3)
            }
            other => (other, 1),
        };
        *out.get_mut(len)? = byte;
        len += 1;
        i += step;
    }
    Some(len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn facts(base: &'static [u8], pairs: &[(&str, Value<'_>)]) -> NameFacts {
        let mut buf = [0_u8; NAME_BUFFER_BYTES];
        let mut asm = NameAsm::new(base, &mut buf);
        for (name, value) in pairs {
            asm.feed(name.as_bytes(), *value);
        }
        asm.finish()
    }

    fn text(s: &str) -> Value<'_> {
        Value::Text(s.as_bytes())
    }

    fn ext(f: NameFacts) -> String {
        f.ext.as_str().to_owned()
    }

    #[test]
    fn plain_names_give_their_extension() {
        for (name, expected) in [
            ("facture.pdf", "pdf"),
            ("Facture.PDF", "pdf"),
            ("a.tar.gz", "gz"),
            ("  spaced.Zip  ", "zip"),
            ("noext", ""),
            ("trailing.", ""),
            (".hidden", "hidden"),
            ("a.toolongext", ""),
            ("a.12345678", "12345678"),
            ("a.123456789", ""),
            ("a.p df", ""),
            ("caf\u{e9}.jpeg", "jpeg"),
            ("a.t\u{e9}", ""),
        ] {
            let f = facts(b"name", &[("NAME", text(name))]);
            assert!(f.present, "{name}");
            assert_eq!(ext(f), expected, "{name}");
        }
    }

    #[test]
    fn nil_empty_and_other_parameters_are_not_a_name() {
        for pairs in [
            vec![("name", Value::Nil)],
            vec![("name", text(""))],
            vec![("charset", text("utf-8"))],
            vec![("filename", text("a.pdf"))],
            vec![("names", text("a.pdf"))],
            vec![("name*x", text("a.pdf"))],
            vec![("name*", text(""))],
            vec![("name**", text("a.pdf"))],
            vec![("name*1234*", text("a.pdf"))],
        ] {
            assert_eq!(facts(b"name", &pairs), NameFacts::default(), "{pairs:?}");
        }
        assert!(facts(b"filename", &[("FileName", text("a.pdf"))]).present);
    }

    #[test]
    fn rfc_2047_words_are_decoded() {
        for (name, expected) in [
            ("=?UTF-8?B?ZmFjdHVyZS5wZGY=?=", "pdf"),
            ("=?utf-8?b?ZmFjdHVyZS5wZGY?=", "pdf"),
            ("=?UTF-8?Q?facture=2Epdf?=", "pdf"),
            ("=?UTF-8?Q?fa_ct.PNG?=", "png"),
            // Adjacent words: the whitespace between them is dropped.
            (
                "=?UTF-8?Q?fact?= =?UTF-8?Q?ure.p?=\r\n =?UTF-8?Q?df?=",
                "pdf",
            ),
            // A word then plain text.
            ("=?UTF-8?Q?facture?=.pdf", "pdf"),
            // The charset is ignored.
            ("=?ISO-8859-1?Q?caf=E9.gif?=", "gif"),
            ("=?x?Q?a.zip?=", "zip"),
            // Not words: copied literally.
            ("=?UTF-8?X?abc?=.pdf", "pdf"),
            ("=?UTF-8?B?!!!?=.pdf", "pdf"),
            ("=?UTF-8?Q?abc", ""),
            ("=?UTF-8?Q?a b?=.pdf", "pdf"),
            ("=? ?Q?abc?=.pdf", "pdf"),
            ("a=?b.pdf", "pdf"),
            ("=?", ""),
            ("=", ""),
        ] {
            let f = facts(b"name", &[("name", text(name))]);
            assert!(f.present, "{name:?}");
            assert_eq!(ext(f), expected, "{name:?}");
        }
    }

    #[test]
    fn rfc_2231_extended_values_and_continuations() {
        let cases: &[(&[(&str, &str)], &str)] = &[
            (&[("name*", "utf-8''fact%C3%A9.pdf")], "pdf"),
            (&[("name*", "utf-8'fr'a%2Ezip")], "zip"),
            (&[("name*", "no-quotes.png")], "png"),
            (
                &[
                    ("name*0*", "utf-8''fact"),
                    ("name*1*", "%C3%A9.p"),
                    ("name*2", "df"),
                ],
                "pdf",
            ),
            (&[("name*0", "fact"), ("name*1", "ure.JPG")], "jpg"),
            // Percent signs that are not escapes stay.
            (&[("name*", "utf-8''100%.pdf")], "pdf"),
            (&[("name*", "utf-8''a%2")], ""),
            // Out of order, repeated or missing first segment: present, empty extension.
            (&[("name*1", "x.pdf"), ("name*0", "y")], ""),
            (&[("name*0", "a.pdf"), ("name*0", "b.pdf")], ""),
            (&[("name*1", "a.pdf")], ""),
            // More than 8 segments.
            (
                &[
                    ("name*0", "a"),
                    ("name*1", "b"),
                    ("name*2", "c"),
                    ("name*3", "d"),
                    ("name*4", "e"),
                    ("name*5", "f"),
                    ("name*6", "g"),
                    ("name*7", "h"),
                    ("name*8", ".pdf"),
                ],
                "",
            ),
            // Eight segments are fine.
            (
                &[
                    ("name*0", "a"),
                    ("name*1", "b"),
                    ("name*2", "c"),
                    ("name*3", "d"),
                    ("name*4", "e"),
                    ("name*5", "f"),
                    ("name*6", "g"),
                    ("name*7", ".pdf"),
                ],
                "pdf",
            ),
            // The extended value wins over the plain one, in either order.
            (&[("name", "plain.doc"), ("name*", "utf-8''ext.pdf")], "pdf"),
            (&[("name*", "utf-8''ext.pdf"), ("name", "plain.doc")], "pdf"),
        ];
        for (pairs, expected) in cases {
            let pairs: Vec<(&str, Value<'_>)> = pairs.iter().map(|(n, v)| (*n, text(v))).collect();
            let f = facts(b"name", &pairs);
            assert!(f.present, "{pairs:?}");
            assert_eq!(ext(f), *expected, "{pairs:?}");
        }
    }

    #[test]
    fn an_assembled_name_over_one_kib_is_present_with_no_extension() {
        let long = "a".repeat(600);
        let f = facts(
            b"name",
            &[
                ("name*0", text(&long)),
                ("name*1", text(&long)),
                ("name*2", text(".pdf")),
            ],
        );
        assert!(f.present);
        assert_eq!(ext(f), "");
        let f = facts(b"name", &[("name", Value::Oversized)]);
        assert_eq!((f.present, ext(f)), (true, String::new()));
        let f = facts(
            b"name",
            &[("name*0", Value::Oversized), ("name*1", text("x.pdf"))],
        );
        assert_eq!((f.present, ext(f)), (true, String::new()));
        // A value of exactly 1 KiB is still decoded.
        let name = format!("{}.pdf", "a".repeat(NAME_BUFFER_BYTES - 4));
        let f = facts(b"name", &[("name", text(&name))]);
        assert_eq!(ext(f), "pdf");
    }

    #[test]
    fn a_short_buffer_degrades_without_panicking() {
        let mut buf = [0_u8; 4];
        let mut asm = NameAsm::new(b"name", &mut buf);
        asm.feed(b"name", text("longer-than-four.pdf"));
        assert_eq!(asm.finish().ext.as_str(), "");
        let mut buf = [0_u8; 4];
        let mut asm = NameAsm::new(b"name", &mut buf);
        asm.feed(b"name*", text("utf-8''longer-than-four.pdf"));
        let f = asm.finish();
        assert!(f.present);
        assert_eq!(f.ext.as_str(), "");
    }

    #[test]
    fn valid_words_of_at_most_75_bytes_decode_and_longer_ones_are_literal() {
        let mut out = [0_u8; 256];
        // Exactly 75 bytes: 2 + 5 + 1 + 1 + 1 + 63 + 2.
        let word = format!("=?utf-8?Q?{}?=", "a".repeat(63));
        assert_eq!(word.len(), MAX_ENCODED_WORD_BYTES);
        assert_eq!(decode_words(word.as_bytes(), &mut out), Some(63));
        let word = format!("=?utf-8?Q?{}?=", "a".repeat(64));
        assert_eq!(decode_words(word.as_bytes(), &mut out), Some(word.len()));
    }

    #[test]
    fn hostile_unterminated_words_cost_linear_work() {
        // `=?c?Q?x` repeated to 1 KiB: the unbounded search scans to the end of the value at every `=?`
        // (quadratic), the bounded one at most 75 bytes. The comparison is relative, so a slow or busy machine
        // does not matter.
        const ROUNDS: usize = 100;
        const REPEATS: usize = 5;
        let value = "=?c?Q?x".repeat(NAME_BUFFER_BYTES / 7);
        let mut out = [0_u8; NAME_BUFFER_BYTES];
        let mut run = |max_word: usize| {
            let start = std::time::Instant::now();
            for _ in 0..ROUNDS {
                assert_eq!(
                    decode_words_with(value.as_bytes(), &mut out, max_word),
                    Some(value.len())
                );
            }
            start.elapsed()
        };
        // Best of several runs, interleaved, so a scheduling hiccup cannot decide the outcome.
        let (mut bounded, mut unbounded) = (run(MAX_ENCODED_WORD_BYTES), run(usize::MAX));
        for _ in 1..REPEATS {
            bounded = bounded.min(run(MAX_ENCODED_WORD_BYTES));
            unbounded = unbounded.min(run(usize::MAX));
        }
        assert!(
            bounded * 4 < unbounded,
            "bounded {bounded:?}, unbounded {unbounded:?}"
        );
    }

    proptest! {
        #[test]
        fn any_parameters_give_a_bounded_alphanumeric_extension(
            names in proptest::collection::vec(
                prop_oneof![
                    Just("name".to_owned()),
                    Just("name*".to_owned()),
                    Just("NAME*0*".to_owned()),
                    Just("name*1".to_owned()),
                    Just("name*7*".to_owned()),
                    "[a-z*0-9]{0,8}",
                ],
                0..12,
            ),
            values in proptest::collection::vec(
                proptest::collection::vec(any::<u8>(), 0..1100),
                0..12,
            ),
        ) {
            let mut buf = [0_u8; NAME_BUFFER_BYTES];
            let mut asm = NameAsm::new(b"name", &mut buf);
            for (name, value) in names.iter().zip(&values) {
                let v = if value.len() > NAME_BUFFER_BYTES { Value::Oversized } else { Value::Text(value) };
                asm.feed(name.as_bytes(), v);
            }
            let f = asm.finish();
            let e = f.ext.as_str();
            prop_assert!(e.len() <= 8);
            prop_assert!(e.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase()));
            prop_assert!(f.present || e.is_empty());
        }

        #[test]
        fn the_bounded_search_equals_the_unbounded_one_within_the_75_byte_rule(
            input in proptest::collection::vec(
                prop_oneof![
                    Just(b'='), Just(b'?'), Just(b'Q'), Just(b'B'), Just(b'q'), Just(b'_'),
                    Just(b' '), Just(b'.'), Just(b'a'), Just(b'4'), Just(b'x'),
                ],
                0..=MAX_ENCODED_WORD_BYTES,
            ),
        ) {
            // No input is longer than 75 bytes, so no word can be.
            let mut bounded = vec![0_u8; input.len()];
            let mut unbounded = vec![0_u8; input.len()];
            let a = decode_words(&input, &mut bounded).map(|n| bounded[..n].to_vec());
            let b = decode_words_with(&input, &mut unbounded, usize::MAX).map(|n| unbounded[..n].to_vec());
            prop_assert_eq!(a, b);
        }

        #[test]
        fn rfc_2047_decoding_never_writes_past_its_input(input in proptest::collection::vec(any::<u8>(), 0..300)) {
            let mut out = vec![0_u8; input.len()];
            if let Some(len) = decode_words(&input, &mut out) {
                prop_assert!(len <= input.len());
            }
        }
    }
}
