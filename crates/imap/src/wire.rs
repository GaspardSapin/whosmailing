//! The guarded stream under `async-imap` (spec 03 section 6.3, layer 3, and section 6.5).
//!
//! * **Write side, [`WriteGuard`].** Outgoing bytes are buffered until CRLF, the line is checked against the
//!   allow-list of [`ReadOnlyCommand`] (or, right after `AUTHENTICATE`, against the SASL line rule) and
//!   only then handed to the socket. A refused line poisons the stream: the bytes are never sent, and every later
//!   write fails too. Under [`Policy::TrashMove`] (step 7) the allow-list is the closed grammar of
//!   `TrashMoveCommand` plus the armed scope: the `SELECT` of the armed `\All` name, once, and the `UID MOVE` to the
//!   armed `\Trash` name, only after it.
//! * **Read side, [`ResponseFramer`].** An O(1) state machine, independent of how the bytes are chunked, that
//!   counts the bytes, bounds every line and every announced literal before the literal is read, and notes the
//!   `[READ-ONLY]` marker of an `EXAMINE` answer.
//!
//! [`GuardedStream`] glues both onto any `AsyncRead + AsyncWrite` stream. Failures cross `async-imap` as an
//! `io::Error` wrapping a [`WireFault`], which the session turns back into `ImapError::TooLarge` or `Refused`.

use std::fmt;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::task::{Context, Poll, ready};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::command::{ReadOnlyCommand, valid_tag};
use crate::options::AuthMechanism;
use crate::trash::{ScopeCell, TrashMoveCommand, TrashMoveScope};

/// Most SASL lines the guard lets through after `AUTHENTICATE` (the response and an empty answer to the error
/// challenge, with one spare). The same for both mechanisms.
const MAX_SASL_LINES: u8 = 3;
/// Longest SASL line, in bytes.
const MAX_SASL_LINE_BYTES: usize = 4096;
/// The marker of a read-only answer, matched ASCII case-insensitively.
const READ_ONLY_MARKER: &[u8] = b"[READ-ONLY]";
/// A literal length with more digits than this is far above any limit.
const MAX_LITERAL_DIGITS: u32 = 18;

/// Why the wire layer failed. Carried inside an `io::Error` through `async-imap`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WireFault {
    /// The write guard refused an outgoing line (a bug of ours).
    Refused(&'static str),
    /// A response line, literal or list exceeds its bound.
    TooLarge(&'static str),
}

impl fmt::Display for WireFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WireFault::Refused(why) => write!(f, "refused by the write guard: {why}"),
            WireFault::TooLarge(what) => write!(f, "too large: {what}"),
        }
    }
}

impl std::error::Error for WireFault {}

impl WireFault {
    /// The fault wrapped in an `io::Error`.
    pub(crate) fn into_io(self) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, self)
    }

    /// The fault inside `error`, if it is one of ours.
    pub(crate) fn from_io(error: &io::Error) -> Option<WireFault> {
        error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<WireFault>())
            .copied()
    }
}

/// What a guard allows. `TrashMove` (step 7) is constructed only by `trash/`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Policy {
    /// `EXAMINE` and the read commands of steps 3 to 7. Every session but the Trash move's.
    ReadOnly,
    /// The closed grammar of the Trash move (spec 07 section 5.1): the shared lines, `SELECT` of the armed `\All`
    /// once, `UID MOVE` to the armed `\Trash` after it.
    TrashMove,
}

/// Where the guard is in the conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Tagged commands.
    Command,
    /// SASL lines after `AUTHENTICATE`; `left` more are allowed.
    Sasl { left: u8 },
}

/// The write allow-list. Fed with arbitrary chunks, it releases only complete, validated lines.
#[derive(Debug)]
pub(crate) struct WriteGuard {
    policy: Policy,
    /// The one mechanism this connection was opened for (spec 09 I61): an `AUTHENTICATE` line of the other
    /// mechanism is refused, whatever the policy.
    mechanism: AuthMechanism,
    /// Whether an `AUTHENTICATE` line was released on this connection: a second one is refused.
    authenticate_sent: bool,
    max_line: usize,
    mode: Mode,
    /// The incomplete line being assembled (without its CRLF once complete).
    line: Vec<u8>,
    /// Validated bytes (with CRLF) waiting to be written to the socket.
    ready: Vec<u8>,
    /// Set by the first refusal: nothing is ever released afterwards.
    refused: Option<&'static str>,
    /// The two armed names of a Trash move guard, installed once (empty means: not armed, both write lines are
    /// refused). Never read under [`Policy::ReadOnly`].
    scope: ScopeCell,
    /// Whether a `SELECT` was released on this connection (a second one is refused, and `UID MOVE` needs one).
    selected: bool,
}

impl WriteGuard {
    /// A guard for `policy`, bound to `mechanism`, whose lines may not exceed `max_line` bytes.
    pub(crate) fn new(policy: Policy, mechanism: AuthMechanism, max_line: usize) -> WriteGuard {
        WriteGuard {
            policy,
            mechanism,
            authenticate_sent: false,
            max_line,
            mode: Mode::Command,
            line: Vec::new(),
            ready: Vec::new(),
            refused: None,
            scope: ScopeCell::default(),
            selected: false,
        }
    }

    /// The same guard reading the armed scope from `cell` (the one the session fills through its handle).
    fn with_scope_cell(mut self, cell: ScopeCell) -> WriteGuard {
        self.scope = cell;
        self
    }

    /// Arms the scope of a Trash move guard. Errors: the scope was already armed.
    #[cfg(test)]
    fn arm(&self, scope: TrashMoveScope) -> Result<(), &'static str> {
        arm_cell(&self.scope, scope)
    }

    /// The reason of the first refusal, if any.
    pub(crate) fn refusal(&self) -> Option<&'static str> {
        self.refused
    }

    /// Returns to command mode (the SASL exchange is over).
    pub(crate) fn end_sasl(&mut self) {
        self.mode = Mode::Command;
    }

    /// Takes the validated bytes, leaving the guard empty.
    pub(crate) fn take_ready(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.ready)
    }

    /// Whether validated bytes wait to be taken.
    pub(crate) fn has_ready(&self) -> bool {
        !self.ready.is_empty()
    }

    /// Feeds outgoing bytes. Every complete line is validated and released through [`WriteGuard::take_ready`].
    ///
    /// Errors: the reason of the refusal. After an error the guard is poisoned: the pending line and the
    /// released bytes are discarded and every later call fails with the same reason.
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<(), &'static str> {
        if let Some(why) = self.refused {
            return Err(why);
        }
        for &b in bytes {
            if let Err(why) = self.push_byte(b) {
                self.refused = Some(why);
                self.line.clear();
                self.ready.clear();
                return Err(why);
            }
        }
        Ok(())
    }

    fn push_byte(&mut self, b: u8) -> Result<(), &'static str> {
        if b == 0 {
            return Err("NUL byte");
        }
        if b == b'\n' {
            // A line ends with CRLF and only with CRLF.
            if self.line.pop() != Some(b'\r') {
                return Err("bare LF");
            }
            let line = std::mem::take(&mut self.line);
            self.check_line(&line)?;
            self.ready.extend_from_slice(&line);
            self.ready.extend_from_slice(b"\r\n");
            return Ok(());
        }
        if self.line.last() == Some(&b'\r') {
            return Err("bare CR");
        }
        if self.line.len() >= self.max_line {
            return Err("line too long");
        }
        self.line.push(b);
        Ok(())
    }

    /// Validates one complete line (without CRLF) and updates the mode.
    fn check_line(&mut self, line: &[u8]) -> Result<(), &'static str> {
        match self.mode {
            Mode::Sasl { left } => {
                if left == 0 {
                    return Err("too many SASL lines");
                }
                let abort = line == b"*";
                let base64 = line.len() <= MAX_SASL_LINE_BYTES
                    && line
                        .iter()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
                if !(abort || base64) {
                    return Err("not a SASL line");
                }
                self.mode = Mode::Sasl { left: left - 1 };
                Ok(())
            }
            Mode::Command => {
                let (tag, rest) = split_tag(line).ok_or("malformed command line")?;
                if !valid_tag(tag) {
                    return Err("bad tag");
                }
                let authenticate = match self.policy {
                    Policy::ReadOnly => ReadOnlyCommand::parse(rest)?.authenticate_mechanism(),
                    Policy::TrashMove => self.check_trash(rest)?,
                };
                if let Some(mechanism) = authenticate {
                    // The mechanism is the one of the credentials the connection was opened with, and the
                    // exchange happens once: before authentication only (spec 09 I61).
                    if mechanism != self.mechanism {
                        return Err(
                            "AUTHENTICATE with a mechanism this connection was not opened for",
                        );
                    }
                    if self.authenticate_sent {
                        return Err("a second AUTHENTICATE on one connection");
                    }
                    self.authenticate_sent = true;
                    self.mode = Mode::Sasl {
                        left: MAX_SASL_LINES,
                    };
                }
                Ok(())
            }
        }
    }

    /// Validates one command line of a Trash move connection against the closed grammar and the armed scope, and
    /// records a released `SELECT`. Returns the mechanism when the line starts the SASL exchange.
    ///
    /// Errors: the grammar's reason, or one of the scope rules: a write line before the scope is armed, a second
    /// `SELECT`, a `SELECT` of any other name, a `UID MOVE` before a `SELECT`, a `UID MOVE` to any other name.
    fn check_trash(&mut self, rest: &[u8]) -> Result<Option<AuthMechanism>, &'static str> {
        match TrashMoveCommand::parse(rest)? {
            TrashMoveCommand::Shared(command) => Ok(command.authenticate_mechanism()),
            TrashMoveCommand::SelectAll { mailbox } => {
                let scope = self
                    .scope
                    .get()
                    .ok_or("write line before the scope is armed")?;
                if self.selected {
                    return Err("a second select on one connection");
                }
                if mailbox != scope.all() {
                    return Err("select of a mailbox that is not the armed all mail");
                }
                self.selected = true;
                Ok(None)
            }
            TrashMoveCommand::UidMove { mailbox, .. } => {
                let scope = self
                    .scope
                    .get()
                    .ok_or("write line before the scope is armed")?;
                if !self.selected {
                    return Err("move before select");
                }
                if mailbox != scope.trash() {
                    return Err("move to a mailbox that is not the armed trash");
                }
                Ok(None)
            }
        }
    }
}

/// Installs `scope` in `cell`, once. Errors: it was already installed.
fn arm_cell(cell: &OnceLock<TrashMoveScope>, scope: TrashMoveScope) -> Result<(), &'static str> {
    cell.set(scope).map_err(|_| "the scope is already armed")
}

/// Splits `tag SP rest` at the first space.
fn split_tag(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let at = line.iter().position(|&b| b == b' ')?;
    Some((line.get(..at)?, line.get(at + 1..)?))
}

/// Position of the framer in the response stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FrameState {
    /// Ordinary line text.
    Line,
    /// After `{`: reading digits.
    Digits { count: u32, value: u64 },
    /// After `{digits+`.
    Plus { value: u64 },
    /// After `{digits}` or `{digits+}`: a CR makes it a literal announcement.
    Closed { value: u64 },
    /// After `{digits}` CR: an LF makes it a literal announcement.
    Cr { value: u64 },
    /// Inside a literal: this many bytes to skip.
    Literal { remaining: u64 },
}

/// Bounds and counts the bytes a server sends, whatever the chunking.
#[derive(Debug)]
pub(crate) struct ResponseFramer {
    max_line: usize,
    max_literal: u64,
    /// Bound of one whole response (its lines and literals together): `async-imap` buffers a response entirely
    /// before parsing it, so this is the bound of its memory.
    max_response: usize,
    state: FrameState,
    line_len: usize,
    /// Bytes of the current response so far; reset at a line end that does not announce a literal.
    response_len: usize,
    received: u64,
    marker: usize,
    read_only_seen: bool,
}

