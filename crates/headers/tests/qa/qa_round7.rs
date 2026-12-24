//! QA-8 adversarial suite of the bare IPv6 literal pass. Written against the round-7 design
//! (`28cf733`: collision-free IPv4 placeholders `[A.B.C.D]` that were put back into the text
//! `mail-parser` returned; that design and its restore are gone), adapted in round 9: every bare
//! literal is swapped for one of two fixed IPv4 sentinels and an address with a valid literal
//! gets the fixed host `[ipv6]` (`IPV6_LITERAL_HOST`); nothing is restored from text.
//!
//! Black box, public API only, deterministic, no proptest. Goal: make an address, a name or
//! the run time show something the sender never wrote for it.
//!
//! | Section | What it attacks |
//! |---|---|
//! | `r01`..`r02` | text that spells the former placeholders in the plain input (`[0.0.x.y]`, `[0.1.x.y]`, leading zeros, split spellings) and the former exhaustion of the free `(A, B)` pair (up to 12,000 `[A.B.` prefixes, before / after / inside a comment, a quoted name, a route) |
//! | `r03`..`r04` | text that DECODES to the former placeholder text (RFC 2047 words, Q and B), such text inside comments, quoted strings and display names |
//! | `r05`..`r07` | mixed IPv4 + IPv6 lists, one literal in many letter cases, literals at the 64 KiB cut (every phase) |
//! | `r08` | more than 1,024 literals, and the densest run a 64 KiB value can hold (9,362) |
//! | `r09` | linear time on 64 KiB hostile values (ratio 64 KiB / 4 KiB < 40, and 50 ms release / 500 ms debug) |
//! | `r10` | differential fuzz against the IPv4-spelling oracle (the one of `ipv6_oracle.rs`, restated here) with forging tokens |
//! | `r11`..`r13` | formerly confirmed defects, now fixed; the tests run normally (none is `#[ignore]`d): a name that decodes to the former placeholder text keeps its text, the work stays linear (formerly the restore of N placeholders x L bytes), an encoded address keeps its own domain |
//!
//! A confirmed defect is first written as an `#[ignore = "QA: ..."]` test that asserts the
//! EXPECTED behaviour (run with `cargo test -p whosmailing-headers --test qa qa_round7:: -- --ignored`);
//! once the defect is fixed the attribute is removed. None is ignored now. The invariant of the
//! suite is `invented_domain`: no returned address gets a host the sender did not write for it
//! (`[ipv6]` is allowed only for an address whose own host was a valid IPv6 literal).

use std::net::Ipv6Addr;
use std::time::{Duration, Instant};
use whosmailing_headers::{
    Address, IPV6_LITERAL_HOST, MAX_ADDRESSES, MAX_HEADER_BYTES, first_address, parse_address_list,
};

// ------------------------------------------------------------------ helpers ---

fn list(v: &str) -> Vec<Address> {
    parse_address_list(v.as_bytes())
}

fn pairs(v: &str) -> Vec<(String, String)> {
    list(v).into_iter().map(|a| (a.local, a.domain)).collect()
}

