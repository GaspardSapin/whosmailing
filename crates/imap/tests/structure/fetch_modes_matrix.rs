//! The three `FETCH` loops of the reader against each kind of response (spec 06 section 6.3): the acceptance rule is
//! per loop, so a response that one loop accepts is not mistaken for another kind by the others.
//!
//! Rows are the kinds of response a connection may carry (a header response, a structure response, an
//! unsolicited flags update, a changes response, a structure response with a tolerated `FLAGS`), columns the
//! loop that reads them (`fetch`, `changes`, `structure`). Each cell is the list of accepted UIDs.

use whosmailing_imap::fetch_harness::{Scenario, run, run_changes, run_ids, run_structure};
use whosmailing_imap::{UidRange, UidSet};

const TAG: &str = "A0013";
const TEXT: &str =
    "(\"TEXT\" \"PLAIN\" (\"CHARSET\" \"UTF-8\") NIL NIL \"7BIT\" 120 4 NIL NIL NIL NIL)";

fn range() -> UidRange {
    UidRange::new(1, 1000).unwrap()
}

/// `(name, response)`: every kind, each with UID 10.
fn kinds() -> Vec<(&'static str, String)> {
    vec![
        (
            "header",
            "* 1 FETCH (UID 10 RFC822.SIZE 100 INTERNALDATE \"17-Jul-2024 02:44:25 -0700\" FLAGS (\\Seen) X-GM-LABELS (\\Inbox) BODY[HEADER.FIELDS (FROM TO DATE)] {9}\r\nFrom: a\r\n)\r\n"
                .to_owned(),
        ),
        (
            "structure",
            format!("* 1 FETCH (UID 10 BODYSTRUCTURE {TEXT})\r\n"),
        ),
        (
            "structure+modseq",
            format!("* 1 FETCH (UID 10 BODYSTRUCTURE {TEXT} MODSEQ (5))\r\n"),
        ),
        (
            "unsolicited flags",
            "* 1 FETCH (UID 10 FLAGS (\\Seen) MODSEQ (77))\r\n".to_owned(),
        ),
        (
            "unsolicited labels",
            "* 1 FETCH (UID 10 X-GM-LABELS (\\Inbox) MODSEQ (77))\r\n".to_owned(),
        ),
        (
            "changes",
            "* 1 FETCH (UID 10 FLAGS (\\Seen) X-GM-LABELS (\\Inbox) MODSEQ (78))\r\n".to_owned(),
        ),
        (
            "modseq only",
            "* 1 FETCH (UID 10 MODSEQ (79))\r\n".to_owned(),
        ),
        (
            "uid only",
            "* 1 FETCH (UID 10)\r\n".to_owned(),
        ),
    ]
}

fn transcript(response: &str) -> Vec<u8> {
    format!("* 5 EXISTS\r\n{response}{TAG} OK Success\r\n").into_bytes()
}

fn scenario(response: &str, chunk: usize) -> Scenario {
    let mut s = Scenario::new(transcript(response));
    s.chunk_sizes = vec![chunk];
    s
}

fn by_fetch(response: &str, chunk: usize) -> Vec<u32> {
    run(TAG, range(), &scenario(response, chunk))
        .messages
        .iter()
        .map(|m| m.uid)
        .collect()
}

fn by_changes(response: &str, chunk: usize) -> Vec<u32> {
    run_changes(TAG, range(), &scenario(response, chunk))
        .changes
        .iter()
        .map(|m| m.uid)
        .collect()
}

fn by_structure(response: &str, chunk: usize) -> Vec<u32> {
    run_structure(TAG, range(), &scenario(response, chunk))
        .messages
        .iter()
        .map(|m| m.uid)
        .collect()
}

#[test]
fn each_loop_accepts_exactly_its_own_kind() {
    // (kind, fetch accepts, changes accepts, structure accepts). The changes read also takes a header response:
    // it carries flags and labels, and a connection never mixes the two commands (spec 05 section 6.3).
    let expected: &[(&str, bool, bool, bool)] = &[
        ("header", true, true, false),
        ("structure", false, false, true),
        ("structure+modseq", false, false, true),
        ("unsolicited flags", false, true, false),
        ("unsolicited labels", false, true, false),
        ("changes", false, true, false),
        ("modseq only", false, false, false),
        ("uid only", false, false, false),
    ];
    for (name, response) in kinds() {
        let (_, fetch, changes, structure) = *expected
            .iter()
            .find(|(n, ..)| *n == name)
            .unwrap_or_else(|| panic!("{name}"));
        for chunk in [1, 13, 4096] {
            for (loop_name, got, accepts) in [
                ("fetch", by_fetch(&response, chunk), fetch),
                ("changes", by_changes(&response, chunk), changes),
                ("structure", by_structure(&response, chunk), structure),
            ] {
                let want: &[u32] = if accepts { &[10] } else { &[] };
                assert_eq!(got, want, "{name} through {loop_name}, chunk {chunk}");
            }
        }
    }
}

