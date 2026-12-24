//! A bounds-checked cursor over one buffered response: the tokenizer of `parse.rs` and `labels.rs`.
//!
//! Every method uses `get`, never indexing, and fails with [`Malformed`] instead of panicking. A cursor carries
//! the per-response skipping budget (spec 04 section 5.4: list depth at most 8, at most 4 KiB skipped outside
//! literals), so an unknown item cannot make the parser walk a hostile structure.

/// The response does not follow the grammar the parser accepts: the caller counts it as skipped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Malformed;

/// Parenthesized lists nested deeper than this are refused while skipping an unknown item.
pub(crate) const MAX_SKIP_DEPTH: u8 = 8;
/// Bytes an unknown item may span outside literals.
pub(crate) const MAX_SKIP_BYTES: usize = 4096;
/// Most digits of a number token (`u64::MAX` has 20).
pub(crate) const MAX_NUMBER_DIGITS: usize = 20;

/// A read position in a buffered response.
#[derive(Clone, Debug)]
pub(crate) struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
    /// Bytes still allowed to be skipped outside literals.
    skip_budget: usize,
}

impl<'a> Cursor<'a> {
    /// A cursor at the start of `data`.
    pub(crate) fn new(data: &'a [u8]) -> Cursor<'a> {
        Cursor {
            data,
            pos: 0,
            skip_budget: MAX_SKIP_BYTES,
        }
    }

    /// The same cursor with a different budget of skippable bytes outside literals (spec 06 section 6.4: the
    /// structure walk needs more than the 4 KiB of an unknown `FETCH` item, the envelope of a `message/rfc822`
    /// has its own 16 KiB).
    pub(crate) fn with_skip_budget(mut self, budget: usize) -> Cursor<'a> {
        self.skip_budget = budget;
        self
    }

    /// Bytes still allowed to be skipped outside literals.
    pub(crate) fn skip_budget(&self) -> usize {
        self.skip_budget
    }

    /// Bytes consumed so far (the offset of the cursor in the response).
    pub(crate) fn pos(&self) -> usize {
        self.pos
    }

