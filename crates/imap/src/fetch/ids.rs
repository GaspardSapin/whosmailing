//! The fourth `FetchReader` loop: the answers of `UID FETCH <set> (UID X-GM-MSGID FLAGS)` (spec
//! `docs/specs/07-trash.md` sections 5.1 and 6.3).
//!
//! The answer is not ordered (a server may interleave unsolicited updates, and a set is a list, not a window), so
//! a response is accepted when its UID is **inside the requested set** and **not repeated**, `X-GM-MSGID` is a
//! number of 1 to 20 digits that fits `u64` (a larger one is not a value: the response is skipped) and `FLAGS` is
//! a list of at most 32 entries of at most 64 bytes each. Every other `FETCH` response is `skipped`, never an
//! error and never a panic: an unsolicited update without `X-GM-MSGID`, a repeated item, more than 8 items, an
//! unknown item that does not parse. `MODSEQ (n)` is tolerated and ignored; any item the loop does not know is
//! skipped under the 4 KiB skipping budget of the cursor, so a hostile list cannot grow the work.
//!
//! The first response that carries a UID wins: a repeated UID is skipped, so the caller sees one record per
//! message of the set at most. The loop shares the cursor, the framing and the bounds of the other three loops;
//! nothing in this file names a command.

use std::ops::ControlFlow;

use tokio::io::AsyncRead;
use tokio::time::Instant;

use super::cursor::{Cursor, Malformed, is_atom_byte};
use super::parse::{self, Frame};
use super::reader::{CommandTimeouts, FETCH_REFUSED, FetchOutcome, FetchReader, Step, completion};
use super::{IdRecord, UidSet};
use crate::error::ImapError;

/// Most items one accepted response may hold (`UID`, `X-GM-MSGID`, `FLAGS`, a mod-sequence and room for a few more).
const MAX_ITEMS: usize = 8;
/// Longest item name.
const MAX_ITEM_NAME: usize = 32;
/// Most flags in an accepted `FLAGS` list.
const MAX_FLAGS: usize = 32;
/// Longest flag in an accepted `FLAGS` list, in bytes.
const MAX_FLAG_BYTES: usize = 64;
/// Responses read without parsing past this many per UID of the set, plus [`EXTRA_RESPONSES`]: a set of `n` UIDs
/// holds at most `n` messages, twice that leaves room for repeats and unsolicited updates.
const RESPONSES_PER_UID: u64 = 2;
/// Responses allowed on top of `RESPONSES_PER_UID x len`.
const EXTRA_RESPONSES: u64 = 1_000;

/// The items of one accepted response.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct IdItems {
    uid: u32,
    gm_msgid: u64,
    flags: FlagBits,
}

/// The three flags of the `FLAGS` list the Trash move reads; every other flag is counted and ignored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FlagBits {
    flagged: bool,
    seen: bool,
    draft: bool,
}

/// The most responses one ids command reads before the rest are counted as skipped without being parsed.
fn response_cap(set: &UidSet) -> u64 {
    u64::from(set.len())
        .saturating_mul(RESPONSES_PER_UID)
        .saturating_add(EXTRA_RESPONSES)
}

