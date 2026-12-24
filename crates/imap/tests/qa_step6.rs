//! QA step 6, `whosmailing-imap` (`make qa-step6`): black-box attacks on the `BODYSTRUCTURE` reader through the
//! public in-memory harness (`whosmailing_imap::fetch_harness::run_structure`), written from
//! `docs/specs/06-attachments.md` sections 6.3, 6.4 and 2 (I26) and not from `fetch/structure.rs`:
//!
//! - shapes Gmail or another server may legally send (case, extension data, item order, `MODSEQ`, lists of
//!   languages, md5), each checked leaf by leaf;
//! - the exact boundaries of every cap of section 6.4 (strings, parameters, items, digits, trailing bytes);
//! - linearity: time on hostile values of 128 KiB against the same bytes cut in 16 responses of 8 KiB, a ratio
//!   between sizes and never an absolute bound (debug and `--release`);
//! - proptest: random byte mutations of valid transcripts never panic, equal the unchunked parse under every
//!   chunking, and keep the scratch and the buffer inside their caps.

use std::time::{Duration, Instant};

use proptest::prelude::*;
use whosmailing_imap::fetch_harness::{
    OwnedStructure, Scenario, StructureTranscript, run_structure,
};
use whosmailing_imap::{
    Disposition, ImapError, LeafPart, MAX_STRUCTURE_BYTES, MAX_STRUCTURE_PARTS, NO_OWNER,
    TransferEncoding, UidRange, UnreadableReason,
};

const TAG: &str = "A0042";

fn range() -> UidRange {
    UidRange::new(1, 100_000).unwrap()
}

fn response(uid: u32, items: &str) -> String {
    format!("* 3 FETCH (UID {uid} {items})\r\n")
}

fn with_structure(uid: u32, value: &str) -> String {
    response(uid, &format!("BODYSTRUCTURE {value}"))
}

fn transcript(responses: &[String]) -> Vec<u8> {
    let mut out = String::from("* 9 EXISTS\r\n");
    for r in responses {
        out.push_str(r);
    }
    out.push_str(&format!("{TAG} OK Success\r\n"));
    out.into_bytes()
}

fn run_chunked(data: Vec<u8>, chunk: usize) -> StructureTranscript {
    let mut scenario = Scenario::new(data);
    scenario.chunk_sizes = vec![chunk];
    run_structure(TAG, range(), &scenario)
}

/// The messages of a transcript, identical under every chunking.
fn read(data: Vec<u8>) -> StructureTranscript {
    let whole = run_chunked(data.clone(), 1 << 20);
    for chunk in [1, 2, 3, 7, 61, 4096] {
        let t = run_chunked(data.clone(), chunk);
        assert_eq!(t.messages, whole.messages, "chunk {chunk}");
        assert_eq!(
            format!("{:?}", t.result),
            format!("{:?}", whole.result),
            "chunk {chunk}"
        );
    }
    whole
}

fn parsed(t: &StructureTranscript, i: usize) -> &[LeafPart] {
    match &t
        .messages
        .get(i)
        .unwrap_or_else(|| panic!("no message {i}: {:?}", t.messages))
        .structure
    {
        OwnedStructure::Parsed(p) => p,
        other => panic!("message {i} not parsed: {other:?}"),
    }
}

fn reason(t: &StructureTranscript, i: usize) -> UnreadableReason {
    match &t
        .messages
        .get(i)
        .unwrap_or_else(|| panic!("no message {i}: {:?}", t.messages))
        .structure
    {
        OwnedStructure::Unreadable(r) => *r,
        other => panic!("message {i} readable: {other:?}"),
    }
}

fn leaf(media: &str, sub: &str, params: &str, enc: &str, octets: &str, ext: &str) -> String {
    format!("(\"{media}\" \"{sub}\" {params} NIL NIL \"{enc}\" {octets} {ext})")
}