    /// The byte under the cursor, if any.
    pub(crate) fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    /// The unread tail.
    pub(crate) fn rest(&self) -> &'a [u8] {
        self.data.get(self.pos..).unwrap_or_default()
    }

    /// Moves past `n` bytes (never beyond the end).
    fn advance(&mut self, n: usize) {
        self.pos = self.pos.saturating_add(n).min(self.data.len());
    }

    /// Consumes one byte equal to `byte`.
    pub(crate) fn expect(&mut self, byte: u8) -> Result<(), Malformed> {
        if self.peek() == Some(byte) {
            self.advance(1);
            Ok(())
        } else {
            Err(Malformed)
        }
    }

    /// Consumes `prefix` when the cursor is on it, ASCII case-insensitively.
    pub(crate) fn eat_ignore_case(&mut self, prefix: &[u8]) -> bool {
        let matches = self
            .rest()
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix));
        if matches {
            self.advance(prefix.len());
        }
        matches
    }

    /// Reads the bytes up to (not including) the first byte for which `stop` is true, at most `max` bytes.
    ///
    /// Errors: [`Malformed`] when the token is longer than `max` or the buffer ends first.
    pub(crate) fn take_until(
        &mut self,
        max: usize,
        stop: impl Fn(u8) -> bool,
    ) -> Result<&'a [u8], Malformed> {
        let rest = self.rest();
        let len = rest.iter().position(|&b| stop(b)).ok_or(Malformed)?;
        if len > max {
            return Err(Malformed);
        }
        let token = rest.get(..len).ok_or(Malformed)?;
        self.advance(len);
        Ok(token)
    }

    /// Reads a number token: 1 to 20 ASCII digits, as `u128` (so 20 digits never overflow).
    ///
    /// Errors: [`Malformed`] when the cursor is not on a digit or the token has more than 20 digits.
    pub(crate) fn number(&mut self) -> Result<u128, Malformed> {
        let rest = self.rest();
        let len = rest.iter().take_while(|b| b.is_ascii_digit()).count();
        if len == 0 || len > MAX_NUMBER_DIGITS {
            return Err(Malformed);
        }
        let mut value: u128 = 0;
        for &b in rest.get(..len).ok_or(Malformed)? {
            value = value * 10 + u128::from(b - b'0');
        }
        self.advance(len);
        Ok(value)
    }

    /// Reads a quoted string and returns its raw content (between the quotes, escapes not resolved) and whether
    /// it holds a backslash escape.
    ///
    /// Errors: [`Malformed`] on an unterminated string, a control byte, a bare `\` before anything but `"` or `\`.
    pub(crate) fn quoted(&mut self) -> Result<(&'a [u8], bool), Malformed> {
        self.expect(b'"')?;
        let rest = self.rest();
        let mut escaped = false;
        let mut i = 0;
        loop {
            match rest.get(i).copied().ok_or(Malformed)? {
                b'"' => break,
                b'\\' => {
                    escaped = true;
                    if !matches!(rest.get(i + 1), Some(b'"' | b'\\')) {
                        return Err(Malformed);
                    }
                    i += 2;
                }
                b if b < 0x20 || b == 0x7F => return Err(Malformed),
                _ => i += 1,
            }
        }
        let content = rest.get(..i).ok_or(Malformed)?;
        self.advance(i + 1);
        Ok((content, escaped))
    }

    /// Reads a literal: `{n}` CRLF then `n` bytes, and returns the bytes.
    ///
    /// Errors: [`Malformed`] when the announcement is not exactly `{digits}` CRLF or fewer than `n` bytes follow.
    pub(crate) fn literal(&mut self) -> Result<&'a [u8], Malformed> {
        self.expect(b'{')?;
        let n = usize::try_from(self.number()?).map_err(|_| Malformed)?;
        self.expect(b'}')?;
        self.expect(b'\r')?;
        self.expect(b'\n')?;
        let body = self.rest().get(..n).ok_or(Malformed)?;
        self.advance(n);
        Ok(body)
    }

    /// Skips one value of an item that is not interpreted: an atom, number, quoted string, literal, `NIL` or a
    /// parenthesized list of values.
    ///
    /// Errors: [`Malformed`] when the value is not well formed, lists nest deeper than [`MAX_SKIP_DEPTH`] or
    /// more than [`MAX_SKIP_BYTES`] bytes outside literals were skipped in this response.
    pub(crate) fn skip_value(&mut self) -> Result<(), Malformed> {
        self.skip_depth(0)
    }

    fn skip_depth(&mut self, depth: u8) -> Result<(), Malformed> {
        match self.peek().ok_or(Malformed)? {
            b'(' => {
                if depth >= MAX_SKIP_DEPTH {
                    return Err(Malformed);
                }
                self.charge(1)?;
                self.advance(1);
                if self.peek() == Some(b')') {
                    self.charge(1)?;
                    self.advance(1);
                    return Ok(());
                }
                loop {
                    self.skip_depth(depth + 1)?;
                    match self.peek() {
                        Some(b' ') => {
                            self.charge(1)?;
                            self.advance(1);
                        }
                        Some(b')') => {
                            self.charge(1)?;
                            self.advance(1);
                            return Ok(());
                        }
                        _ => return Err(Malformed),
                    }
                }
            }
            b'"' => {
                let before = self.pos;
                self.quoted()?;
                self.charge(self.pos - before)
            }
            b'{' => {
                // The announcement counts, the literal bytes do not.
                let before = self.pos;
                let body_len = self.literal()?.len();
                self.charge(self.pos - before - body_len)
            }
            _ => {
                let token =
                    self.take_until(MAX_SKIP_BYTES, |b| matches!(b, b' ' | b')' | b'\r'))?;
                if token.is_empty() || token.iter().any(|&b| !is_atom_byte(b)) {
                    return Err(Malformed);
                }
                self.charge(token.len())
            }
        }
    }

    /// Spends `n` bytes of the skipping budget.
    fn charge(&mut self, n: usize) -> Result<(), Malformed> {
        self.skip_budget = self.skip_budget.checked_sub(n).ok_or(Malformed)?;
        Ok(())
    }
}

