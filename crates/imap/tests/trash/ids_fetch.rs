//! The ids read of the Trash move on byte fixtures (spec 07 sections 6.3, 6.4 and 16, row `imap`): golden Gmail-shaped
//! answers of `UID FETCH <set> (UID X-GM-MSGID FLAGS)` through `whosmailing_imap::fetch_harness` (no server, no
//! socket), the same result for every chunking, the acceptance rule of the `ids` loop (UID inside the set and not
//! repeated, `X-GM-MSGID` of 1 to 20 digits that fits `u64`, a `FLAGS` list of at most 32 entries of at most 64
//! bytes), every response kind through the loops (the acceptance rule is per loop), hostile transcripts, and
//! proptests over generated answers and arbitrary bytes.

use std::time::Duration;

use proptest::prelude::*;
use whosmailing_imap::fetch_harness::{
    End, IdsTranscript, Scenario, run, run_changes, run_ids, run_ids_count, run_structure,
};
use whosmailing_imap::{IdRecord, ImapError, Limits, UidRange, UidSet};

const TAG: &str = "A0021";

fn set(uids: &[u32]) -> UidSet {
    UidSet::from_sorted(uids).unwrap()
}

fn scenario(data: &[u8], chunk: usize) -> Scenario {
    let mut scenario = Scenario::new(data.to_vec());
    scenario.chunk_sizes = vec![chunk];
    scenario
}

fn ids(data: &[u8], chunk: usize, wanted: &UidSet) -> IdsTranscript {
    run_ids(TAG, wanted, &scenario(data, chunk))
}

fn record(uid: u32, gm_msgid: u64, flagged: bool, seen: bool) -> IdRecord {
    IdRecord {
        uid,
        gm_msgid,
        flagged,
        seen,
        draft: false,
    }
}

fn draft_record(uid: u32, gm_msgid: u64, flagged: bool, seen: bool) -> IdRecord {
    IdRecord {
        draft: true,
        ..record(uid, gm_msgid, flagged, seen)
    }
}

/// A comparable summary of a run (errors are compared by their text: `ImapError` is not `PartialEq`).
fn digest(t: &IdsTranscript) -> (Vec<IdRecord>, String) {
    (t.records.clone(), format!("{:?}", t.result))
}

/// What Gmail answers to a verification read after `ENABLE CONDSTORE`: unsolicited lines, one response per message
/// with the items in Gmail's own order, then the tagged completion.
fn gmail_transcript() -> Vec<u8> {
    let mut out = String::new();
    out.push_str("* 14 EXISTS\r\n* OK [HIGHESTMODSEQ 91300] hello\r\n");
    // 1. Gmail's order: UID, X-GM-MSGID, FLAGS.
    out.push_str("* 1 FETCH (UID 4001 X-GM-MSGID 1790000000000000001 FLAGS (\\Seen))\r\n");
    // 2. Starred, with a keyword, and a MODSEQ.
    out.push_str(
        "* 2 FETCH (UID 4005 X-GM-MSGID 1790000000000000002 FLAGS (\\Seen \\Flagged $Forwarded) MODSEQ (91235))\r\n",
    );
    // 3. Another order, an empty flag list.
    out.push_str("* 3 FETCH (FLAGS () X-GM-MSGID 1790000000000000003 UID 4010)\r\n");
    // 4. Unsolicited: another message of the mailbox, outside the set; an EXPUNGE in between.
    out.push_str("* 3 EXPUNGE\r\n");
    out.push_str("* 4 FETCH (UID 9999 X-GM-MSGID 5 FLAGS (\\Seen) MODSEQ (91236))\r\n");
    // 5. An unsolicited flags update of a message of the set: no X-GM-MSGID, so not an id record.
    out.push_str("* 5 FETCH (UID 4020 FLAGS (\\Flagged) MODSEQ (91237))\r\n");
    // 6. The last one.
    out.push_str("* 5 FETCH (UID 4020 X-GM-MSGID 1790000000000000004 FLAGS (\\Draft))\r\n");
    out.push_str(&format!("{TAG} OK Success\r\n"));
    out.into_bytes()
}

fn wanted() -> UidSet {
    set(&[4001, 4005, 4010, 4020, 4021])
}

