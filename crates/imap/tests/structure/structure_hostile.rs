//! A hostile server against the structure reader (spec 06 invariants I26 and D17, sections 6.4 and 13): every
//! poison arrives as bytes. A structure that breaks a bound or the grammar is delivered as `Unreadable` with the
//! right reason and the next response is still read; a response the framer refuses ends the command with
//! `TooLarge`; memory stays under the response bound and the scratch never grows.

use whosmailing_imap::fetch_harness::{
    OwnedStructure, Scenario, StructureTranscript, run_structure,
};
use whosmailing_imap::{
    ImapError, LeafPart, MAX_STRUCTURE_BYTES, MAX_STRUCTURE_DEPTH, MAX_STRUCTURE_PARTS, UidRange,
    UnreadableReason,
};

const TAG: &str = "A0011";
/// What the reader may hold at most: the default response bound and the room read ahead of it.
const MEMORY_BOUND: usize = 1024 * 1024 + 256 * 1024 + 64 * 1024;
/// The leaf capacity of the scratch, reserved once.
const SCRATCH_CAP: usize = MAX_STRUCTURE_PARTS;

const GOOD: &str =
    "(\"TEXT\" \"PLAIN\" (\"CHARSET\" \"UTF-8\") NIL NIL \"7BIT\" 120 4 NIL NIL NIL NIL)";

fn range() -> UidRange {
    UidRange::new(1, 100_000).unwrap()
}

fn good(uid: u32) -> Vec<u8> {
    format!("* 1 FETCH (UID {uid} BODYSTRUCTURE {GOOD})\r\n").into_bytes()
}

/// A good response, the poisoned bytes, a good response, the tagged `OK`.
fn sandwich(poison: &[u8]) -> Vec<u8> {
    let mut data = b"* 9 EXISTS\r\n".to_vec();
    data.extend(good(10));
    data.extend_from_slice(poison);
    data.extend(good(30));
    data.extend_from_slice(format!("{TAG} OK Success\r\n").as_bytes());
    data
}

fn run_bytes(data: Vec<u8>, chunk: usize) -> StructureTranscript {
    let mut scenario = Scenario::new(data);
    scenario.chunk_sizes = vec![chunk];
    run_structure(TAG, range(), &scenario)
}

fn assert_bounded(t: &StructureTranscript) {
    assert!(
        t.peak_buffer <= MEMORY_BOUND,
        "the reader held {} bytes",
        t.peak_buffer
    );
    assert!(
        t.scratch_capacity <= SCRATCH_CAP,
        "the scratch grew to {}",
        t.scratch_capacity
    );
}

fn poison_line(uid: u32, value: &str, tail: &str) -> Vec<u8> {
    format!("* 2 FETCH (UID {uid} BODYSTRUCTURE {value}{tail})\r\n").into_bytes()
}

/// The structure of every delivered message: `Ok(leaf count)` or the reason.
fn outcomes(t: &StructureTranscript) -> Vec<(u32, Result<usize, UnreadableReason>)> {
    t.messages
        .iter()
        .map(|m| {
            (
                m.uid,
                match &m.structure {
                    OwnedStructure::Parsed(p) => Ok(p.len()),
                    OwnedStructure::Unreadable(r) => Err(*r),
                },
            )
        })
        .collect()
}

/// Runs a poisoned response in the sandwich, in several chunkings, and returns the result of the 4 KiB run.
fn poisoned(poison: &[u8]) -> StructureTranscript {
    let reference = run_bytes(sandwich(poison), 4096);
    for chunk in [1, 7, 1000, 1 << 20] {
        let t = run_bytes(sandwich(poison), chunk);
        assert_eq!(outcomes(&t), outcomes(&reference), "chunk {chunk}");
        assert_eq!(
            format!("{:?}", t.result),
            format!("{:?}", reference.result),
            "chunk {chunk}"
        );
    }
    assert_bounded(&reference);
    reference
}

/// The poisoned message is delivered as `Unreadable(reason)` between its two good neighbours.
fn assert_unreadable(poison: &[u8], reason: UnreadableReason) {
    let t = poisoned(poison);
    assert_eq!(
        outcomes(&t),
        [(10, Ok(1)), (20, Err(reason)), (30, Ok(1))],
        "{:.60}",
        String::from_utf8_lossy(poison)
    );
    let summary = t.result.unwrap();
    assert_eq!((summary.accepted, summary.skipped), (3, 0));
}

