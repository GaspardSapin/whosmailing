//! QA-9 adversarial suite of the bare IPv6 literal pass, adapted to the round-9 design: every
//! bare `[IPv6:...]` literal is swapped before parsing for one of two fixed IPv4 sentinels, and an
//! address whose host is the valid sentinel gets the fixed host `[ipv6]` (`IPV6_LITERAL_HOST`).
//! Nothing is written back from decoded text, so there is no placeholder to forge or restore.
//! (Rounds 7 and 8 restored the literal by text: the twin parse of `ad8bff0` and the restore
//! budget, both removed; the name of `e01` keeps the old vocabulary.)
//!
//! Black box, public API only, deterministic, no proptest. Goal: make an address or a name
//! receive text the sender did not write for it, give an address the host of another mailbox, or
//! make the work super-linear.
//!
//! | Section | What it attacks |
//! |---|---|
//! | `e01`..`e03` | encoded words that spell `[A.B.` for every pair prefix (Q / B / ISO-8859-1 / quoted-pair, up to 9,000 pairs, name / comment / local part / group), placeholders split across encoded-word boundaries and folds at every byte, ASCII-transparent and wide charsets, literals INSIDE Q words |
//! | `e04`..`e05` | 1,024+ addresses with a literal in the name and another in the host (no cross mapping), long literals in names and comments (six 300-byte literals in one name, 3,000 short ones in a comment) show the sentinel text |
//! | `e06`..`e07` | salvage-path inputs (broken fields), mixed IPv4 / IPv6 literals, upper-case tags, zone ids, IPv4-mapped, invalid bodies |
//! | `e08` | metamorphic check of the two code paths: a value without a literal gives the same result with a harmless IPv6 or IPv4 neighbour appended (host `[ipv6]`) |
//! | `e09` | work stays linear on 64 KiB values (encoded-word floods, literals inside Q words, the forging payload repeated, huge literals, R8-2: a 30 KB literal plus forging UTF-16 words) |
//! | `e10` | deterministic fuzz with the IPv4-spelling oracle and the "no invented literal" invariant |
//! | `d01`..`d04` | former defect R8-1 (fixed by the round-9 design, no longer `#[ignore]`d): decoded UTF-16 text that used to depend on the placeholder LENGTH must stay the sender's own text in the name, and the encoded address keeps its own host |
//!
//! The oracle (the IPv4 spelling of the same value) and the timing method are copies of the ones
//! of `qa_round7.rs`; no test input contains `[172.31.` apart from the oracle's own stand-ins.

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

