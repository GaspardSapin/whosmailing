//! G3: UTS 46 host canonicalization, mixed-script / confusable detection and
//! display-name impersonation (SECURITY.md G3).
//!
//! Sections one to three cover the public helpers; the last section (`stored_*`)
//! checks that `Address::domain` and `registrable()` hold the ASCII (Punycode)
//! canonical form.

use whosmailing_headers::{
    Address, canonical_host, display_host, first_address, is_suspicious_host,
    name_impersonates_address, parse_address_list, registrable_domain,
};

fn host(input: &str) -> Option<String> {
    canonical_host(input)
}

// --- canonical_host ------------------------------------------------------------------------------

#[test]
fn i01_unicode_and_punycode_spellings_share_one_key() {
    let key = Some("xn--bcher-kva.de".to_string());
    for input in [
        "bücher.de",
        "Bücher.DE",
        "BÜCHER.DE.",
        "xn--bcher-kva.de",
        "XN--BCHER-KVA.DE",
        "  xn--bcher-kva.de. ",
        "bu\u{0308}cher.de", // decomposed ü: NFC-normalized by UTS 46
    ] {
        assert_eq!(host(input), key, "{input:?}");
    }
}

#[test]
fn i02_ascii_hosts_are_lowercased_only() {
    assert_eq!(host("Example.COM").as_deref(), Some("example.com"));
    assert_eq!(host("news.bbc.co.uk.").as_deref(), Some("news.bbc.co.uk"));
    assert_eq!(host("localhost").as_deref(), Some("localhost"));
    assert_eq!(host("").as_deref(), Some(""));
    assert_eq!(host("a_b.example.com").as_deref(), Some("a_b.example.com"));
    assert_eq!(host("-a-.example.com").as_deref(), Some("-a-.example.com"));
    // Empty labels are invalid (RFC 5321 / RFC 1035): leading dot, double dot.
    assert_eq!(host("a..b"), None);
    assert_eq!(host(".a.b"), None);
    assert_eq!(host("a...b"), None);
    assert_eq!(host("a.b.").as_deref(), Some("a.b")); // one trailing dot is stripped
    assert_eq!(host("a.b..").as_deref(), Some("a.b")); // all trailing dots are stripped
    // IP literals are kept verbatim.
    assert_eq!(host("[192.168.0.1]").as_deref(), Some("[192.168.0.1]"));
    assert_eq!(
        host("[IPv6:2001:DB8::1]").as_deref(),
        Some("[IPv6:2001:DB8::1]")
    );
}

#[test]
fn i03_uts46_mapping_is_non_transitional() {
    // ß is kept (xn--stra-yna), not mapped to ss: non-transitional processing.
    assert_eq!(host("straße.de").as_deref(), Some("xn--strae-oqa.de"));
    assert_ne!(host("straße.de"), host("strasse.de"));
    // Final sigma (ς) is kept distinct from σ: no transitional mapping.
    assert_ne!(host("σας.gr"), host("σασ.gr"));
    assert_eq!(host("ΣΑΣ.gr"), host("σασ.gr"));
    // Full-width letters and the ideographic full stop are mapped.
    assert_eq!(
        host("ｅｘａｍｐｌｅ。ｃｏｍ").as_deref(),
        Some("example.com")
    );
    // Non-Latin IDN hosts.
    assert_eq!(host("почта.рф").as_deref(), Some("xn--80a1acny.xn--p1ai"));
    assert_eq!(
        host("例え.テスト").as_deref(),
        Some("xn--r8jz45g.xn--zckzah")
    );
}

#[test]
fn i04_invalid_idna_is_rejected() {
    for input in [
        "xn--.com",
        "xn--a-.com",
        "xn--n3h-.com",         // trailing hyphen delimiter with no digits
        "xn--zzzzzzzzzzzz.com", // overflowing Punycode
        "a.xn--.b",
        "\u{FFFD}.com",   // replacement character is disallowed
        "a\u{2028}b.com", // line separator
        "a\u{3000}b.com", // ideographic space
        "\u{0300}a.com",  // label starting with a combining mark
    ] {
        assert_eq!(host(input), None, "{input:?}");
    }
}

