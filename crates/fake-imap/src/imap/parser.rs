//! The IMAP tokenizer of the fake server: tags, atoms, quoted strings, literals, parenthesized lists.
//!
//! Hostile input is the normal case here: every bound is explicit (tag length, token count, nesting, literal
//! size) and nothing indexes or panics. A command line can span several segments when it announces literals;
//! the `Builder` keeps its state across `feed` calls.

/// Longest accepted command line (one segment), in bytes.
pub(crate) const MAX_LINE: usize = 16 * 1024;
/// Longest accepted tag.
pub(crate) const MAX_TAG: usize = 64;
/// Most tokens in one command (a list counts as one plus its content).
pub(crate) const MAX_TOKENS: usize = 1024;
/// Deepest list nesting.
pub(crate) const MAX_DEPTH: usize = 8;
/// Largest literal the fake accepts. Bigger ones (a 1 GiB announcement) end the connection.
pub(crate) const MAX_LITERAL: usize = 16 * 1024;
/// Most literals in one command.
pub(crate) const MAX_LITERALS: usize = 16;
/// Most digits read in a literal size before giving up.
const MAX_LITERAL_DIGITS: usize = 12;

/// One token of a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Token {
    /// An atom, as sent (case kept). Includes `[...]` sections such as `BODY.PEEK[HEADER]`.
    Atom(String),
    /// A quoted string or a literal, decoded (invalid UTF-8 becomes U+FFFD).
    Str(String),
    /// A parenthesized list.
    List(Vec<Token>),
}

impl Token {
    /// The text of an atom or a string.
    pub(crate) fn text(&self) -> Option<&str> {
        match self {
            Token::Atom(s) | Token::Str(s) => Some(s.as_str()),
            Token::List(_) => None,
        }
    }
}

/// Why a command did not tokenize.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ParseError {
    /// A byte that no token may contain.
    BadByte,
    /// A quoted string or `[` section that does not end.
    Unterminated,
    /// `)` without `(`, or `(` never closed.
    Unbalanced,
    /// Lists nested over `MAX_DEPTH`.
    TooDeep,
    /// More than `MAX_TOKENS` tokens.
    TooMany,
    /// A malformed literal marker.
    BadLiteral,
}

/// A literal announced at the end of a segment: `{n}` (synchronizing) or `{n+}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Announced {
    /// The announced size (saturated at `u64::MAX`).
    pub len: u64,
    /// Whether the client waits for a `+` before sending it.
    pub sync: bool,
    /// Offset of the `{` in the segment.
    pub start: usize,
}

/// Splits `tag SP rest`. A tag is 1 to 64 bytes of printable ASCII without atom specials or `+`.
/// Output: the tag and the rest of the line (empty when the line is only a tag). Errors: `()` on a bad tag.
pub(crate) fn split_tag(line: &[u8]) -> Result<(&str, &[u8]), ()> {
    let end = line.iter().position(|b| *b == b' ').unwrap_or(line.len());
    let tag = line.get(..end).unwrap_or_default();
    let rest = line.get(end + 1..).unwrap_or_default();
    let valid = !tag.is_empty()
        && tag.len() <= MAX_TAG
        && tag
            .iter()
            .all(|b| is_atom_byte(*b) && *b != b'+' && *b != b'[' && *b != b']');
    if !valid {
        return Err(());
    }
    let tag = std::str::from_utf8(tag).map_err(|_| ())?;
    Ok((tag, rest))
}

/// Whether a byte may appear in an atom (outside a `[` section): printable ASCII except `( ) { " space`.
fn is_atom_byte(b: u8) -> bool {
    (0x21..=0x7e).contains(&b) && !matches!(b, b'(' | b')' | b'{' | b'"')
}

/// Incremental tokenizer.
#[derive(Debug)]
pub(crate) struct Builder {
    /// Open lists; the first entry is the top level.
    stack: Vec<Vec<Token>>,
    count: usize,
}

impl Builder {
    /// An empty builder.
    pub(crate) fn new() -> Builder {
        Builder {
            stack: vec![Vec::new()],
            count: 0,
        }
    }

    fn push(&mut self, token: Token) -> Result<(), ParseError> {
        self.count += 1;
        if self.count > MAX_TOKENS {
            return Err(ParseError::TooMany);
        }
        match self.stack.last_mut() {
            Some(top) => {
                top.push(token);
                Ok(())
            }
            None => Err(ParseError::Unbalanced),
        }
    }

