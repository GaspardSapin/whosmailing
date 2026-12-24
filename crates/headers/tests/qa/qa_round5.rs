//! QA-6 adversarial suite of the round-5 header changes (`ef5996a`): the bare-IPv6 bracketing
//! pre-pass (formerly `bracket_bare_ipv6`, QA BUG-2 / `i04`; replaced in round 9 by the
//! fixed-sentinel rewrite, so the tests now expect the host `[ipv6]`) and the Latin single-letter
//! look-alike rule (R4-1 re-added to `is_suspicious_host`).
//!
//! Written against the documented behaviour (`crates/headers/README.md`), black box, public API
//! only, deterministic, no proptest.
//!
//! | Section | What it attacks |
//! |---|---|
//! | `b01`..`b08` | bracketing of `local@[IPv6:...]`: quotes, comments, display names, angle brackets, groups, nested / stray brackets, 500 literals in one list, the 1,024 cap, a 64 KiB cut inside a literal, tag case |
//! | `b09`..`b11` | differential oracle: the same header with an IPv4 literal (`[10.0.0.1]`) must parse the same way as with `[IPv6:::1]`; token sweep; invariants |
//! | `b12`..`b14` | linearity of the IPv6 literal pass on 64 KiB hostile inputs (ratio of the 64 KiB time to the 4 KiB time, never an absolute bound) |
//! | `l01`..`l06` | look-alike balance: everyday IDNs of ten languages stay clean, homoglyph attacks are flagged, and the legitimate letters the new rule flags |
//!
//! Confirmed defects are `#[ignore = "QA: ..."]` tests that assert the EXPECTED behaviour; run
//! them with `cargo test -p whosmailing-headers --test qa qa_round5:: -- --ignored`.

use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::{Duration, Instant};
use unicode_normalization::UnicodeNormalization as _;
use whosmailing_headers::{
    Address, IPV6_LITERAL_HOST, MAX_ADDRESSES, MAX_HEADER_BYTES, canonical_host, display_host,
    first_address, is_suspicious_host, parse_address_list,
};

// ------------------------------------------------------------------ helpers ---

fn list(v: &str) -> Vec<Address> {
    parse_address_list(v.as_bytes())
}

/// `addr()` of every address of a list.
fn addrs(v: &str) -> Vec<String> {
    list(v).iter().map(Address::addr).collect()
}

/// `(name, addr)` of every address of a list.
fn pairs(v: &str) -> Vec<(String, String)> {
    list(v).iter().map(|a| (a.name.clone(), a.addr())).collect()
}

fn pair(name: &str, addr: &str) -> (String, String) {
    (name.to_owned(), addr.to_owned())
}

/// `true` when `domain` is `[ipv4]`, `[IPv6:ipv6]` with content `std::net` accepts, or the one
/// fixed host the parser gives to an IPv6 literal (round 9).
fn is_valid_literal(domain: &str) -> bool {
    if domain == IPV6_LITERAL_HOST {
        return true;
    }
    let Some(inner) = domain
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    else {
        return false;
    };
    match inner.get(..5) {
        Some(tag) if tag.eq_ignore_ascii_case("IPv6:") => inner[5..].parse::<Ipv6Addr>().is_ok(),
        _ => inner.parse::<Ipv4Addr>().is_ok(),
    }
}

fn assert_clean(v: &str, found: &[Address]) {
    assert!(found.len() <= MAX_ADDRESSES, "{v:?}: over the cap");
    for a in found {
        if a.domain.starts_with('[') {
            assert!(
                is_valid_literal(&a.domain),
                "{v:?}: bracketed domain {:?} is not an IP literal",
                a.domain
            );
        }
        // `x@` and `@a` come out of the list path with an empty domain / local part, exactly as
        // in round 4 (`first_address` skips the empty-local ones): not asserted here.
        assert!(
            !a.local.chars().any(char::is_control) && !a.domain.chars().any(char::is_control),
            "{v:?}: control character in {a:?}"
        );
    }
}

// =================================================================== b01..b08 ===