/// The poisoned response is skipped and counted; the neighbours are delivered.
fn assert_skipped(poison: &[u8]) {
    let t = poisoned(poison);
    assert_eq!(
        outcomes(&t),
        [(10, Ok(1)), (30, Ok(1))],
        "{:.60}",
        String::from_utf8_lossy(poison)
    );
    let summary = t.result.unwrap();
    assert_eq!((summary.accepted, summary.skipped), (2, 1));
}

#[test]
fn garbage_is_unreadable_grammar() {
    for value in [
        "@@@@",
        "x",
        "()",
        "(((",
        ")",
        "(\"TEXT\")",
        "(\"TEXT\" \"PLAIN\")",
        "(\"TEXT\" \"PLAIN\" 5 NIL NIL \"7BIT\" 1 1)",
        "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" x 1)",
        "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" -1 1)",
        "(NIL \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1)",
        "(\"\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1)",
        "(\"TE XT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1)",
        "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1 (\"a\"\"b\"))",
        "(\"TEXT\" \"PLAIN\"  NIL NIL NIL \"7BIT\" 1 1)",
        "NILL",
        "NIL5",
        "{3}\r\nabc",
    ] {
        assert_unreadable(&poison_line(20, value, ""), UnreadableReason::Grammar);
    }
}

#[test]
fn nil_is_unreadable_nil() {
    assert_unreadable(&poison_line(20, "NIL", ""), UnreadableReason::Nil);
    assert_unreadable(
        &poison_line(20, "nil", " MODSEQ (4)"),
        UnreadableReason::Nil,
    );
}

#[test]
fn a_depth_bomb_is_too_deep_at_sixteen_levels() {
    for n in [17, 40, 10_000] {
        let value = "(".repeat(n);
        assert_unreadable(&poison_line(20, &value, ""), UnreadableReason::TooDeep);
    }
    // Sixteen levels of multipart around a leaf are still fine, seventeen are not.
    let nested = |levels: usize| {
        let mut s = GOOD.to_owned();
        for _ in 0..levels - 1 {
            s = format!("({s} \"MIXED\")");
        }
        s
    };
    let t = run_bytes(
        [
            good(1),
            poison_line(2, &nested(usize::from(MAX_STRUCTURE_DEPTH)), ""),
            poison_line(3, &nested(usize::from(MAX_STRUCTURE_DEPTH) + 1), ""),
            b"A0011 OK done\r\n".to_vec(),
        ]
        .concat(),
        4096,
    );
    assert_eq!(
        outcomes(&t),
        [(1, Ok(1)), (2, Ok(1)), (3, Err(UnreadableReason::TooDeep))]
    );
    // The same depth through `message/rfc822` wrappers.
    let wrapped = {
        let mut s = GOOD.to_owned();
        for _ in 0..usize::from(MAX_STRUCTURE_DEPTH) {
            s = format!("(\"MESSAGE\" \"RFC822\" NIL NIL NIL \"7BIT\" 1 NIL {s} 1)");
        }
        s
    };
    assert_unreadable(&poison_line(20, &wrapped, ""), UnreadableReason::TooDeep);
}

#[test]
fn too_many_parts_is_caught_at_the_cap() {
    let leaf = "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1)";
    let value = format!("({} \"MIXED\")", leaf.repeat(2_000));
    assert_unreadable(&poison_line(20, &value, ""), UnreadableReason::TooManyParts);
    // 1,023 leaves and the multipart that holds them make 1,024 nodes: readable.
    let value = format!("({} \"MIXED\")", leaf.repeat(MAX_STRUCTURE_PARTS - 1));
    let t = poisoned(&poison_line(20, &value, ""));
    assert_eq!(
        outcomes(&t)[1],
        (20, Ok(MAX_STRUCTURE_PARTS - 1)),
        "the cap is inclusive"
    );
    // A multipart of multiparts counts every node, not only the leaves.
    let value = format!(
        "({} \"MIXED\")",
        format!("({leaf} \"MIXED\")").repeat(MAX_STRUCTURE_PARTS / 2)
    );
    assert_unreadable(&poison_line(20, &value, ""), UnreadableReason::TooManyParts);
}

