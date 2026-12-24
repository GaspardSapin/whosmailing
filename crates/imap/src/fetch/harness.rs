//! Support for the black-box tests (`tests/fetch/fetch_parse.rs`, `tests/fetch/fetch_hostile.rs`) and the benchmark
//! (`benches/fetch.rs`): runs the FETCH reader over an in-memory transcript delivered in chunks of any size.
//!
//! Reached as `whosmailing_imap::fetch_harness` (hidden from the documentation). It touches no socket and has no way
//! to send a command: it only reads bytes it is given, through the same `FetchReader` the session uses.

use std::io;
use std::ops::ControlFlow;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, ReadBuf};

use super::reader::{CommandTimeouts, FetchReader, MAX_COMMAND_BYTES};
use super::{
    FetchFlags, FetchSummary, IdRecord, InternalDate, LeafPart, Scratch, SearchSummary, Structure,
    UidRange, UidSet, UnreadableReason,
};
use crate::error::ImapError;
use crate::options::Limits;

/// What the in-memory peer does once its bytes are all delivered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// The connection closes (a read returns 0 bytes).
    Eof,
    /// The peer goes silent without closing.
    Stall,
}

/// An `AsyncRead` that delivers a byte string in chunks of the given sizes, repeated in a cycle.
#[derive(Debug)]
pub struct Chunks {
    data: Arc<[u8]>,
    pos: usize,
    sizes: Vec<usize>,
    next: usize,
    end: End,
}

impl Chunks {
    /// Delivers `data` in chunks of `sizes` (cycled; a size of 0 counts as 1; an empty list means one chunk).
    pub fn new(data: Vec<u8>, sizes: Vec<usize>, end: End) -> Chunks {
        Chunks::shared(Arc::from(data), sizes, end)
    }

    /// [`Chunks::new`] over data that several readers share.
    pub fn shared(data: Arc<[u8]>, sizes: Vec<usize>, end: End) -> Chunks {
        Chunks {
            data,
            pos: 0,
            sizes,
            next: 0,
            end,
        }
    }
}

impl AsyncRead for Chunks {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = &mut *self;
        let left = this.data.get(this.pos..).unwrap_or_default();
        if left.is_empty() {
            return match this.end {
                End::Eof => Poll::Ready(Ok(())),
                End::Stall => Poll::Pending,
            };
        }
        let size = match this.sizes.len() {
            0 => usize::MAX,
            n => this.sizes.get(this.next % n).copied().unwrap_or(1).max(1),
        };
        this.next = this.next.wrapping_add(1);
        let n = size.min(left.len()).min(buf.remaining());
        buf.put_slice(left.get(..n).unwrap_or_default());
        this.pos += n;
        Poll::Ready(Ok(()))
    }
}

/// One accepted response, copied out of the reader's buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedMessage {
    /// The UID.
    pub uid: u32,
    /// `RFC822.SIZE`.
    pub size: u32,
    /// `INTERNALDATE`.
    pub internal_date: Option<InternalDate>,
    /// The system flags.
    pub flags: FetchFlags,
    /// `X-GM-MSGID`.
    pub gm_msgid: Option<u64>,
    /// `X-GM-THRID`.
    pub gm_thrid: Option<u64>,
    /// The decoded labels.
    pub labels: Vec<String>,
    /// The header literal.
    pub header: Vec<u8>,
}

/// A transcript to feed to the reader, with the bounds and budgets it runs under.
#[derive(Clone, Debug)]
pub struct Scenario {
    /// The bytes the peer sends.
    pub data: Arc<[u8]>,
    /// Chunk sizes, cycled.
    pub chunk_sizes: Vec<usize>,
    /// What happens after the last byte.
    pub end: End,
    /// Line, literal and response bounds.
    pub limits: Limits,
    /// Longest silence between two reads.
    pub idle: Duration,
    /// Longest time for the whole command.
    pub total: Duration,
    /// Most bytes the command may read.
    pub max_command_bytes: u64,
    /// Stop (`ControlFlow::Break`) after this many accepted messages.
    pub stop_after: Option<usize>,
}

impl Scenario {
    /// Defaults: 4 KiB chunks, end of file after the data, default limits, 5 s idle, 30 s total.
    pub fn new(data: Vec<u8>) -> Scenario {
        Scenario::shared(Arc::from(data))
    }

    /// [`Scenario::new`] over shared data.
    pub fn shared(data: Arc<[u8]>) -> Scenario {
        Scenario {
            data,
            chunk_sizes: vec![4096],
            end: End::Eof,
            limits: Limits::default(),
            idle: Duration::from_secs(5),
            total: Duration::from_secs(30),
            max_command_bytes: MAX_COMMAND_BYTES,
            stop_after: None,
        }
    }

