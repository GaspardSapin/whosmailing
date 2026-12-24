//! The answers of `SELECT` and `UID MOVE` on byte fixtures (spec 07 sections 5.2, 6.4 and 16, row `imap`) through
//! `whosmailing_imap::trash_harness` (no server, no socket): `UIDVALIDITY`, `EXISTS`, `[READ-WRITE]`, `COPYUID`,
//! `EXPUNGE` counts and the caps of invariant I38 (256 KiB, 1,000 `EXPUNGE` lines, one `COPYUID` of at most 8 KiB),
//! the same result for every chunking, typed errors for every tagged status, no byte of the peer in an error, and
//! proptests over generated answers and arbitrary bytes. `MoveAuthorization` is covered here too.

use std::time::Duration;

use proptest::prelude::*;
use whosmailing_imap::trash_harness::{End, Scenario, run_move, run_select};
use whosmailing_imap::{
    AuthorizationError, ImapError, MAX_AUTHORIZED_UIDS, MAX_EXPUNGE_LINES, MoveAuthorization,
    SelectedAll, UidSet,
};

const TAG: &str = "A0031";

fn set(uids: &[u32]) -> UidSet {
    UidSet::from_sorted(uids).unwrap()
}

fn scenario(data: &str, chunk: usize) -> Scenario {
    let mut s = Scenario::new(data.as_bytes().to_vec());
    s.chunk_sizes = vec![chunk];
    s
}

fn tagged(status: &str) -> String {
    format!("{TAG} {status}\r\n")
}

fn select_answer(uidvalidity: &str, exists: &str, code: &str) -> String {
    format!(
        "* FLAGS (\\Answered \\Flagged \\Draft \\Deleted \\Seen)\r\n\
         * OK [PERMANENTFLAGS (\\Answered \\Flagged \\Draft \\Deleted \\Seen \\*)] Flags permitted.\r\n\
         * OK [UIDVALIDITY {uidvalidity}] UIDs valid.\r\n\
         * {exists} EXISTS\r\n\
         * 0 RECENT\r\n\
         * OK [UIDNEXT 20001] Predicted next UID.\r\n\
         * OK [HIGHESTMODSEQ 91300] Highest\r\n\
         {TAG} OK {code} [Gmail]/All Mail selected. (Success)\r\n"
    )
}

#[test]
fn a_select_answer_in_every_chunking() {
    let data = select_answer("1698765432", "12000", "[READ-WRITE]");
    for chunk in [1, 2, 3, 7, 64, 4096, 1 << 20] {
        assert_eq!(
            run_select(TAG, &scenario(&data, chunk)).unwrap(),
            SelectedAll {
                uidvalidity: 1_698_765_432,
                exists: 12_000,
                read_write: true
            },
            "chunk {chunk}"
        );
    }
}

#[test]
fn select_counters_at_their_limits() {
    for (validity, exists, ok) in [
        ("1", "0", true),
        ("4294967295", "50000000", true),
        ("0", "5", false),
        ("4294967296", "5", false),
        ("-1", "5", false),
        ("1", "50000001", false),
        ("1", "4294967296", false),
        ("1", "99999999999", false),
        ("01", "5", true),
        ("1", "", false),
    ] {
        let data = select_answer(validity, exists, "[READ-WRITE]");
        let result = run_select(TAG, &scenario(&data, 4096));
        assert_eq!(result.is_ok(), ok, "{validity} {exists}: {result:?}");
        if let Err(error) = result {
            assert!(matches!(error, ImapError::Protocol(_)), "{error:?}");
        }
    }
}

#[test]
fn read_write_is_the_tagged_code_and_only_that() {
    for (code, expected) in [
        ("[READ-WRITE]", true),
        ("[read-write]", true),
        ("[READ-ONLY]", false),
        ("", false),
        ("x [READ-WRITE]", false),
    ] {
        let data = select_answer("5", "5", code);
        assert_eq!(
            run_select(TAG, &scenario(&data, 4096)).unwrap().read_write,
            expected,
            "{code:?}"
        );
    }
    // The marker in an untagged line is not the code of the tagged answer.
    let sneaky = "* OK [READ-WRITE] fake\r\n".to_owned() + &select_answer("5", "5", "[READ-ONLY]");
    assert!(
        !run_select(TAG, &scenario(&sneaky, 4096))
            .unwrap()
            .read_write
    );
}

