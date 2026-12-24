//! SECURITY.md R5-1: the bare-IPv6 literal pass is linear (formerly the `bracket_bare_ipv6`
//! pre-pass, now the single forward scan that swaps each literal for a fixed IPv4 sentinel),
//! and an escaped quote in a quoted local part no longer drops the next address of the list.
//!
//! Timing policy: each adversarial value is parsed at 4 KiB and at 64 KiB (the
//! header cap). A linear pass scales by about 16x, a quadratic one by about
//! 256x, so the ratio must stay under 40. Then an absolute cap applies to the
//! 64 KiB run: 50 ms in release builds, 500 ms in debug builds (the crate is
//! compiled at opt-level 0 there). The unfixed pass needed 0.1 s to 1.7 s on
//! these inputs in release.
//!
//! Timing method (orchestrator-approved de-flake, caps unchanged): a single
//! 4 KiB parse takes 0.2 ms to 0.3 ms in debug builds, so one scheduler hiccup
//! moved the ratio from 16 to over 40 on linear code. Now every measurement
//! first runs a warm-up parse, then takes the best of `RUNS` samples, and each
//! sample times enough back-to-back parses to cover as many bytes as one
//! 64 KiB parse (16 parses at 4 KiB) and divides by their number. The small
//! per-parse time is therefore an average over milliseconds, not one
//! microsecond-scale reading. A reading over a limit is re-measured up to 5
//! times (samples accumulate, so the best only improves) before the test
//! fails; a genuinely quadratic pass is over the limit in every round. The
//! ratio of the two bests stays the plain "time per parse at 64 KiB / time per
//! parse at 4 KiB" (about 16 for linear code, about 256 for quadratic code,
//! cap 40). Repeated units are cut at a whole number of units (`repeat_to`),
//! so both sizes have the same shape.

use std::time::{Duration, Instant};
use whosmailing_headers::{MAX_HEADER_BYTES, first_address, parse_address_list};

const SMALL: usize = 4 * 1024;
const RUNS: usize = 11;
const ROUNDS: usize = 5;
const FLOOR: Duration = Duration::from_micros(50);
const MAX_RATIO: f64 = 40.0;

fn cap() -> Duration {
    if cfg!(debug_assertions) {
        Duration::from_millis(500)
    } else {
        Duration::from_millis(50)
    }
}

/// One timed call of both public entry points on `value`, with a warm-up call before the first
/// sample. A sample times `MAX_HEADER_BYTES / value.len()` back-to-back calls (at least one) and
/// divides, so it covers about 64 KiB of input whatever the size of `value`.
struct Timer<'a> {
    value: &'a [u8],
    reps: u32,
    best: Option<Duration>,
}

impl<'a> Timer<'a> {
    fn new(value: &'a [u8]) -> Self {
        let reps = u32::try_from((MAX_HEADER_BYTES / value.len().max(1)).max(1)).unwrap_or(1);
        let timer = Timer {
            value,
            reps,
            best: None,
        };
        timer.once(); // warm-up: caches, allocator, lazy statics
        timer
    }

    fn once(&self) {
        let list = parse_address_list(self.value);
        let first = first_address(self.value);
        std::hint::black_box((list, first));
    }

    /// Take `runs` more samples and return the best time of all samples so far.
    fn sample(&mut self, runs: usize) -> Duration {
        for _ in 0..runs {
            let start = Instant::now();
            for _ in 0..self.reps {
                self.once();
            }
            let t = start.elapsed() / self.reps;
            self.best = Some(self.best.map_or(t, |b| b.min(t)));
        }
        self.best.unwrap_or_default()
    }
}

