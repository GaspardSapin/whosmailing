//! Address-list parsing: a thin wrapper over `mail-parser` plus WhosMailing's
//! normalization rules (spec 01 §4).

use crate::domain::{IPV6_LITERAL_HOST, normalize_host};
use crate::salvage::salvage;
use crate::sanitize::{has_unsafe_char, is_name_invisible};
use crate::{Address, cap_header};
use mail_parser::HeaderForm;
use std::borrow::Cow;
use std::net::Ipv6Addr;
use std::ops::ControlFlow;

/// Addresses longer than this (in bytes, after trimming) are rejected.
pub(crate) const MAX_ADDRESS_LEN: usize = 320;
/// [`parse_address_list`] and [`first_address`] return at most this many
/// addresses (after the input was capped to [`crate::MAX_HEADER_BYTES`]).
pub const MAX_ADDRESSES: usize = 1024;
/// Display names are truncated to this many chars.
pub(crate) const MAX_NAME_CHARS: usize = 256;

/// Parses an address-list field value (the bytes after the colon; folded
/// continuation lines allowed).
///
/// Groups are flattened and mailboxes returned in document order. Display
/// names are RFC 2047 decoded (legacy charsets included). Mailboxes without an
/// `@` are skipped, and so are mailboxes whose local part or host contains a
/// control character, a bidi control or a zero-width character. Display names
/// have bidi controls and zero-width characters removed. When `mail-parser` finds no mailbox with an `@` at all, a
/// salvage pass extracts the first address-looking token from the raw value
/// (at most one address).
///
/// A bare IPv6 literal host (`local@[IPv6:...]`) becomes the fixed host
/// [`crate::IPV6_LITERAL_HOST`]; the literal itself is not kept (the module's
/// private `rewrite_ipv6_literals` documents the design).
///
/// The value is capped to [`crate::MAX_HEADER_BYTES`] bytes (cut at a UTF-8
/// boundary) and at most [`MAX_ADDRESSES`] addresses are returned. Never panics.
///
/// ```
/// use whosmailing_headers::parse_address_list;
/// let list = parse_address_list(b"\"Doe, John\" <John@Example.com>, b@y.org");
/// assert_eq!(list.len(), 2);
/// assert_eq!(list[0].name, "Doe, John");
/// assert_eq!(list[0].addr(), "john@example.com");
/// ```
pub fn parse_address_list(value: &[u8]) -> Vec<Address> {
    let mut out = Vec::new();
    for_each_address(value, |address| {
        out.push(address);
        ControlFlow::Continue(())
    });
    out
}

/// First mailbox with a non-empty local part, parsed like
/// [`parse_address_list`] (`From` for received mail, `To` for sent mail).
/// Stops at the first match instead of normalizing the whole list. The value
/// is capped to [`crate::MAX_HEADER_BYTES`] bytes like in [`parse_address_list`].
///
/// ```
/// use whosmailing_headers::first_address;
/// let a = first_address(b"a@x.com, \"B\" <b@y.com>").unwrap();
/// assert_eq!(a.addr(), "a@x.com");
/// assert!(first_address(b"undisclosed-recipients:;").is_none());
/// ```
pub fn first_address(value: &[u8]) -> Option<Address> {
    let mut found = None;
    for_each_address(value, |address| {
        if address.local.is_empty() {
            ControlFlow::Continue(())
        } else {
            found = Some(address);
            ControlFlow::Break(())
        }
    });
    found
}

/// Drives `mail-parser` over `value` and feeds each normalized address to
/// `visit` in document order; falls back to [`salvage`] when no mailbox
/// carries an `@`. The input is capped to [`crate::MAX_HEADER_BYTES`] first and
/// the walk stops after [`MAX_ADDRESSES`] addresses were visited.
///
/// Bare IPv6 literals are replaced by fixed sentinels first, see
/// [`rewrite_ipv6_literals`]; a value without `[IPv6:` is parsed as is.
fn for_each_address(value: &[u8], mut visit: impl FnMut(Address) -> ControlFlow<()>) {
    let value = cap_header(value);
    if value.is_empty() {
        return;
    }
    let value = rewrite_ipv6_literals(value);
    let rewritten = matches!(value, Cow::Owned(_));
    let value = &*value;
    let mut saw_at = false;
    let mut visited = 0_usize;
    let parsed = HeaderForm::Addresses.parse(value);
    if let Some(list) = parsed.value().as_address() {
        for mailbox in list.mailboxes() {
            let Some(raw) = mailbox.address() else {
                continue;
            };
            if !raw.contains('@') {
                continue;
            }
            saw_at = true;
            if let Some(address) = build(mailbox.name(), raw, rewritten) {
                if visit(address).is_break() {
                    return;
                }
                visited += 1;
                if visited >= MAX_ADDRESSES {
                    return;
                }
            }
        }
    }
    if !saw_at && let Some(address) = salvage(value, rewritten) {
        let _ = visit(address);
    }
}

/// What a valid bare IPv6 literal is replaced by before `mail-parser` runs: an
/// ordinary IPv4 address literal (RFC 5737 TEST-NET-2 range), always the same
/// bytes. After parsing, an address whose host is this literal gets
/// [`IPV6_LITERAL_HOST`] (in [`build`]).
const IPV6_SENTINEL: &str = "[198.51.100.77]";

/// What a bare literal whose body is not an IPv6 address is replaced by: a
/// bracketed host that [`crate::canonical_host`] rejects (the last octet is
/// above 255), so the address is dropped exactly as an invalid literal was.
const IPV6_INVALID_SENTINEL: &str = "[198.51.100.256]";

/// Tag that opens an IPv6 address literal (RFC 5321 §4.1.3), any ASCII case.
const IPV6_TAG: &[u8] = b"IPv6:";