fn check_all(label: &str, names: bool, inputs: impl IntoIterator<Item = String>) -> usize {
    let (mut total, mut bad) = (0, Vec::new());
    for input in inputs {
        total += 1;
        if let Some(message) = mismatch(&input, names) {
            bad.push(shorten(&message));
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

/// The text `[A.B.` for the first `k` pairs in order.
fn stream(k: usize) -> String {
    (0..k)
        .map(|n| format!("[{}.{}.", n >> 8, n & 255))
        .collect()
}

/// Q-encodes `text` for an RFC 2047 word: every byte outside `[A-Za-z0-9]` becomes `=XX`.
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

/// `None` when `unit` scales linearly from about 4 KiB to about 64 KiB, else why not.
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

// ------------------------------------------------- e01: pair exhaustion ---

#[test]
fn e01_encoded_words_that_spell_every_pair_prefix_never_get_a_literal_restored() {
    // The decoded text spells `[A.B.` for the first K pairs (the former placeholder prefixes), in
    // a Q word, a B word, an ISO-8859-1 Q word, a quoted-pair spelling and a comment, as a
    // name, a comment, a local part and a group name. The literals of the tail are the fixed
    // host, nothing else changes.
    let tails = [
        "a@[IPv6:::1], \"N\" <b@[IPv6:::2]>, c@x.com, d@[IPv6:::3], e@[10.0.0.1]",
        "(c [IPv6:::1]) a@[IPv6:::1]",
        "g: a@[IPv6:::1], b@x.com;",
    ];
    let mut inputs = Vec::new();
    for k in [1, 2, 9, 10, 99, 100, 255, 256, 257, 300, 1000, 4000] {
        let s = stream(k);
        let q = format!("=?utf-8?Q?{}?=", q_all(&s));
        let l1 = format!("=?iso-8859-1?Q?{}?=", q_all(&s));
        let b = format!("=?utf-8?B?{}?=", b64(s.as_bytes()));
        let qp = s.replace('.', "\\.");
        for word in [&q, &l1, &b] {
            for tail in tails {
                inputs.push(format!("{word} <w@x.com>, {tail}"));
                inputs.push(format!("{tail}, {word} <w@x.com>"));
                inputs.push(format!("w@x.com ({word}), {tail}"));
                inputs.push(format!("{word}@x.com, {tail}"));
                inputs.push(format!("g: {word} <w@x.com>; {tail}"));
                inputs.push(format!("\"{word}\" <w@x.com>, {tail}"));
            }
        }
        for tail in tails {
            inputs.push(format!("{qp} <w@x.com>, {tail}"));
            inputs.push(format!("w@x.com ({qp}), {tail}"));
        }
    }
    let total = check_all("pair prefixes spelled by decoded text", true, inputs);
    assert!(total >= 700, "{total}");

    // The plainest case spelled out.
    let name = "=?utf-8?Q?=5B0.0.0.0=5D_=5B0.1.0.1=5D?= <w@x.com>, z@[IPv6:::1], y@[IPv6:::2]";
    let got = list(name);
    assert_eq!(got[0].name, "[0.0.0.0] [0.1.0.1]");
    assert_eq!(got[1].domain, "[ipv6]");
    assert_eq!(got[2].domain, "[ipv6]");
}

#[test]
fn e02_a_placeholder_split_across_encoded_words_and_folds_stays_text() {
    // `[0.0.0.0]` and `[0.1.0.1]` cut at every byte into two encoded words (adjacent, a space,
    // a CRLF fold, an LF + tab fold, mixed Q / B), in a name, a comment and a quoted-string
    // neighbour. Raw bytes hold no `[`; only the decoded text spells the former placeholder.
    let mut inputs = Vec::new();
    for text in ["[0.0.0.0]", "[0.1.0.1]", "[0.0.0.1]"] {
        for cut in 1..text.len() {
            let (left, right) = text.split_at(cut);
            let lq = format!("=?utf-8?Q?{}?=", q_all(left));
            let rq = format!("=?utf-8?Q?{}?=", q_all(right));
            let lb = format!("=?utf-8?B?{}?=", b64(left.as_bytes()));
            let rb = format!("=?iso-8859-1?B?{}?=", b64(right.as_bytes()));
            for (l, r) in [(&lq, &rq), (&lb, &rb), (&lq, &rb)] {
                for sep in ["", " ", "\r\n ", "\n\t", "  \r\n  "] {
                    let word = format!("{l}{sep}{r}");
                    for shape in [
                        "{W} <x@y.com>",
                        "x@y.com ({W})",
                        "{W}@y.com",
                        "g: {W} <x@y.com>;",
                    ] {
                        let t = shape.replace("{W}", &word);
                        inputs.push(format!("{t}, z@[IPv6:::1], w@[IPv6:::2]"));
                        inputs.push(format!("z@[IPv6:::1], {t}, w@[IPv6:::2]"));
                    }
                }
            }
        }
    }
    let total = check_all("split placeholder text", true, inputs);
    assert!(total >= 1000, "{total}");
}

#[test]
fn e03_charsets_and_literals_inside_words() {
    // (a) Words in every charset family that decode to text spelling a placeholder, next to
    // literals OUTSIDE the words: the oracle applies. Wide charsets are spelled with their own
    // encoding (UTF-16 with NUL bytes, UTF-7 with `+AFs-`).
    let spelled = ["[0.0.0.0]", "[0.1.0.0]", "[0.0.0.1]", "[0.2.0.1]"];
    let mut inputs = Vec::new();
    for s in spelled {
        let transparent = [
            "utf-8",
            "us-ascii",
            "iso-8859-1",
            "iso-8859-15",
            "windows-1252",
            "windows-1251",
            "koi8-r",
            "iso-2022-jp",
            "shift_jis",
            "euc-jp",
            "gbk",
            "gb18030",
            "big5",
            "euc-kr",
            "x-unknown-charset",
        ];
        let mut words: Vec<String> = transparent
            .iter()
            .flat_map(|cs| {
                [
                    format!("=?{cs}?Q?{}?=", q_all(s)),
                    format!("=?{cs}?B?{}?=", b64(s.as_bytes())),
                ]
            })
            .collect();
        let be: Vec<u8> = s.bytes().flat_map(|b| [0, b]).collect();
        let le: Vec<u8> = s.bytes().flat_map(|b| [b, 0]).collect();
        words.push(format!("=?utf-16be?B?{}?=", b64(&be)));
        words.push(format!("=?utf-16le?B?{}?=", b64(&le)));
        words.push(format!("=?utf-16be?Q?{}?=", {
            be.iter().map(|b| format!("={b:02X}")).collect::<String>()
        }));
        words.push(format!("=?utf-7?Q?+AFs-{}+AF0-?=", &s[1..s.len() - 1]));
        for w in &words {
            for shape in ["{W} <x@y.com>", "x@y.com ({W})", "\"q\" <x@y.com> {W}"] {
                let t = shape.replace("{W}", w);
                inputs.push(format!("{t}, z@[IPv6:::1], w@[IPv6:::2]"));
            }
        }
    }
    let total = check_all("charsets", true, inputs);
    assert!(total >= 400, "{total}");

    // (b) A literal INSIDE a Q word of an ASCII-transparent charset decodes to the literal text
    // and is handled like the IPv4 spelling (formerly it was "restored" from the placeholder).
    let mut inputs = Vec::new();
    for cs in [
        "utf-8",
        "iso-8859-1",
        "windows-1252",
        "koi8-r",
        "iso-2022-jp",
        "shift_jis",
        "gbk",
        "euc-kr",
    ] {
        for body in [
            "[IPv6:::1]",
            "x_[IPv6:::1]_y",
            "a=40[IPv6:::1]",
            "[IPv6:::1]=40y.com",
            "[IPv6:::1][IPv6:::2]",
        ] {
            let w = format!("=?{cs}?Q?{body}?=");
            for shape in [
                "{W} <x@y.com>",
                "x@y.com ({W})",
                "{W}",
                "\"n\" <{W}>",
                "{W} (c), z@[IPv6:::3]",
                "z@[IPv6:::3], {W}",
            ] {
                inputs.push(shape.replace("{W}", &w));
            }
        }
    }
    check_all("literals inside ASCII-transparent words", true, inputs);
}

#[test]
fn e03b_a_literal_inside_a_wide_charset_word_is_garbled_but_harms_nobody() {
    // A literal inside a UTF-16 / UTF-7 word decodes to something else, so it is simply not
    // recognised there (the IPv4 spelling garbles too, differently). Invariants only:
    // the neighbours keep their exact results, nothing is invented, and no returned name holds
    // a literal the sender did not write.
    let neighbours = "n@x.com, z@[IPv6:::7], \"Q\" <y@[IPv6:::8]>";
    for cs in [
        "utf-16",
        "utf-16le",
        "utf-16be",
        "utf-7",
        "utf-32",
        "x-user-defined",
    ] {
        for body in [
            "[IPv6:::1]",
            "+AFs-[IPv6:::1]+AF0-",
            "a[IPv6:::1]b[IPv6:::2]",
        ] {
            for shape in ["{W} <w@x.com>", "w@x.com ({W})", "{W}"] {
                let w = format!("=?{cs}?Q?{body}?=");
                let input = format!("{}, {neighbours}", shape.replace("{W}", &w));
                let got = list(&input);
                assert_eq!(
                    invented_domain(input.as_bytes(), &got),
                    None,
                    "{input:?} -> {got:?}"
                );
                let tail: Vec<_> = got
                    .iter()
                    .filter(|a| a.local == "n" || a.local == "z" || a.local == "y")
                    .map(|a| (a.local.as_str(), a.domain.as_str()))
                    .collect();
                assert_eq!(
                    tail,
                    [("n", "x.com"), ("z", "[ipv6]"), ("y", "[ipv6]")],
                    "{input:?}"
                );
                let written: Vec<String> = literals(input.as_bytes())
                    .iter()
                    .map(|&(s, e)| input[s..e].to_owned())
                    .collect();
                for a in &got {
                    for (s, e) in literals(a.name.as_bytes()) {
                        assert!(
                            written.contains(&a.name[s..e].to_owned()),
                            "{input:?}: name {:?} holds a literal that was never written",
                            a.name
                        );
                    }
                }
            }
        }
    }
}

// ------------------------------------- e04..e05: many literals (formerly: restore budget) ---

#[test]
fn e04_up_to_1024_addresses_each_keep_their_own_name_and_host() {
    // Address i: name = literal 2i (quoted), host = literal 2i+1. The first 1,024 addresses
    // come back in order, each with its own local part, the sentinel text as the name and the
    // fixed host; N = 1,025 and 2,000 keep the cap.
    for n in [
        1_usize, 2, 127, 128, 255, 256, 257, 511, 512, 1023, 1024, 1025, 2000,
    ] {
        let input = (0..n)
            .map(|i| {
                format!(
                    "\"[IPv6:::{:x}]\" <u{i}@[IPv6:::{:x}]>",
                    2 * i + 1,
                    2 * i + 2
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        if input.len() > MAX_HEADER_BYTES {
            continue;
        }
        let got = list(&input);
        assert_eq!(got.len(), n.min(MAX_ADDRESSES), "n = {n}");
        for (i, a) in got.iter().enumerate() {
            assert_eq!(a.local, format!("u{i}"), "n = {n} i = {i}");
            assert_eq!(a.name, "[198.51.100.77]", "n = {n} i = {i}");
            assert_eq!(a.domain, "[ipv6]", "n = {n} i = {i}");
        }
        assert_eq!(first_address(input.as_bytes()), got.first().cloned());
        assert_eq!(mismatch(&input, true), None, "n = {n}");
    }
    // The same value with the names as comments and the host in an angle route.
    let input = (0..600)
        .map(|i| format!("u{i}@[IPv6:::{:x}] (c [IPv6:::{:x}])", i + 1, i + 1000))
        .collect::<Vec<_>>()
        .join(", ");
    assert_eq!(mismatch(&input, true), None);
}

#[test]
fn e05_long_literals_in_names_and_comments_show_the_sentinel_text() {
    // Round 9: nothing is written back, so a literal of any length in a name or a comment shows
    // as a short sentinel (the invalid ones, here `a`/`b`.. bodies that are not an IPv6 address,
    // as `[198.51.100.256]`; the valid ones as `[198.51.100.77]`), and the host is the fixed one.
    let body = |c: char| c.to_string().repeat(300);
    let lit: Vec<String> = ['a', 'b', 'c', 'd', 'e', 'f']
        .iter()
        .map(|&c| format!("[IPv6:{}]", body(c)))
        .collect();
    let invalid = "[198.51.100.256]";

    // (a) six DIFFERENT 300-byte literals glued in one quoted name.
    let input = format!("\"{}\" <u@[IPv6:::1]>", lit.concat());
    let got = list(&input);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].name, invalid.repeat(6));
    assert_eq!(got[0].domain, "[ipv6]");

    // (b) the same in a comment, with the host literal FIRST and LAST.
    for input in [
        format!("u@[IPv6:::1] ({})", lit.join(" ")),
        format!("({}) u@[IPv6:::1]", lit.join(" ")),
        format!("u@[IPv6:::1] ({}) ", lit.concat()),
    ] {
        let got = list(&input);
        assert_eq!(got.len(), 1, "{}", shorten(&input));
        assert_eq!(got[0].domain, "[ipv6]");
        assert!(got[0].name.starts_with(invalid), "{}", got[0].name);
        assert!(got[0].name.chars().count() <= 6 * invalid.len() + 5);
    }

    // (c) 3,000 short valid literals in one comment: the name is the first 256 characters of the
    // space-joined sentinels, and two real addresses around it get the fixed host.
    let shorts: Vec<String> = (0..3000).map(|i| format!("[IPv6:{i:x}::1]")).collect();
    let joined = vec!["[198.51.100.77]"; 3000].join(" ");
    let mut want: String = joined.chars().take(256).collect();
    want.truncate(want.trim_end().len());
    let input = format!("a@[IPv6:::1] ({}), b@[IPv6:::2]", shorts.join(" "));
    let got = list(&input);
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].name, want);
    assert_eq!(got[0].domain, "[ipv6]");
    assert_eq!(got[1].domain, "[ipv6]");

    // (d) an ADDRESS holding many literals: a quoted local part of literal-looking text is far
    // over 320 bytes, so it is dropped exactly as the IPv4 spelling is, and the next address
    // survives.
    let local: String = (0..200).map(|i| format!("[IPv6:{i:x}]")).collect();
    let input = format!("\"{local}\"@[IPv6:::1], k@[IPv6:::2]");
    assert_eq!(mismatch(&input, true), None);
    assert_eq!(pairs(&input), [("k".to_owned(), "[ipv6]".to_owned())]);

    // (e) names that mix the literal with ZWSP padding (stripped): the visible name is the oracle's.
    let padded = format!("\"{}[IPv6:::5]\" <u@[IPv6:::6]>", "\u{200B}".repeat(1500));
    assert_eq!(list(&padded)[0].name, "[198.51.100.77]");
}

// ----------------------------- e06..e07: salvage, mixed literals, odd spellings ---

#[test]
fn e06_salvage_path_inputs_follow_the_oracle() {
    // Fields `mail-parser` cannot make sense of: the salvage pass gets the rewritten value (the
    // sentinels) and gives the same result as the IPv4 spelling.
    let broken = [
        "John <john@[IPv6:::1]",
        "John <john@[IPv6:2001:db8::1]",
        "\"John <john@[IPv6:::1]>",
        "(John john@[IPv6:::1]",
        "john@[IPv6:::1] <",
        "<<john@[IPv6:::1]>",
        "x@[IPv6:::1] y@[IPv6:::2] <",
        "<z@[IPv6:::9> john@[IPv6:::1]",
        "\"unterminated john@[IPv6:::1]",
        "a, b, john@[IPv6:::1];;; <",
        "john@[IPv6:::1]>",
        "john@[IPv6:::1] \"",
        "<john@[IPv6:::1] \"> junk",
        "x@[10.0.0.1] \"john@[IPv6:::1]",
        "=?utf-8?Q?n?= <john@[IPv6:::1]",
        "=?utf-8?B?bg==?= john@[IPv6:::1] (",
        "\\\"john@[IPv6:::1]\\\"",
        "<john@[IPv6:::1]> <",
        "[IPv6:::1] <john@[IPv6:::2]",
        "<john@[IPv6:::1] (c [IPv6:::2]",
        "john@[IPv6:::1]\u{FFFD}\u{FFFD} <",
    ];
    let mut inputs = Vec::new();
    for b in broken {
        inputs.push(b.to_owned());
        inputs.push(format!("{b}, k@x.com"));
        inputs.push(format!("k@x.com, {b}"));
        inputs.push(format!("{b}\r\n junk"));
        inputs.push(format!("\u{FFFD}{b}"));
    }
    check_all("salvage", true, inputs);

    // The salvage token of invalid UTF-8 input.
    let mut bytes = b"\xFF\xFE John <john@[IPv6:::1]".to_vec();
    let got = parse_address_list(&bytes);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].domain, "[ipv6]");
    bytes.extend_from_slice(b"\xC3");
    let got = parse_address_list(&bytes);
    assert!(got.iter().all(|a| a.domain == "[ipv6]"), "{got:?}");

    // A literal-bearing salvage must not give an address text the sender wrote for another: a
    // token that spells an IPv4 literal next to a real literal keeps its own host.
    let got = list("John <john@[0.0.0.0] , z@[IPv6:::1]");
    assert_eq!(
        invented_domain(b"John <john@[0.0.0.0] , z@[IPv6:::1]", &got),
        None
    );
}