fn assert_linear(label: &str, build: impl Fn(usize) -> Vec<u8>) {
    let small = build(SMALL);
    let big = build(MAX_HEADER_BYTES);
    assert!(big.len() > 16 * SMALL / 2, "{label}: input too short");
    let (mut small, mut big) = (Timer::new(&small), Timer::new(&big));
    // The best of all samples only ever moves toward the true cost, never away from it. When the
    // machine is busy the first `RUNS` samples of a side may all be inflated, so a failing
    // reading is re-measured (up to `ROUNDS` times, samples accumulate) before it is reported.
    // A quadratic pass stays far above the limit in every round (about 256x against 40x).
    let (mut t_small, mut t_big, mut ratio) = (FLOOR, Duration::ZERO, f64::INFINITY);
    for _ in 0..ROUNDS {
        t_small = small.sample(RUNS).max(FLOOR);
        t_big = big.sample(RUNS);
        ratio = t_big.as_secs_f64() / t_small.as_secs_f64();
        if ratio < MAX_RATIO && t_big < cap() {
            break;
        }
    }
    eprintln!("{label}: 4 KiB {t_small:?}, 64 KiB {t_big:?}, ratio {ratio:.1}");
    assert!(
        ratio < MAX_RATIO,
        "{label}: 64 KiB took {t_big:?}, 4 KiB {t_small:?} (ratio {ratio:.1}, limit {MAX_RATIO})"
    );
    assert!(
        t_big < cap(),
        "{label}: 64 KiB took {t_big:?}, cap {:?}",
        cap()
    );
}

/// `pattern` repeated as many times as fits in `len` bytes: a whole number of units, never a
/// unit cut in the middle (a cut unit costs per byte what no whole unit costs, and the cut falls
/// differently at 4 KiB and at 64 KiB).
fn repeat_to(pattern: &str, len: usize) -> Vec<u8> {
    pattern.repeat(len / pattern.len()).into_bytes()
}

#[test]
fn l01_bracket_flood_after_one_tag() {
    assert_linear("[IPv6: + '[' flood", |n| {
        let mut v = b"[IPv6:".to_vec();
        v.resize(n, b'[');
        v
    });
    assert_linear("[IPv6: + '[' flood + ]", |n| {
        let mut v = b"[IPv6:".to_vec();
        v.resize(n - 1, b'[');
        v.push(b']');
        v
    });
}

#[test]
fn l02_legit_address_then_tag_then_flood() {
    assert_linear("x@y.com, [IPv6: + '[' flood", |n| {
        let mut v = b"x@y.com, [IPv6:".to_vec();
        v.resize(n, b'[');
        v
    });
}

#[test]
fn l03_repeated_unclosed_literals() {
    assert_linear("a@[IPv6: repeated, no ]", |n| repeat_to("a@[IPv6:", n));
    assert_linear("a@[IPv6:x repeated, no ]", |n| repeat_to("a@[IPv6:x", n));
}

#[test]
fn l04_repeated_literals_with_bad_trailer() {
    assert_linear("a@[IPv6:]x repeated", |n| repeat_to("a@[IPv6:]x", n));
    assert_linear("\"\"@[IPv6:::1]x repeated", |n| {
        repeat_to("\"\"@[IPv6:::1]x ", n)
    });
}

#[test]
fn l05_mixed_floods() {
    assert_linear("flood + repeated tags", |n| {
        let mut v = vec![b'['; n / 2];
        v.extend(repeat_to("a@[IPv6:", n - n / 2));
        v
    });
    assert_linear("repeated '[a@[IPv6:'", |n| repeat_to("[a@[IPv6:", n));
    assert_linear("tags interleaved with brackets and quotes", |n| {
        repeat_to("\"[\" (a@[IPv6:) <[[[ a@[IPv6:", n)
    });
    assert_linear("quoted escapes then tag", |n| {
        let mut v = b"\"".to_vec();
        v.extend(repeat_to("\\\"", n - 20));
        v.extend(b"\"@[IPv6:::1]");
        v
    });
}

#[test]
fn l06_rewrites_stay_linear_and_correct() {
    assert_linear("a@[IPv6:::1], repeated", |n| repeat_to("a@[IPv6:::1], ", n));
    let value = "d@[IPv6:::1], ".repeat(100);
    assert_eq!(parse_address_list(value.as_bytes()).len(), 100);
}