#[test]
fn select_statuses_and_size_cap() {
    for (line, expected) in [
        ("NO [THROTTLED] slow", "Throttled"),
        ("NO [AUTHENTICATIONFAILED] x", "AuthRejected"),
        ("NO nope", "No"),
        ("BAD what", "No"),
    ] {
        let error = run_select(TAG, &scenario(&tagged(line), 4096)).unwrap_err();
        assert_eq!(format!("{error:?}"), expected, "{line}");
    }
    let mut flood = "* OK [ALERT] fill fill fill fill fill\r\n".repeat(8_000);
    flood.push_str(&select_answer("5", "5", "[READ-WRITE]"));
    assert!(matches!(
        run_select(TAG, &scenario(&flood, 4096)),
        Err(ImapError::TooLarge("SELECT answer"))
    ));
}

const GMAIL_MOVE: &str = "* OK [COPYUID 4321 5,9:12 101:105] Moved.\r\n\
    * 5 EXPUNGE\r\n* 8 EXPUNGE\r\n* 8 EXPUNGE\r\n* 8 EXPUNGE\r\n* 8 EXPUNGE\r\n\
    * 11995 EXISTS\r\n\
    A0031 OK [HIGHESTMODSEQ 91310] Success\r\n";

#[test]
fn a_move_answer_in_every_chunking() {
    let sent = set(&[5, 9, 10, 11, 12]);
    let whole = run_move(TAG, &sent, &scenario(GMAIL_MOVE, 1 << 20)).unwrap();
    assert_eq!(whole.expunged, 5);
    assert_eq!(whole.bytes, GMAIL_MOVE.len() as u64);
    let copy = whole.copyuid.clone().unwrap();
    assert_eq!(copy.uidvalidity, 4321);
    assert_eq!(copy.sources, sent);
    assert_eq!(copy.destinations, set(&[101, 102, 103, 104, 105]));
    for chunk in [1, 2, 3, 5, 8, 13, 64, 4096] {
        assert_eq!(
            run_move(TAG, &sent, &scenario(GMAIL_MOVE, chunk)).unwrap(),
            whole,
            "chunk {chunk}"
        );
    }
}

#[test]
fn a_move_that_moved_nothing_is_still_ok() {
    let outcome = run_move(TAG, &set(&[5]), &scenario(&tagged("OK Success"), 4096)).unwrap();
    assert_eq!((outcome.expunged, outcome.copyuid), (0, None));
}

#[test]
fn copyuid_is_a_hint_ignored_unless_canonical_and_complete() {
    let sent = set(&[5, 9, 10, 11, 12]);
    for content in [
        "4321 5,9:12 101:104",
        "4321 5,9,10,11,12 101:105",
        "4321 5,9:12",
        "4321 5,9:12 101:105 7",
        "0 5,9:12 101:105",
        "4294967296 5,9:12 101:105",
        "4321 5,9:12 101:*",
        "4321  5,9:12 101:105",
        "x",
        "",
    ] {
        let data = format!(
            "* OK [COPYUID {content}] x\r\n* 5 EXPUNGE\r\n{}",
            tagged("OK done")
        );
        let outcome = run_move(TAG, &sent, &scenario(&data, 4096)).unwrap();
        assert_eq!(outcome.copyuid, None, "{content:?}");
    }
    let two = format!(
        "* OK [COPYUID 4321 5 6] a\r\n* OK [COPYUID 4321 9 7] b\r\n{}",
        tagged("OK done")
    );
    assert_eq!(
        run_move(TAG, &sent, &scenario(&two, 4096)).unwrap().copyuid,
        None
    );
    let long = format!(
        "* OK [COPYUID 4321 5 6] {}\r\n{}",
        "x".repeat(8 * 1024),
        tagged("OK done")
    );
    assert_eq!(
        run_move(TAG, &sent, &scenario(&long, 4096))
            .unwrap()
            .copyuid,
        None
    );
}

#[test]
fn a_disagreement_is_protocol_and_a_refusal_stays_a_refusal() {
    let extra = format!("* 5 EXPUNGE\r\n* 5 EXPUNGE\r\n{}", tagged("OK done"));
    assert!(matches!(
        run_move(TAG, &set(&[5]), &scenario(&extra, 4096)),
        Err(ImapError::Protocol(_))
    ));
    let stray = format!(
        "* OK [COPYUID 4321 5,9 101:102] x\r\n* 5 EXPUNGE\r\n{}",
        tagged("OK done")
    );
    assert!(matches!(
        run_move(TAG, &set(&[5, 8]), &scenario(&stray, 4096)),
        Err(ImapError::Protocol(_))
    ));
    let refused = format!("* 5 EXPUNGE\r\n* 5 EXPUNGE\r\n{}", tagged("NO [CANNOT] no"));
    assert!(matches!(
        run_move(TAG, &set(&[5]), &scenario(&refused, 4096)),
        Err(ImapError::MoveRefused)
    ));
}