#[test]
fn e07_literal_spellings_mixed_with_ipv4_and_look_alikes() {
    // Exact results for the odd spellings (None = dropped).
    // Round 9: every valid literal gets the one fixed host `[ipv6]`.
    let table: [(&str, Option<&str>); 22] = [
        ("a@[IPv6:::1]", Some("[ipv6]")),
        ("a@[IPV6:::1]", Some("[ipv6]")),
        ("a@[ipv6:::1]", Some("[ipv6]")),
        ("a@[iPv6:2001:DB8::ABCD]", Some("[ipv6]")),
        ("a@[IPv6:::ffff:1.2.3.4]", Some("[ipv6]")),
        ("a@[IPv6:::FFFF:1.2.3.4]", Some("[ipv6]")),
        ("a@[IPv6:64:ff9b::192.0.2.33]", Some("[ipv6]")),
        ("a@[IPv6:::]", Some("[ipv6]")),
        ("a@[IPv6:1:2:3:4:5:6:7:8]", Some("[ipv6]")),
        ("a@[IPv6:fe80::1%eth0]", None),
        ("a@[IPv6:fe80::1%25eth0]", None),
        ("a@[IPv6:1:2:3]", None),
        ("a@[IPv6:1:2:3:4:5:6:7:8:9]", None),
        ("a@[IPv6:12345::1]", None),
        ("a@[IPv6:::ffff:1.2.3.256]", None),
        ("a@[IPv6:]", None),
        ("a@[IPv6]", None),
        ("a@[IPv6 :::1]", None),
        ("a@[ IPv6:::1]", None),
        ("a@[IPv6:::1", None),
        ("a@IPv6:::1]", None),
        ("a@[IPv6:::g]", None),
    ];
    for (input, domain) in table {
        let alone = pairs(input);
        let with_neighbours = pairs(&format!(
            "n@[10.0.0.1], {input}, m@[IPv6:::9], o@[0.0.0.0], p@[0.1.0.0]"
        ));
        if let Some(d) = domain {
            assert_eq!(alone, [("a".to_owned(), d.to_owned())], "{input}");
        } else {
            assert!(
                alone.is_empty() || alone.iter().all(|(_, d)| !d.starts_with("[IPv6")),
                "{input}: {alone:?}"
            );
        }
        // Neighbours always survive, in order, with their own hosts.
        let others: Vec<_> = with_neighbours
            .iter()
            .filter(|(l, _)| l != "a")
            .cloned()
            .collect();
        let expect_others = [
            ("n", "[10.0.0.1]"),
            ("m", "[ipv6]"),
            ("o", "[0.0.0.0]"),
            ("p", "[0.1.0.0]"),
        ];
        let expect_others: Vec<(String, String)> = expect_others
            .iter()
            .map(|(l, d)| ((*l).to_owned(), (*d).to_owned()))
            .collect();
        assert_eq!(others, expect_others, "{input}");
        if domain.is_some() {
            assert_eq!(with_neighbours.len(), 5, "{input}");
            assert_eq!(with_neighbours[1].0, "a", "{input}");
        }
        let full = format!("n@[10.0.0.1], {input}, m@[IPv6:::9], o@[0.0.0.0], p@[0.1.0.0]");
        assert_eq!(mismatch(&full, true), None, "{input}");
    }
}