#[test]
fn e01_escaped_quote_keeps_both_addresses() {
    let list = parse_address_list(b"\"a\\\"b\"@[IPv6:::1], e@x.com");
    let addrs: Vec<String> = list.iter().map(|a| a.addr()).collect();
    assert_eq!(addrs.len(), 2, "{addrs:?}");
    assert_eq!(addrs[1], "e@x.com");
    assert!(addrs[0].ends_with("@[ipv6]"), "{addrs:?}");
    assert!(addrs[0].starts_with("\"a"), "{addrs:?}");
    assert_eq!(
        first_address(b"\"a\\\"b\"@[IPv6:::1], e@x.com")
            .map(|a| a.addr())
            .as_deref(),
        Some(addrs[0].as_str())
    );
}

#[test]
fn e02_escaped_quote_variants() {
    // Escaped quote right before the closing quote, escaped backslash before
    // the closing quote, several escapes, a neighbour on each side.
    for value in [
        "\"a\\\"\"@[IPv6:::1], e@x.com",
        "\"a\\\\\"@[IPv6:::1], e@x.com",
        "\"\\\"\\\"\\\"\"@[IPv6:::1], e@x.com",
        "b@y.org, \"a\\\"b\"@[IPv6:::1], e@x.com",
        "\"a\\\"b\"@[IPv6:::1];e@x.com",
    ] {
        let addrs: Vec<String> = parse_address_list(value.as_bytes())
            .iter()
            .map(|a| a.addr())
            .collect();
        assert_eq!(
            addrs.last().map(String::as_str),
            Some("e@x.com"),
            "{value:?}: {addrs:?}"
        );
        assert!(
            addrs.iter().any(|a| a.ends_with("@[ipv6]")),
            "{value:?}: {addrs:?}"
        );
        assert_eq!(
            addrs.len(),
            value.matches('@').count(),
            "{value:?}: {addrs:?}"
        );
    }
}

#[test]
fn e03_unchanged_quoted_local_parts() {
    let addrs = |v: &str| -> Vec<String> {
        parse_address_list(v.as_bytes())
            .iter()
            .map(|a| a.addr())
            .collect()
    };
    assert_eq!(
        addrs("\"q r\"@[IPv6:::1], e@x.com"),
        ["\"q r\"@[ipv6]", "e@x.com"]
    );
    assert_eq!(
        addrs("\"\"@[IPv6:::1], e@x.com").last().map(String::as_str),
        Some("e@x.com")
    );
}

/// SECURITY.md R6-1: the former pass (`bracket_bare_ipv6` with its helper `angle_follows`, both
/// removed) read the bytes inside a literal with its quote rules and the helper read them with
/// its comment rules, so `@[IPv6:"](" ` made every unit rescan the rest of the value (64 KiB:
/// 65-100 ms). Literals are found by one forward scan (`[IPv6:` + `[0-9A-Fa-f:.]*` + `]`) and
/// swapped for the fixed IPv4 sentinels, so quotes, comments and angle brackets around or
/// inside them cost nothing extra.
#[test]
fn l07_quote_inside_the_literal_hides_the_comment() {
    assert_linear("@[IPv6:\"](\" units (R6-1)", |n| {
        repeat_to("@[IPv6:\"](\" ", n)
    });
    assert_linear("space before the @", |n| repeat_to(" @[IPv6:\"](\" ", n));
    assert_linear("\"x\"@[IPv6:\"](\" units", |n| {
        repeat_to("\"x\"@[IPv6:\"](\" ", n)
    });
    assert_linear("@[IPv6:\\\"](\" units (escaped quote)", |n| {
        repeat_to("@[IPv6:\\\"](\" ", n)
    });
    assert_linear("@[IPv6:\"]((\" units", |n| repeat_to("@[IPv6:\"]((\" ", n));
    assert_linear(",@[IPv6:\"] (\" units", |n| {
        repeat_to(",@[IPv6:\"] (\" ", n)
    });
    assert_linear("@[IPv6:\"\"]( units", |n| repeat_to("@[IPv6:\"\"]( ", n));
    assert_linear("a@[IPv6:\"] <x@y.com> units", |n| {
        repeat_to("a@[IPv6:\"] <x@y.com> ", n)
    });
}

