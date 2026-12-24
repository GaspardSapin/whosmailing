//! Fallback extraction for address fields `mail-parser` cannot make sense of
//! (unclosed angle brackets, stray quotes, ...). Used only when the regular
//! parse yields no mailbox with an `@`.

use crate::Address;
use crate::address::build;

/// Characters trimmed from both ends of a salvaged token.
const TOKEN_TRIM: &[char] = &['<', '>', '"', '\'', '(', ')', ',', ';'];

/// Extracts at most one address from a raw field value.
///
/// The value is decoded as lossy UTF-8; the first `<…@…>` wins, else the first
/// token containing `@` (tokens split on whitespace, `,` and `;`, trimmed of
/// `<>"'(),;`). The result goes through the normal address normalization; the
/// display name is left empty. `rewritten` tells `build` that `value` held a bare
/// IPv6 literal that `rewrite_ipv6_literals` swapped (see `address.rs`).
pub(crate) fn salvage(value: &[u8], rewritten: bool) -> Option<Address> {
    if !value.contains(&b'@') {
        return None;
    }
    let text = String::from_utf8_lossy(value);
    let candidate = angle_candidate(&text).or_else(|| token_candidate(&text))?;
    build(None, candidate, rewritten)
}

/// First `<…>` span whose content contains an `@`.
fn angle_candidate(text: &str) -> Option<&str> {
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        let after = rest.get(open + 1..)?;
        let close = after.find('>')?;
        let inner = after.get(..close)?;
        if inner.contains('@') {
            return Some(inner);
        }
        rest = after.get(close + 1..)?;
    }
    None
}

/// First whitespace/`,;`-separated token containing an `@`, trimmed.
fn token_candidate(text: &str) -> Option<&str> {
    text.split(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .find(|token| token.contains('@'))
        .map(|token| token.trim_matches(TOKEN_TRIM))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(value: &[u8]) -> Option<String> {
        salvage(value, false).map(|a| a.addr())
    }

    #[test]
    fn unclosed_angle() {
        assert_eq!(
            addr(b"John <john@example.com").as_deref(),
            Some("john@example.com")
        );
    }

    #[test]
    fn angle_preferred_over_token() {
        assert_eq!(
            addr(b"x@y.z junk <A@B.com> more").as_deref(),
            Some("a@b.com")
        );
        assert_eq!(addr(b"<nope> <a@b.com>").as_deref(), Some("a@b.com"));
    }

    #[test]
    fn token_trimmed() {
        assert_eq!(addr(b"(\"a@b.com\");").as_deref(), Some("a@b.com"));
        assert_eq!(addr(b"foo,bar@baz.org;qux").as_deref(), Some("bar@baz.org"));
    }

    #[test]
    fn nothing_to_salvage() {
        assert_eq!(addr(b"no address here"), None);
        assert_eq!(addr(b""), None);
        assert_eq!(addr(b"<>@"), None);
        assert_eq!(addr(b"\xFF\xFE@"), Some("\u{FFFD}\u{FFFD}".to_owned()));
    }

    #[test]
    fn unsafe_candidates_are_dropped() {
        assert_eq!(addr(b"<\x1b]0;T\x07a@x.com"), None);
        assert_eq!(addr(b"<a@x\x1b[2J.com>"), None);
        assert_eq!(addr(b"a\x07@x.com"), None);
        assert_eq!(addr("<a@x\u{202e}.com>".as_bytes()), None);
        assert_eq!(addr("a@\u{200b}x.com".as_bytes()), None);
        assert_eq!(addr(b"<a@x.com>").as_deref(), Some("a@x.com"));
    }

    #[test]
    fn invalid_utf8_is_lossy() {
        let a = salvage(b"\xFFa@b.com", false);
        assert!(a.is_some_and(|a| a.domain == "b.com"));
    }
}