#[test]
fn e07b_ipv4_literals_that_look_like_placeholders_in_every_position() {
    // The sender's IPv4 literals (`[0.0.0.0]` ... `[0.9.9.9]`, the first pairs, index 0 and 1)
    // next to IPv6 literals, in hosts, names, comments and routes: each keeps its own host and
    // order.
    let mut v4s = Vec::new();
    for a in [0, 1, 2] {
        for b in [0, 1, 2, 9, 10] {
            for c in [0, 1] {
                v4s.push(format!("[{a}.{b}.{c}.0]"));
                v4s.push(format!("[{a}.{b}.0.{c}]"));
            }
        }
    }
    let mut inputs = Vec::new();
    for s in &v4s {
        inputs.push(format!("a@{s}, b@[IPv6:::1], c@{s}, d@[IPv6:::2]"));
        inputs.push(format!("b@[IPv6:::1], a@{s}, d@[IPv6:::2] ({s})"));
        inputs.push(format!(
            "\"{s}\" <a@[IPv6:::1]>, \"{s} [IPv6:::2]\" <c@{s}>"
        ));
        inputs.push(format!("g: a@{s}, b@[IPv6:::1];, d@[IPv6:::2]"));
        inputs.push(format!("({s}) a@[IPv6:::1] ({s} [IPv6:::2]) , {s} <z@{s}>"));
    }
    let total = check_all("IPv4 look-alike placeholders", true, inputs);
    assert!(total >= 250, "{total}");
}

