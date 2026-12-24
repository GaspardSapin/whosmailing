//! The answers of the `SELECT` and `UID MOVE` lines (spec `docs/specs/07-trash.md` sections 5.2, 6.2 and 6.4).
//!
//! Two accumulators ([`SelectAnswer`], [`MoveAnswer`]) read the whole framed responses of one command, one at a
//! time, and two drivers hand them to the bounded `FetchReader` (framing, line, literal and response caps, idle and
//! total time). Everything a hostile server can say is bounded and ends in a typed error or is ignored:
//!
//! * `SELECT`: `UIDVALIDITY` (at least 1) and `EXISTS` (at most 50,000,000) as in `status.rs`, and whether the
//!   tagged answer carries `[READ-WRITE]`; at most 256 KiB of answer.
//! * `UID MOVE`: at most 256 KiB of answer and 1,000 `EXPUNGE` lines, at most one `COPYUID` of at most 8 KiB whose
//!   two sets parse as canonical `UidSet`s of equal size (anything else is ignored: `copyuid: None`).
//!
//! **Nothing here decides the fate of a message** (D8): the counts and the `COPYUID` hint are reported and
//! cross-checked, never trusted. A disagreement (more `EXPUNGE` lines than UIDs sent, a `COPYUID` source outside
//! the set sent) is `Protocol`; it never causes a second write. No text of the server is kept.

use std::time::Duration;

use tokio::io::AsyncRead;

use super::MAX_EXPUNGE_LINES;
use crate::error::ImapError;
use crate::fetch::{CommandTimeouts, FetchReader, Tagged, UidSet};
use crate::status::MAX_EXISTS;

/// Most bytes of the answer of one `SELECT` (spec 07 section 6.4).
pub(crate) const MAX_SELECT_BYTES: usize = 256 * 1024;
/// Most bytes of the answer of one `UID MOVE` (spec 07 section 6.4).
pub(crate) const MAX_MOVE_BYTES: usize = 256 * 1024;
/// Longest `COPYUID` response read, in bytes; a longer one is ignored (spec 07 section 6.4).
pub(crate) const MAX_COPYUID_BYTES: usize = 8 * 1024;
/// Longest code between `[` and `]` of a status line that is read.
const MAX_CODE_BYTES: usize = 24;
/// Most digits of a counter (`u32::MAX` has 10).
const MAX_COUNTER_DIGITS: usize = 10;

/// What `SELECT` of the armed `\All` mailbox answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectedAll {
    /// `UIDVALIDITY` of the mailbox.
    pub uidvalidity: u32,
    /// `EXISTS`, clamped as in `status.rs`.
    pub exists: u32,
    /// Whether the answer said `[READ-WRITE]`.
    pub read_write: bool,
}

/// What a `UID MOVE` answered. Nothing in it decides the fate of an item: the read-only observation does (D8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveOutcome {
    /// `EXPUNGE` lines counted (at most 1,000).
    pub expunged: u32,
    /// The `COPYUID` response when it was present and canonical, else `None`.
    pub copyuid: Option<CopyUid>,
    /// Plaintext bytes read for this command.
    pub bytes: u64,
}

/// A parsed `COPYUID` response: a hint, never trusted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyUid {
    /// `UIDVALIDITY` of the destination.
    pub uidvalidity: u32,
    /// The source UIDs.
    pub sources: UidSet,
    /// The destination UIDs.
    pub destinations: UidSet,
}

/// Reads the answer of a `SELECT` one framed response at a time.
#[derive(Debug, Default)]
pub(crate) struct SelectAnswer {
    uidvalidity: Option<u32>,
    exists: Option<u32>,
    read_write: bool,
    seen: usize,
}

impl SelectAnswer {
    /// Takes one whole framed response (with its CRLF); `tagged` tells whether it is the tagged completion.
    ///
    /// Errors: `TooLarge` past 256 KiB of answer, `Protocol` for an `EXISTS` above 50,000,000 or a `UIDVALIDITY` of 0
    /// or above `u32::MAX`.
    pub(crate) fn push(&mut self, response: &[u8], tagged: bool) -> Result<(), ImapError> {
        self.seen = self.seen.saturating_add(response.len());
        if self.seen > MAX_SELECT_BYTES {
            return Err(ImapError::TooLarge("SELECT answer"));
        }
        if tagged {
            if let Some(code) = tagged_code(response) {
                self.read_write = code.eq_ignore_ascii_case(b"READ-WRITE");
            }
            return Ok(());
        }
        if let Some(n) = exists_count(response) {
            if n > MAX_EXISTS {
                return Err(ImapError::Protocol("EXISTS out of range"));
            }
            self.exists = Some(n);
        } else if let Some(n) = untagged_code_number(response, b"UIDVALIDITY") {
            if n == 0 {
                return Err(ImapError::Protocol("UIDVALIDITY missing or zero"));
            }
            self.uidvalidity = Some(n);
        }
        Ok(())
    }