impl ResponseFramer {
    /// A framer that fails above `max_line` bytes per line and `max_literal` bytes per literal, and above
    /// `max_line + max_literal` bytes per response.
    pub(crate) fn new(max_line: usize, max_literal: usize) -> ResponseFramer {
        ResponseFramer {
            max_line,
            max_literal: max_literal as u64,
            max_response: max_line.saturating_add(max_literal),
            state: FrameState::Line,
            line_len: 0,
            response_len: 0,
            received: 0,
            marker: 0,
            read_only_seen: false,
        }
    }

    /// The same framer with another bound for a whole response (`Limits::max_response`).
    pub(crate) fn with_max_response(mut self, max_response: usize) -> ResponseFramer {
        self.max_response = max_response;
        self
    }

    /// Bytes fed so far.
    pub(crate) fn received(&self) -> u64 {
        self.received
    }

    /// Whether `[READ-ONLY]` appeared in line text since the last [`ResponseFramer::clear_read_only`].
    pub(crate) fn read_only_seen(&self) -> bool {
        self.read_only_seen
    }

    /// Forgets the `[READ-ONLY]` marker (called before each `EXAMINE`).
    pub(crate) fn clear_read_only(&mut self) {
        self.read_only_seen = false;
        self.marker = 0;
    }

    /// Feeds the next chunk of the response stream.
    ///
    /// Errors: `TooLarge("response line")` when a line passes `max_line` bytes, `TooLarge("literal")` when a
    /// literal announces more than `max_literal` bytes (before any of it is read), `TooLarge("response")` when
    /// the lines and literals of one response together pass `max_response` bytes (a chain of literals). The
    /// framer must not be fed again after an error.
    pub(crate) fn feed(&mut self, chunk: &[u8]) -> Result<(), WireFault> {
        self.feed_with(chunk, true)
    }

    /// [`ResponseFramer::feed`], with the run-skipping fast path switched on or off. The two must agree on every
    /// input (a unit test compares them): the fast path only jumps over plain text, which changes no state
    /// except the line length.
    fn feed_with(&mut self, chunk: &[u8], fast: bool) -> Result<(), WireFault> {
        self.received = self.received.saturating_add(chunk.len() as u64);
        let mut rest = chunk;
        while let Some((&b, tail)) = rest.split_first() {
            if let FrameState::Literal { remaining } = self.state {
                let skip = usize::try_from(remaining).map_or(rest.len(), |r| r.min(rest.len()));
                let left = remaining - skip as u64;
                self.response_len = self.response_len.saturating_add(skip);
                if self.response_len > self.max_response {
                    self.response_len = self.max_response + 1;
                    return Err(WireFault::TooLarge("response"));
                }
                self.state = if left == 0 {
                    FrameState::Line
                } else {
                    FrameState::Literal { remaining: left }
                };
                rest = rest.get(skip..).unwrap_or_default();
                continue;
            }
            // Plain text outside any announcement and any partial marker: jump to the next byte that can start
            // one (`{`, `[`) or end the line.
            if fast && self.state == FrameState::Line && self.marker == 0 {
                let run = rest
                    .iter()
                    .position(|&c| matches!(c, b'{' | b'[' | b'\n'))
                    .unwrap_or(rest.len());
                if run > 0 {
                    // The 1-based position of the byte that would pass each bound; the first one wins, the
                    // line bound on a tie (the order of the byte-by-byte machine).
                    let line_at = self.max_line.saturating_sub(self.line_len) + 1;
                    let response_at = self.max_response.saturating_sub(self.response_len) + 1;
                    let stop = line_at.min(response_at);
                    if run >= stop {
                        self.line_len += stop;
                        self.response_len += stop;
                        return Err(WireFault::TooLarge(if line_at <= response_at {
                            "response line"
                        } else {
                            "response"
                        }));
                    }
                    self.line_len += run;
                    self.response_len += run;
                    rest = rest.get(run..).unwrap_or_default();
                    continue;
                }
            }
            rest = tail;
            self.line_len += 1;
            self.response_len += 1;
            if self.line_len > self.max_line {
                return Err(WireFault::TooLarge("response line"));
            }
            if self.response_len > self.max_response {
                return Err(WireFault::TooLarge("response"));
            }
            self.track_marker(b);
            self.step(b)?;
        }
        Ok(())
    }

    /// Advances the literal-announcement state machine by one byte of line text.
    fn step(&mut self, b: u8) -> Result<(), WireFault> {
        self.state = match (self.state, b) {
            (_, b'{') => FrameState::Digits { count: 0, value: 0 },
            (FrameState::Digits { count, value }, b'0'..=b'9') => {
                let count = count.saturating_add(1);
                let value = if count > MAX_LITERAL_DIGITS {
                    u64::MAX
                } else {
                    value.saturating_mul(10).saturating_add(u64::from(b - b'0'))
                };
                FrameState::Digits { count, value }
            }
            (FrameState::Digits { count, value }, b'+') if count > 0 => FrameState::Plus { value },
            (FrameState::Digits { count, value }, b'}') if count > 0 => {
                FrameState::Closed { value }
            }
            (FrameState::Plus { value }, b'}') => FrameState::Closed { value },
            (FrameState::Closed { value }, b'\r') => FrameState::Cr { value },
            (FrameState::Cr { value }, b'\n') => {
                self.line_len = 0;
                if value > self.max_literal {
                    return Err(WireFault::TooLarge("literal"));
                }
                if value == 0 {
                    FrameState::Line
                } else {
                    FrameState::Literal { remaining: value }
                }
            }
            (_, b'\n') => {
                // The end of a response line that announces no literal: the next line is a new response.
                self.line_len = 0;
                self.response_len = 0;
                FrameState::Line
            }
            _ => FrameState::Line,
        };
        Ok(())
    }

    /// Matches `[READ-ONLY]` across chunk boundaries. The marker has no proper prefix that is also a suffix, so a
    /// mismatch restarts at 0, or at 1 on a `[`.
    fn track_marker(&mut self, b: u8) {
        let want = READ_ONLY_MARKER.get(self.marker).copied();
        if want == Some(b.to_ascii_uppercase()) {
            self.marker += 1;
            if self.marker == READ_ONLY_MARKER.len() {
                self.read_only_seen = true;
                self.marker = 0;
            }
        } else {
            self.marker = usize::from(b == b'[');
        }
    }
}

/// The state shared between a [`GuardedStream`] (owned by `async-imap`) and the session that built it.
#[derive(Debug, Default)]
struct Shared {
    bytes_received: AtomicU64,
    eof: AtomicBool,
    read_only: AtomicBool,
    sasl_over: AtomicBool,
    clear_read_only: AtomicBool,
    /// The scope of a Trash move guard, shared with it.
    scope: ScopeCell,
}

/// The session's view of its [`GuardedStream`].
#[derive(Clone, Debug, Default)]
pub(crate) struct WireHandle(Arc<Shared>);

impl WireHandle {
    /// Bytes received on the connection so far.
    pub(crate) fn bytes_received(&self) -> u64 {
        self.0.bytes_received.load(Ordering::Relaxed)
    }

    /// Whether the peer closed the connection (a read returned 0 bytes).
    pub(crate) fn eof_seen(&self) -> bool {
        self.0.eof.load(Ordering::Relaxed)
    }

    /// Whether `[READ-ONLY]` was seen since the last [`WireHandle::clear_read_only`].
    pub(crate) fn read_only_seen(&self) -> bool {
        self.0.read_only.load(Ordering::Relaxed)
    }

    /// Asks the read side to forget the `[READ-ONLY]` marker before the next command.
    pub(crate) fn clear_read_only(&self) {
        self.0.read_only.store(false, Ordering::Relaxed);
        self.0.clear_read_only.store(true, Ordering::Relaxed);
    }

    /// Declares the SASL exchange over: the guard returns to command mode.
    pub(crate) fn authenticated(&self) {
        self.0.sasl_over.store(true, Ordering::Relaxed);
    }

    /// Arms the guard's scope (a Trash move guard only: a read-only guard never reads it). Once per connection.
    ///
    /// Errors: the scope was already armed.
    pub(crate) fn arm(&self, scope: TrashMoveScope) -> Result<(), &'static str> {
        arm_cell(&self.0.scope, scope)
    }
}

/// A stream whose writes pass the [`WriteGuard`] and whose reads pass the [`ResponseFramer`].
pub(crate) struct GuardedStream<S> {
    inner: S,
    guard: WriteGuard,
    /// Validated bytes being written to `inner`.
    out: Vec<u8>,
    out_pos: usize,
    framer: ResponseFramer,
    read_fault: Option<WireFault>,
    shared: Arc<Shared>,
}

impl<S> fmt::Debug for GuardedStream<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Nothing of the traffic is printed.
        f.debug_struct("GuardedStream")
            .field("policy", &self.guard.policy)
            .field("received", &self.framer.received())
            .finish_non_exhaustive()
    }
}

impl<S> GuardedStream<S> {
    /// Wraps `inner` with the default response bound. Returns the stream and the handle the session keeps.
    #[cfg(test)]
    pub(crate) fn new(
        inner: S,
        policy: Policy,
        mechanism: AuthMechanism,
        max_line: usize,
        max_literal: usize,
    ) -> (GuardedStream<S>, WireHandle) {
        GuardedStream::with_response_cap(
            inner,
            policy,
            mechanism,
            max_line,
            max_literal,
            max_line.saturating_add(max_literal),
        )
    }

    /// [`GuardedStream::new`] with an explicit bound for a whole response.
    pub(crate) fn with_response_cap(
        inner: S,
        policy: Policy,
        mechanism: AuthMechanism,
        max_line: usize,
        max_literal: usize,
        max_response: usize,
    ) -> (GuardedStream<S>, WireHandle) {
        let shared = Arc::new(Shared::default());
        let stream = GuardedStream {
            inner,
            guard: WriteGuard::new(policy, mechanism, max_line)
                .with_scope_cell(Arc::clone(&shared.scope)),
            out: Vec::new(),
            out_pos: 0,
            framer: ResponseFramer::new(max_line, max_literal).with_max_response(max_response),
            read_fault: None,
            shared: Arc::clone(&shared),
        };
        (stream, WireHandle(shared))
    }

    /// Applies what the session asked through the handle.
    fn sync_from_handle(&mut self) {
        if self.shared.sasl_over.swap(false, Ordering::Relaxed) {
            self.guard.end_sasl();
        }
        if self.shared.clear_read_only.swap(false, Ordering::Relaxed) {
            self.framer.clear_read_only();
        }
    }
}

