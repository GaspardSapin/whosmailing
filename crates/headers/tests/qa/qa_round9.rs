//! QA-10 adversarial suite of the round-9 design (`f61dd99`): every bare `[IPv6:...]` literal is
//! swapped BEFORE parsing for a fixed IPv4 sentinel (`[198.51.100.77]` for a valid body,
//! `[198.51.100.256]` for an invalid one), the host of an address that carries the valid sentinel
//! becomes `[ipv6]` (`IPV6_LITERAL_HOST`), and nothing is ever written back from text.
//!
//! Black box, public API only, deterministic, no proptest. The invariants under attack:
//!
//! 1. no address gets a host the sender did not write for it, and `[ipv6]` appears only for an
//!    address whose OWN host was a valid IPv6 literal or the sentinel itself;
//! 2. no name gets another mailbox's text, and no name ever holds `[ipv6]`;
//! 3. values without `[IPv6:` behave as plain text, linear time, no panic.
//!
//! The older suites check "no invented domain" with a GLOBAL test (`[ipv6]` is fine when the
//! input holds a literal anywhere, `qa_round7.rs`) or not at all (`qa_round8.rs` still looks for
//! the old `[ipv6:` prefix, which no domain has any more). This suite attributes every result to
//! its own mailbox: each mailbox of a generated header has a unique local part `u<i>` and a unique
//! marker `m<i>x` in its name, so a host or a name that moved to another mailbox is visible.
//!
//! | Test | What it attacks |
//! |---|---|
//! | `f01` | exact host of 39 spellings of a host: literals in every case, mapped, invalid, zone ids, the sentinels spelled by the sender (valid, invalid, neighbours `.76` / `.78`, leading zeros, trailing dot, spaces) |
//! | `f02` | the sentinel spelled by the sender in every position (name, comment, local part, encoded words Q / B / UTF-16 / UTF-7 / split, the old R8-1 payload) next to real literals: each address keeps its own host, each name its own text |
//! | `f03` | 12,000 generated headers (2 to 6 mailboxes, three shapes, groups, forging name tokens), per-mailbox attribution of host, local part and name, and `parse(addr())` is a fixed point |
//! | `f04`, `f05` | differential against the IPv4 spelling with independent stand-ins: 31 structure templates x 24 shapes, and 3 x 8,000 random token sequences |
//! | `f06` | 1 to 1,024 mailboxes, each with a literal in the name and another in the host |
//! | `f07` | the value cut by the 64 KiB cap inside a literal at every phase |
//! | `f08` | near-miss literals (`[IPv6:::1`, `[IPv6:g]`, `[IPv6 :::1]` ...) behave as the same text without `IPv6` |
//! | `f09` | `[ipv6]` through the helpers (`registrable`, `is_suspicious`, `display_*`, `canonical_host`) |
//! | `f10` | work stays linear on 64 KiB values, including the 2.3x growth of the rewrite (`[IPv6:]` floods) |
//! | `r1`, `r2a`, `r2b`, `r3`, `r4` | former defects R9-1..R9-4 with the round-10 rules asserted, none `#[ignore]`d: `[ipv6]` spelled by the sender relabels only their own address, the 320-byte cap counts the address as returned, a name equal to `local@[ipv6]` is dropped, a rewritten value drops a local part that holds sentinel text |
//! | `g01`..`g10` | round 10 (`701ee2a`): `g01` 800+ headers where a hostile mailbox (sentinel text, literals, names that are other addresses, decoded hosts) sits next to clean ones, each result equal to the pieces judged one by one; `g02` the drop rule only looks at the local part of a rewritten value (near-miss texts, names, comments, group names, non-rewritten values, a grid against the oracle); `g03`, `g04`, `g05` the 320-byte cap on the returned address for 10 hosts x 46 local lengths x 3 shapes, the 64-byte slack with up to 120 trailing dots, and 6,000 random over-long shapes; `g06`, `g07`, `g10` decoded `[IPv6:...]` hosts (13 spellings x 6 tag cases x 32 bodies, neighbours, junk glued to the host); `g08` 24,000 random sequences against the oracle with the round-10 tokens; `g09` linear time of the new paths |
//!
//! Not testable black-box without `unsafe` (the workspace denies it): "a value without `[IPv6:`
//! does not allocate". The unit test `address.rs` (`Cow::Borrowed`) covers it.

use std::net::Ipv6Addr;
use std::time::{Duration, Instant};
use whosmailing_headers::{
    Address, IPV6_LITERAL_HOST, MAX_ADDRESSES, MAX_HEADER_BYTES, canonical_host, display_host,
    first_address, is_suspicious_host, parse_address_list, registrable_domain,
};

const SENTINEL_VALID: &str = "[198.51.100.77]";
const SENTINEL_INVALID: &str = "[198.51.100.256]";

// ------------------------------------------------------------------ helpers ---

fn list(v: &str) -> Vec<Address> {
    parse_address_list(v.as_bytes())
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

fn shorten(s: &str) -> String {
    if s.len() > 200 {
        let cut = (0..=200)
            .rev()
            .find(|&i| s.is_char_boundary(i))
            .unwrap_or(0);
        format!("{}... ({} bytes)", &s[..cut], s.len())
    } else {
        s.to_owned()
    }
}

/// Standard base64 (RFC 4648, padded) for RFC 2047 B words.
fn b64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().fold(0_u32, |n, &b| n << 8 | u32::from(b)) << (8 * (3 - chunk.len()));
        for i in 0..=chunk.len() {
            out.push(char::from(T[((n >> (18 - 6 * i)) & 63) as usize]));
        }
        for _ in chunk.len()..3 {
            out.push('=');
        }
    }
    out
}

/// Q-encodes `text`: every byte outside `[A-Za-z0-9]` becomes `=XX`.
fn q_all(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                char::from(b).to_string()
            } else {
                format!("={b:02X}")
            }
        })
        .collect()
}

/// `text` as a Q payload of UTF-16BE: a NUL byte before every character.
fn utf16be_q(text: &str) -> String {
    text.chars().map(|c| format!("=00{c}")).collect()
}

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

// ------------------------------------------ the IPv4-spelling oracle (own stand-ins) ---

/// IPv4 literals that stand for IPv6 literals in the oracle input: one for every literal whose
/// body is a valid IPv6 address, one for every other. Same lengths as the crate's sentinels,
/// different digits; no oracle input may contain them or the sentinels.
const STAND_VALID: &str = "[100.64.100.77]";
const STAND_INVALID: &str = "[100.64.100.255]";

fn ipv4_spelling(input: &str) -> String {
    assert!(
        !input.contains("[100.64.100."),
        "the oracle needs that text for itself: {input:?}"
    );
    let (mut out, mut from) = (String::new(), 0);
    for (start, end) in literals(input.as_bytes()) {
        out.push_str(&input[from..start]);
        let valid = input[start + 6..end - 1].parse::<Ipv6Addr>().is_ok();
        out.push_str(if valid { STAND_VALID } else { STAND_INVALID });
        from = end;
    }
    out.push_str(&input[from..]);
    out
}

