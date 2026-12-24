//! The `X-GM-LABELS` list: atoms, quoted strings and literals, modified UTF-7 decoding, bounds (spec 04
//! section 5.6).
//!
//! A label is dropped (and counted by the caller) when it is empty, longer than [`MAX_LABEL_BYTES`] raw, not valid
//! modified UTF-7, or holds an invisible or control character after decoding. Past [`MAX_LABELS`] labels the rest
//! are dropped too. A list that is not well formed makes the whole response skipped (`Malformed`).
//!
//! Labels starting with `\` are Gmail's system labels (`\Inbox`, `\Sent`, `\Important`, ...): they are kept raw,
//! the engine reads flags from them.

use std::borrow::Cow;

use whosmailing_headers::is_invisible_or_control;

use super::cursor::{Cursor, Malformed, is_atom_byte};
use crate::mailbox::modutf7;

/// Most labels kept per message.
pub(crate) const MAX_LABELS: usize = 64;
/// Longest label, in raw bytes (before decoding).
pub(crate) const MAX_LABEL_BYTES: usize = 256;

/// Reads the parenthesized label list under the cursor into `out`.
///
/// Input: a cursor on `(`; `out`, which the caller has cleared; `dropped`, incremented once per label that was
/// dropped. Output: the cursor stands after the closing `)`. Errors: [`Malformed`] when the list is not
/// `(` label (SP label)* `)` with labels that are atoms, quoted strings or literals.
pub(crate) fn parse_list<'a>(
    cursor: &mut Cursor<'a>,
    out: &mut Vec<Cow<'a, str>>,
    dropped: &mut u32,
) -> Result<(), Malformed> {
    cursor.expect(b'(')?;
    if cursor.peek() == Some(b')') {
        return cursor.expect(b')');
    }
    loop {
        let label = match cursor.peek().ok_or(Malformed)? {
            b'"' => {
                let (content, escaped) = cursor.quoted()?;
                decode(content, escaped)
            }
            b'{' => decode(cursor.literal()?, false),
            _ => {
                let atom = cursor.take_until(usize::MAX, |b| matches!(b, b' ' | b')' | b'\r'))?;
                if atom.is_empty() || atom.iter().any(|&b| !is_atom_byte(b)) {
                    return Err(Malformed);
                }
                decode(atom, false)
            }
        };
        match label {
            Some(label) if out.len() < MAX_LABELS => out.push(label),
            _ => *dropped = dropped.saturating_add(1),
        }
        match cursor.peek() {
            Some(b' ') => cursor.expect(b' ')?,
            Some(b')') => return cursor.expect(b')'),
            _ => return Err(Malformed),
        }
    }
}

/// One raw label to its decoded text.
///
/// Input: the raw bytes (quoted content with its escapes, atom, or literal body) and whether escapes are present.
/// Output: `None` for an empty, over-long, undecodable or invisible-character label; `Cow::Borrowed` when the
/// text is plain printable ASCII without `&` or escapes, `Cow::Owned` otherwise.
fn decode(raw: &[u8], escaped: bool) -> Option<Cow<'_, str>> {
    if raw.is_empty() || raw.len() > MAX_LABEL_BYTES {
        return None;
    }
    let unescaped;
    let bytes = if escaped {
        unescaped = unescape(raw)?;
        unescaped.as_slice()
    } else {
        raw
    };
    if !bytes.iter().all(|b| (0x20..=0x7E).contains(b)) {
        return None;
    }
    // Printable ASCII is valid UTF-8.
    let text = std::str::from_utf8(bytes).ok()?;
    let decoded: Cow<'_, str> = if text.contains('&') {
        Cow::Owned(modutf7::decode(text)?)
    } else if escaped {
        Cow::Owned(text.to_owned())
    } else {
        Cow::Borrowed(std::str::from_utf8(raw).ok()?)
    };
    if decoded.chars().any(is_invisible_or_control) {
        return None;
    }
    Some(decoded)
}

