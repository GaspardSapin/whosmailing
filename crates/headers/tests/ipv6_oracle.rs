//! Differential oracle for bare IPv6 address literals (SECURITY.md R6-1, QA6 R6-1..R6-4).
//!
//! `mail-parser` cannot read a bare `local@[IPv6:...]` (it takes the `:` for a group name),
//! so `address.rs` (round 9) swaps every IPv6 literal, before parsing, for one of two FIXED
//! IPv4 sentinels (`[198.51.100.77]` when the body is a valid IPv6 address, `[198.51.100.256]`,
//! which `canonical_host` rejects, when it is not), and gives every address whose host is the
//! valid sentinel the fixed host `[ipv6]` (`IPV6_LITERAL_HOST`). Nothing is written back from
//! text. The contract this file pins:
//!
//! > For every input, `parse_address_list` and `first_address` give the same result as the
//! > same input with each IPv6 literal replaced by an IPv4 stand-in (one for every valid body,
//! > one for every invalid one), with the domain of the valid stand-in mapped to `[ipv6]`, the
//! > addresses of the invalid stand-in dropped, and the stand-in text inside a name or a local
//! > part shown as the crate's sentinel text. The stand-ins have the same lengths as the
//! > sentinels, so every length cap (name, address) behaves the same on both sides.
//!
//! A literal is `[`, `IPv6:` in any ASCII case, bytes of `[0-9A-Fa-f:.]`, `]`. The finder
//! below is a naive restatement of that rule (it shares no code with the crate).
//!
//! Inputs: every string literal about IPv6 in the other test files and in `address.rs`
//! (`EXISTING`), a long run with more than 256 literals (the index spans two octets), and two
//! deterministic generators over token sequences: every sequence of up to three tokens of a
//! small vocabulary, and pseudo-random sequences of up to 14 tokens of the full vocabulary
//! (local parts incl. quoted and escaped, literals of both families, whitespace, comments
//! incl. nested and unterminated, words, `<...>` routes, `,` `;` group syntax).
//!
//! A third family (`DECODED`, `o06`..`o08`) spells text that looked like a placeholder in the
//! old designs (`[0.0.0.0]`) only after decoding: RFC 2047 words (Q and B, whole and in halves), quoted-pairs and folds. Such text
//! must stay text, in names and in addresses, and an address never gets the host of another
//! mailbox (SECURITY.md R7-1, R7-3, R8-1, R8-2).

use std::net::Ipv6Addr;
use whosmailing_headers::{Address, IPV6_LITERAL_HOST, first_address, parse_address_list};

