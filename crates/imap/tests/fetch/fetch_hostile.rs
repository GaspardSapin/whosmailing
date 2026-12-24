//! A hostile server against the FETCH reader (spec 04 sections 5.5 and 16, row `imap`, invariant I11): every
//! response is bounded and ends in a typed error or a counted skip, never a panic, never a wrong message, and the
//! memory the reader holds stays under the response bound plus one read.

use std::sync::Arc;
use std::time::Duration;

use whosmailing_imap::fetch_harness::{End, Scenario, Transcript, run, run_await_completion};
use whosmailing_imap::{ImapError, Limits, UidRange};

const TAG: &str = "A0007";
/// What the reader may hold at most: the default response bound and the room read ahead of it.
const MEMORY_BOUND: usize = 1024 * 1024 + 256 * 1024 + 64 * 1024;

fn range(lo: u32, hi: u32) -> UidRange {
    UidRange::new(lo, hi).unwrap()
}

fn ok_line() -> String {
    format!("{TAG} OK Success\r\n")
}

fn fetch(data: Vec<u8>, lo: u32, hi: u32) -> Transcript {
    run(TAG, range(lo, hi), &Scenario::new(data))
}

fn uids(t: &Transcript) -> Vec<u32> {
    t.messages.iter().map(|m| m.uid).collect()
}

fn assert_bounded(t: &Transcript) {
    assert!(
        t.peak_buffer <= MEMORY_BOUND,
        "the reader held {} bytes",
        t.peak_buffer
    );
}

/// The two items a message needs besides its UID since step 5 (spec 05 section 6.3): `RFC822.SIZE` and the header
/// section (`NIL` counts). A response without them is an unsolicited update, skipped by the header read.
const FULL: &str = "RFC822.SIZE 1 BODY[HEADER.FIELDS (FROM TO DATE)] NIL";

/// `* n FETCH (UID u <rest>)`.
fn message(uid: &str, rest: &str) -> String {
    format!("* 1 FETCH (UID {uid} {rest})\r\n")
}

#[test]
fn uids_outside_the_range_repeated_or_descending_are_skipped_and_counted() {
    let mut data = String::new();
    for uid in [
        "10",
        "10",
        "9",
        "11",
        "4",
        "100",
        "1099511627776",
        "12",
        "0",
    ] {
        data.push_str(&message(uid, &format!("FLAGS () {FULL}")));
    }
    data.push_str(&ok_line());
    let t = fetch(data.into_bytes(), 5, 50);
    assert_eq!(uids(&t), [10, 11, 12]);
    let summary = t.result.as_ref().unwrap();
    assert_eq!((summary.accepted, summary.skipped), (3, 6));
}

#[test]
fn bad_uid_values_skip_the_response() {
    let mut data = String::new();
    for uid in [
        "NIL",
        "\"5\"",
        "(5)",
        "-5",
        "+5",
        "5x",
        "",
        "99999999999999999999999",
        "4294967296",
    ] {
        data.push_str(&message(uid, FULL));
    }
    data.push_str("* 1 FETCH (RFC822.SIZE 1)\r\n");
    data.push_str(&message("7", FULL));
    data.push_str(&ok_line());
    let t = fetch(data.into_bytes(), 1, 100);
    assert_eq!(uids(&t), [7]);
    assert_eq!(t.result.as_ref().unwrap().skipped, 10);
}

#[test]
fn a_twenty_digit_size_saturates_and_longer_numbers_skip() {
    let header = "BODY[HEADER.FIELDS (FROM TO DATE)] NIL";
    let mut data = message("1", &format!("RFC822.SIZE 99999999999999999999 {header}"));
    data.push_str(&message(
        "2",
        &format!("RFC822.SIZE 123456789012345678901 {header}"),
    ));
    data.push_str(&message("3", &format!("RFC822.SIZE 4294967295 {header}")));
    data.push_str(&message("4", &format!("RFC822.SIZE 4294967296 {header}")));
    data.push_str(&ok_line());
    let t = fetch(data.into_bytes(), 1, 100);
    assert_eq!(uids(&t), [1, 3, 4]);
    let sizes: Vec<u32> = t.messages.iter().map(|m| m.size).collect();
    assert_eq!(sizes, [u32::MAX, u32::MAX, u32::MAX]);
    assert_eq!(t.result.as_ref().unwrap().skipped, 1);
}