    /// Tokenizes one segment (a line without its CRLF). Output: `Some(announced)` when the segment ends with a
    /// literal marker (the caller must then read the literal and call `push_literal`).
    pub(crate) fn feed(&mut self, segment: &[u8]) -> Result<Option<Announced>, ParseError> {
        let mut i = 0;
        while let Some(&byte) = segment.get(i) {
            match byte {
                b' ' => i += 1,
                b'(' => {
                    if self.stack.len() > MAX_DEPTH {
                        return Err(ParseError::TooDeep);
                    }
                    self.stack.push(Vec::new());
                    i += 1;
                }
                b')' => {
                    if self.stack.len() < 2 {
                        return Err(ParseError::Unbalanced);
                    }
                    let list = self.stack.pop().ok_or(ParseError::Unbalanced)?;
                    self.push(Token::List(list))?;
                    i += 1;
                }
                b'"' => {
                    let (text, next) = read_quoted(segment, i + 1)?;
                    self.push(Token::Str(text))?;
                    i = next;
                }
                b'{' => {
                    let (announced, next) = read_marker(segment, i)?;
                    if next != segment.len() {
                        return Err(ParseError::BadLiteral);
                    }
                    return Ok(Some(announced));
                }
                _ => {
                    let (text, next) = read_atom(segment, i)?;
                    self.push(Token::Atom(text))?;
                    i = next;
                }
            }
        }
        Ok(None)
    }

    /// Adds the bytes of a literal as a string token. NUL is refused (CHAR8 excludes it).
    pub(crate) fn push_literal(&mut self, bytes: &[u8]) -> Result<(), ParseError> {
        if bytes.contains(&0) {
            return Err(ParseError::BadByte);
        }
        self.push(Token::Str(String::from_utf8_lossy(bytes).into_owned()))
    }

    /// The tokens of the whole command. Errors: `Unbalanced` when a list is still open.
    pub(crate) fn finish(mut self) -> Result<Vec<Token>, ParseError> {
        if self.stack.len() != 1 {
            return Err(ParseError::Unbalanced);
        }
        self.stack.pop().ok_or(ParseError::Unbalanced)
    }
}

