//! The FETCH response parser and reader on byte fixtures (spec 04 sections 5.3 to 5.6 and 16, row `imap`):
//! golden Gmail responses (any item order, `MODSEQ`, folded literal, `NIL` header, space-padded days, negative
//! zones, labels in every wire form), the same result for every chunking, and proptests over generated
//! transcripts and arbitrary bytes. No server and no socket: `fetch_harness` feeds the bytes to the reader the
//! session uses. The hostile cases are in `fetch_hostile.rs`.

use std::time::Duration;

use proptest::prelude::*;
use whosmailing_imap::fetch_harness::{End, OwnedMessage, Scenario, Transcript, run};
use whosmailing_imap::{FetchFlags, ImapError, InternalDate, UidRange};

const TAG: &str = "A0007";

/// What a message needs besides its UID since step 5 (spec 05 section 6.3): `RFC822.SIZE` and the header section
/// (`NIL` counts). Without both, a response is an unsolicited update and the header read skips it.
const FULL: &str = "RFC822.SIZE 1 BODY[HEADER.FIELDS (FROM TO DATE)] NIL";

fn range(lo: u32, hi: u32) -> UidRange {
    UidRange::new(lo, hi).unwrap()
}

/// Runs `data` in chunks of `chunk` bytes with the default bounds.
fn fetch(data: &[u8], chunk: usize, lo: u32, hi: u32) -> Transcript {
    let mut scenario = Scenario::new(data.to_vec());
    scenario.chunk_sizes = vec![chunk];
    run(TAG, range(lo, hi), &scenario)
}

/// A comparable summary of a run (errors are compared by their text: `ImapError` is not `PartialEq`).
fn digest(t: &Transcript) -> (Vec<OwnedMessage>, String, u32) {
    (
        t.messages.clone(),
        format!("{:?}", t.result),
        t.dropped_labels,
    )
}

/// What Gmail sends for a small mailbox after `ENABLE CONDSTORE`: unsolicited lines, one response per message
/// with the items in Gmail's own order, then the tagged completion.
fn gmail_transcript() -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"* 14 EXISTS\r\n* OK [HIGHESTMODSEQ 91300] hello\r\n");
    // 1. A plain received message, header with a folded line, labels as atoms and a quoted string.
    let header = b"From: =?UTF-8?Q?Caf=C3=A9?= <cafe@example.com>\r\nTo: me@gmail.com,\r\n other@example.org\r\nDate: Wed, 17 Jul 2024 02:44:25 -0700\r\n\r\n";
    out.extend_from_slice(
        format!(
            "* 1 FETCH (UID 4001 RFC822.SIZE 5123 INTERNALDATE \" 5-Feb-2024 23:59:59 +0530\" FLAGS (\\Seen $Forwarded) X-GM-LABELS (\\Inbox \\Important \"Work stuff\") X-GM-MSGID 1816000000000000001 X-GM-THRID 1816000000000000002 MODSEQ (91234) BODY[HEADER.FIELDS (FROM TO DATE)] {{{}}}\r\n",
            header.len()
        )
        .as_bytes(),
    );
    out.extend_from_slice(header);
    out.extend_from_slice(b")\r\n");
    // 2. Another order, a negative zone, a NIL header, no labels, an unread message.
    out.extend_from_slice(
        b"* 2 FETCH (BODY[HEADER.FIELDS (FROM TO DATE)] NIL MODSEQ (7) X-GM-THRID 9 X-GM-MSGID 8 X-GM-LABELS () FLAGS () INTERNALDATE \"17-Jul-1996 02:44:25 -0700\" RFC822.SIZE 321 UID 4005)\r\n",
    );
    // 3. Labels in every wire form: modified UTF-7 atom, quoted with an escape, literal.
    out.extend_from_slice(
        b"* 3 FETCH (UID 4010 RFC822.SIZE 55 BODY[HEADER.FIELDS (FROM TO DATE)] NIL X-GM-LABELS (Factures-&AOk-t&AOk- \"say \\\"hi\\\"\" {7}\r\nfoo bar \"&U,BTFw-\") FLAGS (\\Answered \\Flagged \\Draft \\Deleted \\Recent))\r\n",
    );
    // 4. A flag update that carries no UID (a skip), and a response of another kind in between. A flag update
    //    with a UID but no size and no header section is skipped too (spec 05 section 20, item 3).
    out.extend_from_slice(b"* 4 FETCH (FLAGS (\\Seen))\r\n* 15 EXISTS\r\n");
    // 5. A UID at the very top of the range.
    out.extend_from_slice(
        b"* 5 FETCH (UID 4294967295 RFC822.SIZE 18446744073709551615 BODY[HEADER.FIELDS (FROM TO DATE)] NIL)\r\n",
    );
    out.extend_from_slice(format!("{TAG} OK Success\r\n").as_bytes());
    out
}