#[test]
fn i05_unsafe_characters_stay_rejected_before_and_after_idna() {
    for input in [
        "ex\u{200B}ample.com",
        "ex\u{200D}ample.com",
        "ex\u{202E}ample.com",
        "x\u{0600}.com", // Cf (G21)
        "a\u{1b}.com",
        "a\u{FE0F}.com",
        "a\u{00A0}b.com",
        "[1.2.3.4\u{7}]",
    ] {
        assert_eq!(host(input), None, "{input:?}");
    }
    // Punycode labels that decode to a zero-width joiner or non-joiner after a
    // valid context (KA + VIRAMA + ZWJ + SSA; Persian PE + ZWNJ + ALEF): both are legal
    // IDNA 2008 CONTEXTJ uses, so UTS 46 accepts them, but the Unicode form would carry an
    // invisible character, so the host is rejected like its Unicode spelling.
    for label in ["xn--11b2ezcw70k.com", "xn--mgb7oy04e.com"] {
        assert!(
            idna_accepts(label),
            "{label:?} must be valid IDNA, or this test proves nothing"
        );
        assert_eq!(host(label), None, "{label:?}");
    }
}

/// `true` when plain UTS 46 (the `idna` crate, no WhosMailing rule) accepts `host`.
fn idna_accepts(host: &str) -> bool {
    idna::domain_to_ascii(host).is_ok()
}

#[test]
fn i06_hostile_and_degenerate_input_never_panics() {
    let long = format!("{}.com", "é".repeat(150));
    let huge = "ü".repeat(10_000);
    for input in [
        "",
        ".",
        "...",
        "xn--",
        "XN--",
        "xn--xn--",
        "[",
        "]",
        "😀.😀",
        "\u{0}",
        "a@b",
        &long,
        &huge,
    ] {
        let _ = host(input);
        let _ = display_host(input);
        let _ = is_suspicious_host(input);
    }
}

// --- display_host --------------------------------------------------------------------------------

#[test]
fn i07_display_form_is_unicode() {
    assert_eq!(display_host("xn--bcher-kva.de"), "bücher.de");
    assert_eq!(display_host("mail.xn--bcher-kva.de"), "mail.bücher.de");
    assert_eq!(display_host("xn--80a1acny.xn--p1ai"), "почта.рф");
    assert_eq!(display_host("XN--BCHER-KVA.DE"), "bücher.de");
    // Round trip with the canonical form.
    for unicode in ["bücher.de", "почта.рф", "例え.テスト", "straße.de"] {
        let ascii = host(unicode).expect(unicode);
        assert_eq!(display_host(&ascii), unicode);
    }
}

#[test]
fn i08_display_form_leaves_other_hosts_alone() {
    for input in [
        "example.com",
        "News.Example.COM",
        "[192.168.0.1]",
        "localhost",
        "",
        "xn--.com", // does not decode: returned unchanged
        "xn--a-.com",
    ] {
        assert_eq!(display_host(input), input, "{input:?}");
    }
}

#[test]
fn i09_address_display_helpers() {
    let a = Address {
        name: String::new(),
        local: "u".into(),
        domain: "mail.xn--bcher-kva.de".into(),
    };
    assert_eq!(a.display_domain(), "mail.bücher.de");
    assert_eq!(a.registrable(), "xn--bcher-kva.de");
    assert_eq!(a.display_registrable(), "bücher.de");
    assert!(!a.is_suspicious());
    let plain = Address {
        name: String::new(),
        local: "u".into(),
        domain: "news.example.com".into(),
    };
    assert_eq!(plain.display_domain(), "news.example.com");
    assert!(matches!(
        plain.display_domain(),
        std::borrow::Cow::Borrowed(_)
    ));
}

// --- is_suspicious_host --------------------------------------------------------------------------

#[test]
fn i10_cyrillic_apple_is_suspicious_in_both_spellings() {
    assert!(is_suspicious_host("\u{0430}pple.com"));
    assert!(is_suspicious_host(
        &host("\u{0430}pple.com").expect("valid IDNA")
    ));
    assert_eq!(
        host("\u{0430}pple.com").as_deref(),
        Some("xn--pple-43d.com")
    );
    assert!(is_suspicious_host("xn--pple-43d.com"));
    assert!(is_suspicious_host("mail.xn--pple-43d.com"));
    assert!(!is_suspicious_host("apple.com"));
}

#[test]
fn i11_common_mixed_script_attacks() {
    for input in [
        "g\u{03BF}\u{03BF}gle.com",                     // Greek omicrons
        "micr\u{043E}soft.com",                         // Cyrillic o
        "paypa\u{04CF}.com",                            // Cyrillic palochka for l
        "\u{0430}\u{0440}\u{0440}\u{04CF}\u{0435}.com", // all-Cyrillic "apple"
        "amaz\u{043E}n.com",
        "bank.c\u{043E}m", // look-alike in the TLD
    ] {
        assert!(is_suspicious_host(input), "{input:?}");
    }
}