// ---------------------------------------------- e08: values without a literal ---

#[test]
fn e08_values_without_a_literal_are_untouched_by_a_literal_neighbour() {
    // Two code paths: no literal (one parse, as is) and with a literal (rewritten, parsed twice).
    // Whatever the first part of the value is, appending an IPv4 neighbour or an IPv6 neighbour
    // must give the same addresses for it. The corpus holds literal-less text that looks like
    // IPv6 literals, placeholders and encoded words.
    let corpus = [
        "a@x.com",
        "\"N\" <a@x.com>, b@y.org",
        "[IPv6:::1",
        "a@[IPv6:::1",
        "a@[IPv6:::g]",
        "a@[IPv6:fe80::1%eth0]",
        "a@[IPv6:1:2:3]x",
        "[IPv6: <a@x.com>",
        "[IPv6:] <a@x.com>",
        "=?utf-8?Q?=5B0.0.0.0=5D?= <a@x.com>",
        "=?utf-8?Q?=5B0.0.0.0=5D?= <a@[0.0.0.0]>",
        "=?utf-8?Q?a=40=5B0.0.0.0=5D?=",
        "a@[0.0.0.0], b@[0.0.0.1], c@[0.1.0.0]",
        "(c [0.0.0.0]) a@x.com",
        "\"[0.0.0.0]\" <a@x.com>",
        "g: a@x.com, [IPv6:::1;",
        "John <john@example.com",
        "=?utf-8?Q?[IPv6:?= <a@x.com>",
        "=?utf-8?B?!!!?= <a@x.com>",
        "=?utf-16be?Q?=00[=000=00.=000=00.=000=00.=000=00]?= <a@x.com>",
        "a@x.com (= [IPv6:",
        "<a@x.com> [IPv6",
        "undisclosed-recipients:;",
    ];
    for base in corpus {
        let plain = list(base);
        for (v6, v4) in [
            ("w@[IPv6:::9]", "w@[10.9.9.9]"),
            ("(c [IPv6:::9])", "(c [10.9.9.9])"),
        ] {
            for sep in [", ", ",\r\n ", "; "] {
                let with6 = list(&format!("{base}{sep}{v6}"));
                let with4 = list(&format!("{base}{sep}{v4}"));
                // Compare only the part that precedes the neighbour: the neighbour may merge
                // with the base through `mail-parser`'s own quirks (the same for both spellings).
                assert_eq!(with6.len(), with4.len(), "{base:?} {sep:?} {v6}");
                let n = plain.len().min(with6.len());
                for (a, b) in with6.iter().zip(&with4).take(n.saturating_sub(1)) {
                    assert_eq!(a, b, "{base:?} {sep:?} {v6}");
                }
                let doms: Vec<_> = with6
                    .iter()
                    .zip(&with4)
                    .map(|(a, b)| {
                        (
                            a.local.clone(),
                            a.domain == b.domain
                                // `[ipv6]` only where the IPv4 spelling has the neighbour's own host
                                // (or the base spelled `[ipv6]` itself): per mailbox, not "any".
                                || (a.domain == "[ipv6]" && b.domain == "[10.9.9.9]"),
                        )
                    })
                    .collect();
                assert!(doms.iter().all(|(_, ok)| *ok), "{base:?}: {doms:?}");
            }
        }
    }
}

