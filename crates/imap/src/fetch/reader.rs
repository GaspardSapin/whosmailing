//! `FetchReader`: buffered reads from the guarded stream, response framing, tagged completion (spec 04
//! section 5.3).
//!
//! The reader owns one byte buffer and a cursor into it. It finds the end of a response incrementally (a
//! resumable scan position, so a response that arrives in a hundred pieces is scanned once): a line ends at LF, a
//! line that ends in `{n}` CRLF continues after `n` literal bytes with the next line. Every bound is checked
//! before the bytes it limits are read: a line, a literal (at its announcement), a whole response, the bytes of
//! the command, the idle time and the total time. The whole response is then contiguous in the buffer and is
//! parsed once, borrowed, before the cursor moves on.
//!
//! The reader works on any `AsyncRead`. The production stream is the `GuardedStream`, which bounds the same
//! things one layer down; the duplicate is deliberate, so this file is also safe on a bare stream in tests.

use std::borrow::Cow;
use std::ops::ControlFlow;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::time::Instant;
use whosmailing_net::NetError;

use super::parse::{self, Frame, Tagged};
use super::{FetchSummary, FetchedMessage, UidRange};
use crate::error::ImapError;
use crate::options::Limits;

/// Size of the buffer at the start and after a large response.
pub(crate) const INITIAL_BUFFER: usize = 64 * 1024;
/// Room kept above the response bound, so that the data read ahead of a response never needs a bigger buffer.
const READ_AHEAD: usize = 64 * 1024;
/// A buffer bigger than this shrinks back once it is empty enough.
const SHRINK_ABOVE: usize = 256 * 1024;
/// Compaction starts when less than this is free at the end of the buffer.
const MIN_FREE: usize = 8 * 1024;
/// Most bytes one command may make us read (spec 04 section 5.5).
pub(crate) const MAX_COMMAND_BYTES: u64 = 128 * 1024 * 1024;
/// Time one command may take in all (spec 04 section 5.3).
pub(crate) const COMMAND_TOTAL_TIMEOUT: Duration = Duration::from_secs(300);
/// The error text of a tagged `NO` or `BAD` to the `UID FETCH`: the session stays in sync after it.
pub(crate) const FETCH_REFUSED: &str = "FETCH refused";
/// Most digits of a literal length (more is far above any limit).
const MAX_LITERAL_DIGITS: usize = 18;

/// The two time budgets of one command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CommandTimeouts {
    /// Longest silence between two reads.
    pub(crate) idle: Duration,
    /// Longest time for the whole command.
    pub(crate) total: Duration,
}

/// What a finished `UID FETCH` produced.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FetchOutcome {
    /// The public counts.
    pub(crate) summary: FetchSummary,
    /// The callback asked to stop: the tagged completion was not read and the connection must be dropped.
    pub(crate) stopped_early: bool,
}

/// Where the scan of the response stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scan {
    /// Looking for the end of a line.
    Line,
    /// Inside a literal: this many bytes to pass.
    Literal(usize),
}

/// What to do after one response was handled (the borrow of the buffer ends before the cursor moves).
pub(super) enum Step {
    /// Read the next response.
    Continue,
    /// The callback asked to stop: the tagged completion stays unread.
    Stop,
    /// The tagged completion arrived.
    Done(Tagged),
    /// The command failed.
    Fail(ImapError),
}

/// Buffered, framing reader of the responses of one command at a time.
pub(crate) struct FetchReader<R> {
    reader: R,
    buf: Vec<u8>,
    /// First byte of the response being framed.
    start: usize,
    /// End of the valid bytes.
    end: usize,
    /// Start of the line being scanned.
    line_start: usize,
    /// Everything before this has been scanned.
    scan: usize,
    state: Scan,
    max_line: usize,
    max_literal: usize,
    max_response: usize,
    max_command_bytes: u64,
    total_read: u64,
    command_base: u64,
    peak_buffer: usize,
}

impl<R: AsyncRead + Unpin> FetchReader<R> {
    /// A reader over `reader` that enforces `limits` (`max_line`, `max_literal`, `max_response`).
    pub(crate) fn new(reader: R, limits: &Limits) -> FetchReader<R> {
        FetchReader {
            reader,
            buf: vec![0; INITIAL_BUFFER],
            start: 0,
            end: 0,
            line_start: 0,
            scan: 0,
            state: Scan::Line,
            max_line: limits.max_line,
            max_literal: limits.max_literal,
            max_response: limits.max_response,
            max_command_bytes: MAX_COMMAND_BYTES,
            total_read: 0,
            command_base: 0,
            peak_buffer: INITIAL_BUFFER,
        }
    }