/// `b01`: a literal inside a quoted string or a comment is part of the display name: it must not
/// become an address of its own, whatever the escapes and the nesting around it.
#[test]
fn b01_literals_inside_quotes_comments_and_names_stay_in_the_name() {
    let cases: [(&str, &[(&str, &str)]); 8] = [
        (
            "\"d@[IPv6:::1]\" <e@x.com>",
            &[("d@[198.51.100.77]", "e@x.com")],
        ),
        (
            "(c@[IPv6:::1]) f@x.com",
            &[("c@[198.51.100.77]", "f@x.com")],
        ),
        (
            "\"a\\\" d@[IPv6:::1]\" <e@x.com>",
            &[("a\" d@[198.51.100.77]", "e@x.com")],
        ),
        (
            "(a\\) d@[IPv6:::1]) e@x.com",
            &[("a) d@[198.51.100.77]", "e@x.com")],
        ),
        (
            "(a (b d@[IPv6:::1]) c) e@x.com",
            &[("a (b d@[198.51.100.77]) c", "e@x.com")],
        ),
        (
            "\"x, y@[IPv6:::1]\" <e@x.com>, f@[IPv6:::2]",
            &[("x, y@[198.51.100.77]", "e@x.com"), ("", "f@[ipv6]")],
        ),
        (
            "\"(\" d@[IPv6:::1], e@x.com",
            &[("(", "d@[ipv6]"), ("", "e@x.com")],
        ),
        (
            "(\"\") d@[IPv6:::1], e@x.com",
            &[("", "d@[ipv6]"), ("", "e@x.com")],
        ),
    ];
    for (input, expected) in cases {
        let expected: Vec<_> = expected.iter().map(|&(n, a)| pair(n, a)).collect();
        assert_eq!(pairs(input), expected, "{input:?}");
        assert_eq!(
            first_address(input.as_bytes()).map(|a| a.addr()),
            expected.first().map(|p| p.1.clone()),
            "first_address {input:?}"
        );
    }
}

/// `b02`: angle brackets, groups and the mixes of bracketed and bare literals.
#[test]
fn b02_angle_brackets_groups_and_mixed_forms() {
    assert_eq!(
        addrs("<d@[IPv6:::1]>, e@[IPv6:::2]"),
        ["d@[ipv6]", "e@[ipv6]"]
    );
    assert_eq!(
        addrs("Name <a@[IPv6:::1]>, b@[IPv6:::1], <c@[IPv6:::1]>"),
        ["a@[ipv6]", "b@[ipv6]", "c@[ipv6]"]
    );
    assert_eq!(
        addrs("grp: d@[IPv6:::1], e@[IPv6:::2];, f@x.com"),
        ["d@[ipv6]", "e@[ipv6]", "f@x.com"]
    );
    assert_eq!(
        addrs("g1: d@[IPv6:::1]; g2: e@[IPv6:::2];"),
        ["d@[ipv6]", "e@[ipv6]"]
    );
    assert_eq!(addrs("<<d@[IPv6:::1]>>, e@x.com"), ["d@[ipv6]", "e@x.com"]);
    // Oracle decision (R6-1 redesign): an IPv6 literal behaves exactly like the IPv4 spelling.
    // `Joe Q. Public d@[10.0.0.1], e@x.com` gives the local part `joe q. public d`, so the
    // IPv6 spelling does too. The former pre-pass wrapped the literal and gave `d@[IPv6:::1]`.
    assert_eq!(
        addrs("Joe Q. Public d@[IPv6:::1], e@x.com"),
        ["joe q. public d@[ipv6]", "e@x.com"]
    );
    assert_eq!(
        addrs("\"Doe, John\" d@[IPv6:::1], e@x.com"),
        ["d@[ipv6]", "e@x.com"]
    );
    assert_eq!(
        addrs("\"q r\"@[IPv6:::1], e@x.com"),
        ["\"q r\"@[ipv6]", "e@x.com"]
    );
    assert_eq!(addrs("=?UTF-8?B?w4lsb2RpZQ==?= d@[IPv6:::1]"), ["d@[ipv6]"]);
    // Oracle decision (R6-1 redesign): like `Joe d@[10.0.0.1], e@x.com`, the bare phrase is
    // part of the local part (the former pre-pass kept `Joe` as a name).
    assert_eq!(
        pairs("Joe d@[IPv6:::1], e@x.com"),
        [pair("", "joe d@[ipv6]"), pair("", "e@x.com")]
    );
}

