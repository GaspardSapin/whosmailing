//! Host normalization and registrable-domain extraction (Public Suffix List).

use crate::sanitize::has_unsafe_char;
use idna::uts46::{AsciiDenyList, DnsLength, Hyphens, Uts46};
use std::borrow::Cow;
use std::net::{Ipv4Addr, Ipv6Addr};

/// ASCII characters UTS 46 must refuse in a host: `UseSTD3ASCIIRules=true`
/// (everything except letters, digits, hyphen and dot) with the underscore
/// allowed on top, as on the ASCII fast path (`_dmarc`, `a_b.example.com`).
/// Unlike `idna::domain_to_ascii` (no deny list), this also applies to the
/// characters UTS 46 *produces* by mapping (U+FF20 gives `@`, U+2474 gives
/// `(1)`, U+00A8 gives a space), so no code point can smuggle punctuation
/// into a host.
const HOST_DENY_LIST: AsciiDenyList = AsciiDenyList::new(true, "!\"#$%&'()*+,/:;<=>?@[\\]^`{|}~");

/// The host of every address whose host was a bare IPv6 address literal
/// (`local@[IPv6:2001:db8::1]`): one fixed value for all of them, whatever the
/// literal (the exact literal is not kept). It is its own registrable domain
/// ([`registrable_domain`]), is never suspicious ([`crate::is_suspicious_host`])
/// and is accepted by [`canonical_host`] as is, so an address that carries it
/// parses back to itself. A UI can use it to label these senders.
///
/// A sender who writes `[ipv6]` (or the sentinel text) as a host only relabels their
/// own address with it, the same accepted consequence as for a real literal.
///
/// ```
/// use whosmailing_headers::{IPV6_LITERAL_HOST, first_address};
/// let a = first_address(b"d@[IPv6:2001:db8::1]").unwrap();
/// assert_eq!(a.domain, IPV6_LITERAL_HOST);
/// assert_eq!(a.registrable(), IPV6_LITERAL_HOST);
/// assert!(!a.is_suspicious());
/// ```
pub const IPV6_LITERAL_HOST: &str = "[ipv6]";

/// Registrable domain of `host` via the Public Suffix List (`psl::domain_str`,
/// ICANN and private sections, compiled in).
///
/// Returns a subslice of `host`. Falls back to the host itself (minus any
/// trailing dots) when the PSL has no answer: single label (`localhost`), bare
/// public suffix (`com`), IP literal (`[192.168.0.1]`), dotted IPv4 address,
/// or an otherwise unknown shape. ASCII case is ignored for the lookup
/// (`NEWS.BBC.CO.UK` → `BBC.CO.UK`); the fast path is a lowercase host, as
/// [`crate::Address::domain`] always is.
///
/// ```
/// use whosmailing_headers::registrable_domain;
/// assert_eq!(registrable_domain("news.bbc.co.uk"), "bbc.co.uk");
/// assert_eq!(registrable_domain("user.github.io"), "user.github.io");
/// assert_eq!(registrable_domain("localhost"), "localhost");
/// ```
pub fn registrable_domain(host: &str) -> &str {
    let host = host.trim_end_matches('.');
    if host.is_empty() || host.starts_with('[') || is_ipv4_like(host) {
        return host;
    }
    let found = if host.bytes().any(|b| b.is_ascii_uppercase()) {
        // The PSL lookup is case-sensitive; look up an ASCII-lowercased copy
        // (same byte length) and map the suffix back onto `host`.
        let lowered = host.as_bytes().to_ascii_lowercase();
        psl::domain(&lowered).map(|domain| domain.as_bytes().len())
    } else {
        psl::domain(host.as_bytes()).map(|domain| domain.as_bytes().len())
    };
    match found {
        Some(len) if len > 0 => host
            .len()
            .checked_sub(len)
            .and_then(|start| host.get(start..))
            .unwrap_or(host),
        _ => host,
    }
}