    /// A reader that starts with `pending` bytes already read (what the previous reader on the same stream had
    /// read past the end of its command: normally nothing, at most the start of an unsolicited response).
    pub(crate) fn with_pending(reader: R, limits: &Limits, pending: &[u8]) -> FetchReader<R> {
        let mut this = FetchReader::new(reader, limits);
        if pending.len() > this.buf.len() {
            this.buf.resize(pending.len(), 0);
        }
        if let Some(room) = this.buf.get_mut(..pending.len()) {
            room.copy_from_slice(pending);
            this.end = pending.len();
        }
        this
    }

    /// Ends the reader and returns the bytes it read but did not consume.
    pub(crate) fn into_pending(self) -> Vec<u8> {
        self.buf
            .get(self.start..self.end)
            .unwrap_or_default()
            .to_vec()
    }

    /// The same reader with another bound for the bytes of one command (tests).
    pub(crate) fn with_max_command_bytes(mut self, max: u64) -> FetchReader<R> {
        self.max_command_bytes = max;
        self
    }

    /// The largest the buffer ever was, in bytes.
    pub(crate) fn peak_buffer(&self) -> usize {
        self.peak_buffer
    }

    /// Reads responses until the tagged completion of `tag` and returns its status, discarding everything else.
    ///
    /// Input: the tag of the command already sent; `tolerate_bye` is true for `LOGOUT`, whose `* BYE` is
    /// expected. Errors: `ServerBye`, `Throttled`, `AuthRejected`, `Protocol`, `TooLarge`, `Timeout`, `Network`.
    pub(crate) async fn await_completion(
        &mut self,
        tag: &str,
        tolerate_bye: bool,
        timeouts: CommandTimeouts,
    ) -> Result<(), ImapError> {
        self.command_base = self.total_read;
        let deadline = Instant::now() + timeouts.total;
        loop {
            let len = self.next_response(deadline, timeouts.idle).await?;
            let step = match parse::classify(self.response(len), tag.as_bytes()) {
                Frame::Bye if !tolerate_bye => Step::Fail(ImapError::ServerBye),
                Frame::Tagged(status) => Step::Done(status),
                Frame::Continuation => {
                    Step::Fail(ImapError::Protocol("unexpected continuation request"))
                }
                _ => Step::Continue,
            };
            self.consume(len);
            match step {
                Step::Done(status) => return completion(status, "command refused"),
                Step::Fail(error) => return Err(error),
                Step::Continue | Step::Stop => {}
            }
        }
    }

