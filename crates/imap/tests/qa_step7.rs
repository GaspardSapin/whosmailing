//! QA step 7, `whosmailing-imap` (`make qa-step7`): black-box attacks on what step 7 added to the public API, written
//! from `docs/specs/07-trash.md` sections 2 (I33 to I35, I38), 5.1, 6.2, 6.4 and 16 and not from the sources.
//!
//! - `UidSet` against an independent encoder written from I35 (differential), at the edges of `u32`, with
//!   look-alike digits and after hostile text;
//! - `MoveAuthorization` at every bound;
//! - linearity of the ids reader on hostile values: the time of 8 times more bytes is about 8 times more, byte at a
//!   time delivery included (a ratio between sizes, never an absolute bound; debug and `--release`);
//! - the guard tables of both policies are crate-private (`wire.rs`, `trash/command.rs` unit tests); what a
//!   black box can say about them is that the two session types expose no method that takes a command text, which
//!   `readonly_source_scan.rs` pins, and that the fake never saw a write line from a session that did not move.
//!
//! No test connects to anything but the in-process fake on loopback.

use std::time::{Duration, Instant};

use proptest::prelude::*;
use whosmailing_imap::fetch_harness::{Scenario, run_ids};
use whosmailing_imap::{
    AuthorizationError, MAX_AUTHORIZED_UIDS, MAX_SET_BYTES, MAX_SET_UIDS, MoveAuthorization,
    UidSet, UidSetError,
};

/// The canonical text of strictly ascending UIDs, written from I35 and sharing nothing with the crate.
fn spec_text(uids: &[u32]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < uids.len() {
        let mut j = i;
        while j + 1 < uids.len() && uids[j + 1] == uids[j] + 1 {
            j += 1;
        }
        parts.push(if i == j {
            uids[i].to_string()
        } else {
            format!("{}:{}", uids[i], uids[j])
        });
        i = j + 1;
    }
    parts.join(",")
}

#[test]
fn the_constants_are_the_spec_values() {
    assert_eq!(MAX_SET_UIDS, 500);
    assert_eq!(MAX_SET_BYTES, 8_192);
    assert_eq!(MAX_AUTHORIZED_UIDS, 100_000);
}

#[test]
fn a_set_at_the_top_of_u32_is_encoded_and_parsed_without_wrapping() {
    let top = [u32::MAX - 2, u32::MAX - 1, u32::MAX];
    let set = UidSet::from_sorted(&top).unwrap();
    assert_eq!(set.to_text(), "4294967293:4294967295");
    assert_eq!(set.len(), 3);
    assert_eq!(UidSet::parse(&set.to_text()).unwrap(), set);
    assert_eq!(set.iter().collect::<Vec<_>>(), top);
    let single = UidSet::from_sorted(&[u32::MAX]).unwrap();
    assert_eq!(single.to_text(), "4294967295");
    // The next number is not a UID.
    assert!(matches!(
        UidSet::parse("4294967296"),
        Err(UidSetError::Malformed)
    ));
    assert!(matches!(
        UidSet::parse("1:4294967296"),
        Err(UidSetError::Malformed)
    ));
    // A range over the whole space is far above the cardinality cap and must not wrap around to a small width.
    assert!(matches!(
        UidSet::parse("1:4294967295"),
        Err(UidSetError::TooMany)
    ));
    assert!(matches!(UidSet::parse("1:501"), Err(UidSetError::TooMany)));
    assert_eq!(UidSet::parse("1:500").unwrap().len(), 500);
    assert_eq!(UidSet::parse("4294966796:4294967295").unwrap().len(), 500);
    assert!(matches!(
        UidSet::parse("4294966795:4294967295"),
        Err(UidSetError::TooMany)
    ));
}