/// `value` with every bare IPv6 literal replaced by a fixed sentinel.
///
/// `mail-parser` reads the `:` of a bare `local@[IPv6:...]` as the end of a group
/// name and loses the address, while the IPv4 spelling (`local@[10.0.0.1]`) is
/// an ordinary addr-spec. So each IPv6 literal is parsed as if it were an IPv4
/// one: [`IPV6_SENTINEL`] when its body is a valid IPv6 address (`std::net`),
/// [`IPV6_INVALID_SENTINEL`] otherwise. The normal `mail-parser` path runs on
/// the result, and [`build`] maps the host [`IPV6_SENTINEL`] to
/// [`IPV6_LITERAL_HOST`]. The IPv6 spelling therefore behaves like the IPv4 one
/// whatever surrounds the literal (quotes, comments, routes, groups): there is
/// no second lexer to keep in step with `mail-parser`.
///
/// A literal is `[`, `IPv6:` (any ASCII case), bytes of `[0-9A-Fa-f:.]`, `]`.
/// It is found by one forward scan: after the tag the body is read while its
/// bytes are in that class, and the candidate is kept only if that stops on `]`.
/// The scan resumes at the byte that stopped it, and that byte is the first one
/// the next candidate could use (a `[`), so every byte is read a bounded number
/// of times. Text with other bytes between `[IPv6:` and `]` is not a literal
/// and `build` would reject it anyway, so it goes to `mail-parser` unchanged,
/// as does a value without a literal (the usual case): it is returned as is,
/// with no allocation.
///
/// # Nothing is ever written back from text
///
/// The first designs put the literal back after parsing, by replacing
/// placeholder text in the address and name that `mail-parser` returned. That
/// text is decoded (RFC 2047 words, quoted-pairs, folds, charsets whose output
/// depends on the placeholder LENGTH), so text the sender controls can spell a
/// placeholder, and no check of the decoded text proved otherwise (four
/// rounds of QA found a new way each time). Here nothing is replaced after
/// parsing, except the host of an address, once, by a constant. Display names,
/// local parts, comments and group names are never touched: a name that holds a
/// literal shows the sentinel text, and one that spells the sentinel keeps
/// the sender's (decoded) text.
///
/// Accepted consequences:
///
/// - every sender that writes an IPv6 literal host groups under the single host
///   [`IPV6_LITERAL_HOST`];
/// - a sender who spells the sentinel `[198.51.100.77]` (directly or through
///   decoded text) only relabels their OWN address as [`IPV6_LITERAL_HOST`]: an
///   address never gets the host of another mailbox, a name never gets text the
///   sender did not write for it;
/// - a sender who writes the host `[ipv6]` itself (which [`crate::canonical_host`]
///   accepts so that a returned address parses back to itself) likewise only
///   relabels their own address;
/// - the exact literal is lost, in names and comments too;
/// - a literal that only exists after decoding (`=?utf-8?Q?a=40=5BIPv6:::1=5D?=`,
///   `<a@[IPv6\:::1]>`, a fold inside it) gets the same fixed host in `build`
///   (an invalid body drops the address), so no `[IPv6:...]` host is ever returned;
/// - the 320-byte cap counts the address as RETURNED (`local@[ipv6]`), never the
///   literal that was written: a mailbox is not linked back to its literal;
/// - in a value that was rewritten, a mailbox whose local part (or route, which
///   `mail-parser` keeps in the local part) holds either sentinel text is dropped
///   (`"a[IPv6:::1]"@x.com`, `<@[IPv6:::1]:u@x.com>`, `a@[IPv6:::1]x@y.com`).
///   That includes the sender's own `"a[198.51.100.77]"@x.com` next to a literal.
///   Nothing is restored and nothing is linked, so different literals never merge.
///
/// The sentinels are longer than the shortest literal (`[IPv6:]`, 7 bytes), so
/// the value grows by at most a factor 2.3 (a 64 KiB value never gets past
/// 150 KiB), and the work is one scan plus one `mail-parser` run.
fn rewrite_ipv6_literals(value: &[u8]) -> Cow<'_, [u8]> {
    let mut out: Option<Vec<u8>> = None;
    let mut copied = 0_usize;
    let mut from = 0_usize;
    while let Some((start, end)) = next_ipv6_literal(value, from) {
        let out = out.get_or_insert_with(|| Vec::with_capacity(value.len() + value.len() / 2));
        out.extend_from_slice(value.get(copied..start).unwrap_or_default());
        let body = value
            .get(start + 1 + IPV6_TAG.len()..end - 1)
            .and_then(|body| std::str::from_utf8(body).ok());
        let valid = body.is_some_and(|body| body.parse::<Ipv6Addr>().is_ok());
        out.extend_from_slice(if valid {
            IPV6_SENTINEL.as_bytes()
        } else {
            IPV6_INVALID_SENTINEL.as_bytes()
        });
        copied = end;
        from = end;
    }
    match out {
        Some(mut out) => {
            out.extend_from_slice(value.get(copied..).unwrap_or_default());
            Cow::Owned(out)
        }
        None => Cow::Borrowed(value),
    }
}

/// `(start, end)` of the first IPv6 literal that starts at or after `from`.
fn next_ipv6_literal(value: &[u8], mut from: usize) -> Option<(usize, usize)> {
    while let Some(offset) = value
        .get(from..)
        .and_then(|r| r.iter().position(|&b| b == b'['))
    {
        let open = from + offset;
        let body = open + 1 + IPV6_TAG.len();
        let tagged = value
            .get(open + 1..body)
            .is_some_and(|tag| tag.eq_ignore_ascii_case(IPV6_TAG));
        if !tagged {
            from = open + 1;
            continue;
        }
        let mut end = body;
        while value
            .get(end)
            .is_some_and(|&b| b.is_ascii_hexdigit() || b == b':' || b == b'.')
        {
            end += 1;
        }
        if value.get(end) == Some(&b']') {
            return Some((open, end + 1));
        }
        // `end` is not a body byte: resume there (it may be a `[`).
        from = end;
    }
    None
}

