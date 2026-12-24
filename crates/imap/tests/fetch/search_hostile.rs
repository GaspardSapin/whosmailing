//! A hostile server against the `UID SEARCH` reader (spec 05 invariant I18 and section 16, row `imap`): every
//! anomaly of the answer is a typed error with bounded memory, never a skipped number, because a deletion
//! decision needs a complete list. No server and no socket: `fetch_harness` feeds the bytes to the reader the
//! session uses.

use std::time::Duration;

use whosmailing_imap::fetch_harness::{End, Scenario, SearchTranscript, run_search};
use whosmailing_imap::{ImapError, Limits, UidRange};

const TAG: &str = "A0013";
/// The window of the cases below.
const LO: u32 = 1_000;
const HI: u32 = 1_999;

fn range(lo: u32, hi: u32) -> UidRange {
    UidRange::new(lo, hi).unwrap()
}

fn run(data: &str) -> SearchTranscript {
    let mut scenario = Scenario::new(data.as_bytes().to_vec());
    scenario.chunk_sizes = vec![4096];
    run_search(TAG, range(LO, HI), &scenario)
}

/// The error of a run as text; `"accepted"` when the answer was taken (the caller's assertion then fails).
fn text(t: SearchTranscript) -> String {
    match t.result {
        Err(error) => format!("{error:?}"),
        Ok(_) => "accepted".to_owned(),
    }
}

const RESPONSE: &str = "Protocol(\"SEARCH response\")";

#[test]
fn every_violation_of_the_grammar_or_the_window_is_a_search_response_error() {
    for bad in [
        // Order and duplicates, inside a line and across lines.
        "* SEARCH 1500 1400\r\n",
        "* SEARCH 1500 1500\r\n",
        "* SEARCH 1400 1500 1500 1600\r\n",
        "* SEARCH 1500\r\n* SEARCH 1500\r\n",
        "* SEARCH 1500\r\n* SEARCH 1400\r\n",
        // Outside the window.
        "* SEARCH 999\r\n",
        "* SEARCH 2000\r\n",
        "* SEARCH 1500 2000\r\n",
        "* SEARCH 1\r\n",
        "* SEARCH 4294967295\r\n",
        // Number grammar.
        "* SEARCH 01500\r\n",
        "* SEARCH 0\r\n",
        "* SEARCH 00000001500\r\n",
        "* SEARCH 12345678901\r\n",
        "* SEARCH 99999999999999999999\r\n",
        "* SEARCH 4294967296\r\n",
        "* SEARCH +1500\r\n",
        "* SEARCH -1500\r\n",
        "* SEARCH 1500a\r\n",
        "* SEARCH 0x5dc\r\n",
        "* SEARCH 1.5\r\n",
        "* SEARCH 1500,1600\r\n",
        "* SEARCH 1500:1600\r\n",
        "* SEARCH 1500-1600\r\n",
        "* SEARCH *\r\n",
        "* SEARCH NIL\r\n",
        "* SEARCH \"1500\"\r\n",
        "* SEARCH (1500)\r\n",
        // Separators.
        "* SEARCH  1500\r\n",
        "* SEARCH 1500  1600\r\n",
        "* SEARCH 1500\t1600\r\n",
        "* SEARCH 1500 1600  \r\n",
        "* SEARCH\t1500\r\n",
        // Suffix.
        "* SEARCH 1500 (MODSEQ 9007199254740992)\r\n",
        "* SEARCH 1500 (MODSEQ 18446744073709551616)\r\n",
        "* SEARCH 1500 (MODSEQ)\r\n",
        "* SEARCH 1500 (MODSEQ x)\r\n",
        "* SEARCH 1500 (MODSEQ 5) 1600\r\n",
        "* SEARCH 1500 (MODSEQ 5) \r\n",
        "* SEARCH 1500 (MODSEQ 5)x\r\n",
        "* SEARCH 1500 (FLAGS 5)\r\n",
        "* SEARCH 1500 (MODSEQ 5\r\n",
        "* SEARCH 1500 (MODSEQ 5) (MODSEQ 6)\r\n",
        // Another keyword spelling, or an ESEARCH the server chose to answer with: not a result we can read.
        "* ESEARCH (TAG \"A0013\") UID ALL 1500\r\n",
        "* SEARCHED 1500\r\n",
        "* SEARCH1500\r\n",
        // Line end.
        "* SEARCH 1500\n",
        "* SEARCH 1500\r\r\n",
        // A literal: the announcement and its bytes are not numbers.
        "* SEARCH 1500 {3}\r\n1 2\r\n",
        "* SEARCH {3}\r\n1500\r\n",
        "* SEARCH 1500 {0}\r\n\r\n",
    ] {
        let t = run(&format!("{bad}{TAG} OK Success\r\n"));
        assert_eq!(text(t), RESPONSE, "{bad:?}");
    }
}