/// What the IPv6 spelling must give: the IPv4 result with the host of the valid stand-in mapped
/// to `[ipv6]`, the addresses of the invalid stand-in dropped, and the stand-in text left in a
/// name or a local part shown as the crate's sentinel text.
fn expected(input: &str) -> Vec<Address> {
    let back = |text: &str| {
        text.replace(STAND_VALID, SENTINEL_VALID)
            .replace(STAND_INVALID, SENTINEL_INVALID)
    };
    // Round 10: a rewritten value drops a mailbox whose local part holds sentinel text; an IPv6
    // host that only exists after decoding is mapped like a raw one; a name equal to the
    // returned address is dropped.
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
        // A sender who spells the valid sentinel (or `[ipv6]`) relabels their own address too.
        let domain = if a.domain == STAND_VALID || a.domain == SENTINEL_VALID || ipv6_host {
            IPV6_LITERAL_HOST.to_owned()
        } else {
            a.domain
        };
        let mut name = back(&a.name);
        if domain == IPV6_LITERAL_HOST
            && [domain.as_str(), SENTINEL_VALID]
                .iter()
                .any(|host| name.to_lowercase() == format!("{local}@{host}"))
        {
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

fn mismatch(input: &str) -> Option<String> {
    mismatch_names(input, true)
}

/// With `names == false` the display names are not compared (a literal INSIDE a wide-charset
/// word decodes to different garbage for different stand-in digits).
fn mismatch_names(input: &str, names: bool) -> Option<String> {
    let strip = |mut v: Vec<Address>| {
        if !names {
            v.iter_mut().for_each(|a| a.name.clear());
        }
        v
    };
    let want = strip(expected(input));
    let got = strip(parse_address_list(input.as_bytes()));
    if got != want {
        return Some(format!("{input:?}\n    got  {got:?}\n    want {want:?}"));
    }
    let first = first_address(input.as_bytes()).map(|a| strip(vec![a]).remove(0));
    let want_first = want.iter().find(|a| !a.local.is_empty()).cloned();
    if first != want_first {
        return Some(format!(
            "{input:?}\n    first_address got {first:?}\n    want {want_first:?}"
        ));
    }
    None
}

fn check_all(label: &str, inputs: impl IntoIterator<Item = String>) -> usize {
    let (mut total, mut bad) = (0, Vec::new());
    for input in inputs {
        total += 1;
        if let Some(message) = mismatch(&input) {
            bad.push(shorten(&message));
        }
    }
    eprintln!("{label}: {total} inputs, {} mismatches", bad.len());
    assert!(
        bad.is_empty(),
        "{label}: {} of {total} inputs differ from the IPv4 oracle, first 10:\n{}",
        bad.len(),
        bad.iter().take(10).cloned().collect::<Vec<_>>().join("\n")
    );
    total
}

// ------------------------------------------------------------------- timing ---

const SMALL: usize = 4 * 1024;
const RUNS: usize = 7;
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

/// `head` + `unit` repeated a whole number of times + `tail`, at most `n` bytes (ASCII units).
fn whole_units(head: &str, unit: &str, tail: &str, n: usize) -> Vec<u8> {
    let room = n.saturating_sub(head.len() + tail.len());
    let count = (room / unit.len()).max(1);
    format!("{head}{}{tail}", unit.repeat(count)).into_bytes()
}

fn nonlinear(label: &str, head: &str, unit: &str, tail: &str) -> Option<String> {
    let small = whole_units(head, unit, tail, SMALL);
    let large = whole_units(head, unit, tail, MAX_HEADER_BYTES);
    let (ts, tl) = (best(&small), best(&large));
    let ratio = tl.as_secs_f64() / ts.max(FLOOR).as_secs_f64();
    eprintln!(
        "{label}: {} B {ts:?} -> {} B {tl:?} (ratio {ratio:.1})",
        small.len(),
        large.len()
    );
    (ratio > MAX_RATIO || tl > time_cap()).then(|| {
        format!(
            "{label}: {} B {ts:?} -> {} B {tl:?}, ratio {ratio:.1} (max {MAX_RATIO}, cap {:?})",
            small.len(),
            large.len(),
            time_cap()
        )
    })
}

// ---------------------------------------------------------- f01: exact hosts ---

/// `(host as written, domain returned)`; `None` = the address is dropped.
const HOSTS: &[(&str, Option<&str>)] = &[
    // valid literals, every spelling: one fixed host
    ("[IPv6:::1]", Some("[ipv6]")),
    ("[IPV6:::1]", Some("[ipv6]")),
    ("[ipv6:::1]", Some("[ipv6]")),
    ("[iPv6:2001:DB8::ABCD]", Some("[ipv6]")),
    (
        "[IPv6:2001:0db8:0000:0000:0000:ff00:0042:8329]",
        Some("[ipv6]"),
    ),
    ("[IPv6:::ffff:1.2.3.4]", Some("[ipv6]")),
    ("[IPv6:64:ff9b::192.0.2.33]", Some("[ipv6]")),
    ("[IPv6:::]", Some("[ipv6]")),
    ("[IPv6:1:2:3:4:5:6:7:8]", Some("[ipv6]")),
    // invalid bodies, zone ids, broken brackets: dropped
    ("[IPv6:fe80::1%eth0]", None),
    ("[IPv6:1:2:3]", None),
    ("[IPv6:1:2:3:4:5:6:7:8:9]", None),
    ("[IPv6:12345::1]", None),
    ("[IPv6:::ffff:1.2.3.256]", None),
    ("[IPv6:]", None),
    ("[IPv6:::g]", None),
    ("[IPv6:::1", None),
    ("IPv6:::1]", None),
    // the sentinels spelled by the sender: the valid one is the sender's own IPv6 label, the
    // invalid one is dropped like any other invalid literal, neighbours are ordinary IPv4 hosts
    ("[198.51.100.77]", Some("[ipv6]")),
    ("[198.51.100.77].", Some("[ipv6]")),
    (" [198.51.100.77] ", Some("[ipv6]")),
    ("[198.51.100.256]", None),
    ("[198.51.100.76]", Some("[198.51.100.76]")),
    ("[198.51.100.78]", Some("[198.51.100.78]")),
    ("[198.51.100.7]", Some("[198.51.100.7]")),
    ("[198.51.100.770]", None),
    ("[198.51.100.077]", None),
    ("[198.051.100.77]", None),
    ("[198.51.100.77.1]", None),
    ("[198.51.100]", None),
    ("[ 198.51.100.77]", None),
    // ordinary hosts untouched
    ("x.com", Some("x.com")),
    ("X.COM.", Some("x.com")),
    ("[10.0.0.1]", Some("[10.0.0.1]")),
    ("[0.0.0.0]", Some("[0.0.0.0]")),
    ("[255.255.255.255]", Some("[255.255.255.255]")),
    ("[198.51.100.77x]", None),
    ("ipv6", Some("ipv6")),
    ("ipv6.example", Some("ipv6.example")),
    ("[IPv4:1.2.3.4]", None),
];

#[test]
fn f01_every_host_spelling_gets_exactly_its_own_domain() {
    for &(host, domain) in HOSTS {
        for shape in [
            "u@{H}",
            "<u@{H}>",
            "N <u@{H}>",
            "\"N\" <u@{H}>",
            "u@{H} (N)",
            "g: u@{H};",
        ] {
            let text = shape.replace("{H}", host);
            let others = "n@[10.0.0.1], m@[IPv6:::9], k@x.com";
            for input in [
                text.clone(),
                format!("{text}, {others}"),
                format!("{others}, {text}"),
                format!("{others}, {text}, {others}"),
            ] {
                let got = list(&input);
                let mine: Vec<&Address> = got.iter().filter(|a| a.local == "u").collect();
                match domain {
                    Some(d) => assert_eq!(
                        mine.iter().map(|a| a.domain.as_str()).collect::<Vec<_>>(),
                        [d],
                        "{input:?} -> {got:?}"
                    ),
                    None => assert!(mine.is_empty(), "{input:?} must drop u: {got:?}"),
                }
                // The neighbours keep exactly their own hosts, in order.
                let rest: Vec<(&str, &str)> = got
                    .iter()
                    .filter(|a| a.local != "u")
                    .map(|a| (a.local.as_str(), a.domain.as_str()))
                    .collect();
                let times = input.matches(others).count();
                let want: Vec<(&str, &str)> = std::iter::repeat_n(
                    [("n", "[10.0.0.1]"), ("m", "[ipv6]"), ("k", "x.com")],
                    times,
                )
                .flatten()
                .collect();
                assert_eq!(rest, want, "{input:?}");
            }
        }
    }
}

// ------------------------------------------- f02: the sentinel written by the sender ---

#[test]
fn f02_a_sender_who_spells_the_sentinel_only_relabels_their_own_address() {
    let s = SENTINEL_VALID;
    let q = format!("=?utf-8?Q?{}?=", q_all(s));
    let b = format!("=?utf-8?B?{}?=", b64(s.as_bytes()));
    let l1 = format!("=?iso-8859-1?Q?{}?=", q_all(s));
    let w16 = format!("=?utf-16be?Q?{}?=", utf16be_q(s));
    let w7 = "=?utf-7?Q?+AFs-198.51.100.77+AF0-?=".to_owned();
    let split = format!(
        "=?utf-8?Q?{}?= =?utf-8?Q?{}?=",
        q_all(&s[..7]),
        q_all(&s[7..])
    );
    let folded = format!(
        "=?utf-8?Q?{}?=\r\n =?utf-8?B?{}?=",
        q_all(&s[..4]),
        b64(&s.as_bytes()[4..])
    );
    // The old R8-1 payload (a literal inside a UTF-16 word shifts its pairs), forging the
    // sentinel text instead of a placeholder.
    let payload = format!("=?utf-16be?Q?[IPv6:::0]Z{}?=", utf16be_q(s));
    let words = [q, b, l1, w16, w7, split, folded, payload];
    for word in &words {
        // As a name: the name is the decoded text, the address keeps its own host.
        for shape in [
            "{W} <a@x.com>",
            "a@x.com ({W})",
            "\"q\" <a@x.com> ({W})",
            "{W} <a@[IPv6:::1]>",
            "g: {W} <a@x.com>;",
        ] {
            let text = shape.replace("{W}", word);
            let input = format!("z@[IPv6:::2], {text}, y@[10.1.1.1]");
            let got = list(&input);
            let a = got
                .iter()
                .find(|a| a.local == "a")
                .unwrap_or_else(|| panic!("{input:?} lost a: {got:?}"));
            let own = if shape.contains("a@[IPv6") {
                "[ipv6]"
            } else {
                "x.com"
            };
            assert_eq!(a.domain, own, "{input:?}");
            assert!(!a.name.contains("[ipv6"), "{input:?} name {:?}", a.name);
            let doms: Vec<_> = got.iter().map(|a| a.domain.as_str()).collect();
            assert_eq!(doms, ["[ipv6]", own, "[10.1.1.1]"], "{input:?}");
        }
    }
    // Plain ASCII spellings.
    let got = list("n <a@x.com>, \"[198.51.100.77]\" <b@y.com>, c@[198.51.100.77], d@[IPv6:::1]");
    let view: Vec<(&str, &str, &str)> = got
        .iter()
        .map(|a| (a.name.as_str(), a.local.as_str(), a.domain.as_str()))
        .collect();
    assert_eq!(
        view,
        [
            ("n", "a", "x.com"),
            ("[198.51.100.77]", "b", "y.com"),
            ("", "c", "[ipv6]"),
            ("", "d", "[ipv6]")
        ]
    );
    // The text of a literal in a name is the SENTINEL text, never `[ipv6]`.
    let got = list("\"x [IPv6:::1] y [IPv6:1:2:3]\" <a@x.com>");
    assert_eq!(got[0].name, "x [198.51.100.77] y [198.51.100.256]");
}

// ---------------------------------------------- f03: per-mailbox attribution fuzz ---

/// `(host as written, domain expected)`; `None` = the mailbox is dropped.
const FUZZ_HOSTS: &[(&str, Option<&str>)] = &[
    ("x.com", Some("x.com")),
    ("sub.y.co.uk", Some("sub.y.co.uk")),
    ("[10.0.0.1]", Some("[10.0.0.1]")),
    ("[IPv6:::1]", Some("[ipv6]")),
    ("[iPv6:2001:DB8::1]", Some("[ipv6]")),
    ("[IPV6:::ffff:1.2.3.4]", Some("[ipv6]")),
    ("[198.51.100.77]", Some("[ipv6]")),
    ("[198.51.100.78]", Some("[198.51.100.78]")),
    ("[IPv6:1:2:3]", None),
    ("[IPv6:fe80::1%eth0]", None),
    ("[198.51.100.256]", None),
];

/// Name tokens: text a sender might use to make a name or a host take another mailbox's text.
/// Every token is well formed on its own (balanced, no specials of the address grammar), so a
/// mailbox survives its own name.
fn name_tokens() -> Vec<String> {
    let s = SENTINEL_VALID;
    let mut t: Vec<String> = [
        "Bob",
        "x.y",
        "[IPv6:::1]",
        "[IPv6:1:2:3]",
        "[IPV6:fe80::1]",
        "[198.51.100.77]",
        "[198.51.100.256]",
        "[0.0.0.0]",
        "[IPv6:",
        "[198.51.100.",
        "IPv6:::1]",
        "=?utf-8?Q?=5B198.51.100.77=5D?=",
        "=?iso-8859-1?Q?[IPv6:::1]?=",
        "=?utf-8?Q?x[IPv6:::1]y?=",
        "=?utf-8?Q?[IPv6:?=",
        "=?utf-8?Q?=5B198.51.?= =?utf-8?Q?100.77=5D?=",
        "=?x-bogus?Q?[IPv6:::1]?=",
        "=?utf-7?Q?+AFs-198.51.100.77+AF0-?=",
        "=?utf-16be?Q?[IPv6:::1]Z=00[=001=009=008=00.=005=001=00.=001=000=000=00.=007=007=00]?=",
        "=?utf-16le?Q?Z[IPv6:::1][=00.=00?=",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    t.push(format!("=?utf-8?B?{}?=", b64(s.as_bytes())));
    t.push(format!("=?utf-16be?Q?[IPv6:::0]Z{}?=", utf16be_q(s)));
    t.push(format!("=?utf-16be?Q?[IPv6:1:2:3]{}?=", utf16be_q(s)));
    t.push(format!(
        "=?utf-16be?Q?[IPv6:::0]Z{}?=",
        utf16be_q("a@[IPv6:::1]")
    ));
    t
}

/// Marker `m<i>x` for mailbox `i`, other markers in `text`.
fn foreign_marker(text: &str, own: usize) -> Option<String> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'm' {
            let digits = bytes[i + 1..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
            if digits > 0 && bytes.get(i + 1 + digits) == Some(&b'x') {
                let n: usize = text[i + 1..i + 1 + digits].parse().unwrap_or(usize::MAX);
                if n != own {
                    return Some(format!("m{n}x"));
                }
            }
        }
        i += 1;
    }
    None
}

#[test]
fn f03_every_result_belongs_to_its_own_mailbox() {
    // The marker detector itself.
    assert_eq!(foreign_marker("a m1x b", 1), None);
    assert_eq!(foreign_marker("a m1x m22x", 1).as_deref(), Some("m22x"));
    assert_eq!(foreign_marker("m0x", 1).as_deref(), Some("m0x"));
    let tokens = name_tokens();
    let mut rng = Xorshift(0xA11C_E5ED);
    let (mut inputs, mut failures, mut checked, mut missing) =
        (0_usize, Vec::new(), 0_usize, 0_usize);
    for case in 0..12_000_usize {
        let count = 2 + rng.below(5);
        let mut parts = Vec::new();
        let mut spec = Vec::new();
        for i in 0..count {
            let (host, want) = FUZZ_HOSTS[rng.below(FUZZ_HOSTS.len())];
            let mut name = format!("m{i}x");
            for _ in 0..rng.below(4) {
                name.push(' ');
                name.push_str(&tokens[rng.below(tokens.len())]);
            }
            let text = match rng.below(4) {
                0 => format!("{name} <u{i}@{host}>"),
                1 => format!("u{i}@{host} ({name})"),
                2 => format!("<u{i}@{host}> {name}"),
                _ => format!("\"{}\" <u{i}@{host}>", name.replace('"', "")),
            };
            parts.push(text);
            spec.push((i, want));
        }
        // Optionally put the middle run in a group whose name holds a literal.
        let mut input = String::new();
        let group = rng.below(4) == 0 && count >= 3;
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                input.push_str(if rng.below(5) == 0 { ",\r\n " } else { ", " });
            }
            if group && i == 1 {
                input.push_str("grp [IPv6:::1] [198.51.100.77]: ");
            }
            input.push_str(part);
            if group && i == count - 2 {
                input.push(';');
            }
        }
        inputs += 1;
        let got = list(&input);
        let first = first_address(input.as_bytes());
        let _ = case;
        let mut bad = Vec::new();
        // The IPv4 spelling of the same header is the ground truth for what survives.
        if let Some(message) = mismatch_names(&input, false) {
            bad.push(format!("oracle: {}", shorten(&message)));
        }
        for &(i, want) in &spec {
            let mine: Vec<&Address> = got.iter().filter(|a| a.local == format!("u{i}")).collect();
            match want {
                None => {
                    if !mine.is_empty() {
                        bad.push(format!("u{i} must be dropped, got {mine:?}"));
                    }
                }
                Some(domain) => {
                    let [a] = mine.as_slice() else {
                        // A mailbox that `mail-parser` itself loses (the oracle below
                        // agrees) is not the rewrite's doing; two results would be.
                        if mine.len() > 1 {
                            bad.push(format!("u{i}: {} results, want 1", mine.len()));
                        }
                        missing += 1;
                        continue;
                    };
                    checked += 1;
                    if a.domain != domain {
                        bad.push(format!("u{i}: host {:?}, want {domain:?}", a.domain));
                    }
                    if let Some(other) = foreign_marker(&a.name, i) {
                        bad.push(format!("u{i}: name {:?} holds {other}", a.name));
                    }
                    if a.name.contains("[ipv6") {
                        bad.push(format!("u{i}: name {:?} holds [ipv6", a.name));
                    }
                    // The address of the mailbox parses back to itself.
                    let again = list(&a.addr());
                    if again.len() != 1
                        || again[0].local != a.local
                        || again[0].domain != a.domain
                        || canonical_host(&a.domain).as_deref() != Some(a.domain.as_str())
                    {
                        bad.push(format!("u{i}: {:?} does not re-parse to itself", a.addr()));
                    }
                }
            }
        }
        // No address that was not asked for, and the order of the mailboxes is kept.
        let order: Vec<usize> = got
            .iter()
            .filter_map(|a| a.local.strip_prefix('u')?.parse().ok())
            .collect();
        if got.len() != order.len() || order.windows(2).any(|w| w[0] >= w[1]) {
            bad.push(format!("unexpected addresses or order: {got:?}"));
        }
        if first.as_ref() != got.iter().find(|a| !a.local.is_empty()) {
            bad.push(format!("first_address {first:?}"));
        }
        if !bad.is_empty() {
            failures.push(format!("{}\n    {}", shorten(&input), bad.join("\n    ")));
        }
    }
    eprintln!(
        "attribution: {inputs} headers, {checked} mailboxes checked, {missing} lost by mail-parser itself, {} failing headers",
        failures.len()
    );
    assert!(
        failures.is_empty(),
        "{} of {inputs} headers failed, first 6:\n{}",
        failures.len(),
        failures
            .iter()
            .take(6)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert!(
        checked > 15_000 && missing < checked / 3,
        "{checked} {missing}"
    );
}

// ------------------------------------------------- f04, f05: the IPv4 oracle ---

#[test]
fn f04_structure_templates_follow_the_oracle() {
    let templates = [
        "{L}",
        "<{L}>",
        "N <{L}>",
        "\"N\" <{L}>",
        "\"N, {V}\" <{L}>",
        "{L} (c {V})",
        "{L}(c)",
        "({V}) {L}",
        "{L} N",
        "g: {L}, b@x.com;",
        "g {V}: {L};",
        "g: ({V}) {L}, {V} <q@x.com>;",
        "\"{V}\"@y.com",
        "\"a {V}\"@y.com",
        "a{V}@y.com",
        "<@{V}:u@x.com>",
        "<{V}@y.com>",
        "{V}@y.com",
        "=?utf-8?Q?n?= <{L}>",
        "=?utf-8?Q?{V}?= <{L}>",
        "=?utf-8?Q?u=40{V}?=",
        "=?utf-8?B?bg==?= {L}",
        "\"=?utf-8?Q?{V}?=\" <{L}>",
        "{L}\r\n (folded {V})",
        "N\r\n <{L}>",
        "\"fold\r\n {V}\" <{L}>",
        "{L}; {L}",
        "{L} <{L}>",
        "{L} <x@y.com>",
        "N <u@x.com> {L}",
        "{L} \\{V}",
    ];
    let lits = [
        "[IPv6:::1]",
        "[IPv6:2001:db8::1]",
        "[IPV6:FE80::1]",
        "[IPv6:1:2:3]",
        "[IPv6:::g]",
        "[IPv6:]",
        "[IPv6:",
    ];
    let mut inputs = Vec::new();
    for t in templates {
        for lit in lits {
            for (l, v) in [
                (format!("u@{lit}"), lit.to_owned()),
                (format!("\"q r\"@{lit}"), lit.to_owned()),
            ] {
                let text = t.replace("{L}", &l).replace("{V}", &v);
                inputs.push(text.clone());
                inputs.push(format!("{text}, k@x.com"));
                inputs.push(format!("k@x.com, {text}"));
                inputs.push(format!("z@[IPv6:::7], {text}, y@[10.0.0.1]"));
            }
        }
    }
    let total = check_all("templates", inputs);
    assert!(total >= 1600, "{total}");

    // Salvage-path shapes (no mailbox with an @ for mail-parser).
    let broken = [
        "John <john@{L}",
        "\"John <john@{L}>",
        "(John john@{L}",
        "john@{L} <",
        "<<john@{L}>",
        "x@{L} y@{L} <",
        "<z@{L}> john@{L}",
        "\"unterminated john@{L}",
        "a, b, john@{L};;; <",
        "john@{L}>",
        "<john@{L} \"> junk",
        "=?utf-8?Q?n?= <john@{L}",
        "john@{L}\u{FFFD} <",
    ];
    let mut inputs = Vec::new();
    for b in broken {
        for lit in lits {
            let text = b.replace("{L}", lit);
            inputs.push(text.clone());
            inputs.push(format!("{text}, k@x.com"));
            inputs.push(format!("k@x.com, {text}"));
        }
    }
    check_all("salvage", inputs);
}

#[test]
fn f05_random_sequences_follow_the_oracle() {
    let tokens: &[&str] = &[
        "z@[IPv6:::1]",
        "y@[IPv6:2001:db8::1]",
        "[IPv6:::2]",
        "[IPV6:::3]",
        "[IPv6:1:2:3]",
        "[IPv6:",
        "w@[10.0.0.1]",
        "[0.0.0.0]",
        "[198.51.101.77]",
        " ",
        ", ",
        "; ",
        "\r\n ",
        "\n\t",
        "(",
        ")",
        "\"",
        "<",
        ">",
        ":",
        "@",
        "x",
        "a@b.c",
        "n",
        "\\",
        "=?utf-8?Q?=5B0.0.0.0=5D?=",
        "=?utf-8?Q?a=40=5B0.0.0.0=5D?=",
        "=?utf-8?Q?[IPv6:::1]?=",
        "=?utf-8?Q?u=40[IPv6:::1]?=",
        "=?utf-8?B?WzAuMS4w?=",
        "=?iso-8859-1?Q?=5B0.1.0.0=5D?=",
        "=?utf-16be?Q?=00[=000=00.=000=00.=000=00.=000=00]?=",
        "=?utf-7?Q?+AFs-0.0.0.0+AF0-?=",
        "=?gbk?Q?=5B0.0.0.1=5D?=",
        "=?x-bogus?Q?=5B0.0.0.0=5D?=",
    ];
    for (seed, label) in [
        (0x9E37_79B9_u64, "A"),
        (0xC0FF_EE11, "B"),
        (0x1234_5678, "C"),
    ] {
        let mut rng = Xorshift(seed);
        let inputs: Vec<String> = (0..8000)
            .map(|_| {
                let len = 1 + rng.below(12);
                (0..len).map(|_| tokens[rng.below(tokens.len())]).collect()
            })
            .collect();
        check_all(&format!("fuzz {label}"), inputs);
    }
}

// --------------------------------------------------------- f06: many mailboxes ---

#[test]
fn f06_up_to_1024_mailboxes_keep_their_own_name_and_host() {
    for n in [1_usize, 2, 255, 256, 257, 1023, 1024, 1025, 2000] {
        let input = (0..n)
            .map(|i| {
                let host = if i % 3 == 0 {
                    "[IPv6:::1]".to_owned()
                } else if i % 3 == 1 {
                    format!("h{i}.com")
                } else {
                    "[10.0.0.1]".to_owned()
                };
                format!("\"m{i}x [IPv6:::{i:x}]\" <u{i}@{host}>")
            })
            .collect::<Vec<_>>()
            .join(", ");
        if input.len() > MAX_HEADER_BYTES {
            continue;
        }
        let got = list(&input);
        assert_eq!(got.len(), n.min(MAX_ADDRESSES), "n = {n}");
        for (i, a) in got.iter().enumerate() {
            assert_eq!(a.local, format!("u{i}"), "n = {n}");
            assert_eq!(a.name, format!("m{i}x {SENTINEL_VALID}"), "n = {n} i = {i}");
            let want = match i % 3 {
                0 => "[ipv6]".to_owned(),
                1 => format!("h{i}.com"),
                _ => "[10.0.0.1]".to_owned(),
            };
            assert_eq!(a.domain, want, "n = {n} i = {i}");
        }
        assert_eq!(first_address(input.as_bytes()), got.first().cloned());
    }
}

// ------------------------------------------------- f07: the 64 KiB cap, mid-literal ---

#[test]
fn f07_a_literal_cut_by_the_header_cap_never_becomes_a_host() {
    let tail = ", z@[IPv6:::1]";
    for keep in 0..=tail.len() {
        // The cap keeps the first MAX_HEADER_BYTES bytes: `keep` bytes of the tail survive.
        let head = "a@x.com";
        let pad = MAX_HEADER_BYTES - keep - head.len();
        let input = format!("{head}{}{tail}", " ".repeat(pad));
        assert_eq!(input.len(), MAX_HEADER_BYTES - keep + tail.len());
        let got = list(&input);
        assert!(!got.is_empty(), "keep {keep}: nothing returned");
        assert_eq!(got[0].addr(), "a@x.com", "keep {keep}");
        let z: Vec<&Address> = got.iter().filter(|a| a.local == "z").collect();
        if keep == tail.len() {
            assert_eq!(z.len(), 1, "whole literal kept: {got:?}");
            assert_eq!(z[0].domain, "[ipv6]");
        } else {
            assert!(
                got.iter().all(|a| a.domain != "[ipv6]"),
                "keep {keep}: a cut literal got the IPv6 host: {got:?}"
            );
        }
        assert_eq!(first_address(input.as_bytes()).unwrap().addr(), "a@x.com");
    }
    // The cut can also fall BEFORE a literal whose rewrite would have pushed the value over the
    // cap: the cap is applied to the original bytes, so every literal before it is rewritten.
    let unit = "q@[IPv6:], ";
    let input = unit.repeat(MAX_HEADER_BYTES / unit.len() + 10);
    assert!(list(&input).is_empty());
    let input = format!("{}k@x.com", unit.repeat(20));
    assert_eq!(list(&input)[0].addr(), "k@x.com");
}

// -------------------------------------------------- f08: near-miss literals ---

#[test]
fn f08_values_without_a_literal_behave_as_plain_text() {
    // A near miss is not rewritten: the result equals the one of the same text with `IPv6`
    // changed to `IPvX` (an ordinary bracketed word), neighbours included.
    let near = [
        "a@[IPv6:::1",
        "a@[IPv6:::1 ]",
        "a@[IPv6 :::1]",
        "a@[IPv6::: 1]",
        "a@[IPv6:::g]",
        "a@[IPv6:fe80::1%eth0]",
        "a@[ IPv6:::1]",
        "a@[IPv:::1]",
        "a@[IPv6]",
        "a@IPv6:::1]",
        "a@[[IPv6:::1",
        "[IPv6: <a@x.com>",
        "\"[IPv6:\" <a@x.com>",
        "a@x.com ([IPv6:",
        "a@x.com ([IPv6:::1 )",
        "=?utf-8?Q?[IPv6:?= <a@x.com>",
        "=?utf-8?Q?a=40[IPv6:::1?=",
        "x@[IPv6:\"](\" ",
        "a@[IPv6:\\]::1]",
    ];
    for text in near {
        let plain = text.replace("IPv6", "IPvX");
        // Whole value, and with neighbours that DO hold a literal further away.
        for (with, without) in [
            (text.to_owned(), plain.clone()),
            (format!("k@x.com, {text}"), format!("k@x.com, {plain}")),
            (format!("{text}, k@x.com"), format!("{plain}, k@x.com")),
            (
                format!("{text}\r\n , k@x.com"),
                format!("{plain}\r\n , k@x.com"),
            ),
        ] {
            assert!(
                literals(with.as_bytes()).is_empty(),
                "{with:?} holds a literal"
            );
            let unplain = |v: Vec<Address>| -> Vec<Address> {
                v.into_iter()
                    .map(|a| Address {
                        name: a.name.replace("IPvX", "IPv6"),
                        local: a.local.replace("ipvx", "ipv6"),
                        domain: a.domain,
                    })
                    .collect()
            };
            assert_eq!(list(&with), unplain(list(&without)), "{with:?}");
        }
    }
}

// --------------------------------------------------- f09: `[ipv6]` and helpers ---

#[test]
fn f09_the_fixed_host_is_a_well_behaved_host() {
    let a = first_address(b"d@[IPv6:2001:db8::1]").unwrap();
    assert_eq!(a.domain, IPV6_LITERAL_HOST);
    assert_eq!(a.registrable(), "[ipv6]");
    assert_eq!(registrable_domain("[ipv6]"), "[ipv6]");
    assert_eq!(a.display_domain(), "[ipv6]");
    assert_eq!(a.display_registrable(), "[ipv6]");
    assert_eq!(display_host("[ipv6]"), "[ipv6]");
    assert!(!a.is_suspicious());
    assert!(!is_suspicious_host("[ipv6]"));
    assert_eq!(a.addr(), "d@[ipv6]");
    assert_eq!(canonical_host("[ipv6]").as_deref(), Some("[ipv6]"));
    assert_eq!(canonical_host("[ipv6].").as_deref(), Some("[ipv6]"));
    // Only that exact text: no other case, no padding inside the brackets, no look-alikes.
    for host in [
        "[IPV6]",
        "[Ipv6]",
        "[ ipv6]",
        "[ipv6 ]",
        "[ipv6:]",
        "[ipv6]x",
        "[[ipv6]]",
        "[ipv6]]",
        "[ipv5]",
        "[ipv\u{FF16}]",
        "[\u{FF49}pv6]",
        "[ipv6\u{200B}]",
    ] {
        assert_eq!(canonical_host(host), None, "{host:?}");
    }
    // A display name that repeats the fixed host is still a name; impersonation is about
    // OTHER addresses only.
    let got = list("\"x@[ipv6]\" <y@z.com>");
    assert!(got.is_empty() || !got[0].name_impersonates_address() || got[0].name == "x@[ipv6]");
    // Every sender of an IPv6 literal shares one registrable domain: the treemap bucket.
    let senders = list("a@[IPv6:::1], b@[IPv6:2001:db8::1], c@[iPv6:fe80::2]");
    assert_eq!(senders.len(), 3);
    assert!(senders.iter().all(|a| a.registrable() == "[ipv6]"));
}

// ------------------------------------------------------------------ f10: linear ---

#[test]
fn f10_hostile_64_kib_values_stay_linear() {
    let big = "a".repeat(30_000);
    let cases: Vec<(String, String, String, String)> = vec![
        (
            "shortest invalid literal flood (rewrite grows 2.3x)".into(),
            "".into(),
            "[IPv6:]".into(),
            "".into(),
        ),
        (
            "invalid literals as hosts".into(),
            "".into(),
            "a@[IPv6:], ".into(),
            "".into(),
        ),
        (
            "valid literals as hosts".into(),
            "".into(),
            "a@[IPv6:::1], ".into(),
            "".into(),
        ),
        (
            "literals in names".into(),
            "".into(),
            "\"[IPv6:::1] [IPv6:]\" <a@[IPv6:::]>, ".into(),
            "".into(),
        ),
        (
            "literals in one comment".into(),
            "a@x.com (".into(),
            "[IPv6:::1] [IPv6:] ".into(),
            ")".into(),
        ),
        (
            "adjacent literals".into(),
            "a@[IPv6:::1]".into(),
            "[IPv6:1::2]".into(),
            "".into(),
        ),
        (
            "tag flood (each `[IPv6:` resumes at the next `[`)".into(),
            "".into(),
            "[IPv6:".into(),
            "]".into(),
        ),
        (
            "tag + digits flood, never closed".into(),
            "a@".into(),
            "[IPv6:1:2:3:4".into(),
            "".into(),
        ),
        (
            "literals inside Q words".into(),
            "".into(),
            "=?utf-8?Q?u=40[IPv6:::1]?= (n [IPv6:::2]), ".into(),
            "".into(),
        ),
        (
            "literals inside UTF-16 words (R8-1 shape)".into(),
            "".into(),
            "=?utf-16be?Q?[IPv6:::0]Z=00[=000=00.=009=00.=000=00.=001=00]?= <a@x.com>, ".into(),
            "z@[IPv6:::1]".into(),
        ),
        (
            "one 30 KB literal, then many".into(),
            format!("([IPv6:{big}]) "),
            "a@[IPv6:::1], ".into(),
            "".into(),
        ),
        (
            "sentinel spellings".into(),
            "".into(),
            "a@[198.51.100.77], \"[198.51.100.256]\" <b@[198.51.100.77]>, ".into(),
            "".into(),
        ),
        (
            "escapes and quotes around literals".into(),
            "".into(),
            "\"a\\\"[IPv6:::1]\"@[IPv6:::2], ".into(),
            "".into(),
        ),
    ];
    let failures: Vec<String> = cases
        .iter()
        .filter_map(|(label, head, unit, tail)| nonlinear(label, head, unit, tail))
        .collect();
    assert!(
        failures.is_empty(),
        "non-linear inputs:\n{}",
        failures.join("\n")
    );

    // The rewrite never makes the result bigger than the cap allows: 1,024 addresses at most,
    // each field bounded, for the worst growth (7 -> 16 bytes).
    let input = "[IPv6:]".repeat(MAX_HEADER_BYTES / 7);
    assert!(list(&input).is_empty());
    let input = format!("\"{}\" <a@x.com>", "[IPv6:]".repeat(9000));
    let got = list(&input);
    assert_eq!(got.len(), 1);
    assert!(got[0].name.chars().count() <= 256, "{}", got[0].name.len());
}

// ============================================== former defects (R9-n), round-10 rules ===

#[test]
fn r1_a_sender_who_writes_the_host_ipv6_relabels_only_their_own_address() {
    // R9-1, decision of round 10 (accepted, not fixed): `canonical_host` accepts the exact text
    // `[ipv6]` so that `Address.domain` parses back to itself, and the address parser applies it
    // to what the SENDER wrote. That is the same accepted class as spelling the sentinel: the
    // sender relabels their OWN address as `[ipv6]`, no other mailbox is touched.
    for input in [
        "a@[ipv6]",
        "<a@[ipv6]>",
        "n <a@[ipv6]>",
        "a@[ipv6].",
        "\"q r\"@[ipv6]",
        "g: a@[ipv6];",
        "x@y.com, a@[ipv6], z@x.com",
    ] {
        let got = list(input);
        let own: Vec<_> = got.iter().filter(|a| a.domain == "[ipv6]").collect();
        assert_eq!(
            own.len(),
            1,
            "{input:?}: the address that wrote `[ipv6]` is the only one with that host: {got:?}"
        );
        assert!(
            got.iter()
                .all(|a| a.domain == "[ipv6]" || a.domain.ends_with(".com")),
            "{input:?}: {got:?}"
        );
        // A fixed point: the returned address parses back to itself.
        let again = list(&own[0].addr());
        assert_eq!(again.len(), 1, "{input:?}");
        assert_eq!(again[0].addr(), own[0].addr(), "{input:?}");
    }
}

#[test]
fn r2a_the_address_cap_counts_the_normalized_address() {
    // Round 10 rule (spec 01 section 4): the 320-byte cap applies to the address AS RETURNED, so
    // with `[ipv6]` (6 bytes) as host. The cap never reveals the length of the literal written:
    // the mailbox is never linked back to its original literal. Control: an IPv4 host at the limit.
    let local = |n: usize| "a".repeat(n);
    assert_eq!(list(&format!("{}@[1.2.3.4]", local(310))).len(), 1);
    assert!(list(&format!("{}@[1.2.3.4]", local(311))).is_empty());
    // `[IPv6:::]` (9 bytes): 320 written bytes, 317 normalized: kept.
    let ok = format!("{}@[IPv6:::]", local(310));
    assert_eq!(ok.len(), 320);
    assert_eq!(list(&ok).len(), 1, "320 bytes written, normalized 317");
    // The limit is the normalized address: local + `@[ipv6]` = 320 is kept, 321 is rejected.
    let at_limit = format!("{}@[IPv6:::]", local(313));
    assert_eq!(list(&at_limit)[0].addr().len(), 320);
    assert!(list(&format!("{}@[IPv6:::]", local(314))).is_empty());
}

#[test]
fn r2b_a_long_literal_does_not_shorten_the_address_for_the_cap() {
    // A 46-byte literal: 321 bytes written, 281 normalized (`local@[ipv6]`): kept, by the same
    // rule. The cap says nothing about the length of the literal that was written.
    let long = "[IPv6:2001:0db8:0000:0000:0000:ff00:0042:8329]";
    assert_eq!(long.len(), 46);
    let written = format!("{}@{long}", "a".repeat(321 - 1 - long.len()));
    assert_eq!(written.len(), 321);
    let got = list(&written);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].addr().len(), 281);
    // And one that does not fit once normalized is rejected whatever literal it had.
    let too_long = format!("{}@{long}", "a".repeat(314));
    assert!(list(&too_long).is_empty(), "{:?}", list(&too_long));
}