#[test]
fn a_structure_response_with_flags_is_the_one_known_overlap() {
    // `FLAGS` is tolerated next to the structure, so a changes read would take such a response; the attachments
    // pass never sends a changes command, and the sync never sends a structure command. The overlap is
    // recorded here so that a change of either rule is deliberate.
    let response = format!("* 1 FETCH (UID 10 FLAGS (\\Seen) BODYSTRUCTURE {TEXT})\r\n");
    assert_eq!(by_structure(&response, 4096), [10]);
    assert_eq!(by_changes(&response, 4096), [10]);
    assert!(by_fetch(&response, 4096).is_empty());
}

#[test]
fn a_mixed_transcript_is_sorted_by_each_loop() {
    let mut response = String::new();
    for (_, r) in kinds() {
        response.push_str(&r.replace("UID 10", "UID 20"));
    }
    // One response of each kind, all with UID 20: the structure loop keeps the first it accepts and skips the
    // repeats (strictly increasing UIDs), the header loop the same.
    assert_eq!(by_structure(&response, 4096), [20]);
    assert_eq!(by_fetch(&response, 4096), [20]);
    assert_eq!(by_changes(&response, 4096).len(), 4);
}

#[test]
fn skipped_responses_are_counted_per_loop() {
    let data = {
        let mut r = String::new();
        for (_, k) in kinds() {
            r.push_str(&k);
        }
        transcript(&r)
    };
    let s = Scenario::new(data);
    let structure = run_structure(TAG, range(), &s).result.unwrap();
    assert_eq!((structure.accepted, structure.skipped), (1, 7));
    let fetch = run(TAG, range(), &s).result.unwrap();
    assert_eq!((fetch.accepted, fetch.skipped), (1, 7));
}

fn by_ids(response: &str, chunk: usize) -> Vec<(u32, bool, bool)> {
    let wanted = UidSet::from_sorted(&[10]).unwrap();
    run_ids(TAG, &wanted, &scenario(response, chunk))
        .records
        .iter()
        .map(|r| (r.uid, r.flagged, r.draft))
        .collect()
}

#[test]
fn the_ids_loop_reads_a_draft_and_the_other_loops_do_not_take_its_response() {
    // Spec 07 section 6.3: a draft, a draft that is also starred, a lower-case `\draft` (the ids answer carries
    // `X-GM-MSGID`, so the header and structure loops skip it; a changes read is a different command).
    for (name, flags, flagged, draft) in [
        ("draft", "\\Draft", false, true),
        ("draft and starred", "\\Flagged \\Draft", true, true),
        ("lower-case draft", "\\draft", false, true),
        ("starred only", "\\Flagged", true, false),
    ] {
        let response = format!("* 1 FETCH (UID 10 X-GM-MSGID 77 FLAGS ({flags}))\r\n");
        for chunk in [1, 13, 4096] {
            assert_eq!(
                by_ids(&response, chunk),
                [(10, flagged, draft)],
                "{name}, chunk {chunk}"
            );
            assert!(
                by_fetch(&response, chunk).is_empty(),
                "{name} through fetch"
            );
            assert!(
                by_structure(&response, chunk).is_empty(),
                "{name} through structure"
            );
        }
    }
}

#[test]
fn the_ids_loop_accepts_only_a_response_with_an_id_and_flags() {
    // The ids column of the matrix: only the answer shape of its own command is accepted.
    for (name, response) in kinds() {
        let got = by_ids(&response, 4096);
        assert!(got.is_empty(), "{name} must not be an id record: {got:?}");
    }
    let own = "* 1 FETCH (UID 10 X-GM-MSGID 77 FLAGS (\\Seen) MODSEQ (5))\r\n";
    assert_eq!(by_ids(own, 4096), [(10, false, false)]);
}
