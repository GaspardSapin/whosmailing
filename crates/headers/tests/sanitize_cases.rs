//! Sanitization of untrusted header output: control characters, bidi controls
//! and zero-width characters must not reach callers (SECURITY.md G2 and G3,
//! spec 01 §4).
//!
//! Policy under test:
//! - an address whose local part or host contains a C0 control, DEL, a C1
//!   control, a bidi control or a zero-width / invisible character is invalid:
//!   it is not returned by `parse_address_list` / `first_address`, in both the
//!   `mail-parser` path and the salvage path;
//! - display names have bidi controls and zero-width / invisible characters
//!   removed, remaining controls collapse like whitespace;
//! - no IDNA or mixed-script handling (known gap, see the crate README).

use whosmailing_headers::{
    Address, MAX_ADDRESSES, MAX_HEADER_BYTES, first_address, parse_address_list, split_header_block,
};

/// Bidi controls: ALM, LRM, RLM, LRE..RLO (U+202A..U+202E), isolates.
const BIDI: &[char] = &[
    '\u{061C}', '\u{200E}', '\u{200F}', '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}',
    '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
];

/// Zero-width and invisible characters.
const INVISIBLE: &[char] = &[
    '\u{200B}', '\u{200C}', '\u{200D}', '\u{2060}', '\u{FEFF}', '\u{00AD}',
];

/// Controls that are not whitespace (so they cannot be mistaken for folding).
fn hard_controls() -> Vec<char> {
    let mut out: Vec<char> = (0x00u32..=0x1F)
        .chain(0x7F..=0x9F)
        .filter_map(char::from_u32)
        .filter(|c| !c.is_whitespace())
        .collect();
    out.sort_unstable();
    out
}

fn is_bad(c: char) -> bool {
    c.is_control() || BIDI.contains(&c) || INVISIBLE.contains(&c)
}

fn assert_clean(address: &Address, context: &str) {
    for (field, text) in [
        ("name", &address.name),
        ("local", &address.local),
        ("domain", &address.domain),
    ] {
        assert!(
            !text.chars().any(is_bad),
            "{context}: {field} {text:?} holds a control, bidi or zero-width char"
        );
    }
    let addr = address.addr();
    assert!(!addr.chars().any(is_bad), "{context}: addr {addr:?}");
    assert!(!address.registrable().chars().any(is_bad), "{context}");
}

fn all_addrs(value: &[u8]) -> Vec<String> {
    parse_address_list(value)
        .iter()
        .map(Address::addr)
        .collect()
}

fn first_name(value: &[u8]) -> Option<String> {
    first_address(value).map(|a| a.name)
}

// --- Finding 1: controls in local part / host ----------------------------------------------

#[test]
fn s01_esc_in_quoted_local_part_is_dropped() {
    assert!(first_address(b"\"\x1b[31mevil\"@x.com").is_none());
    assert!(parse_address_list(b"\"\x1b[31mevil\"@x.com").is_empty());
}

#[test]
fn s02_esc_in_host_is_dropped() {
    assert!(first_address(b"a@x\x1b[2J.com").is_none());
    assert!(parse_address_list(b"a@x\x1b[2J.com").is_empty());
}

#[test]
fn s03_osc_title_sequence_in_angle_addr_is_dropped() {
    // The documented G2 payload: ESC ] 0 ; T BEL before the local part.
    assert!(first_address(b"<\x1b]0;T\x07a@x.com").is_none());
    assert!(first_address(b"<\x1b]0;T\x07a@x.com>").is_none());
    assert!(parse_address_list(b"X <\x1b]0;T\x07a@x.com>").is_empty());
}

#[test]
fn s04_bel_nul_del_in_local_part_are_dropped() {
    for ch in ['\u{07}', '\u{00}', '\u{7F}', '\u{1B}', '\u{01}', '\u{1F}'] {
        let quoted = format!("\"a{ch}b\"@x.com");
        assert!(
            first_address(quoted.as_bytes()).is_none(),
            "quoted local {ch:?}"
        );
        let angle = format!("N <a{ch}b@x.com>");
        assert!(
            first_address(angle.as_bytes()).is_none(),
            "angle local {ch:?}"
        );
    }
}