/// `b03`: nested and stray brackets never produce a bogus address and never swallow a neighbour
/// that the parser could read on its own.
#[test]
fn b03_nested_and_stray_brackets_yield_nothing_bogus() {
    for (input, expected) in [
        ("[[IPv6:::1]]", &[][..]),
        ("d@[IPv6:[IPv6:::1]], e@x.com", &["e@x.com"][..]),
        ("d@[IPv6:::1]]", &[][..]),
        ("d@[IPv6:::1]x, e@x.com", &["e@x.com"][..]),
        ("d@[IPv6:::1, e@x.com", &[][..]),
        ("d@[IPv6:, e@x.com", &[][..]),
        ("[IPv6:::1]@x.com, e@x.com", &["e@x.com"][..]),
        ("@[IPv6:::1], e@x.com", &["e@x.com"][..]),
        (", @[IPv6:::1], e@x.com", &["e@x.com"][..]),
        ("d@[IPv6:]", &[][..]),
        ("d@[IPv6:zz]", &[][..]),
    ] {
        let found = list(input);
        assert_clean(input, &found);
        let got: Vec<String> = found.iter().map(Address::addr).collect();
        // Nothing may contain a bracket unless it is a valid literal (checked by assert_clean);
        // the neighbour must survive.
        assert!(
            expected.iter().all(|e| got.iter().any(|g| g == e)),
            "{input:?}: expected {expected:?} in {got:?}"
        );
        assert!(
            got.iter().all(|g| !g.contains("[IPv6:[")),
            "{input:?}: {got:?}"
        );
    }
}

/// `b04`: 500 distinct literals in one list, with every separator the parser knows, come out
/// verbatim and in document order.
#[test]
fn b04_many_literals_in_one_list_keep_order_and_spelling() {
    let seps = [", ", ",\r\n ", ",\t", " , ", ";"];
    let mut value = String::new();
    let mut expected = Vec::new();
    for i in 0..500_u32 {
        if i > 0 {
            value.push_str(seps[(i % 5) as usize]);
        }
        let one = format!("u{i}@[IPv6:2001:db8::{i:x}]");
        let want = format!("u{i}@[ipv6]");
        // Every 7th is a plain address, every 11th a named mailbox: the literal pass must not skew
        // its neighbours.
        if i % 7 == 3 {
            value.push_str(&format!("p{i}@x.com, "));
            expected.push(format!("p{i}@x.com"));
        }
        if i % 11 == 5 {
            value.push_str(&format!("Name{i} <n{i}@[IPv6:2001:db8::{i:x}]>, "));
            expected.push(format!("n{i}@[ipv6]"));
        }
        value.push_str(&one);
        expected.push(want);
    }
    // 500 literals + plain + named: more than 500 but under the cap.
    assert!(expected.len() < MAX_ADDRESSES);
    let got = addrs(&value);
    assert_eq!(got.len(), expected.len());
    assert_eq!(got, expected);
    assert_eq!(
        first_address(value.as_bytes()).map(|a| a.addr()),
        Some(expected[0].clone())
    );
}

/// `b05`: the 1,024 cap counts literals like any address: 3,000 bare literals give exactly the
/// first 1,024 in order.
#[test]
fn b05_cap_applies_to_bracketed_literals() {
    let value: String = (0..3000_u32)
        .map(|i| format!("u{i}@[IPv6:2001:db8::{i:x}]"))
        .collect::<Vec<_>>()
        .join(", ");
    let got = addrs(&value);
    assert_eq!(got.len(), MAX_ADDRESSES);
    for (i, a) in got.iter().enumerate() {
        assert_eq!(*a, format!("u{i}@[ipv6]"), "position {i}");
    }
}

/// `b06`: the 64 KiB cut falls inside a bare literal: the complete addresses before it are kept
/// and the cut one is dropped, with no panic and no prefix address; a literal that ends exactly
/// at the cap is kept.
#[test]
fn b06_cap_cut_inside_a_literal_drops_only_the_cut_address() {
    let literal = "d@[IPv6:2001:db8::1]";
    for kept in 1..=literal.len() {
        // A long quoted display name pads the value so that `kept` bytes of the literal fit.
        let fixed = "\"\" <q@x.com>, p@x.com, ";
        let pad = "n".repeat(MAX_HEADER_BYTES - kept - fixed.len());
        let value = format!("\"{pad}\" <q@x.com>, p@x.com, {literal}, z@x.com");
        let found = list(&value);
        assert_clean(&value, &found);
        // The cut address may survive as `d@` with an empty domain (as in round 4): it must not
        // carry a literal.
        let got: Vec<String> = found
            .iter()
            .filter(|a| !a.domain.is_empty())
            .map(Address::addr)
            .collect();
        let mut expected = vec!["q@x.com".to_owned(), "p@x.com".to_owned()];
        if kept == literal.len() {
            expected.push("d@[ipv6]".to_owned());
        }
        assert_eq!(
            got, expected,
            "{kept} bytes of the literal fit under the cap"
        );
    }
}

/// `b07`: the tag is matched case-insensitively and every spelling gets the one fixed host
/// (round 9): `[IPv6:`, `[ipv6:`, `[IPV6:` in a list.
#[test]
fn b07_tag_case_is_free_and_the_spelling_is_kept() {
    assert_eq!(
        addrs("a@[IPv6:2001:DB8::1], b@[ipv6:2001:db8::2], c@[IPV6:2001:Db8::3], d@x.com"),
        ["a@[ipv6]", "b@[ipv6]", "c@[ipv6]", "d@x.com"]
    );
}

