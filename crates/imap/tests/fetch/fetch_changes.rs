//! The changes read of a sync on byte fixtures (spec 05 sections 6.3 and 16, row `imap`): golden answers of a
//! `UID FETCH ... (UID FLAGS X-GM-LABELS) (CHANGEDSINCE n)` through `whosmailing_imap::fetch_harness` (no server,
//! no socket), the same result for every chunking, the acceptance rule of the header read (a flags-only update is
//! `skipped`, a `NIL` header is accepted), and proptests over generated answers and arbitrary bytes.
//! The search answers are in `search_parse.rs` and `search_hostile.rs`.

use std::time::Duration;

use proptest::prelude::*;
use whosmailing_imap::fetch_harness::{
    ChangesTranscript, End, OwnedChange, Scenario, Transcript, run, run_changes,
};
use whosmailing_imap::{FetchFlags, ImapError, Limits, UidRange};

const TAG: &str = "A0011";

fn range(lo: u32, hi: u32) -> UidRange {
    UidRange::new(lo, hi).unwrap()
}

fn scenario(data: &[u8], chunk: usize) -> Scenario {
    let mut scenario = Scenario::new(data.to_vec());
    scenario.chunk_sizes = vec![chunk];
    scenario
}

fn changes(data: &[u8], chunk: usize, lo: u32, hi: u32) -> ChangesTranscript {
    run_changes(TAG, range(lo, hi), &scenario(data, chunk))
}

/// A comparable summary of a run (errors are compared by their text: `ImapError` is not `PartialEq`).
fn digest(t: &ChangesTranscript) -> (Vec<OwnedChange>, String) {
    (t.changes.clone(), format!("{:?}", t.result))
}

/// What Gmail answers to a changes read after `ENABLE CONDSTORE`: unsolicited lines, one response per changed
/// message with the items in Gmail's own order, then the tagged completion.
fn gmail_transcript() -> Vec<u8> {
    let mut out = String::new();
    out.push_str("* 14 EXISTS\r\n* OK [HIGHESTMODSEQ 91300] hello\r\n");
    // 1. Flags, labels (an atom, a quoted string) and the mod-sequence, in Gmail's order.
    out.push_str("* 1 FETCH (UID 4001 FLAGS (\\Seen $Forwarded) X-GM-LABELS (\\Inbox \"Work stuff\") MODSEQ (91234))\r\n");
    // 2. Another order, no labels item, a read-state change only.
    out.push_str("* 2 FETCH (MODSEQ (91235) FLAGS (\\Seen \\Answered) UID 4005)\r\n");
    // 3. Labels only, modified UTF-7 and an emptied set, no flags item.
    out.push_str(
        "* 3 FETCH (UID 4010 X-GM-LABELS (Factures-&AOk-t&AOk- \"&U,BTFw-\") MODSEQ (91236))\r\n",
    );
    out.push_str("* 4 FETCH (X-GM-LABELS () UID 4011)\r\n");
    // 4. The same UID again: the later answer wins (the caller applies them in arrival order).
    out.push_str("* 1 FETCH (UID 4001 FLAGS () X-GM-LABELS (\\Inbox) MODSEQ (91240))\r\n");
    // 5. Unsolicited updates for other UIDs, interleaved with an EXISTS and an EXPUNGE.
    out.push_str("* 15 EXISTS\r\n* 6 EXPUNGE\r\n");
    out.push_str(
        "* 5 FETCH (UID 4020 FLAGS (\\Flagged \\Draft \\Deleted \\Recent) MODSEQ (91241))\r\n",
    );
    // 6. Skipped: no UID, a UID outside the window, an update with neither item, a repeated item, no list.
    out.push_str("* 6 FETCH (FLAGS (\\Seen))\r\n");
    out.push_str("* 7 FETCH (UID 9999999 FLAGS (\\Seen))\r\n");
    out.push_str("* 8 FETCH (UID 4030 MODSEQ (91242))\r\n");
    out.push_str("* 9 FETCH (UID 4031 FLAGS () FLAGS ())\r\n");
    out.push_str("* 9 FETCH (UID 4032 FLAGS NIL)\r\n");
    out.push_str(&format!("{TAG} OK Success\r\n"));
    out.into_bytes()
}