#[test]
fn i12_legitimate_idn_and_ascii_hosts_are_not_suspicious() {
    for input in [
        "bücher.de",
        "xn--bcher-kva.de",
        "straße.de",
        "почта.рф",
        "例え.テスト",
        "中国.cn",
        "münchen.de",
        "example.com",
        "[192.168.0.1]",
        "10.0.0.1",
        "",
    ] {
        assert!(!is_suspicious_host(input), "{input:?}");
    }
}

#[test]
fn i13_malformed_punycode_is_suspicious() {
    assert!(is_suspicious_host("xn--.com"));
    assert!(is_suspicious_host("a.xn--zzzzzzzzzzzz.com"));
}

// --- name_impersonates_address -------------------------------------------------------------------

#[test]
fn i14_name_that_looks_like_another_address() {
    let flagged = |name: &str| name_impersonates_address(name, "x", "evil.example");
    assert!(flagged("support@apple.com"));
    assert!(flagged("Apple <support@apple.com>"));
    assert!(flagged("security@paypal.com via Helpdesk"));
    assert!(flagged("support@\u{0430}pple.com"));
    assert!(!flagged("Apple Support"));
    assert!(!flagged("x@evil.example"));
    assert!(!flagged("X@EVIL.EXAMPLE"));
}

#[test]
fn i15_parsed_address_carries_the_flag_without_changing_the_name() {
    let a = first_address(b"\"support@apple.com\" <x@evil.example>").expect("address");
    assert_eq!(a.name, "support@apple.com");
    assert_eq!(a.addr(), "x@evil.example");
    assert!(a.name_impersonates_address());

    // The same name on the genuine address is not an impersonation (and is dropped as equal).
    let a = first_address(b"\"support@apple.com\" <Support@Apple.com>").expect("address");
    assert!(!a.name_impersonates_address());

    let a = first_address(b"Apple Support <x@evil.example>").expect("address");
    assert!(!a.name_impersonates_address());
}

#[test]
fn i16_flags_do_not_reject_or_alter_addresses() {
    let list = parse_address_list(
        "\"a@b.com\" <x@evil.example>, \u{0430}@\u{0430}pple.com, ok@y.org".as_bytes(),
    );
    assert_eq!(list.len(), 3);
    assert!(list[0].name_impersonates_address());
    assert!(list[1].is_suspicious());
    assert!(!list[2].is_suspicious());
    assert!(!list[2].name_impersonates_address());
}

#[test]
fn i17_registrable_domain_is_unchanged_for_the_pure_function() {
    // registrable_domain stays a pure &str function: no IDNA, subslice of the input.
    assert_eq!(registrable_domain("mail.bücher.de"), "bücher.de");
    assert_eq!(
        registrable_domain("mail.xn--bcher-kva.de"),
        "xn--bcher-kva.de"
    );
}

// --- Address::domain is the canonical ASCII form ---------------------------------------------------

#[test]
fn stored_unicode_and_punycode_addresses_group_together() {
    let key = "xn--bcher-kva.de";
    for value in [
        "u@Bücher.de",
        "u@xn--bcher-kva.de",
        "u@BÜCHER.DE.",
        "N <u@bu\u{0308}cher.de>",
    ] {
        let a = first_address(value.as_bytes()).expect(value);
        assert_eq!(a.domain, key, "{value:?}");
        assert_eq!(a.registrable(), key, "{value:?}");
        assert_eq!(a.display_domain(), "bücher.de", "{value:?}");
    }
    let a = first_address("u@mail.news.Bücher.de".as_bytes()).expect("address");
    assert_eq!(a.domain, "mail.news.xn--bcher-kva.de");
    assert_eq!(a.registrable(), key);
    assert_eq!(a.display_registrable(), "bücher.de");
}

#[test]
fn stored_cyrillic_apple_gets_its_own_ascii_key_and_the_flag() {
    let a = first_address("u@\u{0430}pple.com".as_bytes()).expect("address");
    assert_eq!(a.domain, "xn--pple-43d.com");
    assert_eq!(a.registrable(), "xn--pple-43d.com");
    assert_ne!(a.registrable(), "apple.com");
    assert!(a.is_suspicious());
    assert!(a.domain.is_ascii());
}