#[test]
fn s05_c1_controls_are_dropped() {
    for code in 0x80u32..=0x9F {
        let Some(ch) = char::from_u32(code) else {
            continue;
        };
        if ch.is_whitespace() {
            continue; // U+0085 NEL: whitespace, trimmed at the edges (see s06).
        }
        let local = format!("a{ch}b@x.com");
        assert!(
            first_address(local.as_bytes()).is_none(),
            "C1 in local U+{code:04X}"
        );
        let host = format!("a@x{ch}y.com");
        assert!(
            first_address(host.as_bytes()).is_none(),
            "C1 in host U+{code:04X}"
        );
    }
}

#[test]
fn s06_nel_inside_address_is_dropped() {
    assert!(first_address("a\u{85}b@x.com".as_bytes()).is_none());
    assert!(first_address("a@x\u{85}y.com".as_bytes()).is_none());
}

#[test]
fn s07_dropped_address_does_not_hide_the_next_one() {
    assert_eq!(
        all_addrs(b"\"\x1b[31m\"@evil.com, ok@y.org, a@x\x07.com, z@w.net"),
        ["ok@y.org", "z@w.net"]
    );
    assert_eq!(
        first_address(b"a@x\x1b.com, ok@y.org")
            .map(|a| a.addr())
            .as_deref(),
        Some("ok@y.org")
    );
}

#[test]
fn s08_salvage_path_drops_unsafe_candidates() {
    // Unclosed angle bracket: mail-parser gives up, salvage takes over.
    assert!(first_address(b"John <\x1b]0;T\x07a@x.com").is_none());
    assert!(first_address(b"John <a@x\x1b[2J.com").is_none());
    assert!(first_address("John <a@x\u{202E}.com".as_bytes()).is_none());
    assert!(first_address("John <a\u{200B}@x.com".as_bytes()).is_none());
    // Same shape, clean: still salvaged.
    assert_eq!(
        first_address(b"John <A@X.com").map(|a| a.addr()).as_deref(),
        Some("a@x.com")
    );
}

#[test]
fn s09_every_hard_control_in_every_position_is_never_returned() {
    for ch in hard_controls() {
        let shapes = [
            format!("a{ch}b@x.com"),
            format!("\"a{ch}b\"@x.com"),
            format!("a@x{ch}y.com"),
            format!("N <a{ch}@x.com>"),
            format!("N <a@x.com{ch}>"),
            format!("N <{ch}a@x.com"),
            format!("N <a@{ch}x.com"),
            format!("a@[1.2.3.4{ch}]"),
        ];
        for shape in &shapes {
            for address in parse_address_list(shape.as_bytes()) {
                assert_clean(&address, shape);
            }
            if let Some(address) = first_address(shape.as_bytes()) {
                assert_clean(&address, shape);
            }
        }
    }
}

// --- Finding 2: bidi and zero-width characters ---------------------------------------------

#[test]
fn s10_bidi_and_invisible_in_host_make_it_invalid() {
    for &ch in BIDI.iter().chain(INVISIBLE) {
        let host = format!("a@exa{ch}mple.com");
        assert!(
            first_address(host.as_bytes()).is_none(),
            "host U+{:04X}",
            ch as u32
        );
        let salvage = format!("N <a@exa{ch}mple.com");
        assert!(
            first_address(salvage.as_bytes()).is_none(),
            "salvage host U+{:04X}",
            ch as u32
        );
    }
}

#[test]
fn s11_bidi_and_invisible_in_local_part_make_it_invalid() {
    // Beyond the explicit policy: the goal is that no bidi/zero-width character
    // reaches callers, and `local` / `addr()` are caller-visible.
    for &ch in BIDI.iter().chain(INVISIBLE) {
        let local = format!("pa{ch}ul@x.com");
        assert!(
            first_address(local.as_bytes()).is_none(),
            "local U+{:04X}",
            ch as u32
        );
    }
}