#[test]
fn a_hundred_thousand_parts_exceed_the_framer_before_the_parser() {
    // 100,000 leaves cannot fit a 256 KiB line: the command fails TooLarge (the engine bisects it, D21).
    let leaf = "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1)";
    let value = format!("({} \"MIXED\")", leaf.repeat(100_000));
    let t = run_bytes(sandwich(&poison_line(20, &value, "")), 4096);
    assert!(
        matches!(t.result, Err(ImapError::TooLarge("response line"))),
        "{:?}",
        t.result
    );
    assert_eq!(outcomes(&t), [(10, Ok(1))]);
    assert_bounded(&t);
}

#[test]
fn a_long_value_is_too_long_and_a_long_name_is_ignored() {
    // A media type over its bounds.
    let long = "a".repeat(10_000);
    for leaf in [
        format!("(\"{long}\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1)"),
        format!("(\"TEXT\" \"{long}\" NIL NIL NIL \"7BIT\" 1 1)"),
        format!(
            "(\"{}\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1)",
            "t".repeat(33)
        ),
        format!("(\"TEXT\" \"{}\" NIL NIL NIL \"7BIT\" 1 1)", "s".repeat(64)),
    ] {
        assert_unreadable(&poison_line(20, &leaf, ""), UnreadableReason::TooLong);
    }
    // 32 and 63 are the exact bounds.
    let ok = format!(
        "(\"{}\" \"{}\" NIL NIL NIL \"7BIT\" 1 1)",
        "t".repeat(32),
        "s".repeat(63)
    );
    let t = poisoned(&poison_line(20, &ok, ""));
    assert_eq!(outcomes(&t)[1], (20, Ok(1)));
    // A multipart subtype over 63 bytes.
    let subtype = format!("({GOOD} \"{}\")", "x".repeat(64));
    assert_unreadable(&poison_line(20, &subtype, ""), UnreadableReason::TooLong);
    // Other strings that are interpreted are ignored, not fatal: a long encoding, disposition, parameter name.
    let leaf = format!(
        "(\"APPLICATION\" \"PDF\" (\"{n}\" \"v\" \"NAME\" \"a.pdf\") NIL NIL \"{n}\" 5 NIL (\"{n}\" (\"FILENAME\" \"b.zip\")) NIL NIL)",
        n = "n".repeat(500)
    );
    let t = poisoned(&poison_line(20, &leaf, ""));
    let m = &t.messages[1];
    let OwnedStructure::Parsed(p) = &m.structure else {
        panic!("{:?}", m.structure)
    };
    assert_eq!(p[0].ext.as_str(), "zip");
    assert_eq!(p[0].encoding, whosmailing_imap::TransferEncoding::Unknown);
    assert_eq!(p[0].disposition, whosmailing_imap::Disposition::Other);
}

#[test]
fn a_structure_over_128_kib_outside_literals_is_too_long() {
    // Many parameters of one list: 32 are read, the rest consumed; the bytes still count.
    let pairs = "\"K\" \"V\" ".repeat(20_000);
    let leaf = format!("(\"TEXT\" \"PLAIN\" ({pairs}\"A\" \"B\") NIL NIL \"7BIT\" 1 1)");
    assert!(leaf.len() > MAX_STRUCTURE_BYTES);
    assert!(leaf.len() < 256 * 1024);
    assert_unreadable(&poison_line(20, &leaf, ""), UnreadableReason::TooLong);
    // The same bytes inside one literal do not count against the structure bound.
    let blob = "x".repeat(200_000);
    let leaf = format!(
        "(\"TEXT\" \"PLAIN\" (\"NAME\" {{{}}}\r\n{blob}) NIL NIL \"7BIT\" 1 1)",
        blob.len()
    );
    let t = poisoned(&poison_line(20, &leaf, ""));
    assert_eq!(outcomes(&t)[1], (20, Ok(1)));
    let OwnedStructure::Parsed(p) = &t.messages[1].structure else {
        panic!()
    };
    // The name is over 1 KiB: present, ignored, no extension.
    assert!(p[0].has_filename);
    assert_eq!(p[0].ext.as_str(), "");
}