/// `(start, end)` of every IPv6 literal of `input`, found the slow, obvious way.
fn literals(input: &[u8]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < input.len() {
        let tag = input.get(i + 1..i + 6);
        if input[i] == b'[' && tag.is_some_and(|t| t.eq_ignore_ascii_case(b"IPv6:")) {
            let mut j = i + 6;
            while j < input.len()
                && (input[j].is_ascii_hexdigit() || input[j] == b':' || input[j] == b'.')
            {
                j += 1;
            }
            if input.get(j) == Some(&b']') {
                found.push((i, j + 1));
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    found
}

/// The IPv4 literals that stand for IPv6 literals in the oracle input: one for every literal
/// whose body is a valid IPv6 address, one for every other (same lengths as the sentinels the
/// crate uses, which no test input contains). No test input may contain `[172.31.`.
const STAND_VALID: &str = "[172.31.100.77]";
const STAND_INVALID: &str = "[172.31.100.255]";
/// What the crate writes in a name or a local part for a literal (its fixed sentinels).
const SENTINEL_VALID: &str = "[198.51.100.77]";
const SENTINEL_INVALID: &str = "[198.51.100.256]";

/// `input` with each literal replaced by its IPv4 stand-in (all valid literals by the same one,
/// so that "the display name is the address" holds on both sides).
fn ipv4_spelling(input: &str) -> String {
    assert!(
        !input.contains("[172.31.") && !input.contains("[198.51.100."),
        "the oracle needs [172.31. and the sentinels for itself"
    );
    let (mut out, mut from) = (String::new(), 0);
    for (start, end) in literals(input.as_bytes()) {
        out.push_str(&input[from..start]);
        let body = &input[start + 6..end - 1];
        let valid = body.parse::<Ipv6Addr>().is_ok();
        out.push_str(if valid { STAND_VALID } else { STAND_INVALID });
        from = end;
    }
    out.push_str(&input[from..]);
    out
}

type Triple = (String, String, String);

/// What the IPv6 spelling of `input` must give: the IPv4 result, with the host of the valid
/// stand-in mapped to `[ipv6]` (`IPV6_LITERAL_HOST`), the addresses of the invalid stand-in
/// dropped (as `canonical_host` drops them), and the stand-in text left in a name or a local
/// part replaced by the crate's sentinel text (nothing is ever written back from text).
fn expected(input: &str) -> Vec<Address> {
    let back = |text: &str| {
        text.replace(STAND_VALID, SENTINEL_VALID)
            .replace(STAND_INVALID, SENTINEL_INVALID)
    };
    // Round 10: in a value the crate rewrote, a local part that holds sentinel text is dropped
    // (a literal of a local part or a route, or the sender's own sentinel); an IPv6 host that
    // only exists after decoding is mapped to `[ipv6]` like a raw one; a name equal to the
    // returned address (`local@[ipv6]`) is dropped like one equal to its sentinel form.
    let rewritten = !literals(input.as_bytes()).is_empty();
    let mut out = Vec::new();
    for a in parse_address_list(ipv4_spelling(input).as_bytes()) {
        if a.domain == STAND_INVALID {
            continue;
        }
        let local = back(&a.local);
        if rewritten && (local.contains(SENTINEL_VALID) || local.contains(SENTINEL_INVALID)) {
            continue;
        }
        let ipv6_host = a.domain.starts_with('[')
            && a.domain
                .get(1..6)
                .is_some_and(|tag| tag.eq_ignore_ascii_case("IPv6:"));
        let domain = if a.domain == STAND_VALID || ipv6_host {
            IPV6_LITERAL_HOST.to_owned()
        } else {
            a.domain.clone()
        };
        let mut name = back(&a.name);
        if domain == IPV6_LITERAL_HOST && name.to_lowercase() == format!("{local}@{domain}") {
            name.clear();
        }
        out.push(Address {
            name,
            local,
            domain,
        });
    }
    out
}

/// Per mailbox (round 10): no returned domain may be a verbatim IPv6 literal (they all share
/// `[ipv6]` since round 9), and `[ipv6]` may only be the host of a mailbox whose OWN host was an
/// IPv6 literal (raw or decoded) or which spelled `[ipv6]` or the sentinel itself. Each returned
/// `[ipv6]` address must match, by local part, a mailbox of the IPv4 spelling of the input whose
/// host is one of those; an `[ipv6]` that moved to another mailbox is caught even when the value
/// holds a literal somewhere else.
fn invented_domain(input: &[u8], got: &[Address]) -> Option<String> {
    let text = String::from_utf8_lossy(input);
    let owners: Vec<String> = parse_address_list(ipv4_spelling(&text).as_bytes())
        .iter()
        .filter(|a| {
            a.domain == STAND_VALID
                || a.domain == SENTINEL_VALID
                || a.domain == IPV6_LITERAL_HOST
                || a.domain.to_ascii_lowercase().starts_with("[ipv6:")
        })
        .map(|a| {
            a.local
                .replace(STAND_VALID, SENTINEL_VALID)
                .replace(STAND_INVALID, SENTINEL_INVALID)
        })
        .collect();
    got.iter()
        .find(|a| {
            a.domain.to_ascii_lowercase().starts_with("[ipv6:")
                || (a.domain == IPV6_LITERAL_HOST && !owners.contains(&a.local))
        })
        .map(|a| {
            format!(
                "domain {:?} of {:?} was never written for it",
                a.domain, a.local
            )
        })
}

/// `None` when the IPv6 spelling of `input` follows the oracle, else what differs. With
/// `names == false` only the `(local, domain)` pairs (and the first one) are compared.
fn mismatch(input: &str, names: bool) -> Option<String> {
    let want = expected(input);
    let got = parse_address_list(input.as_bytes());
    if let Some(bad) = invented_domain(input.as_bytes(), &got) {
        return Some(format!("{input:?}\n    {bad}"));
    }
    let cut = |a: &Address| -> Triple {
        (
            if names { a.name.clone() } else { String::new() },
            a.local.clone(),
            a.domain.clone(),
        )
    };
    let (g, w): (Vec<_>, Vec<_>) = (
        got.iter().map(cut).collect(),
        want.iter().map(cut).collect(),
    );
    if g != w {
        return Some(format!("{input:?}\n    got  {g:?}\n    want {w:?}"));
    }
    let first = first_address(input.as_bytes()).map(|a| cut(&a));
    let want_first = want.iter().find(|a| !a.local.is_empty()).map(cut);
    if first != want_first {
        return Some(format!(
            "{input:?}\n    first_address got {first:?}\n    want {want_first:?}"
        ));
    }
    None
}

fn check_all(label: &str, names: bool, inputs: impl IntoIterator<Item = String>) -> usize {
    let (mut total, mut bad) = (0, Vec::new());
    for input in inputs {
        total += 1;
        if let Some(message) = mismatch(&input, names) {
            bad.push(message);
        }
    }
    eprintln!("{label}: {total} inputs, {} mismatches", bad.len());
    assert!(
        bad.is_empty(),
        "{label}: {} of {total} inputs differ from the IPv4 oracle, first 12:\n{}",
        bad.len(),
        bad.iter().take(12).cloned().collect::<Vec<_>>().join("\n")
    );
    total
}

// ------------------------------------------------------------------- timing ---

const SMALL: usize = 4 * 1024;
const RUNS: usize = 5;
const FLOOR: Duration = Duration::from_micros(50);
const MAX_RATIO: f64 = 40.0;

fn time_cap() -> Duration {
    if cfg!(debug_assertions) {
        Duration::from_millis(500)
    } else {
        Duration::from_millis(50)
    }
}

fn best(value: &[u8]) -> Duration {
    (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            let all = parse_address_list(value);
            let first = first_address(value);
            std::hint::black_box((all, first));
            start.elapsed()
        })
        .min()
        .unwrap_or_default()
}

/// `unit` repeated and cut to exactly `n` bytes (ASCII units only).
fn fill(head: &str, unit: &str, tail: &str, n: usize) -> Vec<u8> {
    let mut s = String::from(head);
    while s.len() < n {
        s.push_str(unit);
    }
    s.truncate(n.saturating_sub(tail.len()));
    s.push_str(tail);
    s.truncate(n);
    s.into_bytes()
}

// ------------------------------------------------------------ r01: forgery ---

#[test]
fn r01_text_that_spells_a_placeholder_never_becomes_a_literal() {
    // The sender wrote the IPv4-looking text; the literal comes later or earlier in the same
    // value. None of the `[0.x.y.z]` texts may turn into `[IPv6:...]`.
    let spelled = [
        "[0.0.0.0]",
        "[0.0.0.1]",
        "[0.0.1.0]",
        "[0.0.255.255]",
        "[0.1.0.0]",
        "[0.1.0.1]",
        "[1.0.0.0]",
        "[0.0.0.0",
        "[0.0.0]",
        "[0.0.]",
        "[0.0.0.0.0]",
        "[00.0.0.0]",
        "[0.00.0.0]",
        "[0.0.00.0]",
        "[0.0.0.00]",
        "[000.000.000.000]",
        "[0000.0.0.0]",
        "[0.0.0.0000]",
        "[ 0.0.0.0]",
        "[0.0.0.0 ]",
        "[0 .0.0.0]",
        "[0. 0.0.0]",
        "[0.0.0.0]]",
        "[[0.0.0.0]]",
        "[0.0.[0.0.0]",
        "[0.0.0.[0.0]",
        "[256.0.0.0]",
        "[0.0.0.0]\u{FF3D}",
    ];
    let host_shapes = [
        "a@{S}",
        "{S}@x.com",
        "\"{S}\"@x.com",
        "\"{S}\" <n@x.com>",
        "({S}) n@x.com",
        "n@x.com ({S})",
        "<n@x.com> {S}",
        "{S} <n@x.com>",
        "g: n@x.com, {S}@y.org;",
        "n@x.com, {S}",
        "{S}, n@x.com",
        "<a@{S}>",
    ];
    let literal = "z@[IPv6:2001:db8::1]";
    let mut inputs = Vec::new();
    for s in spelled {
        for shape in host_shapes {
            let text = shape.replace("{S}", s);
            inputs.push(format!("{literal}, {text}"));
            inputs.push(format!("{text}, {literal}"));
            inputs.push(format!("{text}, {literal}, {text}"));
        }
    }
    let total = check_all("forged placeholder text", true, inputs);
    assert!(total >= 1000, "{total}");

    // The plain case, spelled out: every literal keeps its own text and nothing else gets one.
    let got = pairs("a@[0.0.0.0], b@[IPv6:::1], c@[0.1.0.0], d@[IPv6:::2], e@[0.0.0.1]");
    let want = [
        ("a", "[0.0.0.0]"),
        ("b", "[ipv6]"),
        ("c", "[0.1.0.0]"),
        ("d", "[ipv6]"),
        ("e", "[0.0.0.1]"),
    ];
    assert_eq!(got.len(), want.len(), "{got:?}");
    for ((l, d), (wl, wd)) in got.iter().zip(want) {
        assert_eq!((l.as_str(), d.as_str()), (wl, wd));
    }
}

#[test]
fn r02_a_value_that_uses_every_low_pair_still_gets_collision_free_placeholders() {
    // `[A.B.` for the first K pairs (in a comment: mail-parser ignores it); the former design
    // had to skip them to pick its placeholder pair, now they are plain text next to the fixed
    // sentinels. Before, after, in a quoted name, in a route comment, in a group.
    let stream = |k: usize| -> String {
        (0..k)
            .map(|n| format!("[{}.{}.", n >> 8, n & 255))
            .collect()
    };
    let tails = "a@[IPv6:::1], \"N\" <b@[IPv6:::2]>, c@x.com, d@[IPv6:::3], e@[10.0.0.1]";
    let mut inputs = Vec::new();
    for k in [1, 2, 255, 256, 257, 258, 1000, 4096, 12_000] {
        let s = stream(k);
        inputs.push(format!("({s}) {tails}"));
        inputs.push(format!("{tails} ({s})"));
        inputs.push(format!("\"{s}\" <q@x.com>, {tails}"));
        inputs.push(format!("{tails}, f@x.com ({s}), {tails}"));
        inputs.push(format!("g: ({s}) {tails};"));
        inputs.push(format!("{s} <q@x.com>, {tails}"));
    }
    let total = check_all("pair exhaustion", true, inputs);
    assert_eq!(total, 54);

    // Names that spell the stream keep their text (formerly: the pair was the first one not in the value).
    let s = stream(300);
    let got = list(&format!("\"{s}\" <q@x.com>, a@[IPv6:::1]"));
    // (names are cut to 256 chars)
    assert_eq!(got[0].name, s.chars().take(256).collect::<String>());
    assert_eq!(got[1].domain, "[ipv6]");

    // The same with the pairs in reverse and in a scrambled order (a different bitmap fill).
    let ks: Vec<usize> = (0..3000).rev().collect();
    let mut scrambled: Vec<usize> = (0..3000).collect();
    scrambled.sort_by_key(|n| (n * 7919) % 3001);
    for order in [ks, scrambled] {
        let s: String = order
            .iter()
            .map(|n| format!("[{}.{}.", n >> 8, n & 255))
            .collect();
        let input = format!("({s}) {tails}");
        assert_eq!(mismatch(&input, true), None);
    }

    // 64 KiB of nothing but prefixes plus the literals: all of them are used, still linear.
    let tail = ") a@[IPv6:::1], b@x.com";
    let mut big = String::from("(");
    let mut n = 0_usize;
    while big.len() + tail.len() + 8 <= MAX_HEADER_BYTES {
        big.push_str(&format!("[{}.{}.", n >> 8, n & 255));
        n += 1;
    }
    big.push_str(tail);
    assert!(
        big.len() <= MAX_HEADER_BYTES && n > 8000,
        "{} {n}",
        big.len()
    );
    assert_eq!(mismatch(&big, true), None);
    assert_eq!(pairs(&big)[0], ("a".into(), "[ipv6]".into()));
}

// -------------------------------------------- r03..r04: decoded / embedded text ---

#[test]
fn r03_encoded_words_never_change_what_an_address_is() {
    // Encoded words decode to text that spells the former placeholder of the first literal. The
    // ADDRESSES (local part and domain) must stay what the IPv4 oracle gives; the NAME is
    // `r11`. Tokens: Q and B encodings of `[0.0.0.0]` and of its halves, as a name, a comment,
    // a local part, in a quoted string.
    let q = "=?utf-8?Q?=5B0.0.0.0=5D?=";
    let q1 = "=?utf-8?Q?=5B0.1.0.0=5D?=";
    let b = "=?utf-8?B?WzAuMC4wLjBd?=";
    let h1 = "=?utf-8?Q?=5B0.0.?=";
    let h2 = "=?utf-8?Q?0.0=5D?=";
    let at = "=?utf-8?Q?a=40=5B0.0.0.0=5D?=";
    let mut inputs = Vec::new();
    for word in [q, q1, b, at] {
        for shape in [
            "{W} <x@y.com>",
            "\"{W}\" <x@y.com>",
            "x@y.com ({W})",
            "{W}@y.com",
            "<{W}@y.com>",
            "\"{W}\"@y.com",
            "x@{W}",
            "x@y.com, {W}",
            "{W} x@y.com",
            "g: {W} <x@y.com>;",
        ] {
            let text = shape.replace("{W}", word);
            inputs.push(format!("{text}, z@[IPv6:::1]"));
            inputs.push(format!("z@[IPv6:::1], {text}"));
            inputs.push(format!("z@[IPv6:::1], {text}, w@[IPv6:::2]"));
        }
    }
    inputs.push(format!("{h1}{h2} <x@y.com>, z@[IPv6:::1]"));
    inputs.push(format!("{h1} {h2} <x@y.com>, z@[IPv6:::1]"));
    inputs.push(format!("\"{h1}{h2}\" <x@y.com>, z@[IPv6:::1]"));
    let total = check_all("encoded placeholder text (addresses)", false, inputs);
    assert!(total >= 120, "{total}");

    // Nothing is invented: with the literal gone the same words decode to themselves.
    let got = list(&format!("{q} <x@y.com>"));
    assert_eq!(got[0].name, "[0.0.0.0]");
    assert_eq!(got[0].domain, "y.com");
}

#[test]
fn r04_placeholder_text_in_comments_quotes_and_names_stays_text() {
    // The IPv4 texts the sender writes in a name come back as written (nothing is written back
    // from text); an IPv6 literal in a name shows as the sentinel text.
    let cases = [
        ("\"[0.0.0.0]\" <x@y.com>, z@[IPv6:::1]", "[0.0.0.0]"),
        (
            "\"[0.0.0.0] [IPv6:::1]\" <x@y.com>",
            "[0.0.0.0] [198.51.100.77]",
        ),
        ("\"a [0.0.0.1] b\" <x@y.com>, z@[IPv6:::1]", "a [0.0.0.1] b"),
        ("\"[0.1.0.0]\" <x@y.com>, z@[IPv6:::1]", "[0.1.0.0]"),
        ("x@y.com ([0.0.0.0]), z@[IPv6:::1]", "[0.0.0.0]"),
        ("z@[IPv6:::1], [0.0.0.0] <x@y.com>", "[0.0.0.0]"),
        (
            "z@[IPv6:::1], [0.0.0.0] [0.0.0.1] <x@y.com>",
            "[0.0.0.0] [0.0.0.1]",
        ),
        ("z@[IPv6:::1], \"[0.0.0.0]\" <x@y.com>", "[0.0.0.0]"),
        ("z@[IPv6:::1], \\[0.0.0.0] <x@y.com>", "[0.0.0.0]"),
    ];
    for (input, name) in cases {
        let got = list(input);
        let who = got.iter().find(|a| a.local == "x");
        assert!(
            who.is_some_and(|a| a.name == name && a.domain == "y.com"),
            "{input:?} -> {got:?}"
        );
        assert_eq!(mismatch(input, true), None);
    }
    // The name that spells a literal shows the sentinel; the literal elsewhere is the fixed host.
    let got = list("\"[IPv6:::1]\" <x@y.com>, z@[IPv6:::1]");
    assert_eq!(got[0].name, "[198.51.100.77]");
    assert_eq!(got[1].domain, "[ipv6]");
    // A literal in a comment, in quotes and as a bare word is text, not an address.
    for input in [
        "x@y.com ([IPv6:::1])",
        "\"[IPv6:::1]\" <x@y.com>",
        "[IPv6:::1] <x@y.com>",
        "x@y.com, ([IPv6:::1] z@[IPv6:::2])",
    ] {
        assert_eq!(mismatch(input, true), None, "{input:?}");
    }
}

// ----------------------------------------------- r05..r07: mixed, case, cut ---

#[test]
fn r05_mixed_ipv4_and_ipv6_lists_keep_every_address_with_its_own_domain() {
    let mut input = String::new();
    let mut want = Vec::new();
    for k in 0..600_usize {
        match k % 6 {
            0 => {
                input.push_str(&format!("u{k}@[IPv6:::{:x}], ", k + 1));
                want.push((format!("u{k}"), "[ipv6]".to_owned()));
            }
            1 => {
                input.push_str(&format!("u{k}@[10.0.{}.{}], ", k >> 8, k & 255));
                want.push((format!("u{k}"), format!("[10.0.{}.{}]", k >> 8, k & 255)));
            }
            // IPv4 literals that look like the former placeholders of the first pairs
            2 => {
                input.push_str(&format!("u{k}@[0.{}.{}.{}], ", k % 4, k % 7, k % 11));
                want.push((
                    format!("u{k}"),
                    format!("[0.{}.{}.{}]", k % 4, k % 7, k % 11),
                ));
            }
            3 => {
                input.push_str(&format!("\"N {k}\" <u{k}@[IPv6:2001:DB8::{:X}]>, ", k + 1));
                want.push((format!("u{k}"), "[ipv6]".to_owned()));
            }
            4 => {
                input.push_str(&format!("u{k}@host{k}.example.com, "));
                want.push((format!("u{k}"), format!("host{k}.example.com")));
            }
            _ => {
                input.push_str(&format!("u{k}@[IPV6:fe80::{:x}], ", k + 1));
                want.push((format!("u{k}"), "[ipv6]".to_owned()));
            }
        }
    }
    input.push_str("last@x.com");
    want.push(("last".into(), "x.com".into()));
    let got = pairs(&input);
    assert_eq!(got.len(), want.len());
    assert_eq!(got, want);
    assert_eq!(mismatch(&input, true), None);
    assert_eq!(
        first_address(input.as_bytes()).map(|a| a.addr()),
        Some("u0@[ipv6]".into())
    );

    // alternating, shortest form, and a 3-octet pair of prefixes
    let alt: String = (0..300)
        .map(|k| {
            if k % 2 == 0 {
                format!("a{k}@[IPv6:::1],")
            } else {
                format!("a{k}@[0.0.0.{}],", k % 256)
            }
        })
        .collect();
    let got = pairs(&alt);
    assert_eq!(got.len(), 300);
    for (k, (l, d)) in got.iter().enumerate() {
        assert_eq!(l, &format!("a{k}"));
        let want = if k % 2 == 0 {
            "[ipv6]".to_owned()
        } else {
            format!("[0.0.0.{}]", k % 256)
        };
        assert_eq!(d, &want);
    }
}

#[test]
fn r06_one_literal_in_every_letter_case_gets_the_same_host() {
    let spellings = [
        "[IPv6:2001:DB8::A]",
        "[IPv6:2001:db8::a]",
        "[ipv6:2001:db8::a]",
        "[IPV6:2001:DB8::A]",
        "[iPv6:2001:Db8::A]",
        "[Ipv6:2001:dB8::a]",
    ];
    let input: String = spellings
        .iter()
        .enumerate()
        .map(|(k, s)| format!("u{k}@{s}, "))
        .collect::<String>()
        + "end@x.com";
    let got = pairs(&input);
    assert_eq!(got.len(), spellings.len() + 1);
    for (k, s) in spellings.iter().enumerate() {
        assert_eq!(
            got[k],
            (format!("u{k}"), "[ipv6]".to_owned()),
            "{s} {got:?}"
        );
    }
    assert_eq!(mismatch(&input, true), None);

    // As a name and as the address of one mailbox, in every pairing: no panic, the address
    // gets the fixed host whatever the spelling. (A name equal to the address is dropped, so the
    // name is not asserted here, only the domain.)
    for name in spellings {
        for addr in spellings {
            let input = format!("\"u@{name}\" <u@{addr}>, other@{name}");
            let got = list(&input);
            assert_eq!(got.len(), 2, "{input:?} -> {got:?}");
            assert_eq!(got[0].domain, "[ipv6]", "{input:?}");
            assert_eq!(got[1].domain, "[ipv6]", "{input:?}");
            assert_eq!(
                first_address(input.as_bytes()).map(|a| a.domain),
                Some("[ipv6]".to_owned())
            );
        }
    }
    // The same text twice, or in another case: the same host each time.
    let got = pairs("a@[IPv6:::A], b@[IPv6:::A], c@[IPv6:::a]");
    assert_eq!(
        got,
        [
            ("a".to_owned(), "[ipv6]".to_owned()),
            ("b".to_owned(), "[ipv6]".to_owned()),
            ("c".to_owned(), "[ipv6]".to_owned()),
        ]
    );
}

#[test]
fn r07_literals_at_the_64_kib_cut_never_lose_or_invent_a_domain() {
    // A literal address starts `pad` bytes before the cap, for every pad that cuts it at any
    // byte (the whole `d@[IPv6:2001:db8::1]` and a little more), with a neighbour on each side.
    let address = "d@[IPv6:2001:db8::1]";
    let head = "a@x.com, ";
    let mut cut_inside = 0;
    for pad in 0..=address.len() + 12 {
        let start = MAX_HEADER_BYTES - pad;
        // one real address, then whitespace (not 7,000 addresses: MAX_ADDRESSES would stop first)
        let mut s = String::from(head);
        while s.len() < start {
            s.push(' ');
        }
        s.push_str(address);
        s.push_str(", tail@y.org, z@[IPv6:::9]");
        assert!(s.len() > MAX_HEADER_BYTES);
        let got = parse_address_list(s.as_bytes());
        let kept = &s[..MAX_HEADER_BYTES];
        if pad < address.len() {
            cut_inside += 1;
        }
        // nothing written after the cut, nothing invented
        // (`tail@y` cut inside its host is the documented truncated-last-address prefix: its
        // host is a prefix of what was written, never another host)
        assert!(
            got.iter().all(|a| match a.local.as_str() {
                "tail" => "y.org".starts_with(a.domain.as_str()),
                "z" => a.domain.is_empty(),
                _ => true,
            }),
            "pad {pad}"
        );
        assert_eq!(invented_domain(kept.as_bytes(), &got), None, "pad {pad}");
        assert_eq!(mismatch(kept, true), None, "pad {pad}: {kept:.0}");
        // and the full-size value gives the same list as its first 64 KiB
        assert_eq!(
            got.iter().map(Address::addr).collect::<Vec<_>>(),
            list(kept).iter().map(Address::addr).collect::<Vec<_>>(),
            "pad {pad}"
        );
        // The literal is there only when it is whole. A cut right after the `@` leaves `d@`
        // (an address with an empty host, the documented truncated-last-address prefix of
        // `MAX_HEADER_BYTES`); a cut inside the literal leaves no `d` with any other host.
        let hosts: Vec<&str> = got
            .iter()
            .filter(|a| a.local == "d")
            .map(|a| a.domain.as_str())
            .collect();
        if pad >= address.len() {
            assert_eq!(hosts, ["[ipv6]"], "pad {pad}");
        } else {
            assert!(hosts.is_empty() || hosts == [""], "pad {pad}: {hosts:?}");
        }
    }
    assert_eq!(cut_inside, address.len());

    // A literal whose body runs across the cap and stops on a `]` after it is not a literal.
    let mut s = String::from("a@x.com, ");
    s.push_str("[IPv6:");
    while s.len() < MAX_HEADER_BYTES + 100 {
        s.push('a');
    }
    s.push_str("], z@[IPv6:::1]");
    let got = parse_address_list(s.as_bytes());
    assert_eq!(
        got.iter().map(Address::addr).collect::<Vec<_>>(),
        ["a@x.com"]
    );
}

// ------------------------------------------------------------ r08: counts ---

#[test]
fn r08_more_than_1024_literals_and_the_densest_run() {
    // 3000 literals: the first 1024 are returned, in order, all with the fixed host.
    let input: String = (0..3000_usize)
        .map(|k| format!("u{k}@[IPv6:::{:x}], ", k + 1))
        .collect();
    let got = pairs(&input);
    assert_eq!(got.len(), MAX_ADDRESSES);
    for (k, (l, d)) in got.iter().enumerate() {
        assert_eq!(
            (l.as_str(), d.as_str()),
            (format!("u{k}").as_str(), "[ipv6]")
        );
    }
    assert_eq!(
        first_address(input.as_bytes()).map(|a| a.addr()),
        Some("u0@[ipv6]".into())
    );

    // The densest run a 64 KiB value can hold: 9,362 `[IPv6:]` (7 bytes). (Formerly the
    // placeholder index went to 9,361, `[0.0.36.145]`.) Nothing panics, nothing is invented.
    let dense = "[IPv6:]".repeat(MAX_HEADER_BYTES / 7);
    assert_eq!(dense.len() / 7, 9362);
    let got = parse_address_list(dense.as_bytes());
    assert!(got.is_empty(), "{got:?}");
    // The same run after a real address, and as the tail of one.
    for input in [
        format!("a@x.com, {dense}"),
        format!("a@[IPv6:::1], {dense}, b@x.com"),
        format!("\"{dense}\" <a@x.com>"),
        format!("({dense}) a@[IPv6:::1]"),
        format!("{dense}@x.com"),
    ] {
        let got = parse_address_list(input.as_bytes());
        assert_eq!(invented_domain(input.as_bytes(), &got), None);
        assert!(got.len() <= 2, "{}", got.len());
    }
    // 9,000 valid literals as addresses: one local part each, 1,024 returned.
    let valid: String = (0..9000_usize)
        .map(|k| format!("a@[IPv6:::{:x}],", k + 1))
        .collect();
    let valid = &valid[..valid.len().min(MAX_HEADER_BYTES)];
    let got = parse_address_list(valid.as_bytes());
    assert_eq!(got.len(), MAX_ADDRESSES);
    assert_eq!(got[0].domain, "[ipv6]");
    assert_eq!(got[1023].domain, "[ipv6]");
    assert_eq!(mismatch(valid, true), None);
}

// ------------------------------------------------------------ r09: timing ---

/// Builds a hostile value of exactly the requested size.
type Builder = Box<dyn Fn(usize) -> Vec<u8>>;

fn assert_linear(label: &str, build: &dyn Fn(usize) -> Vec<u8>) {
    let small = build(SMALL);
    let big = build(MAX_HEADER_BYTES);
    assert_eq!(big.len(), MAX_HEADER_BYTES, "{label}");
    let small_time = best(&small).max(FLOOR);
    let big_time = best(&big);
    let ratio = big_time.as_secs_f64() / small_time.as_secs_f64();
    eprintln!("{label}: 4 KiB {small_time:?}, 64 KiB {big_time:?}, ratio {ratio:.1}");
    assert!(
        big_time < time_cap(),
        "{label}: 64 KiB took {big_time:?} (cap {:?})",
        time_cap()
    );
    assert!(
        ratio < MAX_RATIO,
        "{label}: ratio {ratio:.1} (4 KiB {small_time:?}, 64 KiB {big_time:?})"
    );
}

#[test]
fn r09_hostile_64_kib_values_are_linear() {
    let stream = |n: usize| {
        let mut s = String::from("(");
        let mut k = 0_usize;
        while s.len() < n {
            s.push_str(&format!("[{}.{}.", k >> 8, k & 255));
            k += 1;
        }
        let tail = ") a@[IPv6:::1], b@x.com, c@[IPv6:::2]";
        s.truncate(n - tail.len());
        s.push_str(tail);
        s.into_bytes()
    };
    let cases: Vec<(&str, Builder)> = vec![
        ("every pair prefix in a comment", Box::new(stream)),
        ("dense `[IPv6:]`", Box::new(|n| fill("", "[IPv6:]", "", n))),
        (
            "1,000s of literal addresses",
            Box::new(|n| fill("", "u@[IPv6:::1], ", "", n)),
        ),
        (
            "named literal routes",
            Box::new(|n| fill("", "\"N\" <u@[IPv6:::1]>, ", "", n)),
        ),
        (
            "literals in names",
            Box::new(|n| fill("", "\"[IPv6:::1] [IPv6:::2]\" <u@x.com>, ", "", n)),
        ),
        (
            "IPv4 look-alikes + literal",
            Box::new(|n| fill("z@[IPv6:::1], ", "u@[0.0.0.0], ", "", n)),
        ),
        (
            "mixed",
            Box::new(|n| {
                fill(
                    "",
                    "a@[IPv6:::1], b@[10.0.0.1], \"[0.0.0.0]\" <c@x.com>, ",
                    "",
                    n,
                )
            }),
        ),
        (
            "encoded names spelling a placeholder",
            Box::new(|n| {
                fill(
                    "z@[IPv6:::1], ",
                    "=?utf-8?Q?=5B0.0.0.0]?= <x@y.com>, ",
                    "",
                    n,
                )
            }),
        ),
        (
            "a literal per word of a name",
            Box::new(|n| fill("\"", "[IPv6:::1] ", "\" <x@y.com>", n)),
        ),
        (
            "unterminated literals",
            Box::new(|n| fill("", "a@[IPv6:::1 ", "", n)),
        ),
        (
            "`[IPv6:` floods",
            Box::new(|n| fill("", "[IPv6:[IPv6:", "", n)),
        ),
        (
            "long bodies",
            Box::new(|n| fill("", &format!("[IPv6:{}]", "a".repeat(1000)), "", n)),
        ),
    ];
    for (label, build) in &cases {
        assert_linear(label, build.as_ref());
    }
}

// --------------------------------------------------------------- r10: fuzz ---

struct Xorshift(u64);

impl Xorshift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 11) as usize % n
    }
}