fn change(
    uid: u32,
    flags: Option<u8>,
    labels: Option<&[&str]>,
    modseq: Option<u64>,
) -> OwnedChange {
    OwnedChange {
        uid,
        flags: flags.map(|bits| {
            [
                FetchFlags::SEEN,
                FetchFlags::ANSWERED,
                FetchFlags::FLAGGED,
                FetchFlags::DRAFT,
                FetchFlags::DELETED,
            ]
            .into_iter()
            .enumerate()
            .filter(|(i, _)| bits & (1 << i) != 0)
            .fold(FetchFlags::empty(), |acc, (_, f)| acc.union(f))
        }),
        labels: labels.map(|l| l.iter().map(|s| (*s).to_owned()).collect()),
        modseq,
    }
}

#[test]
fn golden_gmail_transcript_parses_field_by_field() {
    let data = gmail_transcript();
    let run = changes(&data, 4096, 4000, 4100);
    let summary = run.result.as_ref().unwrap();
    assert_eq!((summary.accepted, summary.skipped), (6, 5));
    assert_eq!(summary.bytes, data.len() as u64);
    assert_eq!(summary.dropped_labels, 0);
    assert_eq!(
        run.changes,
        [
            change(
                4001,
                Some(0b1),
                Some(&["\\Inbox", "Work stuff"]),
                Some(91_234)
            ),
            change(4005, Some(0b11), None, Some(91_235)),
            change(
                4010,
                None,
                Some(&["Factures-\u{e9}t\u{e9}", "\u{53f0}\u{5317}"]),
                Some(91_236)
            ),
            change(4011, None, Some(&[]), None),
            change(4001, Some(0), Some(&["\\Inbox"]), Some(91_240)),
            change(4020, Some(0b11100), None, Some(91_241)),
        ]
    );
    assert!(!run.stopped_early);
}

#[test]
fn the_same_answer_for_every_chunk_size() {
    let data = gmail_transcript();
    let whole = digest(&changes(&data, 1 << 20, 4000, 4100));
    for chunk in (1..=data.len())
        .step_by(3)
        .chain([data.len() - 1, data.len()])
    {
        assert_eq!(
            digest(&changes(&data, chunk, 4000, 4100)),
            whole,
            "chunk {chunk}"
        );
    }
}

#[test]
fn the_window_is_enforced_per_response() {
    let data = gmail_transcript();
    // A narrower window drops the answers outside it; nothing else changes.
    let run = changes(&data, 4096, 4005, 4011);
    let uids: Vec<u32> = run.changes.iter().map(|c| c.uid).collect();
    assert_eq!(uids, [4005, 4010, 4011]);
    assert_eq!(run.result.unwrap().skipped, 8);
}

#[test]
fn break_stops_after_the_requested_count_and_reports_it() {
    let data = gmail_transcript();
    let mut s = scenario(&data, 4096);
    s.stop_after = Some(2);
    let run = run_changes(TAG, range(4000, 4100), &s);
    assert!(run.stopped_early);
    assert_eq!(run.changes.len(), 2);
    assert_eq!(run.result.unwrap().accepted, 2);
}

#[test]
fn tagged_statuses_are_typed_errors_and_changes_before_them_stay_delivered() {
    let head = "* 1 FETCH (UID 5 FLAGS (\\Seen))\r\n";
    for (tail, expected) in [
        (
            "A0011 NO [THROTTLED] Account exceeded limits\r\n",
            "Throttled",
        ),
        ("A0011 NO [AUTHENTICATIONFAILED] x\r\n", "AuthRejected"),
        ("A0011 NO [CANNOT] x\r\n", "Protocol(\"FETCH refused\")"),
        (
            "A0011 BAD Could not parse command\r\n",
            "Protocol(\"FETCH refused\")",
        ),
        ("* BYE Too many simultaneous connections\r\n", "ServerBye"),
    ] {
        let run = changes(format!("{head}{tail}").as_bytes(), 4096, 1, 100);
        assert_eq!(run.changes.len(), 1, "{tail}");
        assert_eq!(format!("{:?}", run.result.unwrap_err()), expected, "{tail}");
    }
}