    /// The result, given the tagged status.
    ///
    /// Errors: `Throttled`, `AuthRejected`, `No` (any other `NO` or `BAD`), and after an `OK` `Protocol` when
    /// `UIDVALIDITY` or `EXISTS` was not announced.
    pub(crate) fn finish(self, status: Tagged) -> Result<SelectedAll, ImapError> {
        match status {
            Tagged::Ok => {}
            Tagged::Throttled => return Err(ImapError::Throttled),
            Tagged::AuthFailed => return Err(ImapError::AuthRejected),
            Tagged::Refused => return Err(ImapError::No),
        }
        Ok(SelectedAll {
            uidvalidity: self
                .uidvalidity
                .ok_or(ImapError::Protocol("SELECT answer without UIDVALIDITY"))?,
            exists: self
                .exists
                .ok_or(ImapError::Protocol("SELECT answer without EXISTS"))?,
            read_write: self.read_write,
        })
    }
}

/// Reads the answer of a `UID MOVE` one framed response at a time.
#[derive(Debug)]
pub(crate) struct MoveAnswer {
    sent: UidSet,
    expunged: u32,
    copyuid: Option<CopyUid>,
    copyuid_lines: u32,
    seen: usize,
}

impl MoveAnswer {
    /// An accumulator for a move of `sent` (the set that was written).
    pub(crate) fn new(sent: UidSet) -> MoveAnswer {
        MoveAnswer {
            sent,
            expunged: 0,
            copyuid: None,
            copyuid_lines: 0,
            seen: 0,
        }
    }

    /// Takes one whole framed response (with its CRLF); `tagged` tells whether it is the tagged completion.
    ///
    /// Errors: `TooLarge` past 256 KiB of answer, `Protocol` past 1,000 `EXPUNGE` lines. A `COPYUID` that is not
    /// well formed is ignored, and a second `COPYUID` drops the hint altogether (the hint is never trusted).
    pub(crate) fn push(&mut self, response: &[u8], tagged: bool) -> Result<(), ImapError> {
        self.seen = self.seen.saturating_add(response.len());
        if self.seen > MAX_MOVE_BYTES {
            return Err(ImapError::TooLarge("MOVE answer"));
        }
        if tagged {
            return Ok(());
        }
        if is_expunge(response) {
            self.expunged = self.expunged.saturating_add(1);
            if self.expunged as usize > MAX_EXPUNGE_LINES {
                return Err(ImapError::Protocol("too many EXPUNGE lines"));
            }
        } else if let Some(content) = copyuid_content(response) {
            self.copyuid_lines = self.copyuid_lines.saturating_add(1);
            self.copyuid = if self.copyuid_lines == 1 {
                parse_copyuid(content)
            } else {
                None
            };
        }
        Ok(())
    }

    /// The result, given the tagged status and the bytes read for the command.
    ///
    /// Errors: `Throttled`, `AuthRejected`, `MoveRefused` (any other `NO` or `BAD`), and after an `OK` `Protocol`
    /// when there are more `EXPUNGE` lines than UIDs sent or a `COPYUID` source is not one of the UIDs sent.
    pub(crate) fn finish(self, status: Tagged, bytes: u64) -> Result<MoveOutcome, ImapError> {
        match status {
            Tagged::Ok => {}
            Tagged::Throttled => return Err(ImapError::Throttled),
            Tagged::AuthFailed => return Err(ImapError::AuthRejected),
            Tagged::Refused => return Err(ImapError::MoveRefused),
        }
        if self.expunged > self.sent.len() {
            return Err(ImapError::Protocol("more EXPUNGE lines than UIDs moved"));
        }
        if let Some(copyuid) = &self.copyuid
            && !copyuid.sources.iter().all(|uid| self.sent.contains(uid))
        {
            return Err(ImapError::Protocol(
                "COPYUID names UIDs that were not moved",
            ));
        }
        Ok(MoveOutcome {
            expunged: self.expunged,
            copyuid: self.copyuid,
            bytes,
        })
    }
}