#[test]
fn golden_gmail_transcript_parses_field_by_field() {
    let data = gmail_transcript();
    // The fixture spans UIDs 4001 to 4294967295; a range is at most 100,000 wide, so two runs cover it.
    let low = fetch(&data, 4096, 4001, 4010);
    let summary = low.result.as_ref().unwrap();
    assert_eq!(summary.accepted, 3);
    assert_eq!(
        summary.skipped, 2,
        "the flag update without a UID, and UID 4294967295 outside the range"
    );
    assert_eq!(summary.bytes, data.len() as u64);
    assert_eq!(low.dropped_labels, 0);
    let [first, second, third] = &low.messages[..] else {
        panic!("three messages, got {}", low.messages.len());
    };

    assert_eq!(first.uid, 4001);
    assert_eq!(first.size, 5123);
    assert_eq!(
        first.internal_date,
        Some(InternalDate {
            year: 2024,
            month: 2,
            day: 5,
            hour: 23,
            minute: 59,
            second: 59,
            zone_minutes: 330
        })
    );
    assert_eq!(first.flags, FetchFlags::SEEN);
    assert_eq!(first.gm_msgid, Some(1_816_000_000_000_000_001));
    assert_eq!(first.gm_thrid, Some(1_816_000_000_000_000_002));
    assert_eq!(first.labels, ["\\Inbox", "\\Important", "Work stuff"]);
    let text = String::from_utf8(first.header.clone()).unwrap();
    assert!(text.starts_with("From: =?UTF-8?Q?Caf=C3=A9?="), "{text:?}");
    assert!(
        text.contains("To: me@gmail.com,\r\n other@example.org\r\n"),
        "folded line kept"
    );
    assert!(text.ends_with("\r\n\r\n"));

    assert_eq!(second.uid, 4005);
    assert_eq!(second.size, 321);
    assert_eq!(second.internal_date.unwrap().zone_minutes, -420);
    assert_eq!(second.internal_date.unwrap().year, 1996);
    assert_eq!(second.flags, FetchFlags::empty());
    assert_eq!((second.gm_msgid, second.gm_thrid), (Some(8), Some(9)));
    assert!(second.labels.is_empty());
    assert!(second.header.is_empty(), "NIL is an empty header");

    assert_eq!(third.uid, 4010);
    assert_eq!(
        third.labels,
        [
            "Factures-\u{e9}t\u{e9}",
            "say \"hi\"",
            "foo bar",
            "\u{53f0}\u{5317}"
        ]
    );
    assert_eq!(
        third.flags,
        FetchFlags::ANSWERED
            .union(FetchFlags::FLAGGED)
            .union(FetchFlags::DRAFT)
            .union(FetchFlags::DELETED)
    );
    assert_eq!(third.size, 55);
    assert_eq!(third.internal_date, None);
}

#[test]
fn the_top_of_the_uid_space_and_the_saturated_size() {
    let data = gmail_transcript();
    let t = fetch(&data, 4096, u32::MAX - 99, u32::MAX);
    let summary = t.result.as_ref().unwrap();
    assert_eq!(summary.accepted, 1);
    let message = &t.messages[0];
    assert_eq!(message.uid, u32::MAX);
    assert_eq!(message.size, u32::MAX, "20 digits saturate");
}

#[test]
fn every_chunking_gives_the_same_messages_as_one_read() {
    let data = gmail_transcript();
    let whole = digest(&fetch(&data, data.len(), 4001, 4010));
    assert_eq!(whole.0.len(), 3);
    for chunk in 1..=64 {
        assert_eq!(
            digest(&fetch(&data, chunk, 4001, 4010)),
            whole,
            "chunk {chunk}"
        );
    }
    for chunk in [100, 255, 256, 1000, 4096, 65_536, 1 << 20] {
        assert_eq!(
            digest(&fetch(&data, chunk, 4001, 4010)),
            whole,
            "chunk {chunk}"
        );
    }
}

#[test]
fn varying_chunk_sizes_in_a_cycle_give_the_same_messages() {
    let data = gmail_transcript();
    let whole = digest(&fetch(&data, data.len(), 4001, 4010));
    let mut scenario = Scenario::new(data);
    scenario.chunk_sizes = vec![1, 7, 3, 500, 2, 64, 1];
    assert_eq!(digest(&run(TAG, range(4001, 4010), &scenario)), whole);
}