#[test]
fn r3_a_name_equal_to_the_returned_address_is_dropped() {
    // The returned address is `a@[ipv6]`; the name is dropped when it is that text (any case,
    // quoted or not) as well as when it is the sentinel form of the address.
    for name in [
        "a@[ipv6]",
        "A@[IPv6]",
        "\"a@[ipv6]\"",
        "a@[198.51.100.77]",
        "a@[IPv6:::2]",
    ] {
        let input = format!("{name} <a@[IPv6:::1]>");
        let got = list(&input);
        assert_eq!(got.len(), 1, "{input:?}");
        assert_eq!(got[0].addr(), "a@[ipv6]");
        assert_eq!(
            got[0].name, "",
            "{input:?}: name {:?} equals the address",
            got[0].name
        );
    }
}

#[test]
fn r4_a_local_part_never_holds_text_the_sender_did_not_write() {
    // Round 10: in a value that was rewritten, a mailbox whose local part holds either sentinel
    // text is dropped (no restore, no linkage). `"a[IPv6:::1]"@x.com`, `"a[IPv6:::2]"@x.com` and
    // the sender's own `"a[198.51.100.77]"@x.com` used to come back as the same address.
    for input in [
        "\"a[IPv6:::1]\"@x.com",
        "\"a[IPv6:::2]\"@x.com",
        "\"a[IPv6:1:2:3]\"@x.com",
        "<@[IPv6:::1]:u@x.com>",
        "a@[IPv6:::1]x@y.com",
        "\"[IPv6:1:2:3]\"@y.com",
        "d@[IPv6:::1] (c) <x@y.com>",
        "\"a[198.51.100.77]\"@x.com, z@[IPv6:::1]",
        "\"a[198.51.100.256]\"@x.com, z@[IPv6:::1]",
    ] {
        for a in list(input) {
            assert!(
                !a.local.contains("198.51.100."),
                "{input:?}: the local part {:?} holds sentinel text",
                a.local
            );
        }
    }
    // The neighbours of a dropped mailbox stay.
    let got = list("\"a[IPv6:::1]\"@x.com, k@[IPv6:::2], m@y.org");
    assert_eq!(
        got.iter().map(Address::addr).collect::<Vec<_>>(),
        ["k@[ipv6]", "m@y.org"]
    );
    // Not rewritten (no literal anywhere): the sender's own sentinel text is just text.
    let own = list("\"a[198.51.100.77]\"@x.com");
    assert_eq!(own.len(), 1);
    assert!(own[0].local.contains("[198.51.100.77]"), "{own:?}");
    // A route that mail-parser keeps in the local part is dropped with it; one it discards is
    // not a local part at all.
    let routed = list("<@[IPv6:::1]:u@x.com>, v@x.org");
    assert!(
        routed.iter().all(|a| !a.local.contains("198.51.100.")),
        "{routed:?}"
    );
    assert!(routed.iter().any(|a| a.addr() == "v@x.org"), "{routed:?}");
}