impl<S: AsyncWrite + Unpin> GuardedStream<S> {
    /// Writes the validated bytes to the inner stream. `Pending` while it cannot take them all.
    fn poll_drain(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        loop {
            if self.out_pos >= self.out.len() {
                self.out.clear();
                self.out_pos = 0;
                if !self.guard.has_ready() {
                    return Poll::Ready(Ok(()));
                }
                self.out = self.guard.take_ready();
            }
            let pending = self.out.get(self.out_pos..).unwrap_or_default();
            let n = ready!(Pin::new(&mut self.inner).poll_write(cx, pending))?;
            if n == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            self.out_pos += n;
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for GuardedStream<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = &mut *self;
        if let Some(fault) = this.read_fault {
            return Poll::Ready(Err(fault.into_io()));
        }
        this.sync_from_handle();
        let before = buf.filled().len();
        let had_room = buf.remaining() > 0;
        ready!(Pin::new(&mut this.inner).poll_read(cx, buf))?;
        let fresh = buf.filled().get(before..).unwrap_or_default();
        if fresh.is_empty() {
            if had_room {
                this.shared.eof.store(true, Ordering::Relaxed);
            }
            return Poll::Ready(Ok(()));
        }
        let result = this.framer.feed(fresh);
        this.shared
            .bytes_received
            .store(this.framer.received(), Ordering::Relaxed);
        if this.framer.read_only_seen() {
            this.shared.read_only.store(true, Ordering::Relaxed);
        }
        if let Err(fault) = result {
            this.read_fault = Some(fault);
            return Poll::Ready(Err(fault.into_io()));
        }
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for GuardedStream<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = &mut *self;
        if let Some(why) = this.guard.refusal() {
            return Poll::Ready(Err(WireFault::Refused(why).into_io()));
        }
        // Bounded memory: the previous line leaves before a new one is accepted.
        ready!(this.poll_drain(cx))?;
        this.sync_from_handle();
        if let Err(why) = this.guard.push(buf) {
            return Poll::Ready(Err(WireFault::Refused(why).into_io()));
        }
        // The bytes are accepted (held by the guard until their line is complete); try to send what is released.
        if let Poll::Ready(Err(e)) = this.poll_drain(cx) {
            return Poll::Ready(Err(e));
        }
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        if let Some(why) = this.guard.refusal() {
            return Poll::Ready(Err(WireFault::Refused(why).into_io()));
        }
        ready!(this.poll_drain(cx))?;
        Pin::new(&mut this.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        if this.guard.refusal().is_none() {
            ready!(this.poll_drain(cx))?;
        }
        Pin::new(&mut this.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const MAX_LINE: usize = 1024;
    const MAX_LITERAL: usize = 4096;

    fn guard() -> WriteGuard {
        WriteGuard::new(Policy::ReadOnly, AuthMechanism::Xoauth2, MAX_LINE)
    }

    fn pass(g: &mut WriteGuard, line: &str) -> Result<Vec<u8>, &'static str> {
        g.push(format!("{line}\r\n").as_bytes())?;
        Ok(g.take_ready())
    }

    // ---- WriteGuard ----

    #[test]
    fn every_allowed_line_passes_unchanged() {
        for line in [
            "A1 CAPABILITY",
            "A2 NOOP",
            "A3 LOGOUT",
            "A4 ENABLE CONDSTORE",
            "A5 LIST \"\" \"*\"",
            "A6 EXAMINE \"INBOX\"",
            "A7 EXAMINE \"[Gmail]/Messages envoy&AOk-s\" (CONDSTORE)",
            "A8 STATUS \"INBOX\" (MESSAGES RECENT UIDNEXT UIDVALIDITY UNSEEN HIGHESTMODSEQ)",
            "ABCDEFGHIJKLMNOP CAPABILITY",
        ] {
            let mut g = guard();
            assert_eq!(
                pass(&mut g, line).unwrap(),
                format!("{line}\r\n").into_bytes(),
                "{line}"
            );
        }
    }

    /// The tagged scan line, built by the grammar.
    fn scan_line(tag: &str, lo: u32, hi: u32) -> String {
        let range = crate::fetch::UidRange::new(lo, hi).unwrap();
        ReadOnlyCommand::UidFetchHeaders { range }.encode(tag)
    }

    #[test]
    fn the_scan_fetch_line_passes_the_guard_unchanged_in_any_chunking() {
        let line = format!("{}\r\n", scan_line("A0042", 1, 5000));
        let mut g = guard();
        assert_eq!(
            pass(&mut g, &scan_line("A0042", 1, 5000)).unwrap(),
            line.as_bytes()
        );
        // Two in a row, and one byte at a time.
        let mut g = guard();
        for _ in 0..2 {
            for b in line.as_bytes() {
                g.push(std::slice::from_ref(b)).unwrap();
            }
        }
        assert_eq!(g.take_ready(), format!("{line}{line}").into_bytes());
        // Alongside the other commands of the session.
        let mut g = guard();
        for l in [
            "A1 NOOP",
            "A2 EXAMINE \"[Gmail]/All Mail\"",
            &scan_line("A3", 9, 10),
        ] {
            assert!(pass(&mut g, l).is_ok(), "{l}");
        }
    }

    #[test]
    fn every_deviating_fetch_is_refused_and_poisons_the_stream() {
        let good = scan_line("A1", 1, 5000);
        let items = crate::command::FETCH_ITEMS;
        let deviations = [
            good.replace("BODY.PEEK[", "BODY["),
            good.replace("FLAGS", "FLAGS ENVELOPE"),
            good.replace("1:5000", "1:*"),
            good.replace("1:5000", "0:5000"),
            good.replace("1:5000", "01:5000"),
            good.replace("1:5000", "5000:1"),
            good.replace("1:5000", "1:100001"),
            good.replace("UID FETCH", "uid fetch"),
            good.replace(items, "(RFC822)"),
            good.replace(items, "(BODY[])"),
            good.replace(items, "(RFC822.TEXT)"),
            good.replace("UID FETCH", "FETCH"),
            good.replace("UID FETCH", "UID STORE"),
            good.replace("UID FETCH", "UID SEARCH"),
            format!("{good} {{9}}"),
        ];
        for line in deviations {
            let mut g = guard();
            assert!(pass(&mut g, &line).is_err(), "{line:?} must be refused");
            assert!(g.take_ready().is_empty(), "nothing released for {line:?}");
            assert!(pass(&mut g, &good).is_err(), "poisoned after {line:?}");
        }
    }

    /// The tagged changes line, built by the grammar.
    fn changes_line(tag: &str, lo: u32, hi: u32, since: u64) -> String {
        let range = crate::fetch::UidRange::new(lo, hi).unwrap();
        ReadOnlyCommand::UidFetchChanges { range, since }.encode(tag)
    }

    /// The tagged search line, built by the grammar.
    fn search_line(tag: &str, lo: u32, hi: u32) -> String {
        let range = crate::fetch::UidRange::new(lo, hi).unwrap();
        ReadOnlyCommand::UidSearchRange { range }.encode(tag)
    }

    #[test]
    fn the_two_sync_lines_pass_the_guard_unchanged_in_any_chunking() {
        for line in [
            changes_line("A0043", 1, 100_000, 1_464_065),
            changes_line("A0044", 7, 7, 1),
            search_line("A0045", 1, 20_000),
            search_line("A0046", 4_294_947_296, u32::MAX),
        ] {
            let wire = format!("{line}\r\n");
            let mut g = guard();
            assert_eq!(pass(&mut g, &line).unwrap(), wire.as_bytes(), "{line}");
            let mut g = guard();
            for b in wire.as_bytes() {
                g.push(std::slice::from_ref(b)).unwrap();
            }
            assert_eq!(g.take_ready(), wire.as_bytes(), "{line}");
        }
        // Alongside the other reads of a sync connection.
        let mut g = guard();
        for l in [
            "A1 NOOP".to_owned(),
            changes_line("A2", 1, 10, 5),
            search_line("A3", 1, 10),
            scan_line("A4", 1, 10),
            "A5 LOGOUT".to_owned(),
        ] {
            assert!(pass(&mut g, &l).is_ok(), "{l}");
        }
    }

    #[test]
    fn every_deviating_sync_line_is_refused_and_poisons_the_stream() {
        let good_changes = changes_line("A1", 1, 5000, 5);
        let good_search = search_line("A1", 1, 5000);
        let deviations = [
            good_changes.replace("CHANGEDSINCE 5", "CHANGEDSINCE 0"),
            good_changes.replace("CHANGEDSINCE 5", "CHANGEDSINCE 007"),
            good_changes.replace("CHANGEDSINCE 5", "CHANGEDSINCE 9007199254740992"),
            good_changes.replace("(CHANGEDSINCE 5)", "(CHANGEDSINCE 5 VANISHED)"),
            good_changes.replace("(CHANGEDSINCE 5)", "(VANISHED)"),
            good_changes.replace("(CHANGEDSINCE 5)", "(CHANGEDSINCE 5) (VANISHED)"),
            good_changes.replace("1:5000", "1:*"),
            good_changes.replace("1:5000", "1:100001"),
            good_changes.replace("1:5000", "1:5000,7"),
            good_changes.replace("(UID FLAGS X-GM-LABELS)", "(FLAGS)"),
            good_changes.replace("(UID FLAGS X-GM-LABELS)", "(UID FLAGS X-GM-LABELS MODSEQ)"),
            good_changes.replace("(UID FLAGS X-GM-LABELS)", "(UID FLAGS BODY[])"),
            good_changes.replace("UID FETCH", "uid fetch"),
            good_changes.replace("5000 (UID", "5000  (UID"),
            format!("{good_changes} {{9}}"),
            good_search.replace("UID SEARCH UID 1:5000", "UID SEARCH ALL"),
            good_search.replace("UID 1:5000", "UID 1:5000 NOT SEEN"),
            good_search.replace(
                "UID SEARCH UID 1:5000",
                "UID SEARCH RETURN (ALL) UID 1:5000",
            ),
            good_search.replace("UID SEARCH UID", "UID SEARCH CHARSET UTF-8 UID"),
            good_search.replace("1:5000", "1:20001"),
            good_search.replace("1:5000", "5000:1"),
            good_search.replace("1:5000", "1:*"),
            good_search.replace("UID SEARCH", "uid search"),
            good_search.replace("UID SEARCH", "SEARCH"),
            format!("{good_search} {{9}}"),
        ];
        for line in deviations {
            let good = if line.contains("SEARCH") {
                &good_search
            } else {
                &good_changes
            };
            let mut g = guard();
            assert!(pass(&mut g, &line).is_err(), "{line:?} must be refused");
            assert!(g.take_ready().is_empty(), "nothing released for {line:?}");
            assert!(pass(&mut g, good).is_err(), "poisoned after {line:?}");
        }
    }

    /// The tagged structure line, built by the grammar.
    fn structure_line(tag: &str, lo: u32, hi: u32) -> String {
        let range = crate::fetch::UidRange::new(lo, hi).unwrap();
        ReadOnlyCommand::UidFetchStructure { range }.encode(tag)
    }

    #[test]
    fn the_structure_line_passes_the_guard_unchanged_in_any_chunking() {
        for line in [
            structure_line("A0047", 1, 20_000),
            structure_line("A0048", 7, 7),
            structure_line("A0049", 4_294_867_296, u32::MAX),
        ] {
            let wire = format!("{line}\r\n");
            let mut g = guard();
            assert_eq!(pass(&mut g, &line).unwrap(), wire.as_bytes(), "{line}");
            let mut g = guard();
            for b in wire.as_bytes() {
                g.push(std::slice::from_ref(b)).unwrap();
            }
            assert_eq!(g.take_ready(), wire.as_bytes(), "{line}");
        }
        let mut g = guard();
        for l in [
            "A1 NOOP".to_owned(),
            structure_line("A2", 1, 10),
            scan_line("A3", 1, 10),
            changes_line("A4", 1, 10, 5),
            "A5 LOGOUT".to_owned(),
        ] {
            assert!(pass(&mut g, &l).is_ok(), "{l}");
        }
    }

    #[test]
    fn every_deviating_structure_line_is_refused_and_poisons_the_stream() {
        let good = structure_line("A1", 1, 5000);
        let items = crate::command::STRUCTURE_ITEMS;
        let deviations = [
            good.replace(items, "(BODYSTRUCTURE)"),
            good.replace(items, "(BODYSTRUCTURE UID)"),
            good.replace(items, "(UID BODYSTRUCTURE FLAGS)"),
            good.replace(items, "(UID BODYSTRUCTURE X-GM-LABELS)"),
            good.replace(items, "(UID BODY)"),
            good.replace(items, "(UID BODY[])"),
            good.replace(items, "(UID BODY.PEEK[])"),
            good.replace(items, "(UID BODY.PEEK[1.MIME])"),
            good.replace(items, "(UID BODYSTRUCTURE BODY.PEEK[1])"),
            good.replace(items, "(UID RFC822)"),
            good.replace(items, "(UID BODYSTRUCTURE) (CHANGEDSINCE 5)"),
            good.replace(items, "(UID BODYSTRUCTURE) (VANISHED)"),
            good.replace(items, "(UID  BODYSTRUCTURE)"),
            good.replace(items, "(uid bodystructure)"),
            good.replace(items, "(UID BODYSTRUCTURE) "),
            good.replace("1:5000", "1:*"),
            good.replace("1:5000", "*"),
            good.replace("1:5000", "1,2:5"),
            good.replace("1:5000", "0:5"),
            good.replace("1:5000", "5:1"),
            good.replace("1:5000", "1:100001"),
            good.replace("UID FETCH", "uid fetch"),
            good.replace("UID FETCH", "FETCH"),
            format!("{good} {{9}}"),
            format!("{good}\u{7}"),
        ];
        for line in deviations {
            let mut g = guard();
            assert!(pass(&mut g, &line).is_err(), "{line:?} must be refused");
            assert!(g.take_ready().is_empty(), "nothing released for {line:?}");
            assert!(pass(&mut g, &good).is_err(), "poisoned after {line:?}");
        }
    }

    #[test]
    fn every_forbidden_line_is_refused_and_nothing_is_released() {
        for line in [
            "A1 LOGIN me@gmail.com hunter2",
            "A1 SELECT \"INBOX\"",
            "A1 EXPUNGE",
            "A1 UID EXPUNGE 1:5",
            "A1 CLOSE",
            "A1 STORE 1 +FLAGS (\\Deleted)",
            "A1 UID STORE 1 +FLAGS (\\Seen)",
            "A1 COPY 1 \"x\"",
            "A1 UID COPY 1 \"x\"",
            "A1 MOVE 1 \"x\"",
            "A1 UID MOVE 1 \"x\"",
            "A1 CREATE \"x\"",
            "A1 DELETE \"x\"",
            "A1 RENAME \"x\" \"y\"",
            "A1 APPEND \"x\" {3}",
            "A1 SUBSCRIBE \"x\"",
            "A1 UNSUBSCRIBE \"x\"",
            "A1 SETMETADATA \"x\" (a b)",
            "A1 SETQUOTA \"\" (STORAGE 0)",
            "A1 SETACL \"x\" a b",
            "A1 IDLE",
            "A1 COMPRESS DEFLATE",
            "A1 UID FETCH 1:* (BODY[])",
            "A1 UID SEARCH ALL",
            "A1 SEARCH UID 1:5",
            "A1 UID SEARCH UID 1:5 NOT SEEN",
            "A1 UID SEARCH MODSEQ 5",
            "A1 UID FETCH 1:5 (FLAGS) (CHANGEDSINCE 5)",
            "A1 UID FETCH 1:5 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5 VANISHED)",
            "A1 ENABLE QRESYNC",
            "A1 BOGUS",
            "CAPABILITY",
            "A1",
            " CAPABILITY",
            "A-1 CAPABILITY",
            "0123456789abcdefg CAPABILITY",
        ] {
            let mut g = guard();
            assert!(g.push(format!("{line}\r\n").as_bytes()).is_err(), "{line}");
            assert!(!g.has_ready(), "{line}");
            assert!(g.push(b"A9 NOOP\r\n").is_err(), "poisoned after {line}");
            assert!(g.take_ready().is_empty());
        }
    }

    #[test]
    fn literals_nul_and_bare_line_ends_are_refused() {
        for (bytes, why) in [
            (&b"A1 EXAMINE {5}\r\n"[..], "literal"),
            (b"A1 EXAMINE {5+}\r\n", "literal"),
            (b"A1 NOOP\n", "bare LF"),
            (b"A1 NO\rOP\r\n", "bare CR"),
            (b"A1 NOOP\0\r\n", "NUL byte"),
            (b"\r\n", "malformed command line"),
        ] {
            let mut g = guard();
            assert_eq!(g.push(bytes), Err(why), "{bytes:?}");
        }
    }

    #[test]
    fn a_line_is_released_only_when_complete_and_may_arrive_in_pieces() {
        let mut g = guard();
        for piece in ["A1", " ", "NOOP", "\r"] {
            g.push(piece.as_bytes()).unwrap();
            assert!(!g.has_ready(), "released too early at {piece:?}");
        }
        g.push(b"\n").unwrap();
        assert_eq!(g.take_ready(), b"A1 NOOP\r\n");
        // A refused line in pieces is refused when its CRLF arrives, with nothing released.
        let mut g = guard();
        for piece in ["A2", " ", "SELECT", " \"INBOX\"", "\r"] {
            g.push(piece.as_bytes()).unwrap();
        }
        assert!(g.push(b"\n").is_err());
        assert!(!g.has_ready());
    }

    #[test]
    fn two_lines_in_one_write_are_both_checked() {
        let mut g = guard();
        assert!(g.push(b"A1 NOOP\r\nA2 STORE 1 FLAGS ()\r\n").is_err());
        assert!(!g.has_ready(), "the valid first line is not sent either");
    }

    #[test]
    fn lines_over_the_cap_are_refused() {
        let mut g = WriteGuard::new(Policy::ReadOnly, AuthMechanism::Xoauth2, 16);
        assert!(g.push(b"A1 EXAMINE \"abcdefghijkl").is_err());
        let mut g = WriteGuard::new(Policy::ReadOnly, AuthMechanism::Xoauth2, 16);
        assert!(g.push(b"A1 NOOP\r\n").is_ok());
    }

    #[test]
    fn sasl_lines_pass_only_after_authenticate() {
        let mut g = guard();
        assert!(pass(&mut g, "dXNlcj1hQGIuY29tAWF1dGg9QmVhcmVyIHRva2VuAQE=").is_err());

        let mut g = guard();
        pass(&mut g, "A1 AUTHENTICATE XOAUTH2").unwrap();
        // The initial response, an empty answer to the error challenge, and an abort.
        assert!(pass(&mut g, "dXNlcj1hQGIuY29tAWF1dGg9QmVhcmVyIHRva2VuAQE=").is_ok());
        assert!(pass(&mut g, "").is_ok());
        assert!(pass(&mut g, "*").is_ok());
        assert!(pass(&mut g, "AAAA").is_err(), "only three SASL lines");
    }

    #[test]
    fn sasl_lines_are_base64_or_a_lone_star_and_bounded() {
        for bad in [
            "a b",
            "token with space",
            "dXN\u{e9}",
            "**",
            "*x",
            "A1 SELECT \"INBOX\"",
            "A1 NOOP",
        ] {
            let mut g = guard();
            pass(&mut g, "A1 AUTHENTICATE XOAUTH2").unwrap();
            assert!(pass(&mut g, bad).is_err(), "{bad:?}");
        }
        let mut g = WriteGuard::new(Policy::ReadOnly, AuthMechanism::Xoauth2, 100_000);
        pass(&mut g, "A1 AUTHENTICATE XOAUTH2").unwrap();
        assert!(pass(&mut g, &"A".repeat(MAX_SASL_LINE_BYTES)).is_ok());
        let mut g = WriteGuard::new(Policy::ReadOnly, AuthMechanism::Xoauth2, 100_000);
        pass(&mut g, "A1 AUTHENTICATE XOAUTH2").unwrap();
        assert!(pass(&mut g, &"A".repeat(MAX_SASL_LINE_BYTES + 1)).is_err());
    }

    #[test]
    fn command_mode_returns_after_the_sasl_exchange() {
        let mut g = guard();
        pass(&mut g, "A1 AUTHENTICATE XOAUTH2").unwrap();
        pass(&mut g, "AAAA").unwrap();
        g.end_sasl();
        assert!(pass(&mut g, "A2 CAPABILITY").is_ok());
        assert!(pass(&mut g, "A3 STORE 1 FLAGS ()").is_err());
    }

    proptest! {
        #[test]
        fn random_chunking_never_panics_and_never_releases_a_forbidden_line(
            data in proptest::collection::vec(any::<u8>(), 0..400),
            cuts in proptest::collection::vec(1_usize..40, 1..30),
        ) {
            let mut g = guard();
            let mut rest = &data[..];
            let mut released = Vec::new();
            'feed: for cut in cuts.iter().cycle() {
                if rest.is_empty() { break; }
                let n = (*cut).min(rest.len());
                let (head, tail) = rest.split_at(n);
                rest = tail;
                if g.push(head).is_err() { break 'feed; }
                released.extend(g.take_ready());
            }
            // Whatever was released is a sequence of lines the grammar accepts.
            for line in released.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
                let line = line.strip_suffix(b"\r").unwrap_or(line);
                let (tag, rest) = split_tag(line).expect("tag and command");
                prop_assert!(valid_tag(tag));
                prop_assert!(ReadOnlyCommand::parse(rest).is_ok() || !rest.is_empty());
            }
        }

        #[test]
        fn a_megabyte_of_random_chunks_never_panics(seed in any::<u64>()) {
            let mut g = WriteGuard::new(Policy::ReadOnly, AuthMechanism::Xoauth2, 64);
            let mut x = seed | 1;
            let mut fed = 0usize;
            while fed < 1 << 20 {
                x ^= x << 13; x ^= x >> 7; x ^= x << 17;
                let len = (x % 97) as usize + 1;
                let chunk: Vec<u8> = (0..len).map(|i| (x >> (i % 8)) as u8).collect();
                fed += len;
                if g.push(&chunk).is_err() { break; }
                g.take_ready();
            }
        }
    }

    // ---- ResponseFramer ----

    fn frame_all(chunks: &[&[u8]]) -> Result<ResponseFramer, WireFault> {
        let mut f = ResponseFramer::new(MAX_LINE, MAX_LITERAL);
        for c in chunks {
            f.feed(c)?;
        }
        Ok(f)
    }

    #[test]
    fn plain_responses_pass_and_are_counted() {
        let f = frame_all(&[b"* OK ready\r\n", b"A1 OK done\r\n"]).unwrap();
        assert_eq!(f.received(), 12 + 12);
    }

    #[test]
    fn a_line_over_the_cap_is_too_large() {
        let long = vec![b'x'; MAX_LINE + 1];
        assert_eq!(
            frame_all(&[&long]).unwrap_err(),
            WireFault::TooLarge("response line")
        );
        let at_cap = vec![b'x'; MAX_LINE - 2];
        let mut line = at_cap.clone();
        line.extend_from_slice(b"\r\n");
        assert!(frame_all(&[&line]).is_ok());
    }

    #[test]
    fn literals_are_skipped_without_counting_toward_the_line() {
        let mut data = b"* 1 FETCH (BODY[] {4000}\r\n".to_vec();
        data.extend(std::iter::repeat_n(b'z', 4000));
        data.extend_from_slice(b")\r\nA1 OK\r\n");
        assert!(frame_all(&[&data]).is_ok());
        // Literal bytes that look like a line end or a literal announcement are data.
        let mut tricky = b"* 1 FETCH {12}\r\n".to_vec();
        tricky.extend_from_slice(b"\r\n{999999}\r\n..");
        tricky.extend_from_slice(b"\r\n");
        assert!(frame_all(&[&tricky]).is_ok());
    }

    #[test]
    fn a_literal_over_the_cap_fails_before_its_bytes_arrive() {
        let err = frame_all(&[b"* 1 FETCH (BODY[] {4097}\r\n"]).unwrap_err();
        assert_eq!(err, WireFault::TooLarge("literal"));
        let err = frame_all(&[b"* LIST () \"/\" {99999999999999999999999}\r\n"]).unwrap_err();
        assert_eq!(err, WireFault::TooLarge("literal"));
        assert!(frame_all(&[b"* LIST () \"/\" {4096+}\r\n"]).is_ok());
    }

    #[test]
    fn braces_that_are_not_announcements_are_text() {
        assert!(frame_all(&[b"* OK {5} not at the end\r\n"]).is_ok());
        assert!(frame_all(&[b"* OK {} {x} {5x}\r\n"]).is_ok());
        assert!(
            frame_all(&[b"* OK {5}\n"]).is_ok(),
            "an LF without CR is not an announcement"
        );
    }

    #[test]
    fn the_read_only_marker_is_found_across_chunks_and_cases() {
        let f = frame_all(&[b"A1 OK [READ", b"-ONLY] EXAMINE completed\r\n"]).unwrap();
        assert!(f.read_only_seen());
        let f = frame_all(&[b"a1 ok [read-only] done\r\n"]).unwrap();
        assert!(f.read_only_seen());
        let f = frame_all(&[b"A1 OK [READ-WRITE] done\r\n"]).unwrap();
        assert!(!f.read_only_seen());
        let f = frame_all(&[b"A1 OK [[READ-ONLY]\r\n"]).unwrap();
        assert!(
            f.read_only_seen(),
            "a stray bracket does not hide the marker"
        );
        // Not seen inside a literal.
        let f = frame_all(&[b"* 1 FETCH {11}\r\n[READ-ONLY]\r\n"]).unwrap();
        assert!(!f.read_only_seen());
        let mut f = frame_all(&[b"A1 OK [READ-ONLY]\r\n"]).unwrap();
        f.clear_read_only();
        assert!(!f.read_only_seen());
    }

    /// A transcript with literals, text and a marker, to compare chunkings.
    fn transcript() -> Vec<u8> {
        let mut t = Vec::new();
        t.extend_from_slice(
            b"* OK Gimap ready\r\n* LIST (\\HasNoChildren) \"/\" {11}\r\n[Gmail]/All\r\n",
        );
        t.extend_from_slice(b"* 7 FETCH (BODY[HEADER] {20}\r\nFrom: a@b.c\r\n{9}\r\n\r\n)\r\n");
        t.extend_from_slice(b"A1 OK [READ-ONLY] done\r\n");
        t
    }

    proptest! {
        #[test]
        fn the_outcome_does_not_depend_on_the_chunking(cuts in proptest::collection::vec(1_usize..30, 1..80)) {
            let data = transcript();
            let mut whole = ResponseFramer::new(MAX_LINE, MAX_LITERAL);
            let whole_result = whole.feed(&data);
            let mut parts = ResponseFramer::new(MAX_LINE, MAX_LITERAL);
            let mut rest = &data[..];
            let mut parts_result = Ok(());
            for cut in cuts.iter().cycle() {
                if rest.is_empty() { break; }
                let (head, tail) = rest.split_at((*cut).min(rest.len()));
                rest = tail;
                parts_result = parts.feed(head);
                if parts_result.is_err() { break; }
            }
            prop_assert_eq!(whole_result, parts_result);
            prop_assert_eq!(whole.read_only_seen(), parts.read_only_seen());
            prop_assert_eq!(whole.state, parts.state);
        }

        #[test]
        fn hostile_bytes_in_any_chunking_never_panic_and_stay_bounded(
            data in proptest::collection::vec(any::<u8>(), 0..3000),
            cut in 1_usize..64,
        ) {
            let mut f = ResponseFramer::new(256, 512);
            for chunk in data.chunks(cut) {
                if f.feed(chunk).is_err() { break; }
            }
            // O(1) state: nothing here grows with the input.
            prop_assert!(f.line_len <= 257);
        }
    }

    /// Fragments that exercise every state of the framer, glued together at random.
    const FRAGMENTS: &[&[u8]] = &[
        b"{",
        b"}",
        b"+",
        b"[",
        b"]",
        b"\r",
        b"\n",
        b"\r\n",
        b"{3}\r\n",
        b"{0}\r\n",
        b"{41}\r\n",
        b"{5+}\r\n",
        b"{12",
        b"[READ-ONLY]",
        b"[READ",
        b"-ONLY]",
        b"[[",
        b"abc",
        b"0123456789",
        b"x",
        b"* OK ",
        b"a line of ordinary text that goes on for a while",
    ];

    proptest! {
        #[test]
        fn the_fast_path_agrees_with_the_byte_by_byte_machine(
            parts in proptest::collection::vec(proptest::sample::select(FRAGMENTS), 0..120),
            cut in 1_usize..70,
        ) {
            let data: Vec<u8> = parts.concat();
            let mut fast = ResponseFramer::new(64, 40);
            let mut slow = ResponseFramer::new(64, 40);
            for chunk in data.chunks(cut) {
                let (a, b) = (fast.feed_with(chunk, true), slow.feed_with(chunk, false));
                prop_assert_eq!(a, b);
                if a.is_err() {
                    break;
                }
                prop_assert_eq!(fast.state, slow.state);
                prop_assert_eq!(fast.line_len, slow.line_len);
                prop_assert_eq!(fast.marker, slow.marker);
                prop_assert_eq!(fast.read_only_seen, slow.read_only_seen);
                prop_assert_eq!(fast.received, slow.received);
            }
        }
    }

    /// S3-1: the line cap restarts at each literal, so without a bound on the whole response a server could
    /// chain 1 MiB literals and make `async-imap` buffer hundreds of MiB.
    #[test]
    fn a_chain_of_literals_is_bounded_per_response() {
        let literal = vec![b'z'; 4000];
        let announce = b"* 1 FETCH (X {4000}\r\n";
        let cont = b" Y {4000}\r\n";
        // Cap of one response: max_line + max_literal = 5120. One literal fits, a second one does not.
        let mut f = ResponseFramer::new(MAX_LINE, MAX_LITERAL);
        f.feed(announce).unwrap();
        f.feed(&literal).unwrap();
        f.feed(cont).unwrap();
        assert_eq!(
            f.feed(&literal).unwrap_err(),
            WireFault::TooLarge("response")
        );

        // The same bytes as separate responses are fine: the counter restarts at a line end that is not an
        // announcement.
        let mut f = ResponseFramer::new(MAX_LINE, MAX_LITERAL);
        for _ in 0..50 {
            f.feed(announce).unwrap();
            f.feed(&literal).unwrap();
            f.feed(b")\r\n").unwrap();
        }

        // An endless chain stops right after the cap, whatever the chunking, so memory stays bounded.
        for chunk in [1_usize, 7, 4096] {
            let mut f = ResponseFramer::new(MAX_LINE, MAX_LITERAL);
            let mut stream = announce.to_vec();
            for _ in 0..40 {
                stream.extend_from_slice(&literal);
                stream.extend_from_slice(cont);
            }
            let mut failed = false;
            for part in stream.chunks(chunk) {
                if f.feed(part).is_err() {
                    failed = true;
                    break;
                }
            }
            assert!(failed, "chunk {chunk}");
            assert!(
                f.received() <= 5120 + 4096 + 64,
                "{} bytes read before the failure",
                f.received()
            );
        }
    }

    #[test]
    fn the_response_bound_is_the_limit_field() {
        let mut f = ResponseFramer::new(MAX_LINE, MAX_LITERAL).with_max_response(100);
        assert_eq!(
            f.feed(&[b'x'; 101]).unwrap_err(),
            WireFault::TooLarge("response")
        );
        let mut f = ResponseFramer::new(MAX_LINE, MAX_LITERAL).with_max_response(100);
        assert!(f.feed(&[b'x'; 100]).is_ok());
    }

    #[test]
    fn an_endless_line_fails_in_bounded_work() {
        let mut f = ResponseFramer::new(MAX_LINE, MAX_LITERAL);
        let chunk = vec![b'a'; 700];
        assert!(f.feed(&chunk).is_ok());
        assert_eq!(
            f.feed(&chunk).unwrap_err(),
            WireFault::TooLarge("response line")
        );
    }

    // ---- GuardedStream ----

    /// Spec 03 section 14: at least 1 GB/s of response bytes on one core, O(1) memory. Asserted in release
    /// builds only (a debug build is an order of magnitude slower by design).
    #[test]
    fn framer_throughput_target_in_release_builds() {
        const CHUNK: usize = 16 * 1024;
        const TOTAL: usize = 256 * 1024 * 1024;
        // A FETCH-like stream: a short line announcing a 2 KiB literal, then the literal, then the line end.
        let mut unit = b"* 4242 FETCH (UID 4242 BODY[HEADER.FIELDS (FROM)] {2048}\r\n".to_vec();
        unit.extend(std::iter::repeat_n(b'x', 2048));
        unit.extend_from_slice(b")\r\n");
        let mut stream = Vec::with_capacity(TOTAL + unit.len());
        while stream.len() < TOTAL {
            stream.extend_from_slice(&unit);
        }
        let mut framer = ResponseFramer::new(256 * 1024, 1024 * 1024);
        let started = std::time::Instant::now();
        for chunk in stream.chunks(CHUNK) {
            framer.feed(chunk).expect("a valid stream");
        }
        let seconds = started.elapsed().as_secs_f64();
        let rate = stream.len() as f64 / seconds / 1e9;
        eprintln!("framer: {rate:.2} GB/s over {} MiB", stream.len() >> 20);
        assert_eq!(framer.received(), stream.len() as u64);
        if !cfg!(debug_assertions) {
            assert!(rate >= 1.0, "{rate:.2} GB/s is under the 1 GB/s target");
        }

        // The worst case for a per-byte machine: nothing but short lines of text (a long `LIST`).
        let line = b"* LIST (\\HasNoChildren) \"/\" \"Projects/2024/Invoices and receipts\"\r\n";
        let mut text = Vec::with_capacity(TOTAL / 4 + line.len());
        while text.len() < TOTAL / 4 {
            text.extend_from_slice(line);
        }
        let mut framer = ResponseFramer::new(256 * 1024, 1024 * 1024);
        let started = std::time::Instant::now();
        for chunk in text.chunks(CHUNK) {
            framer.feed(chunk).expect("a valid stream");
        }
        let rate = text.len() as f64 / started.elapsed().as_secs_f64() / 1e9;
        eprintln!("framer, text lines only: {rate:.2} GB/s");
        if !cfg!(debug_assertions) {
            assert!(
                rate >= 0.25,
                "{rate:.2} GB/s of plain lines is under the floor"
            );
        }
    }

    #[tokio::test]
    async fn a_forbidden_command_never_reaches_the_socket() {
        let (client, mut server) = tokio::io::duplex(4096);
        let (mut guarded, _handle) = GuardedStream::new(
            client,
            Policy::ReadOnly,
            AuthMechanism::Xoauth2,
            MAX_LINE,
            MAX_LITERAL,
        );
        guarded.write_all(b"A1 CAPABILITY\r\n").await.unwrap();
        guarded.flush().await.unwrap();
        let err = guarded
            .write_all(b"A2 STORE 1 FLAGS (\\Deleted)\r\n")
            .await
            .unwrap_err();
        assert_eq!(
            WireFault::from_io(&err),
            Some(WireFault::Refused("write command"))
        );
        // Poisoned: even a harmless command is refused now, and nothing else arrives.
        let again = guarded.write_all(b"A3 NOOP\r\n").await.unwrap_err();
        assert!(WireFault::from_io(&again).is_some());
        assert!(guarded.flush().await.is_err());
        drop(guarded);
        let mut seen = Vec::new();
        server.read_to_end(&mut seen).await.unwrap();
        assert_eq!(seen, b"A1 CAPABILITY\r\n");
    }

    #[tokio::test]
    async fn async_imap_style_split_writes_arrive_as_one_line() {
        let (client, mut server) = tokio::io::duplex(4096);
        let (mut guarded, _handle) = GuardedStream::new(
            client,
            Policy::ReadOnly,
            AuthMechanism::Xoauth2,
            MAX_LINE,
            MAX_LITERAL,
        );
        for piece in [&b"A0001"[..], b" ", b"EXAMINE \"INBOX\"", b"\r\n"] {
            guarded.write_all(piece).await.unwrap();
        }
        guarded.flush().await.unwrap();
        let mut buf = [0u8; 64];
        let n = server.read(&mut buf).await.unwrap();
        assert_eq!(buf.get(..n).unwrap(), b"A0001 EXAMINE \"INBOX\"\r\n");
    }

    #[tokio::test]
    async fn reads_are_counted_framed_and_bounded() {
        let (client, mut server) = tokio::io::duplex(1 << 16);
        let (mut guarded, handle) =
            GuardedStream::new(client, Policy::ReadOnly, AuthMechanism::Xoauth2, 64, 128);
        server
            .write_all(b"* OK hello\r\nA1 OK [READ-ONLY] ok\r\n")
            .await
            .unwrap();
        let mut buf = [0u8; 256];
        let n = guarded.read(&mut buf).await.unwrap();
        assert_eq!(n, 34);
        assert_eq!(handle.bytes_received(), 34);
        assert!(handle.read_only_seen());
        handle.clear_read_only();
        assert!(!handle.read_only_seen());
        // A literal above the cap is an error before its bytes are read.
        server.write_all(b"* 1 FETCH {129}\r\n").await.unwrap();
        let err = guarded.read(&mut buf).await.unwrap_err();
        assert_eq!(
            WireFault::from_io(&err),
            Some(WireFault::TooLarge("literal"))
        );
        // And the stream stays failed.
        let again = guarded.read(&mut buf).await.unwrap_err();
        assert!(WireFault::from_io(&again).is_some());
    }

    #[tokio::test]
    async fn end_of_stream_is_recorded() {
        let (client, mut server) = tokio::io::duplex(1024);
        let (mut guarded, handle) = GuardedStream::new(
            client,
            Policy::ReadOnly,
            AuthMechanism::Xoauth2,
            MAX_LINE,
            MAX_LITERAL,
        );
        server.write_all(b"* OK\r\n").await.unwrap();
        drop(server);
        let mut all = Vec::new();
        guarded.read_to_end(&mut all).await.unwrap();
        assert_eq!(all, b"* OK\r\n");
        assert!(handle.eof_seen());
    }

    #[tokio::test]
    async fn the_handle_returns_the_guard_to_command_mode() {
        const AUTH: &[u8] = b"A1 AUTHENTICATE XOAUTH2\r\nAAAA\r\n";
        // Without the signal a command is not a SASL line.
        let (client, _server) = tokio::io::duplex(4096);
        let (mut guarded, _handle) = GuardedStream::new(
            client,
            Policy::ReadOnly,
            AuthMechanism::Xoauth2,
            MAX_LINE,
            MAX_LITERAL,
        );
        guarded.write_all(AUTH).await.unwrap();
        assert!(guarded.write_all(b"A2 CAPABILITY\r\n").await.is_err());
        // With it, the same line passes and reaches the socket.
        let (client, mut server) = tokio::io::duplex(4096);
        let (mut guarded, handle) = GuardedStream::new(
            client,
            Policy::ReadOnly,
            AuthMechanism::Xoauth2,
            MAX_LINE,
            MAX_LITERAL,
        );
        guarded.write_all(AUTH).await.unwrap();
        handle.authenticated();
        guarded.write_all(b"A2 CAPABILITY\r\n").await.unwrap();
        guarded.flush().await.unwrap();
        drop(guarded);
        let mut seen = Vec::new();
        server.read_to_end(&mut seen).await.unwrap();
        assert_eq!(
            seen,
            b"A1 AUTHENTICATE XOAUTH2\r\nAAAA\r\nA2 CAPABILITY\r\n"
        );
    }

    // ---- Policy::TrashMove (spec 07 sections 5.1 and 6.1) ----

    const ALL: &str = "[Gmail]/All Mail";
    const TRASH: &str = "[Gmail]/Trash";

    fn scope() -> TrashMoveScope {
        TrashMoveScope::new(ALL, TRASH).unwrap()
    }

    /// A trash move guard whose scope is armed, no line sent yet.
    fn armed() -> WriteGuard {
        let g = WriteGuard::new(Policy::TrashMove, AuthMechanism::Xoauth2, MAX_LINE);
        g.arm(scope()).unwrap();
        g
    }

    /// An armed trash move guard that has released its one `SELECT`.
    fn selected() -> WriteGuard {
        let mut g = armed();
        pass(&mut g, &format!("A1 SELECT \"{ALL}\"")).unwrap();
        g
    }

    fn mv(set: &str, name: &str) -> String {
        format!("A2 UID MOVE {set} \"{name}\"")
    }

    #[test]
    fn the_closed_trash_list_passes_unchanged_in_any_chunking() {
        let select = format!("A4 SELECT \"{ALL}\"");
        let first = mv("5,9:12,40", TRASH);
        let second = mv("101:600", TRASH);
        let lines = [
            "A1 CAPABILITY",
            "A2 LIST \"\" \"*\"",
            "A3 NOOP",
            select.as_str(),
            first.as_str(),
            second.as_str(),
            "A9 LOGOUT",
        ];
        let expected: String = lines.iter().map(|l| format!("{l}\r\n")).collect();
        // Whole lines.
        let mut g = armed();
        for line in lines {
            assert!(pass(&mut g, line).is_ok(), "{line}");
        }
        // One byte at a time, and in bursts of three.
        for burst in [1, 3] {
            let mut g = armed();
            let mut out = Vec::new();
            for chunk in expected.as_bytes().chunks(burst) {
                g.push(chunk).unwrap();
                out.extend(g.take_ready());
            }
            assert_eq!(out, expected.as_bytes(), "burst {burst}");
        }
        // The SASL exchange of a trash move connection is the one of the read-only guard.
        let mut g = WriteGuard::new(Policy::TrashMove, AuthMechanism::Xoauth2, MAX_LINE);
        assert!(pass(&mut g, "A1 AUTHENTICATE XOAUTH2").is_ok());
        assert!(pass(&mut g, "dXNlcj1hAWF1dGg9QmVhcmVyIHgBAQ==").is_ok());
        g.end_sasl();
        assert!(pass(&mut g, "A2 CAPABILITY").is_ok());
    }

    #[test]
    fn a_move_may_follow_the_select_any_number_of_times() {
        let mut g = selected();
        for n in 0..50_u32 {
            let line = mv(&format!("{}:{}", n * 500 + 1, n * 500 + 500), TRASH);
            assert!(pass(&mut g, &line).is_ok(), "{line}");
        }
    }

    #[test]
    fn nothing_that_writes_passes_before_the_scope_is_armed() {
        let unarmed = || WriteGuard::new(Policy::TrashMove, AuthMechanism::Xoauth2, MAX_LINE);
        for line in [format!("A1 SELECT \"{ALL}\""), mv("5", TRASH)] {
            let mut g = unarmed();
            assert!(pass(&mut g, &line).is_err(), "{line}");
            assert!(g.take_ready().is_empty());
            assert!(pass(&mut g, "A9 NOOP").is_err(), "poisoned after {line}");
        }
        // Arming later does not revive a poisoned guard; a new connection arms before it writes.
        let g = unarmed();
        g.arm(scope()).unwrap();
        assert_eq!(g.arm(scope()), Err("the scope is already armed"));
    }

    #[test]
    fn every_write_outside_the_grammar_is_refused_and_poisons_the_stream() {
        let ok_move = mv("5", TRASH);
        let refused = [
            // Order and repetition.
            (true, format!("A2 SELECT \"{ALL}\"")),
            (false, mv("5", TRASH)),
            // The name: anything but the armed one, exactly.
            (false, "A2 SELECT \"[Gmail]/Trash\"".to_owned()),
            (false, "A2 SELECT \"INBOX\"".to_owned()),
            (false, "A2 SELECT \"[gmail]/all mail\"".to_owned()),
            (false, "A2 SELECT \"[Gmail]/All Mail \"".to_owned()),
            (false, "A2 SELECT \"[Gmail]/All Mail\\\"".to_owned()),
            (
                false,
                "A2 SELECT \"[Gmail]/All Mail\" (CONDSTORE)".to_owned(),
            ),
            (false, "A2 SELECT [Gmail]/All Mail".to_owned()),
            (false, "A2 SELECT {16}".to_owned()),
            (false, "A2 SELECT \"[Gmail]/All Mail\" {5}".to_owned()),
            (true, mv("5", ALL)),
            (true, mv("5", "INBOX")),
            (true, mv("5", "[Gmail]/Sent Mail")),
            (true, mv("5", "[Gmail]/Spam")),
            (true, mv("5", "Label")),
            (true, mv("5", "[gmail]/trash")),
            (true, mv("5", "[Gmail]/Trash ")),
            (true, mv("5", " [Gmail]/Trash")),
            (true, mv("5", "[Gmail]/Trash/x")),
            (true, "A2 UID MOVE 5 [Gmail]/Trash".to_owned()),
            (true, "A2 UID MOVE 5 \"[Gmail]/Trash".to_owned()),
            (true, "A2 UID MOVE 5 \"[Gmail]/Trash\" \"INBOX\"".to_owned()),
            (true, "A2 UID MOVE 5 {13}".to_owned()),
            (true, "A2 UID MOVE 5 \"[Gmail]/Trash\" {5+}".to_owned()),
            // The set.
            (true, mv("1:501", TRASH)),
            (true, mv("1:100000", TRASH)),
            (true, mv("*", TRASH)),
            (true, mv("1:*", TRASH)),
            (true, mv("0", TRASH)),
            (true, mv("05", TRASH)),
            (true, mv("9,5", TRASH)),
            (true, mv("5,5", TRASH)),
            (true, mv("1,2", TRASH)),
            (true, mv("1:5,4:9", TRASH)),
            (true, mv("5,", TRASH)),
            (true, mv("", TRASH)),
            // Every other write, in the selected state.
            (true, "A2 MOVE 5 \"[Gmail]/Trash\"".to_owned()),
            (true, "A2 STORE 5 +FLAGS (\\Deleted)".to_owned()),
            (true, "A2 UID STORE 5 +FLAGS (\\Deleted)".to_owned()),
            (true, "A2 UID STORE 5 +X-GM-LABELS (\\Trash)".to_owned()),
            (true, "A2 COPY 5 \"[Gmail]/Trash\"".to_owned()),
            (true, "A2 UID COPY 5 \"[Gmail]/Trash\"".to_owned()),
            (true, "A2 EXPUNGE".to_owned()),
            (true, "A2 UID EXPUNGE 5".to_owned()),
            (true, "A2 UID EXPUNGE 1:*".to_owned()),
            (true, "A2 CLOSE".to_owned()),
            (true, "A2 UNSELECT".to_owned()),
            (true, "A2 CREATE \"x\"".to_owned()),
            (true, "A2 DELETE \"[Gmail]/Trash\"".to_owned()),
            (true, "A2 RENAME \"a\" \"b\"".to_owned()),
            (true, "A2 APPEND \"x\" {5}".to_owned()),
            (true, "A2 SUBSCRIBE \"x\"".to_owned()),
            (true, "A2 IDLE".to_owned()),
            (true, "A2 COMPRESS DEFLATE".to_owned()),
            (true, "A2 ENABLE CONDSTORE".to_owned()),
            (true, "A2 LOGIN a b".to_owned()),
            // Every read: reads happen on the read-only connection.
            (true, "A2 EXAMINE \"[Gmail]/All Mail\"".to_owned()),
            (true, "A2 STATUS \"INBOX\" (MESSAGES)".to_owned()),
            (true, "A2 UID FETCH 5 (UID X-GM-MSGID FLAGS)".to_owned()),
            (true, "A2 UID FETCH 1:5 (UID BODYSTRUCTURE)".to_owned()),
            (true, "A2 UID SEARCH UID 1:5".to_owned()),
            (true, "A2 FETCH 1 (FLAGS)".to_owned()),
            // Framing: CRLF injection in a name, a bare CR or LF, NUL, a control byte, a too-long line.
            (
                true,
                "A2 UID MOVE 5 \"[Gmail]/Trash\"\r\nA3 UID EXPUNGE 5".to_owned(),
            ),
            (true, "A2 UID MOVE 5 \"[Gmail]/Tr\rash\"".to_owned()),
            (true, "A2 UID MOVE 5 \"[Gmail]/Tr\nash\"".to_owned()),
            (true, "A2 UID MOVE 5 \"[Gmail]/Tr\0ash\"".to_owned()),
            (true, "A2 UID MOVE 5 \"[Gmail]/Tr\u{7}ash\"".to_owned()),
            (true, format!("A2 UID MOVE 5 \"{}\"", "x".repeat(MAX_LINE))),
            (
                false,
                "A2 SELECT \"[Gmail]/All Mail\"\r\nA3 UID EXPUNGE 5".to_owned(),
            ),
            (false, "A2 SELECT \"[Gmail]/All\r\n Mail\"".to_owned()),
            // Tags.
            (true, ok_move.replace("A2", "")),
            (true, ok_move.replace("A2", "A 2")),
            (true, ok_move.replace("A2", "A2!")),
            (true, ok_move.replace("A2", &"A".repeat(17))),
        ];
        for (after_select, line) in refused {
            let mut g = if after_select { selected() } else { armed() };
            // `pass` appends one CRLF; lines that hold their own CR or LF are written as they are.
            let result = pass(&mut g, &line);
            assert!(result.is_err(), "{line:?} must be refused");
            assert!(g.take_ready().is_empty(), "nothing released for {line:?}");
            assert!(pass(&mut g, "A9 NOOP").is_err(), "poisoned after {line:?}");
        }
    }

    #[test]
    fn a_second_select_is_refused_even_for_the_armed_name() {
        let mut g = selected();
        assert_eq!(
            pass(&mut g, &format!("A2 SELECT \"{ALL}\"")),
            Err("a second select on one connection")
        );
    }

    #[test]
    fn select_of_trash_and_move_before_select_have_their_own_reasons() {
        let mut g = armed();
        assert_eq!(pass(&mut g, &mv("5", TRASH)), Err("move before select"));
        let mut g = armed();
        assert_eq!(
            pass(&mut g, &format!("A1 SELECT \"{TRASH}\"")),
            Err("select of a mailbox that is not the armed all mail")
        );
        let mut g = selected();
        assert_eq!(
            pass(&mut g, &mv("5", ALL)),
            Err("move to a mailbox that is not the armed trash")
        );
    }

    #[test]
    fn names_with_quotes_and_backslashes_compare_after_unescaping() {
        let odd = TrashMoveScope::new("A \"b\" \\ c", "T").unwrap();
        let g = WriteGuard::new(Policy::TrashMove, AuthMechanism::Xoauth2, MAX_LINE);
        g.arm(odd).unwrap();
        let mut g = g;
        let line = TrashMoveCommand::SelectAll {
            mailbox: "A \"b\" \\ c".to_owned(),
        }
        .encode("A1");
        assert!(pass(&mut g, &line).is_ok(), "{line}");
        let wrong = TrashMoveCommand::UidMove {
            set: crate::fetch::UidSet::from_sorted(&[5]).unwrap(),
            mailbox: "T\"".to_owned(),
        }
        .encode("A2");
        assert!(pass(&mut g, &wrong).is_err());
    }

    #[test]
    fn the_read_only_policy_refuses_every_trash_line() {
        let all = format!("A1 SELECT \"{ALL}\"");
        let moved = mv("5,9:12", TRASH);
        let long_move = mv("1:500", TRASH);
        for line in [
            all.as_str(),
            moved.as_str(),
            long_move.as_str(),
            "A3 UID MOVE 5 \"x\"",
            "A4 MOVE 5 \"x\"",
            "A5 SELECT \"INBOX\"",
        ] {
            let mut g = guard();
            assert!(pass(&mut g, line).is_err(), "{line}");
            assert!(g.take_ready().is_empty());
        }
        // The only read line that is new is the ids read, and the trash move policy refuses it.
        let mut g = guard();
        assert!(pass(&mut g, "A1 UID FETCH 5,9:12 (UID X-GM-MSGID FLAGS)").is_ok());
        let mut g = armed();
        assert!(pass(&mut g, "A1 UID FETCH 5,9:12 (UID X-GM-MSGID FLAGS)").is_err());
    }

    #[test]
    fn the_read_only_guard_does_not_read_the_scope() {
        // Arming a scope on a read-only guard changes nothing: it still refuses both write lines.
        let g = WriteGuard::new(Policy::ReadOnly, AuthMechanism::Xoauth2, MAX_LINE);
        g.arm(scope()).unwrap();
        let mut g = g;
        assert!(pass(&mut g, &format!("A1 SELECT \"{ALL}\"")).is_err());
    }

    #[tokio::test]
    async fn a_trash_stream_arms_through_its_handle_and_writes_exactly_two_lines() {
        let (client, mut server) = tokio::io::duplex(4096);
        let (mut guarded, handle) = GuardedStream::new(
            client,
            Policy::TrashMove,
            AuthMechanism::Xoauth2,
            MAX_LINE,
            MAX_LITERAL,
        );
        // Unarmed: the SELECT is refused and poisons the stream.
        let early = guarded
            .write_all(format!("A1 SELECT \"{ALL}\"\r\n").as_bytes())
            .await
            .unwrap_err();
        assert!(WireFault::from_io(&early).is_some());
        drop(guarded);
        let mut seen = Vec::new();
        server.read_to_end(&mut seen).await.unwrap();
        assert!(seen.is_empty());

        let (client, mut server) = tokio::io::duplex(4096);
        let (mut guarded, handle2) = GuardedStream::new(
            client,
            Policy::TrashMove,
            AuthMechanism::Xoauth2,
            MAX_LINE,
            MAX_LITERAL,
        );
        handle2.arm(scope()).unwrap();
        assert!(handle2.arm(scope()).is_err());
        guarded.write_all(b"A1 CAPABILITY\r\n").await.unwrap();
        guarded
            .write_all(format!("A2 SELECT \"{ALL}\"\r\n").as_bytes())
            .await
            .unwrap();
        guarded
            .write_all(format!("A3 UID MOVE 7:9 \"{TRASH}\"\r\n").as_bytes())
            .await
            .unwrap();
        guarded.flush().await.unwrap();
        let stray = guarded
            .write_all(b"A4 UID EXPUNGE 7:9\r\n")
            .await
            .unwrap_err();
        assert_eq!(
            WireFault::from_io(&stray),
            Some(WireFault::Refused("write command"))
        );
        drop(guarded);
        drop(handle);
        let mut seen = Vec::new();
        server.read_to_end(&mut seen).await.unwrap();
        assert_eq!(
            String::from_utf8(seen).unwrap(),
            format!("A1 CAPABILITY\r\nA2 SELECT \"{ALL}\"\r\nA3 UID MOVE 7:9 \"{TRASH}\"\r\n")
        );
    }

    /// A line made of the pieces the two grammars are built from, plus noise.
    fn soup_line() -> impl Strategy<Value = String> {
        let piece = prop_oneof![
            Just("SELECT".to_owned()),
            Just("UID".to_owned()),
            Just("MOVE".to_owned()),
            Just("FETCH".to_owned()),
            Just("STORE".to_owned()),
            Just("EXPUNGE".to_owned()),
            Just("COPY".to_owned()),
            Just("EXAMINE".to_owned()),
            Just("LIST".to_owned()),
            Just("NOOP".to_owned()),
            Just("CAPABILITY".to_owned()),
            Just("LOGOUT".to_owned()),
            Just("\"[Gmail]/All Mail\"".to_owned()),
            Just("\"[Gmail]/Trash\"".to_owned()),
            Just("\"INBOX\"".to_owned()),
            Just("\"\" \"*\"".to_owned()),
            Just("5,9:12".to_owned()),
            Just("1:500".to_owned()),
            Just("1:501".to_owned()),
            Just("*".to_owned()),
            Just("(UID X-GM-MSGID FLAGS)".to_owned()),
            Just("(CONDSTORE)".to_owned()),
            Just("{5}".to_owned()),
            "[ -~]{0,6}".prop_map(|s| s),
        ];
        prop::collection::vec(piece, 1..6).prop_map(|p| format!("A1 {}", p.join(" ")))
    }

    proptest! {
        #[test]
        fn the_trash_release_set_is_inside_the_closed_list_and_re_parses(line in soup_line()) {
            let mut read_only = guard();
            let mut trash = selected_for_soup();
            let by_read_only = pass(&mut read_only, &line).is_ok();
            let by_trash = pass(&mut trash, &line).is_ok();
            let (_, rest) = line.split_once(' ').unwrap();
            if by_trash {
                match TrashMoveCommand::parse(rest.as_bytes()) {
                    Ok(TrashMoveCommand::Shared(_)) => {}
                    Ok(TrashMoveCommand::SelectAll { .. }) => {
                        // The soup guard already selected: a second SELECT never passes.
                        prop_assert!(false, "a second SELECT passed: {line}");
                    }
                    Ok(TrashMoveCommand::UidMove { mailbox, .. }) => {
                        prop_assert_eq!(mailbox, TRASH);
                        prop_assert!(!by_read_only, "the read-only guard released a move: {line}");
                    }
                    Err(why) => prop_assert!(false, "released but does not parse ({why}): {line}"),
                }
            }
            if by_read_only && by_trash {
                prop_assert!(matches!(
                    TrashMoveCommand::parse(rest.as_bytes()),
                    Ok(TrashMoveCommand::Shared(_))
                ));
            }
            if by_read_only {
                prop_assert!(ReadOnlyCommand::parse(rest.as_bytes()).is_ok());
            }
        }

        #[test]
        fn arbitrary_bytes_never_release_a_write_to_either_guard(
            bytes in prop::collection::vec(any::<u8>(), 0..200)
        ) {
            for policy in [Policy::ReadOnly, Policy::TrashMove] {
                let mut g = WriteGuard::new(policy, AuthMechanism::Xoauth2, MAX_LINE);
                g.arm(scope()).unwrap();
                let _ = g.push(&bytes);
                let released = g.take_ready();
                for line in released.split(|&b| b == b'\n') {
                    let line = line.strip_suffix(b"\r").unwrap_or(line);
                    if line.is_empty() {
                        continue;
                    }
                    let (_, rest) = split_tag(line).unwrap();
                    if let Ok(TrashMoveCommand::UidMove { mailbox, .. }) = TrashMoveCommand::parse(rest) {
                        // Only a guard that selected first could release it: never on random bytes.
                        prop_assert!(false, "released a move: {mailbox}");
                    }
                    let mut direct = guard();
                    let _ = direct.push(b"");
                    prop_assert!(ReadOnlyCommand::parse(rest).is_ok() || policy == Policy::TrashMove);
                }
            }
        }
    }

    /// A trash move guard that already released its `SELECT`, for the byte soup.
    fn selected_for_soup() -> WriteGuard {
        selected()
    }

    // ---- The guard is bound to the mechanism of the connection (spec 09 I60, I61) ----

    const MECHANISMS: [(AuthMechanism, &str); 2] = [
        (AuthMechanism::Xoauth2, "XOAUTH2"),
        (AuthMechanism::Plain, "PLAIN"),
    ];
    const POLICIES: [Policy; 2] = [Policy::ReadOnly, Policy::TrashMove];
    /// `\0me@gmail.com\0abcdefghijklmnop` in base64.
    const PLAIN_LINE: &str = "AG1lQGdtYWlsLmNvbQBhYmNkZWZnaGlqa2xtbm9w";

    fn bound(policy: Policy, mechanism: AuthMechanism) -> WriteGuard {
        WriteGuard::new(policy, mechanism, MAX_LINE)
    }

    #[test]
    fn a_plain_connection_releases_the_continuation_form_and_returns_to_command_mode() {
        for policy in POLICIES {
            let mut g = bound(policy, AuthMechanism::Plain);
            assert_eq!(
                pass(&mut g, "A1 AUTHENTICATE PLAIN").unwrap(),
                b"A1 AUTHENTICATE PLAIN\r\n"
            );
            assert!(pass(&mut g, PLAIN_LINE).is_ok());
            assert!(pass(&mut g, "").is_ok(), "the answer to a second challenge");
            assert!(pass(&mut g, "*").is_ok());
            assert!(pass(&mut g, "AAAA").is_err(), "only three SASL lines");
            let mut g = bound(policy, AuthMechanism::Plain);
            pass(&mut g, "A1 AUTHENTICATE PLAIN").unwrap();
            pass(&mut g, PLAIN_LINE).unwrap();
            g.end_sasl();
            assert!(pass(&mut g, "A2 CAPABILITY").is_ok());
            assert!(pass(&mut g, "A3 STORE 1 FLAGS ()").is_err());
        }
    }

    #[test]
    fn a_connection_refuses_the_authenticate_line_of_the_other_mechanism() {
        for policy in POLICIES {
            for (mechanism, word) in MECHANISMS {
                let (_, other) = MECHANISMS
                    .iter()
                    .copied()
                    .find(|(m, _)| *m != mechanism)
                    .unwrap();
                let mut g = bound(policy, mechanism);
                let why = pass(&mut g, &format!("A1 AUTHENTICATE {other}")).unwrap_err();
                assert_eq!(
                    why,
                    "AUTHENTICATE with a mechanism this connection was not opened for"
                );
                assert!(!g.has_ready());
                // Poisoned: the right mechanism does not pass afterwards either.
                assert!(pass(&mut g, &format!("A2 AUTHENTICATE {word}")).is_err());
            }
        }
    }

    #[test]
    fn only_one_authenticate_is_released_on_a_connection_for_either_mechanism() {
        for policy in POLICIES {
            for (mechanism, word) in MECHANISMS {
                let mut g = bound(policy, mechanism);
                pass(&mut g, &format!("A1 AUTHENTICATE {word}")).unwrap();
                pass(&mut g, "AAAA").unwrap();
                g.end_sasl();
                assert_eq!(
                    pass(&mut g, &format!("A2 AUTHENTICATE {word}")).unwrap_err(),
                    "a second AUTHENTICATE on one connection"
                );
            }
        }
    }

    #[test]
    fn login_and_every_other_authenticate_shape_are_refused_for_both_mechanisms() {
        for policy in POLICIES {
            for (mechanism, _) in MECHANISMS {
                for bad in [
                    "A1 LOGIN me@gmail.com abcdefghijklmnop",
                    "A1 LOGIN \"me@gmail.com\" \"abcdefghijklmnop\"",
                    "A1 login a b",
                    "A1 AUTHENTICATE LOGIN",
                    "A1 AUTHENTICATE PLAIN AG1lAGE=",
                    "A1 AUTHENTICATE PLAIN =",
                    "A1 AUTHENTICATE PLAIN XOAUTH2",
                    "A1 AUTHENTICATE XOAUTH2 PLAIN",
                    "A1 AUTHENTICATE",
                    "A1 AUTHENTICATE  PLAIN",
                    "A1 AUTHENTICATE PLAIN ",
                    "A1 AUTHENTICATE PLAINX",
                    "A1 AUTHENTICATE OAUTHBEARER",
                    "A1 AUTHENTICATE SCRAM-SHA-256",
                    "A1 AUTHENTICATE PLAIN {16}",
                ] {
                    let mut g = bound(policy, mechanism);
                    assert!(
                        pass(&mut g, bad).is_err(),
                        "{policy:?} {mechanism:?} {bad:?}"
                    );
                    assert!(!g.has_ready(), "{bad:?}");
                }
            }
        }
    }

    #[test]
    fn a_sasl_line_before_authenticate_is_refused_on_both_mechanisms() {
        for policy in POLICIES {
            for (mechanism, _) in MECHANISMS {
                let mut g = bound(policy, mechanism);
                assert!(pass(&mut g, PLAIN_LINE).is_err());
            }
        }
    }

    #[test]
    fn the_sasl_lines_of_a_plain_connection_are_base64_or_a_lone_star_and_bounded() {
        for bad in [
            "a b",
            "\0me\0x",
            "dXN\u{e9}",
            "**",
            "A1 LOGIN a b",
            "A1 NOOP",
        ] {
            let mut g = bound(Policy::ReadOnly, AuthMechanism::Plain);
            pass(&mut g, "A1 AUTHENTICATE PLAIN").unwrap();
            assert!(pass(&mut g, bad).is_err(), "{bad:?}");
        }
        let mut g = WriteGuard::new(Policy::ReadOnly, AuthMechanism::Plain, 100_000);
        pass(&mut g, "A1 AUTHENTICATE PLAIN").unwrap();
        assert!(pass(&mut g, &"A".repeat(MAX_SASL_LINE_BYTES + 1)).is_err());
    }

    #[tokio::test]
    async fn a_plain_stream_writes_the_exchange_and_refuses_the_other_mechanism() {
        for policy in POLICIES {
            let (client, mut server) = tokio::io::duplex(4096);
            let (mut guarded, handle) =
                GuardedStream::new(client, policy, AuthMechanism::Plain, MAX_LINE, MAX_LITERAL);
            guarded
                .write_all(format!("A1 AUTHENTICATE PLAIN\r\n{PLAIN_LINE}\r\n").as_bytes())
                .await
                .unwrap();
            handle.authenticated();
            guarded.write_all(b"A2 CAPABILITY\r\n").await.unwrap();
            guarded.flush().await.unwrap();
            drop(guarded);
            let mut seen = Vec::new();
            server.read_to_end(&mut seen).await.unwrap();
            assert_eq!(
                seen,
                format!("A1 AUTHENTICATE PLAIN\r\n{PLAIN_LINE}\r\nA2 CAPABILITY\r\n").as_bytes()
            );

            let (client, mut server) = tokio::io::duplex(4096);
            let (mut guarded, _handle) = GuardedStream::new(
                client,
                policy,
                AuthMechanism::Xoauth2,
                MAX_LINE,
                MAX_LITERAL,
            );
            let err = guarded
                .write_all(b"A1 AUTHENTICATE PLAIN\r\n")
                .await
                .unwrap_err();
            assert!(WireFault::from_io(&err).is_some());
            drop(guarded);
            let mut seen = Vec::new();
            server.read_to_end(&mut seen).await.unwrap();
            assert!(seen.is_empty(), "nothing reached the socket");
        }
    }

    /// One step of a hostile client: a line, raw bytes, or the session telling the guard SASL is over.
    #[derive(Clone, Debug)]
    enum Step {
        Line(String),
        Bytes(Vec<u8>),
        EndSasl,
        /// A whole exchange: the `AUTHENTICATE` line, one SASL line, then the session's end-of-SASL signal.
        Exchange(&'static str),
    }

    fn step() -> impl Strategy<Value = Step> {
        let lines = prop::sample::select(vec![
            "A1 AUTHENTICATE XOAUTH2",
            "A2 AUTHENTICATE PLAIN",
            "a3 authenticate plain",
            "A4 AUTHENTICATE PLAIN AG1l",
            "A5 AUTHENTICATE LOGIN",
            "A6 LOGIN me@gmail.com abcdefghijklmnop",
            "A7 CAPABILITY",
            "A8 NOOP",
            "A9 LOGOUT",
            "AA LIST \"\" \"*\"",
            "AG1lQGdtYWlsLmNvbQBhYmNkZWZnaGlqa2xtbm9w",
            "dXNlcj1hQGIuY29tAWF1dGg9QmVhcmVyIHRva2VuAQE=",
            "*",
            "",
            "AAAA",
        ])
        .prop_map(str::to_owned);
        prop_oneof![
            4 => lines.prop_map(Step::Line),
            1 => prop::collection::vec(any::<u8>(), 0..60).prop_map(Step::Bytes),
            2 => Just(Step::EndSasl),
            3 => prop::sample::select(vec!["XOAUTH2", "PLAIN"]).prop_map(Step::Exchange),
        ]
    }

    proptest! {
        /// No sequence of lines puts an `AUTHENTICATE` of the other mechanism, a second `AUTHENTICATE` or a
        /// `LOGIN` on a connection, whatever the policy and the mechanism it was opened for.
        #[test]
        fn no_sequence_releases_a_login_a_foreign_mechanism_or_a_second_authenticate(
            steps in prop::collection::vec(step(), 0..40)
        ) {
            for policy in POLICIES {
                for (mechanism, word) in MECHANISMS {
                    let mut g = bound(policy, mechanism);
                    let mut released: Vec<String> = Vec::new();
                    for step in &steps {
                        match step {
                            Step::Line(line) => {
                                let _ = g.push(format!("{line}\r\n").as_bytes());
                            }
                            Step::Bytes(bytes) => {
                                let _ = g.push(bytes);
                            }
                            Step::EndSasl => g.end_sasl(),
                            Step::Exchange(word) => {
                                let exchange = format!("A1 AUTHENTICATE {word}\r\n{PLAIN_LINE}\r\n");
                                if g.push(exchange.as_bytes()).is_ok() {
                                    g.end_sasl();
                                }
                            }
                        }
                        let out = g.take_ready();
                        let text = String::from_utf8_lossy(&out).into_owned();
                        released.extend(text.split("\r\n").filter(|l| !l.is_empty()).map(str::to_owned));
                    }
                    let authenticates: Vec<&String> = released
                        .iter()
                        .filter(|l| l.split(' ').nth(1).is_some_and(|v| v.eq_ignore_ascii_case("AUTHENTICATE")))
                        .collect();
                    prop_assert!(authenticates.len() <= 1, "{authenticates:?}");
                    for line in &authenticates {
                        prop_assert!(
                            line.split(' ').nth(2).is_some_and(|m| m.eq_ignore_ascii_case(word)) && line.split(' ').count() == 3,
                            "{policy:?} {mechanism:?}: {line}"
                        );
                    }
                    for line in &released {
                        prop_assert!(
                            !line.split(' ').nth(1).is_some_and(|v| v.eq_ignore_ascii_case("LOGIN")),
                            "LOGIN released: {line}"
                        );
                    }
                    // A SASL line is released only after an AUTHENTICATE was.
                    if authenticates.is_empty() {
                        for line in &released {
                            prop_assert!(line.contains(' '), "a bare SASL line without AUTHENTICATE: {line}");
                        }
                    }
                }
            }
        }
    }
}
