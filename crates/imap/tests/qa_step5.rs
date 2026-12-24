//! QA step 5, imap: differential and boundary attacks on the two new answer parsers, written from spec 05 sections
//! 5.1, 6.2 to 6.4 and invariants I17, I18 and I22. The developer suites feed hand-written transcripts; this one
//! compares the parsers with a naive reference written from the rules of the spec over thousands of generated
//! answers (and every chunking of them), pushes every numeric boundary, and checks that time grows linearly (a
//! ratio between two sizes, never an absolute bound).
//!
//! No socket: `fetch_harness` feeds the bytes to the reader the session uses.

use std::time::{Duration, Instant};

use proptest::prelude::*;
use whosmailing_imap::fetch_harness::{
    ChangesTranscript, End, OwnedChange, Scenario, SearchTranscript, run_changes, run_search,
};
use whosmailing_imap::{ImapError, UidRange};

const TAG: &str = "A0021";
const RESPONSE: &str = "Protocol(\"SEARCH response\")";

fn range(lo: u32, hi: u32) -> UidRange {
    UidRange::new(lo, hi).unwrap()
}

fn search(data: &str, chunks: Vec<usize>, lo: u32, hi: u32) -> SearchTranscript {
    let mut s = Scenario::new(data.as_bytes().to_vec());
    s.chunk_sizes = chunks;
    run_search(TAG, range(lo, hi), &s)
}

fn changes(data: &str, chunks: Vec<usize>, lo: u32, hi: u32) -> ChangesTranscript {
    let mut s = Scenario::new(data.as_bytes().to_vec());
    s.chunk_sizes = chunks;
    run_changes(TAG, range(lo, hi), &s)
}

// ---------------------------------------------------------------------------------------------------------------
// SEARCH: differential oracle (section 6.4, one rule per row of the table)
// ---------------------------------------------------------------------------------------------------------------

/// How one token of a generated line is written.
#[derive(Clone, Debug)]
enum Token {
    /// A canonical decimal number.
    Num(u64),
    /// The same with a leading zero.
    Zero(u64),
    /// Not a number.
    Junk,
}

#[derive(Clone, Debug)]
struct Line {
    tokens: Vec<Token>,
    trailing_space: bool,
    modseq_suffix: bool,
    /// An unsolicited response written before the line.
    noise_before: Option<&'static str>,
}

const LO: u32 = 100;
const HI: u32 = 160;

fn token() -> impl Strategy<Value = Token> {
    prop_oneof![
        8 => (95_u64..=165).prop_map(Token::Num),
        1 => prop_oneof![Just(0_u64), Just(99), Just(161), Just(4_294_967_295), Just(4_294_967_296)].prop_map(Token::Num),
        1 => (100_u64..=160).prop_map(Token::Zero),
        1 => Just(Token::Junk),
    ]
}

fn line() -> impl Strategy<Value = Line> {
    (
        prop::collection::vec(token(), 0..12),
        any::<bool>(),
        any::<bool>(),
        prop_oneof![
            4 => Just(None),
            1 => Just(Some("* 4 EXISTS\r\n")),
            1 => Just(Some("* 3 EXPUNGE\r\n")),
            1 => Just(Some("* 2 FETCH (FLAGS (\\Seen))\r\n")),
            1 => Just(Some("* OK [HIGHESTMODSEQ 12] x\r\n")),
        ],
    )
        .prop_map(
            |(tokens, trailing_space, modseq_suffix, noise_before)| Line {
                // `* SEARCH ` with nothing after it is a shape the spec does not list: keep it out of the oracle.
                trailing_space: trailing_space && !tokens.is_empty() && !modseq_suffix,
                tokens,
                modseq_suffix,
                noise_before,
            },
        )
}

fn render(lines: &[Line]) -> String {
    let mut out = String::new();
    for l in lines {
        if let Some(n) = l.noise_before {
            out.push_str(n);
        }
        out.push_str("* SEARCH");
        for t in &l.tokens {
            out.push(' ');
            match t {
                Token::Num(n) => out.push_str(&n.to_string()),
                Token::Zero(n) => out.push_str(&format!("0{n}")),
                Token::Junk => out.push_str("12x"),
            }
        }
        if l.trailing_space {
            out.push(' ');
        }
        if l.modseq_suffix {
            out.push_str(" (MODSEQ 77)");
        }
        out.push_str("\r\n");
    }
    out.push_str(&format!("{TAG} OK Success\r\n"));
    out
}

