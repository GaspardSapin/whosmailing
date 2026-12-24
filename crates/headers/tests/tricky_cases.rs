//! QA table of `docs/specs/01-core-model.md` §4 (34 named rows), written from the spec only,
//! followed by extra adversarial cases (`x01_*` ...).
//!
//! Every row is its own `#[test]` so a failure names the exact row. Assertion messages print the
//! input and the full parsed output.

use std::time::{Duration, Instant};

use whosmailing_headers::{Address, first_address, parse_address_list};

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

fn show(input: &[u8]) -> String {
    format!("{:?}", String::from_utf8_lossy(input))
}

/// Asserts that `a` is the mailbox `expected` (`local@domain`, split on the LAST `@`).
#[track_caller]
fn assert_mailbox(a: &Address, expected: &str) {
    let (local, domain) = expected.rsplit_once('@').unwrap_or((expected, ""));
    assert_eq!(
        (a.local.as_str(), a.domain.as_str()),
        (local, domain),
        "mailbox mismatch: got {a:?}, expected {expected:?}"
    );
    assert_eq!(a.addr(), expected, "addr() mismatch for {a:?}");
}

/// Parses `input` and asserts exactly one mailbox came out; returns it.
#[track_caller]
fn single(input: &[u8]) -> Address {
    let got = parse_address_list(input);
    assert_eq!(
        got.len(),
        1,
        "input {}: expected exactly 1 address, got {got:?}",
        show(input)
    );
    got.into_iter().next().unwrap()
}

/// Parses `input` and returns the `addr()` of every mailbox, in order.
fn addrs(input: &[u8]) -> Vec<String> {
    parse_address_list(input)
        .iter()
        .map(Address::addr)
        .collect()
}

#[track_caller]
fn assert_list(input: &[u8], expected: &[&str]) {
    let got = parse_address_list(input);
    let got_addrs: Vec<String> = got.iter().map(Address::addr).collect();
    assert_eq!(
        got_addrs,
        expected,
        "input {}: address list mismatch, full output {got:?}",
        show(input)
    );
}

#[track_caller]
fn assert_first(input: &[u8], expected: &str) -> Address {
    let got = first_address(input);
    let a = got.unwrap_or_else(|| {
        panic!(
            "input {}: first_address returned None, expected {expected:?} (list = {:?})",
            show(input),
            parse_address_list(input)
        )
    });
    assert_mailbox(&a, expected);
    a
}

#[track_caller]
fn assert_name(a: &Address, expected: &str) {
    assert_eq!(a.name, expected, "name mismatch for {a:?}");
}

// ---------------------------------------------------------------------------------------------
// §4 table, rows 1..=34
// ---------------------------------------------------------------------------------------------

/// Row 1.
#[test]
fn bare_address() {
    let a = single(b"john@example.com");
    assert_mailbox(&a, "john@example.com");
    assert_name(&a, "");
}

/// Row 2.
#[test]
fn angle_only() {
    let a = single(b"<john@example.com>");
    assert_mailbox(&a, "john@example.com");
    assert_name(&a, "");
}