/// A host whose last label is all ASCII digits is an IP address (no TLD is
/// numeric); the PSL would otherwise return its last two octets.
fn is_ipv4_like(host: &str) -> bool {
    let last = host.rsplit('.').next().unwrap_or(host);
    !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit())
}

/// Normalizes the host of an address: the UTS 46 canonical ASCII form of
/// [`canonical_host`] (trims whitespace, strips trailing dots, lowercases,
/// converts Unicode labels to Punycode). Valid IP literals (`[...]`) are kept
/// verbatim.
///
/// Returns `None` when the host is not a valid mail host shape (see
/// [`canonical_host`]: LDH bytes only, bracketed text must be an IP literal),
/// when the host contains a control character (C0, DEL, C1),
/// a bidi control, an invisible character (any Cf character included), a
/// variation selector or a non-ASCII space, and when it is not valid IDNA: such
/// a host is invalid, not repaired.
pub(crate) fn normalize_host(host: &str) -> Option<String> {
    canonical_host(host)
}

/// `true` when a label of `host` starts with the ACE prefix `xn--` (any ASCII
/// case): such a host must go through IDNA validation even though it is ASCII.
pub(crate) fn has_ace_label(host: &str) -> bool {
    host.split('.').any(|label| {
        label
            .as_bytes()
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"xn--"))
    })
}

/// Canonical form of a host, the key that groups spellings of one domain.
///
/// Same input rules as the host of an address: edge whitespace and trailing
/// dots are removed, and a host with a control, bidi, invisible,
/// variation-selector or non-ASCII-space character is rejected.
///
/// A bracketed host (`[...]`) is an address literal (RFC 5321 §4.1.3): it is
/// accepted only when its content is an IPv4 address (`[192.168.0.1]`) or
/// `IPv6:` followed by an IPv6 address (`[IPv6:2001:db8::1]`, tag matched
/// case-insensitively), and is then kept verbatim (its case is not changed).
/// The one other accepted text is [`IPV6_LITERAL_HOST`], exactly: the host that
/// [`crate::parse_address_list`] gives to the address of an IPv6 literal, so
/// that this address parses back to itself. Any other bracketed text is
/// rejected: it would otherwise skip IDNA, case folding and the look-alike
/// check.
///
/// Any other host goes through UTS 46 (`idna`, non-transitional processing,
/// STD3 ASCII rules with the underscore allowed, hyphens and DNS length not
/// checked, like browsers do for non-strict lookups): case folding, Unicode
/// normalization and mapping (full-width letters, ideographic dots, ...), then
/// Punycode. The result is always ASCII, so `bücher.de`, `BÜCHER.DE` and
/// `xn--bcher-kva.de` give the same key.
///
/// Every byte of the result is in `[a-z0-9._-]` and no label is empty (the
/// trailing dot is removed; a leading dot or `a..b` gives `None`). So `a b.com`, `a/b.com`, `a＠b.com` (U+FF20) or `⑴.com` (maps to `(1)`) are
/// rejected, and what [`display_host`] shows for the result never holds a
/// space or ASCII punctuation other than `.`, `-` and `_`.
///
/// Returns `None` for a host that is invalid IDNA (a malformed `xn--` label,
/// a code point UTS 46 disallows, a bidi or joiner rule violation), for a host
/// whose decoded form would hold an unsafe character (an `xn--` label that
/// encodes a zero-width joiner, for example) or a non-LDH ASCII character
/// (`xn--a b-dma.com`).
///
/// ```
/// use whosmailing_headers::canonical_host;
/// assert_eq!(canonical_host("Bücher.DE.").as_deref(), Some("xn--bcher-kva.de"));
/// assert_eq!(canonical_host("XN--BCHER-KVA.de").as_deref(), Some("xn--bcher-kva.de"));
/// assert_eq!(canonical_host("Example.COM").as_deref(), Some("example.com"));
/// assert_eq!(canonical_host("[192.168.0.1]").as_deref(), Some("[192.168.0.1]"));
/// assert_eq!(canonical_host("[ipv6]").as_deref(), Some("[ipv6]"));
/// assert_eq!(canonical_host("xn--.com"), None);
/// assert_eq!(canonical_host("a b.com"), None);
/// assert_eq!(canonical_host("[not an ip]"), None);
/// ```
pub fn canonical_host(host: &str) -> Option<String> {
    let host = host.trim().trim_end_matches('.');
    if has_unsafe_char(host) {
        return None;
    }
    if host.starts_with('[') {
        return (host == IPV6_LITERAL_HOST || is_ip_literal(host)).then(|| host.to_owned());
    }
    if host.is_ascii() && !has_ace_label(host) {
        let lowered = host.to_ascii_lowercase();
        return is_ldh_host(&lowered).then_some(lowered);
    }
    let ascii = Uts46::new()
        .to_ascii(
            host.as_bytes(),
            HOST_DENY_LIST,
            Hyphens::Allow,
            DnsLength::Ignore,
        )
        .ok()?;
    let ascii = ascii.trim_end_matches('.');
    // Defense in depth for the deny list: the result must be a clean LDH host.
    if !is_ldh_host(ascii) {
        return None;
    }
    // What the canonical host displays as must be as clean as what was accepted:
    // a Punycode label can encode a joiner, another invisible character, or a
    // space or punctuation mark that the deny list never saw (it only checks
    // the ASCII text, not what a label decodes to).
    let (unicode, result) = idna::domain_to_unicode(ascii);
    if result.is_err() || has_unsafe_char(&unicode) || has_non_ldh_ascii(&unicode) {
        return None;
    }
    Some(ascii.to_owned())
}