/// `b08`: a literal that is not an IPv6 address is dropped, the neighbours survive; IPv4-mapped
/// and full-form IPv6 literals pass.
#[test]
fn b08_invalid_and_exotic_ipv6_literals() {
    assert_eq!(
        addrs("a@[IPv6:2001:db8::g], b@x.com, c@[IPv6:1:2:3:4:5:6:7:8:9], d@x.com"),
        ["b@x.com", "d@x.com"]
    );
    assert_eq!(
        addrs(
            "a@[IPv6:::ffff:192.0.2.1], b@[IPv6:1:2:3:4:5:6:7:8], c@[IPv6:fe80::1%eth0], d@x.com"
        ),
        ["a@[ipv6]", "b@[ipv6]", "d@x.com"]
    );
}

// =================================================================== b09..b11 ===

/// Replaces the literal text in every field so that an IPv6 run and an IPv4 run compare equal.
fn normalized(v: &str, literal: &str) -> Vec<(String, String, String)> {
    // Round 9: an IPv6 literal is the fixed host in a domain and the sentinel text anywhere else.
    let fold = |s: &str| {
        s.replace(literal, "LIT")
            .replace(&literal.to_ascii_lowercase(), "LIT")
            .replace("[198.51.100.77]", "LIT")
            .replace(IPV6_LITERAL_HOST, "LIT")
    };
    list(v)
        .iter()
        .map(|a| (fold(&a.name), fold(&a.local), fold(&a.domain)))
        .collect()
}

/// `b09`: differential oracle. The same header written with an IPv4 literal is parsed by
/// `mail-parser` directly (no rewrite). With `[IPv6:::1]` the result must be the same
/// mailboxes, with the literal text (and its sentinel, and the fixed host) normalized away. These templates agree today.
#[test]
fn b09_ipv6_parses_like_ipv4_in_every_template_that_agrees_today() {
    let templates = [
        "d@LIT (real@x.com)",
        "\"d@LIT\" <e@x.com>",
        "(c@LIT) f@x.com",
        "grp: d@LIT, e@LIT;, f@x.com",
        "\"q r\"@LIT, e@x.com",
        "d@LIT , e@LIT ,",
        "d@LIT;e@x.com",
        "Name <a@LIT>, b@LIT",
        "a@x.com, d@LIT",
        "\"a\\\" d@LIT\" <e@x.com>",
        "(a\\) d@LIT) e@x.com",
        "(a (b d@LIT) c) e@x.com",
        "d@LIT\t,\te@x.com",
        "john.doe@LIT, jane@x.com",
        "\"\"@LIT, e@x.com",
        "d@LIT, <e@x.com>",
        "d@LIT,,,e@x.com",
        ",d@LIT",
        "d@LIT,",
        "(x) d@LIT (y), e@x.com",
        "\"x\" \"y\" d@LIT",
        "<<d@LIT>>, e@x.com",
    ];
    for t in templates {
        let v6 = normalized(&t.replace("LIT", "[IPv6:::1]"), "[IPv6:::1]");
        let v4 = normalized(&t.replace("LIT", "[10.0.0.1]"), "[10.0.0.1]");
        assert!(!v6.is_empty(), "{t:?}: nothing parsed");
        assert_eq!(v6, v4, "{t:?}");
    }
}

/// `b10` (was a defect; fixed, test active): a display name that is itself an address with an IPv6 literal,
/// followed by the real mailbox, corrupts the real address. Oracle: the IPv4 spelling gives
/// name `d@[10.0.0.1]` and address `real@bank.com`; round 4 gave `real@bank.com` too.
#[test]
fn b10_literal_display_name_before_the_real_mailbox() {
    // The oracle holds today.
    let v4 = list("d@[10.0.0.1] <real@bank.com>");
    assert_eq!(v4.len(), 1);
    assert_eq!(v4[0].addr(), "real@bank.com");
    assert_eq!(v4[0].name, "d@[10.0.0.1]");
    for input in [
        "d@[IPv6:::1] <real@bank.com>",
        "d@[IPv6:::1] <real@[IPv6:::2]>",
    ] {
        let got = list(input);
        assert_eq!(got.len(), 1, "{input:?}: {got:?}");
        assert!(
            got[0].local == "real" && !got[0].local.contains('@'),
            "{input:?}: expected local `real`, got local {:?} (addr {:?})",
            got[0].local,
            got[0].addr()
        );
        assert_eq!(
            first_address(input.as_bytes()).map(|a| a.local),
            Some("real".to_owned()),
            "first_address {input:?}"
        );
    }
}