/// Reads the answer of a `SELECT` already sent under `tag`.
///
/// Errors: those of [`SelectAnswer`] and of the reader (`ServerBye`, `TooLarge`, `Timeout`, `Network`, `Protocol`).
pub(crate) async fn read_select<R: AsyncRead + Unpin>(
    reader: &mut FetchReader<R>,
    tag: &str,
    timeouts: CommandTimeouts,
) -> Result<SelectedAll, ImapError> {
    let mut answer = SelectAnswer::default();
    let (status, _) = reader
        .answer(tag, timeouts, |response, tagged| {
            answer.push(response, tagged)
        })
        .await?;
    answer.finish(status)
}

/// Reads the answer of a `UID MOVE` of `sent` already written under `tag`, under the 120 s total of
/// `MOVE_TIMEOUT` and 60 s of silence.
///
/// Errors: those of [`MoveAnswer`] and of the reader (`ServerBye`, `TooLarge`, `Timeout`, `Network`, `Protocol`).
pub(crate) async fn read_move<R: AsyncRead + Unpin>(
    reader: &mut FetchReader<R>,
    tag: &str,
    sent: UidSet,
    timeouts: CommandTimeouts,
) -> Result<MoveOutcome, ImapError> {
    let mut answer = MoveAnswer::new(sent);
    let (status, bytes) = reader
        .answer(tag, timeouts, |response, tagged| {
            answer.push(response, tagged)
        })
        .await?;
    answer.finish(status, bytes)
}

/// The time budgets of a `UID MOVE`: `idle` of silence (60 s by default, the command timeout of the session),
/// [`super::MOVE_TIMEOUT`] in all.
pub(crate) fn move_timeouts(idle: Duration) -> CommandTimeouts {
    CommandTimeouts {
        idle,
        total: super::MOVE_TIMEOUT,
    }
}

/// `* <n> EXISTS` and nothing after it but CRLF: the number.
fn exists_count(response: &[u8]) -> Option<u32> {
    let rest = response.strip_prefix(b"* ")?;
    let (number, after) = split_number(rest)?;
    let after = strip_prefix_ignore_case(after.strip_prefix(b" ")?, b"EXISTS")?;
    (after == b"\r\n").then_some(number)
}

/// Whether the response is exactly `* <n> EXPUNGE` CRLF with `n >= 1`.
fn is_expunge(response: &[u8]) -> bool {
    let Some(rest) = response.strip_prefix(b"* ") else {
        return false;
    };
    let Some((number, after)) = split_number(rest) else {
        return false;
    };
    number >= 1
        && after
            .strip_prefix(b" ")
            .and_then(|a| strip_prefix_ignore_case(a, b"EXPUNGE"))
            .is_some_and(|tail| tail == b"\r\n")
}

/// The text between `[` and `]` of an untagged `* OK [..]` line, at most [`MAX_COPYUID_BYTES`] long.
fn untagged_ok_code(response: &[u8]) -> Option<&[u8]> {
    let after = response.strip_prefix(b"* ")?;
    let after = strip_prefix_ignore_case(after, b"OK ")?;
    let code = after.strip_prefix(b"[")?;
    let end = code.iter().position(|&b| b == b']')?;
    if end > MAX_COPYUID_BYTES {
        return None;
    }
    code.get(..end)
}

/// The number of an untagged `* OK [<name> <n>]` line.
fn untagged_code_number(response: &[u8], name: &[u8]) -> Option<u32> {
    let inner = untagged_ok_code(response)?;
    let value = inner.strip_prefix(name)?.strip_prefix(b" ")?;
    let (number, rest) = split_number(value)?;
    rest.is_empty().then_some(number)
}

/// The content of a `* OK [COPYUID <content>]` line, `None` for any other line. A line over 8 KiB is a `COPYUID`
/// whose content is not read: it is reported as present with an empty content.
fn copyuid_content(response: &[u8]) -> Option<&[u8]> {
    let after = response.strip_prefix(b"* ")?;
    let after = strip_prefix_ignore_case(after, b"OK ")?;
    let code = after.strip_prefix(b"[")?;
    let code = strip_prefix_ignore_case(code, b"COPYUID ")?;
    if response.len() > MAX_COPYUID_BYTES {
        return Some(&[]);
    }
    let end = code.iter().position(|&b| b == b']')?;
    code.get(..end)
}