#[test]
fn a_header_literal_may_hold_anything_including_protocol_text() {
    // Bytes that look like a tagged line, a literal marker, a BYE and a response end must stay data.
    let header = b"A0007 OK fake\r\n* BYE x\r\n{5}\r\n)\r\nFrom: a\r\n";
    let mut data = format!(
        "* 1 FETCH (UID 5 RFC822.SIZE 9 BODY[HEADER.FIELDS (FROM TO DATE)] {{{}}}\r\n",
        header.len()
    )
    .into_bytes();
    data.extend_from_slice(header);
    data.extend_from_slice(format!(")\r\n{TAG} OK done\r\n").as_bytes());
    for chunk in [1, 5, 4096] {
        let t = fetch(&data, chunk, 1, 10);
        assert_eq!(t.messages.len(), 1, "chunk {chunk}");
        assert_eq!(t.messages[0].header, header);
        assert!(t.result.is_ok());
    }
}

#[test]
fn unsolicited_lines_with_literals_before_and_between_responses_are_skipped_whole() {
    let mut data = Vec::new();
    data.extend_from_slice(b"* OK [ALERT] a {11}\r\nhello world and more\r\n");
    data.extend_from_slice(format!("* 1 FETCH (UID 3 FLAGS () {FULL})\r\n").as_bytes());
    data.extend_from_slice(b"* 9 EXPUNGE\r\n* FLAGS (\\Seen \\Answered)\r\n");
    data.extend_from_slice(b"A0001 OK a command that finished before\r\n");
    data.extend_from_slice(format!("* 2 FETCH (UID 4 {FULL})\r\n").as_bytes());
    data.extend_from_slice(format!("{TAG} OK Success\r\n").as_bytes());
    let t = fetch(&data, 3, 1, 10);
    let uids: Vec<u32> = t.messages.iter().map(|m| m.uid).collect();
    assert_eq!(uids, [3, 4]);
    assert!(t.result.is_ok());
}

#[test]
fn the_callback_can_stop_the_command() {
    let data = gmail_transcript();
    let mut scenario = Scenario::new(data);
    scenario.stop_after = Some(2);
    let t = run(TAG, range(4001, 4010), &scenario);
    assert!(t.stopped_early);
    assert_eq!(t.messages.len(), 2);
    assert_eq!(t.result.as_ref().unwrap().accepted, 2);
}

#[test]
fn the_tagged_completion_decides_the_result() {
    let mut data = format!("* 1 FETCH (UID 2 {FULL})\r\n").into_bytes();
    data.extend_from_slice(
        format!("{TAG} NO [THROTTLED] Account exceeded command or bandwidth limits. (Failure)\r\n")
            .as_bytes(),
    );
    let t = fetch(&data, 4096, 1, 10);
    assert_eq!(
        t.messages.len(),
        1,
        "delivered before the failure stays delivered"
    );
    assert!(
        matches!(t.result, Err(ImapError::Throttled)),
        "{:?}",
        t.result
    );

    // Without a tagged line the command is incomplete, never a success.
    let t = fetch(
        format!("* 1 FETCH (UID 2 {FULL})\r\n").as_bytes(),
        4096,
        1,
        10,
    );
    assert!(t.result.is_err());

    // Silence after the data is a timeout, not a hang.
    let mut scenario = Scenario::new(format!("* 1 FETCH (UID 2 {FULL})\r\n").into_bytes());
    scenario.end = End::Stall;
    scenario.idle = Duration::from_millis(80);
    let t = run(TAG, range(1, 10), &scenario);
    assert!(
        matches!(t.result, Err(ImapError::Timeout { op: "command" })),
        "{:?}",
        t.result
    );
}

// ---- generated transcripts ----

/// day, month index, year, hour, minute, second, negative zone, zone hours, zone minutes.
type DateParts = (u8, u8, u16, u8, u8, u8, bool, u8, u8);

/// One message to render.
#[derive(Clone, Debug)]
struct Spec {
    /// Keep the UID strictly increasing: the gap from the previous message.
    uid_gap: u32,
    size: Option<u32>,
    date: Option<DateParts>,
    flags: Vec<u8>,
    labels: Vec<usize>,
    msgid: Option<u64>,
    thrid: Option<u64>,
    header: Option<Vec<u8>>,
    modseq: bool,
    order: Vec<u8>,
}

