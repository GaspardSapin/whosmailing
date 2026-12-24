//! The IMAP connection state machine of the fake (spec 03 section 11.2).
//!
//! `serve` runs one connection over an already-established TLS stream: greeting, then read a command, log it
//! (before dispatch, so an unimplemented command is still logged), apply the injected faults, answer.

mod changes;
mod commands;
pub(crate) mod fetch;
mod ids;
mod lines;
pub(crate) mod parser;
mod response;
mod search;
mod structure;
mod trash_move;
pub(crate) mod uidset;
mod view;

use std::io;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadHalf, WriteHalf};

use crate::config::GreetingFault;
use crate::faults::{
    ENDLESS_LINE_CAP, OVERSIZE_LINE_BYTES, OVERSIZE_LITERAL_ANNOUNCED, OVERSIZE_LITERAL_SENT,
    ResponseFault, SLOW_BYTE_DELAY,
};
use crate::log::{self, CommandClass, LoggedCommand};
use crate::state::{Shared, lock};
use lines::{Line, LineReader};
use parser::{Builder, MAX_LINE, MAX_LITERAL, MAX_LITERALS, Token};

/// Time allowed to write one answer to a client that does not read.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// Size of the filler chunks of the oversize and endless faults.
const FILLER_CHUNK: usize = 8192;
/// The greeting.
const GREETING: &str = "* OK Gimap ready for requests from 127.0.0.1 fake\r\n";

/// What the server knows about the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    NotAuthenticated,
    Authenticated {
        account: usize,
    },
    /// A mailbox (its index in the account) was `EXAMINE`d (read-only).
    Examined {
        account: usize,
        mailbox: usize,
    },
    /// A mailbox was `SELECT`ed (read-write; only on a trash-enabled fake).
    Selected {
        account: usize,
        mailbox: usize,
    },
}

/// A parsed, logged command.
struct Command {
    tag: String,
    verb: String,
    args: Vec<Token>,
    /// The command text after the tag, byte for byte as received (literals shown as `<literal:n>`).
    raw: String,
}

/// The outcome of reading one command.
enum Next {
    Eof,
    /// Send this and read the next command.
    Reply(Vec<u8>),
    /// Send this and close.
    ReplyClose(Vec<u8>),
    Command(Command),
}

/// Whether the connection goes on after a command.
enum Flow {
    Continue,
    Close,
}

struct Connection<S> {
    reader: LineReader<ReadHalf<S>>,
    writer: WriteHalf<S>,
    shared: Arc<Shared>,
    id: u32,
    state: State,
    commands_seen: u32,
    condstore: bool,
    /// Position in the order of logged commands of the last command this connection logged.
    last_position: u64,
    /// The connection was refused with `BYE Too many` (`Fault::ByeTooMany`) and only says so.
    refused: bool,
    /// Whether a `CAPABILITY` answer of this connection announced `AUTH=PLAIN` (spec 09 I60).
    plain_announced: bool,
    /// The mailbox this session opened and the snapshot of it the session sees (trash move mode only, `view.rs`).
    view: Option<(usize, Arc<crate::mutate::Overlay>)>,
}

/// Counts one open IMAP connection; leaving (or an abort) counts it out.
struct OpenGuard(Arc<Shared>);

impl Drop for OpenGuard {
    fn drop(&mut self) {
        self.0.open_connections.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Serves one IMAP connection until the client leaves, a fault ends it or an I/O error happens.
/// Errors end the connection quietly: a hostile client is expected to cause them.
pub(crate) async fn serve<S>(stream: S, shared: Arc<Shared>, id: u32)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (read, write) = tokio::io::split(stream);
    let open = shared
        .open_connections
        .fetch_add(1, Ordering::SeqCst)
        .saturating_add(1);
    let _open = OpenGuard(Arc::clone(&shared));
    let refused = lock(&shared.behavior)
        .too_many_over()
        .is_some_and(|over| open > over);
    if !refused {
        shared
            .max_open_connections
            .fetch_max(open, Ordering::SeqCst);
    }
    let mut connection = Connection {
        reader: LineReader::new(read),
        writer: write,
        shared,
        id,
        state: State::NotAuthenticated,
        commands_seen: 0,
        condstore: false,
        last_position: 0,
        refused,
        plain_announced: false,
        view: None,
    };
    let _ = connection.run().await;
    let _ = connection.writer.shutdown().await;
}

impl<S: AsyncRead + AsyncWrite + Unpin> Connection<S> {
    async fn run(&mut self) -> io::Result<()> {
        let (delay, greeting) = {
            let behavior = lock(&self.shared.behavior);
            (behavior.delay(), behavior.greeting())
        };
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        if self.refused {
            return self
                .write_raw(b"* BYE Too many simultaneous connections.\r\n")
                .await;
        }
        match greeting {
            None => self.write_raw(GREETING.as_bytes()).await?,
            Some(GreetingFault::Bye) => {
                return self
                    .write_raw(b"* BYE Fake: not accepting connections\r\n")
                    .await;
            }
            Some(GreetingFault::Preauth) => {
                self.write_raw(b"* PREAUTH Fake: already logged in\r\n")
                    .await?;
            }
            Some(GreetingFault::Garbage) => {
                return self.write_raw(b"HELLO, this is not IMAP\r\n").await;
            }
        }
        loop {
            match self.read_command().await? {
                Next::Eof => return Ok(()),
                Next::Reply(bytes) => {
                    if !self.send(&bytes).await? {
                        return Ok(());
                    }
                }
                Next::ReplyClose(bytes) => {
                    self.send(&bytes).await?;
                    return Ok(());
                }
                Next::Command(command) => {
                    if matches!(self.handle(command).await?, Flow::Close) {
                        return Ok(());
                    }
                }
            }
        }
    }