#[test]
fn hostile_texts_are_refused_with_a_typed_error_and_never_accepted() {
    let long_zeros = format!("{}1", "0".repeat(MAX_SET_BYTES));
    let long_digits = "9".repeat(MAX_SET_BYTES + 1);
    let cases: Vec<(String, &str)> = vec![
        (String::new(), "empty"),
        ("٣".to_owned(), "arabic-indic digit"),
        ("１".to_owned(), "full-width digit"),
        ("1\u{0}".to_owned(), "NUL"),
        ("1\n".to_owned(), "LF"),
        ("1\r\n2".to_owned(), "CRLF"),
        (" 1".to_owned(), "leading space"),
        ("1 ".to_owned(), "trailing space"),
        ("1, 3".to_owned(), "space after comma"),
        ("+1".to_owned(), "plus"),
        ("-1".to_owned(), "minus"),
        ("1e3".to_owned(), "exponent"),
        ("0x10".to_owned(), "hex"),
        ("1.5".to_owned(), "dot"),
        ("1:".to_owned(), "open range"),
        (":2".to_owned(), "open range left"),
        ("1:*".to_owned(), "star"),
        ("*".to_owned(), "star alone"),
        ("1:2:3".to_owned(), "two colons"),
        ("1,,3".to_owned(), "empty element"),
        (",1".to_owned(), "leading comma"),
        ("1,".to_owned(), "trailing comma"),
        ("5:3".to_owned(), "descending range"),
        ("3,2".to_owned(), "descending"),
        ("3,3".to_owned(), "repeat"),
        ("1:5,3:9".to_owned(), "overlap"),
        ("1:5,6".to_owned(), "adjacent"),
        ("1,2".to_owned(), "adjacent singles"),
        ("007".to_owned(), "leading zeros"),
        ("0".to_owned(), "zero"),
        ("0:5".to_owned(), "zero range"),
        ("1\u{200b}".to_owned(), "zero width space"),
        ("1\u{202e}".to_owned(), "bidi override"),
        ("\u{feff}1".to_owned(), "BOM"),
        (long_zeros, "long run of zeros"),
        (long_digits, "text over the cap"),
        ("1,3,5,".repeat(2_000), "long list"),
    ];
    for (text, what) in cases {
        let r = UidSet::parse(&text);
        assert!(
            r.is_err(),
            "{what}: {:?} was accepted",
            &text[..text.len().min(40)]
        );
    }
    // The text bound is checked first and does not depend on the content.
    assert!(matches!(
        UidSet::parse(&"9".repeat(MAX_SET_BYTES + 1)),
        Err(UidSetError::TooLong)
    ));
    // The cap of 500 is by width, so 500 singles are fine and 501 are not.
    let singles = |n: u32| -> Vec<u32> { (0..n).map(|i| 2 * i + 1).collect() };
    let ok = UidSet::from_sorted(&singles(500)).unwrap();
    assert_eq!(ok.len(), 500);
    assert!(ok.to_text().len() <= MAX_SET_BYTES);
    assert!(matches!(
        UidSet::from_sorted(&singles(501)),
        Err(UidSetError::TooMany)
    ));
    assert!(matches!(UidSet::from_sorted(&[]), Err(UidSetError::Empty)));
    assert!(matches!(UidSet::from_sorted(&[0]), Err(UidSetError::Zero)));
    assert!(matches!(
        UidSet::from_sorted(&[2, 1]),
        Err(UidSetError::NotAscending)
    ));
    assert!(matches!(
        UidSet::from_sorted(&[4, 4]),
        Err(UidSetError::NotAscending)
    ));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn the_encoder_equals_an_independent_one_and_covers_nothing_extra(
        picks in proptest::collection::btree_set(1u32..2_000, 1..=500)
    ) {
        let uids: Vec<u32> = picks.into_iter().collect();
        let set = UidSet::from_sorted(&uids).unwrap();
        prop_assert_eq!(set.to_text(), spec_text(&uids));
        prop_assert_eq!(set.len() as usize, uids.len());
        prop_assert_eq!(set.iter().collect::<Vec<_>>(), uids.clone());
        // A UID the list does not hold is never reported as covered, whatever the merging did.
        for probe in 0u32..2_100 {
            prop_assert_eq!(set.contains(probe), uids.binary_search(&probe).is_ok(), "probe {}", probe);
        }
        for (i, u) in uids.iter().enumerate() {
            prop_assert_eq!(set.position(*u), Some(i));
        }
        prop_assert_eq!(UidSet::parse(&set.to_text()).unwrap(), set);
    }

    #[test]
    fn a_parse_that_succeeds_is_the_canonical_text_of_what_it_covers(
        text in "[0-9:,*+ -]{0,60}"
    ) {
        if let Ok(set) = UidSet::parse(&text) {
            let covered: Vec<u32> = set.iter().collect();
            prop_assert!(covered.len() <= 500);
            prop_assert_eq!(&spec_text(&covered), &text, "only the canonical spelling parses");
        }
    }

    #[test]
    fn arbitrary_unicode_never_panics_and_never_widens(text in "\\PC{0,200}") {
        if let Ok(set) = UidSet::parse(&text) {
            prop_assert!(set.len() <= 500);
            prop_assert!(text.bytes().all(|b| b.is_ascii_digit() || b == b':' || b == b','));
        }
    }
}

