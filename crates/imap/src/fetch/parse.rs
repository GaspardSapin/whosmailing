//! One `FETCH` response to its items: classification, items, skipping, bounds (spec 04 sections 5.4 and 5.5).
//!
//! This is the one file of `crates/imap/src` that may spell `BODY[`, `RFC822.TEXT`, `RFC822.HEADER` or a bare
//! `RFC822` (the server echoes `BODY[HEADER.FIELDS (...)]`; `make check-net` enforces it).
//!
//! The input is one whole response, contiguous, as the framer of `reader.rs` cut it: lines and literals, ending
//! in CRLF. Every function uses the bounds-checked [`Cursor`]; a response that does not follow the grammar is
//! [`Malformed`] (the caller counts it as skipped), never a panic and never an error of the connection.

use std::borrow::Cow;

use super::cursor::{Cursor, Malformed};
use super::{FetchFlags, InternalDate, datetime, labels};
use crate::status::MAX_HIGHEST_MODSEQ;

/// Most flags read from one `FLAGS` list; the rest are ignored.
const MAX_FLAGS: usize = 64;
/// Longest flag read, in bytes; longer ones are ignored.
const MAX_FLAG_BYTES: usize = 64;
/// Longest item name.
const MAX_ITEM_NAME: usize = 32;
/// Longest `BODY[...]` section text.
const MAX_SECTION_BYTES: usize = 128;
/// Longest `<origin>` after a section.
const MAX_ORIGIN_BYTES: usize = 24;
/// Largest header literal, in bytes (the framer enforces the limit of the connection first).
const MAX_HEADER_BYTES: usize = 1024 * 1024;
/// Longest code between `[` and `]` after a tagged status.
const MAX_CODE_BYTES: usize = 32;
/// The section the scan asks for and the server echoes (without `.PEEK`).
const HEADER_SECTION: &[u8] = b"HEADER.FIELDS (FROM TO DATE)";

/// What one framed response is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Frame<'a> {
    /// `* <n> FETCH `: the bytes from the opening parenthesis of the items.
    Fetch(&'a [u8]),
    /// `* SEARCH`: the bytes after the keyword (normally from the space or the CR that follows it). Only the
    /// search command reads them (`search.rs`); every other command skips the frame.
    Search(&'a [u8]),
    /// `* BYE`.
    Bye,
    /// The tagged completion of the command.
    Tagged(Tagged),
    /// `+ ...`: a continuation request, never expected here.
    Continuation,
    /// An unsolicited response, or a tagged line of another command: ignored.
    Other,
}

/// The tagged completion of a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tagged {
    /// `OK`.
    Ok,
    /// `NO [THROTTLED]`, `NO [UNAVAILABLE]` or `NO [OVERQUOTA]`.
    Throttled,
    /// `NO [AUTHENTICATIONFAILED]`.
    AuthFailed,
    /// Any other `NO`, `BAD` or unknown status.
    Refused,
}

/// Classifies one framed response of the command tagged `tag`.
///
/// Input: the whole response with its CRLF; the tag of the running command. Output: its kind. The text of a
/// status line is never kept: a bracketed code is compared with a whitelist and dropped.
pub(crate) fn classify<'a>(response: &'a [u8], tag: &[u8]) -> Frame<'a> {
    match response.first() {
        Some(b'*') => classify_untagged(response),
        Some(b'+') => Frame::Continuation,
        Some(_) => classify_tagged(response, tag),
        None => Frame::Other,
    }
}

fn classify_untagged(response: &[u8]) -> Frame<'_> {
    let mut c = Cursor::new(response);
    if c.expect(b'*').is_err() || c.expect(b' ').is_err() {
        return Frame::Other;
    }
    let mut after_star = c.clone();
    if after_star.eat_ignore_case(b"BYE") && matches!(after_star.peek(), Some(b' ' | b'\r')) {
        return Frame::Bye;
    }
    // Any response that starts with the keyword is a search answer, well formed or not: the search loop then
    // fails on a shape it does not know (`* SEARCH<TAB>5`, a `* ESEARCH` the server chose to answer with)
    // instead of reading the answer as an empty list.
    let mut after_keyword = c.clone();
    if after_keyword.eat_ignore_case(b"SEARCH") || after_keyword.eat_ignore_case(b"ESEARCH") {
        return Frame::Search(after_keyword.rest());
    }
    let is_fetch = c.number().is_ok() && c.expect(b' ').is_ok() && c.eat_ignore_case(b"FETCH");
    if is_fetch && c.expect(b' ').is_ok() {
        Frame::Fetch(c.rest())
    } else {
        Frame::Other
    }
}