#[test]
fn stored_idn_tld_uses_the_ascii_public_suffix() {
    let a = first_address("u@mail.почта.рф".as_bytes()).expect("address");
    assert_eq!(a.domain, "mail.xn--80a1acny.xn--p1ai");
    assert_eq!(a.registrable(), "xn--80a1acny.xn--p1ai");
}

#[test]
fn stored_invalid_idna_drops_the_address() {
    for value in [
        "a@xn--.com",
        "a@xn--a-.com",
        "a@\u{FFFD}.com",
        "a@xn--11b2ezcw70k.com",
        "N <a@xn--zzzzzzzzzzzz.com>",
    ] {
        assert!(first_address(value.as_bytes()).is_none(), "{value:?}");
        assert!(parse_address_list(value.as_bytes()).is_empty(), "{value:?}");
    }
    // Salvage path (unclosed angle bracket) takes the same road.
    assert!(first_address(b"John <a@xn--.com").is_none());
    // A valid neighbour is untouched.
    let list = parse_address_list(b"a@xn--.com, ok@y.org");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].addr(), "ok@y.org");
}

#[test]
fn stored_ascii_hosts_are_unchanged() {
    let a = first_address(b"J <John.Doe@News.EXAMPLE.CO.UK.>").expect("address");
    assert_eq!(a.addr(), "john.doe@news.example.co.uk");
    assert_eq!(a.registrable(), "example.co.uk");
    let a = first_address(b"a@[192.168.0.1]").expect("address");
    assert_eq!(a.domain, "[192.168.0.1]");
}

// --- host shape: LDH only (SECURITY.md N3) and address literals (QA BUG-2) ----------------------

/// N3 samples: visible but non-LDH ASCII must not survive in a canonical host, on the ASCII
/// fast path and on the IDNA path alike.
#[test]
fn n01_non_ldh_ascii_hosts_are_rejected() {
    for input in [
        "a b.com",
        "a/b.com",
        "a%2e.com",
        "a,b.com",
        "a:b.com",
        "a;b.com",
        "a<b>.com",
        "a\"b.com",
        "a\\b.com",
        "a`b.com",
        "a(b).com",
        "a@b.com",
        "a*.com",
        "example.com:25",
        "\u{2474}.com",       // maps to "(1)"
        "a\u{FF20}b.com",     // full-width @
        "a\u{FE6B}b.com",     // small @
        "a\u{FF0F}b.com",     // full-width /
        "a\u{00A8}b.com",     // maps to space + combining diaeresis
        "xn--a b-dma.com",    // ACE label with a space
        "xn--a@b-dma.com",    // ACE label with @
        "b\u{00FC}cher x.de", // Unicode label with a space
    ] {
        assert_eq!(host(input), None, "{input:?}");
        // In an address, either the address is dropped or, when the character is list
        // syntax (`,` splits the list), the host that is kept is clean.
        let value = format!("u@{input}");
        if let Some(a) = first_address(value.as_bytes()) {
            assert!(
                a.domain
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b)),
                "{value:?} -> {:?}",
                a.domain
            );
        }
    }
}

#[test]
fn n02_ldh_and_underscore_hosts_are_kept() {
    for (input, expected) in [
        ("a-b.example.com", "a-b.example.com"),
        ("a_b.example.com", "a_b.example.com"),
        ("_dmarc.example.com", "_dmarc.example.com"),
        ("1.2.3.4", "1.2.3.4"),
        ("EXAMPLE.com", "example.com"),
    ] {
        assert_eq!(host(input).as_deref(), Some(expected), "{input:?}");
    }
    // The IDNA path also allows the underscore (same rule as the ASCII fast path).
    let underscore = host("b\u{00FC}cher_x.de").expect("underscore with a Unicode label");
    assert!(underscore.starts_with("xn--") && underscore.ends_with(".de"));
}

#[test]
fn n03_stored_domain_and_display_domain_stay_clean() {
    for input in [
        "bücher.de",
        "xn--bcher-kva.de",
        "例え.jp",
        "straße.de",
        "cœur.fr",
        "a_b.example.com",
    ] {
        let a = first_address(format!("u@{input}").as_bytes()).expect(input);
        assert!(
            a.domain.bytes().all(|b| b.is_ascii_lowercase()
                || b.is_ascii_digit()
                || matches!(b, b'.' | b'-' | b'_')),
            "{input:?} -> {:?}",
            a.domain
        );
        let shown = a.display_domain();
        assert!(
            !shown.chars().any(|c| c.is_whitespace()
                || (c.is_ascii_punctuation() && !matches!(c, '.' | '-' | '_'))),
            "{input:?} -> {shown:?}"
        );
        // Re-parsing the address gives the same address.
        let again = first_address(a.addr().as_bytes()).expect("re-parse");
        assert_eq!(again.domain, a.domain);
        assert_eq!(again.local, a.local);
    }
}