#[test]
fn a_cut_answer_is_a_closed_connection_and_a_silent_one_a_timeout() {
    let data = gmail_transcript();
    let cut = &data[..data.len() - 30];
    let run = changes(cut, 4096, 4000, 4100);
    assert!(
        matches!(run.result, Err(ImapError::Network(_))),
        "{:?}",
        run.result
    );
    let mut s = scenario(cut, 4096);
    s.end = End::Stall;
    s.idle = Duration::from_millis(100);
    let run = run_changes(TAG, range(4000, 4100), &s);
    assert!(
        matches!(run.result, Err(ImapError::Timeout { .. })),
        "{:?}",
        run.result
    );
}

#[test]
fn bounds_are_the_ones_of_the_header_read() {
    let limits = Limits {
        max_line: 1000,
        max_literal: 5000,
        max_response: 8000,
        max_mailboxes: 10,
    };
    let run = |data: Vec<u8>| {
        let mut s = Scenario::new(data);
        s.limits = limits;
        s.end = End::Stall;
        s.idle = Duration::from_millis(200);
        run_changes(TAG, range(1, 10), &s)
    };
    let endless = run(vec![b'x'; 5000]);
    assert!(matches!(
        endless.result,
        Err(ImapError::TooLarge("response line"))
    ));
    let huge = run(b"* 1 FETCH (UID 1 FLAGS () X {2147483648}\r\n".to_vec());
    assert!(matches!(huge.result, Err(ImapError::TooLarge("literal"))));
    assert!(huge.peak_buffer <= limits.max_response + 64 * 1024);
}

// ---- the acceptance rule of the header read (spec 05 section 6.3, contradiction 3 of section 20) ----

fn header_run(data: &str, chunk: usize, hi: u32) -> Transcript {
    run(TAG, range(1, hi), &scenario(data.as_bytes(), chunk))
}

#[test]
fn a_flags_only_update_is_skipped_by_the_header_read_inside_the_window() {
    let full = |uid: u32| {
        format!(
            "* {uid} FETCH (UID {uid} RFC822.SIZE 10 FLAGS () X-GM-LABELS () BODY[HEADER.FIELDS (FROM TO DATE)] {{9}}\r\nFrom: a\r\n)\r\n"
        )
    };
    let mut data = String::new();
    data.push_str(&full(1));
    data.push_str("* 9 FETCH (UID 2 FLAGS (\\Seen) MODSEQ (77))\r\n");
    data.push_str("* 9 FETCH (UID 3 FLAGS () X-GM-LABELS (\\Inbox) MODSEQ (78))\r\n");
    data.push_str("* 9 FETCH (UID 4 MODSEQ (79))\r\n");
    data.push_str("* 9 FETCH (UID 5 RFC822.SIZE 10 MODSEQ (80))\r\n");
    data.push_str("* 9 FETCH (UID 6 BODY[HEADER.FIELDS (FROM TO DATE)] NIL)\r\n");
    data.push_str(&full(7));
    // A size and a NIL header section make a message (a header that could not be read).
    data.push_str(
        "* 9 FETCH (UID 8 RFC822.SIZE 10 BODY[HEADER.FIELDS (FROM TO DATE)] NIL MODSEQ (81))\r\n",
    );
    data.push_str(&format!("{TAG} OK Success\r\n"));
    for chunk in [1, 13, 4096] {
        let t = header_run(&data, chunk, 100);
        let uids: Vec<u32> = t.messages.iter().map(|m| m.uid).collect();
        assert_eq!(uids, [1, 7, 8], "chunk {chunk}");
        assert!(t.messages.iter().all(|m| m.size == 10));
        let summary = t.result.unwrap();
        assert_eq!((summary.accepted, summary.skipped), (3, 5));
    }
}

// ---- proptests ----

/// One generated change: what a server may send for a message that changed.
#[derive(Clone, Debug)]
struct Spec {
    uid: u32,
    flags: Option<u8>,
    labels: Option<Vec<String>>,
    modseq: Option<u64>,
    /// A rotation of the item order.
    order: u8,
}