fn classify_tagged<'a>(response: &'a [u8], tag: &[u8]) -> Frame<'a> {
    let mut c = Cursor::new(response);
    let Ok(word) = c.take_until(tag.len(), |b| b == b' ') else {
        return Frame::Other;
    };
    if word != tag || c.expect(b' ').is_err() {
        return Frame::Other;
    }
    let Ok(status) = c.take_until(3, |b| matches!(b, b' ' | b'\r')) else {
        return Frame::Tagged(Tagged::Refused);
    };
    if status.eq_ignore_ascii_case(b"OK") {
        return Frame::Tagged(Tagged::Ok);
    }
    if !status.eq_ignore_ascii_case(b"NO") {
        return Frame::Tagged(Tagged::Refused);
    }
    // `NO [CODE] text`: only an exact whitelisted code is meaningful, and it is never copied.
    let _ = c.expect(b' ');
    if c.expect(b'[').is_err() {
        return Frame::Tagged(Tagged::Refused);
    }
    let Ok(code) = c.take_until(MAX_CODE_BYTES, |b| b == b']') else {
        return Frame::Tagged(Tagged::Refused);
    };
    let is = |name: &[u8]| code.eq_ignore_ascii_case(name);
    Frame::Tagged(
        if is(b"THROTTLED") || is(b"UNAVAILABLE") || is(b"OVERQUOTA") {
            Tagged::Throttled
        } else if is(b"AUTHENTICATIONFAILED") {
            Tagged::AuthFailed
        } else {
            Tagged::Refused
        },
    )
}

/// The items of one accepted-so-far `FETCH` response; the labels went to the caller's vector.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Items<'a> {
    /// `UID`, at least 1.
    pub(crate) uid: u32,
    /// `RFC822.SIZE`, saturated at `u32::MAX`; 0 when absent.
    pub(crate) size: u32,
    /// `INTERNALDATE`.
    pub(crate) internal_date: Option<InternalDate>,
    /// System flags.
    pub(crate) flags: FetchFlags,
    /// `X-GM-MSGID`.
    pub(crate) gm_msgid: Option<u64>,
    /// `X-GM-THRID`.
    pub(crate) gm_thrid: Option<u64>,
    /// The header literal; empty for `NIL` or when absent.
    pub(crate) header: &'a [u8],
    /// Labels dropped in this response (invalid, over-long, invisible, past the cap).
    pub(crate) dropped_labels: u32,
    /// `MODSEQ (n)`, `n <= 2^53 - 1`; `None` when the item is absent.
    pub(crate) modseq: Option<u64>,
    /// Whether `RFC822.SIZE` was present (it is then a valid number).
    pub(crate) has_size: bool,
    /// Whether the header section was present (`NIL` counts).
    pub(crate) has_header: bool,
    /// Whether `FLAGS` was present as a list (`FLAGS NIL` is not a list: it says nothing).
    pub(crate) has_flags: bool,
    /// Whether `X-GM-LABELS` was present as a list.
    pub(crate) has_labels: bool,
}

/// Bit set of the items already seen (a repeated item makes the response malformed).
#[derive(Clone, Copy, Debug, Default)]
struct Seen(u16);

impl Seen {
    const UID: u16 = 1;
    const SIZE: u16 = 1 << 1;
    const DATE: u16 = 1 << 2;
    const FLAGS: u16 = 1 << 3;
    const LABELS: u16 = 1 << 4;
    const MSGID: u16 = 1 << 5;
    const THRID: u16 = 1 << 6;
    const HEADER: u16 = 1 << 7;
    const MODSEQ: u16 = 1 << 8;

    /// Marks `item`; fails when it was already marked.
    fn mark(&mut self, item: u16) -> Result<(), Malformed> {
        if self.0 & item != 0 {
            return Err(Malformed);
        }
        self.0 |= item;
        Ok(())
    }
}