/// String literals about IPv6 taken from the test files and from `address.rs` (one per line,
/// as written in the Rust source).
const EXISTING: &[&str] = &[
    "[ipv6:2001:db8::1]",
    "[IPv6:2001:DB8::1]",
    "[IPv6:2001:db8::1]",
    "[ipv6:::1]",
    "[IPv6:::ffff:1.2.3.4]",
    "[IPv6:2001:DB8::1].",
    "[IPv6:]",
    "[IPv6:1.2.3.4]",
    "[IPv6:2001:db8::g]",
    "[IPv6:fe80::1%eth0]",
    "[IPv6: + '[' flood",
    "[IPv6:",
    "[IPv6: + '[' flood + ]",
    "x@y.com, [IPv6: + '[' flood",
    "x@y.com, [IPv6:",
    "a@[IPv6: repeated, no ]",
    "a@[IPv6:",
    "a@[IPv6:x repeated, no ]",
    "a@[IPv6:x",
    "a@[IPv6:]x repeated",
    "a@[IPv6:]x",
    "\"\"@[IPv6:::1]x repeated",
    "\"\"@[IPv6:::1]x ",
    "repeated '[a@[IPv6:'",
    "[a@[IPv6:",
    "\"[\" (a@[IPv6:) <[[[ a@[IPv6:",
    "\"@[IPv6:::1]",
    "a@[IPv6:::1], repeated",
    "a@[IPv6:::1], ",
    "d@[IPv6:::1], ",
    "\"a\\\"b\"@[IPv6:::1], e@x.com",
    "@[IPv6:::1]",
    "\"a\\\"\"@[IPv6:::1], e@x.com",
    "\"a\\\\\"@[IPv6:::1], e@x.com",
    "\"\\\"\\\"\\\"\"@[IPv6:::1], e@x.com",
    "b@y.org, \"a\\\"b\"@[IPv6:::1], e@x.com",
    "\"a\\\"b\"@[IPv6:::1];e@x.com",
    "\"q r\"@[IPv6:::1], e@x.com",
    "\"q r\"@[IPv6:::1]",
    "\"\"@[IPv6:::1], e@x.com",
    "[IPv6:::1]",
    "[IPv6:::]",
    "[IPv6:2001:Db8::Ff]",
    "[IPV6:2001:db8::1]",
    "[iPv6:2001:db8::1]",
    "[IPv6:1:2:3:4:5:6:7:8]",
    "[IPv6:1:2:3:4:5:6:1.2.3.4]",
    "[IPv6:64:ff9b::192.0.2.33]",
    "[IPv6:0000:0000:0000:0000:0000:0000:0000:0001]",
    "[IPv6::1]",
    "[IPv6:1::2::3]",
    "[IPv6:12345::1]",
    "[IPv6:g::1]",
    "[IPv6:1:2:3:4:5:6:7:8:9]",
    "[IPv6:1:2:3:4:5:6:7]",
    "[IPv6:fe80::1%25]",
    "[IPv6: ::1]",
    "[IPv6:::1 ]",
    "[IPv6:::1/64]",
    "[IPv6:::1]]",
    "[IPv6:[::1]]",
    "[IPv6:::1.2.3]",
    "[IPv6:::1.2.3.256]",
    "[IPv6:::01.2.3.4]",
    "[IPv6:1:2:3:4:5:6:7:1.2.3.4]",
    "[IPv6:2001:db8::1",
    "IPv6:2001:db8::1]",
    "[IPv6:2001:db8::1]x",
    "x[IPv6:::1]",
    "[IPv6:::1][IPv6:::1]",
    "a@[1.2.3.4], \"B C\" <b@[IPv6:2001:DB8::1]>, c@x.com, <d@[IPV6:::1]>, bad@[1.2.3], e@[10.0.0.1]",
    "b@[IPv6:2001:DB8::1]",
    "d@[IPV6:::1]",
    "d@[IPv6:::1], e@x.com",
    "d@[IPv6:::1]",
    "a@x.com, d@[IPv6:::1], e@x.com",
    "d@[IPv6:::1], d2@[IPv6:::2]",
    "d2@[IPv6:::2]",
    "see [IPv6:::1]",
    "IPv6:",
    "\"d@[IPv6:::1]\" <e@x.com>",
    "(c@[IPv6:::1]) f@x.com",
    "c@[IPv6:::1]",
    "\"a\\\" d@[IPv6:::1]\" <e@x.com>",
    "a\" d@[IPv6:::1]",
    "(a\\) d@[IPv6:::1]) e@x.com",
    "a) d@[IPv6:::1]",
    "(a (b d@[IPv6:::1]) c) e@x.com",
    "a (b d@[IPv6:::1]) c",
    "\"x, y@[IPv6:::1]\" <e@x.com>, f@[IPv6:::2]",
    "x, y@[IPv6:::1]",
    "f@[IPv6:::2]",
    "\"(\" d@[IPv6:::1], e@x.com",
    "(\"\") d@[IPv6:::1], e@x.com",
    "<d@[IPv6:::1]>, e@[IPv6:::2]",
    "e@[IPv6:::2]",
    "Name <a@[IPv6:::1]>, b@[IPv6:::1], <c@[IPv6:::1]>",
    "a@[IPv6:::1]",
    "b@[IPv6:::1]",
    "grp: d@[IPv6:::1], e@[IPv6:::2];, f@x.com",
    "g1: d@[IPv6:::1]; g2: e@[IPv6:::2];",
    "<<d@[IPv6:::1]>>, e@x.com",
    "Joe Q. Public d@[IPv6:::1], e@x.com",
    "\"Doe, John\" d@[IPv6:::1], e@x.com",
    "=?UTF-8?B?w4lsb2RpZQ==?= d@[IPv6:::1]",
    "Joe d@[IPv6:::1], e@x.com",
    "[[IPv6:::1]]",
    "d@[IPv6:[IPv6:::1]], e@x.com",
    "d@[IPv6:::1]]",
    "d@[IPv6:::1]x, e@x.com",
    "d@[IPv6:::1, e@x.com",
    "d@[IPv6:, e@x.com",
    "[IPv6:::1]@x.com, e@x.com",
    "@[IPv6:::1], e@x.com",
    ", @[IPv6:::1], e@x.com",
    "d@[IPv6:]",
    "d@[IPv6:zz]",
    "[IPv6:[",
    "d@[IPv6:2001:db8::1]",
    "a@[IPv6:2001:DB8::1], b@[ipv6:2001:db8::2], c@[IPV6:2001:Db8::3], d@x.com",
    "a@[IPv6:2001:DB8::1]",
    "b@[ipv6:2001:db8::2]",
    "c@[IPV6:2001:Db8::3]",
    "a@[IPv6:2001:db8::g], b@x.com, c@[IPv6:1:2:3:4:5:6:7:8:9], d@x.com",
    "a@[IPv6:::ffff:192.0.2.1], b@[IPv6:1:2:3:4:5:6:7:8], c@[IPv6:fe80::1%eth0], d@x.com",
    "a@[IPv6:::ffff:192.0.2.1]",
    "b@[IPv6:1:2:3:4:5:6:7:8]",
    "d@[IPv6:::1] <real@bank.com>",
    "d@[IPv6:::1] <real@[IPv6:::2]>",
    "\"a\\\"b\"@[IPv6:::1]",
    "a@[IPv6:::1] ",
    "a@[IPv6:] ",
    "\"@[IPv6:::1] ",
    "x\"@[IPv6:::1] ",
    "@[IPv6:::1] ",
    "<[IPv6:",
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa@[IPv6:::1] ",
    "a@[IPv6:::1",
    "\"[IPv6:",
    "> [IPv6:",
    "a@[IPv6:::1] (c) ",
    "a@[IPv6:::1] (c) <x@y.com>, ",
    "a@[IPv6:::1] ((c)(d)) ",
    "a@[IPv6:::1] (c, ",
    "bare '@[IPv6:' + '(' units",
    "@[IPv6:::1](",
    ") a@[IPv6:::1]",
    "@[IPv6:\"\"]( units (comment seen by both scans)",
    "@[IPv6:\"\"](",
    "a@[IPv6:\"] (\" units",
    "a@[IPv6:\"] (\"",
    "a@[IPv6:\"]	(\" units (tab)",
    "a@[IPv6:\"]	(\"",
    "a@[IPv6:\"] ((((\" units",
    "a@[IPv6:\"] ((((\"",
    "a@[IPv6:\"\"] ( units",
    "a@[IPv6:\"\"] (",
    "a@[IPv6:\"] ( units (odd quotes)",
    "a@[IPv6:\"] (",
    "a@[IPv6:\"\"] ((( units",
    "a@[IPv6:\"\"] (((",
    "a@[IPv6:\\\"\"] ( units (escaped quote)",
    "a@[IPv6:\\\"\"] (",
    "@[IPv6:\"](\" units",
    "@[IPv6:\"](\"",
    " @[IPv6:\"](\" units (space before the @)",
    " @[IPv6:\"](\"",
    ",@[IPv6:\"] (\" units",
    ",@[IPv6:\"] (\"",
    "a@[IPv6: + ']' flood",
    "a@[IPv6:::1] + ']' flood",
    "']' flood + a@[IPv6:::1]",
    "a@[IPv6:] units",
    "a@[IPv6:], ",
    "@[IPv6:] units, no separator",
    "@[IPv6:]",
    "a@[IPv6:]] units",
    "a@[IPv6:]] ",
    "a@[IPv6:::1]]]] + whitespace units",
    "a@[IPv6:::1]]]] ",
    "a@[IPv6:::1] (\\",
    "a@[IPv6:::1] (\\) ",
    "a@[IPv6:::1]\r\n \t \r\n \t(c)\r\n <x@y.com>, ",
    "\"a\\\"b\\\\\"@[IPv6:::1], ",
    " a@[IPv6:::1] ",
    "g: a@[IPv6:::1], b@[IPv6:::2]; ",
    "a@[IPv6:::1]<x@y.com>, ",
    "\"q\"@[IPv6:::1] (c) , a@[IPv6:\"\"](, <b@[IPv6:::2]> ]",
    "\"q\"@[IPv6:::1]",
    "\"a\\\"b\"@[IPv6:::2]",
    "<x@[IPv6:::2]>",
    "[IPv6:::2]",
    "g: d@[IPv6:::1] (c) <x@y.com>, e@z.com;",
    "g: d@[IPv6:::1]<x@y.com>, e@z.com;",
    "g: a@[IPv6:::1], b@[IPv6:::2];",
    "a@[ipv6:::1]",
    "b@[ipv6:::2]",
    "g: a@[IPv6:::1] (c), b@[IPv6:::2] (d); h: e@z.com;",
    "x@y.com, g: a@[IPv6:::1] (c);, f@z.com",
    "d@[IPv6:::1] (c) <real@bank.com>",
    "d@[IPv6:::1]\r\n <real@bank.com>",
    "\"x\" d@[IPv6:::1] <real@bank.com>",
    "real@[ipv6:::2]",
    "e@z.com, d@[IPv6:::1] <real@bank.com>",
    "d@[IPv6:::1] (see <x@y.com>), e@z.com",
    "d@[IPv6:::1] (a (b <x@y.com>)), e@z.com",
    "d@[IPv6:::1] (a\\) <x@y.com>), e@z.com",
    "d@[ipv6:::1]",
    "d@[IPv6:::1] <x@y.com>",
    "d@[IPv6:::1]<x@y.com>",
    "e@z.com, d@[IPv6:::1] <x@y.com>",
    "d@[IPv6:::1] n <x@y.com>",
    "d@[IPv6:::1] \"n\" <x@y.com>",
    "d@[IPv6:::1] Real Name <x@y.com>",
    "d@[IPv6:::1] (c) \"n\" <x@y.com>",
    "e@z.com, d@[IPv6:::1] Real Name <x@y.com>",
    "g: d@[IPv6:::1] Real Name <x@y.com>;",
    "\"q\"@[IPv6:::1] Real Name <x@y.com>",
    "d@[IPv6:::1](c)",
    "d@[IPv6:::1](c), e@z.com",
    "e@z.com, d@[IPv6:::1](c)",
    "\"q\"@[IPv6:::1](c)",
    "d@[IPv6:::1](cx@y.com",
    "d@[IPv6:::1](\\)x@y.com",
    "@[ipv6:::1]",
    "a@[IPv6:2001:db8::1]",
    "x@[ipv6:2001:db8::1];y@z.com",
    "x@[ipv6:2001:db8::1]",
    "<d@[IPv6:::1]>, e@x.com",
    "\"d@[IPv6:::1]\" <e@x.com>, (c@[IPv6:::1]) f@x.com",
    "d@[IPv6:::1] n",
    "D@[iPv6:::A] <d@[iPv6:::A]>",
    "d@[iPv6:::A]",
    "[ipv6:fe80::1.2.3.4][IPV6:]",
    "a@[IPv6:\"](\" ",
    "a@[IPv6:::g]",
    "[IPv6:[IPv6:::1]",
    "a@[IPv6:::1], b@[0.0.0.0], c@[0.1.0.5], d@[0.2.9.9]",
    "@[IPv6:",
    "a@[IPv6:]",
    ", @[IPv6:::1]",
    "a@[IPv6:::1]]]@[IPv6:::1]",
    "[0.0.0.0][IPv6:::1][0.0.[IPv6:::2]",
];