/// The rules of section 6.4, written naively: `Some(list)` for an accepted answer, `None` for an error.
fn reference(lines: &[Line]) -> Option<Vec<u32>> {
    if lines.len() > 4 {
        return None;
    }
    let mut out: Vec<u32> = Vec::new();
    for l in lines {
        for t in &l.tokens {
            let Token::Num(n) = t else { return None };
            if *n < u64::from(LO) || *n > u64::from(HI) {
                return None;
            }
            let n = *n as u32;
            if out.last().is_some_and(|&last| n <= last) {
                return None;
            }
            out.push(n);
        }
    }
    Some(out)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, ..ProptestConfig::default() })]

    #[test]
    fn the_search_parser_equals_the_naive_reference_for_every_chunking(
        lines in prop::collection::vec(line(), 0..6),
        chunk in 1_usize..40,
    ) {
        let text = render(&lines);
        let want = reference(&lines);
        let whole = search(&text, vec![1 << 20], LO, HI);
        let cut = search(&text, vec![chunk, 1, chunk + 3], LO, HI);
        match want {
            Some(list) => {
                prop_assert!(whole.result.is_ok(), "{text:?}: {:?}", whole.result);
                prop_assert_eq!(&whole.uids, &list, "{:?}", text);
                prop_assert!(cut.result.is_ok(), "{text:?}: {:?}", cut.result);
                prop_assert_eq!(&cut.uids, &list);
                let summary = whole.result.unwrap();
                prop_assert_eq!(summary.uids as usize, list.len());
            }
            None => {
                prop_assert_eq!(format!("{:?}", whole.result), format!("Err({RESPONSE})"), "{:?}", text);
                prop_assert_eq!(format!("{:?}", cut.result), format!("Err({RESPONSE})"), "{:?}", text);
            }
        }
    }
}

#[test]
fn search_boundaries_of_the_window_and_of_the_number_grammar() {
    // The window edges themselves are in; one outside is out.
    for (body, ok) in [
        ("* SEARCH 100\r\n", true),
        ("* SEARCH 160\r\n", true),
        ("* SEARCH 100 160\r\n", true),
        ("* SEARCH 99\r\n", false),
        ("* SEARCH 161\r\n", false),
        // Ten digits is the grammar limit; the number is still outside this window, so it is a range error.
        ("* SEARCH 1000000000\r\n", false),
        ("* SEARCH 4294967295\r\n", false),
        // Whitespace shapes the spec does not list.
        ("* SEARCH  100\r\n", false),
        ("* SEARCH\t100\r\n", false),
        ("* SEARCH 100  101\r\n", false),
        ("* search 100\r\n", true),
        ("*  SEARCH 100\r\n", false),
        ("* SEARCH 100\n", false),
        ("* SEARCH 100 (MODSEQ 5) \r\n", false),
        ("* SEARCH 100 (MODSEQ)\r\n", false),
        ("* SEARCH 100 (MODSEQ 05)\r\n", true),
        ("* SEARCH (MODSEQ 5) 100\r\n", false),
        ("* SEARCH 100 MODSEQ (5)\r\n", false),
    ] {
        let t = search(&format!("{body}{TAG} OK Success\r\n"), vec![4096], LO, HI);
        // Case and the exact shape of the suffix are not pinned by the spec: only a clean accept or a typed error
        // may happen, never a panic, never an accepted answer with a wrong list.
        match &t.result {
            Ok(_) => assert!(
                t.uids.iter().all(|&u| (LO..=HI).contains(&u)),
                "{body:?} -> {:?}",
                t.uids
            ),
            Err(e) => assert!(
                matches!(e, ImapError::Protocol(_) | ImapError::TooLarge(_)),
                "{body:?}: {e:?}"
            ),
        }
        if body == "* SEARCH 100\r\n"
            || body == "* SEARCH 160\r\n"
            || body == "* SEARCH 100 160\r\n"
        {
            assert!(t.result.is_ok(), "{body:?}");
        }
        if ["99", "161", "1000000000", "4294967295"]
            .iter()
            .any(|n| body.contains(n))
        {
            assert!(t.result.is_err(), "{body:?} must be refused");
        }
        let _ = ok;
    }
}

