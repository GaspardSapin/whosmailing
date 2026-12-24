//! `* SEARCH` answers and the search-command loop of the `FetchReader` (spec `docs/specs/05-sync.md` sections
//! 6.2 and 6.4).
//!
//! A deletion decision needs a complete list, so the result is **exact or an error**: any anomaly is
//! `Protocol(SEARCH_RESPONSE)` and the caller's vector is then unspecified. There is no skip-and-count here, in
//! contrast to the `FETCH` parsers: one hole in the list would delete a live message.
//!
//! The grammar of one line is `* SEARCH` then zero or more numbers, each one space after the previous one, then
//! CRLF. One trailing space and the suffix ` (MODSEQ n)` that a `CONDSTORE` server may append are tolerated.
//! Numbers are decimal, without sign or leading zero, at most ten digits, `1..=u32::MAX`, inside the window,
//! strictly ascending across all lines (so no duplicate), at most the window width in all, and at most four lines.
//!
//! The one command this loop serves is produced by `command.rs`; nothing in this file names a command.

use tokio::io::AsyncRead;
use tokio::time::Instant;

use super::cursor::{Cursor, Malformed};
use super::parse::{self, Frame};
use super::reader::{CommandTimeouts, FetchReader, Step, completion};
use super::{SearchSummary, UidRange};
use crate::error::ImapError;
use crate::status::MAX_HIGHEST_MODSEQ;

/// The error of an answer that breaks a rule of the grammar or of the bounds above.
pub(crate) const SEARCH_RESPONSE: &str = "SEARCH response";
/// The error of a tagged `NO` or `BAD` to the command: the session stays in sync after it.
pub(crate) const SEARCH_REFUSED: &str = "SEARCH refused";
/// The error of a window wider than `SEARCH_WINDOW_UIDS`, raised before anything is sent.
pub(crate) const SEARCH_WINDOW: &str = "SEARCH window";
/// Most `* SEARCH` lines one answer may have.
const MAX_SEARCH_LINES: u8 = 4;
/// Most digits of one UID.
const MAX_UID_DIGITS: usize = 10;

/// The window an answer must stay inside, and what has been read of it.
struct Window {
    lo: u32,
    hi: u32,
    /// The most numbers the window can hold.
    width: usize,
    /// The last UID read, 0 before the first.
    last: u32,
}

/// An answer broke a rule. Carries no detail: nothing of the peer's text is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Violation;

impl From<Malformed> for Violation {
    fn from(_: Malformed) -> Violation {
        Violation
    }
}

/// Reads the bytes after `* SEARCH` of one response (they start at the space or the CR that follows the keyword
/// and end with CRLF) and appends its numbers to `out`.
fn parse_line(rest: &[u8], window: &mut Window, out: &mut Vec<u32>) -> Result<(), Violation> {
    let mut c = Cursor::new(rest);
    loop {
        match c.peek() {
            Some(b'\r') => {
                c.expect(b'\r')?;
                c.expect(b'\n')?;
                return if c.rest().is_empty() {
                    Ok(())
                } else {
                    Err(Violation)
                };
            }
            Some(b' ') => {
                c.expect(b' ')?;
                match c.peek() {
                    // One trailing space before the end of the line.
                    Some(b'\r') => {}
                    Some(b'(') => return parse_modseq_suffix(&mut c),
                    _ => push_number(&mut c, window, out)?,
                }
            }
            _ => return Err(Violation),
        }
    }
}

/// `(MODSEQ n)` CRLF, the last thing on a line: `n <= 2^53 - 1`.
fn parse_modseq_suffix(c: &mut Cursor<'_>) -> Result<(), Violation> {
    c.expect(b'(')?;
    if !c.eat_ignore_case(b"MODSEQ") {
        return Err(Violation);
    }
    c.expect(b' ')?;
    let n = u64::try_from(c.number()?).map_err(|_| Violation)?;
    if n > MAX_HIGHEST_MODSEQ {
        return Err(Violation);
    }
    c.expect(b')')?;
    c.expect(b'\r')?;
    c.expect(b'\n')?;
    if c.rest().is_empty() {
        Ok(())
    } else {
        Err(Violation)
    }
}

/// One UID: validated against the grammar, the window and the order, then appended.
fn push_number(
    c: &mut Cursor<'_>,
    window: &mut Window,
    out: &mut Vec<u32>,
) -> Result<(), Violation> {
    let token = c.take_until(MAX_UID_DIGITS, |b| !b.is_ascii_digit())?;
    if token.is_empty() || token.first() == Some(&b'0') {
        return Err(Violation);
    }
    let mut value = 0_u64;
    for &digit in token {
        value = value * 10 + u64::from(digit - b'0');
    }
    let uid = u32::try_from(value).map_err(|_| Violation)?;
    if uid < window.lo || uid > window.hi || uid <= window.last || out.len() >= window.width {
        return Err(Violation);
    }
    window.last = uid;
    out.push(uid);
    Ok(())
}