#[test]
fn s12_bidi_override_in_quoted_name_is_removed() {
    let a = first_address("\"\u{202E}evilcorp\u{202C}\" <a@x.com>".as_bytes());
    assert!(a.is_some_and(|a| a.name == "evilcorp" && a.addr() == "a@x.com"));
}

#[test]
fn s13_bidi_override_in_encoded_word_is_removed() {
    // "=?UTF-8?B?...?=" of U+202E "Eve".
    let a = first_address(b"=?UTF-8?B?4oCuRXZl?= <a@x.com>");
    assert!(a.is_some_and(|a| a.name == "Eve"));
    // Inside quotes (decoded a second time by the crate).
    let a = first_address(b"\"=?UTF-8?B?4oCuRXZl?=\" <a@x.com>");
    assert!(a.is_some_and(|a| a.name == "Eve"));
}

#[test]
fn s14_zero_width_space_in_name_is_removed_not_replaced() {
    assert_eq!(
        first_name("\"Pay\u{200B}Pal\" <a@x.com>".as_bytes()).as_deref(),
        Some("PayPal")
    );
    assert_eq!(
        first_name("Pay\u{200B} Pal <a@x.com>".as_bytes()).as_deref(),
        Some("Pay Pal")
    );
}

#[test]
fn s15_each_listed_format_char_is_stripped_from_names() {
    for &ch in BIDI.iter().chain(INVISIBLE) {
        let value = format!("\"Al{ch}ice\" <a@x.com>");
        assert_eq!(
            first_name(value.as_bytes()).as_deref(),
            Some("Alice"),
            "U+{:04X}",
            ch as u32
        );
        let edges = format!("\"{ch}Alice{ch}\" <a@x.com>");
        assert_eq!(
            first_name(edges.as_bytes()).as_deref(),
            Some("Alice"),
            "edges U+{:04X}",
            ch as u32
        );
    }
}

#[test]
fn s16_name_made_only_of_format_chars_becomes_empty() {
    let value = "\"\u{200B}\u{202E}\u{FEFF}\" <a@x.com>";
    let a = first_address(value.as_bytes());
    assert!(a.is_some_and(|a| a.name.is_empty() && a.addr() == "a@x.com"));
}

#[test]
fn s17_name_equal_to_address_after_stripping_is_dropped() {
    let a = first_address("\"a\u{200B}@x.com\" <a@x.com>".as_bytes());
    assert!(a.is_some_and(|a| a.name.is_empty()));
    let a = first_address("\"\u{202E}A@X.com\" <a@x.com>".as_bytes());
    assert!(a.is_some_and(|a| a.name.is_empty()));
}

#[test]
fn s18_controls_in_names_are_collapsed_as_before() {
    let a = first_address(b"\"A\x1b[31mB\x07C\" <a@x.com>");
    assert!(a.is_some_and(|a| a.name == "A [31mB C"));
    let a = first_address(b"\"A\tB\x7fC\" <a@x.com>");
    assert!(a.is_some_and(|a| a.name == "A B C"));
}

#[test]
fn s19_name_truncation_counts_after_stripping() {
    // 256 visible chars interleaved with ZWSP: all 256 must survive.
    let name: String = "é\u{200B}".repeat(256);
    let value = format!("\"{name}\" <a@x.com>");
    let a = first_address(value.as_bytes());
    assert!(a.is_some_and(|a| a.name.chars().count() == 256 && !a.name.contains('\u{200B}')));
}

#[test]
fn s20_non_listed_unicode_is_untouched() {
    // Mixed scripts, combining marks, NBSP, no-break hyphen: not in scope.
    let a = first_address("\"Zoë Ж 日本\" <u@bücher.de>".as_bytes());
    assert!(a.is_some_and(|a| {
        a.name == "Zoë Ж 日本"
            && a.domain == "xn--bcher-kva.de"
            && a.display_domain() == "bücher.de"
    }));
    // Cyrillic a: stored as its own ASCII (Punycode) key and flagged (G3).
    let a = first_address("u@\u{0430}pple.com".as_bytes());
    assert!(a.is_some_and(|a| {
        a.domain == "xn--pple-43d.com"
            && a.display_domain() == "\u{0430}pple.com"
            && a.is_suspicious()
    }));
}