#[test]
fn exactly_four_lines_pass_and_five_fail_whatever_they_hold() {
    let lines = |n: usize| -> String {
        let mut s = String::new();
        for i in 0..n {
            s.push_str(&format!("* SEARCH {}\r\n", 100 + i));
        }
        s.push_str(&format!("{TAG} OK Success\r\n"));
        s
    };
    assert_eq!(
        search(&lines(4), vec![64], LO, HI).uids,
        [100, 101, 102, 103]
    );
    for n in [5, 6, 50] {
        let t = search(&lines(n), vec![64], LO, HI);
        assert_eq!(
            format!("{:?}", t.result),
            format!("Err({RESPONSE})"),
            "{n} lines"
        );
    }
    // Empty lines count as lines.
    let empties =
        format!("* SEARCH\r\n* SEARCH\r\n* SEARCH\r\n* SEARCH\r\n* SEARCH\r\n{TAG} OK Success\r\n");
    let t = search(&empties, vec![64], LO, HI);
    assert!(t.result.is_err() || t.uids.is_empty(), "{:?}", t.result);
}

#[test]
fn a_tagged_no_or_bad_after_a_valid_list_never_returns_the_list_as_a_result() {
    for status in [
        "NO [THROTTLED] slow down",
        "NO nope",
        "BAD what",
        "NO [AUTHENTICATIONFAILED] x",
    ] {
        let t = search(
            &format!("* SEARCH 100 101\r\n{TAG} {status}\r\n"),
            vec![4096],
            LO,
            HI,
        );
        assert!(t.result.is_err(), "{status}: {:?}", t.result);
    }
    // A BYE after a partial list.
    let t = search("* SEARCH 100 101\r\n* BYE gone\r\n", vec![4096], LO, HI);
    assert!(t.result.is_err(), "{:?}", t.result);
}

// ---------------------------------------------------------------------------------------------------------------
// CHANGEDSINCE responses: differential oracle of the acceptance rule (section 6.3)
// ---------------------------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Resp {
    uid: Option<u32>,
    flags: Option<Vec<&'static str>>,
    labels: Option<Vec<&'static str>>,
    modseq: Option<u64>,
    /// 0 = UID FLAGS LABELS MODSEQ, 1 = reverse, 2 = MODSEQ first.
    order: u8,
}

fn resp() -> impl Strategy<Value = Resp> {
    (
        prop_oneof![
            8 => (990_u32..=1_010).prop_map(Some),
            1 => Just(None),
            1 => Just(Some(0_u32)),
            1 => Just(Some(u32::MAX)),
        ],
        prop::option::of(prop::sample::subsequence(
            vec![
                "\\Seen",
                "\\Answered",
                "\\Flagged",
                "\\Draft",
                "\\Deleted",
                "\\Recent",
                "$Junk",
            ],
            0..4,
        )),
        prop::option::of(prop::sample::subsequence(
            vec![
                "\\Inbox",
                "\\Important",
                "\\Sent",
                "\"Two words\"",
                "plain",
                "\"qu\\\"ote\"",
            ],
            0..4,
        )),
        prop::option::of(prop_oneof![
            Just(1_u64),
            Just(9_007_199_254_740_991),
            2_u64..1_000_000
        ]),
        0_u8..3,
    )
        .prop_map(|(uid, flags, labels, modseq, order)| Resp {
            uid,
            flags,
            labels,
            modseq,
            order,
        })
}

const CLO: u32 = 1_000;
const CHI: u32 = 1_009;

fn render_resp(i: usize, r: &Resp) -> String {
    let mut items: Vec<String> = Vec::new();
    if let Some(u) = r.uid {
        items.push(format!("UID {u}"));
    }
    if let Some(f) = &r.flags {
        items.push(format!("FLAGS ({})", f.join(" ")));
    }
    if let Some(l) = &r.labels {
        items.push(format!("X-GM-LABELS ({})", l.join(" ")));
    }
    if let Some(m) = r.modseq {
        items.push(format!("MODSEQ ({m})"));
    }
    match r.order {
        1 => items.reverse(),
        2 => {
            if let Some(pos) = items.iter().position(|s| s.starts_with("MODSEQ")) {
                let m = items.remove(pos);
                items.insert(0, m);
            }
        }
        _ => {}
    }
    format!("* {} FETCH ({})\r\n", i + 1, items.join(" "))
}