#[test]
fn l08_valid_literals_next_to_hostile_bytes_stay_linear() {
    assert_linear("a@[IPv6:::1] + '(' units", |n| {
        repeat_to("a@[IPv6:::1](", n)
    });
    assert_linear("a@[IPv6:::1]\" units", |n| repeat_to("a@[IPv6:::1]\" ", n));
    assert_linear("adjacent literals", |n| repeat_to("[IPv6:::1]", n));
    assert_linear("a@ + adjacent literals", |n| {
        repeat_to("a@[IPv6:::1][IPv6:::2]", n)
    });
    assert_linear("literals in quotes and comments", |n| {
        repeat_to("\"a@[IPv6:::1]\" (b@[IPv6:::2]) ", n)
    });
    assert_linear("literals in routes", |n| repeat_to("n <a@[IPv6:::1]>, ", n));
    assert_linear("literal then route, with a name", |n| {
        repeat_to("d@[IPv6:::1] Real Name <x@y.com>, ", n)
    });
    assert_linear("one long hex body, no ]", |n| prefixed("a@[IPv6:", "f", n));
    assert_linear("hex body + '[' units (candidate fails at each '[')", |n| {
        repeat_to("[IPv6:ff[", n)
    });
    assert_linear("placeholder-looking IPv4 literals + one IPv6", |n| {
        let mut v = b"a@[IPv6:::1], ".to_vec();
        v.extend(repeat_to("b@[0.0.0.0], c@[0.1.2.3], ", n - 14));
        v
    });
}

fn prefixed(prefix: &str, pattern: &str, len: usize) -> Vec<u8> {
    let mut v = prefix.as_bytes().to_vec();
    v.extend(repeat_to(pattern, len.saturating_sub(prefix.len())));
    v
}

/// QA R7-1..R7-3: text that mail-parser DECODES to the former placeholder text (`=5B0.0.0.0=5D`)
/// is plain text: nothing is restored from it, so it cannot put a literal into a name or an
/// address. Formerly (rounds 7 and 8) the restore multiplied the work (N decoded placeholders x
/// one L-byte literal was 197 ms and 79 MB for 64 KiB in release); with the fixed sentinels these
/// values cost one scan and one parse of the value.
#[test]
fn l09_decoded_placeholder_text_stays_linear() {
    assert_linear("decoded `[0.0.0.0]` names + a literal", |n| {
        let mut v = b"z@[IPv6:::1], ".to_vec();
        v.extend(repeat_to("=?utf-8?Q?=5B0.0.0.0=5D?= <x@y.com>, ", n - 14));
        v
    });
    assert_linear("R7-2: N decoded placeholders x one long literal", |n| {
        let literal = format!("[IPv6:{}]", "a".repeat(n / 2));
        let mut v = format!("({literal}) z@x.com, ").into_bytes();
        let word = format!("=?utf-8?Q?{}?=", "=5B0.0.0.0]".repeat(5));
        v.extend(repeat_to(&word, n - v.len()));
        v
    });
    assert_linear("every low pair spelled by an encoded word", |n| {
        let mut v = b"z@[IPv6:::1], ".to_vec();
        let mut k = 0_usize;
        while v.len() < n {
            let word = format!("=?utf-8?Q?=5B{}.{}.0=5D?= <x@y.com>, ", k >> 8, k & 255);
            v.extend_from_slice(word.as_bytes());
            k += 1;
        }
        v.truncate(n);
        v
    });
    assert_linear(
        "decoded placeholders in one long name + many literals",
        |n| {
            let mut v = b"\"".to_vec();
            v.extend(repeat_to("[IPv6:::1] =?utf-8?Q?=5B0.0.0.0=5D?= ", n - 20));
            v.extend_from_slice(b"\" <x@y.com>");
            v
        },
    );
}