/// Row 3.
#[test]
fn quoted_name_with_comma() {
    let a = single(br#""Doe, John" <john@example.com>"#);
    assert_mailbox(&a, "john@example.com");
    assert_name(&a, "Doe, John");
}

/// Row 4.
#[test]
fn unquoted_name() {
    let a = single(b"John Doe <john@example.com>");
    assert_mailbox(&a, "john@example.com");
    assert_name(&a, "John Doe");
}

/// Row 5.
#[test]
fn uppercase_normalized() {
    let a = single(b"J <John.Doe@EXAMPLE.COM>");
    assert_mailbox(&a, "john.doe@example.com");
    assert_name(&a, "J");
}

/// Row 6.
#[test]
fn b_encoded_utf8_name() {
    let a = single(b"=?UTF-8?B?w4lsb2RpZQ==?= <e@x.fr>");
    assert_mailbox(&a, "e@x.fr");
    assert_name(&a, "\u{c9}lodie");
}

/// Row 7.
#[test]
fn q_encoded_latin1_name() {
    let a = single(b"=?ISO-8859-1?Q?Andr=E9?= <a@b.com>");
    assert_mailbox(&a, "a@b.com");
    assert_name(&a, "Andr\u{e9}");
}

/// Row 8.
#[test]
fn q_underscore_is_space() {
    let a = single(b"=?UTF-8?Q?Jean_Pierre?= <j@p.fr>");
    assert_mailbox(&a, "j@p.fr");
    assert_name(&a, "Jean Pierre");
}

/// Row 9.
#[test]
fn adjacent_encoded_words_joined() {
    let a = single(b"=?UTF-8?Q?Mar?= =?UTF-8?Q?ie?= <m@x.com>");
    assert_mailbox(&a, "m@x.com");
    assert_name(&a, "Marie");
}

/// Row 10.
#[test]
fn encoded_word_inside_quotes() {
    let a = single(br#""=?UTF-8?B?w4lsb2RpZQ==?=" <e@x.fr>"#);
    assert_mailbox(&a, "e@x.fr");
    assert_name(&a, "\u{c9}lodie");
}

/// Row 11.
#[test]
fn lowercase_charset_token() {
    let a = single(b"=?utf-8?q?caf=C3=A9?= <c@x.fr>");
    assert_mailbox(&a, "c@x.fr");
    assert_name(&a, "caf\u{e9}");
}

/// Row 12.
#[test]
fn unknown_charset() {
    let input = b"=?X-UNKNOWN?Q?abc?= <a@x.com>";
    let a = single(input);
    assert_mailbox(&a, "a@x.com");
    assert_first(input, "a@x.com");
}

/// Row 13.
#[test]
fn invalid_base64() {
    let input = b"=?UTF-8?B?@@@?= <a@x.com>";
    let a = single(input);
    assert_mailbox(&a, "a@x.com");
    assert_first(input, "a@x.com");
}

/// Row 14.
#[test]
fn raw_8bit_latin1() {
    let a = single(b"Andr\xE9 <a@x.com>");
    assert_mailbox(&a, "a@x.com");
    assert!(
        a.name.contains("Andr"),
        "name should contain \"Andr\", got {a:?}"
    );
}

/// Row 15.
#[test]
fn folded_crlf_in_name() {
    let a = single(b"John\r\n Doe <j@x.com>");
    assert_mailbox(&a, "j@x.com");
    assert_name(&a, "John Doe");
}

/// Row 16.
#[test]
fn folded_after_comma() {
    assert_list(b"a@x.com,\r\n\tb@y.com", &["a@x.com", "b@y.com"]);
}

/// Row 17.
#[test]
fn multiple_recipients_first() {
    let input = br#"a@x.com, "B" <b@y.com>"#;
    let got = parse_address_list(input);
    assert_list(input, &["a@x.com", "b@y.com"]);
    assert_name(&got[0], "");
    assert_name(&got[1], "B");
    assert_first(input, "a@x.com");
}

/// Row 18.
#[test]
fn empty_group() {
    let input = b"undisclosed-recipients:;";
    assert_list(input, &[]);
    assert_eq!(first_address(input), None);
}

/// Row 19.
#[test]
fn group_with_members() {
    assert_list(b"team: a@x.com, b@y.com;", &["a@x.com", "b@y.com"]);
}

/// Row 20.
#[test]
fn comment_after_address() {
    let a = single(b"john@example.com (John Doe)");
    assert_mailbox(&a, "john@example.com");
}

/// Row 21.
#[test]
fn empty_value() {
    assert_list(b"", &[]);
    assert_eq!(first_address(b""), None);
}

/// Row 22.
#[test]
fn garbage_no_at() {
    assert_list(b"not an address", &[]);
    assert_eq!(first_address(b"not an address"), None);
}

/// Row 23.
#[test]
fn unclosed_angle_salvaged() {
    let input = b"John <john@example.com";
    assert_first(input, "john@example.com");
    assert!(
        addrs(input).iter().any(|a| a == "john@example.com"),
        "list should contain john@example.com, got {:?}",
        parse_address_list(input)
    );
}

/// Row 24.
#[test]
fn at_sign_in_quoted_name() {
    let a = single(br#""a@b" <c@d.com>"#);
    assert_mailbox(&a, "c@d.com");
    assert_name(&a, "a@b");
}

/// Row 25.
#[test]
fn escaped_quote_in_name() {
    let a = single(br#""John \"JJ\" Doe" <j@x.com>"#);
    assert_mailbox(&a, "j@x.com");
    assert_name(&a, "John \"JJ\" Doe");
}

/// Row 26.
#[test]
fn name_equal_to_address_dropped() {
    let a = single(br#""a@b.com" <a@b.com>"#);
    assert_mailbox(&a, "a@b.com");
    assert_name(&a, "");
}

/// Row 27.
#[test]
fn single_quoted_name() {
    let a = single(b"'John Doe' <j@x.com>");
    assert_mailbox(&a, "j@x.com");
    assert_name(&a, "John Doe");
}

/// Row 28.
#[test]
fn semicolon_separated_outlook() {
    assert_first(b"a@x.com; b@y.com", "a@x.com");
}

/// Row 29.
#[test]
fn trailing_dot_host() {
    let a = single(b"a@example.com.");
    assert_eq!(a.domain, "example.com", "host mismatch: {a:?}");
    assert_eq!(
        a.registrable(),
        "example.com",
        "registrable mismatch: {a:?}"
    );
}

/// Row 30.
#[test]
fn ip_literal_host() {
    let a = single(b"a@[192.168.0.1]");
    assert_eq!(a.domain, "[192.168.0.1]", "host mismatch: {a:?}");
    assert_eq!(
        a.registrable(),
        "[192.168.0.1]",
        "registrable mismatch: {a:?}"
    );
}

/// Row 31.
#[test]
fn local_only_mailer_daemon() {
    assert_list(b"MAILER-DAEMON", &[]);
    assert_eq!(first_address(b"MAILER-DAEMON"), None);
}

/// Row 32.
#[test]
fn unicode_host_kept() {
    let a = single("u@B\u{fc}cher.de".as_bytes());
    assert_eq!(a.domain, "xn--bcher-kva.de", "host mismatch: {a:?}");
    assert_eq!(
        a.registrable(),
        "xn--bcher-kva.de",
        "registrable mismatch: {a:?}"
    );
    assert_eq!(
        a.display_domain(),
        "b\u{fc}cher.de",
        "display mismatch: {a:?}"
    );
}

/// 64 KiB of `a@x.com, ` repeated (7282 repetitions = 65 538 bytes, no truncated tail).
fn huge_64k_input() -> (Vec<u8>, usize) {
    let unit = b"a@x.com, ";
    let reps = 65_536usize.div_ceil(unit.len());
    (unit.repeat(reps), reps)
}

/// Row 33. Spec bound: < 50 ms. The bound is enforced as-is in release builds; debug builds
/// compile this crate at opt-level 0 (only dependencies get opt-level 3), so the debug bound is
/// 10x looser. Best of 3 runs to remove first-touch/allocator noise.
#[test]
fn huge_header_64k() {
    let (input, _) = huge_64k_input();
    let limit = if cfg!(debug_assertions) {
        Duration::from_millis(500)
    } else {
        Duration::from_millis(50)
    };
    let mut best = Duration::MAX;
    for _ in 0..3 {
        let t = Instant::now();
        let out = parse_address_list(&input);
        let el = t.elapsed();
        std::hint::black_box(out);
        best = best.min(el);
    }
    assert!(
        best < limit,
        "parse_address_list(64 KiB) took {best:?} (limit {limit:?})"
    );
    let t = Instant::now();
    let first = first_address(&input);
    let el = t.elapsed();
    assert!(
        el < limit,
        "first_address(64 KiB) took {el:?} (limit {limit:?})"
    );
    assert_mailbox(&first.expect("first_address must find a@x.com"), "a@x.com");
}

/// Row 33 (completeness): nothing is silently dropped from a long list, up to the
/// `MAX_ADDRESSES` cap (F4).
#[test]
fn huge_header_64k_all_addresses_returned() {
    let (input, reps) = huge_64k_input();
    let got = parse_address_list(&input);
    let expected = reps.min(whosmailing_headers::MAX_ADDRESSES);
    assert_eq!(
        got.len(),
        expected,
        "expected {expected} addresses from the 64 KiB list ({reps} present)"
    );
    assert!(
        got.iter().all(|a| a.addr() == "a@x.com"),
        "every entry must be a@x.com"
    );
}

/// Row 34.
#[test]
fn rfc2231_language_tag() {
    let a = single(b"=?UTF-8*fr?Q?Fran=C3=A7ois?= <f@x.fr>");
    assert_mailbox(&a, "f@x.fr");
    assert_name(&a, "Fran\u{e7}ois");
}

// ---------------------------------------------------------------------------------------------
// Extra adversarial cases (beyond the 34 rows; each derives from a §4 normalization rule)
// ---------------------------------------------------------------------------------------------

/// Display-name spoofing: an address-looking quoted name must never win over the real address.
#[test]
fn x01_display_name_spoof_angle_in_quotes() {
    let input = br#""<ceo@bank.com>" <attacker@evil.com>"#;
    let a = single(input);
    assert_mailbox(&a, "attacker@evil.com");
    assert_first(input, "attacker@evil.com");
}

/// "whitespace collapsed": tabs and runs of spaces become one space.
#[test]
fn x02_name_whitespace_collapsed() {
    let a = single(b"\"John \t   Doe\" <j@x.com>");
    assert_name(&a, "John Doe");
}

/// "trimmed": whitespace inside the quotes at both ends is removed.
#[test]
fn x03_name_inner_padding_trimmed() {
    let a = single(br#""   John Doe   " <j@x.com>"#);
    assert_name(&a, "John Doe");
}

/// "truncated to 256 chars": counted in chars, never cut inside a multi-byte sequence.
#[test]
fn x04_name_truncated_256_chars_two_byte() {
    let input = format!("\"{}\" <a@x.com>", "\u{e9}".repeat(300));
    let a = single(input.as_bytes());
    assert_mailbox(&a, "a@x.com");
    assert_eq!(
        a.name.chars().count(),
        256,
        "name must be truncated to 256 chars: {}",
        a.name.len()
    );
    assert!(a.name.chars().all(|c| c == '\u{e9}'));
}

/// Same with 4-byte scalars (byte-index slicing would panic or yield 64 chars).
#[test]
fn x05_name_truncated_256_chars_four_byte() {
    let input = format!("\"{}\" <a@x.com>", "\u{1F600}".repeat(300));
    let a = single(input.as_bytes());
    assert_eq!(a.name.chars().count(), 256);
    assert!(a.name.chars().all(|c| c == '\u{1F600}'));
}

/// A name of exactly 256 chars is kept whole.
#[test]
fn x06_name_exactly_256_chars_kept() {
    let name = "n".repeat(256);
    let input = format!("\"{name}\" <a@x.com>");
    let a = single(input.as_bytes());
    assert_name(&a, &name);
}

/// "Address > 320 bytes → rejected": 320 bytes is accepted.
#[test]
fn x07_address_320_bytes_accepted() {
    let addr = format!("{}@x.com", "a".repeat(314));
    assert_eq!(addr.len(), 320);
    let a = single(addr.as_bytes());
    assert_mailbox(&a, &addr);
}

/// "Address > 320 bytes → rejected": 321 bytes yields no address (also not via salvage).
#[test]
fn x08_address_321_bytes_rejected() {
    let addr = format!("{}@x.com", "a".repeat(315));
    assert_eq!(addr.len(), 321);
    assert_list(addr.as_bytes(), &[]);
    assert_eq!(first_address(addr.as_bytes()), None);
    let bracketed = format!("Name <{addr}>");
    assert_eq!(
        first_address(bracketed.as_bytes()),
        None,
        "321-byte address in <> must be rejected"
    );
}

/// Name-equals-address drop is case-insensitive.
#[test]
fn x09_name_equal_to_address_case_insensitive() {
    let a = single(br#""A@B.COM" <a@b.com>"#);
    assert_name(&a, "");
}

/// The drop also applies after RFC 2047 decoding.
#[test]
fn x10_encoded_name_equal_to_address_dropped() {
    let a = single(b"=?UTF-8?B?YUBiLmNvbQ==?= <a@b.com>");
    assert_mailbox(&a, "a@b.com");
    assert_name(&a, "");
}

/// "split on the last @": a quoted local part containing `@`.
#[test]
fn x11_quoted_at_in_local_split_on_last_at() {
    let a = first_address(br#""a@b"@example.com"#).expect("one address expected");
    assert_eq!(a.domain, "example.com", "{a:?}");
}

/// Truncated encoded word (no `?=`): address still found.
#[test]
fn x12_truncated_encoded_word() {
    assert_first(b"=?UTF-8?B?w4ls <a@x.com>", "a@x.com");
}

/// Unterminated quote swallows the rest: salvage must find the `<…@…>`.
#[test]
fn x13_unterminated_quote_salvaged() {
    assert_first(br#""John <john@example.com>"#, "john@example.com");
}

/// Field truncated in the middle of the address.
#[test]
fn x14_truncated_address_salvaged() {
    assert_first(br#""John" <john@exa"#, "john@exa");
}

/// `first_address` skips a mailbox with an empty local part.
#[test]
fn x15_empty_angle_then_real() {
    assert_first(b"<>, b@y.com", "b@y.com");
}

/// Document order is preserved.
#[test]
fn x16_order_preserved() {
    assert_list(
        b"c@z.com, a@x.com, b@y.com",
        &["c@z.com", "a@x.com", "b@y.com"],
    );
}

/// Groups are flattened in document order, mixed with plain mailboxes.
#[test]
fn x17_mixed_group_and_mailboxes_flattened() {
    assert_list(
        b"a@x.com, team: b@y.com, c@z.com;, d@w.com",
        &["a@x.com", "b@y.com", "c@z.com", "d@w.com"],
    );
}

/// Encoded-word group display name.
#[test]
fn x18_encoded_group_name() {
    assert_list(b"=?UTF-8?Q?=C3=89quipe?=: a@x.com;", &["a@x.com"]);
}

/// Encoded word followed by a plain word: the separating space is kept.
#[test]
fn x19_encoded_word_then_plain_word() {
    let a = single(b"=?UTF-8?Q?Ren=C3=A9?= Dupont <r@x.fr>");
    assert_name(&a, "Ren\u{e9} Dupont");
}

/// LF-only folding inside a name.
#[test]
fn x20_folded_lf_only_in_name() {
    let a = single(b"John\n Doe <j@x.com>");
    assert_mailbox(&a, "j@x.com");
    assert_name(&a, "John Doe");
}

/// NUL byte in a quoted name.
#[test]
fn x21_nul_byte_in_name() {
    assert_first(b"\"Jo\0hn\" <j@x.com>", "j@x.com");
}

/// Comment before the address.
#[test]
fn x22_comment_before_address() {
    assert_first(b"(John Doe) john@example.com", "john@example.com");
}

/// Surrounding whitespace is trimmed, case folded.
#[test]
fn x23_padded_angle_address() {
    let a = single(b"   <John@Example.com>   ");
    assert_mailbox(&a, "john@example.com");
}

/// Uppercase host with trailing dot: lowercased, dot stripped, then PSL.
#[test]
fn x24_uppercase_trailing_dot_host() {
    let a = single(b"A@News.BBC.CO.UK.");
    assert_mailbox(&a, "a@news.bbc.co.uk");
    assert_eq!(a.registrable(), "bbc.co.uk");
}

/// IPv6 literal: the one fixed host `[ipv6]` (round 9), returned as its own registrable domain.
#[test]
fn x25_ipv6_literal_host() {
    let a = first_address(b"a@[IPv6:2001:db8::1]").expect("address expected");
    assert_eq!(a.domain, "[ipv6]", "host mismatch: {a:?}");
    assert_eq!(a.registrable(), a.domain, "{a:?}");
}

/// PSL private section through the Address path.
#[test]
fn x26_private_suffix_through_address() {
    let a = single(b"x@User.GitHub.io");
    assert_eq!(a.domain, "user.github.io");
    assert_eq!(a.registrable(), "user.github.io");
}

/// Subdomain kept in `domain`, registrable computed from it.
#[test]
fn x27_subdomain_kept_registrable_derived() {
    let a = single(b"Apple <no_reply@email.Apple.com>");
    assert_eq!(a.domain, "email.apple.com");
    assert_eq!(a.registrable(), "apple.com");
}

/// Legacy single-byte charset (needs `full_encoding`).
#[test]
fn x28_windows_1252_encoded_word() {
    let a = single(b"=?windows-1252?Q?=93Hi=94?= <a@x.com>");
    assert_name(&a, "\u{201c}Hi\u{201d}");
}

/// Stateful multi-byte charset (needs `full_encoding`).
#[test]
fn x29_iso_2022_jp_encoded_word() {
    let a = single(b"=?ISO-2022-JP?B?GyRCJEgbKEI=?= <a@x.jp>");
    assert_name(&a, "\u{3068}");
}

/// Encoded word glued to the angle bracket.
#[test]
fn x30_encoded_word_glued_to_angle() {
    let a = single(b"=?UTF-8?Q?Marie?=<m@x.com>");
    assert_mailbox(&a, "m@x.com");
    assert_name(&a, "Marie");
}

/// Bare `a@b@c.com`: split on the last `@`.
#[test]
fn x31_double_at_bare() {
    let a = first_address(b"a@b@c.com").expect("address expected");
    assert_eq!(a.domain, "c.com", "{a:?}");
}

/// Plain text around a bracketed address.
#[test]
fn x32_noise_around_bracketed_address() {
    assert_first(b"bla bla <john@example.com> bla", "john@example.com");
}

/// Q-encoded name that decodes to bytes invalid in the declared charset.
#[test]
fn x33_encoded_word_invalid_utf8_payload() {
    let a = single(b"=?UTF-8?Q?=FF=FE?= <a@x.com>");
    assert_mailbox(&a, "a@x.com");
}

/// Encoded words with empty payloads must not produce a junk name.
#[test]
fn x34_empty_encoded_word() {
    let a = single(b"=?UTF-8?Q??= <a@x.com>");
    assert_mailbox(&a, "a@x.com");
    assert_name(&a, "");
}

/// Mixed-case local part is lowercased too (spec: "whole address, local part included").
#[test]
fn x35_local_part_lowercased() {
    let a = single(b"MiXeD.CaSe+Tag@Example.ORG");
    assert_mailbox(&a, "mixed.case+tag@example.org");
}

/// first_address on a list whose first entry is an empty group.
#[test]
fn x36_empty_group_then_mailbox() {
    assert_first(b"undisclosed-recipients:;, b@y.com", "b@y.com");
}

/// Address::addr() for a local-only address (domain empty).
#[test]
fn x37_addr_local_only() {
    let a = Address {
        name: String::new(),
        local: "mailer-daemon".into(),
        domain: String::new(),
    };
    assert_eq!(a.addr(), "mailer-daemon");
    assert_eq!(a.registrable(), "");
}

/// `first_address` agrees with the list (first entry with a non-empty local part) on every row.
#[test]
fn x38_first_address_consistent_with_list_on_all_rows() {
    let rows: &[&[u8]] = &[
        b"john@example.com",
        b"<john@example.com>",
        br#""Doe, John" <john@example.com>"#,
        b"=?UTF-8?Q?Mar?= =?UTF-8?Q?ie?= <m@x.com>",
        b"a@x.com,\r\n\tb@y.com",
        b"undisclosed-recipients:;",
        b"team: a@x.com, b@y.com;",
        b"",
        b"not an address",
        b"John <john@example.com",
        b"a@x.com; b@y.com",
        b"MAILER-DAEMON",
        b"<>, b@y.com",
    ];
    for &input in rows {
        let expected = parse_address_list(input)
            .into_iter()
            .find(|a| !a.local.is_empty());
        let got = first_address(input);
        // When the list is empty the salvage path may still be the only source, so only compare
        // when the list produced something.
        if expected.is_some() {
            assert_eq!(got, expected, "input {}", show(input));
        }
    }
}