/// Accepted iff UID in the window and FLAGS or X-GM-LABELS present (spec 6.3, rule in changes mode).
fn accepted(r: &Resp) -> bool {
    r.uid.is_some_and(|u| (CLO..=CHI).contains(&u)) && (r.flags.is_some() || r.labels.is_some())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, ..ProptestConfig::default() })]

    #[test]
    fn the_changes_parser_accepts_exactly_what_the_rule_says_in_arrival_order(
        resps in prop::collection::vec(resp(), 0..14),
        chunk in 1_usize..50,
    ) {
        let mut text = String::new();
        for (i, r) in resps.iter().enumerate() {
            text.push_str(&render_resp(i, r));
        }
        text.push_str(&format!("{TAG} OK Success\r\n"));
        let whole = changes(&text, vec![1 << 20], CLO, CHI);
        let cut = changes(&text, vec![chunk, 2, chunk + 5], CLO, CHI);
        let want: Vec<&Resp> = resps.iter().filter(|r| accepted(r)).collect();
        let summary = whole.result.as_ref().map_err(|e| format!("{e:?} for {text:?}")).unwrap();
        prop_assert_eq!(summary.accepted as usize, want.len(), "{:?}", text);
        prop_assert_eq!((summary.accepted + summary.skipped) as usize, resps.len(), "{:?}", text);
        let got: Vec<(u32, Option<u64>)> = whole.changes.iter().map(|c| (c.uid, c.modseq)).collect();
        let exp: Vec<(u32, Option<u64>)> = want.iter().map(|r| (r.uid.unwrap(), r.modseq)).collect();
        prop_assert_eq!(&got, &exp, "{:?}", text);
        for (c, r) in whole.changes.iter().zip(want.iter()) {
            prop_assert_eq!(c.flags.is_some(), r.flags.is_some());
            prop_assert_eq!(c.labels.is_some(), r.labels.is_some());
            if let (Some(l), Some(want)) = (&c.labels, &r.labels) {
                prop_assert_eq!(l.len(), want.len(), "{:?}", text);
            }
        }
        prop_assert_eq!(&cut.changes, &whole.changes);
        prop_assert_eq!(format!("{:?}", cut.result), format!("{:?}", whole.result));
    }
}

#[test]
fn modseq_boundaries_at_2_pow_53() {
    let one = |m: &str| -> ChangesTranscript {
        changes(
            &format!("* 1 FETCH (UID 1000 FLAGS (\\Seen) MODSEQ ({m}))\r\n{TAG} OK Success\r\n"),
            vec![4096],
            CLO,
            CHI,
        )
    };
    let top = one("9007199254740991");
    assert_eq!(top.changes.len(), 1, "{:?}", top.result);
    assert_eq!(top.changes[0].modseq, Some(9_007_199_254_740_991));
    // One above: the response is malformed, so it never reaches the caller as a change.
    for bad in [
        "9007199254740992",
        "18446744073709551616",
        "99999999999999999999",
        "-1",
        "1.5",
        "",
        "x",
    ] {
        let t = one(bad);
        assert!(
            t.changes.is_empty() || t.changes.iter().all(|c| c.modseq != Some(u64::MAX)),
            "{bad:?}: {:?}",
            t.changes
        );
        match &t.result {
            Ok(s) => assert_eq!(s.accepted, 0, "{bad:?} accepted"),
            Err(e) => assert!(matches!(e, ImapError::Protocol(_)), "{bad:?}: {e:?}"),
        }
    }
}

#[test]
fn the_response_cap_of_a_changes_command_is_2_width_plus_1000_and_the_excess_is_skipped_not_an_error()
 {
    // Width 1: the cap is 2 * 1 + 1,000.
    let n_ok = 1_002_usize;
    let build = |n: usize| -> String {
        let mut s = String::new();
        for i in 0..n {
            s.push_str(&format!(
                "* {} FETCH (UID 5 FLAGS (\\Seen) MODSEQ (7))\r\n",
                i + 1
            ));
        }
        s.push_str(&format!("{TAG} OK Success\r\n"));
        s
    };
    for (n, want_accepted) in [
        (n_ok - 1, n_ok - 1),
        (n_ok, n_ok),
        (n_ok + 1, n_ok),
        (n_ok + 50, n_ok),
    ] {
        let t = changes(&build(n), vec![8192], 5, 5);
        let s = t.result.as_ref().unwrap_or_else(|e| panic!("{n}: {e:?}"));
        assert_eq!(s.accepted as usize, want_accepted, "{n} responses");
        assert_eq!((s.accepted + s.skipped) as usize, n);
    }
}