#[test]
fn the_expunge_cap_is_1000_lines() {
    assert_eq!(MAX_EXPUNGE_LINES, 1_000);
    let sent: Vec<u32> = (1..=500).collect();
    let sent = set(&sent);
    let lines = |n: usize| "* 7 EXPUNGE\r\n".repeat(n);
    let at = format!("{}{}", lines(500), tagged("OK done"));
    assert_eq!(
        run_move(TAG, &sent, &scenario(&at, 4096)).unwrap().expunged,
        500
    );
    let over = format!("{}{}", lines(1_001), tagged("OK done"));
    assert!(matches!(
        run_move(TAG, &sent, &scenario(&over, 4096)),
        Err(ImapError::Protocol("too many EXPUNGE lines"))
    ));
    // Not exactly `* n EXPUNGE`: not counted.
    let noise = format!(
        "* 0 EXPUNGE\r\n* x EXPUNGE\r\n* 5 EXPUNGE x\r\n* 5 EXPUNGED\r\n* 4294967296 EXPUNGE\r\n\
         * VANISHED 5\r\n* 5 FETCH (FLAGS ())\r\n* 5 EXPUNGE\r\n{}",
        tagged("OK done")
    );
    assert_eq!(
        run_move(TAG, &set(&[5]), &scenario(&noise, 1))
            .unwrap()
            .expunged,
        1
    );
}

#[test]
fn move_statuses_map_to_typed_errors() {
    for (line, expected) in [
        ("NO [THROTTLED] slow", "Throttled"),
        ("NO [UNAVAILABLE] x", "Throttled"),
        ("NO [OVERQUOTA] x", "Throttled"),
        ("NO [AUTHENTICATIONFAILED] x", "AuthRejected"),
        ("NO [CANNOT] x", "MoveRefused"),
        ("NO [TRYCREATE] x", "MoveRefused"),
        ("NO", "MoveRefused"),
        ("BAD what", "MoveRefused"),
        ("WHAT", "MoveRefused"),
    ] {
        let error = run_move(TAG, &set(&[5]), &scenario(&tagged(line), 4096)).unwrap_err();
        assert_eq!(format!("{error:?}"), expected, "{line}");
    }
    for (data, expected) in [
        ("* BYE going away\r\n", "ServerBye"),
        (
            "+ more\r\n",
            "Protocol(\"unexpected continuation request\")",
        ),
    ] {
        let error = run_move(TAG, &set(&[5]), &scenario(data, 4096)).unwrap_err();
        assert_eq!(format!("{error:?}"), expected, "{data}");
    }
}

#[test]
fn a_move_answer_over_256_kib_is_too_large_and_a_hostile_framing_is_bounded() {
    let mut flood = "* OK [ALERT] fill fill fill fill fill\r\n".repeat(8_000);
    flood.push_str(&tagged("OK done"));
    assert!(matches!(
        run_move(TAG, &set(&[5]), &scenario(&flood, 4096)),
        Err(ImapError::TooLarge("MOVE answer"))
    ));
    let mut huge = scenario("* OK [COPYUID 1 5 6] {2147483648}\r\n", 4096);
    huge.end = End::Stall;
    huge.idle = Duration::from_millis(200);
    assert!(matches!(
        run_move(TAG, &set(&[5]), &huge),
        Err(ImapError::TooLarge("literal"))
    ));
    let mut endless = Scenario::new(vec![b'x'; 300 * 1024]);
    endless.end = End::Stall;
    endless.idle = Duration::from_millis(200);
    assert!(matches!(
        run_move(TAG, &set(&[5]), &endless),
        Err(ImapError::TooLarge("response line"))
    ));
}

#[test]
fn a_cut_or_silent_answer_is_a_typed_error() {
    let cut = &GMAIL_MOVE[..GMAIL_MOVE.len() - 12];
    assert!(matches!(
        run_move(TAG, &set(&[5, 9, 10, 11, 12]), &scenario(cut, 4096)),
        Err(ImapError::Network(_))
    ));
    let mut silent = scenario("* 5 EXPUNGE\r\n", 4096);
    silent.end = End::Stall;
    silent.idle = Duration::from_millis(50);
    assert!(matches!(
        run_move(TAG, &set(&[5]), &silent),
        Err(ImapError::Timeout { op: "command" })
    ));
}