/// `b11` (was a defect; fixed, test active): a quoted local part with an escaped quote before a bare IPv6
/// literal is cut at the escaped quote (`local_part_start` does not honour `\"`), the address is
/// mangled to `"b"` and the neighbour is lost. Oracle: the IPv4 spelling keeps `"a\"b"` and `e`.
#[test]
fn b11_escaped_quote_in_the_local_part_before_a_bare_literal() {
    let v4: Vec<String> = list("\"a\\\"b\"@[10.0.0.1], e@x.com")
        .iter()
        .map(Address::addr)
        .collect();
    assert_eq!(v4, ["\"a\\\"b\"@[10.0.0.1]", "e@x.com"], "oracle");
    let got = addrs("\"a\\\"b\"@[IPv6:::1], e@x.com");
    assert_eq!(got, ["\"a\\\"b\"@[ipv6]", "e@x.com"]);
}

/// Deterministic xorshift for the sweep.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

const TOKENS: [&str; 18] = [
    "[IPv6:", "[", "]", "@", "\"", "\\", "(", ")", "<", ">", ",", " ", ":", ";", "a", "::1", "x@",
    "\r\n ",
];

/// `b12`: token sweep, exhaustive up to 4 tokens then 40,000 random sequences of up to 16 tokens:
/// never a panic, never an invalid literal, never an empty or control-character part, never over
/// the cap, `first_address` is the first of the list.
#[test]
fn b12_token_sweep_keeps_every_invariant() {
    let check = |v: &str| {
        let found = list(v);
        assert_clean(v, &found);
        let first = first_address(v.as_bytes());
        assert_eq!(
            first.as_ref().map(Address::addr),
            found
                .iter()
                .find(|a| !a.local.is_empty())
                .map(Address::addr),
            "first_address disagrees with the list for {v:?}"
        );
    };
    check("");
    let n = TOKENS.len();
    let mut idx = [0_usize; 4];
    for len in 1..=4_usize {
        let total = n.pow(u32::try_from(len).unwrap());
        for k in 0..total {
            let mut rest = k;
            let mut s = String::new();
            for slot in idx.iter_mut().take(len) {
                *slot = rest % n;
                rest /= n;
                s.push_str(TOKENS[*slot]);
            }
            check(&s);
        }
    }
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..40_000 {
        let len = 1 + (rng.next() % 16) as usize;
        let s: String = (0..len)
            .map(|_| TOKENS[(rng.next() % n as u64) as usize])
            .collect();
        check(&s);
    }
}

// =================================================================== b13..b15 ===

/// A hostile value of exactly `n` bytes built from `shape`.
fn shape(name: &str, n: usize) -> Vec<u8> {
    let repeat = |frag: &str| {
        let mut s = String::new();
        while s.len() < n {
            s.push_str(frag);
        }
        s.truncate(n);
        s.into_bytes()
    };
    match name {
        "open" => {
            let mut s = "[".repeat(n.saturating_sub(6));
            s.push_str("[IPv6:");
            s.into_bytes()
        }
        "lparen-then-tag" => {
            let mut s = "(".repeat(n.saturating_sub(6));
            s.push_str("[IPv6:");
            s.into_bytes()
        }
        frag => repeat(frag),
    }
}

fn best_of(runs: usize, mut f: impl FnMut()) -> Duration {
    (0..runs)
        .map(|_| {
            let start = Instant::now();
            f();
            start.elapsed()
        })
        .min()
        .unwrap()
}

/// Shapes whose 64 KiB time exceeds `40 x` the 4 KiB time plus 5 ms. Linear input gives about
/// 16 x; the quadratic scan gives 100 x to 300 x. Returns `(shape, t4, t64)`.
fn superlinear(shapes: &[&str]) -> Vec<(String, Duration, Duration)> {
    let mut bad = Vec::new();
    for &name in shapes {
        let small = shape(name, 4096);
        let big = shape(name, MAX_HEADER_BYTES);
        let t4 = best_of(5, || {
            std::hint::black_box(parse_address_list(&small));
        });
        let t64 = best_of(2, || {
            std::hint::black_box(parse_address_list(&big));
        });
        if t64 > t4 * 40 + Duration::from_millis(5) {
            bad.push((format!("{name:?}"), t4, t64));
        }
    }
    bad
}