#[test]
fn extension_data_and_parameters_are_capped() {
    // 10,000 unknown extension items: past 32 the part is too long.
    let items = " NIL".repeat(10_000);
    let leaf = format!("(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1 NIL NIL NIL NIL{items})");
    assert_unreadable(&poison_line(20, &leaf, ""), UnreadableReason::TooLong);
    let multi = format!("({GOOD} \"MIXED\" NIL NIL NIL{items})");
    assert_unreadable(&poison_line(20, &multi, ""), UnreadableReason::TooLong);
    // 40 parameter pairs, the name on the 33rd: ignored, and the part is still readable.
    let pairs: String = (0..32).map(|i| format!("\"K{i}\" \"v\" ")).collect();
    let leaf = format!(
        "(\"APPLICATION\" \"PDF\" ({pairs}\"NAME\" \"late.pdf\") NIL NIL \"BASE64\" 5 NIL NIL NIL NIL)"
    );
    let t = poisoned(&poison_line(20, &leaf, ""));
    let OwnedStructure::Parsed(p) = &t.messages[1].structure else {
        panic!()
    };
    assert!(!p[0].has_filename, "the 33rd pair is ignored");
    // The 32nd is read.
    let pairs: String = (0..31).map(|i| format!("\"K{i}\" \"v\" ")).collect();
    let leaf = format!(
        "(\"APPLICATION\" \"PDF\" ({pairs}\"NAME\" \"last.pdf\") NIL NIL \"BASE64\" 5 NIL NIL NIL NIL)"
    );
    let t = poisoned(&poison_line(20, &leaf, ""));
    let OwnedStructure::Parsed(p) = &t.messages[1].structure else {
        panic!()
    };
    assert!(p[0].has_filename);
    assert_eq!(p[0].ext.as_str(), "pdf");
}

#[test]
fn a_huge_number_saturates_and_one_over_twenty_digits_is_grammar() {
    // 20 digits: the token is read and saturated (`Cursor::number` allows 20 digits, spec 6.4).
    let leaf = |octets: &str| {
        format!("(\"APPLICATION\" \"ZIP\" NIL NIL NIL \"BASE64\" {octets} NIL NIL NIL NIL)")
    };
    let t = poisoned(&poison_line(20, &leaf("99999999999999999999"), ""));
    let OwnedStructure::Parsed(p) = &t.messages[1].structure else {
        panic!("{:?}", t.messages[1].structure)
    };
    assert_eq!(p[0].octets, u32::MAX);
    assert_unreadable(
        &poison_line(20, &leaf("999999999999999999999"), ""),
        UnreadableReason::Grammar,
    );
    // The line count is a number too.
    let lines = "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 123456789012345678901234)";
    assert_unreadable(&poison_line(20, lines, ""), UnreadableReason::Grammar);
}

#[test]
fn an_unbalanced_list_is_grammar() {
    for value in [
        "((\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1)",
        "((\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1) \"MIXED\"",
        "(\"TEXT\" \"PLAIN\" (\"A\" \"B\" NIL NIL \"7BIT\" 1 1)",
        "(\"TEXT\" \"PLAIN\" (\"A\") NIL NIL \"7BIT\" 1 1)",
        "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1 (()",
    ] {
        let t = run_bytes(sandwich(&poison_line(20, value, "")), 4096);
        // The UID is known and the framer cut the response: delivered unreadable, never skipped.
        let o = outcomes(&t);
        assert_eq!(
            o,
            [
                (10, Ok(1)),
                (20, Err(UnreadableReason::Grammar)),
                (30, Ok(1))
            ],
            "{value}"
        );
        assert_bounded(&t);
    }
}

#[test]
fn an_unbalanced_structure_before_its_uid_is_skipped() {
    // The verdict needs the UID: with the structure first and the UID after it, nothing says which row it is.
    let broken =
        "* 2 FETCH (BODYSTRUCTURE (\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1 UID 20)\r\n";
    for chunk in [1, 4096] {
        let t = run_bytes(sandwich(broken.as_bytes()), chunk);
        assert_eq!(outcomes(&t), [(10, Ok(1)), (30, Ok(1))], "chunk {chunk}");
        assert_bounded(&t);
    }
}

