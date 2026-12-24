//! Splitting of an IMAP `BODY.PEEK[HEADER.FIELDS (FROM TO DATE)]` block.

use crate::{HeaderFields, cap_header};

/// Which of the three wanted fields a header line names.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Field {
    From,
    To,
    Date,
}

/// Splits a `BODY.PEEK[HEADER.FIELDS (FROM TO DATE)]` block into the `From`,
/// `To` and `Date` values.
///
/// Field names are matched case-insensitively (whitespace before the colon
/// tolerated); the first occurrence of each field wins; values include folded
/// continuation lines (lines starting with a space or tab) and are returned as
/// subslices of `block` with surrounding whitespace and the final line break
/// trimmed. CRLF and bare LF line endings are both accepted; parsing stops at
/// the first empty line. Lines without a colon are ignored. A value longer
/// than [`crate::MAX_HEADER_BYTES`] is truncated there, at a UTF-8 boundary,
/// and trimmed again. Never panics.
///
/// ```
/// use whosmailing_headers::split_header_block;
/// let f = split_header_block(b"to: a@x.com\r\nFROM: B <b@y.com>\r\n\r\n");
/// assert_eq!(f.from, Some(&b"B <b@y.com>"[..]));
/// assert_eq!(f.to, Some(&b"a@x.com"[..]));
/// assert_eq!(f.date, None);
/// ```
pub fn split_header_block(block: &[u8]) -> HeaderFields<'_> {
    let mut fields = HeaderFields::default();
    // Field being accumulated: which one, and the value start offset.
    let mut current: Option<(Field, usize)> = None;
    let mut pos = 0;

    while pos < block.len() {
        let line_end = memchr_newline(block, pos).unwrap_or(block.len());
        let next = (line_end + 1).min(block.len());
        let line = block.get(pos..line_end).unwrap_or_default();
        let content = line.strip_suffix(b"\r").unwrap_or(line);

        match content.first() {
            Some(b' ' | b'\t') => {
                // Continuation line: belongs to `current` (if any).
            }
            None => {
                // Empty line: end of the header section.
                close(&mut fields, block, current.take(), pos);
                return fields;
            }
            Some(_) => {
                close(&mut fields, block, current.take(), pos);
                current = field_start(content).map(|(field, colon)| (field, pos + colon + 1));
            }
        }
        pos = next;
    }
    close(&mut fields, block, current, block.len());
    fields
}

/// Position of the next `\n` at or after `from`.
fn memchr_newline(block: &[u8], from: usize) -> Option<usize> {
    block
        .get(from..)?
        .iter()
        .position(|&b| b == b'\n')
        .map(|offset| from + offset)
}

/// Parses `Name:` at the start of a line; returns the wanted field and the
/// colon offset within the line.
fn field_start(line: &[u8]) -> Option<(Field, usize)> {
    let colon = line.iter().position(|&b| b == b':')?;
    let name = line.get(..colon)?.trim_ascii_end();
    let field = if name.eq_ignore_ascii_case(b"from") {
        Field::From
    } else if name.eq_ignore_ascii_case(b"to") {
        Field::To
    } else if name.eq_ignore_ascii_case(b"date") {
        Field::Date
    } else {
        return None;
    };
    Some((field, colon))
}

/// Stores the value `block[start..end]` (trimmed) for `field` unless that
/// field was already seen.
fn close<'a>(
    fields: &mut HeaderFields<'a>,
    block: &'a [u8],
    current: Option<(Field, usize)>,
    end: usize,
) {
    let Some((field, start)) = current else {
        return;
    };
    let slot = match field {
        Field::From => &mut fields.from,
        Field::To => &mut fields.to,
        Field::Date => &mut fields.date,
    };
    if slot.is_none() {
        let value = cap_header(block.get(start..end).unwrap_or_default().trim_ascii());
        let value = value.trim_ascii_end();
        *slot = Some(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(s: &str) -> Option<&[u8]> {
        Some(s.as_bytes())
    }

    #[test]
    fn crlf_block() {
        let f = split_header_block(
            b"From: \"Doe, John\" <j@x.com>\r\nTo: a@x.com\r\nDate: Sat, 20 Nov 2021 14:22:01 -0800\r\n\r\n",
        );
        assert_eq!(f.from, b("\"Doe, John\" <j@x.com>"));
        assert_eq!(f.to, b("a@x.com"));
        assert_eq!(f.date, b("Sat, 20 Nov 2021 14:22:01 -0800"));
    }

    #[test]
    fn case_insensitive_names_and_space_before_colon() {
        let f = split_header_block(b"fRoM : a@x.com\nDATE:x\n");
        assert_eq!(f.from, b("a@x.com"));
        assert_eq!(f.date, b("x"));
        assert_eq!(f.to, None);
    }

    #[test]
    fn first_occurrence_wins() {
        let f = split_header_block(b"From: first@x.com\r\n second@x.com\r\nFrom: third@x.com\r\n");
        assert_eq!(f.from, b("first@x.com\r\n second@x.com"));
    }

    #[test]
    fn folded_value_kept() {
        let f = split_header_block(b"To: a@x.com,\r\n\tb@y.com\r\nDate: d\r\n");
        assert_eq!(f.to, b("a@x.com,\r\n\tb@y.com"));
        assert_eq!(f.date, b("d"));
    }

    #[test]
    fn lf_only_and_no_trailing_newline() {
        let f = split_header_block(b"Date: d\nTo: t@x.com");
        assert_eq!(f.date, b("d"));
        assert_eq!(f.to, b("t@x.com"));
    }

    #[test]
    fn stops_at_blank_line() {
        let f = split_header_block(b"To: a@x.com\r\n\r\nFrom: body@x.com\r\n");
        assert_eq!(f.to, b("a@x.com"));
        assert_eq!(f.from, None);
    }

    #[test]
    fn other_fields_and_garbage_ignored() {
        let f = split_header_block(
            b" orphan continuation\r\nSubject: hi\r\n folded subject\r\nno colon line\r\n continued\r\nFrom-X: no\r\nFrom:\r\n",
        );
        assert_eq!(f.from, b(""));
        assert_eq!(f.to, None);
        assert_eq!(f.date, None);
    }

    #[test]
    fn empty_and_tiny_inputs() {
        assert_eq!(split_header_block(b""), HeaderFields::default());
        assert_eq!(split_header_block(b"\n"), HeaderFields::default());
        assert_eq!(split_header_block(b"\r"), HeaderFields::default());
        assert_eq!(split_header_block(b":"), HeaderFields::default());
        assert_eq!(split_header_block(b"to:").to, b(""));
    }
}