    /// Reads the responses of one `UID FETCH` of `range` (already sent under `tag`) and hands every accepted one
    /// to `on_message`, in arrival order.
    ///
    /// A response is accepted when its items parse, it carries `RFC822.SIZE` and the header section (`NIL`
    /// counts), its UID is inside `range` and strictly above the previous accepted UID; any other `FETCH`
    /// response is counted as skipped, never an error. The size and header rule keeps an unsolicited update of
    /// flags (`* n FETCH (UID u FLAGS (..) MODSEQ (m))`, which a server may send at any time once `CONDSTORE`
    /// is enabled) from becoming a message of size 0 with no sender (spec 05 section 20, item 3). Errors: `ServerBye`,
    /// `Throttled`, `AuthRejected`, `Protocol` (`BAD`, other `NO`, a continuation request), `TooLarge`, `Timeout`,
    /// `Network`. Messages already delivered stay delivered.
    pub(crate) async fn fetch<F>(
        &mut self,
        tag: &str,
        range: UidRange,
        timeouts: CommandTimeouts,
        mut on_message: F,
    ) -> Result<FetchOutcome, ImapError>
    where
        F: FnMut(FetchedMessage<'_>) -> ControlFlow<()>,
    {
        self.begin_command();
        let deadline = Instant::now() + timeouts.total;
        let mut outcome = FetchOutcome::default();
        let mut last_uid = 0_u32;
        let mut scratch: Vec<Cow<'static, str>> = Vec::new();
        loop {
            let len = self.next_response(deadline, timeouts.idle).await?;
            let step = match parse::classify(self.response(len), tag.as_bytes()) {
                Frame::Fetch(body) => {
                    let mut labels: Vec<Cow<'_, str>> = std::mem::take(&mut scratch);
                    labels.clear();
                    let step = match parse::parse_items(body, &mut labels) {
                        Ok(items)
                            if items.has_size
                                && items.has_header
                                && (range.lo()..=range.hi()).contains(&items.uid)
                                && items.uid > last_uid =>
                        {
                            last_uid = items.uid;
                            outcome.summary.accepted = outcome.summary.accepted.saturating_add(1);
                            outcome.summary.dropped_labels = outcome
                                .summary
                                .dropped_labels
                                .saturating_add(items.dropped_labels);
                            let flow = on_message(FetchedMessage {
                                uid: items.uid,
                                size: items.size,
                                internal_date: items.internal_date,
                                flags: items.flags,
                                gm_msgid: items.gm_msgid,
                                gm_thrid: items.gm_thrid,
                                labels: &labels,
                                header: items.header,
                            });
                            if flow.is_break() {
                                Step::Stop
                            } else {
                                Step::Continue
                            }
                        }
                        _ => {
                            outcome.summary.skipped = outcome.summary.skipped.saturating_add(1);
                            Step::Continue
                        }
                    };
                    scratch = recycle(labels);
                    step
                }
                Frame::Bye => Step::Fail(ImapError::ServerBye),
                Frame::Tagged(status) => Step::Done(status),
                Frame::Continuation => {
                    Step::Fail(ImapError::Protocol("unexpected continuation request"))
                }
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

    /// Reads the responses of one command that is not a `FETCH` (already sent under `tag`) up to its tagged
    /// completion, handing every whole framed response to `on_response` with a flag that tells whether it is the
    /// tagged one. Used by the Trash move for the answers of its two write lines (spec 07 section 6.4); the
    /// reader owns the framing and the bounds, the callback owns the meaning.
    ///
    /// A `* BYE` is `ServerBye` and a continuation request is `Protocol`, as in every loop. The callback may fail
    /// the command with an error of its own. Output: the tagged status and the bytes read for this command; the
    /// caller maps the status. Errors: `ServerBye`, `Protocol`, `TooLarge`, `Timeout`, `Network` and the
    /// callback's.
    pub(crate) async fn answer<F>(
        &mut self,
        tag: &str,
        timeouts: CommandTimeouts,
        mut on_response: F,
    ) -> Result<(Tagged, u64), ImapError>
    where
        F: FnMut(&[u8], bool) -> Result<(), ImapError>,
    {
        self.begin_command();
        let deadline = Instant::now() + timeouts.total;
        loop {
            let len = self.next_response(deadline, timeouts.idle).await?;
            let response = self.response(len);
            let step = match parse::classify(response, tag.as_bytes()) {
                Frame::Bye => Step::Fail(ImapError::ServerBye),
                Frame::Continuation => {
                    Step::Fail(ImapError::Protocol("unexpected continuation request"))
                }
                Frame::Tagged(status) => match on_response(response, true) {
                    Ok(()) => Step::Done(status),
                    Err(error) => Step::Fail(error),
                },
                Frame::Fetch(_) | Frame::Search(_) | Frame::Other => {
                    match on_response(response, false) {
                        Ok(()) => Step::Continue,
                        Err(error) => Step::Fail(error),
                    }
                }
            };
            self.consume(len);
            match step {
                Step::Done(status) => return Ok((status, self.command_bytes())),
                Step::Fail(error) => return Err(error),
                Step::Continue | Step::Stop => {}
            }
        }
    }

    /// Starts counting the bytes of a new command.
    pub(super) fn begin_command(&mut self) {
        self.command_base = self.total_read;
    }

    /// Bytes read since the current command began.
    pub(super) fn command_bytes(&self) -> u64 {
        self.total_read.saturating_sub(self.command_base)
    }

    /// The bytes of the framed response of length `len`.
    pub(super) fn response(&self, len: usize) -> &[u8] {
        self.buf
            .get(self.start..self.start.saturating_add(len))
            .unwrap_or_default()
    }

    /// Reads until one whole response is in the buffer; returns its length (it starts at `self.start`).
    pub(super) async fn next_response(
        &mut self,
        deadline: Instant,
        idle: Duration,
    ) -> Result<usize, ImapError> {
        loop {
            if let Some(len) = self.frame()? {
                return Ok(len);
            }
            self.fill(deadline, idle).await?;
        }
    }

    /// Advances the scan over the bytes in the buffer. `Some(len)` when a response is complete.
    fn frame(&mut self) -> Result<Option<usize>, ImapError> {
        loop {
            match self.state {
                Scan::Literal(remaining) => {
                    let take = remaining.min(self.end - self.scan);
                    self.scan += take;
                    if take < remaining {
                        self.state = Scan::Literal(remaining - take);
                        return Ok(None);
                    }
                    self.state = Scan::Line;
                    self.line_start = self.scan;
                }
                Scan::Line => {
                    let pending = self.buf.get(self.scan..self.end).unwrap_or_default();
                    let Some(at) = pending.iter().position(|&b| b == b'\n') else {
                        self.scan = self.end;
                        self.check_open_bounds()?;
                        return Ok(None);
                    };
                    self.scan += at + 1;
                    if self.scan - self.line_start > self.max_line {
                        return Err(ImapError::TooLarge("response line"));
                    }
                    if self.scan - self.start > self.max_response {
                        return Err(ImapError::TooLarge("response"));
                    }
                    let line = self.buf.get(self.line_start..self.scan).unwrap_or_default();
                    match self.literal_announcement(line)? {
                        None => return Ok(Some(self.scan - self.start)),
                        Some(n) => {
                            let total = (self.scan - self.start).saturating_add(n);
                            if total > self.max_response {
                                return Err(ImapError::TooLarge("response"));
                            }
                            self.line_start = self.scan;
                            self.state = if n == 0 { Scan::Line } else { Scan::Literal(n) };
                        }
                    }
                }
            }
        }
    }

    /// Bounds that apply to a line or response still open at the end of the buffer.
    fn check_open_bounds(&self) -> Result<(), ImapError> {
        if self.scan - self.line_start > self.max_line {
            return Err(ImapError::TooLarge("response line"));
        }
        if self.scan - self.start > self.max_response {
            return Err(ImapError::TooLarge("response"));
        }
        Ok(())
    }

    /// The length announced by a line ending in `{n}` CRLF or `{n+}` CRLF, `None` for any other line.
    ///
    /// Errors: `TooLarge("literal")` when `n` has more than 18 digits or exceeds `max_literal`.
    fn literal_announcement(&self, line: &[u8]) -> Result<Option<usize>, ImapError> {
        let Some(body) = line.strip_suffix(b"\r\n") else {
            return Ok(None);
        };
        let Some(body) = body.strip_suffix(b"}") else {
            return Ok(None);
        };
        let body = body.strip_suffix(b"+").unwrap_or(body);
        let digits = body.iter().rev().take_while(|b| b.is_ascii_digit()).count();
        let before = body.len().checked_sub(digits + 1).and_then(|i| body.get(i));
        if digits == 0 || before != Some(&b'{') {
            return Ok(None);
        }
        if digits > MAX_LITERAL_DIGITS {
            return Err(ImapError::TooLarge("literal"));
        }
        let text = body.get(body.len() - digits..).unwrap_or_default();
        let mut n: u64 = 0;
        for &b in text {
            n = n * 10 + u64::from(b - b'0');
        }
        match usize::try_from(n) {
            Ok(n) if n <= self.max_literal => Ok(Some(n)),
            _ => Err(ImapError::TooLarge("literal")),
        }
    }

    /// Reads once into the free part of the buffer (making room first), under both time budgets.
    async fn fill(&mut self, deadline: Instant, idle: Duration) -> Result<(), ImapError> {
        self.make_room()?;
        let now = Instant::now();
        if now >= deadline {
            return Err(ImapError::Timeout { op: "command" });
        }
        let wait = idle.min(deadline - now);
        let free = self.buf.get_mut(self.end..).unwrap_or_default();
        let read = tokio::time::timeout(wait, self.reader.read(free))
            .await
            .map_err(|_| ImapError::Timeout { op: "command" })?;
        let n = read.map_err(|e| ImapError::from_io(&e))?;
        if n == 0 {
            return Err(ImapError::Network(NetError::Closed));
        }
        self.end += n;
        self.total_read = self.total_read.saturating_add(n as u64);
        if self.command_bytes() > self.max_command_bytes {
            return Err(ImapError::TooLarge("fetch command"));
        }
        Ok(())
    }

    /// Frees space at the end of the buffer: resets when empty, compacts the unread tail to the front, grows up
    /// to `max_response + 64 KiB`.
    fn make_room(&mut self) -> Result<(), ImapError> {
        if self.start == self.end {
            self.start = 0;
            self.end = 0;
            self.line_start = 0;
            self.scan = 0;
        }
        let free = self.buf.len() - self.end;
        if self.start > 0 && (free < MIN_FREE || self.start >= self.buf.len() / 2) {
            self.compact();
        }
        if self.buf.len() == self.end {
            let cap = self.max_response.saturating_add(READ_AHEAD);
            let grown = self.buf.len().saturating_mul(2).min(cap);
            if grown <= self.buf.len() {
                return Err(ImapError::TooLarge("response"));
            }
            self.buf.resize(grown, 0);
            self.peak_buffer = self.peak_buffer.max(grown);
        }
        Ok(())
    }

    /// Moves the unread tail to the front of the buffer.
    fn compact(&mut self) {
        let shift = self.start;
        if shift == 0 || self.end > self.buf.len() {
            return;
        }
        self.buf.copy_within(shift..self.end, 0);
        self.start = 0;
        self.end -= shift;
        self.line_start -= shift;
        self.scan -= shift;
    }

    /// Moves past a handled response and shrinks a buffer that a large response had grown.
    pub(super) fn consume(&mut self, len: usize) {
        self.start += len;
        self.line_start = self.start;
        self.scan = self.start;
        self.state = Scan::Line;
        if self.start == self.end {
            self.start = 0;
            self.end = 0;
            self.line_start = 0;
            self.scan = 0;
        }
        if self.buf.len() > SHRINK_ABOVE && self.end - self.start <= INITIAL_BUFFER / 2 {
            self.compact();
            self.buf.truncate(INITIAL_BUFFER);
            self.buf.shrink_to(INITIAL_BUFFER);
        }
    }
}

/// The result of a tagged completion.
pub(super) fn completion(status: Tagged, refused: &'static str) -> Result<(), ImapError> {
    match status {
        Tagged::Ok => Ok(()),
        Tagged::Throttled => Err(ImapError::Throttled),
        Tagged::AuthFailed => Err(ImapError::AuthRejected),
        Tagged::Refused => Err(ImapError::Protocol(refused)),
    }
}

/// Empties `labels` and returns its allocation for the next response (a safe change of lifetime: the
/// `collect` below reuses the buffer of the consumed vector, and there is nothing in it to convert).
pub(super) fn recycle(mut labels: Vec<Cow<'_, str>>) -> Vec<Cow<'static, str>> {
    labels.clear();
    labels.into_iter().map(|_| Cow::Borrowed("")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::harness::{Chunks, End};
    use tokio::io::AsyncWriteExt;

    fn timeouts() -> CommandTimeouts {
        CommandTimeouts {
            idle: Duration::from_millis(300),
            total: Duration::from_secs(5),
        }
    }

    fn range(lo: u32, hi: u32) -> UidRange {
        UidRange::new(lo, hi).unwrap()
    }

    fn response(uid: u32) -> String {
        format!(
            "* {uid} FETCH (UID {uid} RFC822.SIZE 100 FLAGS (\\Seen) X-GM-LABELS (\\Inbox) BODY[HEADER.FIELDS (FROM TO DATE)] {{9}}\r\nFrom: a\r\n)\r\n"
        )
    }

    async fn collect(
        data: Vec<u8>,
        chunk: usize,
        range: UidRange,
    ) -> (Vec<u32>, Result<FetchOutcome, ImapError>) {
        let mut reader =
            FetchReader::new(Chunks::new(data, vec![chunk], End::Eof), &Limits::default());
        let mut uids = Vec::new();
        let result = reader
            .fetch("A1", range, timeouts(), |m| {
                uids.push(m.uid);
                ControlFlow::Continue(())
            })
            .await;
        (uids, result)
    }

    fn transcript(uids: &[u32]) -> Vec<u8> {
        let mut out = String::from("* 5 EXISTS\r\n");
        for &uid in uids {
            out.push_str(&response(uid));
        }
        out.push_str("A1 OK Success\r\n");
        out.into_bytes()
    }

    #[tokio::test]
    async fn every_chunk_size_gives_the_same_messages() {
        let data = transcript(&[1, 2, 3, 10, 11]);
        for chunk in [1, 2, 3, 7, 64, 4096, 1 << 20] {
            let (uids, result) = collect(data.clone(), chunk, range(1, 100)).await;
            assert_eq!(uids, [1, 2, 3, 10, 11], "chunk {chunk}");
            let outcome = result.unwrap();
            assert_eq!(outcome.summary.accepted, 5);
            assert_eq!(outcome.summary.skipped, 0);
            assert_eq!(outcome.summary.bytes, data.len() as u64);
            assert!(!outcome.stopped_early);
        }
    }

    #[tokio::test]
    async fn an_unsolicited_flags_update_is_never_a_message_in_header_mode() {
        // Spec 05 section 20, item 3: with CONDSTORE enabled a server may interleave `FETCH` lines that carry only
        // flags and a mod-sequence. Inside the window and above the last UID, they used to become size-0 messages.
        let mut data = String::new();
        data.push_str(&response(1));
        data.push_str("* 9 FETCH (UID 2 FLAGS (\\Seen) MODSEQ (77))\r\n");
        data.push_str("* 9 FETCH (UID 3 FLAGS () X-GM-LABELS (\\Inbox) MODSEQ (78))\r\n");
        data.push_str("* 9 FETCH (UID 4 MODSEQ (79))\r\n");
        data.push_str("* 9 FETCH (UID 5 RFC822.SIZE 10)\r\n");
        data.push_str("* 9 FETCH (UID 6 BODY[HEADER.FIELDS (FROM TO DATE)] NIL)\r\n");
        data.push_str(&response(7));
        // Only a size and a header section together make a message; NIL counts as a header section.
        data.push_str(
            "* 9 FETCH (UID 8 RFC822.SIZE 10 BODY[HEADER.FIELDS (FROM TO DATE)] NIL MODSEQ (80))\r\n",
        );
        data.push_str("A1 OK Success\r\n");
        for chunk in [1, 7, 4096] {
            let (uids, result) = collect(data.clone().into_bytes(), chunk, range(1, 100)).await;
            assert_eq!(uids, [1, 7, 8], "chunk {chunk}");
            let outcome = result.unwrap();
            assert_eq!((outcome.summary.accepted, outcome.summary.skipped), (3, 5));
        }
    }

    #[tokio::test]
    async fn range_and_order_are_enforced_by_the_reader() {
        let data = transcript(&[5, 5, 4, 6, 100, 7, 0]);
        let (uids, result) = collect(data, 4096, range(5, 50)).await;
        assert_eq!(uids, [5, 6, 7]);
        let outcome = result.unwrap();
        assert_eq!((outcome.summary.accepted, outcome.summary.skipped), (3, 4));
    }

    #[tokio::test]
    async fn break_stops_without_reading_the_completion() {
        let data = transcript(&[1, 2, 3]);
        let mut reader =
            FetchReader::new(Chunks::new(data, vec![4096], End::Eof), &Limits::default());
        let mut seen = 0;
        let outcome = reader
            .fetch("A1", range(1, 10), timeouts(), |_| {
                seen += 1;
                ControlFlow::Break(())
            })
            .await
            .unwrap();
        assert_eq!(seen, 1);
        assert!(outcome.stopped_early);
        assert_eq!(outcome.summary.accepted, 1);
    }

    #[tokio::test]
    async fn tagged_statuses_map_to_typed_errors() {
        for (line, expected) in [
            ("A1 NO [THROTTLED] slow down\r\n", "Throttled"),
            ("A1 NO [UNAVAILABLE] x\r\n", "Throttled"),
            ("A1 NO [OVERQUOTA] x\r\n", "Throttled"),
            ("A1 NO [AUTHENTICATIONFAILED] x\r\n", "AuthRejected"),
            ("A1 NO nope\r\n", "Protocol(\"FETCH refused\")"),
            ("A1 BAD what\r\n", "Protocol(\"FETCH refused\")"),
            ("* BYE going away\r\n", "ServerBye"),
            (
                "+ send more\r\n",
                "Protocol(\"unexpected continuation request\")",
            ),
        ] {
            let (_, result) = collect(line.as_bytes().to_vec(), 4096, range(1, 10)).await;
            assert_eq!(format!("{:?}", result.unwrap_err()), expected, "{line}");
        }
    }

    #[tokio::test]
    async fn eof_mid_response_is_a_closed_connection() {
        let mut data = transcript(&[1, 2]);
        data.truncate(data.len() - 40);
        let (uids, result) = collect(data, 4096, range(1, 10)).await;
        assert_eq!(uids, [1]);
        assert!(matches!(result, Err(ImapError::Network(NetError::Closed))));
    }

    #[tokio::test]
    async fn a_silent_peer_times_out() {
        let data = transcript(&[1]);
        let cut = data.len() - 5;
        let source = Chunks::new(data.get(..cut).unwrap().to_vec(), vec![4096], End::Stall);
        let mut reader = FetchReader::new(source, &Limits::default());
        let result = reader
            .fetch(
                "A1",
                range(1, 10),
                CommandTimeouts {
                    idle: Duration::from_millis(50),
                    total: Duration::from_secs(5),
                },
                |_| ControlFlow::Continue(()),
            )
            .await;
        assert!(
            matches!(result, Err(ImapError::Timeout { op: "command" })),
            "{result:?}"
        );
    }

    #[tokio::test]
    async fn a_slow_drip_hits_the_total_deadline() {
        // One byte every 20 ms never trips the 100 ms idle timeout, but the 150 ms total does.
        let (client, mut server) = tokio::io::duplex(64);
        let writer = tokio::spawn(async move {
            for b in "* 1 FETCH (UID 1 FLAGS (\\Seen) X-LONG 1)\r\n"
                .bytes()
                .cycle()
                .take(400)
            {
                if server.write_all(&[b]).await.is_err() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
        let mut reader = FetchReader::new(client, &Limits::default());
        let result = reader
            .fetch(
                "A1",
                range(1, 10),
                CommandTimeouts {
                    idle: Duration::from_millis(100),
                    total: Duration::from_millis(150),
                },
                |_| ControlFlow::Continue(()),
            )
            .await;
        assert!(
            matches!(result, Err(ImapError::Timeout { op: "command" })),
            "{result:?}"
        );
        writer.abort();
    }

    #[tokio::test]
    async fn bounds_are_checked_before_the_bytes_arrive() {
        let limits = Limits {
            max_line: 1000,
            max_literal: 5000,
            max_response: 8000,
            max_mailboxes: 10,
        };
        let run = |data: Vec<u8>| async move {
            let mut reader = FetchReader::new(Chunks::new(data, vec![4096], End::Stall), &limits);
            reader
                .fetch(
                    "A1",
                    range(1, 10),
                    timeouts(),
                    |_| ControlFlow::Continue(()),
                )
                .await
                .map(|_| ())
        };
        // A literal that announces 2 GiB: refused at the announcement, nothing waits for its bytes.
        let huge =
            run(b"* 1 FETCH (UID 1 BODY[HEADER.FIELDS (FROM TO DATE)] {2147483648}\r\n".to_vec())
                .await;
        assert!(
            matches!(huge, Err(ImapError::TooLarge("literal"))),
            "{huge:?}"
        );
        let digits = run(b"* 1 FETCH (UID 1 X {1234567890123456789012}\r\n".to_vec()).await;
        assert!(
            matches!(digits, Err(ImapError::TooLarge("literal"))),
            "{digits:?}"
        );
        // An endless line.
        let line = run(vec![b'x'; 5000]).await;
        assert!(
            matches!(line, Err(ImapError::TooLarge("response line"))),
            "{line:?}"
        );
        // A chain of literals that stays under the literal bound each time but not under the response bound.
        let mut chain = Vec::new();
        for _ in 0..3 {
            chain.extend_from_slice(b"* 1 FETCH (UID 1 X {4000}\r\n");
            chain.extend_from_slice(&[b'a'; 4000]);
        }
        let chain = run(chain).await;
        assert!(
            matches!(chain, Err(ImapError::TooLarge("response"))),
            "{chain:?}"
        );
        // Within bounds the same literal is fine.
        let mut ok = b"* 1 FETCH (UID 1 X {4000}\r\n".to_vec();
        ok.extend_from_slice(&[b'a'; 4000]);
        ok.extend_from_slice(b")\r\nA1 OK done\r\n");
        assert!(run(ok).await.is_ok());
    }

    #[tokio::test]
    async fn the_command_byte_cap_stops_a_flood() {
        let mut data = Vec::new();
        for _ in 0..200 {
            data.extend_from_slice(b"* 7 EXISTS\r\n");
        }
        let mut reader =
            FetchReader::new(Chunks::new(data, vec![100], End::Stall), &Limits::default())
                .with_max_command_bytes(1000);
        let result = reader
            .fetch(
                "A1",
                range(1, 10),
                timeouts(),
                |_| ControlFlow::Continue(()),
            )
            .await;
        assert!(
            matches!(result, Err(ImapError::TooLarge("fetch command"))),
            "{result:?}"
        );
    }

    #[tokio::test]
    async fn the_buffer_grows_for_a_big_response_and_shrinks_back() {
        let big = 900 * 1024;
        let mut data = format!(
            "* 1 FETCH (UID 1 RFC822.SIZE 1 BODY[HEADER.FIELDS (FROM TO DATE)] {{{big}}}\r\n"
        )
        .into_bytes();
        data.extend(std::iter::repeat_n(b'h', big));
        data.extend_from_slice(b")\r\n");
        data.extend(transcript(&[2, 3]));
        let mut reader = FetchReader::new(
            Chunks::new(data, vec![16 * 1024], End::Eof),
            &Limits::default(),
        );
        let mut sizes = Vec::new();
        let outcome = reader
            .fetch("A1", range(1, 10), timeouts(), |m| {
                sizes.push(m.header.len());
                ControlFlow::Continue(())
            })
            .await
            .unwrap();
        assert_eq!(sizes, [big, 9, 9]);
        assert_eq!(outcome.summary.accepted, 3);
        assert!(reader.peak_buffer() > big);
        assert!(reader.peak_buffer() <= Limits::default().max_response + 64 * 1024);
        assert!(
            reader.buf.len() <= INITIAL_BUFFER,
            "shrunk back: {}",
            reader.buf.len()
        );
    }

    #[tokio::test]
    async fn await_completion_discards_everything_before_the_tag() {
        let data = b"* 3 EXISTS\r\n* OK [ALERT] hi {5}\r\nabcde\r\nA9 OK earlier\r\nA7 OK NOOP completed\r\n".to_vec();
        let mut reader = FetchReader::new(Chunks::new(data, vec![3], End::Eof), &Limits::default());
        reader
            .await_completion("A7", false, timeouts())
            .await
            .unwrap();
        let bye = b"* BYE bye\r\nA8 OK LOGOUT completed\r\n".to_vec();
        let mut reader = FetchReader::new(
            Chunks::new(bye.clone(), vec![5], End::Eof),
            &Limits::default(),
        );
        assert!(matches!(
            reader.await_completion("A8", false, timeouts()).await,
            Err(ImapError::ServerBye)
        ));
        let mut reader = FetchReader::new(Chunks::new(bye, vec![5], End::Eof), &Limits::default());
        reader
            .await_completion("A8", true, timeouts())
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_second_command_continues_on_the_same_buffer() {
        let mut data = transcript(&[1, 2]);
        data.extend_from_slice(response(20).as_bytes());
        data.extend_from_slice(b"A2 OK again\r\n");
        let total = data.len() as u64;
        let mut reader =
            FetchReader::new(Chunks::new(data, vec![50], End::Eof), &Limits::default());
        let first = reader
            .fetch(
                "A1",
                range(1, 10),
                timeouts(),
                |_| ControlFlow::Continue(()),
            )
            .await
            .unwrap();
        assert_eq!(first.summary.accepted, 2);
        let mut uids = Vec::new();
        let second = reader
            .fetch("A2", range(10, 30), timeouts(), |m| {
                uids.push(m.uid);
                ControlFlow::Continue(())
            })
            .await
            .unwrap();
        assert_eq!(uids, [20]);
        // Reads may run ahead into the next command: only the sum is exact.
        assert_eq!(first.summary.bytes + second.summary.bytes, total);
    }
}