impl<R: AsyncRead + Unpin> FetchReader<R> {
    /// Reads the answer of one search over `range` (already sent under `tag`) into `out`.
    ///
    /// `out` is cleared first and reserved to the window width once; on success it holds the UIDs the server
    /// listed, ascending, inside the window. Errors: `Protocol(SEARCH_RESPONSE)` for any anomaly of the answer
    /// (`out` is then unspecified), `Protocol(SEARCH_REFUSED)` for a tagged `NO` or `BAD`, `Throttled`,
    /// `AuthRejected`, `ServerBye`, `Protocol` (a continuation request), `TooLarge`, `Timeout`, `Network`.
    /// Unsolicited `FETCH`, `EXPUNGE` and `EXISTS` lines are skipped.
    pub(crate) async fn search(
        &mut self,
        tag: &str,
        range: UidRange,
        timeouts: CommandTimeouts,
        out: &mut Vec<u32>,
    ) -> Result<SearchSummary, ImapError> {
        self.begin_command();
        out.clear();
        let width = (range.hi() - range.lo()) as usize + 1;
        out.try_reserve(width)
            .map_err(|_| ImapError::TooLarge("search result"))?;
        let mut window = Window {
            lo: range.lo(),
            hi: range.hi(),
            width,
            last: 0,
        };
        let deadline = Instant::now() + timeouts.total;
        let mut lines = 0_u8;
        loop {
            let len = self.next_response(deadline, timeouts.idle).await?;
            let step = match parse::classify(self.response(len), tag.as_bytes()) {
                Frame::Search(rest) => {
                    lines = lines.saturating_add(1);
                    if lines > MAX_SEARCH_LINES || parse_line(rest, &mut window, out).is_err() {
                        Step::Fail(ImapError::Protocol(SEARCH_RESPONSE))
                    } else {
                        Step::Continue
                    }
                }
                Frame::Bye => Step::Fail(ImapError::ServerBye),
                Frame::Tagged(status) => Step::Done(status),
                Frame::Continuation => {
                    Step::Fail(ImapError::Protocol("unexpected continuation request"))
                }
                // Unsolicited `FETCH`, `EXISTS`, `EXPUNGE`, `RECENT`: not part of this command's result.
                Frame::Fetch(_) | Frame::Other => Step::Continue,
            };
            self.consume(len);
            match step {
                Step::Continue | Step::Stop => {}
                Step::Done(status) => {
                    completion(status, SEARCH_REFUSED)?;
                    return Ok(SearchSummary {
                        uids: u32::try_from(out.len()).unwrap_or(u32::MAX),
                        lines,
                        bytes: self.command_bytes(),
                    });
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

    fn range(lo: u32, hi: u32) -> UidRange {
        UidRange::new(lo, hi).unwrap()
    }

    async fn run(
        data: &str,
        chunk: usize,
        window: UidRange,
    ) -> (Vec<u32>, Result<SearchSummary, ImapError>) {
        let mut reader = FetchReader::new(
            Chunks::new(data.as_bytes().to_vec(), vec![chunk], End::Eof),
            &Limits::default(),
        );
        let mut out = vec![999];
        let result = reader.search("A1", window, timeouts(), &mut out).await;
        (out, result)
    }

    fn protocol(result: Result<SearchSummary, ImapError>) -> String {
        format!("{:?}", result.unwrap_err())
    }

    #[tokio::test]
    async fn the_plain_answers() {
        let (uids, result) = run("* SEARCH 4 9 17\r\nA1 OK Success\r\n", 4096, range(1, 20)).await;
        assert_eq!(uids, [4, 9, 17]);
        let summary = result.unwrap();
        assert_eq!((summary.uids, summary.lines), (3, 1));
        let (uids, result) = run("* SEARCH\r\nA1 OK Success\r\n", 4096, range(1, 20)).await;
        assert!(uids.is_empty(), "cleared first");
        assert_eq!(result.unwrap().uids, 0);
        // No line at all is an empty window too.
        let (uids, result) = run("A1 OK Success\r\n", 4096, range(1, 20)).await;
        assert!(uids.is_empty());
        assert_eq!(result.unwrap().lines, 0);
    }

    #[tokio::test]
    async fn lines_suffix_and_trailing_space_are_tolerated_at_every_chunking() {
        let data = "* SEARCH 1 2 \r\n* SEARCH 3 (MODSEQ 123)\r\n* EXISTS 5\r\n* SEARCH\r\n* SEARCH (MODSEQ 5)\r\nA1 OK done\r\n";
        for chunk in 1..=data.len() {
            let (uids, result) = run(data, chunk, range(1, 20)).await;
            assert_eq!(uids, [1, 2, 3], "chunk {chunk}");
            let summary = result.unwrap();
            assert_eq!((summary.uids, summary.lines), (3, 4));
            assert_eq!(summary.bytes, data.len() as u64);
        }
    }

    #[tokio::test]
    async fn every_anomaly_is_a_typed_error() {
        let window = range(10, 29);
        for bad in [
            "* SEARCH 10 10\r\n",
            "* SEARCH 12 11\r\n",
            "* SEARCH 9\r\n",
            "* SEARCH 30\r\n",
            "* SEARCH 010\r\n",
            "* SEARCH 0\r\n",
            "* SEARCH 00000000011\r\n",
            "* SEARCH 4294967296\r\n",
            "* SEARCH +12\r\n",
            "* SEARCH -12\r\n",
            "* SEARCH 12a\r\n",
            "* SEARCH a\r\n",
            "* SEARCH 12  13\r\n",
            "* SEARCH  12\r\n",
            "* SEARCH 12\t13\r\n",
            "* SEARCH 12,13\r\n",
            "* SEARCH 12:13\r\n",
            "* SEARCH *\r\n",
            "* SEARCH 12 13  \r\n",
            "* SEARCH 12 (MODSEQ 9007199254740992)\r\n",
            "* SEARCH 12 (MODSEQ x)\r\n",
            "* SEARCH 12 (MODSEQ 5) 13\r\n",
            "* SEARCH 12 (MODSEQ 5) \r\n",
            "* SEARCH 12 (FLAGS 5)\r\n",
            "* SEARCH 12 (MODSEQ 5\r\n",
            "* SEARCH 12\n",
            "* SEARCH 12 {3}\r\n1 2\r\n",
            "* ESEARCH (TAG \"A1\") ALL 1\r\n",
            "* SEARCH\t12\r\n",
            "* SEARCHED 12\r\n",
            "* SEARCH 12\r\n* SEARCH 12\r\n",
            "* SEARCH 13\r\n* SEARCH 12\r\n",
            "* SEARCH 12\r\n* SEARCH 11\r\n",
            "* SEARCH 12\r\n* SEARCH 13\r\n* SEARCH 14\r\n* SEARCH 15\r\n* SEARCH 16\r\n",
        ] {
            let data = format!("{bad}A1 OK done\r\n");
            let (_, result) = run(&data, 4096, window).await;
            assert_eq!(protocol(result), "Protocol(\"SEARCH response\")", "{bad:?}");
        }
    }

    #[tokio::test]
    async fn more_numbers_than_the_width_is_an_error() {
        // A window of 3 UIDs cannot list 4 numbers: caught by the order rule first, and by the count rule alone.
        let (_, result) = run("* SEARCH 1 2 3 4\r\nA1 OK done\r\n", 4096, range(1, 3)).await;
        assert_eq!(protocol(result), "Protocol(\"SEARCH response\")");
        let (uids, result) = run("* SEARCH 1 2 3\r\nA1 OK done\r\n", 4096, range(1, 3)).await;
        assert_eq!(uids, [1, 2, 3]);
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn other_responses_are_skipped_and_status_lines_map_to_errors() {
        let data = "* 3 EXISTS\r\n* 2 FETCH (UID 5 FLAGS (\\Seen) MODSEQ (3))\r\n* 1 EXPUNGE\r\n* SEARCH 5\r\nA9 OK other\r\nA1 OK done\r\n";
        let (uids, result) = run(data, 3, range(1, 9)).await;
        assert_eq!(uids, [5]);
        assert!(result.is_ok());
        for (line, expected) in [
            ("A1 NO [THROTTLED] x\r\n", "Throttled"),
            ("A1 NO [AUTHENTICATIONFAILED] x\r\n", "AuthRejected"),
            ("A1 NO [CANNOT] x\r\n", "Protocol(\"SEARCH refused\")"),
            ("A1 BAD x\r\n", "Protocol(\"SEARCH refused\")"),
            ("* BYE bye\r\n", "ServerBye"),
            (
                "+ more\r\n",
                "Protocol(\"unexpected continuation request\")",
            ),
        ] {
            let (_, result) = run(line, 4096, range(1, 9)).await;
            assert_eq!(protocol(result), expected, "{line}");
        }
    }

    #[tokio::test]
    async fn an_endless_line_is_too_large_and_a_cut_answer_is_a_closed_connection() {
        let mut reader = FetchReader::new(
            Chunks::new(b"* SEARCH 1".to_vec(), vec![4096], End::Eof),
            &Limits::default(),
        );
        let mut out = Vec::new();
        let result = reader.search("A1", range(1, 9), timeouts(), &mut out).await;
        assert!(matches!(
            result,
            Err(ImapError::Network(whosmailing_net::NetError::Closed))
        ));
        let limits = Limits {
            max_line: 1000,
            ..Limits::default()
        };
        let mut data = b"* SEARCH".to_vec();
        data.extend(std::iter::repeat_n(b' ', 5000));
        let mut reader = FetchReader::new(Chunks::new(data, vec![4096], End::Stall), &limits);
        let result = reader.search("A1", range(1, 9), timeouts(), &mut out).await;
        assert!(matches!(result, Err(ImapError::TooLarge("response line"))));
    }
}