    pub(crate) fn reader(&self) -> FetchReader<Chunks> {
        let source = Chunks::shared(Arc::clone(&self.data), self.chunk_sizes.clone(), self.end);
        FetchReader::new(source, &self.limits).with_max_command_bytes(self.max_command_bytes)
    }

    pub(crate) fn timeouts(&self) -> CommandTimeouts {
        CommandTimeouts {
            idle: self.idle,
            total: self.total,
        }
    }
}

/// What a run delivered and how it ended.
#[derive(Debug)]
pub struct Transcript {
    /// Every message handed to the callback, in order (also when the command then failed).
    pub messages: Vec<OwnedMessage>,
    /// The counts after a tagged `OK`, or the error.
    pub result: Result<FetchSummary, ImapError>,
    /// Labels dropped in accepted responses.
    pub dropped_labels: u32,
    /// Whether the callback stopped the command.
    pub stopped_early: bool,
    /// The largest the reader's buffer ever was, in bytes.
    pub peak_buffer: usize,
}

/// Runs one `UID FETCH` transcript on a fresh single-threaded runtime.
///
/// Input: the command tag the transcript answers, the requested range and the scenario. Output: the messages
/// delivered and the result (nothing here panics: a runtime that cannot start is a `Protocol` error).
pub fn run(tag: &str, range: UidRange, scenario: &Scenario) -> Transcript {
    let mut messages = Vec::new();
    let mut reader = scenario.reader();
    let timeouts = scenario.timeouts();
    let stop_after = scenario.stop_after;
    let fetched = block_on(reader.fetch(tag, range, timeouts, |m| {
        messages.push(OwnedMessage {
            uid: m.uid,
            size: m.size,
            internal_date: m.internal_date,
            flags: m.flags,
            gm_msgid: m.gm_msgid,
            gm_thrid: m.gm_thrid,
            labels: m.labels.iter().map(|l| l.to_string()).collect(),
            header: m.header.to_vec(),
        });
        if stop_after.is_some_and(|n| messages.len() >= n) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    }));
    let peak_buffer = reader.peak_buffer();
    match fetched {
        Ok(outcome) => Transcript {
            messages,
            result: Ok(outcome.summary),
            dropped_labels: outcome.summary.dropped_labels,
            stopped_early: outcome.stopped_early,
            peak_buffer,
        },
        Err(error) => Transcript {
            messages,
            result: Err(error),
            dropped_labels: 0,
            stopped_early: false,
            peak_buffer,
        },
    }
}

/// Like [`run`] but keeps nothing: the benchmark of the parser. Returns the counts and a checksum of the UIDs
/// and header lengths (so the work cannot be optimized away).
pub fn run_count(
    tag: &str,
    range: UidRange,
    scenario: &Scenario,
) -> Result<(FetchSummary, u64), ImapError> {
    let mut reader = scenario.reader();
    let mut checksum = 0_u64;
    let outcome = block_on(reader.fetch(tag, range, scenario.timeouts(), |m| {
        checksum = checksum
            .wrapping_add(u64::from(m.uid))
            .wrapping_add(m.header.len() as u64)
            .wrapping_add(m.labels.len() as u64);
        ControlFlow::Continue(())
    }))?;
    Ok((outcome.summary, checksum))
}

/// One accepted changes response, copied out of the reader's buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedChange {
    /// The UID.
    pub uid: u32,
    /// The system flags; `None` when the response had no `FLAGS` item.
    pub flags: Option<FetchFlags>,
    /// The decoded labels; `None` when the response had no `X-GM-LABELS` item.
    pub labels: Option<Vec<String>>,
    /// `MODSEQ (n)`.
    pub modseq: Option<u64>,
}

/// What a changes run delivered and how it ended.
#[derive(Debug)]
pub struct ChangesTranscript {
    /// Every change handed to the callback, in arrival order (also when the command then failed).
    pub changes: Vec<OwnedChange>,
    /// The counts after a tagged `OK`, or the error.
    pub result: Result<FetchSummary, ImapError>,
    /// Whether the callback stopped the command.
    pub stopped_early: bool,
    /// The largest the reader's buffer ever was, in bytes.
    pub peak_buffer: usize,
}

/// Runs one changes transcript (the answer of a `CHANGEDSINCE` read) on a fresh single-threaded runtime.
///
/// Input: the command tag the transcript answers, the requested range and the scenario. Output: the changes
/// delivered and the result.
pub fn run_changes(tag: &str, range: UidRange, scenario: &Scenario) -> ChangesTranscript {
    let mut changes = Vec::new();
    let mut reader = scenario.reader();
    let stop_after = scenario.stop_after;
    let fetched = block_on(reader.changes(tag, range, scenario.timeouts(), |m| {
        changes.push(OwnedChange {
            uid: m.uid,
            flags: m.flags,
            labels: m.labels.map(|l| l.iter().map(|x| x.to_string()).collect()),
            modseq: m.modseq,
        });
        if stop_after.is_some_and(|n| changes.len() >= n) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    }));
    let peak_buffer = reader.peak_buffer();
    match fetched {
        Ok(outcome) => ChangesTranscript {
            changes,
            result: Ok(outcome.summary),
            stopped_early: outcome.stopped_early,
            peak_buffer,
        },
        Err(error) => ChangesTranscript {
            changes,
            result: Err(error),
            stopped_early: false,
            peak_buffer,
        },
    }
}