#[test]
fn s21_clean_inputs_are_unchanged() {
    let a = first_address(b"\"Doe, John\" <John.Doe@Example.COM>");
    assert!(a.is_some_and(|a| a.name == "Doe, John" && a.addr() == "john.doe@example.com"));
    assert_eq!(all_addrs(b"a@x.com, b@y.org"), ["a@x.com", "b@y.org"]);
    let a = first_address(b"a@[192.168.0.1]");
    assert!(a.is_some_and(|a| a.domain == "[192.168.0.1]"));
}

// --- Invariant sweep -----------------------------------------------------------------------

#[test]
fn s22_no_output_field_ever_holds_a_bad_char() {
    let mut chars: Vec<char> = hard_controls();
    chars.extend(BIDI);
    chars.extend(INVISIBLE);
    chars.extend(['\t', '\r', '\n', '\u{85}']);
    for ch in chars {
        let shapes = [
            format!("{ch}"),
            format!("{ch}a@x.com"),
            format!("a{ch}@x.com"),
            format!("a@{ch}x.com"),
            format!("a@x.com{ch}"),
            format!("\"{ch}\" <a@x.com>"),
            format!("\"N{ch}N\" <a@x.com>"),
            format!("N{ch}N <a@x.com>"),
            format!("=?UTF-8?Q?N{ch}N?= <a@x.com>"),
            format!("<a@x.com>{ch}, b{ch}@y.org, \"{ch}c\"@z.net"),
            format!("N <a{ch}@x.com"),
            format!("N <a@x.com{ch}"),
            format!("team:{ch} a@x.com, b@y.org;"),
        ];
        for shape in &shapes {
            for address in parse_address_list(shape.as_bytes()) {
                assert_clean(&address, shape);
            }
            if let Some(address) = first_address(shape.as_bytes()) {
                assert_clean(&address, shape);
            }
        }
    }
}

#[test]
fn s23_raw_c1_bytes_in_latin1_are_not_returned() {
    // Invalid UTF-8 / legacy charset bytes 0x80..0x9F decode to C1 controls
    // (or U+FFFD); they must not come out as controls.
    for byte in 0x80u8..=0x9F {
        for shape in [
            vec![b'a', byte, b'@', b'x', b'.', b'c', b'o', b'm'],
            vec![b'a', b'@', b'x', byte, b'.', b'c', b'o', b'm'],
            [b"N <a@x.com".as_slice(), &[byte], b">"].concat(),
            [b"\"N".as_slice(), &[byte], b"\" <a@x.com>"].concat(),
        ] {
            for address in parse_address_list(&shape) {
                assert_clean(&address, &String::from_utf8_lossy(&shape));
            }
        }
    }
}

// --- G16: the widened invisible-character policy --------------------------------------------

/// Invisible characters that are not whitespace: removed from names, rejected in
/// local parts and hosts.
fn wide_invisibles() -> Vec<char> {
    let mut v = vec!['\u{034F}', '\u{115F}', '\u{1160}', '\u{17B4}', '\u{17B5}'];
    v.extend(['\u{3164}', '\u{FFA0}', '\u{180E}', '\u{2065}', '\u{1D173}']);
    v.extend('\u{2061}'..='\u{2064}');
    v.extend('\u{206A}'..='\u{206F}');
    v.extend('\u{FFF9}'..='\u{FFFB}');
    v.extend(['\u{E0000}', '\u{E0041}', '\u{E007F}']);
    v
}

/// Non-ASCII spaces (U+2028 / U+2029 are line separators and count here).
const UNICODE_SPACES: &[char] = &[
    '\u{00A0}', '\u{1680}', '\u{2000}', '\u{2003}', '\u{200A}', '\u{2028}', '\u{2029}', '\u{202F}',
    '\u{205F}', '\u{3000}',
];

const VARIATION_SELECTORS: &[char] =
    &['\u{FE00}', '\u{FE0E}', '\u{FE0F}', '\u{E0100}', '\u{E01EF}'];