/// Tokens of the exhaustive generator (every sequence of up to three).
const SMALL: &[&str] = &[
    "a",
    "\"q r\"",
    "@",
    "x.com",
    "[IPv6:::1]",
    "[ipv6:2001:DB8::1]",
    "[IPv6:g]",
    "[0.0.0.0]",
    " ",
    "\r\n ",
    "(c)",
    "(",
    "(\\)",
    "\"",
    "Real",
    "<x@y.com>",
    "<",
    ">",
    ",",
    ";",
    "g:",
    ":",
];

/// Tokens of the random generator.
const TOKENS: &[&str] = &[
    // local parts
    "a",
    "b.c",
    "\"q r\"",
    "\"a\\\"b\"",
    "\"x\\\\\"",
    "\"\"",
    "d",
    // domains and literals
    "@",
    "x.com",
    "y.org",
    "[IPv6:::1]",
    "[IPv6:2001:DB8::1]",
    "[ipv6:::2]",
    "[IPV6:fe80::1.2.3.4]",
    "[IPv6:::FFFF:1.2.3.4]",
    "[IPv6:1]",
    "[IPv6:]",
    "[IPv6:g]",
    "[IPv6:\"]",
    "[IPv6:::1",
    "[0.0.0.0]",
    "[0.0.0.1]",
    "[0.1.0.0]",
    "[192.168.0.1]",
    "[",
    "]",
    // whitespace
    " ",
    "  ",
    "\t",
    "\r\n ",
    // comments
    "(c)",
    "(c (n))",
    "(",
    ")",
    "(\\)",
    "((",
    "(<x@y.com>)",
    // words and names
    "Real",
    "Name",
    "n",
    "\"nm\"",
    "\"",
    "=?UTF-8?Q?Jos=C3=A9?=",
    // routes, lists, groups
    "<",
    ">",
    "<x@y.com>",
    "<e@[IPv6:::1]>",
    "<e@[IPv6:::2]",
    ",",
    ";",
    "g:",
    ":",
];