/// `b13`: hostile 64 KiB inputs that stay linear: closed literals, separators, openers that never
/// reach the tag, stray escapes.
#[test]
fn b13_closed_or_tagless_hostile_inputs_stay_linear() {
    let bad = superlinear(&[
        "a@[IPv6:::1]",
        "a@[IPv6:::1] ",
        "a@[IPv6:::1], ",
        "a@[IPv6:] ",
        "[IPv6:]",
        "\"@[IPv6:::1] ",
        "x\"@[IPv6:::1] ",
        "@[IPv6:::1] ",
        "@[",
        "lparen-then-tag",
        "<[IPv6:",
        "]",
        ")",
        "\\",
        "\"\\",
        "(\\",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa@[IPv6:::1] ",
    ]);
    assert!(bad.is_empty(), "superlinear: {bad:?}");
}

/// `b14` (was a defect; fixed, test active): the former `bracket_bare_ipv6` searched for the closing
/// `]` of every `[` to the end of the value and never remembers that there is none, so a value made of
/// unterminated `[IPv6:` fragments is quadratic: 64 KiB costs 0.1 s to 1.7 s per header
/// (round 4: 0.5 ms), a 1M-message mailbox of such headers costs days.
#[test]
fn b14_unterminated_literal_fragments_must_stay_linear() {
    let bad = superlinear(&[
        "[IPv6:",
        "a@[IPv6:",
        "a@[IPv6:::1",
        "\"[IPv6:",
        "> [IPv6:",
        "open",
    ]);
    assert!(
        bad.is_empty(),
        "expected linear time, these shapes are superlinear (shape, 4 KiB, 64 KiB): {bad:?}"
    );
}

// =================================================================== l01..l06 ===

/// Everyday words of ten languages (no `ı`, no `þ`: see `l05`, `l06`).
const LEGIT: [(&str, &[&str]); 12] = [
    (
        "de",
        &[
            "bücher",
            "müller",
            "straße",
            "größe",
            "schön",
            "äpfel",
            "österreich",
            "füße",
            "weiß",
            "übung",
            "köln",
            "düsseldorf",
            "bäckerei",
        ],
    ),
    (
        "fr",
        &[
            "café",
            "cœur",
            "français",
            "élève",
            "garçon",
            "hôtel",
            "noël",
            "être",
            "où",
            "île",
            "ça",
            "œuvre",
            "château",
            "naïve",
            "forêt",
            "crème",
            "àéîôùûëïüÿ",
            "æon",
        ],
    ),
    (
        "pl",
        &[
            "łódź",
            "żółć",
            "gęś",
            "kraków",
            "źdźbło",
            "wrocław",
            "gdańsk",
            "świat",
            "ąćęłńóśźż",
            "pączek",
            "łąka",
            "żaba",
            "książka",
        ],
    ),
    (
        "da",
        &[
            "københavn",
            "blåbærgrød",
            "æble",
            "øl",
            "århus",
            "rødgrød",
            "smørrebrød",
            "håndværker",
            "grøn",
            "åben",
            "kæmpe",
            "æøå",
        ],
    ),
    (
        "cs",
        &[
            "příliš",
            "žluťoučký",
            "kůň",
            "česká",
            "děkuji",
            "řeka",
            "čeština",
            "šťastný",
            "ďábel",
            "úřad",
            "ěšťčřžýáíéúůďťň",
            "škola",
            "město",
            "běží",
        ],
    ),
    (
        "tr",
        &[
            "çiçek",
            "şeker",
            "göz",
            "güneş",
            "ağaç",
            "şişli",
            "öğretmen",
            "üzüm",
            "çocuk",
            "türkiye",
            "atatürk",
            "istanbul",
            "ğüşöçi",
        ],
    ),
    (
        "vi",
        &[
            "đường",
            "việt",
            "ngôn",
            "ngữ",
            "phở",
            "nước",
            "tiếng",
            "người",
            "trường",
            "đại",
            "học",
            "hà-nội",
            "sài-gòn",
            "huế",
            "ơư",
            "ạặẩễỳỹ",
        ],
    ),
    (
        "sv-fi-es-pt",
        &[
            "åre",
            "göteborg",
            "malmö",
            "smörgåsbord",
            "äiti",
            "päivä",
            "año",
            "español",
            "niño",
            "mañana",
            "cigüeña",
            "coração",
            "ação",
            "não",
            "maçã",
        ],
    ),
    (
        "hu-ro-hr-sq",
        &[
            "magyarország",
            "őrült",
            "tűz",
            "kerékpár",
            "țară",
            "școală",
            "română",
            "împărat",
            "mâncare",
            "đakovo",
            "čačak",
            "šibenik",
            "žabac",
            "ćevapi",
            "shqipëri",
        ],
    ),
    (
        "lt-lv-mt-eo",
        &[
            "ėžys",
            "ūdra",
            "šiaulių",
            "ąžuolas",
            "įėjimas",
            "ģimene",
            "ķekars",
            "ļoti",
            "ņemt",
            "rīga",
            "šķirne",
            "ħobż",
            "għajn",
            "żgħir",
            "ċkejken",
            "ġbejna",
            "ĉapelo",
            "ĝardeno",
            "ĥoro",
            "ĵaŭdo",
            "ŝuo",
        ],
    ),
    (
        "is-no-nl",
        &[
            "ísland",
            "æði",
            "bjór",
            "hæð",
            "ærfugl",
            "bokmål",
            "tromsø",
            "ïjsselmeer",
            "coördinatie",
            "ëén",
        ],
    ),
    (
        "ca-cy-ga",
        &["català", "açò", "ŵyr", "ŷd", "sláinte", "bádóir", "éíóú"],
    ),
];