/// `bytes` without `prefix`, matched ASCII case-insensitively.
fn strip_prefix_ignore_case<'a>(bytes: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    let head = bytes.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        bytes.get(prefix.len()..)
    } else {
        None
    }
}

/// `<uidvalidity> <sources> <destinations>`: three canonical tokens, the two sets of the same size.
fn parse_copyuid(content: &[u8]) -> Option<CopyUid> {
    let text = std::str::from_utf8(content).ok()?;
    let mut parts = text.split(' ');
    let uidvalidity = parts.next().and_then(parse_counter).filter(|n| *n >= 1)?;
    let sources = UidSet::parse(parts.next()?).ok()?;
    let destinations = UidSet::parse(parts.next()?).ok()?;
    if parts.next().is_some() || sources.len() != destinations.len() {
        return None;
    }
    Some(CopyUid {
        uidvalidity,
        sources,
        destinations,
    })
}

/// The code of a tagged line `<tag> OK [CODE] text`: the bytes between the brackets, at most 24.
fn tagged_code(response: &[u8]) -> Option<&[u8]> {
    let at = response.iter().position(|&b| b == b' ')?;
    let after = strip_prefix_ignore_case(response.get(at + 1..)?, b"OK ")?;
    let code = after.strip_prefix(b"[")?;
    let end = code
        .iter()
        .take(MAX_CODE_BYTES + 1)
        .position(|&b| b == b']')?;
    code.get(..end)
}

/// A decimal counter: 1 to 10 digits that fit `u32`, no sign.
fn parse_counter(text: &str) -> Option<u32> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_COUNTER_DIGITS || !bytes.iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    text.parse::<u32>().ok()
}