/// `true` for the bytes a canonical host may hold: lowercase letters, digits,
/// `.`, `-` and `_`.
fn is_ldh_byte(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_')
}

/// `true` when every byte of `host` (already lowercase, trailing dots removed)
/// is a [`is_ldh_byte`] byte and no label is empty.
///
/// Empty labels (a leading dot or `..`) are invalid in RFC 5321 / RFC 1035 and
/// rejected; the empty host stays valid (an address without a host).
fn is_ldh_host(host: &str) -> bool {
    host.bytes().all(is_ldh_byte) && !host.starts_with('.') && !host.contains("..")
}

/// `true` when `text` holds an ASCII character that a canonical host never
/// has: anything but a lowercase letter, digit, `.`, `-` or `_`.
fn has_non_ldh_ascii(text: &str) -> bool {
    text.bytes().any(|b| b.is_ascii() && !is_ldh_byte(b))
}

/// `true` when `host` is `[` + IPv4 address + `]` or `[` + `IPv6:` (any case)
/// + IPv6 address + `]`, parsed by `std::net`.
fn is_ip_literal(host: &str) -> bool {
    let Some(inner) = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    else {
        return false;
    };
    match inner.get(..5) {
        Some(tag) if tag.eq_ignore_ascii_case("IPv6:") => inner
            .get(5..)
            .is_some_and(|ip| ip.parse::<Ipv6Addr>().is_ok()),
        _ => inner.parse::<Ipv4Addr>().is_ok(),
    }
}

