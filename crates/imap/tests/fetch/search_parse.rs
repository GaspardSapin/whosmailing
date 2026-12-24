//! The `* SEARCH` answer of a windowed `UID SEARCH UID lo:hi` on byte fixtures (spec 05 sections 6.4 and 16, row
//! `imap`): empty, one number, many, several lines, the optional ` (MODSEQ n)` suffix, a trailing space, the
//! same result for every chunking (a split at every byte), and a proptest of generated sorted sets. The
//! hostile answers are in `search_hostile.rs`.

use proptest::prelude::*;
use whosmailing_imap::fetch_harness::{Scenario, SearchTranscript, run_search, run_search_into};
use whosmailing_imap::{SEARCH_WINDOW_UIDS, SearchSummary, UidRange};

const TAG: &str = "A0012";

fn range(lo: u32, hi: u32) -> UidRange {
    UidRange::new(lo, hi).unwrap()
}

fn search(data: &str, chunk: usize, lo: u32, hi: u32) -> SearchTranscript {
    let mut scenario = Scenario::new(data.as_bytes().to_vec());
    scenario.chunk_sizes = vec![chunk];
    run_search(TAG, range(lo, hi), &scenario)
}

fn ok(data: &str, lo: u32, hi: u32) -> (Vec<u32>, SearchSummary) {
    let t = search(data, 4096, lo, hi);
    let summary = t.result.expect("a valid answer");
    (t.uids, summary)
}

#[test]
fn an_empty_window_is_an_empty_list_with_or_without_a_line() {
    for data in [
        format!("* SEARCH\r\n{TAG} OK Success\r\n"),
        format!("{TAG} OK Success\r\n"),
        format!("* SEARCH \r\n{TAG} OK Success\r\n"),
    ] {
        let (uids, summary) = ok(&data, 1, 20_000);
        assert!(uids.is_empty(), "{data:?}");
        assert_eq!(summary.uids, 0);
    }
}

#[test]
fn one_and_many_numbers() {
    let (uids, summary) = ok(&format!("* SEARCH 4\r\n{TAG} OK Success\r\n"), 1, 20);
    assert_eq!((uids, summary.uids, summary.lines), (vec![4], 1, 1));
    let (uids, summary) = ok(
        &format!("* SEARCH 1 4 9 17 20\r\n{TAG} OK Success\r\n"),
        1,
        20,
    );
    assert_eq!(uids, [1, 4, 9, 17, 20]);
    assert_eq!((summary.uids, summary.lines), (5, 1));
    // The top of the UID space.
    let (uids, _) = ok(
        &format!("* SEARCH 4294967294 4294967295\r\n{TAG} OK Success\r\n"),
        4_294_947_296,
        u32::MAX,
    );
    assert_eq!(uids, [4_294_967_294, u32::MAX]);
}

#[test]
fn several_lines_are_one_ascending_list() {
    let data = format!(
        "* 5 EXISTS\r\n* SEARCH 1 2\r\n* SEARCH 3\r\n* 7 FETCH (UID 4 FLAGS (\\Seen) MODSEQ (9))\r\n* SEARCH 10 11\r\n{TAG} OK Success\r\n"
    );
    let (uids, summary) = ok(&data, 1, 20);
    assert_eq!(uids, [1, 2, 3, 10, 11]);
    assert_eq!((summary.uids, summary.lines), (5, 3));
    assert_eq!(summary.bytes, data.len() as u64);
}

#[test]
fn the_modseq_suffix_and_the_trailing_space_are_tolerated() {
    for line in [
        "* SEARCH 4 9 (MODSEQ 123)",
        "* SEARCH 4 9 ",
        "* SEARCH 4 9",
        "* search 4 9 (modseq 123)",
        "* SEARCH 4 9 (MODSEQ 9007199254740991)",
    ] {
        let (uids, _) = ok(&format!("{line}\r\n{TAG} OK Success\r\n"), 1, 20);
        assert_eq!(uids, [4, 9], "{line}");
    }
}

#[test]
fn every_chunking_gives_the_same_answer() {
    let data = format!(
        "* OK [HIGHESTMODSEQ 5] x\r\n* SEARCH 1 2 3 \r\n* SEARCH 4 (MODSEQ 77)\r\n* 3 EXPUNGE\r\n{TAG} OK Success\r\n"
    );
    for chunk in 1..=data.len() {
        let t = search(&data, chunk, 1, 20);
        let summary = t.result.unwrap();
        assert_eq!(t.uids, [1, 2, 3, 4], "chunk {chunk}");
        assert_eq!((summary.uids, summary.lines), (4, 2));
    }
    // Mixed sizes, cycled.
    let mut scenario = Scenario::new(data.as_bytes().to_vec());
    scenario.chunk_sizes = vec![1, 2, 3, 5, 8, 13];
    assert_eq!(run_search(TAG, range(1, 20), &scenario).uids, [1, 2, 3, 4]);
}