#[test]
fn five_thousand_labels_keep_sixty_four_and_count_the_rest() {
    let labels: Vec<String> = (0..5000).map(|i| format!("L{i}")).collect();
    let data = format!(
        "{}{}",
        message("1", &format!("{FULL} X-GM-LABELS ({})", labels.join(" "))),
        ok_line()
    );
    let t = fetch(data.into_bytes(), 1, 10);
    assert_eq!(t.messages.len(), 1);
    assert_eq!(t.messages[0].labels.len(), 64);
    assert_eq!(t.messages[0].labels[0], "L0");
    assert_eq!(t.messages[0].labels[63], "L63");
    assert_eq!(t.dropped_labels, 5000 - 64);
    assert_bounded(&t);
}

#[test]
fn a_one_mebibyte_label_is_dropped_not_kept() {
    let big = "x".repeat(1024 * 1024);
    let mut data = format!(
        "* 1 FETCH (UID 1 {FULL} X-GM-LABELS (ok {{{}}}\r\n",
        big.len()
    )
    .into_bytes();
    data.extend_from_slice(big.as_bytes());
    data.extend_from_slice(b" fine))\r\n");
    data.extend_from_slice(ok_line().as_bytes());
    let t = fetch(data, 1, 10);
    assert_eq!(t.messages.len(), 1, "{:?}", t.result);
    assert_eq!(t.messages[0].labels, ["ok", "fine"]);
    assert_eq!(t.dropped_labels, 1);
    assert_bounded(&t);
}

#[test]
fn invalid_modified_utf7_invisible_characters_and_raw_bytes_drop_the_label() {
    let mut data: Vec<u8> = Vec::new();
    data.extend_from_slice(
        format!("* 1 FETCH (UID 1 {FULL} X-GM-LABELS (good &A &AO-x \"&2D0-\" &IC4- \"a\x01b\" ")
            .as_bytes(),
    );
    data.extend_from_slice("\"caf\u{e9}\" ".as_bytes());
    data.extend_from_slice(b"&&&& \"&-\" last))\r\n");
    data.extend_from_slice(ok_line().as_bytes());
    let t = fetch(data, 1, 10);
    // `\x01` inside a quoted string is a control byte: the response is malformed and skipped, not just a label.
    assert!(t.messages.is_empty(), "{:?}", t.messages);
    assert_eq!(t.result.as_ref().unwrap().skipped, 1);

    let mut data: Vec<u8> = Vec::new();
    data.extend_from_slice(
        format!("* 1 FETCH (UID 1 {FULL} X-GM-LABELS (good &A &AO-x \"&2D0-\" &IC4- ").as_bytes(),
    );
    data.extend_from_slice("\"caf\u{e9}\" ".as_bytes());
    data.extend_from_slice(b"&&&& \"&-\" last))\r\n");
    data.extend_from_slice(ok_line().as_bytes());
    let t = fetch(data, 1, 10);
    assert_eq!(t.messages.len(), 1, "{:?}", t.result);
    assert_eq!(t.messages[0].labels, ["good", "&", "last"]);
    // `&A`, `&AO-x`, `"&2D0-"`, `&IC4-` (U+202E), the raw non-ASCII word and `&&&&` are dropped.
    assert_eq!(t.dropped_labels, 6);
}

#[test]
fn a_repeated_item_skips_the_response() {
    let mut data = String::new();
    let header = "BODY[HEADER.FIELDS (FROM TO DATE)] NIL";
    data.push_str(&message(
        "1",
        &format!("RFC822.SIZE 1 RFC822.SIZE 2 {header}"),
    ));
    data.push_str(&message("2", &format!("{FULL} FLAGS () FLAGS (\\Seen)")));
    data.push_str(&message(
        "3",
        &format!("{FULL} X-GM-LABELS () X-GM-LABELS (a)"),
    ));
    data.push_str("* 1 FETCH (UID 4 UID 4)\r\n");
    // `MODSEQ` is a recognized item since step 5: a repeat is malformed like any other.
    data.push_str(&message("5", &format!("{FULL} MODSEQ (1) MODSEQ (2)")));
    // An unknown item may repeat.
    data.push_str(&message("6", &format!("{FULL} X-DUP (1) X-DUP (2)")));
    data.push_str(&ok_line());
    let t = fetch(data.into_bytes(), 1, 10);
    assert_eq!(uids(&t), [6]);
    assert_eq!(t.result.as_ref().unwrap().skipped, 5);
}

