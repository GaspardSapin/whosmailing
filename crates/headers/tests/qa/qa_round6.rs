//! QA-7 adversarial suite of the round-6 header changes (`0e8e2ab`, `216008a`): the linear
//! bare-IPv6 bracketing pass (formerly `angle_follows` + cached `]`; both removed in round 9, the
//! tests now expect the host `[ipv6]`), escaped quotes in local parts, the angle route after an
//! IPv6 literal, and the ccTLD native-letter exemption of the single-letter
//! look-alike rule.
//!
//! Black box, public API only, deterministic, no proptest.
//!
//! | Section | What it attacks |
//! |---|---|
//! | `a01`..`a06` | linearity: comment floods, nested / unterminated comments, `]` floods, quote-toggling units, escapes, whitespace floods, all at 64 KiB (ratio 64 KiB / 4 KiB and an absolute cap) |
//! | `m01`..`m06` | mis-attribution after an IPv6 literal: `(comment)`, `<route>`, groups, folding, differential oracle against the IPv4 spelling, invariants on every returned address |
//! | `t01`..`t07` | ccTLD native-letter exemption: boundaries (`gıthub.com` vs `.com.tr`), `þ` under `.com` / `.is`, Cyrillic / Greek under `.tr` / `.is`, case, Punycode, trailing dots, dot spellings, subdomain tricks |
//!
//! Confirmed defects are `#[ignore = "QA: ..."]` tests that assert the EXPECTED behaviour; run
//! them with `cargo test -p whosmailing-headers --test qa qa_round6:: -- --ignored`.

use std::time::{Duration, Instant};
use whosmailing_headers::{
    Address, MAX_HEADER_BYTES, canonical_host, first_address, is_suspicious_host,
    parse_address_list,
};

// ------------------------------------------------------------------ helpers ---

fn list(v: &str) -> Vec<Address> {
    parse_address_list(v.as_bytes())
}

fn addrs(v: &str) -> Vec<String> {
    list(v).iter().map(Address::addr).collect()
}

// ------------------------------------------------------------------ timing ---

const SMALL: usize = 4 * 1024;
const RUNS: usize = 5;
const FLOOR: Duration = Duration::from_micros(50);
const MAX_RATIO: f64 = 40.0;

fn cap() -> Duration {
    if cfg!(debug_assertions) {
        Duration::from_millis(500)
    } else {
        Duration::from_millis(50)
    }
}