fn random(tokens: &[&str], seed: u64, cases: usize, max: usize) -> Vec<String> {
    let mut rng = Xorshift(seed);
    (0..cases)
        .map(|_| {
            let len = 1 + rng.below(max);
            (0..len).map(|_| tokens[rng.below(tokens.len())]).collect()
        })
        .collect()
}

/// Forging vocabulary without encoded words: IPv4 literals of the first (former placeholder) pairs, their halves, a
/// quoted half, comments, folds, routes, groups, case variants.
const PLAIN: &[&str] = &[
    "a",
    "b.c",
    "\"q r\"",
    "\"\"",
    "@",
    "x.com",
    "y.org",
    "[IPv6:::1]",
    "[IPv6:2001:DB8::2]",
    "[ipv6:::2]",
    "[IPV6:::2]",
    "[IPv6:g]",
    "[IPv6:]",
    "[IPv6:::1",
    "[0.0.0.0]",
    "[0.0.0.1]",
    "[0.1.0.0]",
    "[1.0.0.0]",
    "[0.0.1.0]",
    "[00.0.0.0]",
    "[0.0.",
    "[0.",
    "0.0]",
    ".0]",
    "0]",
    "\"[0.0.\"",
    "\"0.0]\"",
    "(c)",
    "(",
    ")",
    "\"",
    "\\",
    " ",
    "  ",
    "\t",
    "\r\n ",
    ",",
    ";",
    "g:",
    ":",
    "<",
    ">",
    "<x@y.com>",
    "<e@[IPv6:::1]>",
    "<e@[0.0.0.0]>",
    "Real",
    "n",
    "[",
    "]",
];