#[test]
fn more_than_four_lines_is_an_error_even_when_every_line_is_valid() {
    let mut data = String::new();
    for uid in [1100, 1200, 1300, 1400] {
        data.push_str(&format!("* SEARCH {uid}\r\n"));
    }
    let four = run(&format!("{data}{TAG} OK Success\r\n"));
    assert_eq!(four.result.as_ref().unwrap().lines, 4);
    assert_eq!(four.uids, [1100, 1200, 1300, 1400]);
    data.push_str("* SEARCH 1500\r\n");
    assert_eq!(text(run(&format!("{data}{TAG} OK Success\r\n"))), RESPONSE);
    // Empty lines count too.
    let empties = "* SEARCH\r\n".repeat(5);
    assert_eq!(
        text(run(&format!("{empties}{TAG} OK Success\r\n"))),
        RESPONSE
    );
}

#[test]
fn more_numbers_than_the_width_cannot_exist_in_an_ascending_in_window_list() {
    // A window of 3 UIDs: four numbers must break the window or the order rule.
    let mut scenario =
        Scenario::new(format!("* SEARCH 5 6 7 8\r\n{TAG} OK Success\r\n").into_bytes());
    scenario.chunk_sizes = vec![4096];
    let t = run_search(TAG, range(5, 7), &scenario);
    assert_eq!(text(t), RESPONSE);
    // The same width exactly is fine.
    let mut scenario =
        Scenario::new(format!("* SEARCH 5 6 7\r\n{TAG} OK Success\r\n").into_bytes());
    scenario.chunk_sizes = vec![4096];
    assert_eq!(run_search(TAG, range(5, 7), &scenario).uids, [5, 6, 7]);
}

#[test]
fn an_empty_or_truncated_list_is_a_valid_answer_and_the_engine_decides_what_it_means() {
    // The reader cannot know the list is short: an empty `* SEARCH` is exact. The totals check of the engine
    // (spec 05 D10) is what stops a truncated list from deleting anything.
    let t = run(&format!("* SEARCH\r\n{TAG} OK Success\r\n"));
    assert!(t.uids.is_empty());
    assert!(t.result.is_ok());
}

#[test]
fn unsolicited_responses_between_the_lines_are_skipped_not_numbers() {
    let data = format!(
        "* 12 EXISTS\r\n* 3 EXPUNGE\r\n* 9 FETCH (UID 1500 FLAGS (\\Seen) MODSEQ (7))\r\n* SEARCH 1100\r\n* 1 RECENT\r\n* SEARCH 1200\r\n* 9 FETCH (UID 1 FLAGS ())\r\n{TAG} OK Success\r\n"
    );
    let t = run(&data);
    assert_eq!(t.uids, [1100, 1200]);
    assert_eq!(t.result.unwrap().lines, 2);
}

#[test]
fn status_lines_map_to_typed_errors() {
    for (line, expected) in [
        (
            "A0013 NO [THROTTLED] Account exceeded command or bandwidth limits.\r\n",
            "Throttled",
        ),
        ("A0013 NO [UNAVAILABLE] x\r\n", "Throttled"),
        ("A0013 NO [OVERQUOTA] x\r\n", "Throttled"),
        ("A0013 NO [AUTHENTICATIONFAILED] x\r\n", "AuthRejected"),
        ("A0013 NO [CANNOT] x\r\n", "Protocol(\"SEARCH refused\")"),
        (
            "A0013 NO nothing special\r\n",
            "Protocol(\"SEARCH refused\")",
        ),
        (
            "A0013 BAD Could not parse command\r\n",
            "Protocol(\"SEARCH refused\")",
        ),
        ("* BYE Too many simultaneous connections.\r\n", "ServerBye"),
        (
            "+ send more\r\n",
            "Protocol(\"unexpected continuation request\")",
        ),
    ] {
        assert_eq!(text(run(line)), expected, "{line}");
        // Whatever came before is discarded by the caller: the error comes first.
        let t = run(&format!("* SEARCH 1100\r\n{line}"));
        assert_eq!(text(t), expected, "{line}");
    }
}