// ---------------------------------------------------------------------------------------------------------------
// Legal shapes
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn tokens_in_any_case_items_in_any_order_and_tolerated_items() {
    let pdf = leaf(
        "application",
        "pdf",
        "(\"name\" \"x.pdf\")",
        "base64",
        "1000",
        "NIL (\"attachment\" (\"filename\" \"x.pdf\")) NIL NIL",
    );
    let text = leaf("text", "plain", "NIL", "7bit", "10 1", "NIL NIL NIL NIL");
    let mixed = format!("({text}{pdf} \"mixed\" NIL NIL NIL)");
    let data = transcript(&[
        // BODYSTRUCTURE before UID, a tolerated FLAGS and MODSEQ around it.
        format!("* 1 FETCH (BODYSTRUCTURE {mixed} UID 5)\r\n"),
        format!("* 2 FETCH (FLAGS (\\Seen) UID 6 BODYSTRUCTURE {mixed} MODSEQ (77))\r\n"),
        format!("* 3 FETCH (UID 7 MODSEQ (77) FLAGS () BODYSTRUCTURE {mixed})\r\n"),
        // An unsolicited update has no structure: skipped, not an error.
        "* 4 FETCH (UID 8 FLAGS (\\Seen) MODSEQ (78))\r\n".to_owned(),
        with_structure(9, &mixed),
    ]);
    let t = read(data);
    t.result.as_ref().expect("complete");
    let uids: Vec<u32> = t.messages.iter().map(|m| m.uid).collect();
    assert_eq!(uids, [5, 6, 7, 9]);
    for i in 0..4 {
        let p = parsed(&t, i);
        assert_eq!(p.len(), 2, "message {i}");
        assert_eq!(p[1].media.as_str(), "application/pdf");
        assert_eq!(p[1].disposition, Disposition::Attachment);
        assert_eq!(p[1].ext.as_str(), "pdf");
        assert_eq!(p[1].encoding, TransferEncoding::Base64);
        assert_eq!(p[1].octets, 1000);
    }
    let summary = t.result.as_ref().unwrap();
    assert_eq!(summary.accepted, 4);
    assert_eq!(summary.skipped, 1);
}

#[test]
fn language_lists_location_md5_and_unknown_extension_values_are_skipped() {
    let pdf = leaf(
        "APPLICATION",
        "PDF",
        "NIL",
        "BASE64",
        "42",
        "\"d41d8cd98f00b204e9800998ecf8427e\" (\"ATTACHMENT\" (\"FILENAME\" \"a.pdf\" \"SIZE\" \"31\" \"CREATION-DATE\" \"Wed, 17 Jul 2024 02:44:25 -0700\")) (\"EN\" \"FR\") \"http://x/y\" (\"unknown\" (\"nested\" 1 NIL)) 77",
    );
    let outer = format!(
        "({pdf} \"MIXED\" (\"BOUNDARY\" \"b\" \"X-EXTRA\" NIL) (\"INLINE\" NIL) (\"EN\") \"loc\" 1 (2 (3)))"
    );
    let t = read(transcript(&[with_structure(1, &outer)]));
    let p = parsed(&t, 0);
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].disposition, Disposition::Attachment);
    assert_eq!(p[0].ext.as_str(), "pdf");
}

#[test]
fn a_single_part_with_no_extension_data_and_text_with_a_line_count() {
    let t = read(transcript(&[
        with_structure(1, "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 3 1)"),
        with_structure(2, "(\"IMAGE\" \"GIF\" NIL NIL NIL \"BASE64\" 99)"),
    ]));
    assert_eq!(parsed(&t, 0)[0].octets, 3);
    let g = &parsed(&t, 1)[0];
    assert_eq!(
        (g.media.as_str(), g.octets, g.owner),
        ("image/gif", 99, NO_OWNER)
    );
}