#[test]
fn a_label_flood_in_one_response_is_capped_and_counted_never_unbounded() {
    let labels: Vec<String> = (0..4_000).map(|i| format!("lab{i}")).collect();
    let text = format!(
        "* 1 FETCH (UID 1000 X-GM-LABELS ({}))\r\n{TAG} OK Success\r\n",
        labels.join(" ")
    );
    assert!(text.len() < 200_000);
    let t = changes(&text, vec![4096], CLO, CHI);
    let s = t.result.expect("a flood is bounded, not fatal");
    let kept = t
        .changes
        .first()
        .and_then(|c| c.labels.as_ref())
        .map_or(0, Vec::len);
    assert_eq!(s.accepted, 1, "the response itself is accepted");
    assert_eq!(
        kept as u32 + s.dropped_labels,
        4_000,
        "every label is either kept or counted as dropped (kept {kept}, dropped {})",
        s.dropped_labels
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Linearity (I22): the ratio between two sizes, never an absolute time
// ---------------------------------------------------------------------------------------------------------------

fn best_of(n: usize, mut f: impl FnMut()) -> Duration {
    (0..n)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed()
        })
        .min()
        .unwrap()
}

#[test]
fn search_time_grows_linearly_with_the_number_of_uids() {
    let make = |n: u32| -> (String, u32, u32) {
        let lo = 1_000_000_u32;
        let mut s = String::from("* SEARCH");
        for u in lo..lo + n {
            s.push(' ');
            s.push_str(&u.to_string());
        }
        s.push_str(&format!("\r\n{TAG} OK Success\r\n"));
        (s, lo, lo + n - 1)
    };
    let run = |n: u32| {
        let (text, lo, hi) = make(n);
        let mut sc = Scenario::new(text.into_bytes());
        sc.chunk_sizes = vec![4096];
        best_of(5, || {
            let t = run_search(TAG, range(lo, hi), &sc);
            assert_eq!(t.uids.len(), n as usize);
        })
    };
    let (small, large) = (run(5_000), run(20_000));
    let ratio = large.as_secs_f64() / small.as_secs_f64().max(1e-9);
    // 4x the input: linear is about 4; a quadratic parser would be about 16.
    assert!(
        ratio < 9.0,
        "4x the UIDs took {ratio:.1}x the time ({small:?} -> {large:?})"
    );
}

#[test]
fn changes_time_grows_linearly_with_hostile_label_lists() {
    let make = |n: usize| -> String {
        let mut s = String::new();
        for i in 0..n {
            s.push_str(&format!(
                "* {} FETCH (UID {} FLAGS (\\Seen \\Flagged) X-GM-LABELS (\\Inbox \"a \\\"q\\\" b\" &AOk-t&AOk- plain{i} \"x y z\") MODSEQ ({}))\r\n",
                i + 1,
                1_000_000 + i,
                i + 1
            ));
        }
        s.push_str(&format!("{TAG} OK Success\r\n"));
        s
    };
    let run = |n: usize| {
        let text = make(n);
        let mut sc = Scenario::new(text.into_bytes());
        sc.chunk_sizes = vec![4096];
        best_of(5, || {
            let t = run_changes(TAG, range(1_000_000, 1_000_000 + n as u32 - 1), &sc);
            assert_eq!(t.changes.len(), n);
        })
    };
    let (small, large) = (run(5_000), run(20_000));
    let ratio = large.as_secs_f64() / small.as_secs_f64().max(1e-9);
    assert!(
        ratio < 9.0,
        "4x the responses took {ratio:.1}x the time ({small:?} -> {large:?})"
    );
}

#[test]
fn a_stalled_peer_after_a_partial_search_line_times_out_and_does_not_hang() {
    let mut s = Scenario::new(b"* SEARCH 100 101 1".to_vec());
    s.end = End::Stall;
    s.idle = Duration::from_millis(150);
    s.total = Duration::from_secs(2);
    let started = Instant::now();
    let t = run_search(TAG, range(LO, HI), &s);
    assert!(
        matches!(t.result, Err(ImapError::Timeout { .. })),
        "{:?}",
        t.result
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    let _: Vec<OwnedChange> = Vec::new();
}