#[test]
fn bye_in_the_middle_of_a_command_and_a_stale_tag() {
    let t = run(&format!(
        "* SEARCH 1100\r\n* BYE going away\r\n{TAG} OK x\r\n"
    ));
    assert_eq!(text(t), "ServerBye");
    // The tagged line of another command does not complete this one: the stream ends first.
    let t = run("* SEARCH 1100\r\nA0001 OK earlier\r\n");
    assert!(
        matches!(t.result, Err(ImapError::Network(_))),
        "{:?}",
        t.result
    );
}

#[test]
fn a_search_error_text_never_holds_a_byte_of_the_peer() {
    let sentinel = "SENTINEL_PEER_TEXT_7f3a";
    for line in [
        format!("* SEARCH {sentinel}\r\n"),
        format!("A0013 NO [CANNOT] {sentinel}\r\n"),
        format!("A0013 BAD {sentinel}\r\n"),
        format!("* BYE {sentinel}\r\n"),
        format!("+ {sentinel}\r\n"),
    ] {
        let t = run(&line);
        let error = t.result.unwrap_err();
        assert!(!format!("{error:?}").contains(sentinel), "{line}");
        assert!(!error.to_string().contains(sentinel), "{line}");
    }
}

#[test]
fn an_endless_line_and_a_giant_literal_are_too_large_with_bounded_memory() {
    let limits = Limits {
        max_line: 2_000,
        max_literal: 5_000,
        max_response: 8_000,
        max_mailboxes: 10,
    };
    let bounded = |data: Vec<u8>| {
        let mut s = Scenario::new(data);
        s.limits = limits;
        s.end = End::Stall;
        s.idle = Duration::from_millis(200);
        run_search(TAG, range(LO, HI), &s)
    };
    let endless = bounded([b"* SEARCH ".as_slice(), &vec![b'1'; 50_000]].concat());
    assert!(matches!(
        endless.result,
        Err(ImapError::TooLarge("response line"))
    ));
    assert!(endless.peak_buffer <= limits.max_response + 64 * 1024);
    // A line of spaces and numbers that is only a little too long.
    let mut long = String::from("* SEARCH");
    for _ in 0..400 {
        long.push_str(" 1500");
    }
    let t = bounded(long.into_bytes());
    assert!(matches!(
        t.result,
        Err(ImapError::TooLarge("response line"))
    ));
    let giant = bounded(b"* SEARCH 1500 {2147483648}\r\n".to_vec());
    assert!(matches!(giant.result, Err(ImapError::TooLarge("literal"))));
    assert!(giant.peak_buffer <= limits.max_response + 64 * 1024);
}

#[test]
fn a_flood_stops_at_the_command_cap() {
    let mut s = Scenario::new("* 7 EXISTS\r\n".repeat(200).into_bytes());
    s.end = End::Stall;
    s.chunk_sizes = vec![100];
    s.max_command_bytes = 1_000;
    let t = run_search(TAG, range(LO, HI), &s);
    assert!(
        matches!(t.result, Err(ImapError::TooLarge("fetch command"))),
        "{:?}",
        t.result
    );
}

#[test]
fn a_cut_answer_and_a_silent_server_fail_with_typed_errors() {
    let full = format!("* SEARCH 1100 1200 1300\r\n{TAG} OK Success\r\n");
    for cut in [5, 12, 20, full.len() - 3] {
        let t = run(&full[..cut]);
        assert!(
            matches!(t.result, Err(ImapError::Network(_))),
            "cut {cut}: {:?}",
            t.result
        );
    }
    let mut s = Scenario::new(full.as_bytes()[..12].to_vec());
    s.end = End::Stall;
    s.idle = Duration::from_millis(100);
    let t = run_search(TAG, range(LO, HI), &s);
    assert!(
        matches!(t.result, Err(ImapError::Timeout { .. })),
        "{:?}",
        t.result
    );
}

#[test]
fn a_slow_drip_of_valid_numbers_hits_the_total_deadline() {
    // The idle timeout never fires while bytes keep coming; the total one does.
    let mut s = Scenario::new(format!("* SEARCH 1100 1200\r\n{TAG} OK Success\r\n").into_bytes());
    s.end = End::Stall;
    s.chunk_sizes = vec![1];
    s.total = Duration::from_millis(1);
    s.idle = Duration::from_millis(500);
    let data_len = "* SEARCH 1100 1200\r\n".len();
    // Cut the transcript short so that the answer can never complete.
    s.data = std::sync::Arc::from(&s.data[..data_len]);
    let t = run_search(TAG, range(LO, HI), &s);
    assert!(
        matches!(t.result, Err(ImapError::Timeout { .. })),
        "{:?}",
        t.result
    );
}