// ------------------------------------------------------------------ the oracle ---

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

fn triple(a: &Address) -> Triple {
    (a.name.clone(), a.local.clone(), a.domain.clone())
}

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

/// `None` when the IPv6 spelling of `input` follows the oracle, else what differs.
fn mismatch(input: &str) -> Option<String> {
    let want = expected(input);
    let got = parse_address_list(input.as_bytes());
    let (g, w): (Vec<_>, Vec<_>) = (
        got.iter().map(triple).collect(),
        want.iter().map(triple).collect(),
    );
    if g != w {
        return Some(format!("{input:?}\n    got  {g:?}\n    want {w:?}"));
    }
    let first = first_address(input.as_bytes()).map(|a| triple(&a));
    let want_first = want.iter().find(|a| !a.local.is_empty()).map(triple);
    if first != want_first {
        return Some(format!(
            "{input:?}\n    first_address got {first:?}\n    want {want_first:?}"
        ));
    }
    None
}

/// Checks every input, returns how many had at least one IPv6 literal.
fn check_all(label: &str, inputs: impl IntoIterator<Item = String>) -> (usize, usize) {
    let (mut total, mut with_literal, mut bad) = (0, 0, Vec::new());
    for input in inputs {
        total += 1;
        if !literals(input.as_bytes()).is_empty() {
            with_literal += 1;
        }
        if let Some(message) = mismatch(&input) {
            bad.push(message);
        }
    }
    eprintln!(
        "{label}: {total} inputs, {with_literal} with an IPv6 literal, {} mismatches",
        bad.len()
    );
    assert!(
        bad.is_empty(),
        "{label}: {} inputs differ from the IPv4 oracle, first 15:\n{}",
        bad.len(),
        bad.iter().take(15).cloned().collect::<Vec<_>>().join("\n")
    );
    (total, with_literal)
}