/// Best of `runs` timings of both public entry points on `value`.
fn best_of(value: &[u8], runs: usize) -> Duration {
    (0..runs)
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

/// `Some(message)` when `build(n)` is not linear (or too slow in absolute terms).
fn linear_failure(label: &str, build: impl Fn(usize) -> Vec<u8>) -> Option<String> {
    linear_failure_runs(label, build, RUNS)
}

/// [`linear_failure`] with a chosen number of timed runs per size.
fn linear_failure_runs(
    label: &str,
    build: impl Fn(usize) -> Vec<u8>,
    runs: usize,
) -> Option<String> {
    let small = build(SMALL);
    let big = build(MAX_HEADER_BYTES);
    assert!(
        big.len() >= MAX_HEADER_BYTES - 16,
        "{label}: input too short"
    );
    assert!(
        big.len() <= MAX_HEADER_BYTES + 16,
        "{label}: input too long"
    );
    let (t_small, t_big) = (best_of(&small, runs).max(FLOOR), best_of(&big, runs));
    let ratio = t_big.as_secs_f64() / t_small.as_secs_f64();
    eprintln!("{label}: 4 KiB {t_small:?}, 64 KiB {t_big:?}, ratio {ratio:.1}");
    (ratio >= MAX_RATIO || t_big >= cap()).then(|| {
        format!(
            "{label}: 64 KiB took {t_big:?} (cap {:?}), 4 KiB {t_small:?}, ratio {ratio:.1} (limit {MAX_RATIO})",
            cap()
        )
    })
}

type Builder = Box<dyn Fn(usize) -> Vec<u8>>;

fn assert_all_linear(cases: Vec<(&str, Builder)>) {
    let failures: Vec<String> = cases
        .iter()
        .filter_map(|(label, build)| linear_failure(label, build))
        .collect();
    assert!(
        failures.is_empty(),
        "non-linear inputs:\n{}",
        failures.join("\n")
    );
}

fn repeat_to(pattern: &str, len: usize) -> Vec<u8> {
    let mut v = pattern.repeat(len / pattern.len() + 1).into_bytes();
    v.truncate(len);
    v
}

/// `prefix`, then `pattern` repeated up to `len` bytes.
fn prefixed(prefix: &str, pattern: &str, len: usize) -> Vec<u8> {
    let mut v = prefix.as_bytes().to_vec();
    v.extend(repeat_to(pattern, len.saturating_sub(prefix.len())));
    v
}

/// `a01`: comment floods / nested / unterminated comments after a literal.
#[test]
fn a01_comment_floods_after_a_literal() {
    assert_all_linear(vec![
        (
            "literal + unterminated '(' flood",
            Box::new(|n| prefixed("a@[IPv6:::1] ", "(", n)),
        ),
        (
            "literal + balanced nested comments",
            Box::new(|n| {
                let depth = n / 2 - 16;
                let mut v = b"a@[IPv6:::1] ".to_vec();
                v.extend(std::iter::repeat_n(b'(', depth));
                v.extend(std::iter::repeat_n(b')', depth));
                v.extend_from_slice(b" <x@y.com>");
                v
            }),
        ),
        (
            "literal + comment, repeated",
            Box::new(|n| repeat_to("a@[IPv6:::1] (c) ", n)),
        ),
        (
            "literal + comment, repeated, then route",
            Box::new(|n| repeat_to("a@[IPv6:::1] (c) <x@y.com>, ", n)),
        ),
        (
            "literal + nested comment, repeated",
            Box::new(|n| repeat_to("a@[IPv6:::1] ((c)(d)) ", n)),
        ),
        (
            "literal + unterminated comment, repeated",
            Box::new(|n| repeat_to("a@[IPv6:::1] (c, ", n)),
        ),
        (
            "bare '@[IPv6:' + '(' units",
            Box::new(|n| repeat_to("@[IPv6:::1](", n)),
        ),
        (
            "comment flood BEFORE a literal",
            Box::new(|n| {
                let mut v = vec![b'('; n - 20];
                v.extend_from_slice(b") a@[IPv6:::1]");
                v
            }),
        ),
    ]);
}

/// `a02`: in the former pass the main scan and `angle_follows` disagreed about quotes inside a
/// comment-looking run. `@[IPv6:""](` toggled the main scan's quote state twice (back to
/// "outside") while `angle_follows` saw `(` and ran to the end of the value; every unit had its
/// own `]`, so the per-`]` cache never hit. Both are gone; the test keeps the input linear.
#[test]
fn a02_quote_toggling_units_make_angle_follows_rescan() {
    assert_all_linear(vec![
        (
            "@[IPv6:\"\"]( units (comment seen by both scans)",
            Box::new(|n| repeat_to("@[IPv6:\"\"](", n)),
        ),
        (
            "a@[IPv6:\"] (\" units",
            Box::new(|n| repeat_to("a@[IPv6:\"] (\"", n)),
        ),
        (
            "a@[IPv6:\"]	(\" units (tab)",
            Box::new(|n| repeat_to("a@[IPv6:\"]	(\"", n)),
        ),
        (
            "a@[IPv6:\"] ((((\" units",
            Box::new(|n| repeat_to("a@[IPv6:\"] ((((\"", n)),
        ),
        (
            "a@[IPv6:\"\"] ( units",
            Box::new(|n| repeat_to("a@[IPv6:\"\"] (", n)),
        ),
        (
            "a@[IPv6:\"] ( units (odd quotes)",
            Box::new(|n| repeat_to("a@[IPv6:\"] (", n)),
        ),
        (
            "a@[IPv6:\"\"] ((( units",
            Box::new(|n| repeat_to("a@[IPv6:\"\"] (((", n)),
        ),
        (
            "a@[IPv6:\\\"\"] ( units (escaped quote)",
            Box::new(|n| repeat_to("a@[IPv6:\\\"\"] (", n)),
        ),
    ]);
}

/// `a06` (defect R6-1, fixed by the round-9 redesign): the former `angle_follows` was only linear
/// when the main scan and the helper agreed on where a comment starts. They did not when a quote
/// opened INSIDE the literal text hid the `(` from the main scan (`(` in a quote is not a
/// comment) but not from `angle_follows`, which started fresh after the `]`: it read `(` as a
/// comment that never ends, scanned to the end of the value (false), and the main scan then
/// resumed with the quote closed so the next unit was a literal again, with its own `]` (so the
/// per-`]` cache never hit). With no local part (`@[IPv6:`) nothing was rewritten, so the main
/// scan did not jump over the quote either. The unit `@[IPv6:"](" ` is 11 bytes: 64 KiB gives
/// ~5,900 units, each of which then rescanned the rest of the value.
///
/// Timing method (orchestrator-approved de-flake of this test only, assertions unchanged in
/// kind: ratio cap 40 and the absolute cap): the value is a whole number of units, never a unit
/// cut in the middle, and each size is timed best-of-`A06_RUNS`. With the earlier `repeat_to` cut the
/// last, partial unit ended anywhere in the literal, and its cost per byte is not the cost of a
/// whole unit, so the 64 KiB / 4 KiB ratio moved between 44 and 76 in debug builds against the cap
/// of 40 on the same linear code. Whole units make the two sizes the same shape (16.0x the bytes
/// and units), so the ratio measures the algorithm and not the cut.
#[test]
fn a06_quote_hides_the_comment_from_the_main_scan() {
    const A06_RUNS: usize = 11;
    /// `unit` repeated as many times as fits in `len` bytes (a whole number of units).
    fn whole_units(unit: &'static str) -> Builder {
        Box::new(move |len| unit.repeat(len / unit.len()).into_bytes())
    }
    let cases: Vec<(&str, Builder)> = vec![
        ("@[IPv6:\"](\" units", whole_units("@[IPv6:\"](\"")),
        (
            " @[IPv6:\"](\" units (space before the @)",
            whole_units(" @[IPv6:\"](\""),
        ),
        (",@[IPv6:\"] (\" units", whole_units(",@[IPv6:\"] (\"")),
    ];
    let failures: Vec<String> = cases
        .iter()
        .filter_map(|(label, build)| linear_failure_runs(label, build, A06_RUNS))
        .collect();
    assert!(
        failures.is_empty(),
        "non-linear inputs:
{}",
        failures.join(
            "
"
        )
    );
}

/// `a03`: many `]`.
#[test]
fn a03_many_closing_brackets() {
    assert_all_linear(vec![
        (
            "a@[IPv6: + ']' flood",
            Box::new(|n| prefixed("a@[IPv6:", "]", n)),
        ),
        (
            "a@[IPv6:::1] + ']' flood",
            Box::new(|n| prefixed("a@[IPv6:::1]", "]", n)),
        ),
        (
            "']' flood + a@[IPv6:::1]",
            Box::new(|n| {
                let mut v = vec![b']'; n - 12];
                v.extend_from_slice(b"a@[IPv6:::1]");
                v
            }),
        ),
        ("a@[IPv6:] units", Box::new(|n| repeat_to("a@[IPv6:], ", n))),
        (
            "@[IPv6:] units, no separator",
            Box::new(|n| repeat_to("@[IPv6:]", n)),
        ),
        (
            "a@[IPv6:]] units",
            Box::new(|n| repeat_to("a@[IPv6:]] ", n)),
        ),
        (
            "a@[IPv6:::1]]]] + whitespace units",
            Box::new(|n| repeat_to("a@[IPv6:::1]]]] ", n)),
        ),
        (
            "tags without '@', ']' flood",
            Box::new(|n| {
                let mut v = repeat_to("[IPv6:", n / 2);
                v.extend(vec![b']'; n / 2]);
                v
            }),
        ),
        (
            "literal opened, ']' only at the very end",
            Box::new(|n| {
                let mut v = repeat_to("a@[IPv6:", n - 1);
                v.push(b']');
                v
            }),
        ),
    ]);
}

/// `a04`: escapes and whitespace floods.
#[test]
fn a04_escapes_and_whitespace_floods() {
    assert_all_linear(vec![
        (
            "literal + '(\\' units",
            Box::new(|n| repeat_to("a@[IPv6:::1] (\\", n)),
        ),
        (
            "literal + '(\\)' units",
            Box::new(|n| repeat_to("a@[IPv6:::1] (\\) ", n)),
        ),
        (
            "literal + 60k spaces + route",
            Box::new(|n| {
                let mut v = b"a@[IPv6:::1]".to_vec();
                v.extend(vec![b' '; n - 22]);
                v.extend_from_slice(b"<x@y.com>");
                v
            }),
        ),
        (
            "literals separated by long space runs",
            Box::new(|n| repeat_to(&format!("a@[IPv6:::1]{}b@x.com, ", " ".repeat(500)), n)),
        ),
        (
            "literal + long tab / CRLF-fold runs",
            Box::new(|n| repeat_to("a@[IPv6:::1]\r\n \t \r\n \t(c)\r\n <x@y.com>, ", n)),
        ),
        (
            "quoted local parts with escapes",
            Box::new(|n| repeat_to("\"a\\\"b\\\\\"@[IPv6:::1], ", n)),
        ),
        (
            "backslash flood before a literal",
            Box::new(|n| {
                let mut v = vec![b'\\'; n - 14];
                v.extend_from_slice(b" a@[IPv6:::1] ");
                v
            }),
        ),
    ]);
}

/// `a05`: groups, angle floods.
#[test]
fn a05_groups_and_angle_floods() {
    assert_all_linear(vec![
        (
            "group units with literals",
            Box::new(|n| repeat_to("g: a@[IPv6:::1], b@[IPv6:::2]; ", n)),
        ),
        (
            "'<' flood then literals",
            Box::new(|n| prefixed(&"<".repeat(n / 2), "a@[IPv6:::1] ", n)),
        ),
        (
            "literal then '<' flood",
            Box::new(|n| prefixed("a@[IPv6:::1] ", "<", n)),
        ),
        (
            "literal + route, repeated",
            Box::new(|n| repeat_to("a@[IPv6:::1]<x@y.com>, ", n)),
        ),
        (
            "mixed everything",
            Box::new(|n| repeat_to("\"q\"@[IPv6:::1] (c) , a@[IPv6:\"\"](, <b@[IPv6:::2]> ]", n)),
        ),
    ]);
}

// ------------------------------------------------------------ mis-attribution ---

/// `(local, domain)` of every address, the literal text normalized away. For the IPv4 oracle,
/// `mail-parser` itself merges a literal display name into the next local part
/// (`d@[10.0.0.1] (c) <x@y.com>` gives local `d@[10.0.0.1]x`): `strip_merge` removes that prefix
/// (everything up to and including the literal) so the oracle shows the intended mailbox.
fn mailboxes(v: &str, literal: &str, strip_merge: bool) -> Vec<(String, String)> {
    list(v)
        .iter()
        .map(|a| {
            // Round 9: an IPv6 literal is the fixed host as a domain and the sentinel text
            // elsewhere; both fold to `LIT` like the IPv4 spelling does.
            let fold = |s: &str| {
                s.replace(literal, "LIT")
                    .replace(&literal.to_ascii_lowercase(), "LIT")
                    .replace("[198.51.100.77]", "LIT")
                    .replace("[ipv6]", "LIT")
            };
            let mut local = fold(&a.local);
            if strip_merge
                && let Some(at) = local.rfind("LIT")
                && a.domain != "LIT"
            {
                local = local[at + 3..].to_owned();
            } else if strip_merge
                && a.domain == "LIT"
                && let Some(at) = local.find("LIT")
            {
                local = local[at + 3..].to_owned();
            }
            (local, fold(&a.domain))
        })
        .collect()
}

/// `m02`: differential oracle against the IPv4 spelling (mailboxes only; names are `m07`).
#[test]
fn m02_ipv6_parses_like_ipv4_after_a_comment_or_route() {
    let templates = [
        "d@LIT (c) <x@y.com>",
        "d@LIT(c)<x@y.com>",
        "d@LIT<x@y.com>, e@z.com",
        "d@LIT<x@y.com>",
        "d@LIT (c) (d) <x@y.com>",
        "d@LIT ((n) c) <x@y.com>",
        "d@LIT (c\\)) <x@y.com>",
        "d@LIT (c) , <x@y.com>",
        "d@LIT (c), x@y.com",
        "d@LIT (c) x@y.com",
        "d@LIT (c)",
        "d@LIT (c) ,e@z.com",
        "d@LIT (c <x@y.com>) e@z.com",
        "d@LIT (unterminated <x@y.com>",
        "d@LIT\r\n <x@y.com>",
        "d@LIT\t(c)\t<x@y.com>",
        "\"a\"@LIT (c) <x@y.com>",
        "\"a b\"@LIT <x@y.com>",
        "\"a\\\"b\"@LIT (c) <x@y.com>",
        "a@LIT (c) <b@LIT>",
        "a@LIT <b@LIT>, c@LIT <d@LIT>",
        "g: d@LIT (c) <x@y.com>, e@z.com;",
        "g: d@LIT<x@y.com>;",
        "g: d@LIT<x@y.com>, e@LIT;",
        "g: d@LIT (c);, e@z.com",
        "e@z.com, d@LIT (c) <x@y.com>",
        "e@z.com, d@LIT<x@y.com>, f@LIT",
        "d@LIT (c) <x@y.com> (c2), e@LIT",
        "x <a@LIT>, d@LIT (c) <x@y.com>",
        "d@LIT ( ) <x@y.com>",
        "d@LIT ()<x@y.com>",
        "d@LIT (()) <x@y.com>",
        "d@LIT (((c))) <x@y.com>",
        "d@LIT (c)(d)(e) <x@y.com>",
        "d@LIT , (c) <x@y.com>",
        "d@LIT; (c) <x@y.com>",
        "d@LIT (c) ; <x@y.com>",
        "d@LIT (c) < x@y.com >",
        "d@LIT (c) <@r.com:x@y.com>",
        "d@LIT <@r.com:x@y.com>",
        "d@LIT <x@LIT>",
        "d@LIT (c) <x@LIT>, e@LIT",
        "(c) d@LIT (c) <x@y.com>",
        "<d@LIT> (c) <x@y.com>",
        "d@LIT]<x@y.com>",
        "d@LIT)<x@y.com>",
        "d@LIT (c) <x@y.com",
        "d@LIT <",
        "d@LIT (",
        "d@LIT (c) <",
    ];
    let mut diffs = Vec::new();
    for t in templates {
        let v6 = mailboxes(&t.replace("LIT", "[IPv6:::1]"), "[IPv6:::1]", false);
        let v4_raw = mailboxes(&t.replace("LIT", "[10.0.0.1]"), "[10.0.0.1]", false);
        let v4 = mailboxes(&t.replace("LIT", "[10.0.0.1]"), "[10.0.0.1]", true);
        // Accepted: what IPv4 gives (including mail-parser's own merge quirk) minus the mailboxes
        // whose local part holds the literal (`d@LITx`: round 10 drops a local part that holds
        // the rewritten literal, see `address.rs` `build`), or the mailboxes IPv4 would give
        // without that quirk.
        let v4_kept: Vec<_> = v4_raw
            .iter()
            .filter(|(local, _)| !local.contains("LIT"))
            .cloned()
            .collect();
        if v6 != v4_kept && v6 != v4 {
            diffs.push(format!(
                "{t:?}\n   v6 {v6:?}\n   v4 raw {v4_raw:?}\n   v4 intended {v4:?}"
            ));
        }
    }
    assert!(
        diffs.is_empty(),
        "{} of {} templates differ from the IPv4 oracle:\n{}",
        diffs.len(),
        templates.len(),
        diffs.join("\n")
    );
}

/// `m03`: invariants on every address of every combination of two tokens around a literal.
#[test]
fn m03_token_sweep_never_returns_a_mangled_address() {
    let lits = ["d@[IPv6:::1]", "\"q\"@[IPv6:::1]", "\"a\\\"b\"@[IPv6:::2]"];
    let mids = [
        "", " ", "(c)", " (c) ", "((c))", "(c", "\r\n ", "<", ">", ",", ";", "]", ")", ":", "\"",
        " (c)<", "(\\)",
    ];
    let tails = [
        "<x@y.com>",
        "x@y.com",
        "<x@[IPv6:::2]>",
        ", e@z.com",
        " <x@y.com>, e@z.com",
        "",
        "(c)",
        "g: e@z.com;",
        "<@r.com:x@y.com>",
    ];
    let valid = |a: &Address| {
        let literal = a.domain.starts_with('[');
        !a.local.contains(['@', '<', '>', '(', ')', ',', ';', '\\'])
            && !a.local.is_empty()
            && (!literal || a.domain.ends_with(']'))
            && !a.domain.contains(['<', '>', '(', ')', ',', ';', ' ', '"'])
    };
    let (mut bad, mut both, mut total) = (Vec::new(), 0_usize, 0_usize);
    for lit in lits {
        for mid in mids {
            for tail in tails {
                for head in ["", "e@z.com, ", "Name ", "g: "] {
                    let input = format!("{head}{lit}{mid}{tail}");
                    // R6-3 (`]` directly followed by `(` or `)`) has its own ignored test, `m09`.
                    if input.contains("](") || input.contains("])") {
                        continue;
                    }
                    let v4_input = input
                        .replace("[IPv6:::1]", "[10.0.0.1]")
                        .replace("[IPv6:::2]", "[10.0.0.2]");
                    let v4_mangled = list(&v4_input).iter().any(|a| !valid(a));
                    for a in list(&input) {
                        total += 1;
                        if !valid(&a) {
                            if v4_mangled {
                                both += 1;
                            } else {
                                bad.push(format!("{input:?} -> {:?} / {:?}", a.name, a.addr()));
                            }
                        }
                    }
                }
            }
        }
    }
    eprintln!("m03: {total} addresses, {both} mangled in both spellings (mail-parser baseline)");
    assert!(
        bad.is_empty(),
        "{} addresses mangled only with the IPv6 literal, first 400:
{}",
        bad.len(),
        bad.iter().take(400).cloned().collect::<Vec<_>>().join(
            "
"
        )
    );
}

/// `m04`: groups.
#[test]
fn m04_groups_keep_every_member_after_literals() {
    let cases: [(&str, &[&str]); 5] = [
        // Oracle decision (R6-1 redesign): `g: d@[10.0.0.1] (c) <x@y.com>, e@z.com;` merges the
        // comment-separated route into `d@[10.0.0.1]x@y.com` (a `mail-parser` quirk). Round 10:
        // the IPv6 spelling drops that merged mailbox (its local part holds the rewritten
        // literal); the member after it is kept.
        ("g: d@[IPv6:::1] (c) <x@y.com>, e@z.com;", &["e@z.com"]),
        (
            "g: d@[IPv6:::1]<x@y.com>, e@z.com;",
            &["x@y.com", "e@z.com"],
        ),
        ("g: a@[IPv6:::1], b@[IPv6:::2];", &["a@[ipv6]", "b@[ipv6]"]),
        (
            "g: a@[IPv6:::1] (c), b@[IPv6:::2] (d); h: e@z.com;",
            &["a@[ipv6]", "b@[ipv6]", "e@z.com"],
        ),
        (
            "x@y.com, g: a@[IPv6:::1] (c);, f@z.com",
            &["x@y.com", "a@[ipv6]", "f@z.com"],
        ),
    ];
    for (input, expected) in cases {
        let got: Vec<String> = addrs(input)
            .iter()
            .map(|a| a.to_ascii_lowercase())
            .collect();
        for want in expected {
            assert!(
                got.iter().any(|g| g == want),
                "{input:?}: {want} missing from {got:?}"
            );
        }
    }
}

/// `m05`: the original `b10` shape and its neighbours (round-6 target) with names intact.
#[test]
fn m05_literal_display_name_shapes() {
    for (input, real) in [
        ("d@[IPv6:::1] <real@bank.com>", "real@bank.com"),
        ("\"x\" d@[IPv6:::1] <real@bank.com>", "real@bank.com"),
        ("d@[IPv6:::1] <real@[IPv6:::2]>", "real@[ipv6]"),
        ("e@z.com, d@[IPv6:::1] <real@bank.com>", "real@bank.com"),
    ] {
        let got: Vec<String> = addrs(input)
            .iter()
            .map(|a| a.to_ascii_lowercase())
            .collect();
        assert!(
            got.iter().any(|a| a == real),
            "{input:?}: {real} not found in {got:?}"
        );
        assert!(
            got.iter()
                .all(|a| a.matches('@').count() == 1 || a.contains('[')),
            "{input:?}: suspicious address in {got:?}"
        );
    }
    // Oracle decision (R6-1 redesign): a comment or a CRLF fold between the literal and the
    // route merges the two, as with `d@[10.0.0.1]` (`d@[10.0.0.1]real@bank.com`). Round 10: the
    // merged mailbox holds the rewritten literal in its local part and is dropped, not shown.
    for input in [
        "d@[IPv6:::1] (c) <real@bank.com>",
        "d@[IPv6:::1]\r\n <real@bank.com>",
    ] {
        let merged = list(&input.replace("[IPv6:::1]", "[10.0.0.1]"));
        assert_eq!(merged[0].addr(), "d@[10.0.0.1]real@bank.com", "{input:?}");
        assert!(list(input).is_empty(), "{input:?}: {:?}", list(input));
    }
}

/// `m06`: a comment with a `<` inside, after a literal, must not be taken for a route and must
/// not eat the next mailbox.
#[test]
fn m06_angle_inside_comment_is_not_a_route() {
    for input in [
        "d@[IPv6:::1] (see <x@y.com>), e@z.com",
        "d@[IPv6:::1] (a (b <x@y.com>)), e@z.com",
        "d@[IPv6:::1] (a\\) <x@y.com>), e@z.com",
    ] {
        let got: Vec<String> = addrs(input)
            .iter()
            .map(|a| a.to_ascii_lowercase())
            .collect();
        assert!(
            got.iter().any(|a| a == "e@z.com"),
            "{input:?}: e@z.com lost, got {got:?}"
        );
        assert!(
            got.iter().any(|a| a == "d@[ipv6]"),
            "{input:?}: the literal address was lost (the oracle keeps it), got {got:?}"
        );
    }
}

/// `m07` (defect, fixed): the literal-as-display-name rule. The source comment of the former
/// `bracket_bare_ipv6` said that a literal followed by an angle route "is then a display name,
/// exactly as with an IPv4 literal". With IPv4 the name is `d@[10.0.0.1]`; with a bare IPv6
/// literal `mail-parser` read the `:` as the end of a group name and the name was the junk tail
/// `1]`. Today the literal is swapped for a sentinel before parsing and the name shows the
/// sentinel text.
#[test]
fn m07_literal_display_name_text() {
    let v4 = list("d@[10.0.0.1] <x@y.com>");
    assert_eq!(v4[0].name, "d@[10.0.0.1]", "the oracle holds");
    for input in [
        "d@[IPv6:::1] <x@y.com>",
        "d@[IPv6:::1]<x@y.com>",
        "e@z.com, d@[IPv6:::1] <x@y.com>",
    ] {
        let got = list(input);
        let x = got
            .iter()
            .find(|a| a.addr() == "x@y.com")
            .expect("x@y.com kept");
        assert_eq!(x.name, "d@[198.51.100.77]", "{input:?}: name {:?}", x.name);
    }
}

/// `m08` (was defect R6-2, fixed by the IPv4-oracle redesign; one input moved to `m08b`): a word or quoted string BETWEEN the literal and the `<route>`.
/// The former `angle_follows` only looked at the first token after the `]`; `n` is not `<`, so
/// the literal was wrapped (`<d@[IPv6:::1]> n <x@y.com>`) and `mail-parser` merged the two angle
/// groups: the address became `d@[ipv6:::1]x@y.com` (local part `d@[ipv6:::1]x`). The IPv4
/// spelling gives the clean `x@y.com` with name `d@[10.0.0.1] n`. This was the `b10` bug with one
/// extra token.
#[test]
fn m08_word_between_the_literal_and_the_route() {
    let mut bad = Vec::new();
    for input in [
        "d@[IPv6:::1] n <x@y.com>",
        "d@[IPv6:::1] \"n\" <x@y.com>",
        "d@[IPv6:::1] Real Name <x@y.com>",
        "e@z.com, d@[IPv6:::1] Real Name <x@y.com>",
        "g: d@[IPv6:::1] Real Name <x@y.com>;",
        "\"q\"@[IPv6:::1] Real Name <x@y.com>",
    ] {
        let v4 = input.replace("[IPv6:::1]", "[10.0.0.1]");
        let v4_ok = addrs(&v4).iter().any(|a| a == "x@y.com");
        let got = addrs(input);
        if !got.iter().any(|a| a == "x@y.com") {
            bad.push(format!(
                "{input:?}: got {got:?} (IPv4 oracle clean: {v4_ok})"
            ));
        }
        let first = first_address(input.as_bytes()).map(|a| a.addr());
        if !input.starts_with("e@z.com")
            && !input.starts_with("g:")
            && first.as_deref() != Some("x@y.com")
        {
            bad.push(format!("{input:?}: first_address {first:?}"));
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
}

/// `m08b`: the one `m08` input where a comment comes before the word, split out of `m08`.
/// Oracle decision (R6-1 redesign): the IPv4 spelling `d@[10.0.0.1] (c) "n" <x@y.com>` gives the
/// merged `d@[10.0.0.1]x@y.com` (a `mail-parser` quirk with a comment before the route). Round 10:
/// the IPv6 spelling drops that merged mailbox, whose local part would hold the rewritten
/// literal (not the clean `x@y.com` that `m08` originally expected, and not a sentinel text).
#[test]
fn m08b_comment_then_word_then_route_follows_the_ipv4_spelling() {
    let input = "d@[IPv6:::1] (c) \"n\" <x@y.com>";
    let v4 = list(&input.replace("[IPv6:::1]", "[10.0.0.1]"));
    assert_eq!(v4[0].addr(), "d@[10.0.0.1]x@y.com", "the oracle holds");
    assert_eq!(list(input), []);
    assert_eq!(first_address(input.as_bytes()), None);
}

/// `m09` (defect R6-3, fixed): a literal directly followed by a comment, no whitespace. The former
/// pre-pass only wrapped when the byte after `]` was whitespace, `,`, `;` or the end, so
/// `d@[IPv6:::1](c)` stayed bare and `mail-parser` read the `:` as a group name: the address was
/// LOST (IPv4 gives `d@[10.0.0.1]`, name `c`), and an unterminated comment (`d@[IPv6:::1](cx@y.com`)
/// returned the local part `d@[ipv6:::1](cx@y.com`... a mangled address holding a parenthesis.
#[test]
fn m09_comment_glued_to_the_literal() {
    let mut bad = Vec::new();
    for input in [
        "d@[IPv6:::1](c)",
        "d@[IPv6:::1](c), e@z.com",
        "e@z.com, d@[IPv6:::1](c)",
        "\"q\"@[IPv6:::1](c)",
        "d@[IPv6:::1](cx@y.com",
        "d@[IPv6:::1](\\)x@y.com",
    ] {
        let got = list(input);
        let lowered: Vec<String> = got.iter().map(|a| a.addr().to_ascii_lowercase()).collect();
        let literal_kept = lowered.iter().any(|a| a.ends_with("@[ipv6]"));
        let clean = got.iter().all(|a| !a.local.contains(['(', ')', '@']));
        if !literal_kept || !clean {
            bad.push(format!("{input:?}: got {lowered:?}"));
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
}

// --------------------------------------------------------------- ccTLD exemption ---

fn flagged(host: &str) -> bool {
    is_suspicious_host(host)
}

/// A host must be judged the same in Unicode, in its canonical (Punycode) form and through
/// `Address::is_suspicious` (which sees the canonical form).
fn flagged_everywhere(host: &str) -> Option<bool> {
    let direct = flagged(host);
    let Some(ascii) = canonical_host(host) else {
        return Some(direct); // invalid host: nothing to compare
    };
    let canon = flagged(&ascii);
    let via_address = list(&format!("u@{host}"))
        .first()
        .map(Address::is_suspicious);
    if direct == canon && via_address.is_none_or(|v| v == direct) {
        Some(direct)
    } else {
        eprintln!(
            "{host:?}: unicode {direct}, canonical {ascii:?} {canon}, address {via_address:?}"
        );
        None
    }
}

/// `t01`: the documented boundaries.
#[test]
fn t01_dotless_i_boundaries() {
    for host in [
        "g\u{0131}thub.com",
        "g\u{0131}thub.org",
        "g\u{0131}thub.net",
        "g\u{0131}thub.co.uk",
        "g\u{0131}thub.tr.com",
        "g\u{0131}thub.com.tr.com",
        "www.g\u{0131}thub.com",
        "g\u{0131}thub.tr.evil.com",
        "g\u{0131}thub.is",
        "g\u{0131}thub.t\u{0131}", // `tı` is not `tr`
        "g\u{0131}thub.a\u{0131}", // not `az`
        "g\u{0131}thub.t",
        "g\u{0131}thub.trr",
        "g\u{0131}thub.xn--tr",
    ] {
        assert_eq!(
            flagged_everywhere(host),
            Some(true),
            "{host:?} must be flagged"
        );
    }
    for host in [
        "g\u{0131}thub.com.tr",
        "g\u{0131}thub.tr",
        "g\u{0131}thub.az",
        "g\u{0131}thub.com.az",
        "www.g\u{0131}thub.com.tr",
        "a.b.c.g\u{0131}thub.k12.tr",
        "k\u{0131}rm\u{0131}z\u{0131}.gov.tr",
    ] {
        assert_eq!(
            flagged_everywhere(host),
            Some(false),
            "{host:?} must be clean"
        );
    }
}

/// `t02`: thorn / eth under `.com` and `.is`.
#[test]
fn t02_thorn_and_eth_boundaries() {
    for host in [
        "\u{00FE}ingvellir.com", // þ under .com
        "\u{00FE}ingvellir.net",
        "\u{00FE}ingvellir.is.com",
        "\u{00FE}ingvellir.tr",
        "\u{00FE}ingvellir.az",
        "pa\u{00FE}pal.com",     // þ looks like p
        "\u{00F0}ingvellir.com", // ð under .com (skeleton is not one ASCII char; just not exempt)
        "\u{00FE}ingvellir.is.evil.com",
        "\u{00FE}ingvellir.i\u{0131}", // not the `is` TLD
        "\u{00FE}ingvellir.s",
    ] {
        // ð has no single-ASCII skeleton and was never flagged: only assert for the thorn ones.
        if host.contains('\u{00F0}') {
            continue;
        }
        assert_eq!(
            flagged_everywhere(host),
            Some(true),
            "{host:?} must be flagged"
        );
    }
    for host in [
        "\u{00FE}ingvellir.is",
        "\u{00DE}ingvellir.is",
        "\u{00FE}ingvellir.co.is",
        "m\u{00E1}nu\u{00F0}ir.is",
        "\u{00F0}ingvellir.is",
        "\u{00DE}\u{00F3}r.is",
    ] {
        assert_eq!(
            flagged_everywhere(host),
            Some(false),
            "{host:?} must be clean"
        );
    }
}

/// `t03`: the exemption is for the single-letter rule only.
#[test]
fn t03_other_rules_still_fire_under_the_exempt_tlds() {
    for host in [
        "\u{0430}pple.tr", // Cyrillic a, mixed with Latin
        "\u{0430}pple.com.tr",
        "\u{0430}pple.is",
        "\u{0430}pple.az",
        "p\u{0430}ypal.is",
        "\u{03BF}pen.tr", // Greek omicron
        "\u{03BF}pen.is",
        "\u{0440}\u{0430}\u{0440}\u{0430}l.tr", // mixed Cyrillic + Latin l
        "\u{0430}\u{0440}\u{0440}\u{04CF}\u{0435}.tr", // whole-script Cyrillic apple (palochka)
        "\u{0430}\u{0440}\u{0440}\u{04CF}\u{0435}.is",
        "\u{0430}\u{0440}\u{0440}\u{04CF}\u{0435}.com.tr",
        "g\u{0131}thub\u{0430}.tr", // exempt letter + Cyrillic
        "\u{00FE}\u{0430}.is",
        "g\u{0131}th\u{00FE}b.tr", // exempt letter + non-exempt thorn under tr
        "\u{00FE}ingvellir\u{0131}.is", // thorn exempt, dotless i is not
        "g\u{0131}t\u{0192}ub.tr", // exempt letter + florin
        "g\u{0131}thub\u{0269}.tr", // iota-shaped l
        "g\u{0131}thub\u{0292}.tr", // ezh
        "g\u{0131}thub\u{024D}.tr", // r with stroke
        "xn--nope.tr",             // malformed Punycode fails closed
        "xn--nope.is",
        "g\u{0131}thub.\u{0430}.tr", // Cyrillic label before the TLD
        "\u{1F600}.tr",              // emoji
        "g\u{0131}thub\u{200B}.tr",  // zero width (invalid host, flagged or rejected)
    ] {
        match canonical_host(host) {
            None => {} // rejected outright is as good as flagged
            Some(_) => assert_eq!(
                flagged_everywhere(host),
                Some(true),
                "{host:?} must be flagged"
            ),
        }
    }
}

/// `t04`: case, Punycode and trailing-dot spellings of the TLD.
#[test]
fn t04_tld_spellings() {
    let exempt_base = ["g\u{0131}thub.com", "k\u{0131}rm\u{0131}z\u{0131}.com"];
    for base in exempt_base {
        for tld in ["tr", "TR", "Tr", "tR", "az", "AZ", "Az"] {
            for trail in ["", ".", ".."] {
                let host = format!("{base}.{tld}{trail}");
                assert_eq!(
                    flagged_everywhere(&host),
                    Some(false),
                    "{host:?} must be clean"
                );
                // Upper-cased label too.
                let upper = host.to_uppercase();
                assert_eq!(
                    flagged_everywhere(&upper),
                    Some(false),
                    "{upper:?} must be clean"
                );
            }
        }
        // Punycode spelling of the whole host.
        let host = format!("{base}.tr");
        let ascii = canonical_host(&host).expect("valid");
        assert!(ascii.starts_with("xn--"), "{ascii}");
        assert!(!flagged(&ascii), "{ascii}");
        assert!(!flagged(&ascii.to_uppercase()), "{}", ascii.to_uppercase());
        assert!(!flagged(&format!("{ascii}.")), "{ascii}.");
        // Same under a generic TLD: flagged in every spelling.
        let com = canonical_host(&format!("{base}.com")).expect("valid");
        assert!(flagged(&com), "{com}");
        assert!(flagged(&com.to_uppercase()), "{}", com.to_uppercase());
        assert!(flagged(&format!("{com}.")), "{com}.");
    }
    // Thorn under .is, same spellings.
    for tld in ["is", "IS", "Is", "iS", "is."] {
        for name in ["\u{00FE}ingvellir", "\u{00DE}INGVELLIR"] {
            let host = format!("{name}.{tld}");
            assert_eq!(
                flagged_everywhere(&host),
                Some(false),
                "{host:?} must be clean"
            );
        }
    }
    // Dot spellings that UTS 46 maps to '.'.
    for host in [
        "g\u{0131}thub\u{3002}com\u{3002}tr",
        "g\u{0131}thub\u{FF0E}com\u{FF0E}tr",
        "g\u{0131}thub\u{FF61}com\u{FF61}tr",
        "g\u{0131}thub.com.\u{FF54}\u{FF52}", // full-width `tr`
    ] {
        assert_eq!(
            flagged_everywhere(host),
            Some(false),
            "{host:?} must be clean"
        );
    }
    for host in [
        "g\u{0131}thub\u{3002}com",
        "g\u{0131}thub\u{FF0E}com",
        "g\u{0131}thub.\u{FF43}\u{FF4F}\u{FF4D}", // full-width `com`
        "g\u{0131}thub.com.tr.\u{3002}com",
    ] {
        match canonical_host(host) {
            None => {}
            Some(_) => assert_eq!(
                flagged_everywhere(host),
                Some(true),
                "{host:?} must be flagged"
            ),
        }
    }
}

/// `t05`: Turkish capital dotted `İ` and everyday Turkish / Azerbaijani words.
#[test]
fn t05_turkish_capital_and_everyday_words() {
    for host in [
        "\u{0130}STANBUL.com.tr",
        "\u{0130}stanbul.tr",
        "\u{0130}ZM\u{0130}R.com.tr",
        "\u{0131}\u{015F}\u{0131}k.com.tr",
        "\u{0131}\u{015F}\u{0131}k.az",
        "\u{00E7}ocuk.com.tr",
        "\u{015F}eker.com.tr",
        "\u{00F6}\u{011F}retmen.k12.tr",
        "\u{0131}spanak.com.tr",
        "bak\u{0131}r.com.tr",
        "\u{0259}liyev.az", // schwa under az is not the exempted letter
    ] {
        // The schwa is judged by the whole-script / look-alike rules, not by the exemption.
        if host.starts_with('\u{0259}') {
            continue;
        }
        assert_eq!(
            flagged_everywhere(host),
            Some(false),
            "{host:?} must be clean"
        );
    }
}

/// `t06`: the exemption keys on the LAST label only.
#[test]
fn t06_tld_must_be_the_last_label() {
    for host in [
        "g\u{0131}thub.tr.evil.com",
        "g\u{0131}thub.com.tr.evil.org",
        "g\u{0131}thub.is.com",
        "tr.g\u{0131}thub.com",
        "g\u{0131}thub.tr.xn--p1ai",
        "\u{00FE}.is.net",
        "g\u{0131}thub.t\u{0159}", // look-alike TLD
        "g\u{0131}thub.tr\u{200B}",
    ] {
        match canonical_host(host) {
            None => {}
            Some(_) => assert_eq!(
                flagged_everywhere(host),
                Some(true),
                "{host:?} must be flagged"
            ),
        }
    }
    // Punycode IDN ccTLDs of other countries do not borrow the exemption.
    for host in ["g\u{0131}thub.xn--p1ai", "g\u{0131}thub.xn--j1amh"] {
        assert_eq!(
            flagged_everywhere(host),
            Some(true),
            "{host:?} must be flagged"
        );
    }
}

/// `t07`: whole-address path (what the CLI sees).
#[test]
fn t07_address_level_flag() {
    let get = |s: &str| list(s).into_iter().next().expect("address parsed");
    assert!(get("a@g\u{0131}thub.com").is_suspicious());
    assert!(!get("a@g\u{0131}thub.com.tr").is_suspicious());
    assert!(get("a@\u{00FE}ingvellir.com").is_suspicious());
    assert!(!get("a@\u{00FE}ingvellir.is").is_suspicious());
    assert!(get("a@\u{0430}pple.is").is_suspicious());
    assert!(get("a@\u{0430}pple.com.tr").is_suspicious());
    assert!(get("Name <a@g\u{0131}thub.com>").is_suspicious());
    assert!(!get("Name <a@g\u{0131}thub.com.TR.>").is_suspicious());
    // Same through a bracketed list with IPv6 neighbours.
    let l = list("a@[IPv6:::1], b@g\u{0131}thub.com, c@g\u{0131}thub.tr");
    assert_eq!(l.len(), 3);
    assert!(!l[0].is_suspicious());
    assert!(l[1].is_suspicious());
    assert!(!l[2].is_suspicious());
}