/// A byte allowed in an unquoted atom: printable ASCII except the IMAP specials `( ) { " %` and `*`'s
/// wildcard role is ignored here (an atom may hold it, the parser never gives it a meaning).
pub(crate) fn is_atom_byte(b: u8) -> bool {
    (0x21..=0x7E).contains(&b) && !matches!(b, b'(' | b')' | b'{' | b'"')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_have_at_most_twenty_digits() {
        assert_eq!(Cursor::new(b"123 ").number(), Ok(123));
        assert_eq!(
            Cursor::new(b"18446744073709551615").number(),
            Ok(u128::from(u64::MAX))
        );
        assert_eq!(
            Cursor::new(b"99999999999999999999").number(),
            Ok(99_999_999_999_999_999_999)
        );
        assert_eq!(
            Cursor::new(b"100000000000000000000").number(),
            Err(Malformed)
        );
        assert_eq!(Cursor::new(b"x").number(), Err(Malformed));
        assert_eq!(Cursor::new(b"").number(), Err(Malformed));
    }

    #[test]
    fn quoted_strings_report_escapes() {
        let mut c = Cursor::new(b"\"abc\" rest");
        assert_eq!(c.quoted(), Ok((&b"abc"[..], false)));
        assert_eq!(c.peek(), Some(b' '));
        let mut c = Cursor::new(b"\"a\\\"b\\\\\"");
        assert_eq!(c.quoted(), Ok((&b"a\\\"b\\\\"[..], true)));
        assert_eq!(Cursor::new(b"\"abc").quoted(), Err(Malformed));
        assert_eq!(Cursor::new(b"\"a\\nb\"").quoted(), Err(Malformed));
        assert_eq!(Cursor::new(b"\"a\nb\"").quoted(), Err(Malformed));
        assert_eq!(Cursor::new(b"\"a\\").quoted(), Err(Malformed));
    }

    #[test]
    fn literals_need_their_bytes() {
        assert_eq!(Cursor::new(b"{3}\r\nabcdef").literal(), Ok(&b"abc"[..]));
        assert_eq!(Cursor::new(b"{0}\r\n").literal(), Ok(&b""[..]));
        assert_eq!(Cursor::new(b"{4}\r\nabc").literal(), Err(Malformed));
        assert_eq!(Cursor::new(b"{3}\nabc").literal(), Err(Malformed));
        assert_eq!(Cursor::new(b"{3} abc").literal(), Err(Malformed));
        assert_eq!(Cursor::new(b"{}\r\n").literal(), Err(Malformed));
        assert_eq!(
            Cursor::new(b"{99999999999999999999}\r\nabc").literal(),
            Err(Malformed)
        );
    }

    #[test]
    fn skipping_handles_every_value_shape() {
        for ok in [
            &b"123)"[..],
            b"NIL)",
            b"\"x y\")",
            b"{2}\r\nab)",
            b"(1 2 (3 4) \"s\" {1}\r\nx)",
            b"() ",
            b"(a)",
        ] {
            let mut c = Cursor::new(ok);
            assert_eq!(c.skip_value(), Ok(()), "{:?}", String::from_utf8_lossy(ok));
        }
        for bad in [
            &b"("[..],
            b"(1",
            b"(1 2",
            b"(1  2)",
            b"\"x",
            b"{5}\r\nab",
            b"",
            b")",
        ] {
            let mut c = Cursor::new(bad);
            assert_eq!(
                c.skip_value(),
                Err(Malformed),
                "{:?}",
                String::from_utf8_lossy(bad)
            );
        }
    }

    #[test]
    fn nesting_is_bounded_at_eight() {
        let nested = |n: usize| {
            let mut s = "(".repeat(n);
            s.push('1');
            s.push_str(&")".repeat(n));
            s
        };
        assert_eq!(Cursor::new(nested(8).as_bytes()).skip_value(), Ok(()));
        assert_eq!(
            Cursor::new(nested(9).as_bytes()).skip_value(),
            Err(Malformed)
        );
        assert_eq!(
            Cursor::new(nested(100).as_bytes()).skip_value(),
            Err(Malformed)
        );
    }

    #[test]
    fn skipped_bytes_outside_literals_are_budgeted() {
        // 3,000 digits is not a number token but an atom: it spends 3,000 bytes of the 4,096.
        let atom = "7".repeat(3000);
        let mut c = Cursor::new(atom.as_bytes());
        // The atom has no terminator: the buffer end counts as Malformed (the parser always ends in CRLF).
        assert_eq!(c.skip_value(), Err(Malformed));
        let text = format!("{atom} {atom}\r\n");
        let mut c = Cursor::new(text.as_bytes());
        assert_eq!(c.skip_value(), Ok(()));
        c.expect(b' ').unwrap();
        assert_eq!(
            c.skip_value(),
            Err(Malformed),
            "second atom overruns the budget"
        );
        // A literal's bytes are free.
        let big = format!("{{5000}}\r\n{}", "x".repeat(5000));
        let mut c = Cursor::new(big.as_bytes());
        assert_eq!(c.skip_value(), Ok(()));
    }

    #[test]
    fn the_skip_budget_can_be_replaced_and_read_back() {
        let atom = "7".repeat(3000);
        let text = format!("{atom} {atom}\r\n");
        let mut c = Cursor::new(text.as_bytes()).with_skip_budget(10_000);
        assert_eq!(c.skip_budget(), 10_000);
        assert_eq!(c.skip_value(), Ok(()));
        assert_eq!(c.skip_budget(), 7_000);
        assert_eq!(c.pos(), 3000);
        c.expect(b' ').unwrap();
        assert_eq!(c.skip_value(), Ok(()));
        // A small budget refuses what the default accepts.
        let mut c = Cursor::new(text.as_bytes()).with_skip_budget(100);
        assert_eq!(c.skip_value(), Err(Malformed));
    }

    #[test]
    fn case_insensitive_prefix() {
        let mut c = Cursor::new(b"fEtCh (");
        assert!(c.eat_ignore_case(b"FETCH"));
        assert!(!c.eat_ignore_case(b"FETCH"));
        assert_eq!(c.peek(), Some(b' '));
    }
}