/// (wire text, decoded text): atoms, quoted strings with escapes, literals, modified UTF-7.
const LABELS: [(&str, &str); 8] = [
    ("\\Inbox", "\\Inbox"),
    ("\\Sent", "\\Sent"),
    ("Work", "Work"),
    ("\"My label\"", "My label"),
    ("\"say \\\"hi\\\"\"", "say \"hi\""),
    ("&AOk-t&AOk-", "\u{e9}t\u{e9}"),
    ("\"a&-b\"", "a&b"),
    ("{4}\r\nlit!", "lit!"),
];
const SYSTEM_FLAGS: [(&str, FetchFlags); 5] = [
    ("\\Seen", FetchFlags::SEEN),
    ("\\Answered", FetchFlags::ANSWERED),
    ("\\Flagged", FetchFlags::FLAGGED),
    ("\\Draft", FetchFlags::DRAFT),
    ("\\Deleted", FetchFlags::DELETED),
];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn spec() -> impl Strategy<Value = Spec> {
    (
        1_u32..50,
        proptest::option::of(any::<u32>()),
        proptest::option::of((
            1_u8..=28,
            0_u8..12,
            1970_u16..=2149,
            0_u8..24,
            0_u8..60,
            0_u8..60,
            any::<bool>(),
            0_u8..14,
            0_u8..60,
        )),
        proptest::collection::vec(0_u8..5, 0..6),
        proptest::collection::vec(0_usize..LABELS.len(), 0..6),
        proptest::option::of(any::<u64>()),
        proptest::option::of(any::<u64>()),
        proptest::option::of(proptest::collection::vec(any::<u8>(), 0..300)),
        any::<bool>(),
        Just((0_u8..8).collect::<Vec<u8>>()).prop_shuffle(),
    )
        .prop_map(
            |(uid_gap, size, date, flags, labels, msgid, thrid, header, modseq, order)| Spec {
                uid_gap,
                size,
                date,
                flags,
                labels,
                msgid,
                thrid,
                header,
                modseq,
                order,
            },
        )
}