    /// Writes bytes as they are (no fault shaping): the greeting and `+` continuation requests.
    async fn write_raw(&mut self, bytes: &[u8]) -> io::Result<()> {
        match tokio::time::timeout(WRITE_TIMEOUT, async {
            self.writer.write_all(bytes).await?;
            self.writer.flush().await
        })
        .await
        {
            Ok(result) => {
                if result.is_ok() {
                    self.shared
                        .bytes_sent
                        .fetch_add(bytes.len() as u64, Ordering::SeqCst);
                }
                result
            }
            Err(_) => Err(io::ErrorKind::TimedOut.into()),
        }
    }

    /// Sends an answer through the fault injection points (delay, hostile shapes). Output: `false` when the
    /// fault means the connection must now close.
    async fn send(&mut self, bytes: &[u8]) -> io::Result<bool> {
        let (delay, fault) = {
            let behavior = lock(&self.shared.behavior);
            (behavior.delay(), behavior.response_fault())
        };
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        let filler = [b'x'; FILLER_CHUNK];
        match fault {
            None => self.write_raw(bytes).await?,
            Some(ResponseFault::OversizeLine) => {
                self.write_raw(b"* OK ").await?;
                let mut left = OVERSIZE_LINE_BYTES;
                while left > 0 {
                    let n = left.min(FILLER_CHUNK);
                    self.write_raw(filler.get(..n).unwrap_or_default()).await?;
                    left -= n;
                }
                self.write_raw(b"\r\n").await?;
                self.write_raw(bytes).await?;
            }
            Some(ResponseFault::OversizeLiteral) => {
                let announce =
                    format!("* LIST (\\HasNoChildren) \"/\" {{{OVERSIZE_LITERAL_ANNOUNCED}}}\r\n");
                self.write_raw(announce.as_bytes()).await?;
                let mut left = OVERSIZE_LITERAL_SENT;
                while left > 0 {
                    let n = left.min(FILLER_CHUNK);
                    self.write_raw(filler.get(..n).unwrap_or_default()).await?;
                    left -= n;
                }
                self.write_raw(bytes).await?;
            }
            Some(ResponseFault::EndlessLine) => {
                self.write_raw(b"* OK ").await?;
                let mut sent = 0usize;
                while sent < ENDLESS_LINE_CAP {
                    // A write error means the client gave up: stop quietly.
                    if self.write_raw(&filler).await.is_err() {
                        break;
                    }
                    sent += FILLER_CHUNK;
                }
                return Ok(false);
            }
            Some(ResponseFault::Truncate) => {
                let half = bytes.len() / 2;
                self.write_raw(bytes.get(..half).unwrap_or_default())
                    .await?;
                return Ok(false);
            }
            Some(ResponseFault::SlowLoris) => {
                for byte in bytes {
                    self.write_raw(std::slice::from_ref(byte)).await?;
                    tokio::time::sleep(SLOW_BYTE_DELAY).await;
                }
            }
        }
        Ok(true)
    }

    /// Records a command (parsed or not) in the shared log.
    fn log(&mut self, tag: &str, verb: &str, line: &str, class: CommandClass) {
        self.last_position = lock(&self.shared.commands).push(LoggedCommand {
            conn: self.id,
            tag: log::logged_tag(tag),
            verb: log::logged_verb(verb),
            line: log::logged_line(verb, line),
            class,
        });
    }