/// `l01`: every everyday word is clean in Unicode and Punycode spelling, as a bare host and as
/// the host of an address, in lower, upper and decomposed (NFD) case.
#[test]
fn l01_everyday_idns_of_twelve_languages_are_not_flagged() {
    let mut count = 0;
    let mut wrong = Vec::new();
    for (lang, words) in LEGIT {
        for word in words {
            for label in [
                (*word).to_owned(),
                word.to_uppercase(),
                word.nfd().collect::<String>(),
                format!("www.{word}"),
            ] {
                let host = format!("{label}.com");
                let ascii = canonical_host(&host).unwrap_or_else(|| panic!("{lang} {host:?}"));
                for spelling in [&host, &ascii] {
                    count += 1;
                    if is_suspicious_host(spelling) {
                        wrong.push(format!("{lang}: {spelling}"));
                    }
                }
                let a = first_address(format!("u@{host}").as_bytes())
                    .unwrap_or_else(|| panic!("{host:?} rejected"));
                assert!(!a.is_suspicious(), "{lang}: Address::is_suspicious {host}");
                // The UI rule: a clean host shows its Unicode form.
                if label == *word {
                    assert_eq!(display_host(&ascii), host, "{lang}: display_host of {host}");
                }
            }
        }
    }
    assert!(count > 1000, "{count}");
    assert!(wrong.is_empty(), "flagged legitimate hosts: {wrong:?}");
}

/// `l02`: sweep of every Latin letter with a diacritic in Latin-1 Supplement, Latin Extended-A
/// and the Vietnamese block of Latin Extended Additional: the flagged ones must be exactly the
/// ones listed here (letters outside every everyday alphabet, plus the two documented
/// look-alikes). A new entry in either direction is a behaviour change to review.
#[test]
fn l02_flagged_set_of_the_common_latin_blocks_is_pinned() {
    let mut flagged = Vec::new();
    for cp in (0xC0_u32..=0x17F).chain(0x1EA0..=0x1EF9) {
        let Some(c) = char::from_u32(cp) else {
            continue;
        };
        let host = format!("a{c}a.com");
        if canonical_host(&host).is_some() && is_suspicious_host(&host) {
            flagged.push(c);
        }
    }
    // None of these is in the alphabet of German, French, Polish, Danish, Czech, Hungarian,
    // Croatian, Romanian (comma forms), Vietnamese, Spanish, Portuguese, Swedish or Finnish.
    // `×` and `÷` are symbols, `ĕ ŏ ĭ` Latin transliteration, `ŗ`/`ţ` obsolete cedilla forms.
    // `þ Þ ı ŉ` are the letters the new rule flags (`l05`, `l06`).
    let expected: Vec<char> = "×Þ÷þĔĕĬĭıĸŉŎŏŖŗŢţ".chars().collect();
    assert_eq!(
        flagged,
        expected,
        "flagged: {}",
        flagged
            .iter()
            .map(|c| format!("{c}(U+{:04X})", u32::from(*c)))
            .collect::<String>()
    );
}