/// Normalizes a raw address plus optional display name into an [`Address`].
/// Returns `None` when the address is rejected (no `@`, too long, empty).
///
/// `rewritten` is `true` when [`rewrite_ipv6_literals`] changed the value this
/// address comes from. Then a local part that holds either sentinel text is
/// dropped: that text is what a literal in the local part (`"a[IPv6:::1]"@x.com`,
/// a route `<@[IPv6:::1]:u@x.com>`, `a@[IPv6:::1]x@y.com`) was turned into, and
/// keeping it would merge senders that wrote different literals (or forge the
/// one who wrote the sentinel). A sender's own `"a[198.51.100.77]"@x.com` in
/// such a value is dropped too: accepted, nothing is linked back to the literal.
pub(crate) fn build(name: Option<&str>, raw: &str, rewritten: bool) -> Option<Address> {
    let (local, domain) = split_address(raw)?;
    if rewritten && (local.contains(IPV6_SENTINEL) || local.contains(IPV6_INVALID_SENTINEL)) {
        return None;
    }
    // A name equal to the address is dropped. The host of an IPv6 sender is the
    // fixed one, but the name of a rewritten literal shows the sentinel text, so
    // both spellings of the address count.
    let mut name = name.map_or_else(String::new, |name| normalize_name(name, &local, &domain));
    if domain == IPV6_LITERAL_HOST && equals_address(&name, &local, IPV6_SENTINEL) {
        name.clear();
    }
    Some(Address {
        name,
        local,
        domain,
    })
}

/// The longest host (in bytes) that [`split_address`] maps to a shorter fixed
/// one before the cap: a bracketed IPv6 literal, `[IPv6:` + 45 bytes + `]`, plus
/// room for trailing dots that are stripped.
const MAP_SLACK: usize = 64;

/// Maps the host of a bare IPv6 sender to [`IPV6_LITERAL_HOST`]: the sentinel
/// (a literal of the raw value, see [`rewrite_ipv6_literals`]) and a
/// `[IPv6:...]` host that only exists after decoding (`=?utf-8?Q?a=40=5BIPv6:::1=5D?=`,
/// `<a@[IPv6\:::1]>`, a fold inside the literal). `canonical_host` has already
/// checked the body of such a host, so an invalid one never gets here. Returns
/// whether `domain` is now the fixed host.
fn map_ipv6_host(domain: &mut String) -> bool {
    let literal = domain == IPV6_SENTINEL
        || (domain.starts_with('[')
            && domain
                .as_bytes()
                .get(1..1 + IPV6_TAG.len())
                .is_some_and(|tag| tag.eq_ignore_ascii_case(IPV6_TAG)));
    if literal {
        IPV6_LITERAL_HOST.clone_into(domain);
    }
    domain == IPV6_LITERAL_HOST
}

/// Trims, strips surrounding `<>`, enforces the length cap and splits on the
/// last `@`. Returns the lowercased local part and the canonical ASCII host
/// (UTS 46, see [`normalize_host`]); invalid IDNA rejects the address.
///
/// Returns `None` when the local part or the host holds a control character
/// (C0 incl. ESC and BEL, DEL, C1), a bidi control, an invisible character, a
/// variation selector or a non-ASCII space (see [`has_unsafe_char`]): such an
/// address is invalid, not
/// repaired, so it can never carry terminal escapes or reordering marks.
///
/// The cap applies to the input and again to the normalized `local@domain`:
/// Unicode lowercasing can grow a string (`İ` is 2 bytes, `i̇` is 3).
///
/// The host of a bare IPv6 sender is the fixed [`IPV6_LITERAL_HOST`] (see
/// [`map_ipv6_host`]) and the cap counts THAT address, as returned: a 320-byte
/// address with a short literal and a 321-byte one with a long literal are both
/// kept when `local@[ipv6]` fits, so the cap never reveals the length of the
/// literal the sender wrote.
pub(crate) fn split_address(raw: &str) -> Option<(String, String)> {
    let trimmed = raw
        .trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim();
    if trimmed.is_empty() || trimmed.len() > MAX_ADDRESS_LEN + MAP_SLACK {
        return None;
    }
    let at = trimmed.rfind('@')?;
    let local = trimmed.get(..at)?.trim();
    if has_unsafe_char(local) {
        return None;
    }
    let local = local.to_lowercase();
    let mut domain = normalize_host(trimmed.get(at + 1..)?)?;
    let written_len = if map_ipv6_host(&mut domain) {
        at + 1 + domain.len()
    } else {
        trimmed.len()
    };
    let normalized_len = if domain.is_empty() {
        local.len()
    } else {
        local.len() + 1 + domain.len()
    };
    if (local.is_empty() && domain.is_empty())
        || written_len > MAX_ADDRESS_LEN
        || normalized_len > MAX_ADDRESS_LEN
    {
        return None;
    }
    Some((local, domain))
}

/// Whitespace (and control characters) count as separators in names.
fn is_name_space(c: char) -> bool {
    c.is_whitespace() || c.is_control()
}

/// Applies the display-name rules: RFC 2047 decoding of leftover encoded
/// words, bidi controls and zero-width / invisible characters removed (so
/// `Pay<ZWSP>Pal` becomes `PayPal`), surrounding quotes removed, whitespace
/// and remaining control characters collapsed to single spaces, truncated to
/// [`MAX_NAME_CHARS`], dropped when equal (case-insensitive) to the address.
fn normalize_name(name: &str, local: &str, domain: &str) -> String {
    // mail-parser does not decode encoded words inside a quoted string
    // (RFC 2047 §5); real-world mailers put them there anyway.
    let decoded;
    let name = if name.contains("=?") && name.contains("?=") {
        decoded = decode_text(name);
        decoded.as_deref().unwrap_or(name)
    } else {
        name
    };

    // Removal (not replacement by a space) so that `a<ZWSP>b` cannot hide a
    // word boundary or imitate another name. ASCII names skip the scan.
    let stripped;
    let name = if !name.is_ascii() && name.chars().any(is_name_invisible) {
        stripped = name
            .chars()
            .filter(|&c| !is_name_invisible(c))
            .collect::<String>();
        stripped.as_str()
    } else {
        name
    };

    let mut text = name.trim_matches(is_name_space);
    while let Some(inner) = strip_quote_pair(text) {
        text = inner.trim_matches(is_name_space);
    }

    let mut out = String::with_capacity(text.len());
    for (index, word) in text
        .split(is_name_space)
        .filter(|word| !word.is_empty())
        .enumerate()
    {
        if index > 0 {
            out.push(' ');
        }
        out.push_str(word);
    }

    if let Some((cut, _)) = out.char_indices().nth(MAX_NAME_CHARS) {
        out.truncate(cut);
        let kept = out.trim_end_matches(is_name_space).len();
        out.truncate(kept);
    }

    if equals_address(&out, local, domain) {
        out.clear();
    }
    out
}