/// Like [`run_changes`] but keeps nothing: the benchmark of the changes parser. Returns the counts and a
/// checksum of the UIDs, flags and mod-sequences.
pub fn run_changes_count(
    tag: &str,
    range: UidRange,
    scenario: &Scenario,
) -> Result<(FetchSummary, u64), ImapError> {
    let mut reader = scenario.reader();
    let mut checksum = 0_u64;
    let outcome = block_on(reader.changes(tag, range, scenario.timeouts(), |m| {
        checksum = checksum
            .wrapping_add(u64::from(m.uid))
            .wrapping_add(m.modseq.unwrap_or(0))
            .wrapping_add(m.labels.map_or(0, |l| l.len() as u64))
            .wrapping_add(m.flags.map_or(0, |f| u64::from(f.bits())));
        ControlFlow::Continue(())
    }))?;
    Ok((outcome.summary, checksum))
}

/// What an ids run delivered and how it ended.
#[derive(Debug)]
pub struct IdsTranscript {
    /// Every record handed to the callback, in arrival order (also when the command then failed).
    pub records: Vec<IdRecord>,
    /// The counts after a tagged `OK`, or the error.
    pub result: Result<FetchSummary, ImapError>,
    /// Whether the callback stopped the command.
    pub stopped_early: bool,
    /// The largest the reader's buffer ever was, in bytes.
    pub peak_buffer: usize,
}

/// Runs one ids transcript (the answer of `UID FETCH <set> (UID X-GM-MSGID FLAGS)`) on a fresh single-threaded
/// runtime.
///
/// Input: the command tag the transcript answers, the requested set and the scenario. Output: the records
/// delivered and the result.
pub fn run_ids(tag: &str, set: &UidSet, scenario: &Scenario) -> IdsTranscript {
    let mut records = Vec::new();
    let mut reader = scenario.reader();
    let stop_after = scenario.stop_after;
    let fetched = block_on(reader.ids(tag, set, scenario.timeouts(), |record| {
        records.push(record);
        if stop_after.is_some_and(|n| records.len() >= n) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    }));
    let peak_buffer = reader.peak_buffer();
    match fetched {
        Ok(outcome) => IdsTranscript {
            records,
            result: Ok(outcome.summary),
            stopped_early: outcome.stopped_early,
            peak_buffer,
        },
        Err(error) => IdsTranscript {
            records,
            result: Err(error),
            stopped_early: false,
            peak_buffer,
        },
    }
}

/// Like [`run_ids`] but keeps nothing: the benchmark of the ids parser. Returns the counts and a checksum of the
/// UIDs, message ids and flags.
pub fn run_ids_count(
    tag: &str,
    set: &UidSet,
    scenario: &Scenario,
) -> Result<(FetchSummary, u64), ImapError> {
    let mut reader = scenario.reader();
    let mut checksum = 0_u64;
    let outcome = block_on(reader.ids(tag, set, scenario.timeouts(), |r| {
        checksum = checksum
            .wrapping_add(u64::from(r.uid))
            .wrapping_add(r.gm_msgid)
            .wrapping_add(u64::from(r.flagged))
            .wrapping_add(u64::from(r.seen));
        ControlFlow::Continue(())
    }))?;
    Ok((outcome.summary, checksum))
}

/// The structure of one accepted response, copied out of the reader's scratch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnedStructure {
    /// The leaf parts in document order.
    Parsed(Vec<LeafPart>),
    /// The structure could not be read.
    Unreadable(UnreadableReason),
}

/// One accepted structure response, copied out of the reader's buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedStructured {
    /// The UID.
    pub uid: u32,
    /// The structure.
    pub structure: OwnedStructure,
}

/// What a structure run delivered and how it ended.
#[derive(Debug)]
pub struct StructureTranscript {
    /// Every message handed to the callback, in order (also when the command then failed).
    pub messages: Vec<OwnedStructured>,
    /// The counts after a tagged `OK`, or the error.
    pub result: Result<FetchSummary, ImapError>,
    /// Whether the callback stopped the command.
    pub stopped_early: bool,
    /// The largest the reader's buffer ever was, in bytes.
    pub peak_buffer: usize,
    /// The leaf capacity of the scratch after the run (it is reserved once and must never grow).
    pub scratch_capacity: usize,
}