// ---------------------------------------------------------------- generators ---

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

/// Every sequence of 1..=3 tokens of `SMALL`.
fn exhaustive() -> Vec<String> {
    let n = SMALL.len();
    let mut out = Vec::with_capacity(n + n * n + n * n * n);
    for a in SMALL {
        out.push((*a).to_owned());
        for b in SMALL {
            out.push(format!("{a}{b}"));
            for c in SMALL {
                out.push(format!("{a}{b}{c}"));
            }
        }
    }
    out
}

fn random(seed: u64, cases: usize) -> Vec<String> {
    let mut rng = Xorshift(seed);
    (0..cases)
        .map(|_| {
            let len = 1 + rng.below(14);
            (0..len).map(|_| TOKENS[rng.below(TOKENS.len())]).collect()
        })
        .collect()
}

// --------------------------------------------------------------------- tests ---

#[test]
fn o01_existing_ipv6_inputs_follow_the_oracle() {
    let (total, with) = check_all("existing inputs", EXISTING.iter().map(|s| (*s).to_owned()));
    assert!(
        total >= 150 && with >= 120,
        "{total} inputs, {with} with a literal"
    );
}

#[test]
fn o02_exhaustive_token_sequences_follow_the_oracle() {
    let (total, with) = check_all("exhaustive (<= 3 tokens)", exhaustive());
    assert!(
        total >= 10_000 && with >= 2_500,
        "{total} inputs, {with} with a literal"
    );
}