/// Removes one pair of matching surrounding `"` or `'`.
fn strip_quote_pair(text: &str) -> Option<&str> {
    ['"', '\'']
        .into_iter()
        .find_map(|quote| text.strip_prefix(quote)?.strip_suffix(quote))
}

/// Case-insensitive comparison of `name` with `local@domain` (or `local`),
/// without allocating.
fn equals_address(name: &str, local: &str, domain: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let lowered = name.chars().flat_map(char::to_lowercase);
    if domain.is_empty() {
        lowered.eq(local.chars())
    } else {
        // Fold the host as well, so the comparison ignores case for every host form
        // (an IPv4 literal, `[ipv6]`, or the sentinel `[198.51.100.77]`).
        let domain = domain.chars().flat_map(char::to_lowercase);
        lowered.eq(local.chars().chain(['@']).chain(domain))
    }
}

/// Decodes RFC 2047 encoded words in `text` with mail-parser's unstructured
/// text parser. `None` when the parser yields nothing usable.
fn decode_text(text: &str) -> Option<String> {
    let parsed = HeaderForm::Text.parse(text.as_bytes());
    let value = parsed.value();
    let decoded = value.as_text()?;
    (!decoded.is_empty()).then(|| decoded.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name_of(value: &[u8]) -> String {
        first_address(value).map(|a| a.name).unwrap_or_default()
    }

    #[test]
    fn split_address_rules() {
        assert_eq!(
            split_address(" <John.Doe@EXAMPLE.COM> "),
            Some(("john.doe".into(), "example.com".into()))
        );
        assert_eq!(
            split_address("\"a@b\"@c.com"),
            Some(("\"a@b\"".into(), "c.com".into()))
        );
        assert_eq!(
            split_address("a@[192.168.0.1]"),
            Some(("a".into(), "[192.168.0.1]".into()))
        );
        assert_eq!(split_address("no-at-sign"), None);
        assert_eq!(split_address("@"), None);
        assert_eq!(split_address("<>"), None);
        assert_eq!(split_address("foo@"), Some(("foo".into(), String::new())));
    }

    #[test]
    fn address_length_cap() {
        let ok = format!("{}@x.com", "a".repeat(MAX_ADDRESS_LEN - 6));
        assert_eq!(ok.len(), MAX_ADDRESS_LEN);
        assert!(split_address(&ok).is_some());
        let long = format!("{}@x.com", "a".repeat(MAX_ADDRESS_LEN - 5));
        assert!(split_address(&long).is_none());
        assert!(parse_address_list(long.as_bytes()).is_empty());
        // 'İ' (2 bytes) lowercases to "i̇" (3 bytes): 318 bytes in, 474 out.
        let growing = format!("{}@x.com", "İ".repeat(156));
        assert!(growing.len() <= MAX_ADDRESS_LEN);
        assert!(split_address(&growing).is_none());
    }

    #[test]
    fn name_quotes_and_whitespace() {
        assert_eq!(normalize_name("  'John   Doe' ", "j", "x.com"), "John Doe");
        assert_eq!(normalize_name("\"'Ann'\"", "a", "x.com"), "Ann");
        assert_eq!(normalize_name("A\tB\r\n C\u{0}D", "a", "x.com"), "A B C D");
        assert_eq!(normalize_name("\"", "a", "x.com"), "\"");
    }

    #[test]
    fn name_equal_to_address_dropped() {
        assert_eq!(normalize_name("A@B.com", "a", "b.com"), "");
        assert_eq!(normalize_name("'a@b.com'", "a", "b.com"), "");
        assert_eq!(normalize_name("a@b.co", "a", "b.com"), "a@b.co");
        assert_eq!(normalize_name("POSTMASTER", "postmaster", ""), "");
    }

    #[test]
    fn name_truncated_to_256_chars() {
        let long = "é".repeat(300);
        let out = normalize_name(&long, "a", "x.com");
        assert_eq!(out.chars().count(), MAX_NAME_CHARS);
        let spaced = format!("{} b", "a".repeat(MAX_NAME_CHARS - 1));
        let out = normalize_name(&spaced, "a", "x.com");
        assert_eq!(out.chars().count(), MAX_NAME_CHARS - 1);
    }

    #[test]
    fn encoded_names() {
        assert_eq!(name_of(b"=?UTF-8?B?w4lsb2RpZQ==?= <e@x.fr>"), "Élodie");
        assert_eq!(name_of(b"=?ISO-8859-1?Q?Andr=E9?= <a@b.com>"), "André");
        assert_eq!(name_of(b"=?UTF-8?Q?Jean_Pierre?= <j@p.fr>"), "Jean Pierre");
        assert_eq!(
            name_of(b"=?UTF-8?Q?Mar?= =?UTF-8?Q?ie?= <m@x.com>"),
            "Marie"
        );
        assert_eq!(name_of(b"\"=?UTF-8?B?w4lsb2RpZQ==?=\" <e@x.fr>"), "Élodie");
        assert_eq!(name_of(b"=?utf-8?q?caf=C3=A9?= <c@x.fr>"), "café");
        assert_eq!(
            name_of(b"=?UTF-8*fr?Q?Fran=C3=A7ois?= <f@x.fr>"),
            "François"
        );
    }

    #[test]
    fn broken_encodings_keep_address() {
        for value in [
            &b"=?X-UNKNOWN?Q?abc?= <a@x.com>"[..],
            b"=?UTF-8?B?@@@?= <a@x.com>",
            b"=?UTF-8?B?w4lsb2Rp <a@x.com>",
            b"=?UTF-8?Q?=E <a@x.com>",
        ] {
            let a = first_address(value);
            assert_eq!(a.map(|a| a.addr()).as_deref(), Some("a@x.com"), "{value:?}");
        }
        let latin1 = first_address(b"Andr\xE9 <a@x.com>");
        assert!(latin1.is_some_and(|a| a.name.contains("Andr") && a.addr() == "a@x.com"));
    }

    #[test]
    fn lists_and_groups() {
        let addrs =
            |v: &[u8]| -> Vec<String> { parse_address_list(v).iter().map(Address::addr).collect() };
        assert_eq!(addrs(b"a@x.com,\r\n\tb@y.com"), ["a@x.com", "b@y.com"]);
        assert_eq!(addrs(b"team: a@x.com, b@y.com;"), ["a@x.com", "b@y.com"]);
        assert!(addrs(b"undisclosed-recipients:;").is_empty());
        assert!(addrs(b"").is_empty());
        assert!(addrs(b"not an address").is_empty());
        assert!(addrs(b"MAILER-DAEMON").is_empty());
        assert_eq!(
            first_address(b"a@x.com; b@y.com")
                .map(|a| a.addr())
                .as_deref(),
            Some("a@x.com")
        );
    }

    #[test]
    fn simple_shapes() {
        let a = first_address(b"\"Doe, John\" <john@example.com>");
        assert!(a.is_some_and(|a| a.name == "Doe, John" && a.addr() == "john@example.com"));
        let a = first_address(b"John Doe <john@example.com>");
        assert!(a.is_some_and(|a| a.name == "John Doe"));
        let a = first_address(b"John\r\n Doe <j@x.com>");
        assert!(a.is_some_and(|a| a.name == "John Doe"));
        let a = first_address(b"\"a@b\" <c@d.com>");
        assert!(a.is_some_and(|a| a.name == "a@b" && a.addr() == "c@d.com"));
        let a = first_address(b"\"John \\\"JJ\\\" Doe\" <j@x.com>");
        assert!(a.is_some_and(|a| a.name == "John \"JJ\" Doe"));
        let a = first_address(b"\"a@b.com\" <a@b.com>");
        assert!(a.is_some_and(|a| a.name.is_empty()));
        let a = first_address(b"john@example.com (John Doe)");
        assert!(a.is_some_and(|a| a.addr() == "john@example.com"));
        let a = first_address(b"a@example.com.");
        assert!(a.is_some_and(|a| a.domain == "example.com"));
        let a = first_address(b"u@B\xC3\xBCcher.de");
        assert!(a.is_some_and(|a| {
            a.domain == "xn--bcher-kva.de"
                && a.registrable() == "xn--bcher-kva.de"
                && a.display_domain() == "bücher.de"
        }));
        let a = first_address(b"a@[192.168.0.1]");
        assert!(a.is_some_and(|a| a.domain == "[192.168.0.1]"));
    }

    /// Spec 01 §4 table: (value, expected addresses, expected first name).
    /// `None` for the name means "not checked".
    #[test]
    fn spec_table() {
        let cases: &[(&[u8], &[&str], Option<&str>)] = &[
            (b"john@example.com", &["john@example.com"], Some("")),
            (b"<john@example.com>", &["john@example.com"], Some("")),
            (
                b"\"Doe, John\" <john@example.com>",
                &["john@example.com"],
                Some("Doe, John"),
            ),
            (
                b"John Doe <john@example.com>",
                &["john@example.com"],
                Some("John Doe"),
            ),
            (
                b"J <John.Doe@EXAMPLE.COM>",
                &["john.doe@example.com"],
                Some("J"),
            ),
            (
                b"=?UTF-8?B?w4lsb2RpZQ==?= <e@x.fr>",
                &["e@x.fr"],
                Some("Élodie"),
            ),
            (
                b"=?ISO-8859-1?Q?Andr=E9?= <a@b.com>",
                &["a@b.com"],
                Some("André"),
            ),
            (
                b"=?UTF-8?Q?Jean_Pierre?= <j@p.fr>",
                &["j@p.fr"],
                Some("Jean Pierre"),
            ),
            (
                b"=?UTF-8?Q?Mar?= =?UTF-8?Q?ie?= <m@x.com>",
                &["m@x.com"],
                Some("Marie"),
            ),
            (
                b"\"=?UTF-8?B?w4lsb2RpZQ==?=\" <e@x.fr>",
                &["e@x.fr"],
                Some("Élodie"),
            ),
            (b"=?utf-8?q?caf=C3=A9?= <c@x.fr>", &["c@x.fr"], Some("café")),
            (b"=?X-UNKNOWN?Q?abc?= <a@x.com>", &["a@x.com"], None),
            (b"=?UTF-8?B?@@@?= <a@x.com>", &["a@x.com"], None),
            (b"John\r\n Doe <j@x.com>", &["j@x.com"], Some("John Doe")),
            (b"a@x.com,\r\n\tb@y.com", &["a@x.com", "b@y.com"], None),
            (
                b"a@x.com, \"B\" <b@y.com>",
                &["a@x.com", "b@y.com"],
                Some(""),
            ),
            (b"undisclosed-recipients:;", &[], None),
            (b"team: a@x.com, b@y.com;", &["a@x.com", "b@y.com"], None),
            (b"john@example.com (John Doe)", &["john@example.com"], None),
            (b"", &[], None),
            (b"not an address", &[], None),
            (b"John <john@example.com", &["john@example.com"], None),
            (b"\"a@b\" <c@d.com>", &["c@d.com"], Some("a@b")),
            (
                b"\"John \\\"JJ\\\" Doe\" <j@x.com>",
                &["j@x.com"],
                Some("John \"JJ\" Doe"),
            ),
            (b"\"a@b.com\" <a@b.com>", &["a@b.com"], Some("")),
            (b"'John Doe' <j@x.com>", &["j@x.com"], Some("John Doe")),
            (b"a@example.com.", &["a@example.com"], None),
            (b"a@[192.168.0.1]", &["a@[192.168.0.1]"], None),
            (b"MAILER-DAEMON", &[], None),
            (b"u@B\xC3\xBCcher.de", &["u@xn--bcher-kva.de"], None),
            (
                b"=?UTF-8*fr?Q?Fran=C3=A7ois?= <f@x.fr>",
                &["f@x.fr"],
                Some("François"),
            ),
        ];
        for &(value, expected, name) in cases {
            let list = parse_address_list(value);
            let got: Vec<String> = list.iter().map(Address::addr).collect();
            assert_eq!(got, expected, "value {:?}", String::from_utf8_lossy(value));
            let first = first_address(value);
            assert_eq!(
                first.as_ref().map(Address::addr).as_deref(),
                expected.first().copied(),
                "first of {:?}",
                String::from_utf8_lossy(value)
            );
            if let (Some(name), Some(first)) = (name, first) {
                assert_eq!(
                    first.name,
                    name,
                    "name of {:?}",
                    String::from_utf8_lossy(value)
                );
            }
        }
        // #28: Outlook-style semicolons, only the first address is specified.
        let first = first_address(b"a@x.com; b@y.com");
        assert_eq!(first.map(|a| a.addr()).as_deref(), Some("a@x.com"));
    }

    #[test]
    fn huge_header_is_linear() {
        // 64 KiB of addresses is within MAX_HEADER_BYTES but holds 7281 of them:
        // the list is cut at MAX_ADDRESSES (F4).
        let value = "a@x.com, ".repeat(64 * 1024 / 9);
        let list = parse_address_list(value.as_bytes());
        assert_eq!(list.len(), MAX_ADDRESSES);
        assert!(first_address(value.as_bytes()).is_some());
    }

    #[test]
    fn pseudo_random_bytes_never_panic() {
        // Deterministic xorshift over a byte alphabet biased towards syntax.
        const ALPHABET: &[u8] = b"=?QBqb_<>\"'(),;:@\\ \t\r\n.[]aZ9\xC3\xA9\xFF\x00";
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for round in 0..3000 {
            let len = (next() % 96) as usize + round % 3;
            let bytes: Vec<u8> = (0..len)
                .map(|_| {
                    let r = next();
                    if r % 4 == 0 {
                        (r >> 8) as u8
                    } else {
                        ALPHABET[(r >> 8) as usize % ALPHABET.len()]
                    }
                })
                .collect();
            let list = parse_address_list(&bytes);
            for a in &list {
                assert!(a.addr().len() <= MAX_ADDRESS_LEN + 1);
                assert!(a.name.chars().count() <= MAX_NAME_CHARS);
                let _ = a.registrable();
            }
            let _ = first_address(&bytes);
            let _ = crate::parse_date(&bytes);
            let _ = crate::split_header_block(&bytes);
            if let Ok(text) = std::str::from_utf8(&bytes) {
                let _ = crate::registrable_domain(text);
            }
        }
    }

    #[test]
    fn split_address_rejects_unsafe_chars() {
        for raw in [
            "a\u{1b}[31m@x.com",
            "\"\u{1b}[31mevil\"@x.com",
            "a@x\u{1b}[2J.com",
            "\u{7}a@x.com",
            "a\u{7f}@x.com",
            "a\u{85}b@x.com",
            "a\u{9f}@x.com",
            "a\u{0}@x.com",
            "a\u{202e}@x.com",
            "a\u{200b}@x.com",
            "a@x\u{202e}.com",
            "a@x\u{feff}.com",
            "a@[1.2.3.4\u{7}]",
        ] {
            assert_eq!(split_address(raw), None, "{raw:?}");
        }
        assert_eq!(
            split_address("é@bücher.de"),
            Some(("é".into(), "xn--bcher-kva.de".into()))
        );
    }

    #[test]
    fn bare_ipv6_literals_share_one_host_in_lists() {
        let addrs = |v: &str| -> Vec<String> {
            parse_address_list(v.as_bytes())
                .iter()
                .map(Address::addr)
                .collect()
        };
        assert_eq!(addrs("d@[IPv6:::1], e@x.com"), ["d@[ipv6]", "e@x.com"]);
        assert_eq!(
            addrs("a@x.com, d@[IPv6:::1], e@x.com"),
            ["a@x.com", "d@[ipv6]", "e@x.com"]
        );
        assert_eq!(
            addrs("d@[IPv6:::1], d2@[IPv6:::2]"),
            ["d@[ipv6]", "d2@[ipv6]"]
        );
        assert_eq!(
            addrs("x@[ipv6:2001:db8::1];y@z.com"),
            ["x@[ipv6]", "y@z.com"]
        );
        assert_eq!(
            addrs("\"q r\"@[IPv6:::1], e@x.com"),
            ["\"q r\"@[ipv6]", "e@x.com"]
        );
        // Inside angle brackets, a quoted name or a comment: the same result as the
        // IPv4 spelling would give.
        assert_eq!(addrs("<d@[IPv6:::1]>, e@x.com"), ["d@[ipv6]", "e@x.com"]);
        assert_eq!(
            addrs("\"d@[IPv6:::1]\" <e@x.com>, (c@[IPv6:::1]) f@x.com"),
            ["e@x.com", "f@x.com"]
        );
        // An invalid body is dropped, its neighbours stay.
        assert_eq!(addrs("a@[IPv6:1:2:3], b@x.com"), ["b@x.com"]);
        assert_eq!(addrs("a@[IPv6:12345::1], b@x.com"), ["b@x.com"]);
    }

    #[test]
    fn ipv6_host_is_a_fixed_point_and_never_suspicious() {
        let a = first_address(b"d@[IPv6:2001:db8::1]").unwrap();
        assert_eq!(a.domain, IPV6_LITERAL_HOST);
        assert_eq!(a.registrable(), IPV6_LITERAL_HOST);
        assert_eq!(a.display_domain(), IPV6_LITERAL_HOST);
        assert!(!a.is_suspicious());
        // The mapped address parses back to itself.
        let again = first_address(a.addr().as_bytes()).unwrap();
        assert_eq!(again, a);
        // Every spelling of every literal gives the same host.
        for v in [
            "d@[IPv6:::1]",
            "d@[ipv6:2001:DB8::ABCD]",
            "d@[IPV6:::ffff:1.2.3.4]",
            "d@[198.51.100.77]",
        ] {
            assert_eq!(
                first_address(v.as_bytes()).unwrap().addr(),
                "d@[ipv6]",
                "{v}"
            );
        }
    }

    #[test]
    fn ipv6_literal_follows_the_ipv4_spelling() {
        // The same header with `[10.0.0.1]` is the oracle (ipv6_oracle.rs
        // checks it over thousands of inputs); a few direct cases here. A
        // literal in a name or a comment shows as the sentinel text.
        let one = |v: &str| first_address(v.as_bytes()).map(|a| (a.name.clone(), a.addr()));
        let want = |name: &str, addr: &str| Some((name.to_owned(), addr.to_owned()));
        assert_eq!(
            one("d@[IPv6:::1] <x@y.com>"),
            want("d@[198.51.100.77]", "x@y.com")
        );
        assert_eq!(
            one("d@[IPv6:::1] n <x@y.com>"),
            want("d@[198.51.100.77] n", "x@y.com")
        );
        assert_eq!(one("d@[IPv6:::1](c)"), want("c", "d@[ipv6]"));
        assert_eq!(one("d@[10.0.0.1](c)"), want("c", "d@[10.0.0.1]"));
        assert_eq!(
            one("d@[IPv6:::1] <real@bank.com>"),
            want("d@[198.51.100.77]", "real@bank.com")
        );
        // A name that is the address is dropped like for IPv4, whatever the
        // case or the literal.
        assert_eq!(one("D@[iPv6:::A] <d@[iPv6:::A]>"), want("", "d@[ipv6]"));
        assert_eq!(one("D@[iPv6:::A] <d@[iPv6:::B]>"), want("", "d@[ipv6]"));
    }

    #[test]
    fn ipv6_literals_are_found_by_one_forward_scan() {
        let spans = |v: &str| {
            let (mut found, mut from) = (Vec::new(), 0);
            while let Some((start, end)) = next_ipv6_literal(v.as_bytes(), from) {
                found.push((start, end));
                from = end;
            }
            found
        };
        assert_eq!(spans("a@[IPv6:::1]"), [(2, 12)]);
        assert_eq!(spans("[ipv6:fe80::1.2.3.4][IPV6:]"), [(0, 20), (20, 27)]);
        // Not literals: other bytes in the body, no `]`, no tag.
        for text in [
            "a@[IPv6:\"](\" ",
            "a@[IPv6:::1",
            "a@[IPv6:::g]",
            "a@[IPv6 :::1]",
            "a@[10.0.0.1]",
            "[IPv6:",
        ] {
            assert!(spans(text).is_empty(), "{text:?}");
        }
        // A failed candidate does not hide a literal that starts right after it.
        assert_eq!(spans("[IPv6:[IPv6:::1]"), [(6, 16)]);
        assert!(spans("a@x.com, b@y.org").is_empty());
    }

    #[test]
    fn literals_are_swapped_for_two_fixed_sentinels() {
        let rewrite = |text: &str| {
            String::from_utf8(rewrite_ipv6_literals(text.as_bytes()).into_owned()).unwrap()
        };
        assert_eq!(
            rewrite("a@[IPv6:::1], b@[ipv6:2001:db8::1], c@[IPv6:1:2:3], d@[IPv6:]"),
            "a@[198.51.100.77], b@[198.51.100.77], c@[198.51.100.256], d@[198.51.100.256]"
        );
        // Whatever the text around, the sentinel bytes are the same.
        assert_eq!(
            rewrite("[IPv6:::2][IPv6:::3]"),
            "[198.51.100.77][198.51.100.77]"
        );
        // No literal: borrowed, nothing allocated.
        for text in [
            "a@x.com, b@y.org",
            "a@[IPv6:::1",
            "[IPv6:g]",
            "a@[10.0.0.1]",
        ] {
            assert!(
                matches!(rewrite_ipv6_literals(text.as_bytes()), Cow::Borrowed(_)),
                "{text:?}"
            );
        }
    }

    #[test]
    fn decoded_text_that_spells_the_sentinel_only_relabels_its_own_address() {
        // Names, comments and local parts are never rewritten: a decoded
        // `[0.0.0.0]`, or a decoded sentinel, stays text.
        for input in [
            "=?utf-8?Q?=5B0.0.0.0=5D?= <x@y.com>, z@[IPv6:::1]",
            "=?utf-8?B?WzAuMC4wLjBd?= <x@y.com>, z@[IPv6:::1]",
            "\"[0\\.0.0.0]\" <x@y.com>, z@[IPv6:::1]",
            "x@y.com ([0\\.0.0.0]), z@[IPv6:::1]",
        ] {
            let got = parse_address_list(input.as_bytes());
            assert_eq!(got.len(), 2, "{input:?}: {got:?}");
            assert_eq!(got[1].domain, "[ipv6]", "{input:?}");
            assert_eq!(got[0].name, "[0.0.0.0]", "{input:?}");
            assert_eq!(got[0].domain, "y.com", "{input:?}");
        }
        // The sentinel spelled by an encoded word is the sender's own text.
        let got =
            parse_address_list(b"=?utf-8?Q?a=40=5B198.51.100.77=5D?= (c), z@[IPv6:::1], k@y.com");
        assert_eq!(
            got.iter().map(Address::addr).collect::<Vec<_>>(),
            ["a@[ipv6]", "z@[ipv6]", "k@y.com"]
        );
        // An address never gets the host of another mailbox.
        let got = parse_address_list(b"=?utf-8?Q?a=40=5B0.9.0.1=5D?= (c), z@[IPv6:::1]");
        assert_eq!(got[0].addr(), "a@[0.9.0.1]");
    }

    #[test]
    fn a_literal_that_only_exists_after_decoding_gets_the_fixed_host() {
        // Round 10 (R9-1): no `[IPv6:...]` host survives, whatever way it was spelled.
        let hosts = |v: &str| {
            parse_address_list(v.as_bytes())
                .iter()
                .map(Address::addr)
                .collect::<Vec<_>>()
        };
        assert_eq!(hosts("=?utf-8?Q?a=40=5BIPv6:::1=5D?= (c)"), ["a@[ipv6]"]);
        assert_eq!(hosts("<a@[IPv6\\:::1]>"), ["a@[ipv6]"]);
        // An invalid decoded body is dropped, its neighbours stay.
        assert_eq!(
            hosts("=?utf-8?Q?a=40=5BIPv6:::zz=5D?=, z@x.com"),
            ["z@x.com"]
        );
        // `[ipv6]` spelled by the sender relabels only their own address.
        assert_eq!(hosts("a@[ipv6], b@x.com"), ["a@[ipv6]", "b@x.com"]);
    }

    #[test]
    fn the_cap_counts_the_address_as_returned() {
        // Round 10 (R9-2): `local@[ipv6]` is what is counted, never the written literal.
        let at = |local: usize, host: &str| {
            parse_address_list(format!("{}@{host}", "a".repeat(local)).as_bytes()).len()
        };
        assert_eq!(at(313, "[IPv6:::]"), 1); // 313 + 7 = 320
        assert_eq!(at(314, "[IPv6:::]"), 0);
        let long = "[IPv6:2001:0db8:0000:0000:0000:ff00:0042:8329]";
        assert_eq!(at(274, long), 1); // 321 written, 281 returned
        assert_eq!(at(314, long), 0);
        // Other hosts keep the plain rule.
        assert_eq!(at(310, "[1.2.3.4]"), 1);
        assert_eq!(at(311, "[1.2.3.4]"), 0);
    }

    #[test]
    fn a_name_equal_to_the_returned_address_is_dropped() {
        // Round 10 (R9-3): both `a@[ipv6]` and the sentinel form of the address.
        for name in ["a@[ipv6]", "A@[IPv6]", "\"a@[ipv6]\"", "a@[IPv6:::2]"] {
            let got = parse_address_list(format!("{name} <a@[IPv6:::1]>").as_bytes());
            assert_eq!(got.len(), 1, "{name}");
            assert_eq!(got[0].name, "", "{name}");
        }
        let got = parse_address_list(b"b@[ipv6] <a@[IPv6:::1]>");
        assert_eq!(got[0].name, "b@[ipv6]");
    }

    #[test]
    fn a_rewritten_value_drops_a_local_part_that_holds_sentinel_text() {
        // Round 10 (R9-4). `mail-parser` keeps a route in the local part
        // (`<@[10.0.0.1]:u@x.com>` is `@[10.0.0.1]:u`), so a route with a literal is dropped too.
        let addrs = |v: &str| {
            parse_address_list(v.as_bytes())
                .iter()
                .map(Address::addr)
                .collect::<Vec<_>>()
        };
        for dropped in [
            "\"a[IPv6:::1]\"@x.com",
            "\"a[IPv6:1:2:3]\"@x.com",
            "<@[IPv6:::1]:u@x.com>",
            "a@[IPv6:::1]x@y.com",
            "\"a[198.51.100.77]\"@x.com, z@[IPv6:::1]",
        ] {
            let got = addrs(&format!("{dropped}, k@y.com"));
            assert!(
                got.iter().all(|a| !a.contains("198.51.100.")),
                "{dropped}: {got:?}"
            );
            assert!(got.contains(&"k@y.com".to_owned()), "{dropped}: {got:?}");
        }
        assert_eq!(addrs("\"a[IPv6:::1]\"@x.com, k@[IPv6:::2]"), ["k@[ipv6]"]);
        // Not rewritten: the sender's own sentinel text is plain text.
        assert_eq!(addrs("\"a[198.51.100.77]\"@x.com").len(), 1);
    }

    #[test]
    fn ipv6_literal_edge_cases_do_not_panic() {
        for text in [
            "@[IPv6:",
            "a@[IPv6:",
            "a@[IPv6:]",
            "[IPv6:::1]",
            "@[IPv6:::1]",
            ", @[IPv6:::1]",
            "\"@[IPv6:::1]",
            "\"\\",
            "(\\",
            "a@[IPv6:::1",
            "a@[IPv6:::1]]]@[IPv6:::1]",
            "\"a\"@[IPv6:\u{e9}::1]",
            "[0.0.0.0][IPv6:::1][0.0.[IPv6:::2]",
        ] {
            let _ = parse_address_list(text.as_bytes());
            let _ = first_address(text.as_bytes());
        }
    }

    #[test]
    fn unsafe_addresses_are_dropped_from_lists() {
        // mail-parser path.
        let list = parse_address_list(b"\"\x1b[31mevil\"@x.com, ok@y.com");
        let got: Vec<String> = list.iter().map(Address::addr).collect();
        assert_eq!(got, ["ok@y.com"]);
        assert!(first_address(b"a@x\x1b[2J.com").is_none());
        assert!(first_address("a@x\u{202e}.com".as_bytes()).is_none());
        // Salvage path (unclosed angle bracket).
        assert!(first_address(b"John <\x1b]0;T\x07a@x.com").is_none());
        assert!(first_address(b"John <a\x07@x.com").is_none());
        assert_eq!(
            first_address(b"John <a@x.com").map(|a| a.addr()).as_deref(),
            Some("a@x.com")
        );
    }

    #[test]
    fn name_strips_bidi_and_invisible() {
        let clean = |name: &str| normalize_name(name, "a", "x.com");
        assert_eq!(clean("Pay\u{200B}Pal"), "PayPal");
        assert_eq!(clean("\u{202E}Alice\u{202C}"), "Alice");
        assert_eq!(
            clean("A\u{2066}l\u{2069}\u{200E}\u{200F}\u{61C}ice"),
            "Alice"
        );
        assert_eq!(clean("\u{FEFF}Bob\u{2060}\u{AD}"), "Bob");
        assert_eq!(clean("a\u{200C}\u{200D}b c"), "ab c");
        // Removal happens before quote stripping and the address comparison.
        assert_eq!(clean("\u{200B}\"Ann\"\u{200B}"), "Ann");
        assert_eq!(clean("A\u{200B}@x.com"), "");
        // Controls still separate words; nothing control-like survives.
        assert_eq!(clean("A\u{1b}[31mB\u{7}C"), "A [31mB C");
        assert!(!clean("x\u{85}y\u{7f}z").chars().any(char::is_control));
        assert_eq!(clean("\u{200B}\u{202E}"), "");
    }

    #[test]
    fn names_from_headers_are_cleaned() {
        assert_eq!(name_of("\"Pay\u{200B}Pal\" <a@x.com>".as_bytes()), "PayPal");
        // RFC 2047: "\u{202E}Eve" as UTF-8 base64.
        assert_eq!(name_of(b"=?UTF-8?B?4oCuRXZl?= <a@x.com>"), "Eve");
    }

    #[test]
    fn first_address_skips_empty_local() {
        let a = first_address(b"<@x.com>, b@y.com");
        assert_eq!(a.map(|a| a.addr()).as_deref(), Some("b@y.com"));
    }
}