#[test]
fn unknown_items_nested_a_hundred_deep_are_skipped_without_recursion_trouble() {
    let deep = format!("{}1{}", "(".repeat(100), ")".repeat(100));
    let endless = "(".repeat(200_000);
    let mut data = String::new();
    data.push_str(&message("1", &format!("{FULL} X-DEEP {deep}")));
    data.push_str(&message("2", &format!("{FULL} X-DEEP {endless}")));
    data.push_str(&message(
        "3",
        &format!("{FULL} X-DEEP (1 (2 (3 (4 (5 (6 (7 (8 9))))))))"),
    ));
    data.push_str(&message(
        "4",
        &format!("{FULL} X-DEEP (1 (2 (3 (4 (5 (6 (7 (8 (9))))))))))"),
    ));
    data.push_str(&ok_line());
    let t = fetch(data.into_bytes(), 1, 10);
    assert_eq!(uids(&t), [3]);
    assert_eq!(t.result.as_ref().unwrap().skipped, 3);
    assert_bounded(&t);
}

#[test]
fn a_literal_that_announces_two_gibibytes_fails_before_its_bytes_arrive() {
    // The peer then goes silent: the error comes from the announcement, not from a timeout.
    let mut scenario = Scenario::new(
        b"* 1 FETCH (UID 1 BODY[HEADER.FIELDS (FROM TO DATE)] {2147483648}\r\n".to_vec(),
    );
    scenario.end = End::Stall;
    scenario.idle = Duration::from_secs(30);
    let t = run(TAG, range(1, 10), &scenario);
    assert!(
        matches!(t.result, Err(ImapError::TooLarge("literal"))),
        "{:?}",
        t.result
    );
    assert_bounded(&t);
    for announcement in [
        "{1048577}",
        "{99999999999999999999}",
        "{18446744073709551616}",
        "{9999999999999999999+}",
    ] {
        let data = format!("* 1 FETCH (UID 1 X {announcement}\r\n").into_bytes();
        let mut scenario = Scenario::new(data);
        scenario.end = End::Stall;
        let t = run(TAG, range(1, 10), &scenario);
        assert!(
            matches!(t.result, Err(ImapError::TooLarge("literal"))),
            "{announcement}: {:?}",
            t.result
        );
    }
    // The limit is inclusive: exactly one mebibyte is accepted.
    let mut data =
        b"* 1 FETCH (UID 1 RFC822.SIZE 1 BODY[HEADER.FIELDS (FROM TO DATE)] {1048576}\r\n".to_vec();
    data.extend(std::iter::repeat_n(b'h', 1024 * 1024));
    data.extend_from_slice(b")\r\n");
    data.extend_from_slice(ok_line().as_bytes());
    let t = fetch(data, 1, 10);
    assert_eq!(t.messages.len(), 1, "{:?}", t.result);
    assert_eq!(t.messages[0].header.len(), 1024 * 1024);
}

#[test]
fn an_endless_line_fails_fast_with_bounded_memory() {
    let data: Arc<[u8]> = Arc::from(vec![b'x'; 16 * 1024 * 1024]);
    let mut scenario = Scenario::shared(data);
    scenario.chunk_sizes = vec![16 * 1024];
    let t = run(TAG, range(1, 10), &scenario);
    assert!(
        matches!(t.result, Err(ImapError::TooLarge("response line"))),
        "{:?}",
        t.result
    );
    assert_bounded(&t);

    // The same inside a response, after valid data.
    let mut data = message("1", &format!("FLAGS () {FULL}")).into_bytes();
    data.extend_from_slice(b"* 2 FETCH (UID 2 X-JUNK ");
    data.extend(std::iter::repeat_n(b'y', 4 * 1024 * 1024));
    let t = fetch(data, 1, 10);
    assert_eq!(uids(&t), [1], "the message before the line stays delivered");
    assert!(
        matches!(t.result, Err(ImapError::TooLarge(_))),
        "{:?}",
        t.result
    );
    assert_bounded(&t);
}