/// Parses the items of one `FETCH` response.
///
/// Input: `body`, the response from the opening parenthesis to the final CRLF; `labels_out`, a vector the caller
/// has cleared, which receives the decoded labels. Output: the items. Errors: [`Malformed`] when the grammar is
/// broken, the UID is missing, zero or above `u32::MAX`, a recognized item is repeated, `RFC822.SIZE` is not a
/// number, a list is not well formed, an unknown item nests too deep or is too long, or anything follows the
/// closing parenthesis but CRLF, `MODSEQ` is not `(n)` with `n <= 2^53 - 1`. Every unknown item is skipped, in any
/// order. The `has_*` fields tell which items were there (spec 05 section 6.3).
pub(crate) fn parse_items<'a>(
    body: &'a [u8],
    labels_out: &mut Vec<Cow<'a, str>>,
) -> Result<Items<'a>, Malformed> {
    let mut c = Cursor::new(body);
    c.expect(b'(')?;
    let mut seen = Seen::default();
    let mut uid = None;
    let mut items = Items {
        uid: 0,
        size: 0,
        internal_date: None,
        flags: FetchFlags::empty(),
        gm_msgid: None,
        gm_thrid: None,
        header: &[],
        dropped_labels: 0,
        modseq: None,
        has_size: false,
        has_header: false,
        has_flags: false,
        has_labels: false,
    };
    if c.peek() == Some(b')') {
        c.expect(b')')?;
    } else {
        loop {
            parse_item(&mut c, &mut seen, &mut uid, &mut items, labels_out)?;
            match c.peek() {
                Some(b' ') => c.expect(b' ')?,
                Some(b')') => {
                    c.expect(b')')?;
                    break;
                }
                _ => return Err(Malformed),
            }
        }
    }
    c.expect(b'\r')?;
    c.expect(b'\n')?;
    if !c.rest().is_empty() {
        return Err(Malformed);
    }
    items.uid = uid.ok_or(Malformed)?;
    Ok(items)
}

/// One `name value` pair.
fn parse_item<'a>(
    c: &mut Cursor<'a>,
    seen: &mut Seen,
    uid: &mut Option<u32>,
    items: &mut Items<'a>,
    labels_out: &mut Vec<Cow<'a, str>>,
) -> Result<(), Malformed> {
    let name = c.take_until(MAX_ITEM_NAME, |b| {
        matches!(b, b' ' | b'(' | b')' | b'[' | b'<' | b'\r')
    })?;
    if name.is_empty() {
        return Err(Malformed);
    }
    let is = |expected: &[u8]| name.eq_ignore_ascii_case(expected);

    if is(b"BODY") && c.peek() == Some(b'[') {
        let is_header = read_section(c)?;
        c.expect(b' ')?;
        if !is_header {
            return c.skip_value();
        }
        seen.mark(Seen::HEADER)?;
        items.header = read_header_value(c)?;
        items.has_header = true;
        return Ok(());
    }
    c.expect(b' ')?;
    if is(b"UID") {
        seen.mark(Seen::UID)?;
        let n = u32::try_from(c.number()?).map_err(|_| Malformed)?;
        if n == 0 {
            return Err(Malformed);
        }
        *uid = Some(n);
    } else if is(b"RFC822.SIZE") {
        seen.mark(Seen::SIZE)?;
        items.size = u32::try_from(c.number()?).unwrap_or(u32::MAX);
        items.has_size = true;
    } else if is(b"INTERNALDATE") {
        seen.mark(Seen::DATE)?;
        items.internal_date = if c.peek() == Some(b'"') {
            let (text, escaped) = c.quoted()?;
            if escaped { None } else { datetime::parse(text) }
        } else {
            c.skip_value()?;
            None
        };
    } else if is(b"FLAGS") {
        seen.mark(Seen::FLAGS)?;
        if c.peek() == Some(b'(') {
            items.flags = parse_flags(c)?;
            items.has_flags = true;
        } else {
            c.skip_value()?;
        }
    } else if is(b"X-GM-LABELS") {
        seen.mark(Seen::LABELS)?;
        if c.peek() == Some(b'(') {
            labels::parse_list(c, labels_out, &mut items.dropped_labels)?;
            items.has_labels = true;
        } else {
            c.skip_value()?;
        }
    } else if is(b"X-GM-MSGID") {
        seen.mark(Seen::MSGID)?;
        items.gm_msgid = optional_u64(c)?;
    } else if is(b"X-GM-THRID") {
        seen.mark(Seen::THRID)?;
        items.gm_thrid = optional_u64(c)?;
    } else if is(b"MODSEQ") {
        seen.mark(Seen::MODSEQ)?;
        c.expect(b'(')?;
        let n = u64::try_from(c.number()?).map_err(|_| Malformed)?;
        if n > MAX_HIGHEST_MODSEQ {
            return Err(Malformed);
        }
        c.expect(b')')?;
        items.modseq = Some(n);
    } else {
        // Anything a server may add.
        c.skip_value()?;
    }
    Ok(())
}