/// `l03`: known homoglyph attacks are flagged, in both spellings, bare and as an address host:
/// Cyrillic / Greek / Armenian-free look-alikes inside a Latin word, whole-script Cyrillic
/// labels, and the Latin single-letter look-alikes.
#[test]
fn l03_known_homoglyph_attacks_are_flagged() {
    for host in [
        "аpple.com",     // Cyrillic a
        "pаypal.com",    // Cyrillic a
        "gооgle.com",    // two Cyrillic o
        "аррӏе.com",     // all Cyrillic (whole-script)
        "microsоft.com", // Cyrillic o
        "аmazon.com",    // Cyrillic a
        "amazоn.com",    // Cyrillic o
        "bаnk.com",      // Cyrillic a
        "ebаy.com",      // Cyrillic a
        "netflіx.com",   // Cyrillic i
        "lіnkedin.com",  // Cyrillic i
        "ѕсоре.com",     // all Cyrillic
        "ԁiscord.com",   // Cyrillic komi de
        "tѡitter.com",   // Cyrillic omega
        "pαypal.com",    // Greek alpha
        "ρaypal.com",    // Greek rho
        "αmazon.com",    // Greek alpha
        "gοοgle.com",    // two Greek omicron
        "dropbοx.com",   // Greek omicron
        "ɡoogle.com",    // Latin script g
        "ɑpple.com",     // Latin alpha
        "paypɑl.com",    // Latin alpha
        "gıthub.com",    // dotless i
        "lınkedın.com",  // two dotless i
        "paypaɩ.com",    // iota-shaped l
        "ƿaypal.com",    // wynn
        "ꓮpple.com",     // Lisu A
        "ᴀmazon.com",    // small-capital A
        "ꜱpotify.com",   // small-capital S
        "ꮯoinbase.com",  // Cherokee
        "ɴetflix.com",   // small-capital N
        "ʜsbc.com",      // small-capital H
    ] {
        assert!(
            is_suspicious_host(host),
            "unicode spelling not flagged: {host}"
        );
        let ascii = canonical_host(host).unwrap_or_else(|| panic!("{host:?} invalid"));
        assert!(ascii.contains("xn--"), "{ascii}");
        assert!(
            is_suspicious_host(&ascii),
            "punycode spelling not flagged: {ascii}"
        );
        let a = first_address(format!("u@{host}").as_bytes()).expect("address");
        assert!(a.is_suspicious(), "Address::is_suspicious: {host}");
        // The registrable domain stays its own key: never merged with the real brand.
        assert!(
            a.registrable().starts_with("xn--"),
            "{host}: {}",
            a.registrable()
        );
    }
}

/// `l04`: the new rule must not flag what UTS 46 already folds to plain ASCII (full-width,
/// math alphanumerics, Roman-numeral letters): the host IS the real one and is not suspicious.
#[test]
fn l04_compatibility_forms_that_fold_to_ascii_are_the_ascii_host() {
    for (host, folded) in [
        ("ａｐｐｌｅ.com", "apple.com"),
        ("faceb𝗈𝗈k.com", "facebook.com"),
        ("appⅼe.com", "apple.com"),
        ("ⅼinkedin.com", "linkedin.com"),
        ("aⅿazon.com", "amazon.com"),
    ] {
        assert_eq!(canonical_host(host).as_deref(), Some(folded), "{host}");
        assert!(!is_suspicious_host(host), "{host}");
    }
}

/// `l05` (was a defect; fixed, test active): ordinary Turkish words with a dotless `ı` (the 2nd most frequent
/// Turkish vowel) are flagged by the single-letter rule: `kırmızı`, `sıcak`, `ışık`, `ısparta`,
/// `diyarbakır`, `bağlantı`. Round 4 did not flag them. The README documents `ı` as flagged on
/// purpose (`gıthub.com`); this test records the cost: every `.tr` mailbox with such a word
/// gets the warning badge. Expected: not flagged when the label is a plausible Turkish word.
#[test]
fn l05_turkish_words_with_dotless_i_are_not_flagged() {
    let flagged: Vec<&str> = [
        "kırmızı",
        "sıcak",
        "ışık",
        "ısparta",
        "diyarbakır",
        "kırıkkale",
        "bağlantı",
        "çağrı",
    ]
    .into_iter()
    .filter(|w| is_suspicious_host(&format!("{w}.com.tr")))
    .collect();
    assert!(
        flagged.is_empty(),
        "legitimate Turkish hosts flagged: {flagged:?}"
    );
}

/// `l06` (was a defect; fixed, test active): Icelandic `þ` (thorn) and `Þ`, Afrikaans `ŉ`, Ewe / Berber `ɣ`,
/// `ʋ` are letters of national alphabets and are flagged by the same rule (`þingvellir.is`,
/// `þór.is`). Expected: not flagged in a label that is otherwise Icelandic text.
#[test]
fn l06_icelandic_thorn_words_are_not_flagged() {
    let flagged: Vec<&str> = ["þingvellir", "þór", "þrándur", "mánuðir-þrír"]
        .into_iter()
        .filter(|w| is_suspicious_host(&format!("{w}.is")))
        .collect();
    assert!(
        flagged.is_empty(),
        "legitimate Icelandic hosts flagged: {flagged:?}"
    );
}