/// Parses the items of one `FETCH` response of the ids read.
///
/// Input: `body`, the response from the opening parenthesis to the final CRLF. Output: the identity and the three
/// flags the Trash move reads (`\Flagged`, `\Seen`, `\Draft`). Errors: [`Malformed`] when the grammar is broken, the UID is missing, zero or above
/// `u32::MAX`, `X-GM-MSGID` or `FLAGS` is missing, `NIL`, repeated or out of bounds, a `UID` is
/// repeated, there are more than 8 items, an unknown item does not parse, or anything follows the closing
/// parenthesis but CRLF.
fn parse_ids(body: &[u8]) -> Result<IdItems, Malformed> {
    let mut c = Cursor::new(body);
    c.expect(b'(')?;
    let mut uid = None;
    let mut gm_msgid = None;
    let mut flags: Option<FlagBits> = None;
    let mut items = 0_usize;
    loop {
        items += 1;
        if items > MAX_ITEMS {
            return Err(Malformed);
        }
        let name = c.take_until(MAX_ITEM_NAME, |b| {
            matches!(b, b' ' | b'(' | b')' | b'[' | b'<' | b'\r')
        })?;
        if name.is_empty() {
            return Err(Malformed);
        }
        c.expect(b' ')?;
        let is = |expected: &[u8]| name.eq_ignore_ascii_case(expected);
        if is(b"UID") {
            if uid.is_some() {
                return Err(Malformed);
            }
            let n = u32::try_from(c.number()?).map_err(|_| Malformed)?;
            if n == 0 {
                return Err(Malformed);
            }
            uid = Some(n);
        } else if is(b"X-GM-MSGID") {
            if gm_msgid.is_some() {
                return Err(Malformed);
            }
            let n = u64::try_from(c.number()?).map_err(|_| Malformed)?;
            // 20 digits that saturate are not a value: `u64::MAX` is never a message id.
            if n == u64::MAX {
                return Err(Malformed);
            }
            gm_msgid = Some(n);
        } else if is(b"FLAGS") {
            if flags.is_some() {
                return Err(Malformed);
            }
            flags = Some(parse_flags(&mut c)?);
        } else {
            // Any item the loop does not know, the mod-sequence of a `CONDSTORE` server included, is skipped
            // under the cursor's budget: tolerated and ignored (spec 07 section 6.3).
            c.skip_value()?;
        }
        match c.peek() {
            Some(b' ') => c.expect(b' ')?,
            Some(b')') => {
                c.expect(b')')?;
                break;
            }
            _ => return Err(Malformed),
        }
    }
    c.expect(b'\r')?;
    c.expect(b'\n')?;
    if !c.rest().is_empty() {
        return Err(Malformed);
    }
    let flags = flags.ok_or(Malformed)?;
    Ok(IdItems {
        uid: uid.ok_or(Malformed)?,
        gm_msgid: gm_msgid.ok_or(Malformed)?,
        flags,
    })
}

/// `(flag flag ...)` to its [`FlagBits`]: at most 32 entries of at most 64 bytes each (more is `Malformed`, so
/// a response that hides `\Flagged` behind a flood of keywords is skipped, never read as unflagged).
fn parse_flags(c: &mut Cursor<'_>) -> Result<FlagBits, Malformed> {
    c.expect(b'(')?;
    if c.peek() == Some(b')') {
        c.expect(b')')?;
        return Ok(FlagBits::default());
    }
    let mut bits = FlagBits::default();
    let mut count = 0_usize;
    loop {
        let atom = c.take_until(MAX_FLAG_BYTES, |b| matches!(b, b' ' | b')' | b'\r'))?;
        if atom.is_empty() || atom.iter().any(|&b| !is_atom_byte(b)) {
            return Err(Malformed);
        }
        count += 1;
        if count > MAX_FLAGS {
            return Err(Malformed);
        }
        bits.flagged |= atom.eq_ignore_ascii_case(b"\\Flagged");
        bits.seen |= atom.eq_ignore_ascii_case(b"\\Seen");
        bits.draft |= atom.eq_ignore_ascii_case(b"\\Draft");
        match c.peek() {
            Some(b' ') => c.expect(b' ')?,
            Some(b')') => {
                c.expect(b')')?;
                return Ok(bits);
            }
            _ => return Err(Malformed),
        }
    }
}

/// A bit per UID of the set, by rank: the "already delivered" mark of the loop.
struct Delivered {
    words: Vec<u64>,
}

impl Delivered {
    fn new(len: u32) -> Delivered {
        Delivered {
            words: vec![0; (len as usize).div_ceil(64)],
        }
    }

    /// Marks `rank`; `false` when it was already marked (or out of range).
    fn mark(&mut self, rank: usize) -> bool {
        let Some(word) = self.words.get_mut(rank / 64) else {
            return false;
        };
        let bit = 1_u64 << (rank % 64);
        let fresh = *word & bit == 0;
        *word |= bit;
        fresh
    }
}