#[test]
fn s24_wide_invisibles_are_rejected_in_local_parts_and_hosts() {
    for c in wide_invisibles()
        .into_iter()
        .chain(UNICODE_SPACES.iter().copied())
        .chain(VARIATION_SELECTORS.iter().copied())
    {
        for input in [
            format!("a{c}b@x.com"),
            format!("a@x{c}y.com"),
            format!("<a{c}b@x.com>"),
            format!("N <a@x{c}y.com>"),
            format!("\"a{c}b\"@x.com"),
        ] {
            assert!(
                parse_address_list(input.as_bytes()).is_empty(),
                "U+{:04X} accepted in {input:?}",
                u32::from(c)
            );
            assert!(first_address(input.as_bytes()).is_none(), "{input:?}");
        }
    }
}

#[test]
fn s25_wide_invisibles_are_removed_from_names() {
    for c in wide_invisibles() {
        let name = first_name(format!("\"Pay{c}Pal\" <a@x.com>").as_bytes());
        assert_eq!(name.as_deref(), Some("PayPal"), "U+{:04X}", u32::from(c));
    }
}

#[test]
fn s26_unicode_spaces_in_names_become_one_regular_space() {
    for &c in UNICODE_SPACES {
        let name = first_name(format!("\"Jo{c}{c}hn\" <a@x.com>").as_bytes());
        assert_eq!(name.as_deref(), Some("Jo hn"), "U+{:04X}", u32::from(c));
    }
}

#[test]
fn s27_variation_selectors_survive_in_names_only() {
    let name = first_name("\"Hi \u{2764}\u{FE0F}\" <a@x.com>".as_bytes());
    assert_eq!(name.as_deref(), Some("Hi \u{2764}\u{FE0F}"));
    assert!(parse_address_list("a@x\u{FE0F}.com".as_bytes()).is_empty());
}

#[test]
fn s28_zwnj_and_zwj_stay_stripped_in_names_and_rejected_in_addresses() {
    // Decision kept from G2/G3: Persian ZWNJ is not a valid address character here.
    assert_eq!(
        first_name("\"a\u{200C}b\u{200D}c\" <a@x.com>".as_bytes()).as_deref(),
        Some("abc")
    );
    assert!(parse_address_list("a\u{200C}b@x.com".as_bytes()).is_empty());
    assert!(parse_address_list("a@x\u{200D}.com".as_bytes()).is_empty());
}

#[test]
fn s29_public_classifier_matches_the_policy() {
    use whosmailing_headers::is_invisible_or_control;
    for c in wide_invisibles()
        .into_iter()
        .chain(BIDI.iter().copied())
        .chain(INVISIBLE.iter().copied())
        .chain(hard_controls())
        .chain(['\u{2028}', '\u{2029}', '\n', '\t', '\u{1b}', '\u{180B}'])
    {
        assert!(is_invisible_or_control(c), "U+{:04X}", u32::from(c));
    }
    for c in [
        'a',
        ' ',
        'é',
        'Ж',
        '\u{2764}',
        '\u{FE0F}',
        '\u{00A0}',
        '\u{2010}',
        '\u{1F600}',
    ] {
        assert!(!is_invisible_or_control(c), "U+{:04X}", u32::from(c));
    }
}

// --- G21 (headers half): every General_Category=Cf character -----------------------------------

/// Representative Cf code points that the former hand-written list missed, plus range ends.
const CF_EXTRA: &[char] = &[
    '\u{0600}',
    '\u{0601}',
    '\u{0602}',
    '\u{0603}',
    '\u{0604}',
    '\u{0605}',
    '\u{06DD}',
    '\u{070F}',
    '\u{0890}',
    '\u{0891}',
    '\u{08E2}',
    '\u{110BD}',
    '\u{110CD}',
    '\u{13430}',
    '\u{13437}',
    '\u{1343F}',
    '\u{1BCA0}',
    '\u{1BCA3}',
    '\u{1D173}',
    '\u{1D17A}',
    '\u{E0001}',
    '\u{E0020}',
    '\u{E007F}',
];