#[test]
fn in_related_is_the_nearest_multipart_inside_the_same_message() {
    let png = leaf(
        "IMAGE",
        "PNG",
        "NIL",
        "BASE64",
        "10",
        "NIL (\"INLINE\" (\"FILENAME\" \"a.png\")) NIL NIL",
    );
    let png_cid = png.replacen("NIL NIL \"BASE64\"", "\"<c@x>\" NIL \"BASE64\"", 1);
    let alt = format!(
        "({} \"ALTERNATIVE\")",
        leaf("TEXT", "PLAIN", "NIL", "7BIT", "1 1", "NIL")
    );
    // related > mixed > png: the nearest multipart ancestor is `mixed`, not related.
    let deep = format!("(({png_cid} \"MIXED\") \"RELATED\")");
    // related > alternative > png.
    let near = format!("(({png_cid}{alt} \"ALTERNATIVE\") \"RELATED\")");
    // related > message/rfc822 > mixed > png: `related` is outside the message, so false.
    let inner = format!("({png_cid} \"MIXED\")");
    let wrapped = format!(
        "((\"MESSAGE\" \"RFC822\" NIL NIL NIL \"7BIT\" 5 (NIL NIL NIL NIL NIL NIL NIL NIL NIL NIL) {inner} 1) \"RELATED\")"
    );
    // related > message/rfc822 > png (a bare leaf): same.
    let bare = format!(
        "((\"MESSAGE\" \"RFC822\" NIL NIL NIL \"7BIT\" 5 (NIL NIL NIL NIL NIL NIL NIL NIL NIL NIL) {png_cid} 1) \"RELATED\")"
    );
    let direct = format!("({png_cid} \"RELATED\")");
    let t = read(transcript(&[
        with_structure(1, &deep),
        with_structure(2, &near),
        with_structure(3, &wrapped),
        with_structure(4, &bare),
        with_structure(5, &direct),
    ]));
    let flag = |i: usize| {
        parsed(&t, i)
            .iter()
            .filter(|p| p.media.as_str() == "image/png")
            .map(|p| p.in_related)
            .collect::<Vec<_>>()
    };
    assert_eq!(flag(0), [false], "related > mixed > png");
    assert_eq!(
        flag(1),
        [false],
        "related > alternative > png: nearest is alternative, not related"
    );
    assert_eq!(flag(2), [false], "related is outside the message");
    assert_eq!(
        flag(3),
        [false],
        "related is outside the message (bare leaf)"
    );
    assert_eq!(flag(4), [true]);
}

// ---------------------------------------------------------------------------------------------------------------
// The caps of section 6.4, at the boundary
// ---------------------------------------------------------------------------------------------------------------

fn one(value: &str) -> StructureTranscript {
    let t = read(transcript(&[with_structure(1, value)]));
    t.result.as_ref().expect("complete");
    t
}

#[test]
fn media_type_32_and_subtype_63_are_the_longest_and_one_more_is_too_long() {
    let leaf_of = |ty: usize, sub: usize| {
        format!(
            "(\"{}\" \"{}\" NIL NIL NIL \"7BIT\" 1 1)",
            "a".repeat(ty),
            "b".repeat(sub)
        )
    };
    let t = one(&leaf_of(32, 63));
    assert_eq!(parsed(&t, 0)[0].media.as_str().len(), 32 + 1 + 63);
    assert_eq!(reason(&one(&leaf_of(33, 1)), 0), UnreadableReason::TooLong);
    assert_eq!(reason(&one(&leaf_of(1, 64)), 0), UnreadableReason::TooLong);
}

#[test]
fn digits_and_octets_twenty_saturate_twenty_one_are_unreadable_leading_zeros_count() {
    let with = |octets: &str| format!("(\"APPLICATION\" \"PDF\" NIL NIL NIL \"BASE64\" {octets})");
    let max = u32::MAX;
    for (octets, want) in [
        ("0", 0),
        ("4294967295", max),
        ("4294967296", max),
        ("99999999999999999999", max),
        ("00000000000000000001", 1),
    ] {
        let t = one(&with(octets));
        assert_eq!(parsed(&t, 0)[0].octets, want, "{octets}");
    }
    for bad in [
        "999999999999999999999",
        "000000000000000000001",
        "-1",
        "+1",
        "1.5",
        "0x10",
    ] {
        assert_eq!(
            reason(&one(&with(bad)), 0),
            UnreadableReason::Grammar,
            "{bad}"
        );
    }
}

#[test]
fn thirty_two_parameters_are_read_the_rest_is_ignored_and_a_late_filename_is_lost_not_an_error() {
    let params = |n: usize, name_at: Option<usize>| {
        let mut items = Vec::new();
        for i in 0..n {
            if Some(i) == name_at {
                items.push("\"FILENAME\" \"late.pdf\"".to_owned());
            } else {
                items.push(format!("\"X-P{i}\" \"v\""));
            }
        }
        format!("({})", items.join(" "))
    };
    for (n, at, has) in [
        (32, Some(31), true),
        (33, Some(32), false),
        (200, Some(150), false),
    ] {
        let dsp = format!("(\"ATTACHMENT\" {})", params(n, at));
        let t = one(&format!(
            "(\"APPLICATION\" \"OCTET-STREAM\" NIL NIL NIL \"BASE64\" 9 NIL {dsp} NIL NIL)"
        ));
        let p = &parsed(&t, 0)[0];
        assert_eq!(p.disposition, Disposition::Attachment, "{n}");
        assert_eq!(p.has_filename, has, "{n} parameters");
    }
}

