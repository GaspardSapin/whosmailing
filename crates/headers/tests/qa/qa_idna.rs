//! QA-4 adversarial suite for the round-3 host policy: UTS 46 canonical ASCII
//! (Punycode) hosts, `display_domain()`, `is_suspicious_host`,
//! `name_impersonates_address` and the full Cf invisible class.
//!
//! Written against the documented policy (`crates/headers/README.md`, SECURITY.md G3), not the
//! implementation. Black box: public API only. Deterministic, no proptest.
//!
//! Tests that expose a confirmed defect are marked `#[ignore = "QA: ..."]` until it is fixed;
//! `b01`..`b07` (BUG-1..BUG-4) were fixed in round 4 and run by default.
//!
//! | Section | What it attacks |
//! |---|---|
//! | `g0x` | one domain written many ways (Unicode, Punycode, case, dots, width, NFD) gives ONE key |
//! | `p0x` | invalid Punycode, `xn--` labels that decode to bidi / zero-width / control characters |
//! | `l0x` | label and host length limits, emoji, IP literals |
//! | `d0x` | `display_domain()` / `canonical_host` output safety, swept over every code point |
//! | `s0x` | homoglyph detection and legitimate IDNs that must stay clean |
//! | `f0x` | performance with 10k unique IDN hosts and pathological single hosts |
//! | `b0x` | former confirmed defects (BUG-1..BUG-4), fixed in round 4 and now active |

use std::borrow::Cow;
use std::collections::HashSet;
use std::time::{Duration, Instant};

use whosmailing_headers::{
    Address, IPV6_LITERAL_HOST, MAX_ADDRESSES, MAX_HEADER_BYTES, canonical_host, display_host,
    first_address, is_invisible_or_control, is_suspicious_host, name_impersonates_address,
    parse_address_list, registrable_domain,
};

// ------------------------------------------------------------------ helpers ---

fn addr(host: &str) -> Option<Address> {
    first_address(format!("u@{host}").as_bytes())
}