#[test]
fn s30_cf_example_from_the_gap_is_rejected() {
    // SECURITY.md G21: this gave the registrable domain `x\u{0600}.com`.
    assert!(first_address("a@x\u{0600}.com".as_bytes()).is_none());
    assert!(parse_address_list("a@x\u{0600}.com".as_bytes()).is_empty());
    assert!(first_address("N <a@x\u{0600}.com>".as_bytes()).is_none());
    assert!(first_address("John <a@x\u{0600}.com".as_bytes()).is_none()); // salvage path
}

#[test]
fn s31_cf_characters_are_rejected_in_local_parts_and_hosts() {
    for &c in CF_EXTRA {
        for input in [
            format!("a{c}b@x.com"),
            format!("a@x{c}y.com"),
            format!("<a{c}b@x.com>"),
            format!("N <a@x{c}y.com>"),
            format!("\"a{c}b\"@x.com"),
        ] {
            assert!(
                parse_address_list(input.as_bytes()).is_empty(),
                "U+{:04X} accepted in {input:?}",
                u32::from(c)
            );
            assert!(first_address(input.as_bytes()).is_none(), "{input:?}");
        }
    }
}

#[test]
fn s32_cf_characters_are_removed_from_names() {
    for &c in CF_EXTRA {
        let name = first_name(format!("\"Pay{c}Pal\" <a@x.com>").as_bytes());
        assert_eq!(name.as_deref(), Some("PayPal"), "U+{:04X}", u32::from(c));
    }
}

#[test]
fn s33_public_classifier_covers_the_cf_examples() {
    use whosmailing_headers::is_invisible_or_control;
    for &c in CF_EXTRA {
        assert!(is_invisible_or_control(c), "U+{:04X}", u32::from(c));
    }
    // Neighbours that are not format characters stay out.
    for c in [
        '\u{0606}',
        '\u{06DC}',
        '\u{0892}',
        '\u{110BE}',
        '\u{13440}',
        '\u{1D17B}',
    ] {
        assert!(!is_invisible_or_control(c), "U+{:04X}", u32::from(c));
    }
}

#[test]
fn s34_whole_cf_class_never_survives_in_returned_fields() {
    for &c in CF_EXTRA {
        let value = format!("\"A{c}B\" <u{c}@x{c}.com>, \"C{c}D\" <ok@y.org>");
        let list = parse_address_list(value.as_bytes());
        assert_eq!(list.len(), 1, "U+{:04X}", u32::from(c));
        assert_eq!(list[0].addr(), "ok@y.org");
        assert_eq!(list[0].name, "CD");
        assert_clean(&list[0], "cf sweep");
        for text in [&list[0].name, &list[0].local, &list[0].domain] {
            assert!(
                !text
                    .chars()
                    .any(whosmailing_headers::is_invisible_or_control)
            );
        }
    }
}

// --- F4: input caps (SECURITY.md F4) ---------------------------------------------------------------

#[test]
fn f4_cap_constants() {
    assert_eq!(MAX_HEADER_BYTES, 64 * 1024);
    assert_eq!(MAX_ADDRESSES, 1024);
}

#[test]
fn f4_address_count_is_capped() {
    let value = "a@x.com, ".repeat(5000); // 45 000 bytes, under the byte cap
    assert!(value.len() < MAX_HEADER_BYTES);
    assert_eq!(parse_address_list(value.as_bytes()).len(), MAX_ADDRESSES);
    // Exactly at the cap and one below are returned in full.
    let at_cap = "a@x.com,".repeat(MAX_ADDRESSES);
    assert_eq!(parse_address_list(at_cap.as_bytes()).len(), MAX_ADDRESSES);
    let below = "a@x.com,".repeat(MAX_ADDRESSES - 1);
    assert_eq!(
        parse_address_list(below.as_bytes()).len(),
        MAX_ADDRESSES - 1
    );
    // Rejected addresses do not count towards the cap.
    let mut mixed = "bad\u{200B}@x.com,".repeat(100);
    mixed.push_str(&"ok@x.com,".repeat(MAX_ADDRESSES + 10));
    assert_eq!(parse_address_list(mixed.as_bytes()).len(), MAX_ADDRESSES);
    assert_eq!(
        first_address(mixed.as_bytes()).map(|a| a.addr()).as_deref(),
        Some("ok@x.com")
    );
}