#[test]
fn a_gmail_transcript_is_read_record_by_record() {
    let t = ids(&gmail_transcript(), 4096, &wanted());
    assert_eq!(
        t.records,
        [
            record(4001, 1_790_000_000_000_000_001, false, true),
            record(4005, 1_790_000_000_000_000_002, true, true),
            record(4010, 1_790_000_000_000_000_003, false, false),
            draft_record(4020, 1_790_000_000_000_000_004, false, false),
        ]
    );
    let summary = t.result.unwrap();
    assert_eq!((summary.accepted, summary.skipped), (4, 2));
    assert_eq!(summary.bytes, gmail_transcript().len() as u64);
    assert!(!t.stopped_early);
}

#[test]
fn the_draft_atom_gives_a_draft_record_for_every_chunking() {
    // A draft, a draft that is also starred, a lower-case `\draft`, a keyword that only looks like one, and a
    // message with no draft flag at all (spec 07 section 6.3).
    let data = format!(
        "* 1 FETCH (UID 1 X-GM-MSGID 11 FLAGS (\\Draft))\r\n\
         * 2 FETCH (UID 2 X-GM-MSGID 12 FLAGS (\\Seen \\Flagged \\Draft $Forwarded))\r\n\
         * 3 FETCH (uid 3 x-gm-msgid 13 flags (\\draft))\r\n\
         * 4 FETCH (UID 4 X-GM-MSGID 14 FLAGS (\\Drafts $Draft))\r\n\
         * 5 FETCH (UID 5 X-GM-MSGID 15 FLAGS (\\Seen))\r\n\
         {TAG} OK done\r\n"
    );
    let want = [
        draft_record(1, 11, false, false),
        draft_record(2, 12, true, true),
        draft_record(3, 13, false, false),
        record(4, 14, false, false),
        record(5, 15, false, true),
    ];
    for chunk in [1, 2, 7, 64, 4096] {
        let t = ids(data.as_bytes(), chunk, &set(&[1, 2, 3, 4, 5]));
        assert_eq!(t.records, want, "chunk {chunk}");
        assert_eq!(t.result.unwrap().skipped, 0);
    }
}

#[test]
fn a_server_that_never_sends_draft_reads_as_not_a_draft() {
    let data = format!("* 1 FETCH (UID 1 X-GM-MSGID 11 FLAGS (\\Seen))\r\n{TAG} OK done\r\n");
    let t = ids(data.as_bytes(), 4096, &set(&[1]));
    assert!(!t.records[0].draft);
}

#[test]
fn every_chunking_gives_the_same_result() {
    let data = gmail_transcript();
    let whole = digest(&ids(&data, 1 << 20, &wanted()));
    for chunk in [1, 2, 3, 5, 7, 16, 63, 64, 65, 255, 4096] {
        assert_eq!(
            digest(&ids(&data, chunk, &wanted())),
            whole,
            "chunk {chunk}"
        );
    }
}

#[test]
fn a_repeated_uid_is_delivered_once_and_the_first_wins() {
    let data = format!(
        "* 1 FETCH (UID 7 X-GM-MSGID 100 FLAGS (\\Seen))\r\n\
         * 2 FETCH (UID 7 X-GM-MSGID 200 FLAGS ())\r\n\
         * 3 FETCH (UID 8 X-GM-MSGID 300 FLAGS ())\r\n\
         {TAG} OK done\r\n"
    );
    let t = ids(data.as_bytes(), 4096, &set(&[7, 8]));
    assert_eq!(
        t.records,
        [record(7, 100, false, true), record(8, 300, false, false)]
    );
    assert_eq!(t.result.unwrap().skipped, 1);
}

#[test]
fn a_uid_between_the_members_of_the_set_is_not_one() {
    let data = format!(
        "* 1 FETCH (UID 6 X-GM-MSGID 1 FLAGS ())\r\n\
         * 2 FETCH (UID 5 X-GM-MSGID 2 FLAGS ())\r\n\
         * 3 FETCH (UID 13 X-GM-MSGID 3 FLAGS ())\r\n\
         * 4 FETCH (UID 12 X-GM-MSGID 4 FLAGS ())\r\n\
         {TAG} OK done\r\n"
    );
    let t = ids(data.as_bytes(), 4096, &set(&[5, 9, 10, 11, 12]));
    assert_eq!(
        t.records.iter().map(|r| r.uid).collect::<Vec<_>>(),
        [5, 12],
        "arrival order, members only"
    );
}