#[test]
fn a_response_has_at_most_eight_items_and_a_repeated_item_is_skipped() {
    let s = "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1)";
    let items = |extra: usize| {
        let mut v = format!("UID 1 BODYSTRUCTURE {s}");
        for i in 0..extra {
            v.push_str(&format!(" X-I{i} {i}"));
        }
        format!("* 1 FETCH ({v})\r\n")
    };
    // 2 + 6 = 8 items readable, a ninth makes the response malformed (skipped).
    let t = read(transcript(&[items(6), items(7)]));
    let summary = t.result.as_ref().unwrap();
    assert_eq!(
        (summary.accepted, summary.skipped),
        (1, 1),
        "{:?}",
        t.messages
    );
    for repeated in [
        format!("* 1 FETCH (UID 1 UID 1 BODYSTRUCTURE {s})\r\n"),
        format!("* 1 FETCH (UID 1 BODYSTRUCTURE {s} BODYSTRUCTURE {s})\r\n"),
    ] {
        let t = read(transcript(&[repeated]));
        assert_eq!(t.messages.len(), 0);
        assert_eq!(t.result.as_ref().unwrap().skipped, 1);
    }
}

#[test]
fn bytes_after_the_closing_parenthesis_other_than_crlf_make_the_response_malformed() {
    let s = "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1)";
    let t = read(transcript(&[
        format!("* 1 FETCH (UID 1 BODYSTRUCTURE {s}) junk\r\n"),
        format!("* 1 FETCH (UID 2 BODYSTRUCTURE {s})\r\n"),
    ]));
    assert_eq!(t.messages.iter().map(|m| m.uid).collect::<Vec<_>>(), [2]);
    assert_eq!(t.result.as_ref().unwrap().skipped, 1);
}

#[test]
fn a_uid_outside_the_range_or_not_increasing_is_skipped_never_delivered() {
    let s = "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1)";
    let narrow = UidRange::new(10, 20).unwrap();
    let data = transcript(&[
        with_structure(9, s),
        with_structure(10, s),
        with_structure(12, s),
        with_structure(12, s),
        with_structure(11, s),
        with_structure(20, s),
        with_structure(21, s),
        with_structure(0, s),
    ]);
    let t = run_structure(TAG, narrow, &Scenario::new(data));
    t.result.as_ref().expect("complete");
    assert_eq!(
        t.messages.iter().map(|m| m.uid).collect::<Vec<_>>(),
        [10, 12, 20]
    );
}

#[test]
fn the_structure_byte_cap_is_128_kib_outside_literals_and_literals_are_free() {
    let big_list = |bytes: usize| {
        let pairs = bytes / 8;
        let list = vec!["\"K\" \"V\""; pairs].join(" ");
        format!("(\"TEXT\" \"PLAIN\" ({list}) NIL NIL \"7BIT\" 1 1)")
    };
    let under = one(&big_list(MAX_STRUCTURE_BYTES - 4_096));
    assert_eq!(parsed(&under, 0).len(), 1);
    let over = one(&big_list(MAX_STRUCTURE_BYTES + 4_096));
    assert_eq!(reason(&over, 0), UnreadableReason::TooLong);
    // The same bytes inside one literal name do not count against the structure cap.
    let lit = format!(
        "(\"APPLICATION\" \"PDF\" NIL NIL NIL \"BASE64\" 9 NIL (\"ATTACHMENT\" (\"FILENAME\" {{{n}}}\r\n{body})) NIL NIL)",
        n = 200_000,
        body = "x".repeat(200_000)
    );
    let t = one(&lit);
    let p = &parsed(&t, 0)[0];
    assert!(p.has_filename);
    assert_eq!(
        p.ext.as_str(),
        "",
        "a name of one long word has no extension"
    );
}