#[test]
fn an_authorization_checks_every_bound() {
    assert!(MoveAuthorization::new(7, vec![1]).is_ok());
    let auth = MoveAuthorization::new(7, vec![3, 9, u32::MAX]).unwrap();
    assert_eq!(
        (auth.uidvalidity(), auth.uids()),
        (7, &[3, 9, u32::MAX][..])
    );
    assert_eq!(
        MoveAuthorization::new(7, vec![]).unwrap_err(),
        AuthorizationError::Empty
    );
    assert_eq!(
        MoveAuthorization::new(0, vec![1]).unwrap_err(),
        AuthorizationError::Zero
    );
    assert_eq!(
        MoveAuthorization::new(7, vec![0, 1]).unwrap_err(),
        AuthorizationError::Zero
    );
    for bad in [vec![2, 1], vec![1, 1], vec![1, 5, 5], vec![u32::MAX, 1]] {
        assert_eq!(
            MoveAuthorization::new(7, bad.clone()).unwrap_err(),
            AuthorizationError::NotAscending,
            "{bad:?}"
        );
    }
    let exact: Vec<u32> = (1..=MAX_AUTHORIZED_UIDS as u32).collect();
    assert!(MoveAuthorization::new(7, exact).is_ok());
    let over: Vec<u32> = (1..=MAX_AUTHORIZED_UIDS as u32 + 1).collect();
    assert_eq!(
        MoveAuthorization::new(7, over).unwrap_err(),
        AuthorizationError::TooMany
    );
    // The error text holds no value from the caller.
    for e in [
        AuthorizationError::Empty,
        AuthorizationError::TooMany,
        AuthorizationError::NotAscending,
        AuthorizationError::Zero,
    ] {
        assert!(!e.to_string().chars().any(|c| c.is_ascii_digit()), "{e}");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// linearity of the ids reader on hostile values
// ---------------------------------------------------------------------------------------------------------------

const TAG: &str = "A0099";

fn wanted() -> UidSet {
    UidSet::from_sorted(&[1, 2, 3]).unwrap()
}

fn timed(data: Vec<u8>, chunk: usize) -> Duration {
    let mut scenario = Scenario::new(data);
    scenario.chunk_sizes = vec![chunk];
    scenario.max_command_bytes = u64::MAX;
    scenario.total = Duration::from_secs(120);
    let started = Instant::now();
    let t = run_ids(TAG, &wanted(), &scenario);
    let elapsed = started.elapsed();
    // Whatever the verdict, the reader answered (a typed error or a count) and kept its buffer bounded.
    assert!(t.peak_buffer < 8 * 1024 * 1024, "buffer {}", t.peak_buffer);
    let _ = t.result;
    elapsed
}

/// The median of three runs, in microseconds, at least 1.
fn micros(data: &[u8], chunk: usize) -> f64 {
    let mut v: Vec<f64> = (0..3)
        .map(|_| timed(data.to_vec(), chunk).as_secs_f64() * 1e6)
        .collect();
    v.sort_by(f64::total_cmp);
    v[1].max(1.0)
}

fn transcript(body: &str) -> Vec<u8> {
    format!("* 1 EXISTS\r\n{body}{TAG} OK done\r\n").into_bytes()
}

/// Time at `n` and `8 n` of a hostile shape must grow like 8, not like 64; allow a factor of 4 of noise.
fn assert_linear(what: &str, make: impl Fn(usize) -> Vec<u8>, chunk: usize, n: usize) {
    let small = micros(&make(n), chunk);
    let large = micros(&make(8 * n), chunk);
    let ratio = large / small;
    eprintln!("{what}: n={n} {small:.0} us, 8n {large:.0} us, ratio {ratio:.1}");
    assert!(
        ratio < 8.0 * 4.0,
        "{what}: 8 times the input took {ratio:.1} times the time (small {small:.0} us)"
    );
}

#[test]
fn hostile_ids_answers_are_read_in_linear_time() {
    // Unsolicited updates for UIDs outside the set: every one is skipped.
    assert_linear(
        "unsolicited updates",
        |n| {
            let mut b = String::new();
            for i in 0..n {
                b.push_str(&format!(
                    "* {} FETCH (UID {} X-GM-MSGID 5 FLAGS (\\Seen))\r\n",
                    i + 1,
                    10_000 + i
                ));
            }
            transcript(&b)
        },
        4096,
        2_000,
    );
    // One response whose unknown item is a very long parenthesized list: skipped under the budget, never rescanned.
    assert_linear(
        "long unknown item",
        |n| {
            let inner = "(a ".repeat(n / 3);
            let closer = ")".repeat(n / 3);
            transcript(&format!(
                "* 1 FETCH (UID 1 X-UNKNOWN {inner}x{closer} X-GM-MSGID 7 FLAGS ())\r\n"
            ))
        },
        4096,
        4_000,
    );
    // Many flags in one response (over the 32-flag cap): refused, in time proportional to the bytes.
    assert_linear(
        "flag flood",
        |n| {
            let flags = "\\A ".repeat(n / 3);
            transcript(&format!(
                "* 1 FETCH (UID 1 X-GM-MSGID 7 FLAGS ({flags}))\r\n"
            ))
        },
        4096,
        6_000,
    );
    // Digits: a gm_msgid of a million digits.
    assert_linear(
        "huge gm_msgid",
        |n| {
            transcript(&format!(
                "* 1 FETCH (UID 1 X-GM-MSGID {} FLAGS ())\r\n",
                "9".repeat(n)
            ))
        },
        4096,
        4_000,
    );
    // Byte-at-a-time delivery of a whole answer: the cost per byte stays flat (no rescanning of the buffer).
    assert_linear(
        "one byte per read",
        |n| {
            let mut b = String::new();
            for i in 0..n / 60 {
                b.push_str(&format!(
                    "* {} FETCH (UID {} X-GM-MSGID {} FLAGS (\\Seen))\r\n",
                    i + 1,
                    10_000 + i,
                    i
                ));
            }
            transcript(&b)
        },
        1,
        4_800,
    );
    // The same whole-answer bytes at one chunk: the verdict does not depend on the chunking.
    let data = transcript(&"* 1 FETCH (UID 2 X-GM-MSGID 8 FLAGS (\\Seen))\r\n".repeat(50));
    let mut a = Scenario::new(data.clone());
    a.chunk_sizes = vec![1];
    let mut b = Scenario::new(data);
    b.chunk_sizes = vec![1 << 20];
    let (ta, tb) = (run_ids(TAG, &wanted(), &a), run_ids(TAG, &wanted(), &b));
    assert_eq!(ta.records, tb.records);
    assert_eq!(format!("{:?}", ta.result), format!("{:?}", tb.result));
}