#[test]
fn a_chain_of_literals_is_bounded_as_one_response() {
    // Each literal is allowed, together they pass the 1.25 MiB bound of one response.
    let mut data = Vec::new();
    for _ in 0..4 {
        data.extend_from_slice(b"* 1 FETCH (UID 1 X {400000}\r\n");
        data.extend(std::iter::repeat_n(b'a', 400_000));
    }
    let t = fetch(data, 1, 10);
    assert!(
        matches!(t.result, Err(ImapError::TooLarge("response"))),
        "{:?}",
        t.result
    );
    assert_bounded(&t);
}

#[test]
fn a_response_cut_in_the_middle_of_a_literal_is_a_closed_connection() {
    let mut data = message("1", &format!("FLAGS () {FULL}")).into_bytes();
    data.extend_from_slice(
        b"* 2 FETCH (UID 2 BODY[HEADER.FIELDS (FROM TO DATE)] {100}\r\nFrom: only a part",
    );
    let t = fetch(data, 1, 10);
    assert_eq!(uids(&t), [1]);
    assert!(
        matches!(t.result, Err(ImapError::Network(_))),
        "{:?}",
        t.result
    );
}

#[test]
fn bye_during_the_command_ends_it_and_keeps_what_was_delivered() {
    let mut data = message("1", &format!("FLAGS () {FULL}"));
    data.push_str("* BYE Too many simultaneous connections.\r\n");
    data.push_str(&message("2", &format!("FLAGS () {FULL}")));
    data.push_str(&ok_line());
    let t = fetch(data.into_bytes(), 1, 10);
    assert_eq!(uids(&t), [1]);
    assert!(
        matches!(t.result, Err(ImapError::ServerBye)),
        "{:?}",
        t.result
    );
}

#[test]
fn tagged_refusals_are_typed_and_never_carry_the_server_text() {
    for (line, check) in [
        (
            "NO [THROTTLED] Account exceeded command or bandwidth limits. (Failure)",
            "throttled",
        ),
        ("NO [UNAVAILABLE] Temporary system error", "throttled"),
        ("NO [OVERQUOTA] limit", "throttled"),
        (
            "NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)",
            "auth",
        ),
        ("NO [CANNOT] nope SENTINEL_SECRET", "refused"),
        ("NO SENTINEL_SECRET", "refused"),
        ("BAD SENTINEL_SECRET", "refused"),
        ("BAD [THROTTLED] x", "refused"),
        ("WHAT SENTINEL_SECRET", "refused"),
    ] {
        let t = fetch(format!("{TAG} {line}\r\n").into_bytes(), 1, 10);
        let error = t.result.expect_err(line);
        match check {
            "throttled" => assert!(matches!(error, ImapError::Throttled), "{line}: {error:?}"),
            "auth" => assert!(
                matches!(error, ImapError::AuthRejected),
                "{line}: {error:?}"
            ),
            _ => assert!(
                matches!(error, ImapError::Protocol("FETCH refused")),
                "{line}: {error:?}"
            ),
        }
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains("SENTINEL_SECRET"), "{shown}");
    }
}

#[test]
fn a_continuation_request_or_a_stale_tag_is_not_a_completion() {
    let t = fetch(b"+ send the literal\r\n".to_vec(), 1, 10);
    assert!(
        matches!(t.result, Err(ImapError::Protocol(_))),
        "{:?}",
        t.result
    );
    // A completion of another command (and a longer tag that starts like ours) is skipped.
    let data = format!("A0006 OK older\r\n{TAG}0 OK lookalike\r\n{}", ok_line());
    let t = fetch(data.into_bytes(), 1, 10);
    assert!(t.result.is_ok(), "{:?}", t.result);
}

#[test]
fn a_huge_tagged_text_is_bounded_by_the_line_limit() {
    let data = format!("{TAG} OK {}\r\n", "z".repeat(300 * 1024)).into_bytes();
    let t = fetch(data, 1, 10);
    assert!(
        matches!(t.result, Err(ImapError::TooLarge("response line"))),
        "{:?}",
        t.result
    );
}

#[test]
fn a_flood_of_unsolicited_lines_stops_at_the_command_byte_cap() {
    let line = b"* 5 EXISTS\r\n";
    let data: Arc<[u8]> = Arc::from(line.repeat(100_000));
    let mut scenario = Scenario::shared(data);
    scenario.max_command_bytes = 1024 * 1024;
    scenario.chunk_sizes = vec![8192];
    let t = run(TAG, range(1, 10), &scenario);
    assert!(
        matches!(t.result, Err(ImapError::TooLarge("fetch command"))),
        "{:?}",
        t.result
    );
}