/// Resolves `\"` and `\\` in the content of a quoted string.
fn unescape(raw: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(raw.len());
    let mut bytes = raw.iter();
    while let Some(&b) = bytes.next() {
        if b == b'\\' {
            match bytes.next() {
                Some(&c @ (b'"' | b'\\')) => out.push(c),
                _ => return None,
            }
        } else {
            out.push(b);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parses `list` (must start at `(`), followed by CRLF as in a response.
    fn parse(list: &str) -> Result<(Vec<String>, u32), Malformed> {
        let text = format!("{list}\r\n");
        let mut cursor = Cursor::new(text.as_bytes());
        let mut out = Vec::new();
        let mut dropped = 0;
        parse_list(&mut cursor, &mut out, &mut dropped)?;
        assert_eq!(cursor.peek(), Some(b'\r'), "the list ends at the paren");
        Ok((out.into_iter().map(Cow::into_owned).collect(), dropped))
    }

    #[test]
    fn atoms_quoted_strings_and_literals() {
        let (labels, dropped) =
            parse("(\\Inbox \\Sent Work \"My label\" {5}\r\nHello \"\\\\Important\")").unwrap();
        assert_eq!(
            labels,
            [
                "\\Inbox",
                "\\Sent",
                "Work",
                "My label",
                "Hello",
                "\\Important"
            ]
        );
        assert_eq!(dropped, 0);
        assert_eq!(parse("()").unwrap(), (vec![], 0));
    }

    #[test]
    fn modified_utf7_is_decoded_and_owned_only_then() {
        let text = b"(Plain \"Factures &AOk-t&AOk-\" &U,BTFw-)\r\n";
        let mut cursor = Cursor::new(text);
        let mut out = Vec::new();
        let mut dropped = 0;
        parse_list(&mut cursor, &mut out, &mut dropped).unwrap();
        assert_eq!(out.len(), 3);
        assert!(matches!(out.first(), Some(Cow::Borrowed("Plain"))));
        assert_eq!(
            out.get(1).map(|c| c.as_ref()),
            Some("Factures \u{e9}t\u{e9}")
        );
        assert!(matches!(out.get(1), Some(Cow::Owned(_))));
        assert_eq!(out.get(2).map(|c| c.as_ref()), Some("\u{53f0}\u{5317}"));
    }

    #[test]
    fn bad_labels_are_dropped_and_counted_never_fatal() {
        let long = "x".repeat(MAX_LABEL_BYTES + 1);
        let max = "y".repeat(MAX_LABEL_BYTES);
        let list = format!(
            "(ok \"\" \"&AO-\" \"&Jjo\" \"bad\\\\\" \"{long}\" \"{max}\" \"a\u{e9}b\" last)",
            // `"&Jjo"` is unterminated, `"&AO-"` is not a whole unit, `a\u{e9}b` is raw non-ASCII.
        );
        let (labels, dropped) = parse(&list).unwrap();
        assert_eq!(labels.first().map(String::as_str), Some("ok"));
        assert!(labels.contains(&max));
        assert!(labels.iter().any(|l| l == "bad\\"));
        assert_eq!(labels.last().map(String::as_str), Some("last"));
        assert_eq!(dropped, 5, "{labels:?}");
    }

    #[test]
    fn invisible_and_control_characters_drop_the_label() {
        // U+202E (right-to-left override) as modified UTF-7: &IC4-
        let (labels, dropped) = parse("(a &IC4- b \"x&ACA-y\" \"c&AAE-\")").unwrap();
        // &IC4- is U+202E (Cf), &AAE- is U+0001 (control); `&ACA-` is a plain space inside.
        assert_eq!(labels, ["a", "b", "x y"]);
        assert_eq!(dropped, 2);
    }

    #[test]
    fn labels_past_sixty_four_are_dropped_and_counted() {
        let list = format!(
            "({})",
            (0..100)
                .map(|i| format!("L{i}"))
                .collect::<Vec<_>>()
                .join(" ")
        );
        let (labels, dropped) = parse(&list).unwrap();
        assert_eq!(labels.len(), MAX_LABELS);
        assert_eq!(dropped, 36);
    }

    #[test]
    fn a_malformed_list_is_an_error() {
        for bad in [
            "(",
            "(a",
            "(a b",
            "(a  b)",
            "( a)",
            "(a )",
            "(\"unterminated)",
            "({9}\r\nab)",
            "((nested))",
            "(a{b)",
            "(\"a\" \"b\"",
            "(a\"b\")",
            "x",
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_label_with_a_backslash_escape_inside_quotes_round_trips() {
        let (labels, dropped) = parse("(\"say \\\"hi\\\"\")").unwrap();
        assert_eq!(labels, ["say \"hi\""]);
        assert_eq!(dropped, 0);
    }
}