#[test]
fn a_literal_that_does_not_fit_or_is_cut_never_hangs() {
    // A literal longer than what follows swallows the next lines; the stream then ends: a closed connection,
    // never a hang, never a message built from the swallowed text.
    let mut data = b"* 1 FETCH (UID 20 BODYSTRUCTURE (\"TEXT\" {500}\r\nPLAIN)\r\n".to_vec();
    data.extend(good(30));
    let t = run_bytes(data, 4096);
    assert!(
        matches!(t.result, Err(ImapError::Network(_))),
        "{:?}",
        t.result
    );
    assert!(t.messages.is_empty());
    // A literal inside the response but not at the place the grammar wants one.
    assert_unreadable(
        &poison_line(
            20,
            "(\"TEXT\" \"PLAIN\" {3}\r\nabc NIL NIL \"7BIT\" 1 1)",
            "",
        ),
        UnreadableReason::Grammar,
    );
}

#[test]
fn a_one_mebibyte_name_literal_is_readable_and_one_more_byte_is_not_read() {
    let blob = "n".repeat(1024 * 1024);
    let leaf = format!(
        "(\"APPLICATION\" \"PDF\" NIL NIL NIL \"BASE64\" 5 NIL (\"ATTACHMENT\" (\"FILENAME\" {{{}}}\r\n{blob})) NIL NIL)",
        blob.len()
    );
    let t = poisoned(&poison_line(20, &leaf, ""));
    let OwnedStructure::Parsed(p) = &t.messages[1].structure else {
        panic!("{:?}", t.messages[1].structure)
    };
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].disposition, whosmailing_imap::Disposition::Attachment);
    assert!(p[0].has_filename);
    assert_eq!(p[0].ext.as_str(), "");
    // A literal past the framer's cap fails at its announcement.
    let leaf = format!("(\"TEXT\" \"PLAIN\" (\"NAME\" {{{}}}\r\n", 1024 * 1024 + 1);
    let t = run_bytes(
        sandwich(format!("* 2 FETCH (UID 20 BODYSTRUCTURE {leaf}").as_bytes()),
        4096,
    );
    assert!(
        matches!(t.result, Err(ImapError::TooLarge("literal"))),
        "{:?}",
        t.result
    );
    assert_bounded(&t);
}

#[test]
fn oversize_lines_and_responses_fail_the_command_with_too_large() {
    // A 300 KiB line of parameters, no literal.
    let params = "\"K\" \"V\" ".repeat(40_000);
    let leaf = format!("(\"TEXT\" \"PLAIN\" ({params}\"A\" \"B\") NIL NIL \"7BIT\" 1 1)");
    let t = run_bytes(sandwich(&poison_line(20, &leaf, "")), 4096);
    assert!(
        matches!(t.result, Err(ImapError::TooLarge("response line"))),
        "{:?}",
        t.result
    );
    assert_eq!(outcomes(&t), [(10, Ok(1))]);
    assert_bounded(&t);
    // A chain of literals, each within its cap, past the 1.25 MiB response cap.
    let blob = "z".repeat(700 * 1024);
    let leaf = format!(
        "(\"TEXT\" \"PLAIN\" (\"A\" {{{n}}}\r\n{blob} \"B\" {{{n}}}\r\n{blob}) NIL NIL \"7BIT\" 1 1)",
        n = blob.len()
    );
    let t = run_bytes(sandwich(&poison_line(20, &leaf, "")), 4096);
    assert!(
        matches!(t.result, Err(ImapError::TooLarge("response"))),
        "{:?}",
        t.result
    );
    assert_eq!(outcomes(&t), [(10, Ok(1))]);
    assert_bounded(&t);
}