#[test]
fn the_node_cap_counts_multiparts_and_leaves() {
    let l = "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1)";
    // 1,023 leaves + 1 multipart = 1,024 nodes: readable. 1,024 leaves + 1 = 1,025: TooManyParts.
    let ok = format!("({} \"MIXED\")", l.repeat(MAX_STRUCTURE_PARTS - 1));
    let bad = format!("({} \"MIXED\")", l.repeat(MAX_STRUCTURE_PARTS));
    let t = read(transcript(&[
        with_structure(1, &ok),
        with_structure(2, &bad),
        with_structure(3, l),
    ]));
    assert_eq!(parsed(&t, 0).len(), MAX_STRUCTURE_PARTS - 1);
    assert_eq!(reason(&t, 1), UnreadableReason::TooManyParts);
    assert_eq!(parsed(&t, 2).len(), 1, "the reader is still in sync");
    assert!(
        t.scratch_capacity <= MAX_STRUCTURE_PARTS,
        "the scratch never grew: {}",
        t.scratch_capacity
    );
}

#[test]
fn a_response_over_the_framer_caps_fails_the_command_with_too_large_and_keeps_the_messages_before()
{
    let l = "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1)";
    let mut data = transcript(&[with_structure(1, l)]);
    data.truncate(data.len() - format!("{TAG} OK Success\r\n").len());
    let giant = format!(
        "* 2 FETCH (UID 2 BODYSTRUCTURE (\"TEXT\" \"PLAIN\" ({}) NIL NIL \"7BIT\" 1 1))\r\n",
        "\"K\" \"V\" ".repeat(40_000)
    );
    data.extend_from_slice(giant.as_bytes());
    data.extend_from_slice(format!("{TAG} OK Success\r\n").as_bytes());
    let t = run_chunked(data, 4096);
    assert!(
        matches!(t.result, Err(ImapError::TooLarge(_))),
        "{:?}",
        t.result
    );
    assert_eq!(
        t.messages.len(),
        1,
        "what arrived before the failure was delivered"
    );
    assert!(t.peak_buffer <= 2 * 1024 * 1024, "{}", t.peak_buffer);
}

// ---------------------------------------------------------------------------------------------------------------
// Linearity (ratio between sizes, never an absolute bound)
// ---------------------------------------------------------------------------------------------------------------

fn time_of(data: &[u8], reps: u32) -> Duration {
    let mut best = Duration::MAX;
    for _ in 0..3 {
        let start = Instant::now();
        for _ in 0..reps {
            let t = run_chunked(data.to_vec(), 4096);
            std::hint::black_box(&t.messages);
        }
        best = best.min(start.elapsed());
    }
    best
}

/// The same hostile bytes as one response of ~120 KiB and as 15 responses of ~8 KiB: a linear reader takes about
/// the same time for both; a quadratic one takes ~15 times longer for the big one.
fn assert_linear(name: &str, make: impl Fn(usize) -> String) {
    // The values must be well formed, so that the whole value is really read (a grammar error at the first byte
    // would make the timing vacuous).
    for n in [8 * 1024, 120 * 1024] {
        let t = run_chunked(transcript(&[with_structure(1, &make(n))]), 4096);
        assert!(
            matches!(
                t.messages.first().map(|m| &m.structure),
                Some(OwnedStructure::Parsed(_))
            ),
            "{name} at {n} bytes must be a readable structure: {:?}",
            t.messages
        );
    }
    let big = transcript(&[with_structure(1, &make(120 * 1024))]);
    let small_values: Vec<String> = (0..15)
        .map(|i| with_structure(i + 1, &make(8 * 1024)))
        .collect();
    let small = transcript(&small_values);
    // Both must be read the same way (readable or unreadable), only the size differs.
    let tb = run_chunked(big.clone(), 4096);
    let ts = run_chunked(small.clone(), 4096);
    assert_eq!(tb.messages.len(), 1, "{name}");
    assert_eq!(ts.messages.len(), 15, "{name}");
    let big_t = time_of(&big, 3).as_secs_f64();
    let small_t = time_of(&small, 3).as_secs_f64();
    let ratio = big_t / small_t.max(1e-9);
    eprintln!("linearity {name}: big {big_t:.5}s small {small_t:.5}s ratio {ratio:.2}");
    assert!(
        ratio < 6.0,
        "{name}: 120 KiB in one value takes {ratio:.1}x the time of the same bytes in 15 values (quadratic?)"
    );
}