#[test]
fn n04_bracketed_hosts_must_be_ip_literals() {
    for ok in [
        "[192.168.0.1]",
        "[0.0.0.0]",
        "[IPv6:2001:db8::1]",
        "[ipv6:::1]",
        "[IPv6:::ffff:1.2.3.4]",
        "[IPv6:2001:DB8::1].",
    ] {
        let expected = ok.trim_end_matches('.');
        // Valid literals are kept verbatim: the case of the tag and of the hex digits is not changed.
        assert_eq!(host(ok).as_deref(), Some(expected), "{ok:?}");
        assert!(
            first_address(format!("u@{ok}").as_bytes()).is_some(),
            "{ok:?}"
        );
    }
    for bad in [
        "[]",
        "[",
        "]",
        "[1.2.3.4",
        "1.2.3.4]",
        "[1.2.3]",
        "[1.2.3.256]",
        "[01.2.3.4]",
        "[ 1.2.3.4 ]",
        "[1.2.3.4]x",
        "x[1.2.3.4]",
        "[IPv6:]",
        "[IPv6:1.2.3.4]",
        "[IPv6:2001:db8::g]",
        "[IPv6:fe80::1%eth0]",
        "[IPv4:1.2.3.4]",
        "[paypal.com]",
        "[PayPal.com]",
        "[\u{0430}pple.com]",
        "[\u{00E9}]",
        "[b\u{00FC}cher.de]",
        "[a b]",
        "[[1.2.3.4]]",
    ] {
        assert_eq!(host(bad), None, "{bad:?}");
        let value = format!("u@{bad}");
        assert!(first_address(value.as_bytes()).is_none(), "{value:?}");
        assert!(parse_address_list(value.as_bytes()).is_empty(), "{value:?}");
    }
}

// --- Latin look-alike rule (QA BUG-4) ------------------------------------------------------------

#[test]
fn n05_latin_ligature_labels_are_not_suspicious_but_cyrillic_ones_are() {
    for h in [
        "cœur.fr",
        "sœur.fr",
        "œuvre.fr",
        "nœud.fr",
        "æble.dk",
        "ærfugl.no",
        "straße.de",
        "ørsted.dk",
    ] {
        assert!(!is_suspicious_host(h), "{h}");
        let ascii = host(h).expect(h);
        assert!(!is_suspicious_host(&ascii), "{ascii}");
        assert!(
            !first_address(format!("u@{h}").as_bytes())
                .expect(h)
                .is_suspicious()
        );
    }
    // Whole-script homoglyph labels (Cyrillic "paypal", "apple"; Greek "opo") stay flagged.
    for h in [
        "\u{0440}\u{0430}\u{0443}\u{0440}\u{0430}\u{04CF}.com",
        "\u{0430}\u{0440}\u{0440}\u{04CF}\u{0435}.com",
        "\u{03BF}\u{03C1}\u{03BF}.com",
    ] {
        assert!(is_suspicious_host(h), "{h}");
        let ascii = host(h).expect(h);
        assert!(is_suspicious_host(&ascii), "{ascii}");
    }
}

// --- display-name impersonation with compatibility forms (SECURITY.md N2) ------------------------

#[test]
fn n06_compatibility_at_and_dot_in_names_are_flagged() {
    for name in [
        "support\u{FF20}apple.com",
        "support\u{FE6B}apple.com",
        "support@apple\u{FF0E}com",
        "support@apple\u{3002}com",
        "support@apple\u{2024}com",
        "support@apple\u{FF61}com",
        "support@apple\u{FE52}com",
    ] {
        assert!(
            name_impersonates_address(name, "x", "evil.example"),
            "{name:?}"
        );
    }
    // The real address in a compatibility spelling is still the real address.
    assert!(!name_impersonates_address(
        "x\u{FF20}evil\u{3002}example",
        "x",
        "evil.example"
    ));
    let a = first_address("\"support\u{FE6B}apple.com\" <x@evil.example>".as_bytes()).expect("a");
    assert!(a.name_impersonates_address());
}