#[test]
fn a_full_window_of_20000_uids_fits_the_line_cap() {
    // The widest search window, every UID present, at the top of the UID space (10-digit numbers, 11 bytes each).
    let lo = u32::MAX - SEARCH_WINDOW_UIDS + 1;
    let mut line = String::from("* SEARCH");
    for uid in lo..=u32::MAX {
        line.push(' ');
        line.push_str(&uid.to_string());
    }
    let data = format!("{line}\r\n{TAG} OK Success\r\n");
    assert!(line.len() < 256 * 1024, "{}", line.len());
    let mut out = Vec::new();
    let mut scenario = Scenario::new(data.into_bytes());
    scenario.chunk_sizes = vec![4096];
    let summary =
        run_search_into(TAG, range(lo, u32::MAX), &scenario, &mut out).expect("a full window");
    assert_eq!(summary.uids, SEARCH_WINDOW_UIDS);
    assert_eq!(out.len(), SEARCH_WINDOW_UIDS as usize);
    assert!(out.windows(2).all(|w| w[0] < w[1]));
    assert!(out.capacity() >= SEARCH_WINDOW_UIDS as usize);
}

#[test]
fn the_vector_is_cleared_first_and_reused() {
    let mut scenario = Scenario::new(format!("* SEARCH 3 4\r\n{TAG} OK Success\r\n").into_bytes());
    scenario.chunk_sizes = vec![7];
    let mut out = vec![99, 98, 97];
    let summary = run_search_into(TAG, range(1, 10), &scenario, &mut out).unwrap();
    assert_eq!((out.as_slice(), summary.uids), (&[3, 4][..], 2));
}

proptest! {
    /// Any ascending set of any window, written on one to four lines, in any chunking, comes back unchanged.
    #[test]
    fn generated_sorted_sets_round_trip(
        lo in 1_u32..=4_000_000_000,
        picks in proptest::collection::btree_set(0_u32..2_000, 0..400),
        cuts in proptest::collection::btree_set(0_usize..400, 0..3),
        suffix in any::<bool>(),
        trailing_space in any::<bool>(),
        chunk in 1_usize..300,
    ) {
        let hi = lo + 1_999;
        let uids: Vec<u32> = picks.iter().map(|p| lo + p).collect();
        // Split the sorted list into at most four consecutive lines at the cut points.
        let mut data = String::new();
        let mut start = 0;
        let mut bounds: Vec<usize> = cuts.iter().copied().filter(|c| *c < uids.len()).collect();
        bounds.push(uids.len());
        for end in bounds {
            if end < start { continue; }
            data.push_str("* SEARCH");
            for uid in &uids[start..end] {
                data.push(' ');
                data.push_str(&uid.to_string());
            }
            if suffix { data.push_str(" (MODSEQ 12345)"); } else if trailing_space { data.push(' '); }
            data.push_str("\r\n");
            start = end;
        }
        data.push_str(&format!("{TAG} OK Success\r\n"));
        let t = search(&data, chunk, lo, hi);
        let summary = t.result.unwrap();
        prop_assert_eq!(&t.uids, &uids);
        prop_assert_eq!(summary.uids as usize, uids.len());
    }

    /// Arbitrary bytes never panic, and the result does not depend on the chunking.
    #[test]
    fn arbitrary_bytes_never_panic_and_chunking_changes_nothing(
        data in proptest::collection::vec(any::<u8>(), 0..400),
        chunk in 1_usize..64,
    ) {
        let digest = |chunk: usize| {
            let mut s = Scenario::new(data.clone());
            s.chunk_sizes = vec![chunk];
            let t = run_search(TAG, range(1, 1000), &s);
            (t.uids, format!("{:?}", t.result))
        };
        prop_assert_eq!(digest(1 << 20), digest(chunk));
    }

    /// SEARCH-shaped noise: whatever succeeds is exact (ascending, inside the window, at most the width).
    #[test]
    fn search_shaped_noise_is_exact_or_an_error(
        lines in proptest::collection::vec("\\* SEARCH( [0-9]{1,5}){0,8}( \\(MODSEQ [0-9]{1,4}\\))?", 0..6),
    ) {
        let mut data = String::new();
        for line in &lines {
            data.push_str(line);
            data.push_str("\r\n");
        }
        data.push_str(&format!("{TAG} OK Success\r\n"));
        let t = search(&data, 11, 100, 400);
        if t.result.is_ok() {
            prop_assert!(t.uids.windows(2).all(|w| w[0] < w[1]));
            prop_assert!(t.uids.iter().all(|u| (100..=400).contains(u)));
            prop_assert!(t.uids.len() <= 301);
        }
    }
}