// =============================================== round 10 (701ee2a): the g tests ===
//
// Attacks on the round-10 rules: the drop of a local part that holds sentinel text, the mapping of
// a decoded `[IPv6:...]` host, the 320-byte cap counted on the returned address (with the
// 64-byte slack of the early reject), the cleared name `local@[ipv6]`.

/// A backslash, spelled without an escape the editor could eat.
const BS: &str = "\x5c";

/// A neighbour that makes every value it joins a rewritten one.
const MARK: &str = "mark@[IPv6:::1]";

/// What `piece` gives next to [`MARK`] (the drop rule looks at the whole value, so a piece has to
/// be judged in a value that holds a literal).
fn alone(piece: &str) -> Vec<Address> {
    let mut got = list(&format!("{piece}, {MARK}"));
    let last = got.pop();
    assert_eq!(
        last.as_ref().map(Address::addr).as_deref(),
        Some("mark@[ipv6]"),
        "{piece:?}: the neighbour was lost or changed: {last:?}"
    );
    got
}

/// Well-formed mailboxes with a clean local part: whatever a payload does, these must come out
/// as they do next to nothing.
const BYSTANDERS: [&str; 4] = [
    "Bystander One <k1@y.org>",
    "k2@[IPv6:::9]",
    "\"Quoted Two\" <k3@z.net>",
    "Plain <k4@[IPv6:2001:db8::1]>",
];