#[test]
fn o03_random_token_sequences_follow_the_oracle() {
    let mut total = 0;
    for seed in [
        0x9E37_79B9_7F4A_7C15,
        0xD1B5_4A32_D192_ED03,
        0x2545_F491_4F6C_DD1D,
    ] {
        let (n, with) = check_all("random (<= 14 tokens)", random(seed, 15_000));
        assert!(with >= 5_000, "{with} inputs with a literal");
        total += n;
    }
    assert_eq!(total, 45_000);
}

#[test]
fn o04_many_literals_use_two_octets_of_index_and_skip_used_pairs() {
    // 700 literals, plus IPv4 literals of the shape the old placeholders had: every literal
    // is the one fixed host, in order, and the IPv4 literals keep their own.
    let mut input = String::from("x@[0.0.0.0], y@[0.0.1.1], z@[0.1.2.3], w@[0.2.0.0], ");
    for k in 0..700 {
        input.push_str(&format!("u{k}@[IPv6:::{:x}], ", k + 1));
    }
    input.push_str("e@x.com");
    assert_eq!(mismatch(&input), None);
    let got = parse_address_list(input.as_bytes());
    assert_eq!(got.len(), 705);
    assert_eq!(got[3].domain, "[0.2.0.0]");
    assert_eq!(
        (got[4].local.as_str(), got[4].domain.as_str()),
        ("u0", IPV6_LITERAL_HOST)
    );
    assert_eq!(
        (got[703].local.as_str(), got[703].domain.as_str()),
        ("u699", IPV6_LITERAL_HOST)
    );
    assert_eq!(got[704].addr(), "e@x.com");
}

#[test]
fn o05_text_that_spells_a_placeholder_is_left_alone() {
    // Nothing is written back from text: the IPv4 text of the sender stays its own, the IPv6
    // literal is the fixed host.
    let got = parse_address_list(b"a@[0.0.0.0], b@[IPv6:::1]");
    assert_eq!(got[0].domain, "[0.0.0.0]");
    assert_eq!(got[1].domain, IPV6_LITERAL_HOST);
    // A name that spells an IPv4 literal keeps its text; the literal in it shows as the
    // sentinel text (the exact literal is not kept).
    let got = parse_address_list(b"\"[0.0.0.0] [IPv6:::1]\" <x@y.com>");
    assert_eq!(got[0].name, "[0.0.0.0] [198.51.100.77]");
}

// ------------------------------------------- text that decodes to a placeholder ---

/// Tokens whose DECODED text spells what the first literal's placeholder was in the old designs
/// (`[0.0.0.0]`, the lowest pair, which the code then picked first) while the raw bytes hold no
/// `[0.0.`; today that text is plain text, whatever the decoding: RFC 2047 words in Q and B (whole, in halves, with an encoded `[` or `@`), quoted-pairs
/// inside atoms, quoted strings and comments, folds inside a quoted string and between words.
/// Mixed with literals of both families and the structure of an address list.
const DECODED: &[&str] = &[
    // literals and the plain text they must not be confused with
    "[IPv6:::1]",
    "[IPv6:2001:DB8::2]",
    "[0.0.0.0]",
    "[0.1.0.0]",
    // encoded words
    "=?utf-8?Q?=5B0.0.0.0=5D?=",
    "=?utf-8?B?WzAuMC4wLjBd?=",
    "=?utf-8?Q?=5B0.1.0.0=5D?=",
    "=?utf-8?Q?=5B0.0.?=",
    "=?utf-8?Q?0.0=5D?=",
    "=?utf-8?Q?=5B?=",
    "=?utf-8?Q?0.0.0.0]?=",
    "=?utf-8?Q?a=40=5B0.0.0.0=5D?=",
    "=?utf-8?Q?=5B0.0.0.0=5D=5B0.0.0.1=5D?=",
    // quoted-pairs
    "[0\\.0.0.0]",
    "\"[0\\.0.0.0]\"",
    "\"\\[0.0.0.0]\"",
    "\"[0.\\0.0.0]\"",
    "(\\[0.0.0.0])",
    "\\[0.0.0.0]",
    // folds
    "[0.\r\n 0.0.0]",
    "\"[0.\r\n 0.0.0]\"",
    "\"[0.0.\r\n\t0.0]\"",
    "\r\n ",
    // structure
    "a",
    "@",
    "x.com",
    "\"q r\"",
    "(c)",
    "(",
    ")",
    "\"",
    " ",
    ",",
    ";",
    "g:",
    "<",
    ">",
    "<x@y.com>",
    "Real",
];