fn spec_strategy() -> impl Strategy<Value = Spec> {
    (
        1_u32..=100_000,
        proptest::option::of(0_u8..32),
        proptest::option::of(proptest::collection::vec(
            "[A-Za-z][A-Za-z0-9 ]{0,12}",
            0..5,
        )),
        proptest::option::of(0_u64..=(1 << 53) - 1),
        0_u8..3,
    )
        .prop_filter("at least one of flags or labels", |(_, f, l, _, _)| {
            f.is_some() || l.is_some()
        })
        .prop_map(|(uid, flags, labels, modseq, order)| Spec {
            uid,
            flags,
            labels,
            modseq,
            order,
        })
}

fn render(spec: &Spec) -> String {
    const NAMES: [&str; 5] = ["\\Seen", "\\Answered", "\\Flagged", "\\Draft", "\\Deleted"];
    let mut items = vec![format!("UID {}", spec.uid)];
    if let Some(bits) = spec.flags {
        let names: Vec<&str> = NAMES
            .iter()
            .enumerate()
            .filter(|(i, _)| bits & (1 << i) != 0)
            .map(|(_, n)| *n)
            .collect();
        items.push(format!("FLAGS ({})", names.join(" ")));
    }
    if let Some(labels) = &spec.labels {
        let quoted: Vec<String> = labels.iter().map(|l| format!("\"{l}\"")).collect();
        items.push(format!("X-GM-LABELS ({})", quoted.join(" ")));
    }
    if let Some(m) = spec.modseq {
        items.push(format!("MODSEQ ({m})"));
    }
    let by = usize::from(spec.order) % items.len();
    items.rotate_left(by);
    format!("* 1 FETCH ({})\r\n", items.join(" "))
}

proptest! {
    /// A generated answer, in any item order and any chunking, comes back field by field and in order.
    #[test]
    fn generated_answers_round_trip_in_any_chunking(
        specs in proptest::collection::vec(spec_strategy(), 0..40),
        chunk in 1_usize..200,
    ) {
        let mut data = String::from("* 3 EXISTS\r\n");
        for spec in &specs {
            data.push_str(&render(spec));
        }
        data.push_str(&format!("{TAG} OK Success\r\n"));
        let run = changes(data.as_bytes(), chunk, 1, 100_000);
        let summary = run.result.as_ref().unwrap();
        prop_assert_eq!((summary.accepted as usize, summary.skipped), (specs.len(), 0));
        prop_assert_eq!(summary.bytes, data.len() as u64);
        for (got, want) in run.changes.iter().zip(&specs) {
            prop_assert_eq!(got.uid, want.uid);
            prop_assert_eq!(got.modseq, want.modseq);
            prop_assert_eq!(got.flags.map(FetchFlags::bits), want.flags);
            prop_assert_eq!(&got.labels, &want.labels);
        }
    }

    /// Arbitrary bytes never panic, and chunking changes nothing.
    #[test]
    fn arbitrary_bytes_never_panic_and_chunking_changes_nothing(
        data in proptest::collection::vec(any::<u8>(), 0..600),
        chunk in 1_usize..64,
    ) {
        let mut s = Scenario::new(data.clone());
        s.end = End::Eof;
        s.chunk_sizes = vec![1 << 20];
        let whole = digest(&run_changes(TAG, range(1, 1000), &s));
        s.chunk_sizes = vec![chunk];
        prop_assert_eq!(digest(&run_changes(TAG, range(1, 1000), &s)), whole);
    }

    /// FETCH-shaped noise delivers only valid, in-window, non-empty updates.
    #[test]
    fn fetch_shaped_noise_delivers_only_valid_updates(
        lines in proptest::collection::vec(
            "\\* [0-9]{1,3} FETCH \\((UID [0-9]{1,6}|FLAGS \\(\\\\?[A-Za-z]{0,6}\\)|X-GM-LABELS \\(\\)|MODSEQ \\([0-9a-z]{1,18}\\)| ){0,6}\\)",
            0..30,
        ),
    ) {
        let mut data = String::new();
        for line in &lines {
            data.push_str(line);
            data.push_str("\r\n");
        }
        data.push_str(&format!("{TAG} OK Success\r\n"));
        let run = changes(data.as_bytes(), 17, 1, 1000);
        for c in &run.changes {
            prop_assert!((1..=1000).contains(&c.uid));
            prop_assert!(c.flags.is_some() || c.labels.is_some());
            prop_assert!(c.modseq.is_none_or(|m| m < (1 << 53)));
        }
    }
}