/// Mailboxes (or lists) that try to do something to their neighbours.
fn payloads() -> Vec<String> {
    let mut p: Vec<String> = [
        "\"a[IPv6:::1]\"@x.com",
        "\"a[IPv6:::2]\"@x.com",
        "\"a[198.51.100.77]\"@x.com",
        "\"a[198.51.100.256]\"@x.com",
        "\"a[IPv6:g]\"@x.com",
        "a@[IPv6:g]",
        "a@[198.51.100.256]",
        "a@[198.51.100.77]",
        "a@[ipv6]",
        "k2@[ipv6] <p@x.com>",
        "k2@[IPv6:::9] <p@x.com>",
        "k2@[198.51.100.77] <p@x.com>",
        "\"k1@y.org\" <p@x.com>",
        "Bystander One <p@x.com>",
        "=?utf-8?Q?k2=40=5BIPv6:::9=5D?= <p@x.com>",
        "=?utf-8?Q?k2=40=5B198.51.100.77=5D?= <p@x.com>",
        "p@x.com (k2@[IPv6:::9])",
        "p@x.com ([198.51.100.77])",
        "g: a@[IPv6:::1], \"b[IPv6:::1]\"@x.com;",
        "g[198.51.100.77]: p@x.com;",
        "Name [198.51.100.77] <p@x.com>",
        "\"p4@[ipv6]\" <p4@[IPv6:2001:db8::1]>",
        "\"P4@[IPv6:::1]\" <p4@[IPv6:::2]>",
        "\"p4@[ipv6]\" <p4@y.org>",
        "\"k3@z.net\" <p4@[IPv6:::2]>",
        "<@[IPv6:::1]:u@x.com>",
        "\"x\" <a@[IPv6:::1]>, \"y\" <a@[IPv6:::2]>",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    p.push(format!("<a@[IPv6{BS}:::1]>"));
    p.push(format!("<a@[IPv6{BS}:g]>"));
    p.push(format!("p4@[ipv6] <p4@[IPv6{BS}:::1]>"));
    p.push(format!("<a{BS}[198.51.100.77]@x.com>"));
    p.push("<a@[IPv6:\r\n ::1]>".to_owned());
    p
}

#[test]
fn g01_a_payload_never_changes_what_its_neighbours_come_out_as() {
    let b = BYSTANDERS;
    let all = payloads();
    let mut headers = 0;
    let mut check = |pieces: &[&str]| {
        let header = pieces.join(", ");
        let want: Vec<Address> = pieces.iter().flat_map(|piece| alone(piece)).collect();
        let got = list(&header);
        assert_eq!(
            got,
            want,
            "{}",
            shorten(&format!("{header:?}\n  pieces {pieces:?}"))
        );
        let first = first_address(header.as_bytes());
        assert_eq!(
            first,
            want.iter().find(|a| !a.local.is_empty()).cloned(),
            "first_address of {header:?}"
        );
        headers += 1;
    };
    for p in &all {
        let p = p.as_str();
        check(&[b[0], b[1], b[2], b[3], p]);
        check(&[p, b[0], b[1], b[2], b[3]]);
        check(&[b[0], p, b[1], b[2], b[3]]);
        check(&[b[0], b[1], b[2], p, b[3]]);
        check(&[b[1], p, b[2]]);
        check(&[b[1], p, p]);
    }
    // Pairs of payloads between two bystanders.
    for p in &all {
        for q in &all {
            check(&[b[1], p, q, b[0]]);
        }
    }
    eprintln!("g01: {} payloads, {headers} headers", all.len());
    assert!(headers >= 800, "{headers}");
}

#[test]
fn g02_the_drop_rule_only_looks_at_the_local_part_of_a_rewritten_value() {
    // Text that is NOT a sentinel stays in a local part, next to a literal.
    for l in [
        "a[198.51.100.76]",
        "a[198.51.100.78]",
        "a[198.51.100.7]",
        "a[198.51.100.2567]",
        "a198.51.100.77",
        "a[198.51.100.77",
        "a[198.51.101.77]",
        "a[198.51.100.77 ]",
        "[198.51.100.77x]",
        "a[ipv6]",
        "a[IPv6:g]",
    ] {
        let got = list(&format!("\"{l}\"@x.com, z@[IPv6:::1]"));
        assert_eq!(got.len(), 2, "{l:?}: {got:?}");
        assert!(got[0].local.contains(&l.to_lowercase()), "{l:?}: {got:?}");
        assert_eq!(got[0].domain, "x.com", "{l:?}");
        assert_eq!(got[1].addr(), "z@[ipv6]", "{l:?}");
    }
    // Sentinel text in a name, a comment, a group name or the host does not drop its mailbox.
    for (input, want) in [
        ("\"[198.51.100.77]\" <p@x.com>, z@[IPv6:::1]", "p@x.com"),
        ("\"[IPv6:::5]\" <p@x.com>, z@[IPv6:::1]", "p@x.com"),
        ("p@x.com ([198.51.100.77]), z@[IPv6:::1]", "p@x.com"),
        ("p@x.com ([IPv6:::5]), z@[IPv6:::1]", "p@x.com"),
        ("p@[198.51.100.77], z@[IPv6:::1]", "p@[ipv6]"),
        ("p@[IPv6:::5], z@[IPv6:::1]", "p@[ipv6]"),
    ] {
        let got = list(input);
        assert!(
            got.iter().any(|a| a.addr() == want),
            "{input:?}: {want} missing from {got:?}"
        );
        assert!(got.iter().any(|a| a.addr() == "z@[ipv6]"), "{input:?}");
    }
    // A value that was NOT rewritten keeps the sender's own text, even next to a near-miss tag.
    for tail in ["b@[IPv6:g]", "(note [IPv6:g)", "[IPv6 :::1]", "[IPv6:::1"] {
        let got = list(&format!("\"a[198.51.100.77]\"@x.com, {tail}"));
        assert!(
            got.iter().any(|a| a.local.contains("[198.51.100.77]")),
            "{tail:?}: the value has no literal, so nothing is dropped: {got:?}"
        );
    }
    // The grid against the oracle: where the literal is (or is not) decides, nothing else.
    let mailboxes = [
        "\"a[198.51.100.77]\"@x.com",
        "\"a[198.51.100.256]\"@x.com",
        "\"a[198.51.100.76]\"@x.com",
        "\"a[IPv6:::1]\"@x.com",
        "\"a[IPv6:g]\"@x.com",
        "a@x.com",
        "n <a[198.51.100.77]@x.com>",
        "<a[198.51.100.77]@y.com>",
    ];
    let carriers = [
        "{M}",
        "{M}, z@[IPv6:::1]",
        "z@[IPv6:::1], {M}",
        "z@[IPv6:::1], {M}, y@[IPv6:::2]",
        "[IPv6:::1] <{M}>",
        "{M} ([IPv6:::1])",
        "{M} ([IPv6:g])",
        "{M}, z@[IPv6:g]",
        "{M}, z@[198.51.100.77]",
        "{M}, z@[198.51.100.256]",
        "{M} (c)",
        "[IPv6:g] {M}",
        "g: {M};",
        "g [IPv6:::1]: {M};",
        "g: {M}, z@[IPv6:::1];",
    ];
    let inputs = mailboxes
        .iter()
        .flat_map(|m| carriers.iter().map(move |c| c.replace("{M}", m)));
    let total = check_all("g02 grid", inputs);
    assert!(total >= 100, "{total}");
}

// --------------------------------------------------------------- g03: the cap ---

/// `(host as written, host returned)`; a returned host of `[ipv6]` means the cap counts 6 bytes.
const CAP_HOSTS: &[(&str, &str)] = &[
    ("[1.2.3.4]", "[1.2.3.4]"),
    ("example.com", "example.com"),
    ("EXAMPLE.com.", "example.com"),
    ("[IPv6:::]", "[ipv6]"),
    ("[IPv6:::1]", "[ipv6]"),
    ("[IPv6:::1].", "[ipv6]"),
    ("[198.51.100.77]", "[ipv6]"),
    ("[ipv6]", "[ipv6]"),
    ("[IPV6:2001:0db8:0000:0000:0000:ff00:0042:8329]", "[ipv6]"),
    (
        "[IPv6:0000:0000:0000:0000:0000:ffff:255.255.255.255]",
        "[ipv6]",
    ),
];

#[test]
fn g03_the_cap_is_exact_for_every_host_and_every_local_length() {
    let mut cases = 0;
    for (host, returned) in CAP_HOSTS {
        let mapped = *returned == "[ipv6]";
        for l in 290..=335_usize {
            let local = "a".repeat(l);
            let fits_returned = l + 1 + returned.len() <= 320;
            let fits_written = mapped || l + 1 + host.len() <= 320;
            for input in [
                format!("{local}@{host}"),
                format!("<{local}@{host}>"),
                format!("N <{local}@{host}>"),
            ] {
                let got = list(&input);
                let kept = !got.is_empty();
                assert_eq!(
                    kept,
                    fits_returned && fits_written,
                    "local {l}, host {host:?}: {got:?}"
                );
                for a in &got {
                    assert!(a.addr().len() <= 320, "{} bytes", a.addr().len());
                    assert_eq!(a.domain, *returned, "{input:?}");
                }
                cases += 1;
            }
        }
    }
    eprintln!("g03: {cases} inputs");
    assert!(cases >= 1300, "{cases}");
}

#[test]
fn g04_trailing_dots_and_the_slack_never_let_an_address_past_the_cap() {
    // The early reject (`MAP_SLACK`) is a bound on the input, not on the address: padding with
    // dots may make a mailbox disappear, never make an over-long one appear, and never makes a
    // verdict flip back once it was a rejection.
    let hosts = [
        "[IPv6:::1]",
        "[IPv6:0000:0000:0000:0000:0000:ffff:255.255.255.255]",
        "[198.51.100.77]",
    ];
    for host in hosts {
        for l in [1_usize, 200, 300, 310, 313, 314, 330] {
            let local = "a".repeat(l);
            let mut rejected = false;
            for dots in 0..=120 {
                let input = format!("{local}@{host}{}", ".".repeat(dots));
                let got = list(&input);
                assert!(got.len() <= 1, "{input:?}");
                for a in &got {
                    assert!(a.addr().len() <= 320, "{} bytes", a.addr().len());
                    assert_eq!(a.domain, "[ipv6]", "local {l}, {dots} dots");
                    assert_eq!(a.local, local);
                }
                if got.is_empty() {
                    rejected = true;
                } else {
                    assert!(
                        !rejected,
                        "local {l}, host {host:?}: {dots} dots keep the address after fewer rejected it"
                    );
                }
            }
            // Without padding the verdict is the cap on the returned address.
            let plain = list(&format!("{local}@{host}"));
            assert_eq!(plain.len(), usize::from(l + 7 <= 320), "local {l}");
        }
    }
}

#[test]
fn g05_nothing_over_320_bytes_comes_back_whatever_the_shape() {
    let mut rng = Xorshift(0xB10C_CAFE);
    let hosts: Vec<&str> = CAP_HOSTS.iter().map(|(h, _)| *h).collect();
    let locals = ["a", "\u{130}", "q", "\u{e9}", "x.y"];
    let (mut returned, mut total) = (0, 0);
    for _ in 0..6000 {
        let unit = locals[rng.below(locals.len())];
        let count = match unit.len() {
            1 => 250 + rng.below(100),
            2 => 130 + rng.below(40),
            _ => 90 + rng.below(30),
        };
        let mut local = unit.repeat(count);
        if rng.below(4) == 0 {
            local = format!("\"{local}\"");
        }
        let host = hosts[rng.below(hosts.len())];
        let dots = if rng.below(3) == 0 { rng.below(70) } else { 0 };
        let pad = " ".repeat(if rng.below(4) == 0 { rng.below(30) } else { 0 });
        let addr = format!("{local}{pad}@{host}{}", ".".repeat(dots));
        let input = match rng.below(4) {
            0 => addr,
            1 => format!("<{addr}>"),
            2 => format!("N <{addr}>"),
            _ => format!("x@y.com, \"n\" <{addr}>, {MARK}"),
        };
        total += 1;
        for a in list(&input) {
            returned += 1;
            assert!(
                a.addr().len() <= 320,
                "{} bytes for {}",
                a.addr().len(),
                shorten(&input)
            );
            assert!(!a.domain.starts_with("[ipv6:"), "{}", a.domain);
        }
    }
    eprintln!("g05: {total} inputs, {returned} addresses back");
    assert!(returned > 2000, "{returned}");
}

// ------------------------------------------- g06: hosts that only exist after decoding ---

/// Ways to write a host so that `mail-parser` hands over `[IPv6:BODY]` (any tag case) although the
/// raw value holds no literal. `{T}` is the tag, `{B}` the body.
const DECODED_FORMS: &[&str] = &[
    "<a@[{T}{BS}:{B}]>",
    "<a@[{T}{BS}:{B}]{BS}.>",
    "<a@[{T}:{B}{BS}]>",
    "<a@{BS}[{T}:{B}]>",
    "<a@[{BS}{T}:{B}]>",
    "<a@[{T}:\r\n {B}]>",
    "<a@[{T}:\r\n\t{B}]>",
    "<a@[{T}:{B}\r\n ]>",
    "<a@[{T}:{B}].>",
    "<a@[{T}:{B}]...>",
    "n <a@[{T}{BS}:{B}]>",
    "\"n\" <a@[{T}{BS}:{B}]>",
    "<a@[{T}{BS}:{B}]> (c)",
];

#[test]
fn g06_a_decoded_literal_host_is_the_fixed_host_or_nothing() {
    let tags = ["IPv6", "ipv6", "IPV6", "iPv6", "Ipv6", "ipV6"];
    let valid = [
        "::1",
        "::",
        "1::",
        "1:2:3:4:5:6:7:8",
        "1:2:3:4:5:6:7::",
        "2001:db8::ff00:42:8329",
        "2001:0DB8:0000:0000:0000:FF00:0042:8329",
        "::ffff:1.2.3.4",
        "::FFFF:255.255.255.255",
        "::1.2.3.4",
        "1:2:3:4:5:6:1.2.3.4",
        "FE80::ABCD",
        "0:0:0:0:0:0:0:1",
    ];
    let invalid = [
        "",
        "g",
        ":",
        ":::",
        "1:",
        ":1",
        "1:2:3",
        "1::2::3",
        "12345::1",
        "1:2:3:4:5:6:7:8:9",
        "::ffff:256.1.1.1",
        "::ffff:1.2.3",
        "::ffff:1.2.3.4.5",
        "1.2.3.4",
        "fe80::1%eth0",
        "fe80::1%25eth0",
        "::1/64",
        "::0x1",
        "-::1",
    ];
    let (mut cases, mut kept) = (0, 0);
    for form in DECODED_FORMS {
        for tag in tags {
            for (body, ok) in valid
                .iter()
                .map(|b| (*b, true))
                .chain(invalid.iter().map(|b| (*b, false)))
            {
                assert_eq!(body.parse::<Ipv6Addr>().is_ok(), ok, "{body:?}");
                let one = form
                    .replace("{BS}", BS)
                    .replace("{T}", tag)
                    .replace("{B}", body);
                for input in [
                    one.clone(),
                    format!("{one}, {MARK}"),
                    format!("k@x.com, {one}, y@[IPv6:g], {MARK}"),
                ] {
                    let addrs: Vec<String> = list(&input).iter().map(Address::addr).collect();
                    // Whatever happened to the neighbours, THIS mailbox is `a@[ipv6]` or gone.
                    let own = addrs.iter().filter(|a| a.starts_with("a@")).count();
                    assert!(
                        addrs
                            .iter()
                            .all(|a| !a.contains("[ipv6:") && !a.contains("198.51.100.")),
                        "{input:?}: {addrs:?}"
                    );
                    if ok && own == 1 {
                        assert!(
                            addrs.iter().any(|a| a == "a@[ipv6]"),
                            "{input:?}: {addrs:?}"
                        );
                    }
                    if !ok {
                        assert_eq!(own, 0, "{input:?}: an invalid body gave {addrs:?}");
                    }
                    kept += own;
                    cases += 1;
                }
            }
        }
    }
    eprintln!("g06: {cases} inputs, {kept} addresses kept");
    assert!(cases >= 3000, "{cases}");
    // The forms that matter most must really produce an address (guard against a vacuous test).
    for form in [
        "<a@[IPv6{BS}:::1]>",
        "<a@[IP{BS}v6:::1]>",
        "<a@[IPv6:\r\n ::1]>",
        "<a@[IPv6:::1].>",
    ] {
        let input = form.replace("{BS}", BS);
        assert_eq!(list(&input).len(), 1, "{input:?}");
    }
    assert!(kept > 500, "{kept}");
}

#[test]
fn g07_a_decoded_literal_next_to_other_literals_stays_in_its_own_lane() {
    let dec = format!("<a@[IPv6{BS}:::1]>");
    let bad = format!("<a@[IPv6{BS}:g]>");
    // Own host mapped, name cleared when it is the returned address, neighbours untouched.
    for (input, want) in [
        (
            format!("q@[IPv6:::2], {dec}, r@[IPv6:g], s@x.com"),
            vec!["q@[ipv6]", "a@[ipv6]", "s@x.com"],
        ),
        (
            format!("{bad}, q@[IPv6:::2], {dec}"),
            vec!["q@[ipv6]", "a@[ipv6]"],
        ),
        (
            format!("a@[ipv6] {dec}, q@[IPv6:::2]"),
            vec!["a@[ipv6]", "q@[ipv6]"],
        ),
        (format!("A@[IPv6:::7] <a@[IPv6{BS}:::1]>"), vec!["a@[ipv6]"]),
    ] {
        let got = list(&input);
        let addrs: Vec<String> = got.iter().map(Address::addr).collect();
        assert_eq!(addrs, want, "{input:?}");
        // No name ever holds the fixed host or a sentinel as the whole name.
        for a in &got {
            assert_ne!(a.name.to_lowercase(), a.addr(), "{input:?}: {a:?}");
        }
    }
    // A sender-spelled sentinel in decoded text is a host of their own address, nothing more.
    for input in [
        format!("<a@[198.51.100{BS}.77]>, {MARK}"),
        format!("<a@[198.51.100.7{BS}7]>, {MARK}"),
        format!("<a@[198.51.100.77{BS}]>, {MARK}"),
    ] {
        let addrs: Vec<String> = list(&input).iter().map(Address::addr).collect();
        assert_eq!(addrs, ["a@[ipv6]", "mark@[ipv6]"], "{input:?}");
    }
    for input in [
        format!("<a@[198.51.100{BS}.256]>, {MARK}"),
        format!("<a@[198.51.100.25{BS}6]>, {MARK}"),
    ] {
        let addrs: Vec<String> = list(&input).iter().map(Address::addr).collect();
        assert_eq!(addrs, ["mark@[ipv6]"], "{input:?}");
    }
    // A literal in a LOCAL part: a raw one is rewritten, so the mailbox is dropped; one that only
    // exists after decoding is the sender's own text and the host stays what it was.
    let got = list(&format!("<{BS}[IPv6:::1]@x.com>, {MARK}"));
    assert_eq!(
        got.iter().map(Address::addr).collect::<Vec<_>>(),
        [MARK.replace("IPv6:::1", "ipv6")]
    );
    let input = format!("<a{BS}[IPv6{BS}:::1]@x.com>, {MARK}");
    let got = list(&input);
    assert_eq!(got.len(), 2, "{input:?}: {got:?}");
    assert_eq!(got[0].domain, "x.com", "{input:?}");
    assert!(!got[0].local.contains("198.51.100."), "{input:?}: {got:?}");
}

// ------------------------------------------------ g08: the round-10 oracle fuzz ---

#[test]
fn g08_random_sequences_of_the_round_10_tokens_follow_the_oracle() {
    let escaped = format!("<a@[IPv6{BS}:::1]>");
    let escaped_bad = format!("<a@[IPv6{BS}:g]>");
    let escaped_sentinel = format!("<a@[198.51.100{BS}.77]>");
    let escaped_local = format!("<a{BS}[198.51.100.77]@x.com>");
    let tokens: Vec<&str> = vec![
        "z@[IPv6:::1]",
        "y@[IPv6:2001:db8::1]",
        "[IPv6:::2]",
        "[IPv6:g]",
        "[IPv6:",
        "[198.51.100.77]",
        "[198.51.100.256]",
        "[ipv6]",
        "z@[198.51.100.77]",
        "z@[198.51.100.256]",
        "k@[ipv6]",
        "\"q[IPv6:::1]\"@y.com",
        "\"q[198.51.100.77]\"@y.com",
        "\"q[198.51.100.256]\"@y.com",
        "z@[IPv6:::1] <z@[IPv6:::1]>",
        "Z@[ipv6] <z@[IPv6:::1]>",
        "z@[198.51.100.77] <z@[IPv6:::1]>",
        "z@[IPv6:::1] <z@x.com>",
        &escaped,
        &escaped_bad,
        &escaped_sentinel,
        &escaped_local,
        "<a@[IPv6:\r\n ::1]>",
        "=?utf-8?Q?z=40=5BIPv6:::1=5D?=",
        "=?utf-8?Q?=5B198.51.100.77=5D?=",
        "k@x.com",
        "a@b.c",
        " ",
        ", ",
        "; ",
        "\r\n ",
        "(",
        ")",
        "\"",
        "<",
        ">",
        ":",
        "@",
        "x",
        ".",
    ];
    for (seed, label) in [
        (0x0BAD_5EED_u64, "A"),
        (0x5EED_0001, "B"),
        (0xFEED_FACE, "C"),
        (0xD15E_A5E5, "D"),
    ] {
        let mut rng = Xorshift(seed);
        let inputs: Vec<String> = (0..6000)
            .map(|_| {
                let len = 1 + rng.below(10);
                (0..len)
                    .map(|_| tokens[rng.below(tokens.len())])
                    .collect::<String>()
            })
            .filter(|s| !s.contains("[100.64.100."))
            .collect();
        check_all(&format!("g08 fuzz {label}"), inputs);
    }
}

// ------------------------------------------------------------- g09: linear ---

#[test]
fn g09_the_round_10_paths_stay_linear_on_64_kib() {
    let pad = "a".repeat(300);
    let long_lit = "[IPv6:0000:0000:0000:0000:0000:ffff:255.255.255.255]";
    let cases: Vec<(String, String, String, String)> = vec![
        (
            "dropped locals (the drop rule on every mailbox)".into(),
            "z@[IPv6:::1], ".into(),
            "\"a[IPv6:::1]\"@x.com, ".into(),
            "".into(),
        ),
        (
            "sentinel locals next to one literal".into(),
            "z@[IPv6:::1], ".into(),
            "\"a[198.51.100.77]\"@x.com, ".into(),
            "".into(),
        ),
        (
            "names equal to the address".into(),
            "".into(),
            "a@[IPv6:::1] <a@[IPv6:::1]>, ".into(),
            "".into(),
        ),
        (
            "names equal to the sentinel form".into(),
            "".into(),
            "\"a@[198.51.100.77]\" <a@[IPv6:::2]>, ".into(),
            "".into(),
        ),
        (
            "decoded literal hosts".into(),
            "".into(),
            format!("<a@[IPv6{BS}:::1]>, "),
            "".into(),
        ),
        (
            "decoded invalid literal hosts".into(),
            "".into(),
            format!("<a@[IPv6{BS}:g]>, "),
            "".into(),
        ),
        (
            "decoded literal hosts with trailing dots".into(),
            "".into(),
            format!("<a@[IPv6{BS}:{long_lit}]{}>, ", ".".repeat(40)),
            "".into(),
        ),
        (
            "locals at the cap with a literal host".into(),
            "".into(),
            format!("{}@[IPv6:::1], ", &pad[..290]),
            "".into(),
        ),
        (
            "locals just over the cap with a literal host".into(),
            "".into(),
            format!("{pad}{}@[IPv6:::1], ", &pad[..20]),
            "".into(),
        ),
        (
            "locals far over the early reject".into(),
            "".into(),
            format!("{pad}{pad}@{long_lit}, "),
            "".into(),
        ),
        (
            "lowercase growth next to a literal".into(),
            "".into(),
            format!("{}@[IPv6:::1], ", "\u{130}".repeat(150)),
            "".into(),
        ),
        (
            "one huge name with a literal, then the same host".into(),
            format!("\"{}\" ", "[IPv6:::1] ".repeat(2000)),
            "<a@[IPv6:::1]>, ".into(),
            "".into(),
        ),
    ];
    let failures: Vec<String> = cases
        .iter()
        .filter_map(|(label, head, unit, tail)| nonlinear(label, head, unit, tail))
        .collect();
    assert!(
        failures.is_empty(),
        "non-linear inputs:\n{}",
        failures.join("\n")
    );
}

#[test]
fn g10_junk_around_a_decoded_literal_host_is_not_a_literal_host() {
    // Nothing but the exact `[IPv6:BODY]` (and trailing dots) maps to the fixed host: anything
    // glued to it is a different host and `canonical_host` refuses it.
    for host in [
        "[IPv6{BS}:::1].com",
        "[IPv6{BS}:::1]com",
        "[IPv6{BS}:::1]]",
        "[[IPv6{BS}:::1]",
        "[IPv6{BS}:::1][IPv6{BS}:::2]",
        "[IPv6{BS}:::1]{BS}x",
        "x[IPv6{BS}:::1]",
        "x.[IPv6{BS}:::1]",
        "[IPv6{BS}:::1]:25",
        "[IPv6{BS}:::1]%eth0",
        "[ IPv6{BS}:::1]",
        "[IPv6{BS}::: 1]",
        "[IPv6{BS}:::1 ]x",
        "[IPv6{BS}:::1{BS}x]",
        "[IPv6{BS}:\u{ff1a}:1]",
        "[IPv6\u{ff1a}::1]",
        "[\u{ff29}Pv6{BS}:::1]",
        "[IPv6{BS}:\u{0661}::1]",
    ] {
        let host = host.replace("{BS}", BS);
        for input in [format!("<a@{host}>"), format!("<a@{host}>, {MARK}")] {
            let got = list(&input);
            assert!(
                got.iter().all(|a| a.local != "a"),
                "{input:?}: junk glued to a literal host was accepted: {got:?}"
            );
            assert!(
                got.iter().all(|a| a.domain == "[ipv6]"),
                "{input:?}: {got:?}"
            );
        }
    }
}