#[test]
fn a_silent_server_and_a_slow_trickle_are_timeouts() {
    let mut scenario = Scenario::new(message("1", &format!("FLAGS () {FULL}")).into_bytes());
    scenario.end = End::Stall;
    scenario.idle = Duration::from_millis(60);
    let t = run(TAG, range(1, 10), &scenario);
    assert_eq!(uids(&t), [1]);
    assert!(
        matches!(t.result, Err(ImapError::Timeout { op: "command" })),
        "{:?}",
        t.result
    );
}

#[test]
fn control_bytes_nul_and_eight_bit_text_never_panic_and_never_enter_a_message() {
    let mut data: Vec<u8> = Vec::new();
    data.extend_from_slice(b"* 1 FETCH (UID 1 FLAGS (\\Seen\x00) X-GM-LABELS (a\x00b))\r\n");
    data.extend_from_slice(b"* 2 FETCH (UID 2 FLAGS (\xff\xfe))\r\n");
    data.extend_from_slice(
        format!("* 3 FETCH (UID 3 {FULL} INTERNALDATE \"\u{20ac}\")\r\n").as_bytes(),
    );
    data.extend_from_slice(
        b"* 4 FETCH (UID 4 RFC822.SIZE 3 BODY[HEADER.FIELDS (FROM TO DATE)] {3}\r\n\x00\xff\n)\r\n",
    );
    data.extend_from_slice(b"* 5 FETCH (UID 5)\n");
    data.extend_from_slice(ok_line().as_bytes());
    let t = fetch(data, 1, 10);
    assert_eq!(uids(&t), [3, 4], "{:?}", t.messages);
    assert_eq!(t.messages[0].internal_date, None);
    assert_eq!(t.messages[1].header, b"\x00\xff\n");
    assert!(t.result.is_ok(), "{:?}", t.result);
}

#[test]
fn a_hundred_thousand_garbage_responses_are_counted_in_constant_memory() {
    let mut data = Vec::new();
    for i in 0..100_000_u32 {
        data.extend_from_slice(format!("* {i} FETCH (UID {} X (", 1_000_000 + i).as_bytes());
        data.extend_from_slice(b"garbage\r\n");
    }
    data.extend_from_slice(ok_line().as_bytes());
    let t = fetch(data, 1, 100_000);
    assert!(t.messages.is_empty());
    let summary = t.result.as_ref().unwrap();
    assert_eq!((summary.accepted, summary.skipped), (0, 100_000));
    assert_bounded(&t);
}

#[test]
fn a_hundred_thousand_valid_messages_hold_one_buffer() {
    let mut data = Vec::new();
    for uid in 1..=100_000_u32 {
        data.extend_from_slice(
            format!("* {uid} FETCH (UID {uid} RFC822.SIZE 600 FLAGS (\\Seen) X-GM-LABELS (\\Inbox) BODY[HEADER.FIELDS (FROM TO DATE)] {{9}}\r\nFrom: a\r\n)\r\n")
                .as_bytes(),
        );
    }
    data.extend_from_slice(ok_line().as_bytes());
    let mut scenario = Scenario::new(data);
    scenario.stop_after = None;
    let t = run(TAG, range(1, 100_000), &scenario);
    assert_eq!(t.messages.len(), 100_000);
    assert_eq!(t.result.as_ref().unwrap().accepted, 100_000);
    assert!(
        t.peak_buffer <= 64 * 1024,
        "small responses never grow the buffer: {}",
        t.peak_buffer
    );
}

#[test]
fn awaiting_a_completion_is_bounded_too() {
    let mut scenario = Scenario::new(vec![b'x'; 8 * 1024 * 1024]);
    scenario.chunk_sizes = vec![32 * 1024];
    let result = run_await_completion(TAG, false, &scenario);
    assert!(
        matches!(result, Err(ImapError::TooLarge("response line"))),
        "{result:?}"
    );
    let mut scenario = Scenario::new(format!("* 3 EXISTS\r\n{}", ok_line()).into_bytes());
    scenario.limits = Limits {
        max_line: 8,
        ..Limits::default()
    };
    let result = run_await_completion(TAG, false, &scenario);
    assert!(
        matches!(result, Err(ImapError::TooLarge("response line"))),
        "{result:?}"
    );
}