#[test]
fn a_repeated_item_extra_items_and_uid_problems_are_skipped() {
    let both = format!("* 2 FETCH (UID 20 BODYSTRUCTURE {GOOD} BODYSTRUCTURE {GOOD})\r\n");
    assert_skipped(both.as_bytes());
    let twice = format!("* 2 FETCH (UID 20 UID 21 BODYSTRUCTURE {GOOD})\r\n");
    assert_skipped(twice.as_bytes());
    let extra: String = (0..9).map(|i| format!(" X{i} {i}")).collect();
    let many = format!("* 2 FETCH (UID 20 BODYSTRUCTURE {GOOD}{extra})\r\n");
    assert_skipped(many.as_bytes());
    // No UID, a zero UID, one past `u32`, a UID outside the window, a duplicate, a descending UID.
    for uid_part in [
        "",
        "UID 0 ",
        "UID 4294967296 ",
        "UID 2000000 ",
        "UID 10 ",
        "UID 5 ",
    ] {
        let line = format!("* 2 FETCH ({uid_part}BODYSTRUCTURE {GOOD})\r\n");
        assert_skipped(line.as_bytes());
    }
    // A structure that fails before the UID is known cannot be attributed to a message.
    let late = "* 2 FETCH (BODYSTRUCTURE NIL UID 20)\r\n";
    assert_skipped(late.as_bytes());
    let late = "* 2 FETCH (BODYSTRUCTURE (((( UID 20)\r\n";
    assert_skipped(late.as_bytes());
    // A trailing item after the structure still gets its checks.
    let bad_tail = format!("* 2 FETCH (UID 20 BODYSTRUCTURE {GOOD} X ((((((((((1)))))))))))\r\n");
    assert_skipped(bad_tail.as_bytes());
    let junk = format!("* 2 FETCH (UID 20 BODYSTRUCTURE {GOOD}) junk\r\n");
    assert_skipped(junk.as_bytes());
}

#[test]
fn control_bytes_in_strings_are_grammar() {
    for byte in [0x00_u8, 0x01, 0x0A, 0x1F, 0x7F] {
        let mut poison = b"* 2 FETCH (UID 20 BODYSTRUCTURE (\"TEXT\" \"PLA".to_vec();
        poison.push(byte);
        poison.extend_from_slice(b"IN\" NIL NIL NIL \"7BIT\" 1 1))\r\n");
        // A bare LF ends the line for the framer: the rest is then another (junk) response.
        let t = run_bytes(sandwich(&poison), 4096);
        let o = outcomes(&t);
        assert!(
            o.first() == Some(&(10, Ok(1)))
                && !o
                    .iter()
                    .any(|(uid, _)| *uid == 20 && o.contains(&(20, Ok(1)))),
            "byte {byte:#x}: {o:?}"
        );
        assert_bounded(&t);
    }
}

#[test]
fn a_flood_of_hostile_responses_is_linear_and_bounded() {
    let mut data = b"* 1 EXISTS\r\n".to_vec();
    let deep = "(".repeat(5_000);
    for uid in 1..=2_000_u32 {
        data.extend(poison_line(uid, &deep, ""));
    }
    data.extend_from_slice(format!("{TAG} OK Success\r\n").as_bytes());
    let t = run_bytes(data, 4096);
    let s = t.result.as_ref().unwrap();
    assert_eq!((s.accepted, s.skipped), (2_000, 0));
    assert!(
        t.messages
            .iter()
            .all(|m| m.structure == OwnedStructure::Unreadable(UnreadableReason::TooDeep))
    );
    assert_bounded(&t);
}

#[test]
fn nothing_the_peer_sent_reaches_an_error() {
    // A tagged `NO` with text, a `BAD` with a sentinel: the error is an enum with static text.
    for line in [
        "A0011 NO [CANNOT] SENTINEL_TEXT_FROM_THE_PEER\r\n",
        "A0011 BAD SENTINEL_TEXT_FROM_THE_PEER\r\n",
    ] {
        let t = run_bytes(line.as_bytes().to_vec(), 4096);
        let error = t.result.unwrap_err();
        assert!(!format!("{error:?}").contains("SENTINEL"));
        assert!(!error.to_string().contains("SENTINEL"));
    }
}

#[test]
fn leaf_part_is_small_enough_for_a_reusable_scratch() {
    // 1,024 leaves of the scratch: about 128 KiB, not megabytes.
    assert!(std::mem::size_of::<LeafPart>() * MAX_STRUCTURE_PARTS <= 160 * 1024);
}