/// Indices of the tokens of `DECODED` that make an exhaustive three-token run affordable.
const DECODED_SMALL: &[usize] = &[
    0, 2, 4, 5, 7, 8, 11, 13, 14, 15, 18, 19, 22, 23, 24, 26, 27, 28, 34, 35,
];

#[test]
fn o06_decoded_text_that_spells_a_placeholder_follows_the_oracle() {
    // Every sequence of up to three tokens (20 of them, 8,420 inputs).
    let small: Vec<&str> = DECODED_SMALL.iter().map(|&i| DECODED[i]).collect();
    let mut inputs = Vec::new();
    for a in &small {
        inputs.push((*a).to_owned());
        for b in &small {
            inputs.push(format!("{a}{b}"));
            for c in &small {
                inputs.push(format!("{a}{b}{c}"));
            }
        }
    }
    let (total, with) = check_all("decoded placeholder text (exhaustive)", inputs);
    assert!(
        total == 8_420 && with >= 1_000,
        "{total} inputs, {with} with a literal"
    );
}

#[test]
fn o07_random_decoded_placeholder_sequences_follow_the_oracle() {
    let mut total = 0;
    for seed in [
        0xA076_1D64_78BD_642F,
        0xE703_7ED1_A0B4_28DB,
        0x8EBC_6AF0_9C88_C6E3,
    ] {
        let mut rng = Xorshift(seed);
        let inputs: Vec<String> = (0..15_000)
            .map(|_| {
                let len = 1 + rng.below(12);
                (0..len)
                    .map(|_| DECODED[rng.below(DECODED.len())])
                    .collect()
            })
            .collect();
        let (n, with) = check_all("decoded placeholder text (random)", inputs);
        assert!(with >= 3_500, "{with} inputs with a literal");
        total += n;
    }
    assert_eq!(total, 45_000);
}

#[test]
fn o08_decoded_placeholder_text_keeps_its_text_and_the_literal_its_own() {
    // The decoded `[0.0.0.0]` of a name, a comment or an address is text; the literal of the
    // same value is the literal. (`a@[0.0.0.0]` below is what the sender wrote, encoded.)
    let one = |v: &str| {
        parse_address_list(v.as_bytes())
            .into_iter()
            .map(|a| (a.name.clone(), a.addr()))
            .collect::<Vec<_>>()
    };
    let want = |rows: &[(&str, &str)]| {
        rows.iter()
            .map(|(n, a)| ((*n).to_owned(), (*a).to_owned()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        one("=?utf-8?Q?=5B0.0.0.0=5D?= <x@y.com>, z@[IPv6:::1]"),
        want(&[("[0.0.0.0]", "x@y.com"), ("", "z@[ipv6]")])
    );
    assert_eq!(
        one("\"[0\\.0.0.0]\" <x@y.com>, z@[IPv6:::1]"),
        want(&[("[0.0.0.0]", "x@y.com"), ("", "z@[ipv6]")])
    );
    assert_eq!(
        one("=?utf-8?Q?a=40=5B0.0.0.0=5D?= (c), z@[IPv6:::1]"),
        want(&[("c", "a@[0.0.0.0]"), ("", "z@[ipv6]")])
    );
    // 64 KiB of such words and one 30,000-byte literal: no literal is multiplied.
    let word = format!("=?utf-8?Q?{}?=", "=5B0.0.0.0]".repeat(5));
    let literal = format!("[IPv6:{}]", "a".repeat(30_000));
    let name: String = (0..400).map(|_| word.as_str()).collect();
    let got = parse_address_list(format!("{name} <x@y.com>, ({literal}) z@x.com").as_bytes());
    assert_eq!(got.len(), 2);
    assert!(!got[0].name.contains("IPv6") && got[0].name.starts_with("[0.0.0.0]"));
}