#[test]
fn f4_long_value_is_truncated_before_parsing() {
    // An address entirely past the byte cap is never seen.
    let mut value = " ".repeat(MAX_HEADER_BYTES);
    value.push_str("late@x.com");
    assert!(first_address(value.as_bytes()).is_none());
    assert!(parse_address_list(value.as_bytes()).is_empty());
    // One that ends exactly at the cap is.
    let pad = MAX_HEADER_BYTES - "early@x.com".len();
    let mut value = " ".repeat(pad);
    value.push_str("early@x.com");
    value.push_str(" trailing garbage that is cut off");
    assert_eq!(
        first_address(value.as_bytes()).map(|a| a.addr()).as_deref(),
        Some("early@x.com")
    );
    // 3.2 MB of addresses (the SECURITY.md sample): bounded output.
    let huge = "a@b.co,".repeat(3_200_000 / 7);
    assert!(parse_address_list(huge.as_bytes()).len() <= MAX_ADDRESSES);
}

#[test]
fn f4_truncation_never_splits_a_utf8_sequence() {
    // A display name of 2-, 3- and 4-byte characters crossing the cap at every phase.
    for lead in 0..4 {
        for ch in ["\u{00E9}", "\u{20AC}", "\u{1F600}"] {
            let mut value = b"a@x.com, \"".to_vec();
            value.extend(std::iter::repeat_n(b'n', lead));
            while value.len() < MAX_HEADER_BYTES + 8 {
                value.extend_from_slice(ch.as_bytes());
            }
            let list = parse_address_list(&value);
            assert_eq!(list.first().map(|a| a.addr()).as_deref(), Some("a@x.com"));
            for a in &list {
                // A replacement character would mean the cut left a partial sequence.
                assert!(!a.name.contains('\u{FFFD}'), "lead {lead} {ch:?}");
            }
        }
    }
    // Block values: the returned subslice is valid UTF-8 and within the cap.
    for ch in ["\u{00E9}", "\u{20AC}", "\u{1F600}"] {
        for lead in 0..4 {
            let mut block = b"To: ".to_vec();
            block.extend(std::iter::repeat_n(b'a', lead));
            while block.len() < MAX_HEADER_BYTES + 16 {
                block.extend_from_slice(ch.as_bytes());
            }
            block.extend_from_slice(b"\r\n\r\n");
            let to = split_header_block(&block).to.expect("To present");
            assert!(to.len() <= MAX_HEADER_BYTES, "{} bytes", to.len());
            assert!(
                std::str::from_utf8(to).is_ok(),
                "lead {lead} {ch:?}: cut inside a character"
            );
        }
    }
}

#[test]
fn f4_split_header_block_caps_each_value() {
    // A value at the cap is untouched.
    let mut block = b"To: ".to_vec();
    block.extend(b"b".repeat(MAX_HEADER_BYTES));
    block.extend_from_slice(b"\r\n\r\n");
    assert_eq!(
        split_header_block(&block).to.map(<[u8]>::len),
        Some(MAX_HEADER_BYTES)
    );
    // An over-long value is cut to the cap, and later fields are still found.
    let mut block = b"To: ".to_vec();
    block.extend(b"b".repeat(MAX_HEADER_BYTES * 3));
    block.extend_from_slice(b"\r\nDate: ok\r\n\r\n");
    let fields = split_header_block(&block);
    assert_eq!(fields.to.map(<[u8]>::len), Some(MAX_HEADER_BYTES));
    assert_eq!(fields.date, Some(&b"ok"[..]));
    // The cut value is trimmed again when it ends in whitespace.
    let mut block = b"From: ".to_vec();
    block.extend(b"a".repeat(MAX_HEADER_BYTES - 1));
    block.extend_from_slice(b" tail\r\n\r\n");
    let from = split_header_block(&block).from.expect("From present");
    assert_eq!(from.len(), MAX_HEADER_BYTES - 1);
    assert!(!from.ends_with(b" "));
}