/// Renders a spec as Gmail would, with the items in the spec's order. Returns the bytes and what the parser
/// must report.
fn render(spec: &Spec, uid: u32, seq: u32) -> (Vec<u8>, OwnedMessage) {
    let mut items: Vec<Vec<u8>> = Vec::new();
    let mut expected = OwnedMessage {
        uid,
        size: 0,
        internal_date: None,
        flags: FetchFlags::empty(),
        gm_msgid: None,
        gm_thrid: None,
        labels: Vec::new(),
        header: Vec::new(),
    };
    for &slot in &spec.order {
        let item: Option<Vec<u8>> = match slot {
            0 => Some(format!("UID {uid}").into_bytes()),
            // The size is always there: a response without one is an unsolicited update (skipped).
            1 => {
                let size = spec.size.unwrap_or(7);
                expected.size = size;
                Some(format!("RFC822.SIZE {size}").into_bytes())
            }
            2 => spec.date.map(|(d, m, y, h, mi, s, neg, zh, zm)| {
                let sign = if neg { '-' } else { '+' };
                expected.internal_date = Some(InternalDate {
                    year: y,
                    month: m + 1,
                    day: d,
                    hour: h,
                    minute: mi,
                    second: s,
                    zone_minutes: (if neg { -1 } else { 1 }) * (i16::from(zh) * 60 + i16::from(zm)),
                });
                format!(
                    "INTERNALDATE \"{d:2}-{}-{y:04} {h:02}:{mi:02}:{s:02} {sign}{zh:02}{zm:02}\"",
                    MONTHS[usize::from(m)]
                )
                .into_bytes()
            }),
            3 => {
                let names: Vec<&str> = spec
                    .flags
                    .iter()
                    .map(|&f| SYSTEM_FLAGS[usize::from(f)].0)
                    .collect();
                for &f in &spec.flags {
                    expected.flags = expected.flags.union(SYSTEM_FLAGS[usize::from(f)].1);
                }
                Some(format!("FLAGS ({})", names.join(" ")).into_bytes())
            }
            4 => {
                let wire: Vec<&str> = spec.labels.iter().map(|&l| LABELS[l].0).collect();
                expected.labels = spec
                    .labels
                    .iter()
                    .map(|&l| LABELS[l].1.to_owned())
                    .collect();
                Some(format!("X-GM-LABELS ({})", wire.join(" ")).into_bytes())
            }
            5 => spec.msgid.map(|n| {
                expected.gm_msgid = Some(n);
                format!("X-GM-MSGID {n}").into_bytes()
            }),
            6 => spec.thrid.map(|n| {
                expected.gm_thrid = Some(n);
                format!("X-GM-THRID {n}").into_bytes()
            }),
            _ => {
                let mut item = b"BODY[HEADER.FIELDS (FROM TO DATE)] ".to_vec();
                match &spec.header {
                    Some(h) => {
                        item.extend_from_slice(format!("{{{}}}\r\n", h.len()).as_bytes());
                        item.extend_from_slice(h);
                        expected.header = h.clone();
                    }
                    None => item.extend_from_slice(b"NIL"),
                }
                Some(item)
            }
        };
        items.extend(item);
        if slot == 7 && spec.modseq {
            items.push(b"MODSEQ (12345)".to_vec());
        }
    }
    let mut out = format!("* {seq} FETCH (").into_bytes();
    out.extend(items.join(&b' '));
    out.extend_from_slice(b")\r\n");
    (out, expected)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    /// A transcript of generated messages, items in any order, is read back exactly, in any chunking.
    #[test]
    fn generated_transcripts_round_trip_in_any_chunking(
        specs in proptest::collection::vec(spec(), 1..12),
        chunks in proptest::collection::vec(1_usize..300, 1..8),
    ) {
        let mut data = b"* 99 EXISTS\r\n".to_vec();
        let mut expected = Vec::new();
        let mut uid = 0_u32;
        for (i, spec) in specs.iter().enumerate() {
            uid += spec.uid_gap;
            let (bytes, message) = render(spec, uid, i as u32 + 1);
            data.extend_from_slice(&bytes);
            expected.push(message);
        }
        data.extend_from_slice(format!("{TAG} OK Success\r\n").as_bytes());
        let mut scenario = Scenario::new(data.clone());
        scenario.chunk_sizes = chunks;
        let t = run(TAG, range(1, uid), &scenario);
        prop_assert!(t.result.is_ok(), "{:?}", t.result);
        prop_assert_eq!(&t.messages, &expected);
        let summary = t.result.unwrap();
        prop_assert_eq!(summary.accepted as usize, specs.len());
        prop_assert_eq!(summary.skipped, 0);
        prop_assert_eq!(summary.bytes, data.len() as u64);
    }

    /// Arbitrary bytes in arbitrary chunking never panic, and the chunking never changes what is delivered.
    #[test]
    fn arbitrary_bytes_never_panic_and_chunking_changes_nothing(
        data in proptest::collection::vec(any::<u8>(), 0..2000),
        chunks in proptest::collection::vec(1_usize..200, 1..6),
    ) {
        let mut one = Scenario::new(data.clone());
        one.chunk_sizes = vec![usize::MAX];
        let mut many = Scenario::new(data);
        many.chunk_sizes = chunks;
        let a = run(TAG, range(1, 100_000), &one);
        let b = run(TAG, range(1, 100_000), &many);
        prop_assert_eq!(digest(&a), digest(&b));
    }

    /// Arbitrary text shaped like FETCH responses (random items, brackets, braces) never panics either, and every
    /// message it does deliver is inside the requested range and strictly increasing.
    #[test]
    fn fetch_shaped_noise_never_panics_and_delivered_uids_are_valid(
        parts in proptest::collection::vec(
            prop_oneof![
                Just("* 1 FETCH ("), Just("UID "), Just("RFC822.SIZE "), Just("FLAGS "), Just("X-GM-LABELS "),
                Just("INTERNALDATE "), Just("BODY[HEADER.FIELDS (FROM TO DATE)] "), Just("MODSEQ "),
                Just("(\\Seen)"), Just("(a \"b\" {2}\r\nxy)"), Just("{3}\r\nabc"), Just("\"q\""), Just("NIL"),
                Just(" "), Just(")"), Just("("), Just("\r\n"), Just("7"), Just("4294967296"), Just("{"), Just("}"),
                Just("A0007 OK x\r\n"), Just("* BYE\r\n"),
            ],
            0..60,
        ),
        chunk in 1_usize..50,
    ) {
        let data: String = parts.concat();
        let mut scenario = Scenario::new(data.into_bytes());
        scenario.chunk_sizes = vec![chunk];
        let t = run(TAG, range(1, 1000), &scenario);
        let mut last = 0;
        for message in &t.messages {
            prop_assert!((1..=1000).contains(&message.uid));
            prop_assert!(message.uid > last);
            last = message.uid;
            prop_assert!(message.labels.len() <= 64);
        }
    }
}