/// Encoded words that decode to text WITHOUT former placeholder text (accents, a lone `[`, a lone `]`,
/// a literal-looking text that is not closed).
const BENIGN_ENCODED: &[&str] = &[
    "=?utf-8?Q?Jos=C3=A9?=",
    "=?UTF-8?B?w4lsb2RpZQ==?=",
    "=?utf-8?Q?=5B0.0.0.0?=",
    "=?utf-8?Q?0.0=5D?=",
    "=?utf-8?Q?=5BIPv6=3A=3A1=5D?=",
    "=?utf-8?Q?a=40x.com?=",
];

/// Encoded words that decode to text that spelled the placeholder of the first literal (Q, B,
/// halves, an encoded `[`, a whole address).
const FORGING_ENCODED: &[&str] = &[
    "=?utf-8?Q?=5B0.0.0.0=5D?=",
    "=?utf-8?B?WzAuMC4wLjBd?=",
    "=?utf-8?Q?=5B0.0.0.1=5D?=",
    "=?utf-8?Q?=5B0.1.0.0=5D?=",
    "=?utf-8?Q?=5B0.0.?=",
    "=?utf-8?Q?0.0=5D?=",
    "=?utf-8?Q?=5B0.0.0.0]?=",
    "=?utf-8?Q?a=40=5B0.0.0.0=5D?=",
];