/// Splits the leading decimal counter (1 to 10 digits, fits `u32`) off `bytes`.
fn split_number(bytes: &[u8]) -> Option<(u32, &[u8])> {
    let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 || digits > MAX_COUNTER_DIGITS {
        return None;
    }
    let number = std::str::from_utf8(bytes.get(..digits)?)
        .ok()?
        .parse::<u32>()
        .ok()?;
    Some((number, bytes.get(digits..)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::harness::{Chunks, End};
    use crate::options::Limits;

    fn set(uids: &[u32]) -> UidSet {
        UidSet::from_sorted(uids).unwrap()
    }

    fn timeouts() -> CommandTimeouts {
        CommandTimeouts {
            idle: Duration::from_millis(300),
            total: Duration::from_secs(5),
        }
    }

    async fn select(data: &str, chunk: usize) -> Result<SelectedAll, ImapError> {
        let mut reader = FetchReader::new(
            Chunks::new(data.as_bytes().to_vec(), vec![chunk], End::Eof),
            &Limits::default(),
        );
        read_select(&mut reader, "A1", timeouts()).await
    }

    async fn moved(data: &str, chunk: usize, sent: &[u32]) -> Result<MoveOutcome, ImapError> {
        let mut reader = FetchReader::new(
            Chunks::new(data.as_bytes().to_vec(), vec![chunk], End::Eof),
            &Limits::default(),
        );
        read_move(&mut reader, "A1", set(sent), timeouts()).await
    }

    const GMAIL_SELECT: &str = concat!(
        "* FLAGS (\\Answered \\Flagged \\Draft \\Deleted \\Seen $Phishing $NotPhishing)\r\n",
        "* OK [PERMANENTFLAGS (\\Answered \\Flagged \\Draft \\Deleted \\Seen $Phishing $NotPhishing \\*)] Flags permitted.\r\n",
        "* OK [UIDVALIDITY 1698765432] UIDs valid.\r\n",
        "* 12000 EXISTS\r\n",
        "* 0 RECENT\r\n",
        "* OK [UIDNEXT 20001] Predicted next UID.\r\n",
        "* OK [HIGHESTMODSEQ 91300] Highest\r\n",
        "A1 OK [READ-WRITE] [Gmail]/All Mail selected. (Success)\r\n"
    );

    #[tokio::test]
    async fn a_gmail_select_answer_in_any_chunking() {
        for chunk in [1, 2, 7, 64, 4096] {
            let selected = select(GMAIL_SELECT, chunk).await.unwrap();
            assert_eq!(
                selected,
                SelectedAll {
                    uidvalidity: 1_698_765_432,
                    exists: 12_000,
                    read_write: true
                },
                "chunk {chunk}"
            );
        }
    }

    #[tokio::test]
    async fn read_write_is_only_what_the_tagged_code_says() {
        let ro = GMAIL_SELECT.replace("[READ-WRITE]", "[READ-ONLY]");
        assert!(!select(&ro, 4096).await.unwrap().read_write);
        let none = GMAIL_SELECT.replace("[READ-WRITE] ", "");
        assert!(!select(&none, 4096).await.unwrap().read_write);
        // The marker in the text of an untagged line or after the code is not the code.
        let hidden = GMAIL_SELECT.replace("A1 OK [READ-WRITE]", "A1 OK x [READ-WRITE]");
        assert!(!select(&hidden, 4096).await.unwrap().read_write);
        let lower = GMAIL_SELECT.replace("[READ-WRITE]", "[read-write]");
        assert!(select(&lower, 4096).await.unwrap().read_write);
    }

    #[tokio::test]
    async fn a_select_answer_with_bad_counters_is_refused() {
        let no_validity = GMAIL_SELECT.replace("* OK [UIDVALIDITY 1698765432] UIDs valid.\r\n", "");
        let no_exists = GMAIL_SELECT.replace("* 12000 EXISTS\r\n", "");
        let zero_validity = GMAIL_SELECT.replace("1698765432", "0");
        let huge_validity = GMAIL_SELECT.replace("1698765432", "4294967296");
        let huge_exists = GMAIL_SELECT.replace("12000", "50000001");
        let wide_exists = GMAIL_SELECT.replace("12000", "99999999999");
        for (data, what) in [
            (no_validity, "no UIDVALIDITY"),
            (no_exists, "no EXISTS"),
            (zero_validity, "UIDVALIDITY 0"),
        ] {
            assert!(
                matches!(select(&data, 4096).await, Err(ImapError::Protocol(_))),
                "{what}"
            );
        }
        // A number that does not fit is not a counter: the line is ignored, and the answer is then incomplete.
        assert!(matches!(
            select(&huge_validity, 4096).await,
            Err(ImapError::Protocol("SELECT answer without UIDVALIDITY"))
        ));
        assert!(matches!(
            select(&wide_exists, 4096).await,
            Err(ImapError::Protocol("SELECT answer without EXISTS"))
        ));
        assert!(matches!(
            select(&huge_exists, 4096).await,
            Err(ImapError::Protocol("EXISTS out of range"))
        ));
        let at_cap = GMAIL_SELECT.replace("12000", "50000000");
        assert_eq!(select(&at_cap, 4096).await.unwrap().exists, 50_000_000);
    }

    #[tokio::test]
    async fn select_statuses_map_to_typed_errors() {
        for (line, expected) in [
            ("A1 NO [THROTTLED] slow\r\n", "Throttled"),
            ("A1 NO [AUTHENTICATIONFAILED] x\r\n", "AuthRejected"),
            ("A1 NO nope\r\n", "No"),
            ("A1 BAD what\r\n", "No"),
            ("* BYE bye\r\n", "ServerBye"),
            (
                "+ more\r\n",
                "Protocol(\"unexpected continuation request\")",
            ),
        ] {
            let error = select(line, 4096).await.unwrap_err();
            assert_eq!(format!("{error:?}"), expected, "{line}");
        }
    }

    #[tokio::test]
    async fn a_select_answer_over_256_kib_is_too_large() {
        let mut data = String::new();
        for _ in 0..30_000 {
            data.push_str("* OK [ALERT] fill fill fill fill\r\n");
        }
        data.push_str(GMAIL_SELECT);
        assert!(matches!(
            select(&data, 4096).await,
            Err(ImapError::TooLarge("SELECT answer"))
        ));
    }

    const GMAIL_MOVE: &str = concat!(
        "* OK [COPYUID 4321 5,9:12 101:105] Moved.\r\n",
        "* 5 EXPUNGE\r\n",
        "* 8 EXPUNGE\r\n",
        "* 8 EXPUNGE\r\n",
        "* 8 EXPUNGE\r\n",
        "* 8 EXPUNGE\r\n",
        "* 11995 EXISTS\r\n",
        "A1 OK [HIGHESTMODSEQ 91310] Success\r\n"
    );

    #[tokio::test]
    async fn a_move_answer_is_counted_and_the_copyuid_is_a_hint() {
        for chunk in [1, 3, 11, 4096] {
            let outcome = moved(GMAIL_MOVE, chunk, &[5, 9, 10, 11, 12]).await.unwrap();
            assert_eq!(outcome.expunged, 5, "chunk {chunk}");
            assert_eq!(outcome.bytes, GMAIL_MOVE.len() as u64);
            let copy = outcome.copyuid.unwrap();
            assert_eq!(copy.uidvalidity, 4321);
            assert_eq!(copy.sources, set(&[5, 9, 10, 11, 12]));
            assert_eq!(copy.destinations, set(&[101, 102, 103, 104, 105]));
        }
        // No COPYUID, no EXPUNGE: a move of nothing that exists is still an `OK`.
        let nothing = moved("A1 OK Success\r\n", 4096, &[5]).await.unwrap();
        assert_eq!((nothing.expunged, nothing.copyuid), (0, None));
    }

    #[tokio::test]
    async fn a_copyuid_that_is_not_canonical_or_complete_is_ignored() {
        for content in [
            "4321 5,9:12 101:104",       // sets of different sizes
            "4321 5,9,10,11,12 101:105", // not canonical
            "4321 5,9:12",               // missing destinations
            "4321 5,9:12 101:105 7",     // a fourth token
            "0 5,9:12 101:105",          // UIDVALIDITY 0
            "x 5,9:12 101:105",
            "4321 * 101:105",
            "4321 5,9:12 101:*",
            "4294967296 5,9:12 101:105",
            "4321  5,9:12 101:105",
            "",
        ] {
            let data =
                format!("* OK [COPYUID {content}] Moved.\r\n* 5 EXPUNGE\r\nA1 OK Success\r\n");
            let outcome = moved(&data, 4096, &[5, 9, 10, 11, 12]).await.unwrap();
            assert_eq!(outcome.copyuid, None, "{content:?}");
            assert_eq!(outcome.expunged, 1);
        }
        // A COPYUID line over 8 KiB counts as a COPYUID and is not read.
        let long = format!(
            "* OK [COPYUID 4321 5 6] {}\r\nA1 OK Success\r\n",
            "x".repeat(MAX_COPYUID_BYTES)
        );
        assert_eq!(moved(&long, 4096, &[5]).await.unwrap().copyuid, None);
        // Two COPYUID lines: the hint is dropped, not merged.
        let two = "* OK [COPYUID 4321 5 6] a\r\n* OK [COPYUID 4321 9 7] b\r\nA1 OK Success\r\n";
        assert_eq!(moved(two, 4096, &[5, 9]).await.unwrap().copyuid, None);
    }

    #[tokio::test]
    async fn a_disagreement_is_a_protocol_error_and_never_a_second_write() {
        // More EXPUNGE lines than UIDs sent.
        let extra = "* 5 EXPUNGE\r\n* 5 EXPUNGE\r\nA1 OK Success\r\n";
        assert!(matches!(
            moved(extra, 4096, &[5]).await,
            Err(ImapError::Protocol("more EXPUNGE lines than UIDs moved"))
        ));
        // A COPYUID source that was not in the set sent.
        let stray = "* OK [COPYUID 4321 5,9 101:102] x\r\n* 5 EXPUNGE\r\nA1 OK Success\r\n";
        assert!(matches!(
            moved(stray, 4096, &[5, 8]).await,
            Err(ImapError::Protocol(
                "COPYUID names UIDs that were not moved"
            ))
        ));
        // The same answer with a refusing status is the refusal, not the disagreement.
        let refused = "* 5 EXPUNGE\r\n* 5 EXPUNGE\r\nA1 NO nope\r\n";
        assert!(matches!(
            moved(refused, 4096, &[5]).await,
            Err(ImapError::MoveRefused)
        ));
    }

    #[tokio::test]
    async fn expunge_lines_are_counted_exactly_and_capped_at_1000() {
        let lines = |n: usize| "* 7 EXPUNGE\r\n".repeat(n);
        let sent: Vec<u32> = (1..=500).collect();
        // 1,000 lines for 500 UIDs is over the UID count (a disagreement); the cap is tested on its own below.
        let data = format!("{}A1 OK Success\r\n", lines(500));
        assert_eq!(moved(&data, 4096, &sent).await.unwrap().expunged, 500);
        let data = format!("{}A1 OK Success\r\n", lines(1_001));
        assert!(matches!(
            moved(&data, 4096, &sent).await,
            Err(ImapError::Protocol("too many EXPUNGE lines"))
        ));
        let data = format!("{}A1 OK Success\r\n", lines(1_000));
        assert!(matches!(
            moved(&data, 4096, &sent).await,
            Err(ImapError::Protocol("more EXPUNGE lines than UIDs moved"))
        ));
        // Lines that are not exactly `* n EXPUNGE` are not counted.
        let noise = concat!(
            "* 0 EXPUNGE\r\n",
            "* x EXPUNGE\r\n",
            "* 5 EXPUNGE extra\r\n",
            "* 5 EXPUNGED\r\n",
            "* 4294967296 EXPUNGE\r\n",
            "* VANISHED 5\r\n",
            "* 5 FETCH (FLAGS ())\r\n",
            "* 5 EXPUNGE\r\n",
            "A1 OK Success\r\n"
        );
        assert_eq!(moved(noise, 1, &[5]).await.unwrap().expunged, 1);
    }

    #[tokio::test]
    async fn move_statuses_map_to_typed_errors() {
        for (line, expected) in [
            ("A1 NO [THROTTLED] slow\r\n", "Throttled"),
            ("A1 NO [UNAVAILABLE] x\r\n", "Throttled"),
            ("A1 NO [AUTHENTICATIONFAILED] x\r\n", "AuthRejected"),
            ("A1 NO [CANNOT] nope\r\n", "MoveRefused"),
            ("A1 NO [TRYCREATE] nope\r\n", "MoveRefused"),
            ("A1 BAD what\r\n", "MoveRefused"),
            ("* BYE going away\r\n", "ServerBye"),
            (
                "+ more\r\n",
                "Protocol(\"unexpected continuation request\")",
            ),
        ] {
            let error = moved(line, 4096, &[5]).await.unwrap_err();
            assert_eq!(format!("{error:?}"), expected, "{line}");
        }
    }

    #[tokio::test]
    async fn a_move_answer_over_256_kib_is_too_large() {
        let mut data = String::new();
        for _ in 0..9_000 {
            data.push_str("* OK [ALERT] fill fill fill fill\r\n");
        }
        data.push_str("A1 OK Success\r\n");
        assert!(matches!(
            moved(&data, 4096, &[5]).await,
            Err(ImapError::TooLarge("MOVE answer"))
        ));
    }

    #[tokio::test]
    async fn a_cut_or_silent_answer_is_a_typed_error() {
        let cut = &GMAIL_MOVE[..GMAIL_MOVE.len() - 10];
        assert!(matches!(
            moved(cut, 4096, &[5, 9, 10, 11, 12]).await,
            Err(ImapError::Network(_))
        ));
        let mut reader = FetchReader::new(
            Chunks::new(b"* 5 EXPUNGE\r\n".to_vec(), vec![4096], End::Stall),
            &Limits::default(),
        );
        let short = CommandTimeouts {
            idle: Duration::from_millis(50),
            total: Duration::from_secs(5),
        };
        let result = read_move(&mut reader, "A1", set(&[5]), short).await;
        assert!(
            matches!(result, Err(ImapError::Timeout { op: "command" })),
            "{result:?}"
        );
    }

    #[test]
    fn the_move_budget_is_60_seconds_of_silence_and_120_in_all() {
        let t = move_timeouts(Duration::from_secs(60));
        assert_eq!(t.idle, Duration::from_secs(60));
        assert_eq!(t.total, Duration::from_secs(120));
    }

    #[test]
    fn no_peer_text_reaches_an_error() {
        let text = "SENTINEL_PEER_TEXT";
        let sentinel =
            format!("* OK [COPYUID 1 5 6] {text}\r\n* 5 EXPUNGE\r\nA1 NO [CANNOT] {text}\r\n");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let error = runtime.block_on(moved(&sentinel, 4096, &[5])).unwrap_err();
        assert!(!format!("{error:?} {error}").contains(text));
    }
}