#[test]
fn hostile_values_are_read_in_linear_time() {
    // A long run of parameters in the media type (only 32 are kept, the rest is skipped).
    assert_linear("parameters", |n| {
        let s = format!("({})", vec!["\"K\" \"V\""; n / 8].join(" "));
        format!("(\"TEXT\" \"PLAIN\" {s} NIL NIL \"7BIT\" 1 1)")
    });
    // A quoted string full of escapes.
    assert_linear("escapes", |n| {
        let name = "\\\"".repeat(n / 2);
        format!("(\"APPLICATION\" \"PDF\" (\"NAME\" \"{name}\") NIL NIL \"BASE64\" 1)")
    });
    // Nested lists in the extension data.
    assert_linear("nested extension lists", |n| {
        let inner = vec!["(NIL 1)"; n / 8].join(" ");
        format!("(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1 NIL NIL NIL ({inner}))")
    });
    // A long unknown extension string run.
    assert_linear("extension strings", |n| {
        let ext = vec!["\"abcdefg\""; n / 10].join(" ");
        format!("(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1 NIL NIL NIL ({ext}))")
    });
    // A file name of RFC 2231 segments, all different.
    assert_linear("rfc2231 segments", |n| {
        let p = (0..n / 28)
            .map(|i| format!("\"FILENAME*{}\" \"aaaaaaaa\"", i % 10))
            .collect::<Vec<_>>()
            .join(" ");
        format!(
            "(\"APPLICATION\" \"PDF\" NIL NIL NIL \"BASE64\" 1 NIL (\"ATTACHMENT\" ({p})) NIL NIL)"
        )
    });
    // A 2047 word storm.
    assert_linear("rfc2047 words", |n| {
        let name = "=?UTF-8?B?QUJD?= ".repeat(n / 17);
        format!(
            "(\"APPLICATION\" \"PDF\" NIL NIL NIL \"BASE64\" 1 NIL (\"ATTACHMENT\" (\"FILENAME\" \"{name}\")) NIL NIL)"
        )
    });
}