/// The plain structure tokens the encoded vocabularies are mixed with.
const STRUCTURE: &[&str] = &[
    "a",
    "\"q r\"",
    "@",
    "x.com",
    "[IPv6:::1]",
    "[IPv6:2001:DB8::2]",
    "[ipv6:::2]",
    "[0.0.0.0]",
    "[0.1.0.0]",
    "(c)",
    "(",
    ")",
    "\"",
    " ",
    "
 ",
    ",",
    ";",
    "g:",
    "<",
    ">",
    "<x@y.com>",
    "<e@[IPv6:::1]>",
    "Real",
];

fn vocabulary(encoded: &[&'static str]) -> Vec<&'static str> {
    STRUCTURE.iter().chain(encoded).copied().collect()
}

#[test]
fn r10_forging_token_sequences_follow_the_oracle() {
    // Without encoded words the full oracle (names included) must hold.
    let mut total = 0;
    for seed in [
        0xA076_1D64_78BD_642F,
        0xE703_7ED1_A0B4_28DB,
        0x8EBC_6AF0_9C88_C6E3,
    ] {
        total += check_all("forging tokens", true, random(PLAIN, seed, 12_000, 14));
    }
    assert_eq!(total, 36_000);
}

#[test]
fn r10b_benign_encoded_words_follow_the_oracle() {
    // Encoded words that do not decode to former placeholder text: the full oracle, names included.
    let vocabulary = vocabulary(BENIGN_ENCODED);
    let mut total = 0;
    for seed in [0x2545_F491_4F6C_DD1D, 0xD1B5_4A32_D192_ED03] {
        total += check_all(
            "benign encoded words",
            true,
            random(&vocabulary, seed, 12_000, 12),
        );
    }
    assert_eq!(total, 24_000);
}

// ------------------------------------------------- r11..r13: formerly confirmed defects ---

/// R7-1 (fixed): the former `restore` ran on the text `mail-parser` returns, and an RFC 2047 word
/// decodes to text that the sender could write although the value holds no `[A.B.` (the `[` is
/// `=5B`). The free pair was `(0, 0)`, so the decoded `[0.0.0.0]` was "restored" to the first
/// literal. Nothing is restored any more: the name keeps its text.
#[test]
fn r11_a_name_that_decodes_to_placeholder_text_keeps_its_text() {
    let mut bad = Vec::new();
    for input in [
        "=?utf-8?Q?=5B0.0.0.0=5D?= <x@y.com>, z@[IPv6:::1]",
        "\"=?utf-8?Q?=5B0.0.0.0=5D?=\" <x@y.com>, z@[IPv6:::1]",
        "x@y.com (=?utf-8?Q?=5B0.0.0.0=5D?=), z@[IPv6:::1]",
        "=?utf-8?B?WzAuMC4wLjBd?= <x@y.com>, z@[IPv6:::1]",
        "=?utf-8?Q?=5B0.0.?==?utf-8?Q?0.0=5D?= <x@y.com>, z@[IPv6:2001:db8::1]",
    ] {
        let got = list(input);
        let name = got.first().map(|a| a.name.as_str());
        if name != Some("[0.0.0.0]") {
            bad.push(format!("{input:?}: name {name:?}, expected \"[0.0.0.0]\""));
        }
    }
    // Same through the oracle, names included.
    let r = check_all(
        "encoded placeholder text (names)",
        true,
        [
            "=?utf-8?Q?=5B0.0.0.0=5D?= <x@y.com>, z@[IPv6:::1]".to_owned(),
            "=?utf-8?Q?a=40=5B0.0.0.0=5D?= <x@y.com>, z@[IPv6:::1]".to_owned(),
        ],
    );
    assert_eq!(r, 2);
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// R7-2 (fixed): the same hole made the work a product: N decoded placeholders in a name, each
/// replaced by a literal of L bytes (the literal can sit anywhere, a comment will do), was an
/// N x L byte string built before the name was cut to 256 chars. A 64 KiB value (L = 30,000,
/// N = 2,645) built about 79 MB in one call: ~100-120 ms in release (cap 50 ms), 3 orders of
/// magnitude over the same value without the encoded words, and linear scaling in the input
/// did not hold (the cost was quadratic in the input size). The test keeps the work linear.
#[test]
fn r12_restore_work_is_linear_in_the_input() {
    let word = format!("=?utf-8?Q?{}?=", "=5B0.0.0.0]".repeat(5));
    let mut worst = Duration::ZERO;
    let mut report = Vec::new();
    for lit_len in [8_000_usize, 16_000, 30_000] {
        let words = (MAX_HEADER_BYTES - lit_len - 60) / word.len();
        let literal = format!("[IPv6:{}]", "a".repeat(lit_len));
        let name: String = (0..words).map(|_| word.as_str()).collect();
        let value = format!("{name} <x@y.com>, ({literal}) z@x.com");
        assert!(value.len() <= MAX_HEADER_BYTES);
        let time = best(value.as_bytes());
        report.push(format!(
            "L={lit_len}, {} decoded placeholders -> {} MB restored: {time:?}",
            words * 5,
            words * 5 * lit_len / 1_000_000
        ));
        worst = worst.max(time);
    }
    assert!(
        worst < time_cap(),
        "64 KiB value took {worst:?} (cap {:?}):\n{}",
        time_cap(),
        report.join("\n")
    );
}

/// R7-3 (fixed): an encoded word that decoded to text that spells a placeholder was restored too,
/// not only in names. One that decodes to a whole address (`a@[0.0.0.0]`, the `@` as `=40`) is
/// read by `mail-parser` as the addr-spec when a comment follows it, and the address the sender
/// wrote, `a@[0.0.0.0]`, came back as `a@[IPv6:::1]` (the domain written for `z`, or in a
/// comment). Inside a malformed local part the same restore rewrote its text. 8 of 12,000
/// random token sequences differed (addresses only, names not compared).
#[test]
fn r13_an_encoded_address_keeps_its_own_domain() {
    let w = "=?utf-8?Q?a=40=5B0.0.0.0=5D?=";
    let mut bad = Vec::new();
    for input in [
        format!("{w} (c), z@[IPv6:::1]"),
        format!("{w} ([IPv6:::1])"),
        format!("z@[IPv6:::1], {w} (c)"),
        format!("{w} (c), z@[IPv6:2001:db8::1], y@[IPv6:::2]"),
    ] {
        let got = pairs(&input);
        if !got.contains(&("a".to_owned(), "[0.0.0.0]".to_owned())) {
            bad.push(format!("{input:?}: got {got:?}, expected a@[0.0.0.0]"));
        }
    }
    assert!(
        bad.is_empty(),
        "{}",
        bad.join(
            "
"
        )
    );

    // the whole forging vocabulary: addresses must follow the oracle
    let vocabulary = vocabulary(FORGING_ENCODED);
    let mut total = 0;
    for seed in [0x2545_F491_4F6C_DD1D, 0xD1B5_4A32_D192_ED03] {
        total += check_all(
            "forging encoded words (addresses)",
            false,
            random(&vocabulary, seed, 12_000, 12),
        );
    }
    assert_eq!(total, 24_000);
}