#[test]
fn the_acceptance_rule_item_by_item() {
    let flood: String = (0..33).map(|i| format!("$k{i} ")).collect();
    let flood_response = format!("* 1 FETCH (UID 7 X-GM-MSGID 9 FLAGS ({flood}\\Flagged))\r\n");
    let flags_32 = (0..32)
        .map(|i| format!("$k{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let at_cap = format!("* 1 FETCH (UID 7 X-GM-MSGID 9 FLAGS ({flags_32}))\r\n");
    let flag_64 = "k".repeat(64);
    let flag_65 = "k".repeat(65);
    let long_ok = format!("* 1 FETCH (UID 7 X-GM-MSGID 9 FLAGS ({flag_64}))\r\n");
    let long_bad = format!("* 1 FETCH (UID 7 X-GM-MSGID 9 FLAGS ({flag_65}))\r\n");
    let cases: Vec<(&str, String, bool)> = vec![
        (
            "plain",
            "* 1 FETCH (UID 7 X-GM-MSGID 9 FLAGS ())\r\n".into(),
            true,
        ),
        (
            "20 digit id",
            "* 1 FETCH (UID 7 X-GM-MSGID 18446744073709551614 FLAGS ())\r\n".into(),
            true,
        ),
        (
            "saturating id",
            "* 1 FETCH (UID 7 X-GM-MSGID 18446744073709551615 FLAGS ())\r\n".into(),
            false,
        ),
        (
            "id over u64",
            "* 1 FETCH (UID 7 X-GM-MSGID 18446744073709551616 FLAGS ())\r\n".into(),
            false,
        ),
        (
            "21 digit id",
            "* 1 FETCH (UID 7 X-GM-MSGID 100000000000000000000 FLAGS ())\r\n".into(),
            false,
        ),
        (
            "NIL id",
            "* 1 FETCH (UID 7 X-GM-MSGID NIL FLAGS ())\r\n".into(),
            false,
        ),
        (
            "signed id",
            "* 1 FETCH (UID 7 X-GM-MSGID -9 FLAGS ())\r\n".into(),
            false,
        ),
        (
            "no id",
            "* 1 FETCH (UID 7 FLAGS (\\Seen))\r\n".into(),
            false,
        ),
        (
            "no flags",
            "* 1 FETCH (UID 7 X-GM-MSGID 9)\r\n".into(),
            false,
        ),
        (
            "FLAGS NIL",
            "* 1 FETCH (UID 7 X-GM-MSGID 9 FLAGS NIL)\r\n".into(),
            false,
        ),
        (
            "no uid",
            "* 1 FETCH (X-GM-MSGID 9 FLAGS ())\r\n".into(),
            false,
        ),
        (
            "uid zero",
            "* 1 FETCH (UID 0 X-GM-MSGID 9 FLAGS ())\r\n".into(),
            false,
        ),
        (
            "repeated id",
            "* 1 FETCH (UID 7 X-GM-MSGID 9 X-GM-MSGID 9 FLAGS ())\r\n".into(),
            false,
        ),
        (
            "repeated flags",
            "* 1 FETCH (UID 7 X-GM-MSGID 9 FLAGS () FLAGS ())\r\n".into(),
            false,
        ),
        (
            "repeated uid",
            "* 1 FETCH (UID 7 UID 7 X-GM-MSGID 9 FLAGS ())\r\n".into(),
            false,
        ),
        (
            "modseq ignored",
            "* 1 FETCH (UID 7 X-GM-MSGID 9 FLAGS () MODSEQ (9007199254740991))\r\n".into(),
            true,
        ),
        (
            "modseq huge and repeated (an unknown item is skipped)",
            "* 1 FETCH (UID 7 X-GM-MSGID 9 FLAGS () MODSEQ (99999999999999999999) MODSEQ (1))\r\n"
                .into(),
            true,
        ),
        (
            "unknown item",
            "* 1 FETCH (UID 7 X-GM-THRID 5 X-GM-MSGID 9 FLAGS ())\r\n".into(),
            true,
        ),
        (
            "unknown list item",
            "* 1 FETCH (UID 7 X-FOO (a (b c) \"d\") X-GM-MSGID 9 FLAGS ())\r\n".into(),
            true,
        ),
        (
            "8 items",
            "* 1 FETCH (UID 7 X-GM-MSGID 9 FLAGS () A 1 B 2 C 3 D 4 E 5)\r\n".into(),
            true,
        ),
        (
            "9 items",
            "* 1 FETCH (UID 7 X-GM-MSGID 9 FLAGS () A 1 B 2 C 3 D 4 E 5 F 6)\r\n".into(),
            false,
        ),
        ("32 flags", at_cap, true),
        ("33 flags", flood_response, false),
        ("64 byte flag", long_ok, true),
        ("65 byte flag", long_bad, false),
        (
            "trailing bytes",
            "* 1 FETCH (UID 7 X-GM-MSGID 9 FLAGS ()) x\r\n".into(),
            false,
        ),
        (
            "unclosed",
            "* 1 FETCH (UID 7 X-GM-MSGID 9 FLAGS ()\r\n".into(),
            false,
        ),
        (
            "lower case items",
            "* 1 FETCH (uid 7 x-gm-msgid 9 flags (\\seen \\FLAGGED))\r\n".into(),
            true,
        ),
        (
            "body section",
            "* 1 FETCH (UID 7 X-GM-MSGID 9 FLAGS () BODY[] {3}\r\nabc)\r\n".into(),
            false,
        ),
    ];
    for (name, response, accepted) in cases {
        let data = format!("{response}{TAG} OK done\r\n");
        for chunk in [1, 9, 4096] {
            let t = ids(data.as_bytes(), chunk, &set(&[7]));
            assert!(t.result.is_ok(), "{name}: {:?}", t.result);
            assert_eq!(!t.records.is_empty(), accepted, "{name} (chunk {chunk})");
        }
    }
    let t = ids(
        "* 1 FETCH (uid 7 x-gm-msgid 9 flags (\\seen \\FLAGGED))\r\nA0021 OK done\r\n".as_bytes(),
        4096,
        &set(&[7]),
    );
    assert_eq!(t.records, [record(7, 9, true, true)]);
    assert!(!t.records[0].draft);
}

/// One response of every kind a connection may carry, each with UID 10.
fn kinds() -> Vec<(&'static str, String, bool)> {
    const TEXT: &str =
        "(\"TEXT\" \"PLAIN\" (\"CHARSET\" \"UTF-8\") NIL NIL \"7BIT\" 120 4 NIL NIL NIL NIL)";
    vec![
        (
            "header (scan fetch, with ids)",
            "* 1 FETCH (UID 10 RFC822.SIZE 100 INTERNALDATE \"17-Jul-2024 02:44:25 -0700\" FLAGS (\\Seen) X-GM-LABELS (\\Inbox) X-GM-MSGID 77 X-GM-THRID 78 BODY[HEADER.FIELDS (FROM TO DATE)] {9}\r\nFrom: a\r\n)\r\n"
                .to_owned(),
            false,
        ),
        (
            "structure",
            format!("* 1 FETCH (UID 10 BODYSTRUCTURE {TEXT})\r\n"),
            false,
        ),
        (
            "unsolicited flags",
            "* 1 FETCH (UID 10 FLAGS (\\Seen) MODSEQ (77))\r\n".to_owned(),
            false,
        ),
        (
            "unsolicited labels",
            "* 1 FETCH (UID 10 X-GM-LABELS (\\Inbox) MODSEQ (77))\r\n".to_owned(),
            false,
        ),
        (
            "changes",
            "* 1 FETCH (UID 10 FLAGS (\\Seen) X-GM-LABELS (\\Inbox) MODSEQ (78))\r\n".to_owned(),
            false,
        ),
        ("modseq only", "* 1 FETCH (UID 10 MODSEQ (79))\r\n".to_owned(), false),
        ("uid only", "* 1 FETCH (UID 10)\r\n".to_owned(), false),
        (
            "ids",
            "* 1 FETCH (UID 10 X-GM-MSGID 77 FLAGS (\\Seen))\r\n".to_owned(),
            true,
        ),
        (
            "ids+modseq",
            "* 1 FETCH (UID 10 X-GM-MSGID 77 FLAGS (\\Seen) MODSEQ (5))\r\n".to_owned(),
            true,
        ),
    ]
}

#[test]
fn only_an_ids_response_is_accepted_by_the_ids_loop() {
    for (name, response, accepted) in kinds() {
        let data = format!("* 5 EXISTS\r\n{response}{TAG} OK Success\r\n");
        for chunk in [1, 7, 4096] {
            let t = ids(data.as_bytes(), chunk, &set(&[10]));
            assert_eq!(
                t.records.len(),
                usize::from(accepted),
                "{name} chunk {chunk}"
            );
            assert_eq!(t.result.unwrap().skipped, u32::from(!accepted), "{name}");
        }
    }
}

#[test]
fn the_other_loops_do_not_take_an_ids_response_for_their_own_kind() {
    // The header loop needs a size and a header section, the structure loop a structure: an ids response is neither.
    let data = format!("* 1 FETCH (UID 10 X-GM-MSGID 77 FLAGS (\\Seen))\r\n{TAG} OK Success\r\n");
    let range = UidRange::new(1, 1000).unwrap();
    let header = run(TAG, range, &scenario(data.as_bytes(), 4096));
    assert!(header.messages.is_empty());
    let structure = run_structure(TAG, range, &scenario(data.as_bytes(), 4096));
    assert!(structure.messages.is_empty());
    // The changes loop reads any response with flags (a different command: it never sees this answer).
    let changes = run_changes(TAG, range, &scenario(data.as_bytes(), 4096));
    assert_eq!(changes.changes.len(), 1);
}

#[test]
fn the_callback_can_stop_the_command() {
    let mut s = scenario(&gmail_transcript(), 4096);
    s.stop_after = Some(2);
    let t = run_ids(TAG, &wanted(), &s);
    assert_eq!(t.records.len(), 2);
    assert!(t.stopped_early);
}

#[test]
fn tagged_statuses_map_to_typed_errors() {
    for (line, expected) in [
        ("A0021 NO [THROTTLED] slow down\r\n", "Throttled"),
        ("A0021 NO [UNAVAILABLE] x\r\n", "Throttled"),
        ("A0021 NO [AUTHENTICATIONFAILED] x\r\n", "AuthRejected"),
        ("A0021 NO nope\r\n", "Protocol(\"FETCH refused\")"),
        ("A0021 BAD what\r\n", "Protocol(\"FETCH refused\")"),
        ("* BYE going away\r\n", "ServerBye"),
        (
            "+ send more\r\n",
            "Protocol(\"unexpected continuation request\")",
        ),
    ] {
        let t = ids(line.as_bytes(), 4096, &set(&[1]));
        assert_eq!(format!("{:?}", t.result.unwrap_err()), expected, "{line}");
    }
}

#[test]
fn a_cut_or_silent_answer_is_a_typed_error_and_delivered_records_stay_delivered() {
    let mut data = gmail_transcript();
    data.truncate(data.len() - 30);
    let t = ids(&data, 4096, &wanted());
    assert!(
        matches!(t.result, Err(ImapError::Network(_))),
        "{:?}",
        t.result
    );
    assert_eq!(t.records.len(), 3);

    let mut s = scenario(&gmail_transcript()[..40], 4096);
    s.end = End::Stall;
    s.idle = Duration::from_millis(50);
    let t = run_ids(TAG, &wanted(), &s);
    assert!(
        matches!(t.result, Err(ImapError::Timeout { op: "command" })),
        "{:?}",
        t.result
    );
}

#[test]
fn bounds_are_checked_before_the_bytes_arrive() {
    let limits = Limits {
        max_line: 1000,
        max_literal: 5000,
        max_response: 8000,
        max_mailboxes: 10,
    };
    let run_with = |data: Vec<u8>| {
        let mut s = Scenario::new(data);
        s.limits = limits;
        s.end = End::Stall;
        s.idle = Duration::from_millis(200);
        run_ids(TAG, &set(&[1]), &s).result.map(|_| ())
    };
    let huge = run_with(b"* 1 FETCH (UID 1 X-GM-MSGID 2 FLAGS () X {2147483648}\r\n".to_vec());
    assert!(
        matches!(huge, Err(ImapError::TooLarge("literal"))),
        "{huge:?}"
    );
    let line = run_with(vec![b'x'; 5000]);
    assert!(
        matches!(line, Err(ImapError::TooLarge("response line"))),
        "{line:?}"
    );
    let mut chain = Vec::new();
    for _ in 0..3 {
        chain.extend_from_slice(b"* 1 FETCH (UID 1 X {4000}\r\n");
        chain.extend_from_slice(&[b'a'; 4000]);
    }
    let chain = run_with(chain);
    assert!(
        matches!(chain, Err(ImapError::TooLarge("response"))),
        "{chain:?}"
    );
}

#[test]
fn hostile_lists_cost_a_skip_not_a_failure() {
    // 16,000 nested parentheses and a 200,000-parenthesis item are skipped, never a panic or an error.
    let deep = format!("{}{}", "(".repeat(16_000), ")".repeat(16_000));
    let wide = format!("({})", "(".repeat(200_000));
    let long_value = format!("({})", "a ".repeat(3_000));
    let data = format!(
        "* 1 FETCH (UID 1 X-GM-MSGID 2 FLAGS () X {deep})\r\n\
         * 2 FETCH (UID 1 X-GM-MSGID 2 FLAGS () X {wide})\r\n\
         * 3 FETCH (UID 1 X-GM-MSGID 2 FLAGS () X {long_value})\r\n\
         * 4 FETCH (UID 1 X-GM-MSGID 2 FLAGS ())\r\n\
         {TAG} OK done\r\n"
    );
    let t = ids(data.as_bytes(), 4096, &set(&[1]));
    let summary = t.result.unwrap();
    assert_eq!((summary.accepted, summary.skipped), (1, 3));
    assert_eq!(t.records, [record(1, 2, false, false)]);
}

#[test]
fn the_response_cap_follows_the_set() {
    let wanted = set(&[5]);
    let mut data = String::new();
    for _ in 0..1_100 {
        data.push_str("* 1 FETCH (UID 5 X-GM-MSGID 1 FLAGS ())\r\n");
    }
    data.push_str(&format!("{TAG} OK done\r\n"));
    let t = ids(data.as_bytes(), 4096, &wanted);
    assert_eq!(t.records.len(), 1);
    let summary = t.result.unwrap();
    assert_eq!((summary.accepted, summary.skipped), (1, 1_099));
}

#[test]
fn a_full_500_uid_answer_reads_in_one_pass() {
    let uids: Vec<u32> = (0..500).map(|n| 1_000 + n * 3).collect();
    let mut data = String::new();
    for (i, uid) in uids.iter().enumerate() {
        data.push_str(&format!(
            "* {} FETCH (UID {uid} X-GM-MSGID {} FLAGS ({}))\r\n",
            i + 1,
            9_000_000_000_000_000_000_u64 + i as u64,
            if i % 7 == 0 { "\\Flagged" } else { "\\Seen" }
        ));
    }
    data.push_str(&format!("{TAG} OK done\r\n"));
    let wanted = set(&uids);
    let t = ids(data.as_bytes(), 1024, &wanted);
    assert_eq!(t.records.len(), 500);
    assert!(
        t.records
            .iter()
            .enumerate()
            .all(|(i, r)| r.uid == uids[i] && r.flagged == (i % 7 == 0))
    );
    let (summary, checksum) =
        run_ids_count(TAG, &wanted, &scenario(data.as_bytes(), 4096)).unwrap();
    assert_eq!(summary.accepted, 500);
    assert_ne!(checksum, 0);
}

// ---- proptests ----

#[derive(Clone, Debug)]
struct Gen {
    uid: u32,
    msgid: u64,
    flags: Vec<&'static str>,
    order: usize,
    modseq: bool,
}

fn any_item() -> impl Strategy<Value = Gen> {
    (
        1_u32..2_000,
        1_u64..u64::MAX,
        prop::collection::vec(
            prop::sample::select(vec![
                "\\Seen",
                "\\Flagged",
                "\\Answered",
                "\\Draft",
                "$Forwarded",
            ]),
            0..5,
        ),
        0_usize..6,
        any::<bool>(),
    )
        .prop_map(|(uid, msgid, flags, order, modseq)| Gen {
            uid,
            msgid,
            flags,
            order,
            modseq,
        })
}

fn render(g: &Gen) -> String {
    let uid = format!("UID {}", g.uid);
    let id = format!("X-GM-MSGID {}", g.msgid);
    let flags = format!("FLAGS ({})", g.flags.join(" "));
    let mut items = match g.order {
        0 => vec![uid, id, flags],
        1 => vec![uid, flags, id],
        2 => vec![id, uid, flags],
        3 => vec![id, flags, uid],
        4 => vec![flags, uid, id],
        _ => vec![flags, id, uid],
    };
    if g.modseq {
        items.push("MODSEQ (9)".to_owned());
    }
    format!("* 1 FETCH ({})\r\n", items.join(" "))
}

proptest! {
    #[test]
    fn generated_answers_round_trip_in_any_chunking(
        responses in prop::collection::vec(any_item(), 0..40),
        chunk in 1_usize..300,
    ) {
        let mut data = String::from("* 7 EXISTS\r\n");
        for g in &responses {
            data.push_str(&render(g));
        }
        data.push_str(&format!("{TAG} OK Success\r\n"));
        let mut members: Vec<u32> = responses.iter().map(|g| g.uid).collect();
        members.sort_unstable();
        members.dedup();
        let wanted = set(if members.is_empty() { &[1] } else { &members });
        // The first response of each UID wins.
        let mut seen = std::collections::HashSet::new();
        let expected: Vec<IdRecord> = responses
            .iter()
            .filter(|g| seen.insert(g.uid))
            .map(|g| IdRecord {
                draft: g.flags.contains(&"\\Draft"),
                ..record(g.uid, g.msgid, g.flags.contains(&"\\Flagged"), g.flags.contains(&"\\Seen"))
            })
            .collect();
        let t = ids(data.as_bytes(), chunk, &wanted);
        prop_assert_eq!(&t.records, &expected);
        let summary = t.result.unwrap();
        prop_assert_eq!(summary.accepted as usize, expected.len());
        prop_assert_eq!(summary.skipped as usize, responses.len() - expected.len());
        prop_assert_eq!(summary.bytes, data.len() as u64);
    }

    #[test]
    fn arbitrary_bytes_never_panic_and_chunking_changes_nothing(
        bytes in prop::collection::vec(any::<u8>(), 0..400),
        chunk in 1_usize..64,
    ) {
        let wanted = set(&[1, 2, 3]);
        let mut with_end = bytes.clone();
        with_end.extend_from_slice(format!("\r\n{TAG} OK done\r\n").as_bytes());
        let whole = digest(&ids(&with_end, 1 << 20, &wanted));
        let chopped = digest(&ids(&with_end, chunk, &wanted));
        prop_assert_eq!(whole, chopped);
    }

    #[test]
    fn fetch_shaped_noise_delivers_only_members_with_an_id(
        parts in prop::collection::vec(
            prop::sample::select(vec![
                "UID 1", "UID 2", "UID 9", "UID 0", "X-GM-MSGID 5", "X-GM-MSGID", "FLAGS (\\Seen)", "FLAGS NIL",
                "FLAGS (", ")", "(", "MODSEQ (4)", "X-GM-LABELS (a b)", "BODY[] NIL", "{3}\r\nabc", "NIL",
            ]),
            0..8,
        ),
        chunk in 1_usize..40,
    ) {
        let data = format!("* 1 FETCH ({})\r\n{TAG} OK done\r\n", parts.join(" "));
        let t = ids(data.as_bytes(), chunk, &set(&[1, 2]));
        for r in &t.records {
            prop_assert!(r.uid == 1 || r.uid == 2);
            prop_assert_eq!(r.gm_msgid, 5);
        }
        prop_assert!(t.records.len() <= 1);
    }
}