#[test]
fn a_flood_of_hostile_one_liners_is_linear_in_the_number_of_responses() {
    let bomb = format!("{} \"MIXED\"", "(".repeat(5_000));
    let one_line = with_structure(1, &bomb);
    let make = |n: u32| {
        let rs: Vec<String> = (0..n)
            .map(|i| response(i + 1, &format!("BODYSTRUCTURE {bomb}")))
            .collect();
        let _ = &one_line;
        transcript(&rs)
    };
    let small = make(500);
    let large = make(4_000);
    let (ts, tl) = (
        time_of(&small, 3).as_secs_f64(),
        time_of(&large, 3).as_secs_f64(),
    );
    let ratio = tl / ts.max(1e-9);
    eprintln!("linearity bombs: 500 -> {ts:.5}s, 4000 -> {tl:.5}s, ratio {ratio:.2}");
    assert!(
        ratio < 8.0 * 3.0,
        "8x the responses took {ratio:.1}x the time"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Mutations of valid transcripts
// ---------------------------------------------------------------------------------------------------------------

fn seed_transcript() -> Vec<u8> {
    let pdf = leaf(
        "APPLICATION",
        "PDF",
        "(\"NAME\" \"=?UTF-8?B?ZmFjdHVyZS5wZGY=?=\")",
        "BASE64",
        "91234",
        "NIL (\"ATTACHMENT\" (\"FILENAME*0*\" \"utf-8''fact\" \"FILENAME*1\" \"ure.pdf\")) NIL NIL",
    );
    let text = leaf(
        "TEXT",
        "PLAIN",
        "(\"CHARSET\" \"UTF-8\")",
        "7BIT",
        "120 4",
        "NIL NIL NIL NIL",
    );
    let inner = format!("({text}{pdf} \"MIXED\" (\"BOUNDARY\" \"y\") NIL NIL NIL)");
    let fwd = format!(
        "(\"MESSAGE\" \"RFC822\" NIL NIL NIL \"7BIT\" 700 (\"d\" \"s\" ((\"A\" NIL \"a\" \"b\")) NIL NIL NIL NIL NIL NIL \"<i@x>\") {inner} 12 NIL NIL NIL NIL)"
    );
    let outer = format!("({text}{fwd}{pdf} \"MIXED\" (\"BOUNDARY\" \"z\") NIL NIL NIL)");
    transcript(&[
        with_structure(1, &outer),
        response(2, &format!("BODYSTRUCTURE {text} MODSEQ (4)")),
        with_structure(
            3,
            "(\"APPLICATION\" \"ZIP\" NIL NIL NIL \"BASE64\" 1 NIL (\"ATTACHMENT\" (\"FILENAME\" {9}\r\nscan.JPEG)) NIL NIL)",
        ),
        with_structure(4, &outer),
    ])
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, .. ProptestConfig::default() })]

    #[test]
    fn mutated_transcripts_never_panic_and_every_chunking_agrees(
        edits in proptest::collection::vec((any::<prop::sample::Index>(), any::<u8>(), 0u8..4), 1..8),
        cut in proptest::option::of(any::<prop::sample::Index>()),
        chunk in 1usize..200,
    ) {
        let mut data = seed_transcript();
        for (at, byte, kind) in edits {
            if data.is_empty() { break; }
            let i = at.index(data.len());
            match kind {
                0 => data[i] = byte,
                1 => data.insert(i, byte),
                2 => { data.remove(i); }
                _ => { let end = (i + 1 + usize::from(byte % 17)).min(data.len()); data.drain(i..end); }
            }
        }
        if let Some(c) = cut {
            let n = c.index(data.len() + 1);
            data.truncate(n);
        }
        let whole = run_chunked(data.clone(), 1 << 20);
        let piece = run_chunked(data.clone(), chunk);
        prop_assert_eq!(&whole.messages, &piece.messages);
        prop_assert_eq!(format!("{:?}", whole.result), format!("{:?}", piece.result));
        prop_assert!(piece.scratch_capacity <= MAX_STRUCTURE_PARTS, "scratch grew to {}", piece.scratch_capacity);
        prop_assert!(piece.peak_buffer <= 2 * 1024 * 1024);
        let mut last = 0;
        for m in &piece.messages {
            prop_assert!(m.uid > last, "UIDs strictly increase");
            last = m.uid;
            if let OwnedStructure::Parsed(parts) = &m.structure {
                prop_assert!(parts.len() < MAX_STRUCTURE_PARTS + 1);
                for (i, p) in parts.iter().enumerate() {
                    prop_assert!(p.owner == NO_OWNER || usize::from(p.owner) < i, "an owner precedes its parts");
                    prop_assert!(p.media.as_str().is_ascii() && p.ext.as_str().is_ascii());
                    prop_assert!(p.media.as_str().len() <= 96 && p.ext.as_str().len() <= 8);
                    prop_assert!(p.ext.as_str().bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()));
                }
            }
        }
    }

    #[test]
    fn arbitrary_bytes_never_panic(data in proptest::collection::vec(any::<u8>(), 0..3000), chunk in 1usize..300) {
        let mut bytes = b"* 1 FETCH (UID 1 BODYSTRUCTURE ".to_vec();
        bytes.extend_from_slice(&data);
        bytes.extend_from_slice(format!(")\r\n{TAG} OK x\r\n").as_bytes());
        let whole = run_chunked(bytes.clone(), 1 << 20);
        let piece = run_chunked(bytes, chunk);
        prop_assert_eq!(&whole.messages, &piece.messages);
        prop_assert_eq!(format!("{:?}", whole.result), format!("{:?}", piece.result));
    }
}

#[test]
fn extension_items_beyond_the_per_part_cap_make_the_message_unreadable_and_the_next_one_is_read() {
    let with_extra = |n: usize| {
        let extra: String = (0..n).map(|_| " \"x\"").collect();
        format!("(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1 NIL NIL NIL NIL{extra})")
    };
    let good = with_extra(0);
    let t = read(transcript(&[
        with_structure(1, &with_extra(8)),
        with_structure(2, &with_extra(33)),
        with_structure(3, &with_extra(5_000)),
        with_structure(4, &good),
    ]));
    assert_eq!(parsed(&t, 0).len(), 1, "a handful of unknown items is fine");
    // Unreadable, whatever the reason (the spec names none for this bound).
    let _ = (reason(&t, 1), reason(&t, 2));
    assert_eq!(parsed(&t, 3).len(), 1, "the reader stays in sync");
}