// ----------------------------------------------------------------- e09: linear ---

#[test]
fn e08b_invented_domain_catches_a_host_that_moved_to_another_mailbox() {
    // The invariant helper itself: `[ipv6]` on a mailbox whose own host is not an IPv6 literal
    // is reported even though the value holds a literal for another mailbox.
    let input = b"a@x.com, z@[IPv6:::1]";
    let good = list("a@x.com, z@[IPv6:::1]");
    assert_eq!(invented_domain(input, &good), None);
    let mut moved = good.clone();
    moved[0].domain = "[ipv6]".to_owned();
    assert!(invented_domain(input, &moved).is_some());
    let mut verbatim = good;
    verbatim[1].domain = "[IPv6:::1]".to_owned();
    assert!(invented_domain(input, &verbatim).is_some());
}

#[test]
fn e09_hostile_64_kib_values_stay_linear() {
    let payload = {
        // The R8-1 forging payload (encoded UTF-16 with an IPv6 literal inside): the work per
        // value must stay a bounded number of parses even when the payload is repeated.
        let taken: String = (0..9).map(|n| format!("[0.{n}.")).collect();
        let forge: String = "[0.9.0.1]".chars().map(|c| format!("=00{c}")).collect();
        (
            taken,
            format!("=?utf-16be?Q?[IPv6:::0]Z{forge}?= <a@x.com>, "),
        )
    };
    let cases: Vec<(String, String, String, String)> = vec![
        (
            "encoded-word flood spelling pairs".into(),
            "z@[IPv6:::1], ".into(),
            "=?utf-8?Q?=5B1.2.=5B3.4.=5B5.6.?= <q@x.com>, ".into(),
            "".into(),
        ),
        (
            "B-word flood spelling pairs, one literal last".into(),
            "".into(),
            "=?utf-8?B?WzAuMC4wLjBd?= <q@x.com>, ".into(),
            "z@[IPv6:::1]".into(),
        ),
        (
            "literals inside Q words".into(),
            "".into(),
            "=?utf-8?Q?[IPv6:::1]?= <q@x.com>, ".into(),
            "".into(),
        ),
        (
            "literals inside Q words, one address".into(),
            "q@x.com (".into(),
            "=?utf-8?Q?[IPv6:::1]?= ".into(),
            ")".into(),
        ),
        (
            "decoded placeholders next to literals in one name".into(),
            "(".into(),
            "=?utf-8?Q?=5B0.0.0.0=5D?= [IPv6:::1] ".into(),
            ") q@[IPv6:::2]".into(),
        ),
        (
            "wide-charset words with literals inside".into(),
            "".into(),
            "=?utf-16be?Q?[IPv6:::1]Z?= <q@x.com>, ".into(),
            "".into(),
        ),
        (
            "forging payload repeated (R8-1 shape)".into(),
            payload.0.clone(),
            payload.1.clone(),
            "z@[IPv6:::1]".into(),
        ),
        (
            "adjacent literals, no separator".into(),
            "q@[IPv6:::1]".into(),
            "[IPv6:1::2]".into(),
            "".into(),
        ),
        (
            "literals in comments".into(),
            "".into(),
            "q@x.com ([IPv6:::1] [IPv6:::2]), ".into(),
            "".into(),
        ),
        (
            "1,024-address cap with names and hosts".into(),
            "".into(),
            "\"[IPv6:::1]\" <q@[IPv6:::2]>, ".into(),
            "".into(),
        ),
        (
            "30,000-byte literal, decoded placeholders".into(),
            "".into(),
            format!("=?utf-8?Q?=5B0.0.0.0=5D?= [IPv6:{}] ", "a".repeat(30_000)),
            "q@[IPv6:::1]".into(),
        ),
        (
            // R8-2: forged references to ONE big literal made the former restore quadratic
            // (every forging word expanded to the whole 30 KB). Nothing is restored: the
            // literal is one sentinel and each word is decoded once.
            "R8-2 shape: 30 KB literal plus about 395 forging UTF-16 words".into(),
            format!("([IPv6:{}]) ", "a".repeat(30_000)),
            format!(
                "{} <a@x.com>, ",
                forging_word("[IPv6:::0]", "Z", "[0.9.0.1]")
            ),
            "z@[IPv6:::1]".into(),
        ),
        (
            "pair prefixes in comments, literals after".into(),
            "".into(),
            "([0.0.[0.1.[0.2.[1.2.[3.4.) ".into(),
            " q@[IPv6:::1], r@[IPv6:::2]".into(),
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

// ------------------------------------------------------------------ e10: fuzz ---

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

#[test]
fn e10_random_sequences_follow_the_oracle() {
    // Decoded-text tokens in several charsets (no word holds a literal and none depends on the
    // former placeholder length), pair prefixes, literals of both families, structure.
    let tokens: &[&str] = &[
        "z@[IPv6:::1]",
        "y@[IPv6:2001:db8::1]",
        "[IPv6:::2]",
        "[IPV6:::3]",
        "w@[10.0.0.1]",
        "[0.0.0.0]",
        "[0.1.0.0]",
        "[0.0.0.1]",
        "[0.2.",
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
        "=?utf-8?Q?=5B0.0.0.0=5D?=",
        "=?utf-8?Q?=5B0.0.?=",
        "=?utf-8?Q?0.0=5D?=",
        "=?utf-8?B?WzAuMS4w?=",
        "=?iso-8859-1?Q?=5B0.1.0.0=5D?=",
        "=?utf-16be?Q?=00[=000=00.=000=00.=000=00.=000=00]?=",
        "=?utf-7?Q?+AFs-0.0.0.0+AF0-?=",
        "=?gbk?Q?=5B0.0.0.1=5D?=",
        "=?x-bogus?Q?=5B0.0.0.0=5D?=",
        "=?utf-8?Q?a=40=5B0.0.0.0=5D?=",
        "\\",
        "\\.",
    ];
    for (seed, label) in [
        (0x9E37_79B9_u64, "A"),
        (0xC0FF_EE11, "B"),
        (0x1234_5678, "C"),
    ] {
        let inputs = random(tokens, seed, 8000, 12);
        check_all(&format!("fuzz {label}"), true, inputs);
    }
}

// --------------------------------------------------- d01..d04: R8-1 (defect) ---

/// Round 8 forged a placeholder through decoded text that depended on the placeholder LENGTH
/// (the lowest free pair grew from `[0.9.` to `[0.10.` once `[0.0.` .. `[0.8.` were spelled).
/// Since round 9 there is no placeholder to forge: the sentinel is 15 bytes whatever the text around it.
/// `NINE` and `stream` keep the round-8 shape of the inputs (nine pair prefixes in a comment).
const NINE: usize = 9;

/// `text` as an RFC 2047 Q payload of UTF-16BE: a NUL byte before every character.
fn utf16be_q(text: &str) -> String {
    text.chars().map(|c| format!("=00{c}")).collect()
}

/// A word whose bytes are the literal (a 15-byte sentinel after the rewrite), one `Z` (so the
/// UTF-16 pairs stay aligned: 16 bytes), and the UTF-16BE spelling of `forged`. The decoded name
/// holds `forged` as the sender wrote it, and no literal.
fn forging_word(literal: &str, shift: &str, forged: &str) -> String {
    format!("=?utf-16be?Q?{literal}{shift}{}?=", utf16be_q(forged))
}

#[test]
fn d01_a_name_must_not_receive_a_literal_the_sender_wrote_elsewhere() {
    // `z` owns `[IPv6:::1]`. The name of `a` is an encoded word (UTF-16BE) that DECODES to
    // `[0.9.0.1]`, an IPv4 literal the sender wrote, and nothing else of the sender's
    // spelling is a literal. The name must be that text.
    let taken = stream(NINE);
    let word = forging_word("[IPv6:::0]", "Z", "[0.9.0.1]");
    let input = format!("({taken}) {word} <a@x.com>, z@[IPv6:::1]");
    let got = list(&input);
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(got[1].domain, "[ipv6]");
    assert!(
        got[0].name.contains("[0.9.0.1]") && !got[0].name.to_ascii_lowercase().contains("[ipv6:"),
        "name of a@x.com is {:?}: the decoded text `[0.9.0.1]` was replaced by a literal",
        got[0].name
    );
}

#[test]
fn d02_an_encoded_address_must_not_receive_the_domain_of_another_address() {
    // The encoded address decodes to `<garbage>a@[0.9.0.1]`. Its domain must be that IPv4
    // literal, not the `[ipv6]` of the next address.
    let taken = stream(NINE);
    let word = forging_word("[IPv6:::0]", "Z", "a@[0.9.0.1]");
    let input = format!("({taken}) {word}, z@[IPv6:::1]");
    let got = list(&input);
    let encoded: Vec<_> = got.iter().filter(|a| a.local.ends_with('a')).collect();
    assert_eq!(encoded.len(), 1, "{got:?}");
    assert_eq!(
        encoded[0].domain, "[0.9.0.1]",
        "domain of the encoded address: {got:?}"
    );
    assert_eq!(
        got.iter().filter(|a| a.domain == "[ipv6]").count(),
        1,
        "the literal of z@ was copied into another address: {got:?}"
    );
}

#[test]
fn d03_the_hole_is_not_specific_to_one_boundary_or_byte_order() {
    // A longer pair stream (99 prefixes, the former 99 -> 100 boundary) and UTF-16LE (the NUL
    // FOLLOWS each character; a leading `Z` shifts the pairs). The former boundary needed no `Z`;
    // the 15-byte sentinel does, to keep the UTF-16 pairs aligned and the forged text readable.
    let mut failures = Vec::new();
    for (k, shift) in [(9, "Z"), (99, "Z")] {
        let forged = format!("[0.{k}.0.1]");
        let input = format!(
            "({}) {} <a@x.com>, z@[IPv6:::1]",
            stream_low(k),
            forging_word("[IPv6:::0]", shift, &forged)
        );
        let got = list(&input);
        if got.first().is_none_or(|a| {
            a.name.to_ascii_lowercase().contains("[ipv6:") || !a.name.contains(&forged)
        }) {
            failures.push(format!(
                "be, boundary {k}: {:?}",
                got.first().map(|a| &a.name)
            ));
        }
    }
    let taken = stream_low(9);
    let le: String = "[0.9.0.1]".chars().map(|c| format!("{c}=00")).collect();
    let input = format!("({taken}) =?utf-16le?Q?Z[IPv6:::0]{le}?= <a@x.com>, z@[IPv6:::1]");
    let got = list(&input);
    if got.first().is_none_or(|a| {
        a.name.to_ascii_lowercase().contains("[ipv6:") || !a.name.contains("[0.9.0.1]")
    }) {
        failures.push(format!("le + Z: {:?}", got.first().map(|a| &a.name)));
    }
    assert!(failures.is_empty(), "forged names: {failures:?}");
}

/// `[0.0.` .. `[0.(k-1).`: the lowest `k` pairs of the first row.
fn stream_low(k: usize) -> String {
    (0..k).map(|n| format!("[0.{n}.")).collect()
}

#[test]
fn d04_every_word_of_a_flood_keeps_its_decoded_text() {
    let taken = stream_low(9);
    let words: String = (0..10)
        .map(|i| {
            format!(
                "{} <u{i}@x.com>, ",
                forging_word("[IPv6:::0]", "Z", &format!("[0.9.0.{}]", i % 3))
            )
        })
        .collect();
    let input = format!("({taken}) {words}z@[IPv6:::1], y@[IPv6:::2], x@[IPv6:::3]");
    let got = list(&input);
    let bad: Vec<_> = got
        .iter()
        .filter(|a| {
            a.local.starts_with('u')
                && (a.name.to_ascii_lowercase().contains("[ipv6:") || !a.name.contains("[0.9.0."))
        })
        .map(|a| a.local.as_str())
        .collect();
    assert!(bad.is_empty(), "{} names got a literal: {bad:?}", bad.len());
}