fn is_variation_selector(c: char) -> bool {
    matches!(c, '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}

/// What a displayed host must never contain: the shared control / invisible class,
/// variation selectors and non-ASCII spaces (the three things the address rule rejects).
fn unsafe_in_display(c: char) -> bool {
    is_invisible_or_control(c) || is_variation_selector(c) || (!c.is_ascii() && c.is_whitespace())
}

/// RFC 3492 Punycode encoder (the `idna` crate refuses to encode disallowed code
/// points, and the point here is to hand it labels that decode to them).
fn punycode_encode(input: &str) -> String {
    const BASE: u32 = 36;
    const TMIN: u32 = 1;
    const TMAX: u32 = 26;
    const SKEW: u32 = 38;
    const DAMP: u32 = 700;
    fn digit(d: u32) -> char {
        if d < 26 {
            char::from(b'a' + d as u8)
        } else {
            char::from(b'0' + (d - 26) as u8)
        }
    }
    fn adapt(mut delta: u32, points: u32, first: bool) -> u32 {
        delta = if first { delta / DAMP } else { delta / 2 };
        delta += delta / points;
        let mut k = 0;
        while delta > ((BASE - TMIN) * TMAX) / 2 {
            delta /= BASE - TMIN;
            k += BASE;
        }
        k + (BASE - TMIN + 1) * delta / (delta + SKEW)
    }
    let cps: Vec<u32> = input.chars().map(u32::from).collect();
    let mut out: String = input.chars().filter(char::is_ascii).collect();
    let basic = out.len() as u32;
    let mut handled = basic;
    if basic > 0 {
        out.push('-');
    }
    let (mut n, mut delta, mut bias) = (128u32, 0u32, 72u32);
    while (handled as usize) < cps.len() {
        let m = cps.iter().copied().filter(|&c| c >= n).min().unwrap();
        delta += (m - n) * (handled + 1);
        n = m;
        for &c in &cps {
            if c < n {
                delta += 1;
            }
            if c == n {
                let (mut q, mut k) = (delta, BASE);
                loop {
                    let t = if k <= bias {
                        TMIN
                    } else if k >= bias + TMAX {
                        TMAX
                    } else {
                        k - bias
                    };
                    if q < t {
                        break;
                    }
                    out.push(digit(t + (q - t) % (BASE - t)));
                    q = (q - t) / (BASE - t);
                    k += BASE;
                }
                out.push(digit(q));
                bias = adapt(delta, handled + 1, handled == basic);
                delta = 0;
                handled += 1;
            }
        }
        delta += 1;
        n += 1;
    }
    out
}

#[test]
fn p00_the_punycode_helper_matches_known_vectors() {
    assert_eq!(punycode_encode("bücher"), "bcher-kva");
    assert_eq!(punycode_encode("пример"), "e1afmkfd");
    assert_eq!(punycode_encode("例え"), "r8jz45g");
    assert_eq!(punycode_encode("😀"), "e28h");
    assert_eq!(punycode_encode("ab"), "ab-");
}

// ============================================================== grouping ===

/// Every spelling of one domain must reach the same `Address::domain`,
/// `registrable()` and `display_domain()`, through the full address parser.
fn assert_one_key(spellings: &[&str], key: &str, registrable: &str, display: &str) {
    for s in spellings {
        let a = addr(s).unwrap_or_else(|| panic!("address with host {s:?} was dropped"));
        assert_eq!(a.domain, key, "domain of {s:?}");
        assert_eq!(a.registrable(), registrable, "registrable of {s:?}");
        assert_eq!(a.display_domain(), display, "display of {s:?}");
        assert_eq!(
            canonical_host(s).as_deref(),
            Some(key),
            "canonical_host {s:?}"
        );
        assert!(a.domain.is_ascii() && a.domain == a.domain.to_ascii_lowercase());
    }
}

#[test]
fn g01_buecher_in_every_spelling_is_one_key() {
    assert_one_key(
        &[
            "bücher.de",
            "Bücher.De",
            "BÜCHER.DE",
            "bücher.de.",
            "bücher.de..",
            "bücher。de。", // U+3002 ideographic full stop
            "bücher．de",   // U+FF0E full-width full stop
            "bücher｡de｡",   // U+FF61 half-width ideographic full stop
            "xn--bcher-kva.de",
            "XN--BCHER-KVA.DE",
            "Xn--Bcher-Kva.De.",
            "xn--BCHER-kva.de",
            "xn--bcher-kva.de..",
            "bu\u{0308}cher.de", // NFD
            "ｂücher.de",        // one full-width letter
            "ｂüｃｈｅｒ．ｄｅ", // all full-width, full-width dot
        ],
        "xn--bcher-kva.de",
        "xn--bcher-kva.de",
        "bücher.de",
    );
}

#[test]
fn g02_other_scripts_in_every_spelling_are_one_key() {
    assert_one_key(
        &[
            "пример.рф",
            "ПРИМЕР.РФ",
            "Пример.Рф.",
            "xn--e1afmkfd.xn--p1ai",
            "XN--E1AFMKFD.XN--P1AI.",
            "пример。рф",
        ],
        "xn--e1afmkfd.xn--p1ai",
        "xn--e1afmkfd.xn--p1ai",
        "пример.рф",
    );
    assert_one_key(
        &[
            "例え.テスト",
            "例え。テスト",
            "xn--r8jz45g.xn--zckzah",
            "XN--R8JZ45G.XN--ZCKZAH.",
        ],
        "xn--r8jz45g.xn--zckzah",
        "xn--r8jz45g.xn--zckzah",
        "例え.テスト",
    );
    assert_one_key(
        &[
            "ελληνικά.gr",
            "ΕΛΛΗΝΙΚΆ.GR",
            "ελληνικα\u{0301}.gr", // NFD tonos
            "xn--hxargifdar.gr",
        ],
        "xn--hxargifdar.gr",
        "xn--hxargifdar.gr",
        "ελληνικά.gr",
    );
}

#[test]
fn g03_ascii_spellings_in_every_width_are_one_key() {
    assert_one_key(
        &[
            "example.com",
            "EXAMPLE.COM",
            "Example.Com.",
            "ｅｘａｍｐｌｅ．ｃｏｍ",
            "ｅｘａｍｐｌｅ。ｃｏｍ。",
        ],
        "example.com",
        "example.com",
        "example.com",
    );
}

#[test]
fn g04_subdomains_group_under_one_registrable_domain() {
    let spellings = [
        "mail.news.Bücher.DE",
        "MAIL.NEWS.xn--bcher-kva.de.",
        "mail.news.bu\u{0308}cher.de",
        "mail。news。bücher。de",
    ];
    for s in spellings {
        let a = addr(s).unwrap_or_else(|| panic!("{s:?} dropped"));
        assert_eq!(a.domain, "mail.news.xn--bcher-kva.de", "{s:?}");
        assert_eq!(a.registrable(), "xn--bcher-kva.de", "{s:?}");
        assert_eq!(a.display_registrable(), "bücher.de", "{s:?}");
        assert_eq!(a.display_domain(), "mail.news.bücher.de", "{s:?}");
    }
    // A subdomain in a different spelling than its parent still lands in the same bucket.
    assert_eq!(
        addr("a.xn--bcher-kva.de").unwrap().registrable(),
        addr("b.BÜCHER.de.").unwrap().registrable()
    );
}

#[test]
fn g05_a_list_of_spellings_collapses_to_one_domain_and_one_registrable() {
    let spellings = [
        "bücher.de",
        "BÜCHER.DE.",
        "xn--bcher-kva.de",
        "XN--BCHER-KVA.DE.",
        "bu\u{0308}cher.de",
        "bücher。de",
        "ｂücher.de",
        "Bücher.De..",
    ];
    let list = spellings
        .iter()
        .enumerate()
        .map(|(i, h)| format!("User{i} <u{i}@{h}>"))
        .collect::<Vec<_>>()
        .join(", ");
    let parsed = parse_address_list(list.as_bytes());
    assert_eq!(parsed.len(), spellings.len(), "{list}");
    let domains: HashSet<&str> = parsed.iter().map(|a| a.domain.as_str()).collect();
    let registrables: HashSet<&str> = parsed.iter().map(Address::registrable).collect();
    assert_eq!(domains, HashSet::from(["xn--bcher-kva.de"]));
    assert_eq!(registrables, HashSet::from(["xn--bcher-kva.de"]));
    // Distinct local parts stay distinct senders under the one domain.
    let senders: HashSet<String> = parsed.iter().map(Address::addr).collect();
    assert_eq!(senders.len(), spellings.len());
}

#[test]
fn g06_different_domains_never_merge() {
    let pairs = [
        ("bücher.de", "bucher.de"),
        ("straße.de", "strasse.de"),
        ("faß.de", "fass.de"),
        ("\u{0430}pple.com", "apple.com"),   // Cyrillic a
        ("g\u{03BF}ogle.com", "google.com"), // Greek omicron
        ("σας.gr", "σασ.gr"),                // final sigma kept distinct
        ("bücher.de", "bücher.com"),
        ("bücher.de", "bücher.de.example"),
    ];
    for (a, b) in pairs {
        let (x, y) = (addr(a).unwrap(), addr(b).unwrap());
        assert_ne!(x.domain, y.domain, "{a:?} vs {b:?}");
        assert_ne!(x.registrable(), y.registrable(), "{a:?} vs {b:?}");
    }
}

/// Hosts that must be stable under the whole pipeline.
const CORPUS: &[&str] = &[
    "example.com",
    "Example.COM.",
    "news.bbc.co.uk",
    "bücher.de",
    "BÜCHER.DE",
    "xn--bcher-kva.de",
    "mail.bücher.de",
    "straße.de",
    "пример.рф",
    "москва.рф",
    "例え.テスト",
    "日本語.jp",
    "한국.kr",
    "ελληνικά.gr",
    "דוגמה.co.il",
    "भारत.in",
    "مثال.com",
    "çiçek.com.tr",
    "łódź.pl",
    "københavn.dk",
    "😀.com",
    "ｅｘａｍｐｌｅ．ｃｏｍ",
    "bu\u{0308}cher.de",
    "\u{0430}pple.com",
    "g\u{03BF}\u{03BF}gle.com",
    "a_b.example.com",
    "-x-.example.com",
    "localhost",
    "10.0.0.1",
    "[192.168.0.1]",
    "",
];

#[test]
fn g07_canonical_host_is_idempotent_ascii_and_round_trips_through_display() {
    for h in CORPUS {
        let Some(c) = canonical_host(h) else {
            panic!("corpus host {h:?} must be valid");
        };
        assert_eq!(
            canonical_host(&c).as_deref(),
            Some(c.as_str()),
            "idempotent {h:?}"
        );
        if !c.starts_with('[') {
            assert!(c.is_ascii(), "{h:?} -> {c:?}");
            assert_eq!(c, c.to_ascii_lowercase(), "{h:?} -> {c:?}");
        }
        // display(canonical) -> canonical is the identity for hosts the UI would show.
        let shown = display_host(&c);
        if !is_suspicious_host(&c) {
            assert_eq!(
                canonical_host(&shown).as_deref(),
                Some(c.as_str()),
                "round trip of {h:?} via {shown:?}"
            );
        }
        // The pure registrable_domain of the canonical host is a subslice of it.
        let reg = registrable_domain(&c);
        assert!(c.contains(reg), "{h:?}: {reg:?} not in {c:?}");
    }
}

#[test]
fn g08_parsed_addresses_of_the_corpus_are_a_fixed_point() {
    for h in CORPUS.iter().filter(|h| !h.is_empty()) {
        let a = addr(h).unwrap_or_else(|| panic!("{h:?} dropped"));
        let again = first_address(a.addr().as_bytes()).unwrap_or_else(|| panic!("{h:?} re-parse"));
        assert_eq!(again.local, a.local, "{h:?}");
        assert_eq!(again.domain, a.domain, "{h:?}");
    }
}

// ========================================================= invalid Punycode ===

#[test]
fn p01_invalid_punycode_labels_are_rejected_and_fail_closed() {
    for h in [
        "xn--",
        "XN--",
        "xn--xn--",
        "xn---",
        "xn--a",
        "xn--ab",
        "xn--9",
        "xn--a.b",
        "xn--99999999999",
        "xn--é",
        "xn--a b",
        "xn--zzzzzzzzzzzz.com",
        "xn--ab--cd.com",
        "a.xn--.b",
        "mail.xn--.example.com",
    ] {
        assert_eq!(canonical_host(h), None, "{h:?}");
        assert!(is_suspicious_host(h), "fail closed: {h:?}");
        assert_eq!(display_host(h), h, "{h:?} is shown as is");
        assert!(addr(h).is_none(), "address with host {h:?} must be dropped");
    }
}

#[test]
fn p02_valid_punycode_in_any_case_is_accepted() {
    for h in [
        "xn--bcher-kva",
        "xn--zca.com",
        "xn--ls8h.la",
        "xn--e28h.com",
    ] {
        let c = canonical_host(h).unwrap_or_else(|| panic!("{h:?}"));
        assert_eq!(c, h);
        assert_eq!(canonical_host(&h.to_uppercase()).as_deref(), Some(h));
    }
}

/// Every code point that the policy rejects in a host, hidden inside an `xn--` label:
/// IDNA alone may refuse some (disallowed) and accept others (CONTEXTJ with a valid
/// context), but WhosMailing must refuse all of them, and `display_host` must keep showing
/// the Punycode form rather than the invisible one.
#[test]
fn p03_punycode_labels_decoding_to_unsafe_code_points_are_rejected() {
    let mut tried = 0;
    for cp in 0u32..0x11_0000 {
        let Some(c) = char::from_u32(cp) else {
            continue;
        };
        let bad = (cp != 0x2E && is_invisible_or_control(c))
            || is_variation_selector(c)
            || (!c.is_ascii() && c.is_whitespace());
        if !bad {
            continue;
        }
        tried += 1;
        for plain in [
            format!("a{c}b"),
            format!("{c}ab"),
            format!("ab{c}"),
            format!("é{c}"),
        ] {
            let host = format!("xn--{}.com", punycode_encode(&plain));
            assert_eq!(
                canonical_host(&host),
                None,
                "U+{cp:04X} in {plain:?}: {host}"
            );
            assert_eq!(
                display_host(&host),
                host.as_str(),
                "U+{cp:04X}: display must not decode {host}"
            );
            assert!(is_suspicious_host(&host), "U+{cp:04X}: {host}");
            assert!(addr(&host).is_none(), "U+{cp:04X}: {host} must be dropped");
            assert!(
                first_address(format!("<{}@{host}>", "x").as_bytes()).is_none(),
                "U+{cp:04X}"
            );
        }
    }
    assert!(tried > 4000, "sweep too small: {tried}");
}

#[test]
fn p04_named_bidi_and_zero_width_attacks_in_punycode() {
    // Spoof: "example" + RLO + "moc.evil" would display as "example" + "live.com" reversed.
    for (what, plain) in [
        ("RLO", "ex\u{202E}moc"),
        ("LRE", "a\u{202A}b"),
        ("PDF", "a\u{202C}b"),
        ("RLI", "a\u{2067}b"),
        ("PDI", "a\u{2069}b"),
        ("ALM", "a\u{061C}b"),
        ("LRM", "a\u{200E}b"),
        ("RLM", "a\u{200F}b"),
        ("ZWSP", "pay\u{200B}pal"),
        ("ZWNJ", "pay\u{200C}pal"),
        ("ZWJ", "pay\u{200D}pal"),
        ("WJ", "pay\u{2060}pal"),
        ("BOM", "pay\u{FEFF}pal"),
        ("SHY", "pay\u{00AD}pal"),
        ("CGJ", "pay\u{034F}pal"),
        ("tag", "pay\u{E0041}pal"),
        ("ESC", "pay\u{1B}pal"),
        ("NUL", "pay\u{0}pal"),
        ("C1", "pay\u{85}pal"),
        ("NBSP", "pay\u{A0}pal"),
        ("VS16", "pay\u{FE0F}pal"),
    ] {
        let host = format!("xn--{}.com", punycode_encode(plain));
        assert_eq!(canonical_host(&host), None, "{what}: {host}");
        assert!(addr(&host).is_none(), "{what}: {host}");
        assert_eq!(display_host(&host), host.as_str(), "{what}");
        // Two such labels, or one in the middle of a legitimate host.
        let nested = format!("mail.{host}");
        assert_eq!(canonical_host(&nested), None, "{what}: {nested}");
        assert!(addr(&nested).is_none(), "{what}: {nested}");
    }
}

#[test]
fn p05_hostile_unicode_spelling_of_the_same_attacks_is_rejected_too() {
    for s in [
        "ex\u{202E}ample.com",
        "pay\u{200B}pal.com",
        "pay\u{200D}pal.com",
        "pay\u{FEFF}pal.com",
        "pay\u{FE0F}pal.com",
        "pay\u{A0}pal.com",
        "pay\u{E0041}pal.com",
        "pay\u{2066}pal.com",
        "xn--bcher-kva.de\u{200B}",
        "\u{200B}xn--bcher-kva.de",
    ] {
        assert_eq!(canonical_host(s), None, "{s:?}");
        assert!(addr(s).is_none(), "{s:?}");
    }
}

// ===================================================== lengths, emoji, IPs ===

#[test]
fn l01_label_lengths_around_the_dns_limits_are_kept_not_crashed_on() {
    for n in [1usize, 62, 63, 64, 65, 100, 200, 250] {
        let label = "a".repeat(n);
        let host = format!("{label}.com");
        assert_eq!(
            canonical_host(&host).as_deref(),
            Some(host.as_str()),
            "ascii label {n}"
        );
        let a = addr(&host).unwrap_or_else(|| panic!("ascii label {n} dropped"));
        assert_eq!(a.domain, host);
        assert_eq!(a.registrable(), host);
        // The same length of a non-ASCII label.
        let idn = format!("{}.com", "é".repeat(n));
        let c = canonical_host(&idn).unwrap_or_else(|| panic!("idn label {n} rejected"));
        assert!(c.starts_with("xn--") && c.is_ascii(), "{n}");
        assert_eq!(canonical_host(&c).as_deref(), Some(c.as_str()));
        assert_eq!(display_host(&c), idn.as_str(), "display of idn label {n}");
    }
}

#[test]
fn l02_hosts_around_and_above_253_bytes() {
    let label = "a".repeat(61);
    for labels in [3usize, 4, 5] {
        // 3 labels of 61 + dots + ".com" = 191; 4 = 253; 5 = 315.
        let host = format!("{}com", format!("{label}.").repeat(labels));
        let n = host.len();
        assert_eq!(
            canonical_host(&host).as_deref(),
            Some(host.as_str()),
            "{n} bytes"
        );
        match addr(&host) {
            Some(a) => {
                assert_eq!(a.domain, host, "{n} bytes");
                assert_eq!(a.registrable(), format!("{label}.com"));
            }
            // The only acceptable reason is the documented 320-byte address cap.
            None => assert!(n + 2 > 320, "{n}-byte host dropped below the address cap"),
        }
    }
    // Exactly at and just over the 320-byte address limit ("u@" + host).
    let at = format!("{}.{}", "a".repeat(63), "b".repeat(63));
    let pad = |total: usize| {
        let mut host = String::new();
        while host.len() + 2 < total {
            host.push_str(&at);
            host.push('.');
        }
        host.push_str("com");
        host.truncate(total - 2);
        host
    };
    let ok = addr(&pad(320));
    let too_long = addr(&pad(321));
    assert!(too_long.is_none(), "321-byte address must be dropped");
    if let Some(a) = ok {
        assert!(a.addr().len() <= 320);
    }
}

#[test]
fn l03_unicode_hosts_never_expand_beyond_the_store_host_limit() {
    // Worst measured expansion of a code point under UTS 46 + Punycode is about 2.4x;
    // an address is at most 320 bytes, the store refuses hosts above 4 KiB.
    for unit in ["㌖", "㍿", "ǆ", "ﬃ", "①", "㎒", "é", "例", "😀", "𠀀"] {
        for n in [1usize, 10, 50, 100] {
            let host = format!("{}.com", unit.repeat(n));
            if let Some(a) = addr(&host) {
                assert!(
                    a.domain.len() <= 4096,
                    "{unit} x{n}: {} bytes",
                    a.domain.len()
                );
                assert!(a.domain.is_ascii());
                assert!(a.addr().len() <= 4096 + 400);
            }
            if let Some(c) = canonical_host(&host) {
                assert!(c.len() <= host.len() * 3 + 16, "{unit} x{n}");
            }
        }
    }
}

#[test]
fn l04_emoji_domains() {
    let a = addr("😀.com").expect("emoji host is valid IDNA");
    assert_eq!(a.domain, "xn--e28h.com");
    assert_eq!(a.registrable(), "xn--e28h.com");
    assert_eq!(a.display_domain(), "😀.com");
    assert!(
        a.is_suspicious(),
        "emoji is outside the General Security Profile"
    );
    assert_eq!(addr("xn--e28h.com").unwrap().domain, a.domain);
    assert_eq!(addr("💩.la").unwrap().domain, "xn--ls8h.la");
    // Emoji with a variation selector, a keycap or a ZWJ sequence carry invisible
    // characters: the whole policy (README) drops them.
    for host in [
        "i\u{2764}\u{FE0F}.ws",
        "1\u{FE0F}\u{20E3}.com",
        "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}.com",
    ] {
        assert!(addr(host).is_none(), "{host:?}");
        assert_eq!(canonical_host(host), None, "{host:?}");
    }
    // Whatever the emoji, the outcome obeys the invariants.
    for cp in (0x1F300u32..0x1FAFF).step_by(7) {
        let c = char::from_u32(cp).unwrap();
        let host = format!("{c}.com");
        if let Some(h) = canonical_host(&host) {
            assert!(h.is_ascii());
            assert!(!display_host(&h).chars().any(unsafe_in_display));
        }
    }
}

#[test]
fn l05_ip_literals_and_bare_ips_are_unaffected() {
    for lit in [
        "[192.168.0.1]",
        "[127.0.0.1]",
        "[IPv6:2001:db8::1]",
        "[IPv6:::1]",
        "[IPv6:2001:DB8::1]", // case is kept verbatim
    ] {
        assert_eq!(canonical_host(lit).as_deref(), Some(lit), "{lit}");
        let a = addr(lit).unwrap_or_else(|| panic!("{lit} dropped"));
        // The address of an IPv6 literal gets the one fixed host (round 9: the exact
        // literal is not kept); `canonical_host` itself still keeps a literal verbatim.
        let want = if lit.starts_with("[IPv6") {
            IPV6_LITERAL_HOST
        } else {
            lit
        };
        assert_eq!(a.domain, want);
        assert_eq!(a.registrable(), want);
        assert!(!a.is_suspicious(), "{lit}");
        assert!(
            matches!(a.display_domain(), Cow::Borrowed(s) if s == want),
            "{lit}"
        );
        assert!(!is_suspicious_host(lit));
        assert_eq!(display_host(lit), lit);
    }
    assert_eq!(canonical_host("10.0.0.1.").as_deref(), Some("10.0.0.1"));
    assert_eq!(addr("10.0.0.1").unwrap().registrable(), "10.0.0.1");
    // Full-width digits are mapped to the same bare IPv4 key.
    assert_eq!(
        canonical_host("１９２.１６８.０.１").as_deref(),
        Some("192.168.0.1")
    );
    assert_eq!(
        addr("１９２.１６８.０.１").unwrap().registrable(),
        "192.168.0.1"
    );
    // Control characters inside a literal are still rejected.
    for bad in ["[1.2.3.4\u{1b}]", "[1.2.3.4\u{200B}]", "[\u{202E}1.2.3.4]"] {
        assert_eq!(canonical_host(bad), None, "{bad:?}");
    }
}

// =================================================== display & output safety ===

/// For every code point: whatever `canonical_host` accepts is ASCII and its
/// `display_host` form carries no control / bidi / invisible character, no variation
/// selector and no non-ASCII space.
#[test]
fn d01_display_form_is_clean_for_every_code_point() {
    let mut accepted = 0u32;
    for cp in 0u32..0x11_0000 {
        let Some(c) = char::from_u32(cp) else {
            continue;
        };
        for host in [
            format!("a{c}b.com"),
            format!("{c}.example"),
            format!("x.{c}{c}"),
        ] {
            let Some(h) = canonical_host(&host) else {
                continue;
            };
            accepted += 1;
            assert!(h.is_ascii(), "U+{cp:04X}: {h:?} is not ASCII");
            let shown = display_host(&h);
            if let Some(bad) = shown.chars().find(|&x| unsafe_in_display(x)) {
                panic!("U+{cp:04X}: display of {h:?} holds U+{:04X}", bad as u32);
            }
            // Through the address API as well (ASCII separators change the parse, skip them).
            if let Some(a) = addr(&host).filter(|_| cp >= 0x80) {
                assert_eq!(a.domain, h);
                assert!(!a.display_domain().chars().any(unsafe_in_display));
                assert!(!a.display_registrable().chars().any(unsafe_in_display));
            }
        }
    }
    assert!(accepted > 100_000, "sweep accepted only {accepted} hosts");
}

/// Hosts the policy rejects never come back through `display_host` as something else.
#[test]
fn d02_display_host_never_invents_unsafe_characters_from_arbitrary_labels() {
    for cp in 0u32..0x11_0000 {
        let Some(c) = char::from_u32(cp) else {
            continue;
        };
        // A hand-written `xn--`-free canonical-looking host holding the code point.
        let host = format!("a{c}b.com");
        let shown = display_host(&host);
        if is_invisible_or_control(c) || is_variation_selector(c) {
            // Unchanged input (nothing was decoded) is acceptable; a *cleaned* or
            // reinterpreted output must not hide the character from the caller.
            assert!(
                shown == host.as_str() || !shown.chars().any(unsafe_in_display),
                "U+{cp:04X}"
            );
        }
    }
}

#[test]
fn d03_every_parsed_address_domain_is_free_of_the_invisible_class() {
    let inputs = [
        "u@ex\u{200B}ample.com",
        "u@bücher.de\u{200E}",
        "u@\u{202E}moc.elpmaxe",
        "u@a\u{FE0F}.com",
        "u@a\u{00A0}b.com",
        "u@a\u{0600}b.com",
        "u@a\u{E0041}.com",
        "u@bücher.de",
        "u@xn--bcher-kva.de",
    ];
    for i in inputs {
        if let Some(a) = first_address(i.as_bytes()) {
            for field in [&a.local, &a.domain, &a.addr(), &a.registrable().to_owned()] {
                assert!(!field.chars().any(unsafe_in_display), "{i:?} -> {field:?}");
            }
            assert!(!a.display_domain().chars().any(unsafe_in_display), "{i:?}");
        }
    }
}

// ===================================================== homoglyph detection ===

#[test]
fn s01_every_cyrillic_and_greek_letter_inside_a_latin_label_is_flagged() {
    for c in ('а'..='я').chain('α'..='ω') {
        let unicode = format!("pay{c}pal.com");
        assert!(is_suspicious_host(&unicode), "{unicode}");
        let ascii = canonical_host(&unicode).unwrap_or_else(|| panic!("{unicode} invalid"));
        assert!(is_suspicious_host(&ascii), "{ascii} (from {unicode})");
        let a = addr(&unicode).unwrap();
        assert!(a.is_suspicious(), "{unicode}");
        assert_eq!(a.domain, ascii);
        // Flagged, never merged with the genuine domain.
        assert_ne!(a.registrable(), "paypal.com");
        assert_ne!(a.registrable(), "paypal.com", "{unicode}");
    }
}

#[test]
fn s02_famous_homograph_attacks_are_flagged_in_both_spellings() {
    for host in [
        "\u{0430}pple.com",                             // Cyrillic a
        "app\u{04CF}e.com",                             // Cyrillic palochka
        "\u{0430}\u{0440}\u{0440}\u{04CF}\u{0435}.com", // all Cyrillic apple
        "g\u{043E}\u{043E}gle.com",                     // Cyrillic o o
        "g\u{03BF}\u{03BF}gle.com",                     // Greek o o
        "micr\u{043E}s\u{043E}ft.com",
        "paypa\u{04CF}.com",
        "amaz\u{043E}n.com",
        "faceb\u{043E}\u{043E}k.com",
        "\u{0441}\u{043E}\u{0440}.com", // all-Cyrillic "cop"
        "mail.\u{0430}pple.com",
        "apple.\u{0441}om",    // look-alike in the TLD
        "\u{03BF}\u{03C1}.gr", // all-Greek omicron + rho
    ] {
        assert!(is_suspicious_host(host), "{host:?}");
        let ascii = canonical_host(host).unwrap();
        assert!(is_suspicious_host(&ascii), "{ascii}");
        assert!(ascii.contains("xn--"), "{ascii}");
    }
}

#[test]
fn s03_legitimate_idns_are_not_flagged() {
    for host in [
        "bücher.de",
        "пример.рф",
        "例え.テスト",
        "münchen.de",
        "café.fr",
        "straße.de",
        "москва.рф",
        "россия.рф",
        "çiçek.com.tr",
        "łódź.pl",
        "københavn.dk",
        "ærø.dk",
        "日本語.jp",
        "ニュース.jp",
        "中国.cn",
        "中文.com",
        "한국.kr",
        "דוגמה.co.il",
        "भारत.in",
        "ελληνικά.gr",
        "مثال.com",
        "mañana.es",
        "xn--bcher-kva.de",
        "mail.bücher.de",
    ] {
        assert!(!is_suspicious_host(host), "{host:?}");
        let ascii = canonical_host(host).unwrap_or_else(|| panic!("{host:?}"));
        assert!(!is_suspicious_host(&ascii), "{ascii} (from {host:?})");
        assert!(!addr(host).unwrap().is_suspicious(), "{host:?}");
    }
}

#[test]
fn s04_every_latin_accent_is_clean_in_a_latin_word() {
    for c in "àáâãäåçèéêëìíîïñòóôõöùúûüýÿāăąćčďđēėęěğīįłńňōőřśşšťūůűųźżž".chars()
    {
        let host = format!("pr{c}ss.com");
        assert!(!is_suspicious_host(&host), "{host}");
        let ascii = canonical_host(&host).unwrap();
        assert!(!is_suspicious_host(&ascii), "{ascii}");
    }
}

#[test]
fn s05_ascii_hosts_and_look_alikes_outside_scope_are_not_flagged() {
    // Documented as out of scope: ASCII look-alikes.
    for host in [
        "paypa1.com",
        "rnicrosoft.com",
        "arnazon.com",
        "g00gle.com",
        "example.com",
    ] {
        assert!(!is_suspicious_host(host), "{host}");
    }
}

#[test]
fn s06_name_impersonation_survives_idn_spellings_of_the_real_host() {
    // The real address is bücher.de in any spelling: the name repeating it is not an impersonation.
    for domain in ["xn--bcher-kva.de", "bücher.de", "BÜCHER.DE."] {
        assert!(
            !name_impersonates_address("Support@Bücher.DE", "support", domain),
            "{domain}"
        );
        assert!(!name_impersonates_address(
            "support@xn--bcher-kva.de.",
            "support",
            domain
        ));
    }
    // Another host, a Cyrillic look-alike or another local part is.
    assert!(name_impersonates_address(
        "support@bücher.de",
        "support",
        "evil.example"
    ));
    assert!(name_impersonates_address(
        "support@\u{0431}ücher.de",
        "support",
        "xn--bcher-kva.de"
    ));
    assert!(name_impersonates_address(
        "sales@bücher.de",
        "support",
        "xn--bcher-kva.de"
    ));
    // A trailing-dot or case spelling of an address inside brackets and quotes.
    assert!(name_impersonates_address(
        "\"Apple\" <Billing@Apple.COM.>",
        "x",
        "evil.example"
    ));
    // Hostile hosts inside the name never panic and never count as the real one.
    assert!(name_impersonates_address(
        "a@xn--.com",
        "a",
        "xn--.com.example"
    ));
}

// ================================================================ performance ===

fn bound(release: Duration, debug: Duration) -> Duration {
    if cfg!(debug_assertions) {
        debug
    } else {
        release
    }
}

#[test]
fn f01_ten_thousand_unique_idn_hosts_parse_in_reasonable_time() {
    let hosts: Vec<String> = (0..10_000)
        .map(|i| format!("m{i}ü{}.例え{i}.テスト", i % 97))
        .collect();
    let start = Instant::now();
    let mut keys = HashSet::new();
    for h in &hosts {
        let a = first_address(format!("User {i} <u@{h}>", i = h.len()).as_bytes()).expect(h);
        assert!(a.domain.is_ascii());
        keys.insert(a.domain);
    }
    let took = start.elapsed();
    assert_eq!(
        keys.len(),
        hosts.len(),
        "unique hosts must keep unique keys"
    );
    println!("10k first_address: {took:?}");
    assert!(
        took < bound(Duration::from_secs(2), Duration::from_secs(20)),
        "{took:?}"
    );

    // The same hosts as address lists. One list is capped at MAX_ADDRESSES entries and
    // MAX_HEADER_BYTES bytes (F4), so parse them in chunks that fit under both caps.
    const CHUNK: usize = 500;
    let lists: Vec<String> = hosts
        .chunks(CHUNK)
        .enumerate()
        .map(|(c, chunk)| {
            chunk
                .iter()
                .enumerate()
                .map(|(i, h)| format!("u{}@{h}", c * CHUNK + i))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .collect();
    assert!(
        lists
            .iter()
            .all(|l| l.len() < MAX_HEADER_BYTES && CHUNK < MAX_ADDRESSES)
    );
    let start = Instant::now();
    let parsed: Vec<Address> = lists
        .iter()
        .flat_map(|l| parse_address_list(l.as_bytes()))
        .collect();
    let took = start.elapsed();
    println!("10k parse_address_list (chunks of {CHUNK}): {took:?}");
    assert_eq!(parsed.len(), hosts.len());
    let listed: HashSet<&str> = parsed.iter().map(|a| a.domain.as_str()).collect();
    assert_eq!(
        listed.len(),
        hosts.len(),
        "every host comes back, none merged"
    );
    assert!(
        took < bound(Duration::from_secs(2), Duration::from_secs(20)),
        "{took:?}"
    );

    // Spoofing check and display over the canonical forms.
    let canon: Vec<String> = hosts.iter().map(|h| canonical_host(h).unwrap()).collect();
    let start = Instant::now();
    let flagged = canon.iter().filter(|c| is_suspicious_host(c)).count();
    let shown: usize = canon.iter().map(|c| display_host(c).len()).sum();
    let took = start.elapsed();
    println!("10k suspicious + display: {took:?} ({flagged} flagged, {shown} bytes shown)");
    assert_eq!(flagged, 0);
    assert!(
        took < bound(Duration::from_secs(2), Duration::from_secs(20)),
        "{took:?}"
    );
}

#[test]
fn f02_scaling_is_not_quadratic() {
    let time = |n: usize| {
        let hosts: Vec<String> = (0..n).map(|i| format!("é{i}.пример{i}.рф")).collect();
        let start = Instant::now();
        let ok = hosts.iter().filter(|h| canonical_host(h).is_some()).count();
        assert_eq!(ok, n);
        start.elapsed().max(Duration::from_micros(50))
    };
    let small = time(2_000);
    let large = time(20_000);
    println!("2k: {small:?}, 20k: {large:?}");
    // Linear is 10x; allow a wide margin for noise, quadratic would be 100x.
    assert!(
        large < small * 60 + Duration::from_millis(200),
        "{small:?} -> {large:?}"
    );
}

#[test]
fn f03_pathological_single_hosts_stay_fast() {
    let limit = bound(Duration::from_secs(2), Duration::from_secs(15));
    let big_label = format!("{}.com", "é".repeat(60_000));
    let many_labels = "é.".repeat(50_000);
    let cyrillic = "а".repeat(100_000);
    let punycode_chain = "xn--bcher-kva.".repeat(20_000);
    let dots = ".".repeat(200_000);
    let invalid_chain = "xn--.".repeat(30_000);
    for (what, host) in [
        ("one 60k-char label", big_label.as_str()),
        ("50k labels", many_labels.as_str()),
        ("100k Cyrillic letters", cyrillic.as_str()),
        ("20k punycode labels", punycode_chain.as_str()),
        ("200k dots", dots.as_str()),
        ("30k invalid xn-- labels", invalid_chain.as_str()),
    ] {
        let start = Instant::now();
        let c = canonical_host(host);
        let _ = is_suspicious_host(host);
        let _ = display_host(host);
        let _ = registrable_domain(host);
        if let Some(c) = &c {
            let _ = display_host(c);
            let _ = is_suspicious_host(c);
        }
        let took = start.elapsed();
        println!("{what}: {took:?}");
        assert!(took < limit, "{what}: {took:?}");
        // As an address (it will be dropped by the 320-byte cap, but must be fast).
        let start = Instant::now();
        assert!(
            first_address(format!("u@{host}").as_bytes()).is_none(),
            "{what}"
        );
        assert!(start.elapsed() < limit, "{what} as address");
    }
    // A long name full of @-tokens for the impersonation check.
    let name = "a@b.c ".repeat(5_000);
    let start = Instant::now();
    let _ = name_impersonates_address(&name, "x", "y.com");
    assert!(start.elapsed() < limit);
}

// =========================================== confirmed defects (ignored) ===

/// QA-4 BUG-1 (medium). `canonical_host` runs UTS 46 with `UseSTD3ASCIIRules=false`, so
/// code points that *map to* ASCII punctuation come out of it: U+FF20 -> `@`, U+FF0F -> `/`,
/// U+FF0C -> `,`, U+FF1E -> `>`, U+FE6B -> `@`, U+2100 -> `a/c`, U+2474 -> `(1)`, ...
/// A canonical host must stay within `[a-z0-9_.-]` (LDH plus the underscore the README keeps
/// valid); WHATWG URL rejects the same "forbidden domain code points" after IDNA.
/// 281 code points of the "a{c}b.com" sweep violate it (counted by this test).
#[test]
fn b01_canonical_host_output_is_limited_to_ldh_and_underscore() {
    let mut offenders = Vec::new();
    for cp in 0x80u32..0x11_0000 {
        let Some(c) = char::from_u32(cp) else {
            continue;
        };
        if let Some(h) = canonical_host(&format!("a{c}b.com"))
            && h.bytes().any(|b| {
                !(b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.'))
            })
        {
            offenders.push(format!("U+{cp:04X} -> {h:?}"));
        }
    }
    assert!(
        offenders.is_empty(),
        "{} code points map to non-LDH ASCII in a host, first: {:?}",
        offenders.len(),
        &offenders[..offenders.len().min(8)]
    );
}

/// QA-4 BUG-1b (medium): the consequence. `u@a＠b.com` (U+FF20) is stored as local `u`,
/// domain `a@b.com`; `addr()` is `u@a@b.com`, which every later split on the last `@`
/// reads as local `u@a` at `b.com`: the sender identity is not a fixed point of the
/// parser, and a mailbox on `evil＠apple.com` is shown as `evil@apple.com`.
#[test]
fn b02_full_width_at_sign_in_a_host_does_not_change_the_address() {
    for s in [
        "u@a\u{FF20}b.com",
        "u@a\u{FE6B}b.com",
        "u@evil\u{FF20}apple.com",
        "N <u@x\u{FF20}y.com>",
    ] {
        match first_address(s.as_bytes()) {
            None => {} // rejecting the host is an acceptable fix
            Some(a) => {
                let again = first_address(a.addr().as_bytes()).expect("re-parse");
                assert_eq!(
                    (again.local.as_str(), again.domain.as_str()),
                    (a.local.as_str(), a.domain.as_str()),
                    "{s:?}: addr() = {:?}",
                    a.addr()
                );
                assert!(!a.domain.contains('@'), "{s:?}: domain {:?}", a.domain);
            }
        }
    }
}

/// QA-4 BUG-1c (low): `u@evil.example／apple.com` (U+FF0F) is kept as host
/// `evil.example/apple.com`; a UI that renders the sender domain shows a URL-like path, and
/// `,` / `<` / `>` / `"` produce hosts that break CSV / header / HTML round trips.
#[test]
fn b03_url_and_list_punctuation_never_survives_in_a_domain() {
    for s in [
        "u@evil.example\u{FF0F}apple.com",
        "u@a\u{FF0C}b.com",
        "u@a\u{FF1C}b.com",
        "u@a\u{FF1E}b.com",
        "u@a\u{FF02}b.com",
        "u@a\u{FF1A}b.com",
    ] {
        if let Some(a) = first_address(s.as_bytes()) {
            assert!(
                !a.domain.contains(['/', ',', '<', '>', '"', ':', ';', '@']),
                "{s:?} -> domain {:?}",
                a.domain
            );
        }
    }
}

/// QA-4 BUG-1d (low): U+00A8 (diaeresis), U+00AF, U+00B4, U+00B8, U+02D8.. map to a space
/// plus a combining mark, so `a¨b.com` canonicalizes to a Punycode label that *decodes to a
/// host containing U+0020*; `display_domain()` then shows `a ̈b.com`.
#[test]
fn b04_display_domain_never_contains_whitespace() {
    let mut offenders = Vec::new();
    for cp in 0x80u32..0x11_0000 {
        let Some(c) = char::from_u32(cp) else {
            continue;
        };
        if let Some(h) = canonical_host(&format!("a{c}b.com"))
            && display_host(&h).chars().any(char::is_whitespace)
        {
            offenders.push(cp);
        }
    }
    assert!(
        offenders.is_empty(),
        "{} code points, first {:?}",
        offenders.len(),
        &offenders[..offenders.len().min(8)]
    );
}

/// QA-4 BUG-2 (low-medium): anything between brackets is treated as an "IP literal" and kept
/// verbatim: no lowercasing, no IDNA, no spoof check, non-ASCII allowed. `u@[аpple.com]`
/// (Cyrillic а) has a non-ASCII `domain`, is not flagged, and `u@[PayPal.com]` does not group
/// with `u@[paypal.com]`. The README promises an ASCII canonical `domain`.
#[test]
fn b05_bracketed_text_that_is_not_an_ip_literal_is_still_canonicalized() {
    for s in ["u@[\u{0430}pple.com]", "u@[é]", "u@[b\u{00FC}cher.de]"] {
        if let Some(a) = first_address(s.as_bytes()) {
            assert!(
                a.domain.is_ascii(),
                "{s:?} -> non-ASCII domain {:?}",
                a.domain
            );
        }
    }
    let upper = first_address(b"u@[PayPal.com]");
    let lower = first_address(b"u@[paypal.com]");
    if let (Some(u), Some(l)) = (upper, lower) {
        assert_eq!(u.domain, l.domain, "case spellings of one bracketed host");
    }
    // A Cyrillic look-alike inside brackets must at least be flagged.
    if let Some(a) = first_address("u@[\u{0430}pple.com]".as_bytes()) {
        assert!(a.is_suspicious() || a.domain.is_ascii());
    }
}

/// QA-4 BUG-3 (low): `name_impersonates_address` only looks for an ASCII `@`. A display name
/// `support＠apple.com` (U+FF20 or U+FE6B, visually identical) on a message from
/// `x@evil.example` is not flagged, while `support@apple.com` is.
#[test]
fn b06_full_width_at_in_a_display_name_is_still_an_impersonation() {
    for name in [
        "support\u{FF20}apple.com",
        "support\u{FE6B}apple.com",
        "Apple <billing\u{FF20}apple.com>",
    ] {
        assert!(
            name_impersonates_address(name, "x", "evil.example"),
            "{name:?}"
        );
    }
    let a = first_address("\"support\u{FF20}apple.com\" <x@evil.example>".as_bytes()).unwrap();
    assert!(a.name_impersonates_address());
}

/// QA-4 BUG-4 (low, false positive): the "non-ASCII but skeleton all ASCII" rule flags real
/// French, Danish and Norwegian words because UTS 39 maps `œ` to `oe` and `æ` to `ae`:
/// `cœur.fr`, `sœur.fr`, `œuvre.fr`, `æble.dk` get the spoofing badge. A Latin-script label
/// cannot be a whole-script look-alike of ASCII, so the rule only needs to apply to labels
/// that are not Latin.
#[test]
fn b07_french_and_danish_ligature_words_are_not_suspicious() {
    for host in [
        "cœur.fr",
        "sœur.fr",
        "œuvre.fr",
        "nœud.fr",
        "æble.dk",
        "ærfugl.no",
    ] {
        assert!(!is_suspicious_host(host), "{host}");
        let ascii = canonical_host(host).unwrap();
        assert!(!is_suspicious_host(&ascii), "{ascii}");
    }
}