/// Reads a quoted string whose opening quote is just before `start`. Output: the text and the offset after
/// the closing quote.
fn read_quoted(segment: &[u8], start: usize) -> Result<(String, usize), ParseError> {
    let mut out: Vec<u8> = Vec::new();
    let mut i = start;
    loop {
        let byte = *segment.get(i).ok_or(ParseError::Unterminated)?;
        match byte {
            b'"' => return Ok((String::from_utf8_lossy(&out).into_owned(), i + 1)),
            b'\\' => {
                let escaped = *segment.get(i + 1).ok_or(ParseError::Unterminated)?;
                if escaped < 0x20 || escaped == 0x7f {
                    return Err(ParseError::BadByte);
                }
                out.push(escaped);
                i += 2;
            }
            b if b < 0x20 || b == 0x7f => return Err(ParseError::BadByte),
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
}

/// Reads an atom (with `[...]` sections kept inside it) starting at `start`.
fn read_atom(segment: &[u8], start: usize) -> Result<(String, usize), ParseError> {
    let mut i = start;
    while let Some(&byte) = segment.get(i) {
        if byte == b'[' {
            // A section: anything printable up to the closing bracket (spaces and parentheses included).
            let mut j = i + 1;
            loop {
                match segment.get(j) {
                    None => return Err(ParseError::Unterminated),
                    Some(b']') => break,
                    Some(b) if (0x20..=0x7e).contains(b) => j += 1,
                    Some(_) => return Err(ParseError::BadByte),
                }
            }
            i = j + 1;
        } else if byte == b' ' || byte == b'(' || byte == b')' {
            break;
        } else if is_atom_byte(byte) {
            i += 1;
        } else {
            return Err(ParseError::BadByte);
        }
    }
    let text = segment.get(start..i).unwrap_or_default();
    // Every byte was checked printable ASCII above.
    Ok((String::from_utf8_lossy(text).into_owned(), i))
}

/// Reads `{digits}` or `{digits+}` at `start`. Output: the announcement and the offset after `}`.
fn read_marker(segment: &[u8], start: usize) -> Result<(Announced, usize), ParseError> {
    let mut i = start + 1;
    let mut len: u64 = 0;
    let mut digits = 0usize;
    while let Some(&b) = segment.get(i) {
        if !b.is_ascii_digit() {
            break;
        }
        digits += 1;
        if digits > MAX_LITERAL_DIGITS {
            len = u64::MAX;
        } else {
            len = len.saturating_mul(10).saturating_add(u64::from(b - b'0'));
        }
        i += 1;
    }
    if digits == 0 {
        return Err(ParseError::BadLiteral);
    }
    let sync = if segment.get(i) == Some(&b'+') {
        i += 1;
        false
    } else {
        true
    };
    if segment.get(i) != Some(&b'}') {
        return Err(ParseError::BadLiteral);
    }
    Ok((Announced { len, sync, start }, i + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(line: &str) -> Result<Vec<Token>, ParseError> {
        let mut b = Builder::new();
        assert_eq!(b.feed(line.as_bytes())?, None);
        b.finish()
    }

    fn atom(s: &str) -> Token {
        Token::Atom(s.to_owned())
    }

    fn string(s: &str) -> Token {
        Token::Str(s.to_owned())
    }

    #[test]
    fn tokenizes_a_list_command() {
        assert_eq!(
            tokens("LIST \"\" \"*\""),
            Ok(vec![atom("LIST"), string(""), string("*")])
        );
        assert_eq!(
            tokens("STATUS INBOX (MESSAGES UIDNEXT)"),
            Ok(vec![
                atom("STATUS"),
                atom("INBOX"),
                Token::List(vec![atom("MESSAGES"), atom("UIDNEXT")])
            ])
        );
    }

    #[test]
    fn quoted_strings_unescape() {
        assert_eq!(
            tokens(r#"X "a\"b\\c""#),
            Ok(vec![atom("X"), string("a\"b\\c")])
        );
    }

    #[test]
    fn sections_keep_their_spaces_and_parentheses() {
        assert_eq!(
            tokens("UID FETCH 1:* (BODY.PEEK[HEADER.FIELDS (FROM TO)] UID)"),
            Ok(vec![
                atom("UID"),
                atom("FETCH"),
                atom("1:*"),
                Token::List(vec![
                    atom("BODY.PEEK[HEADER.FIELDS (FROM TO)]"),
                    atom("UID")
                ])
            ])
        );
    }

    #[test]
    fn announces_literals_at_the_end_of_a_segment() {
        let mut b = Builder::new();
        let announced = b.feed(b"LOGIN a {3}");
        assert_eq!(
            announced,
            Ok(Some(Announced {
                len: 3,
                sync: true,
                start: 8
            }))
        );
        assert_eq!(b.push_literal(b"pwd"), Ok(()));
        assert_eq!(b.feed(b""), Ok(None));
        assert_eq!(
            b.finish(),
            Ok(vec![atom("LOGIN"), atom("a"), string("pwd")])
        );
        let mut b = Builder::new();
        assert_eq!(
            b.feed(b"A {10+}").map(|a| a.map(|x| (x.len, x.sync))),
            Ok(Some((10, false)))
        );
    }

    #[test]
    fn a_huge_announcement_saturates_instead_of_overflowing() {
        let mut b = Builder::new();
        let a = b.feed(b"APPEND x {99999999999999999999999999}");
        assert_eq!(a.map(|a| a.map(|x| x.len)), Ok(Some(u64::MAX)));
        let mut b = Builder::new();
        let a = b.feed(b"APPEND x {1073741824}");
        assert_eq!(a.map(|a| a.map(|x| x.len)), Ok(Some(1_073_741_824)));
    }

    #[test]
    fn rejects_malformed_input() {
        assert_eq!(tokens("X \"open"), Err(ParseError::Unterminated));
        assert_eq!(tokens("X BODY[open"), Err(ParseError::Unterminated));
        assert_eq!(tokens("X (a"), Err(ParseError::Unbalanced));
        assert_eq!(tokens("X a)"), Err(ParseError::Unbalanced));
        assert_eq!(tokens("X \u{e9}"), Err(ParseError::BadByte));
        assert_eq!(tokens("X a\u{1}b"), Err(ParseError::BadByte));
        assert_eq!(tokens("X \"a\u{1}\""), Err(ParseError::BadByte));
        let mut b = Builder::new();
        assert_eq!(b.feed(b"X {abc}"), Err(ParseError::BadLiteral));
        assert_eq!(b.feed(b"X {3} tail"), Err(ParseError::BadLiteral));
        assert_eq!(b.feed(b"X {3"), Err(ParseError::BadLiteral));
        assert_eq!(b.push_literal(b"a\0b"), Err(ParseError::BadByte));
    }

    #[test]
    fn bounds_depth_and_token_count() {
        let deep = format!(
            "X {}{}",
            "(".repeat(MAX_DEPTH + 2),
            ")".repeat(MAX_DEPTH + 2)
        );
        assert_eq!(tokens(&deep), Err(ParseError::TooDeep));
        let many = format!("X {}", "a ".repeat(MAX_TOKENS + 1));
        assert_eq!(tokens(&many), Err(ParseError::TooMany));
    }

    #[test]
    fn tag_rules() {
        assert_eq!(split_tag(b"A1 NOOP"), Ok(("A1", &b"NOOP"[..])));
        assert_eq!(split_tag(b"A1"), Ok(("A1", &b""[..])));
        assert!(split_tag(b"").is_err());
        assert!(split_tag(b" NOOP").is_err());
        assert!(split_tag(b"+ NOOP").is_err());
        assert!(split_tag(b"a{b NOOP").is_err());
        assert!(split_tag(b"\xff NOOP").is_err());
        let long = format!("{} NOOP", "a".repeat(MAX_TAG + 1));
        assert!(split_tag(long.as_bytes()).is_err());
        let max = format!("{} NOOP", "a".repeat(MAX_TAG));
        assert!(split_tag(max.as_bytes()).is_ok());
    }

    #[test]
    fn never_panics_on_arbitrary_bytes() {
        // A cheap deterministic sweep (the proptest-style suite lives in tests/hostile_clients.rs).
        let mut seed: u32 = 1;
        for _ in 0..2000 {
            let mut line = Vec::new();
            for _ in 0..40 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                line.push((seed >> 24) as u8);
            }
            let mut b = Builder::new();
            let _ = b.feed(&line);
            let _ = split_tag(&line);
        }
    }
}