/// A number that fits `u64`, or `None` (the value is skipped when it is anything else).
fn optional_u64(c: &mut Cursor<'_>) -> Result<Option<u64>, Malformed> {
    let mut probe = c.clone();
    if let Ok(n) = probe.number() {
        *c = probe;
        return Ok(u64::try_from(n).ok());
    }
    c.skip_value()?;
    Ok(None)
}

/// Reads `[section]` and an optional `<origin>`. Returns whether the section is the header list of the scan.
fn read_section(c: &mut Cursor<'_>) -> Result<bool, Malformed> {
    c.expect(b'[')?;
    let section = c.take_until(MAX_SECTION_BYTES, |b| b == b']')?;
    c.expect(b']')?;
    if c.peek() == Some(b'<') {
        c.expect(b'<')?;
        c.take_until(MAX_ORIGIN_BYTES, |b| b == b'>')?;
        c.expect(b'>')?;
    }
    Ok(section.eq_ignore_ascii_case(HEADER_SECTION))
}

/// The value of the header item: a literal, a quoted string without escapes, or `NIL`.
fn read_header_value<'a>(c: &mut Cursor<'a>) -> Result<&'a [u8], Malformed> {
    let value = match c.peek().ok_or(Malformed)? {
        b'{' => c.literal()?,
        b'"' => {
            let (text, escaped) = c.quoted()?;
            if escaped {
                return Err(Malformed);
            }
            text
        }
        _ => {
            if !c.eat_ignore_case(b"NIL") {
                return Err(Malformed);
            }
            &[]
        }
    };
    if value.len() > MAX_HEADER_BYTES {
        return Err(Malformed);
    }
    Ok(value)
}

/// `(flag flag ...)` to the system flags; keywords, extra flags and over-long flags are ignored.
fn parse_flags(c: &mut Cursor<'_>) -> Result<FetchFlags, Malformed> {
    c.expect(b'(')?;
    let mut flags = FetchFlags::empty();
    if c.peek() == Some(b')') {
        c.expect(b')')?;
        return Ok(flags);
    }
    let mut count = 0_usize;
    loop {
        let atom = c.take_until(usize::MAX, |b| matches!(b, b' ' | b')' | b'\r'))?;
        if atom.is_empty() || atom.iter().any(|&b| !super::cursor::is_atom_byte(b)) {
            return Err(Malformed);
        }
        if count < MAX_FLAGS && atom.len() <= MAX_FLAG_BYTES {
            flags = flags.union(system_flag(atom));
        }
        count += 1;
        match c.peek() {
            Some(b' ') => c.expect(b' ')?,
            Some(b')') => {
                c.expect(b')')?;
                return Ok(flags);
            }
            _ => return Err(Malformed),
        }
    }
}