/// Runs one structure transcript (the answer of a `UID FETCH ... (UID <structure>)`) on a fresh
/// single-threaded runtime.
///
/// Input: the command tag the transcript answers, the requested range and the scenario. Output: the messages
/// delivered and the result.
pub fn run_structure(tag: &str, range: UidRange, scenario: &Scenario) -> StructureTranscript {
    let mut messages = Vec::new();
    let mut reader = scenario.reader();
    let mut scratch = Scratch::new();
    let stop_after = scenario.stop_after;
    let fetched = block_on(
        reader.structure(tag, range, scenario.timeouts(), &mut scratch, |m| {
            messages.push(OwnedStructured {
                uid: m.uid,
                structure: match m.structure {
                    Structure::Parsed(parts) => OwnedStructure::Parsed(parts.to_vec()),
                    Structure::Unreadable(reason) => OwnedStructure::Unreadable(reason),
                },
            });
            if stop_after.is_some_and(|n| messages.len() >= n) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        }),
    );
    let peak_buffer = reader.peak_buffer();
    let scratch_capacity = scratch.capacity();
    match fetched {
        Ok(outcome) => StructureTranscript {
            messages,
            result: Ok(outcome.summary),
            stopped_early: outcome.stopped_early,
            peak_buffer,
            scratch_capacity,
        },
        Err(error) => StructureTranscript {
            messages,
            result: Err(error),
            stopped_early: false,
            peak_buffer,
            scratch_capacity,
        },
    }
}

/// Like [`run_structure`] but keeps nothing: the benchmark of the structure parser. Returns the counts, a
/// checksum of the UIDs and leaves (so the work cannot be optimized away), and the scratch capacity.
pub fn run_structure_count(
    tag: &str,
    range: UidRange,
    scenario: &Scenario,
) -> Result<(FetchSummary, u64, usize), ImapError> {
    let mut reader = scenario.reader();
    let mut scratch = Scratch::new();
    let mut checksum = 0_u64;
    let outcome = block_on(
        reader.structure(tag, range, scenario.timeouts(), &mut scratch, |m| {
            checksum = checksum.wrapping_add(u64::from(m.uid));
            match m.structure {
                Structure::Parsed(parts) => {
                    for part in parts {
                        checksum = checksum
                            .wrapping_add(u64::from(part.octets))
                            .wrapping_add(part.media.len() as u64)
                            .wrapping_add(u64::from(part.has_filename));
                    }
                }
                Structure::Unreadable(_) => checksum = checksum.wrapping_add(1),
            }
            ControlFlow::Continue(())
        }),
    )?;
    Ok((outcome.summary, checksum, scratch.capacity()))
}

/// What a search run produced and how it ended.
#[derive(Debug)]
pub struct SearchTranscript {
    /// The vector the reader filled (unspecified after an error).
    pub uids: Vec<u32>,
    /// The counts after a tagged `OK`, or the error.
    pub result: Result<SearchSummary, ImapError>,
    /// The largest the reader's buffer ever was, in bytes.
    pub peak_buffer: usize,
}

/// Runs one search transcript (the answer of a windowed `UID SEARCH`) on a fresh single-threaded runtime.
///
/// Input: the command tag the transcript answers, the requested window and the scenario. Output: the UIDs and
/// the result.
pub fn run_search(tag: &str, range: UidRange, scenario: &Scenario) -> SearchTranscript {
    let mut uids = Vec::new();
    let mut reader = scenario.reader();
    let result = block_on(reader.search(tag, range, scenario.timeouts(), &mut uids));
    SearchTranscript {
        uids,
        result,
        peak_buffer: reader.peak_buffer(),
    }
}

/// Like [`run_search`] but reuses the caller's vector: the benchmark of the search parser.
pub fn run_search_into(
    tag: &str,
    range: UidRange,
    scenario: &Scenario,
    out: &mut Vec<u32>,
) -> Result<SearchSummary, ImapError> {
    let mut reader = scenario.reader();
    block_on(reader.search(tag, range, scenario.timeouts(), out))
}

/// Reads responses until the tagged completion of `tag`, discarding the rest (the resynchronization `NOOP`
/// and `LOGOUT` of the session).
pub fn run_await_completion(
    tag: &str,
    tolerate_bye: bool,
    scenario: &Scenario,
) -> Result<(), ImapError> {
    let mut reader = scenario.reader();
    block_on(reader.await_completion(tag, tolerate_bye, scenario.timeouts()))
}

/// Runs `future` to completion on a fresh current-thread runtime with timers.
fn block_on<T>(future: impl Future<Output = Result<T, ImapError>>) -> Result<T, ImapError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .map_err(|_| ImapError::Protocol("the test runtime did not start"))?;
    runtime.block_on(future)
}