/// Unicode form of a host for display (`xn--bcher-kva.de` shows as
/// `bücher.de`). ASCII hosts without an `xn--` label, IP literals and hosts
/// that do not decode cleanly are returned unchanged.
///
/// This is only a rendering helper: it does not judge the host. A UI that
/// shows the result must also call [`crate::is_suspicious_host`] and show the
/// canonical (Punycode) form when it returns `true`, as browsers do.
///
/// ```
/// use whosmailing_headers::display_host;
/// assert_eq!(display_host("xn--bcher-kva.de"), "bücher.de");
/// assert_eq!(display_host("news.example.com"), "news.example.com");
/// ```
pub fn display_host(host: &str) -> Cow<'_, str> {
    if (host.is_ascii() && !has_ace_label(host)) || host.starts_with('[') {
        return Cow::Borrowed(host);
    }
    let (unicode, result) = idna::domain_to_unicode(host);
    if result.is_err() || has_unsafe_char(&unicode) || has_non_ldh_ascii(&unicode) {
        return Cow::Borrowed(host);
    }
    Cow::Owned(unicode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn psl_cases() {
        let cases = [
            ("notifications.apple.com", "apple.com"),
            ("bbc.co.uk", "bbc.co.uk"),
            ("news.bbc.co.uk", "bbc.co.uk"),
            ("email.amazon.com", "amazon.com"),
            ("impots.gouv.fr", "impots.gouv.fr"),
            ("amazon.co.jp", "amazon.co.jp"),
            ("user.github.io", "user.github.io"),
            ("localhost", "localhost"),
            ("com", "com"),
            ("", ""),
            ("bücher.de", "bücher.de"),
            ("mail.bücher.de", "bücher.de"),
        ];
        for (host, expected) in cases {
            assert_eq!(registrable_domain(host), expected, "host {host:?}");
        }
    }

    #[test]
    fn ip_hosts_fall_back_to_host() {
        assert_eq!(registrable_domain("[192.168.0.1]"), "[192.168.0.1]");
        assert_eq!(
            registrable_domain("[IPv6:2001:db8::1]"),
            "[IPv6:2001:db8::1]"
        );
        assert_eq!(registrable_domain("10.0.0.1"), "10.0.0.1");
    }

    #[test]
    fn uppercase_host_matched_case_insensitively() {
        assert_eq!(registrable_domain("NEWS.BBC.CO.UK"), "BBC.CO.UK");
        assert_eq!(registrable_domain("Mail.Bücher.DE"), "Bücher.DE");
        assert_eq!(registrable_domain("COM"), "COM");
    }

    #[test]
    fn trailing_dot_ignored() {
        assert_eq!(registrable_domain("www.example.com."), "example.com");
        assert_eq!(registrable_domain("..."), "");
    }

    #[test]
    fn odd_shapes_do_not_panic() {
        for host in [
            ".",
            "a..b",
            ".com",
            "a.",
            "-.-",
            "😀.😀",
            "[",
            "]",
            "a@b",
            " ",
        ] {
            let out = registrable_domain(host);
            assert!(host.contains(out), "{host:?} -> {out:?}");
        }
    }

    #[test]
    fn normalize_host_rules() {
        let n = |host: &str| normalize_host(host);
        assert_eq!(n(" Example.COM. ").as_deref(), Some("example.com"));
        assert_eq!(n("Bücher.DE").as_deref(), Some("xn--bcher-kva.de"));
        assert_eq!(n("bücher.de").as_deref(), n("XN--BCHER-KVA.de").as_deref());
        assert_eq!(
            n("[IPv6:2001:DB8::1]").as_deref(),
            Some("[IPv6:2001:DB8::1]")
        );
        assert_eq!(n("XN--BCHER-KVA.de").as_deref(), Some("xn--bcher-kva.de"));
        assert_eq!(n("").as_deref(), Some(""));
    }

    #[test]
    fn normalize_host_rejects_unsafe_chars() {
        for host in [
            "x\u{1b}[2J.com",
            "x\u{7}.com",
            "a\u{0}.com",
            "a\u{7f}.com",
            "a\u{85}b.com",
            "a\u{9f}.com",
            "a\tb.com",
            "ex\u{202e}ample.com",
            "ex\u{200b}ample.com",
            "ex\u{200d}ample.com",
            "\u{feff}example.com",
            "ex\u{ad}ample.com",
            "ex\u{2060}ample.com",
            "ex\u{2066}ample.com",
            "ex\u{61c}ample.com",
            "[1.2.3.4\u{1b}]",
            "[1.2.3.4\u{200e}]",
        ] {
            assert_eq!(normalize_host(host), None, "host {host:?}");
        }
        // Edge whitespace is trimmed before the check, as before.
        assert_eq!(
            normalize_host("\t example.com \r\n").as_deref(),
            Some("example.com")
        );
    }
}