/// The flag a system flag name stands for (`\Seen` ...), the empty set for anything else.
fn system_flag(atom: &[u8]) -> FetchFlags {
    let is = |name: &[u8]| atom.eq_ignore_ascii_case(name);
    if is(b"\\Seen") {
        FetchFlags::SEEN
    } else if is(b"\\Answered") {
        FetchFlags::ANSWERED
    } else if is(b"\\Flagged") {
        FetchFlags::FLAGGED
    } else if is(b"\\Draft") {
        FetchFlags::DRAFT
    } else if is(b"\\Deleted") {
        FetchFlags::DELETED
    } else {
        FetchFlags::empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(response: &str) -> Result<(Items<'_>, Vec<String>), Malformed> {
        let Frame::Fetch(body) = classify(response.as_bytes(), b"A1") else {
            panic!("not a FETCH response: {response:?}");
        };
        let mut labels = Vec::new();
        let it = parse_items(body, &mut labels)?;
        Ok((it, labels.into_iter().map(Cow::into_owned).collect()))
    }

    const LITERAL: &str = "From: a@b.fr\r\nDate: x\r\n\r\n";

    /// A response as Gmail writes it after `ENABLE CONDSTORE`.
    fn gmail() -> String {
        format!(
            "* 12 FETCH (UID 4001 RFC822.SIZE 5123 INTERNALDATE \"17-Jul-2024 02:44:25 -0700\" FLAGS (\\Seen $Forwarded) X-GM-LABELS (\\Inbox \"Work stuff\") X-GM-MSGID 1816000000000000001 X-GM-THRID 1816000000000000002 MODSEQ (91234) BODY[HEADER.FIELDS (FROM TO DATE)] {{{}}}\r\n{LITERAL})\r\n",
            LITERAL.len()
        )
    }

    #[test]
    fn a_gmail_response_parses() {
        let response = gmail();
        let (it, labels) = items(&response).unwrap();
        assert_eq!(it.uid, 4001);
        assert_eq!(it.size, 5123);
        assert_eq!(it.internal_date.unwrap().zone_minutes, -420);
        assert_eq!(it.flags, FetchFlags::SEEN);
        assert_eq!(it.gm_msgid, Some(1_816_000_000_000_000_001));
        assert_eq!(it.gm_thrid, Some(1_816_000_000_000_000_002));
        assert_eq!(it.header, LITERAL.as_bytes());
        assert_eq!(labels, ["\\Inbox", "Work stuff"]);
        assert_eq!(it.dropped_labels, 0);
    }

    #[test]
    fn any_item_order_and_case() {
        let (it, _) = items(
            "* 1 fetch (body[header.fields (from to date)] NIL x-gm-msgid 7 uid 9 flags (\\FLAGGED \\draft) rfc822.size 3)\r\n",
        )
        .unwrap();
        assert_eq!(it.uid, 9);
        assert_eq!(it.size, 3);
        assert_eq!(it.gm_msgid, Some(7));
        assert_eq!(it.header, b"");
        assert!(it.flags.contains(FetchFlags::FLAGGED));
        assert!(it.flags.contains(FetchFlags::DRAFT));
        assert!(!it.flags.contains(FetchFlags::SEEN));
    }

    #[test]
    fn only_the_uid_is_required() {
        let (it, labels) = items("* 1 FETCH (UID 5)\r\n").unwrap();
        assert_eq!(
            (it.uid, it.size, it.internal_date, it.header),
            (5, 0, None, &b""[..])
        );
        assert!(labels.is_empty());
        assert_eq!(items("* 1 FETCH ()\r\n").map(|_| ()), Err(Malformed));
        assert_eq!(
            items("* 1 FETCH (RFC822.SIZE 5)\r\n").map(|_| ()),
            Err(Malformed)
        );
        assert_eq!(items("* 1 FETCH (UID 0)\r\n").map(|_| ()), Err(Malformed));
        assert_eq!(
            items("* 1 FETCH (UID 4294967296)\r\n").map(|_| ()),
            Err(Malformed)
        );
        assert_eq!(
            items("* 1 FETCH (UID 4294967295)\r\n").map(|(i, _)| i.uid),
            Ok(u32::MAX)
        );
    }

    #[test]
    fn numbers_saturate_or_become_none() {
        let (it, _) = items(
            "* 1 FETCH (UID 1 RFC822.SIZE 99999999999999999999 X-GM-MSGID 99999999999999999999 X-GM-THRID 123456789012345678901)\r\n",
        )
        .unwrap();
        assert_eq!(it.size, u32::MAX);
        assert_eq!(it.gm_msgid, None, "20 digits above u64::MAX");
        assert_eq!(it.gm_thrid, None, "21 digits are skipped as an atom");
        let (it, _) = items("* 1 FETCH (UID 1 X-GM-MSGID NIL X-GM-THRID \"x\")\r\n").unwrap();
        assert_eq!((it.gm_msgid, it.gm_thrid), (None, None));
        let (it, _) = items("* 1 FETCH (UID 1 X-GM-MSGID 18446744073709551615)\r\n").unwrap();
        assert_eq!(it.gm_msgid, Some(u64::MAX));
        assert_eq!(
            items("* 1 FETCH (UID 1 RFC822.SIZE abc)\r\n").map(|_| ()),
            Err(Malformed)
        );
        assert_eq!(
            items("* 1 FETCH (UID 1 RFC822.SIZE NIL)\r\n").map(|_| ()),
            Err(Malformed)
        );
    }

    #[test]
    fn a_bad_internaldate_is_none_not_a_skip() {
        for value in [
            "\"garbage\"",
            "NIL",
            "12",
            "\"1-Jan-2024 10:00:00 +0000\"",
            "(1)",
        ] {
            let text = format!("* 1 FETCH (UID 1 INTERNALDATE {value})\r\n");
            let (it, _) = items(&text).unwrap();
            assert_eq!(it.internal_date, None, "{value}");
        }
    }

    #[test]
    fn repeated_recognized_items_skip_the_response() {
        for dup in [
            "UID 1 UID 2",
            "RFC822.SIZE 1 RFC822.SIZE 2",
            "FLAGS () FLAGS ()",
            "X-GM-LABELS () X-GM-LABELS ()",
            "INTERNALDATE NIL INTERNALDATE NIL",
            "X-GM-MSGID 1 X-GM-MSGID 2",
            "X-GM-THRID 1 X-GM-THRID 2",
            "BODY[HEADER.FIELDS (FROM TO DATE)] NIL BODY[HEADER.FIELDS (FROM TO DATE)] NIL",
        ] {
            let r = format!("* 1 FETCH (UID 9 {dup})\r\n");
            assert_eq!(items(&r).map(|_| ()), Err(Malformed), "{dup}");
        }
        // `MODSEQ` is a recognized item since step 5: a repeat is as malformed as any other. Unknown items may repeat.
        assert_eq!(
            items("* 1 FETCH (UID 1 MODSEQ (1) MODSEQ (2))\r\n").map(|_| ()),
            Err(Malformed)
        );
        assert!(items("* 1 FETCH (UID 1 X-ONE (1) X-ONE (2))\r\n").is_ok());
    }

    #[test]
    fn modseq_is_read_and_bounded() {
        let (it, _) = items("* 1 FETCH (UID 4 MODSEQ (91234))\r\n").unwrap();
        assert_eq!(it.modseq, Some(91_234));
        let (it, _) = items("* 1 FETCH (MODSEQ (9007199254740991) UID 4)\r\n").unwrap();
        assert_eq!(it.modseq, Some(MAX_HIGHEST_MODSEQ));
        let (it, _) = items("* 1 FETCH (UID 4)\r\n").unwrap();
        assert_eq!(it.modseq, None);
        for bad in [
            "MODSEQ (9007199254740992)",
            "MODSEQ (18446744073709551616)",
            "MODSEQ (123456789012345678901)",
            "MODSEQ 5",
            "MODSEQ ()",
            "MODSEQ (x)",
            "MODSEQ (-1)",
            "MODSEQ (1 2)",
            "MODSEQ (1",
            "MODSEQ NIL",
        ] {
            let r = format!("* 1 FETCH (UID 4 {bad})\r\n");
            assert_eq!(items(&r).map(|_| ()), Err(Malformed), "{bad}");
        }
    }

    #[test]
    fn presence_bits_tell_which_items_were_there() {
        let (it, _) = items("* 1 FETCH (UID 4 MODSEQ (7))\r\n").unwrap();
        assert!(!it.has_flags && !it.has_labels && !it.has_size && !it.has_header);
        let (it, _) = items("* 1 FETCH (UID 4 FLAGS () X-GM-LABELS ())\r\n").unwrap();
        assert!(it.has_flags && it.has_labels && !it.has_size && !it.has_header);
        let (it, _) =
            items("* 1 FETCH (UID 4 RFC822.SIZE 9 BODY[HEADER.FIELDS (FROM TO DATE)] NIL)\r\n")
                .unwrap();
        assert!(it.has_size && it.has_header && !it.has_flags && !it.has_labels);
        // A value that is not a list says nothing: it is not "present".
        let (it, _) = items("* 1 FETCH (UID 4 FLAGS NIL X-GM-LABELS NIL)\r\n").unwrap();
        assert!(!it.has_flags && !it.has_labels);
        // Another section is not the header.
        let (it, _) = items("* 1 FETCH (UID 4 BODY[TEXT] NIL)\r\n").unwrap();
        assert!(!it.has_header);
    }

    #[test]
    fn search_frames_are_classified() {
        fn c(r: &str) -> Frame<'_> {
            classify(r.as_bytes(), b"A1")
        }
        assert_eq!(c("* SEARCH 4 9\r\n"), Frame::Search(b" 4 9\r\n"));
        assert_eq!(c("* SEARCH\r\n"), Frame::Search(b"\r\n"));
        assert_eq!(c("* search 1\r\n"), Frame::Search(b" 1\r\n"));
        assert_eq!(c("* SEARCH \r\n"), Frame::Search(b" \r\n"));
        // Whatever follows the keyword, the search loop is the one to refuse it.
        assert_eq!(c("* SEARCH\t1\r\n"), Frame::Search(b"\t1\r\n"));
        assert_eq!(c("* SEARCHED 1\r\n"), Frame::Search(b"ED 1\r\n"));
        assert_eq!(
            c("* ESEARCH (TAG \"A1\") ALL 1\r\n"),
            Frame::Search(b" (TAG \"A1\") ALL 1\r\n")
        );
        assert_eq!(c("* 3 SEARCH 1\r\n"), Frame::Other);
        assert_eq!(c("* SEARCH"), Frame::Search(b""));
    }

    #[test]
    fn the_header_value_forms() {
        let r = |v: &str| format!("* 1 FETCH (UID 1 BODY[HEADER.FIELDS (FROM TO DATE)] {v})\r\n");
        assert_eq!(items(&r("{4}\r\nabcd")).unwrap().0.header, b"abcd");
        assert_eq!(items(&r("{0}\r\n")).unwrap().0.header, b"");
        assert_eq!(items(&r("NIL")).unwrap().0.header, b"");
        assert_eq!(items(&r("\"From: x\"")).unwrap().0.header, b"From: x");
        assert!(
            items(&r("\"a\\\"b\"")).is_err(),
            "escapes in a header string"
        );
        assert!(items(&r("{5}\r\nabcd")).is_err(), "short literal");
        assert!(
            items(&r("{2}\r\nabcd")).is_err(),
            "trailing bytes after the literal"
        );
        assert!(items(&r("12")).is_err());
        // Another section is skipped, the header stays empty.
        let (it, _) = items("* 1 FETCH (UID 1 BODY[TEXT] {3}\r\nabc)\r\n").unwrap();
        assert_eq!(it.header, b"");
        let (it, _) =
            items("* 1 FETCH (UID 1 BODY[HEADER.FIELDS (FROM)]<0> {3}\r\nabc)\r\n").unwrap();
        assert_eq!(it.header, b"");
        let (it, _) =
            items("* 1 FETCH (UID 1 BODY[HEADER.FIELDS (FROM TO DATE)]<0> {3}\r\nabc)\r\n")
                .unwrap();
        assert_eq!(it.header, b"abc");
    }

    #[test]
    fn flags_ignore_keywords_and_excess() {
        let (it, _) = items("* 1 FETCH (UID 1 FLAGS (\\Seen \\Answered \\Flagged \\Draft \\Deleted \\Recent $x))\r\n").unwrap();
        assert_eq!(it.flags.bits(), 0b11111);
        let many = (0..70)
            .map(|i| format!("k{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        // \Seen after 64 keywords is past the cap.
        let text = format!("* 1 FETCH (UID 1 FLAGS ({many} \\Seen))\r\n");
        let (it, _) = items(&text).unwrap();
        assert_eq!(it.flags, FetchFlags::empty());
        let text = format!("* 1 FETCH (UID 1 FLAGS (\\Seen {many}))\r\n");
        let (it, _) = items(&text).unwrap();
        assert_eq!(it.flags, FetchFlags::SEEN);
        let long = "z".repeat(MAX_FLAG_BYTES + 1);
        assert!(items(&format!("* 1 FETCH (UID 1 FLAGS ({long} \\Seen))\r\n")).is_ok());
        assert!(items("* 1 FETCH (UID 1 FLAGS (\"x\"))\r\n").is_err());
        assert!(items("* 1 FETCH (UID 1 FLAGS (a  b))\r\n").is_err());
        assert!(items("* 1 FETCH (UID 1 FLAGS NIL)\r\n").is_ok());
    }

    #[test]
    fn unknown_items_are_skipped_within_bounds() {
        assert!(items("* 1 FETCH (UID 1 X-NEW (1 (2 3) \"s\" {2}\r\nab) MODSEQ (5))\r\n").is_ok());
        let deep = format!("{}1{}", "(".repeat(9), ")".repeat(9));
        assert!(items(&format!("* 1 FETCH (UID 1 X {deep})\r\n")).is_err());
        let ok_deep = format!("{}1{}", "(".repeat(8), ")".repeat(8));
        assert!(items(&format!("* 1 FETCH (UID 1 X {ok_deep})\r\n")).is_ok());
        let wide = format!("({})", vec!["1"; 3000].join(" "));
        assert!(
            items(&format!("* 1 FETCH (UID 1 X {wide})\r\n")).is_err(),
            "over 4 KiB outside literals"
        );
        let literal = format!("{{50000}}\r\n{}", "x".repeat(50_000));
        assert!(
            items(&format!("* 1 FETCH (UID 1 X {literal})\r\n")).is_ok(),
            "literal bytes are free"
        );
        let long_name = "N".repeat(40);
        assert!(items(&format!("* 1 FETCH (UID 1 {long_name} 1)\r\n")).is_err());
    }

    #[test]
    fn grammar_violations_skip_the_response() {
        for bad in [
            "* 1 FETCH (UID 1\r\n",
            "* 1 FETCH (UID 1))\r\n",
            "* 1 FETCH (UID 1) x\r\n",
            "* 1 FETCH (UID 1)\n",
            "* 1 FETCH (UID  1)\r\n",
            "* 1 FETCH (UID 1  FLAGS ())\r\n",
            "* 1 FETCH (UID1)\r\n",
            "* 1 FETCH ( UID 1)\r\n",
            "* 1 FETCH (UID 1 )\r\n",
            "* 1 FETCH (UID 1 X)\r\n",
            "* 1 FETCH (UID -1)\r\n",
            "* 1 FETCH (UID +1)\r\n",
            "* 1 FETCH (UID 01x)\r\n",
        ] {
            assert_eq!(items(bad).map(|_| ()), Err(Malformed), "{bad:?}");
        }
        assert!(
            items("* 1 FETCH (UID 007)\r\n").is_ok(),
            "leading zeros in a response are harmless"
        );
    }

    #[test]
    fn classification() {
        fn c(r: &str) -> Frame<'_> {
            classify(r.as_bytes(), b"A12")
        }
        assert_eq!(c("A12 OK Success\r\n"), Frame::Tagged(Tagged::Ok));
        assert_eq!(c("A12 ok\r\n"), Frame::Tagged(Tagged::Ok));
        assert_eq!(
            c("A12 NO [THROTTLED] Account exceeded command or bandwidth limits. (Failure)\r\n"),
            Frame::Tagged(Tagged::Throttled)
        );
        assert_eq!(
            c("A12 no [unavailable] x\r\n"),
            Frame::Tagged(Tagged::Throttled)
        );
        assert_eq!(
            c("A12 NO [OVERQUOTA] x\r\n"),
            Frame::Tagged(Tagged::Throttled)
        );
        assert_eq!(
            c("A12 NO [AUTHENTICATIONFAILED] Invalid credentials\r\n"),
            Frame::Tagged(Tagged::AuthFailed)
        );
        assert_eq!(c("A12 NO [CANNOT] x\r\n"), Frame::Tagged(Tagged::Refused));
        assert_eq!(
            c("A12 NO [THROTTLEDX] x\r\n"),
            Frame::Tagged(Tagged::Refused)
        );
        assert_eq!(
            c("A12 NO nothing special\r\n"),
            Frame::Tagged(Tagged::Refused)
        );
        assert_eq!(c("A12 NO\r\n"), Frame::Tagged(Tagged::Refused));
        assert_eq!(
            c("A12 BAD [THROTTLED] x\r\n"),
            Frame::Tagged(Tagged::Refused)
        );
        assert_eq!(c("A12 WHAT\r\n"), Frame::Tagged(Tagged::Refused));
        assert_eq!(c("A12\r\n"), Frame::Other);
        assert_eq!(c("A1 OK x\r\n"), Frame::Other, "another command's tag");
        assert_eq!(c("A123 OK x\r\n"), Frame::Other);
        assert_eq!(
            c("* BYE Too many simultaneous connections.\r\n"),
            Frame::Bye
        );
        assert_eq!(c("* bye\r\n"), Frame::Bye);
        assert_eq!(c("* BYEBYE\r\n"), Frame::Other);
        assert_eq!(c("* 5 EXISTS\r\n"), Frame::Other);
        assert_eq!(c("* OK [ALERT] hello\r\n"), Frame::Other);
        assert_eq!(c("* 5 EXPUNGE\r\n"), Frame::Other);
        assert_eq!(c("+ go ahead\r\n"), Frame::Continuation);
        assert_eq!(c(""), Frame::Other);
        assert_eq!(c("*\r\n"), Frame::Other);
        assert_eq!(c("* 5 FETCHX (UID 1)\r\n"), Frame::Other);
        assert!(matches!(c("* 5 fetch (UID 1)\r\n"), Frame::Fetch(_)));
    }

    #[test]
    fn never_panics_on_prefixes_of_a_real_response() {
        let text = gmail();
        let r = text.as_bytes();
        for n in 0..=r.len() {
            let head = r.get(..n).unwrap();
            if let Frame::Fetch(body) = classify(head, b"A1") {
                let mut labels = Vec::new();
                let _ = parse_items(body, &mut labels);
            }
        }
    }
}