#[test]
fn no_text_of_the_peer_reaches_an_error() {
    let sentinel = "SENTINEL_PEER_TEXT";
    for data in [
        format!("* OK [COPYUID 1 5 6] {sentinel}\r\n{TAG} NO [CANNOT] {sentinel}\r\n"),
        format!("* 5 EXPUNGE\r\n* 5 EXPUNGE\r\n{TAG} OK {sentinel}\r\n"),
        format!("* BYE {sentinel}\r\n"),
        format!("+ {sentinel}\r\n"),
    ] {
        let error = run_move(TAG, &set(&[5]), &scenario(&data, 4096)).unwrap_err();
        assert!(!format!("{error:?} {error}").contains(sentinel), "{data}");
        let error = run_select(TAG, &scenario(&data, 4096)).unwrap_err();
        assert!(!format!("{error:?} {error}").contains(sentinel), "{data}");
    }
}

// ---- MoveAuthorization ----

#[test]
fn an_authorization_is_ascending_non_zero_bounded_and_bound_to_a_uidvalidity() {
    let auth = MoveAuthorization::new(9, vec![1, 5, 6, 40]).unwrap();
    assert_eq!((auth.uidvalidity(), auth.uids()), (9, &[1, 5, 6, 40][..]));
    assert_eq!(
        MoveAuthorization::new(9, vec![]),
        Err(AuthorizationError::Empty)
    );
    assert_eq!(
        MoveAuthorization::new(0, vec![1]),
        Err(AuthorizationError::Zero)
    );
    assert_eq!(
        MoveAuthorization::new(9, vec![0]),
        Err(AuthorizationError::Zero)
    );
    for list in [vec![2, 2], vec![3, 2], vec![1, 5, 4]] {
        assert_eq!(
            MoveAuthorization::new(9, list),
            Err(AuthorizationError::NotAscending)
        );
    }
    let over: Vec<u32> = (1..=(MAX_AUTHORIZED_UIDS as u32 + 1)).collect();
    assert_eq!(
        MoveAuthorization::new(9, over),
        Err(AuthorizationError::TooMany)
    );
    assert_eq!(MAX_AUTHORIZED_UIDS, 100_000);
}

// ---- proptests ----

proptest! {
    #[test]
    fn generated_move_answers_round_trip_in_any_chunking(
        uids in prop::collection::btree_set(1_u32..100_000, 1..=60),
        keep in 0_usize..60,
        chunk in 1_usize..200,
        with_copyuid in any::<bool>(),
    ) {
        let uids: Vec<u32> = uids.into_iter().collect();
        let moved: Vec<u32> = uids.iter().copied().take(keep.min(uids.len())).collect();
        let sent = set(&uids);
        let mut data = String::new();
        if with_copyuid && !moved.is_empty() {
            let dst: Vec<u32> = (0..moved.len() as u32).map(|n| 5_000 + n).collect();
            data.push_str(&format!(
                "* OK [COPYUID 77 {} {}] ok\r\n",
                set(&moved).to_text(),
                set(&dst).to_text()
            ));
        }
        for (i, _) in moved.iter().enumerate() {
            data.push_str(&format!("* {} EXPUNGE\r\n", moved.len() - i));
        }
        data.push_str(&tagged("OK done"));
        let outcome = run_move(TAG, &sent, &scenario(&data, chunk)).unwrap();
        prop_assert_eq!(outcome.expunged as usize, moved.len());
        prop_assert_eq!(outcome.copyuid.is_some(), with_copyuid && !moved.is_empty());
        prop_assert_eq!(outcome.bytes, data.len() as u64);
        if let Some(copy) = outcome.copyuid {
            prop_assert_eq!(copy.sources.iter().collect::<Vec<_>>(), moved);
        }
    }

    #[test]
    fn arbitrary_bytes_never_panic_and_chunking_changes_nothing(
        bytes in prop::collection::vec(any::<u8>(), 0..300),
        chunk in 1_usize..50,
    ) {
        let mut data = bytes;
        data.extend_from_slice(format!("\r\n{TAG} OK done\r\n").as_bytes());
        let sent = set(&[1, 2, 3]);
        let run = |size: usize| {
            let mut s = Scenario::new(data.clone());
            s.chunk_sizes = vec![size];
            (
                format!("{:?}", run_move(TAG, &sent, &s)),
                format!("{:?}", run_select(TAG, &s)),
            )
        };
        prop_assert_eq!(run(1 << 20), run(chunk));
    }
}