    /// Reads, tokenizes and logs one command, assembling literals the client sends.
    async fn read_command(&mut self) -> io::Result<Next> {
        let first = match self.reader.read_line(MAX_LINE).await? {
            Line::Eof => return Ok(Next::Eof),
            Line::TooLong => {
                self.log("", "", "<line too long>", CommandClass::Unknown);
                return Ok(Next::Reply(b"* BAD Line too long\r\n".to_vec()));
            }
            Line::Data(line) => line,
        };
        let Ok((tag, rest)) = parser::split_tag(&first) else {
            let shown = String::from_utf8_lossy(&first).into_owned();
            self.log("", "", &shown, CommandClass::Unknown);
            return Ok(Next::Reply(b"* BAD Invalid tag\r\n".to_vec()));
        };
        let tag = tag.to_owned();
        let bad = |text: &str| Next::Reply(format!("{tag} BAD {text}\r\n").into_bytes());

        let mut builder = Builder::new();
        let mut shown = String::new();
        let mut segment = rest.to_vec();
        let mut literals = 0usize;
        loop {
            let announced = match builder.feed(&segment) {
                Ok(announced) => announced,
                Err(_) => {
                    shown.push_str(&String::from_utf8_lossy(&segment));
                    self.log(&tag, "", &shown, CommandClass::Unknown);
                    return Ok(bad("Could not parse command"));
                }
            };
            let Some(announced) = announced else {
                shown.push_str(&String::from_utf8_lossy(&segment));
                break;
            };
            let head = segment.get(..announced.start).unwrap_or_default();
            shown.push_str(&String::from_utf8_lossy(head));
            shown.push_str(&format!("<literal:{}>", announced.len));
            let size = usize::try_from(announced.len).unwrap_or(usize::MAX);
            if size > MAX_LITERAL || literals >= MAX_LITERALS {
                self.log(&tag, "", &shown, CommandClass::Unknown);
                let reply =
                    format!("{tag} BAD [TOOBIG] Literal too large\r\n* BYE Literal too large\r\n");
                return Ok(Next::ReplyClose(reply.into_bytes()));
            }
            literals += 1;
            if announced.sync {
                self.write_raw(b"+ Ready for literal data\r\n").await?;
            }
            let Some(bytes) = self.reader.read_exact(size).await? else {
                return Ok(Next::Eof);
            };
            if builder.push_literal(&bytes).is_err() {
                self.log(&tag, "", &shown, CommandClass::Unknown);
                return Ok(bad("Could not parse command"));
            }
            segment = match self.reader.read_line(MAX_LINE).await? {
                Line::Data(line) => line,
                Line::TooLong => {
                    self.log(&tag, "", &shown, CommandClass::Unknown);
                    return Ok(bad("Line too long"));
                }
                Line::Eof => return Ok(Next::Eof),
            };
        }
        let Ok(tokens) = builder.finish() else {
            self.log(&tag, "", &shown, CommandClass::Unknown);
            return Ok(bad("Could not parse command"));
        };
        let mut tokens = tokens.into_iter();
        let verb = match tokens.next() {
            Some(Token::Atom(word)) => word.to_ascii_uppercase(),
            _ => {
                self.log(&tag, "", &shown, CommandClass::Unknown);
                return Ok(bad("Could not parse command"));
            }
        };
        let mut args: Vec<Token> = tokens.collect();
        let verb = if verb == "UID" {
            match args.first() {
                Some(Token::Atom(sub)) => {
                    let joined = format!("UID {}", sub.to_ascii_uppercase());
                    args.remove(0);
                    joined
                }
                _ => verb,
            }
        } else {
            verb
        };
        let class = log::classify(&verb, &args);
        self.log(&tag, &verb, &shown, class);
        Ok(Next::Command(Command {
            tag,
            verb,
            args,
            raw: shown,
        }))
    }

    /// Applies the connection-level faults, then dispatches.
    async fn handle(&mut self, command: Command) -> io::Result<Flow> {
        self.commands_seen = self.commands_seen.saturating_add(1);
        let (drop_after, bye) = {
            let mut behavior = lock(&self.shared.behavior);
            (behavior.drop_after(), behavior.take_bye())
        };
        if drop_after.is_some_and(|n| self.commands_seen > n) {
            return Ok(Flow::Close);
        }
        if bye {
            self.send(b"* BYE Fake: server shutting down\r\n").await?;
            return Ok(Flow::Close);
        }
        self.dispatch(command).await
    }
}