impl<R: AsyncRead + Unpin> FetchReader<R> {
    /// Reads the responses of one `UID FETCH <set> (UID X-GM-MSGID FLAGS)` (already sent under `tag`) and hands
    /// every accepted one to `on_record`, in arrival order.
    ///
    /// A response is accepted when its items parse, its UID is inside `set` and was not delivered before,
    /// `X-GM-MSGID` and `FLAGS` are present and in bounds; any other `FETCH` response is counted as skipped, and so
    /// is every response past `2 x len + 1,000`. Errors: `ServerBye`, `Throttled`, `AuthRejected`, `Protocol`
    /// (`BAD`, other `NO`, a continuation request), `TooLarge`, `Timeout`, `Network`. Records already delivered
    /// stay delivered.
    pub(crate) async fn ids<F>(
        &mut self,
        tag: &str,
        set: &UidSet,
        timeouts: CommandTimeouts,
        mut on_record: F,
    ) -> Result<FetchOutcome, ImapError>
    where
        F: FnMut(IdRecord) -> ControlFlow<()>,
    {
        self.begin_command();
        let deadline = Instant::now() + timeouts.total;
        let cap = response_cap(set);
        let mut responses = 0_u64;
        let mut delivered = Delivered::new(set.len());
        let mut outcome = FetchOutcome::default();
        loop {
            let len = self.next_response(deadline, timeouts.idle).await?;
            let step = match parse::classify(self.response(len), tag.as_bytes()) {
                Frame::Fetch(body) => {
                    responses = responses.saturating_add(1);
                    let accepted = if responses > cap {
                        None
                    } else {
                        parse_ids(body).ok().filter(|items| {
                            set.position(items.uid)
                                .is_some_and(|rank| delivered.mark(rank))
                        })
                    };
                    match accepted {
                        Some(items) => {
                            outcome.summary.accepted = outcome.summary.accepted.saturating_add(1);
                            let flow = on_record(IdRecord {
                                uid: items.uid,
                                gm_msgid: items.gm_msgid,
                                flagged: items.flags.flagged,
                                seen: items.flags.seen,
                                draft: items.flags.draft,
                            });
                            if flow.is_break() {
                                Step::Stop
                            } else {
                                Step::Continue
                            }
                        }
                        None => {
                            outcome.summary.skipped = outcome.summary.skipped.saturating_add(1);
                            Step::Continue
                        }
                    }
                }
                Frame::Bye => Step::Fail(ImapError::ServerBye),
                Frame::Tagged(status) => Step::Done(status),
                Frame::Continuation => {
                    Step::Fail(ImapError::Protocol("unexpected continuation request"))
                }
                // Unsolicited `EXISTS`, `EXPUNGE`, `RECENT`, a stray `SEARCH`: nothing to do with this command.
                Frame::Other | Frame::Search(_) => Step::Continue,
            };
            self.consume(len);
            match step {
                Step::Continue => {}
                Step::Stop => {
                    outcome.stopped_early = true;
                    outcome.summary.bytes = self.command_bytes();
                    return Ok(outcome);
                }
                Step::Done(status) => {
                    completion(status, FETCH_REFUSED)?;
                    outcome.summary.bytes = self.command_bytes();
                    return Ok(outcome);
                }
                Step::Fail(error) => return Err(error),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::harness::{Chunks, End};
    use crate::options::Limits;
    use std::time::Duration;

    fn timeouts() -> CommandTimeouts {
        CommandTimeouts {
            idle: Duration::from_millis(300),
            total: Duration::from_secs(5),
        }
    }

    fn items(response: &str) -> Result<IdItems, Malformed> {
        let Frame::Fetch(body) = parse::classify(response.as_bytes(), b"A1") else {
            panic!("not a FETCH response: {response:?}");
        };
        parse_ids(body)
    }

    #[test]
    fn items_in_any_order_with_a_tolerated_modseq() {
        let want = IdItems {
            uid: 41,
            gm_msgid: 1_790_000_000_000_000_001,
            flags: FlagBits {
                flagged: true,
                ..FlagBits::default()
            },
        };
        for response in [
            "* 1 FETCH (UID 41 X-GM-MSGID 1790000000000000001 FLAGS (\\Flagged $Label1))\r\n",
            "* 1 FETCH (FLAGS (\\Flagged) X-GM-MSGID 1790000000000000001 UID 41 MODSEQ (77))\r\n",
            "* 1 FETCH (MODSEQ (77) uid 41 x-gm-msgid 1790000000000000001 flags (\\FLAGGED))\r\n",
            "* 1 FETCH (UID 41 X-GM-MSGID 1790000000000000001 FLAGS (\\Flagged) X-GM-THRID 5)\r\n",
        ] {
            assert_eq!(items(response), Ok(want), "{response:?}");
        }
        let seen = items("* 1 FETCH (UID 1 X-GM-MSGID 2 FLAGS (\\Seen \\Answered))\r\n").unwrap();
        assert!(seen.flags.seen && !seen.flags.flagged && !seen.flags.draft);
        let none = items("* 1 FETCH (UID 1 X-GM-MSGID 2 FLAGS ())\r\n").unwrap();
        assert_eq!(none.flags, FlagBits::default());
    }

    #[test]
    fn the_draft_atom_is_read_ignoring_case_and_only_as_an_exact_atom() {
        for (flags, draft, flagged) in [
            ("\\Draft", true, false),
            ("\\Seen \\Draft", true, false),
            ("\\Flagged \\Draft", true, true),
            ("\\draft", true, false),
            ("\\DRAFT", true, false),
            ("\\Drafts", false, false),
            ("$Draft", false, false),
            ("Draft", false, false),
            ("\\Flagged", false, true),
            ("", false, false),
        ] {
            let response = format!("* 1 FETCH (UID 1 X-GM-MSGID 2 FLAGS ({flags}))\r\n");
            let got = items(&response).unwrap().flags;
            assert_eq!((got.draft, got.flagged), (draft, flagged), "{flags:?}");
        }
    }

    #[test]
    fn every_violation_is_malformed() {
        let flood: String = (0..33).map(|i| format!("$k{i} ")).collect();
        let flood = format!(
            "* 1 FETCH (UID 1 X-GM-MSGID 2 FLAGS ({}\\Flagged))\r\n",
            flood
        );
        let long_flag = format!(
            "* 1 FETCH (UID 1 X-GM-MSGID 2 FLAGS ({}))\r\n",
            "k".repeat(65)
        );
        let nine = "* 1 FETCH (UID 1 X-GM-MSGID 2 FLAGS () A 1 B 2 C 3 D 4 E 5 F 6)\r\n";
        for response in [
            "* 1 FETCH (UID 1 FLAGS ())\r\n",
            "* 1 FETCH (UID 1 X-GM-MSGID 2)\r\n",
            "* 1 FETCH (X-GM-MSGID 2 FLAGS ())\r\n",
            "* 1 FETCH (UID 0 X-GM-MSGID 2 FLAGS ())\r\n",
            "* 1 FETCH (UID 4294967296 X-GM-MSGID 2 FLAGS ())\r\n",
            "* 1 FETCH (UID 1 UID 1 X-GM-MSGID 2 FLAGS ())\r\n",
            "* 1 FETCH (UID 1 X-GM-MSGID 2 X-GM-MSGID 2 FLAGS ())\r\n",
            "* 1 FETCH (UID 1 X-GM-MSGID 2 FLAGS () FLAGS ())\r\n",
            "* 1 FETCH (UID 1 X-GM-MSGID NIL FLAGS ())\r\n",
            "* 1 FETCH (UID 1 X-GM-MSGID 2 FLAGS NIL)\r\n",
            "* 1 FETCH (UID 1 X-GM-MSGID 18446744073709551615 FLAGS ())\r\n",
            "* 1 FETCH (UID 1 X-GM-MSGID 18446744073709551616 FLAGS ())\r\n",
            "* 1 FETCH (UID 1 X-GM-MSGID 99999999999999999999 FLAGS ())\r\n",
            "* 1 FETCH (UID 1 X-GM-MSGID 100000000000000000000 FLAGS ())\r\n",
            "* 1 FETCH (UID 1 X-GM-MSGID -2 FLAGS ())\r\n",
            "* 1 FETCH (UID 1 X-GM-MSGID 2 FLAGS (\\Seen)\r\n",
            "* 1 FETCH (UID 1 X-GM-MSGID 2 FLAGS (\\Seen)) trailing\r\n",
            "* 1 FETCH (UID 1 X-GM-MSGID 2 FLAGS (\\Seen)  )\r\n",
            "* 1 FETCH (UID 1 X-GM-MSGID 2 BODY[] NIL FLAGS ())\r\n",
            "* 1 FETCH ()\r\n",
            flood.as_str(),
            long_flag.as_str(),
            nine,
        ] {
            assert_eq!(items(response), Err(Malformed), "{response:?}");
        }
    }

    #[test]
    fn the_response_cap_follows_the_set() {
        let set = UidSet::from_sorted(&[1, 2, 3]).unwrap();
        assert_eq!(response_cap(&set), 1_006);
    }

    fn set(uids: &[u32]) -> UidSet {
        UidSet::from_sorted(uids).unwrap()
    }

    async fn run(
        data: &str,
        chunk: usize,
        wanted: &UidSet,
    ) -> (Vec<IdRecord>, Result<FetchOutcome, ImapError>) {
        let mut reader = FetchReader::new(
            Chunks::new(data.as_bytes().to_vec(), vec![chunk], End::Eof),
            &Limits::default(),
        );
        let mut seen = Vec::new();
        let result = reader
            .ids("A1", wanted, timeouts(), |record| {
                seen.push(record);
                ControlFlow::Continue(())
            })
            .await;
        (seen, result)
    }

    #[tokio::test]
    async fn the_set_the_repeats_and_the_unsolicited_updates_decide_acceptance() {
        let data = concat!(
            "* 3 EXISTS\r\n",
            "* 1 FETCH (UID 5 X-GM-MSGID 100 FLAGS (\\Seen))\r\n",
            // Outside the set (inside the hull of the set, but not a member).
            "* 2 FETCH (UID 6 X-GM-MSGID 101 FLAGS ())\r\n",
            "* 3 FETCH (UID 11 X-GM-MSGID 102 FLAGS (\\Flagged))\r\n",
            // A repeat: the first one wins.
            "* 1 FETCH (UID 5 X-GM-MSGID 999 FLAGS ())\r\n",
            // An unsolicited flags update without an id.
            "* 4 FETCH (UID 9 FLAGS (\\Seen) MODSEQ (77))\r\n",
            "* 5 EXPUNGE\r\n",
            "* 4 FETCH (UID 40 X-GM-MSGID 103 FLAGS () MODSEQ (78))\r\n",
            "A1 OK Success\r\n"
        );
        let wanted = set(&[5, 9, 10, 11, 12, 40]);
        for chunk in [1, 3, 17, 4096] {
            let (records, result) = run(data, chunk, &wanted).await;
            assert_eq!(
                records
                    .iter()
                    .map(|r| (r.uid, r.gm_msgid, r.flagged, r.seen, r.draft))
                    .collect::<Vec<_>>(),
                [
                    (5, 100, false, true, false),
                    (11, 102, true, false, false),
                    (40, 103, false, false, false)
                ],
                "chunk {chunk}"
            );
            let summary = result.unwrap().summary;
            assert_eq!((summary.accepted, summary.skipped), (3, 3), "chunk {chunk}");
            assert_eq!(summary.bytes, data.len() as u64);
        }
    }

    #[tokio::test]
    async fn break_stops_without_reading_the_completion() {
        let data = "* 1 FETCH (UID 5 X-GM-MSGID 1 FLAGS ())\r\n* 2 FETCH (UID 6 X-GM-MSGID 2 FLAGS ())\r\nA1 OK done\r\n";
        let mut reader = FetchReader::new(
            Chunks::new(data.as_bytes().to_vec(), vec![4096], End::Eof),
            &Limits::default(),
        );
        let mut count = 0;
        let outcome = reader
            .ids("A1", &set(&[5, 6]), timeouts(), |_| {
                count += 1;
                ControlFlow::Break(())
            })
            .await
            .unwrap();
        assert_eq!(count, 1);
        assert!(outcome.stopped_early);
    }

    #[tokio::test]
    async fn tagged_statuses_map_to_typed_errors() {
        for (line, expected) in [
            ("A1 NO [THROTTLED] slow down\r\n", "Throttled"),
            ("A1 NO [AUTHENTICATIONFAILED] x\r\n", "AuthRejected"),
            ("A1 NO nope\r\n", "Protocol(\"FETCH refused\")"),
            ("A1 BAD what\r\n", "Protocol(\"FETCH refused\")"),
            ("* BYE going away\r\n", "ServerBye"),
        ] {
            let (_, result) = run(line, 4096, &set(&[1])).await;
            assert_eq!(format!("{:?}", result.unwrap_err()), expected, "{line}");
        }
    }

    #[tokio::test]
    async fn the_response_cap_skips_the_excess_without_parsing_it() {
        let wanted = set(&[5]);
        let mut data = String::new();
        for _ in 0..1_100 {
            data.push_str("* 1 FETCH (UID 5 X-GM-MSGID 1 FLAGS ())\r\n");
        }
        data.push_str("A1 OK done\r\n");
        let (records, result) = run(&data, 4096, &wanted).await;
        assert_eq!(records.len(), 1, "one UID, one record");
        let summary = result.unwrap().summary;
        assert_eq!(summary.accepted, 1);
        assert_eq!(summary.skipped, 1_099);
    }
}
