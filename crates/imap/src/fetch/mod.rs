//! The streaming `UID FETCH` path of the scan (spec `docs/specs/04-scan.md` section 5).
//!
//! The public types of `ReadOnlySession::uid_fetch_headers` (spec section 5.2). The method itself is in
//! `session.rs`, the one file that writes to the stream: this folder only reads (the source scan checks it).
//! The reader is `reader.rs`, the response parser `parse.rs` with `cursor.rs`, `datetime.rs` and `labels.rs`.
//!
//! Every field of a response is hostile and bounded (invariant I11); nothing from the peer reaches an error.

mod changes;
mod cursor;
mod datetime;
pub(crate) mod harness;
mod ids;
mod labels;
mod mime_words;
mod parse;
mod reader;
mod search;
mod structure;
mod uidset;

pub(crate) use parse::Tagged;
pub(crate) use reader::{
    COMMAND_TOTAL_TIMEOUT, CommandTimeouts, FETCH_REFUSED, FetchOutcome, FetchReader,
};
pub(crate) use search::{SEARCH_REFUSED, SEARCH_WINDOW};
pub(crate) use structure::Scratch;
pub use uidset::{MAX_SET_BYTES, MAX_SET_UIDS, UidSet, UidSetError};

use std::borrow::Cow;

/// The widest UID range one `UID FETCH` may ask for (defence in depth: the engine's windows are at most 10,000).
pub const MAX_UID_RANGE_WIDTH: u32 = 100_000;

/// UIDs per `UID FETCH ... (CHANGEDSINCE n)` window of a sync (spec 05 D12): the widest `UidRange`.
pub const CHANGES_WINDOW_UIDS: u32 = MAX_UID_RANGE_WIDTH;

/// UIDs per `UID SEARCH UID lo:hi` window of a sync (spec 05 D12): 20,000 x 11 bytes stays under the 256 KiB
/// line cap.
pub const SEARCH_WINDOW_UIDS: u32 = 20_000;

/// An inclusive UID range `lo..=hi`: `1 <= lo <= hi`, at most [`MAX_UID_RANGE_WIDTH`] UIDs wide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UidRange {
    lo: u32,
    hi: u32,
}

impl UidRange {
    /// Builds a range. Input: the first and last UID. Output: `None` when `lo` is 0, `lo > hi` or the range is
    /// wider than [`MAX_UID_RANGE_WIDTH`]. No error: a bad range is a bug of the caller.
    pub fn new(lo: u32, hi: u32) -> Option<UidRange> {
        let width = hi.checked_sub(lo)?.checked_add(1)?;
        if lo == 0 || width > MAX_UID_RANGE_WIDTH {
            return None;
        }
        Some(UidRange { lo, hi })
    }

    /// The first UID of the range.
    pub fn lo(self) -> u32 {
        self.lo
    }

    /// The last UID of the range (inclusive).
    pub fn hi(self) -> u32 {
        self.hi
    }
}

/// The system flags of one message, as a bit set (keywords are ignored).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FetchFlags {
    bits: u8,
}

impl FetchFlags {
    /// `\Seen`.
    pub const SEEN: FetchFlags = FetchFlags { bits: 1 };
    /// `\Answered`.
    pub const ANSWERED: FetchFlags = FetchFlags { bits: 1 << 1 };
    /// `\Flagged`.
    pub const FLAGGED: FetchFlags = FetchFlags { bits: 1 << 2 };
    /// `\Draft`.
    pub const DRAFT: FetchFlags = FetchFlags { bits: 1 << 3 };
    /// `\Deleted`.
    pub const DELETED: FetchFlags = FetchFlags { bits: 1 << 4 };

    /// No flag.
    pub const fn empty() -> FetchFlags {
        FetchFlags { bits: 0 }
    }

    /// The raw bit set (only the five constants above are ever set).
    pub const fn bits(self) -> u8 {
        self.bits
    }

    /// `true` when every flag of `other` is set in `self`.
    pub const fn contains(self, other: FetchFlags) -> bool {
        self.bits & other.bits == other.bits
    }

    /// The union of two sets.
    pub const fn union(self, other: FetchFlags) -> FetchFlags {
        FetchFlags {
            bits: self.bits | other.bits,
        }
    }
}

/// An `INTERNALDATE`, validated by position (year 1970..=2149, hour < 24, minute and second < 60, zone within
/// 14 hours of UTC). The engine converts it to a UTC day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InternalDate {
    /// Year, 1970..=2149.
    pub year: u16,
    /// Month, 1..=12.
    pub month: u8,
    /// Day of the month, 1..=31.
    pub day: u8,
    /// Hour, 0..=23.
    pub hour: u8,
    /// Minute, 0..=59.
    pub minute: u8,
    /// Second, 0..=59.
    pub second: u8,
    /// Offset from UTC in minutes, within `-840..=840`.
    pub zone_minutes: i16,
}

/// One accepted `FETCH` response, borrowed from the reader's buffer: valid during the callback only.
#[derive(Clone, Copy, Debug)]
pub struct FetchedMessage<'a> {
    /// The UID: inside the requested range, strictly increasing within one command.
    pub uid: u32,
    /// `RFC822.SIZE`, saturated at `u32::MAX`.
    pub size: u32,
    /// `INTERNALDATE`, `None` when absent or invalid.
    pub internal_date: Option<InternalDate>,
    /// The system flags.
    pub flags: FetchFlags,
    /// `X-GM-MSGID`, `None` when absent or invalid.
    pub gm_msgid: Option<u64>,
    /// `X-GM-THRID`, `None` when absent or invalid.
    pub gm_thrid: Option<u64>,
    /// `X-GM-LABELS`, decoded (modified UTF-7): at most 64, each at most 256 bytes raw.
    pub labels: &'a [Cow<'a, str>],
    /// The literal of `BODY[HEADER.FIELDS (FROM TO DATE)]`, at most 1 MiB; empty when the server sent `NIL`.
    pub header: &'a [u8],
}

/// One accepted response of a `UID FETCH ... (CHANGEDSINCE n)` (spec 05 section 6.2), borrowed from the reader's
/// buffer: valid during the callback only. Unlike [`FetchedMessage`] it is unordered, may repeat a UID, and
/// carries only what changed: flags, labels and the mod-sequence.
#[derive(Clone, Copy, Debug)]
pub struct ChangedMessage<'a> {
    /// The UID: inside the requested range.
    pub uid: u32,
    /// The system flags; `None` when the response had no `FLAGS` item.
    pub flags: Option<FetchFlags>,
    /// `X-GM-LABELS`, decoded, same bounds as [`FetchedMessage::labels`]; `None` when the response had no such item.
    pub labels: Option<&'a [Cow<'a, str>]>,
    /// `MODSEQ (n)`, `n <= 2^53 - 1` (a larger value makes the response malformed).
    pub modseq: Option<u64>,
}

/// What a finished `UID SEARCH UID lo:hi` returns, only after the tagged `OK` (spec 05 section 6.2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchSummary {
    /// UIDs appended to the caller's vector.
    pub uids: u32,
    /// `* SEARCH` lines read (at most 4).
    pub lines: u8,
    /// Plaintext bytes read for this command.
    pub bytes: u64,
}

/// The widest `BODYSTRUCTURE` value one response may hold, bytes outside literals (spec 06 invariant I26).
pub const MAX_STRUCTURE_BYTES: usize = 128 * 1024;

/// The deepest nesting (multipart and message levels) the structure walk enters (spec 06 invariant I26).
pub const MAX_STRUCTURE_DEPTH: u8 = 16;

/// The most nodes (multiparts and leaves) one structure may hold (spec 06 invariant I26).
pub const MAX_STRUCTURE_PARTS: usize = 1_024;

/// UIDs per `UID FETCH ... (UID BODYSTRUCTURE)` window of the attachments pass (spec 06 section 6.2).
pub const STRUCTURE_WINDOW_UIDS: u32 = 20_000;

/// The [`LeafPart::owner`] of a part that is not inside a `message/rfc822`.
pub const NO_OWNER: u16 = u16::MAX;

/// A short ASCII string stored inline: a length and a fixed buffer, no allocation (spec 06 section 6.2).
///
/// Only ASCII is ever stored, so [`InlineStr::as_str`] cannot fail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InlineStr<const N: usize> {
    len: u8,
    buf: [u8; N],
}

impl<const N: usize> InlineStr<N> {
    /// The empty string.
    pub const fn new() -> Self {
        InlineStr {
            len: 0,
            buf: [0; N],
        }
    }

    /// Copies `s`. Input: any text. Output: `None` when `s` is longer than `N` (or than 255 bytes) or holds a
    /// non-ASCII byte.
    pub fn from_ascii(s: &str) -> Option<Self> {
        if !s.is_ascii() || s.len() > N {
            return None;
        }
        let len = u8::try_from(s.len()).ok()?;
        let mut buf = [0; N];
        buf.get_mut(..s.len())?.copy_from_slice(s.as_bytes());
        Some(InlineStr { len, buf })
    }

    /// Concatenates `parts` in ASCII lower case. Input: byte strings. Output: `None` when the total is longer
    /// than `N` or any byte is not ASCII.
    pub(crate) fn from_lower_parts(parts: &[&[u8]]) -> Option<Self> {
        let mut out = Self::new();
        let mut len = 0_usize;
        for part in parts {
            if !part.is_ascii() {
                return None;
            }
            for &b in *part {
                *out.buf.get_mut(len)? = b.to_ascii_lowercase();
                len += 1;
            }
        }
        out.len = u8::try_from(len).ok()?;
        Some(out)
    }

    /// The stored text (empty when the buffer were ever inconsistent: it cannot be).
    pub fn as_str(&self) -> &str {
        self.buf
            .get(..usize::from(self.len))
            .and_then(|b| std::str::from_utf8(b).ok())
            .unwrap_or("")
    }

    /// Length in bytes.
    pub const fn len(&self) -> usize {
        self.len as usize
    }

    /// `true` when the string is empty.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl<const N: usize> Default for InlineStr<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// The `Content-Disposition` type of a leaf part (spec 06 section 6.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disposition {
    /// No disposition (`NIL` or absent).
    None,
    /// `inline`.
    Inline,
    /// `attachment`.
    Attachment,
    /// Any other disposition type.
    Other,
}

/// The `Content-Transfer-Encoding` of a leaf part (spec 06 section 6.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferEncoding {
    /// `7BIT`.
    SevenBit,
    /// `8BIT`.
    EightBit,
    /// `BINARY`.
    Binary,
    /// `BASE64`.
    Base64,
    /// `QUOTED-PRINTABLE`.
    QuotedPrintable,
    /// `X-UUENCODE` and its spellings.
    Uuencode,
    /// Anything else, or absent.
    Unknown,
}

/// Why one message's structure could not be read (spec 06 section 6.2). The message is delivered as
/// [`Structure::Unreadable`]; the connection stays in sync.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnreadableReason {
    /// The text does not follow the grammar.
    Grammar,
    /// Nesting beyond [`MAX_STRUCTURE_DEPTH`].
    TooDeep,
    /// More than [`MAX_STRUCTURE_PARTS`] nodes.
    TooManyParts,
    /// A value or the whole structure over its length cap.
    TooLong,
    /// The structure is `NIL`.
    Nil,
}

/// One leaf part of a message structure with the facts the policy needs; no text from the peer beyond a media
/// type and an extension, both ASCII and bounded (spec 06 section 6.2, invariant I28).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LeafPart {
    /// `type/subtype`, ASCII lower case (type at most 32, subtype at most 63, else `Unreadable(TooLong)`).
    pub media: InlineStr<96>,
    /// The disposition type.
    pub disposition: Disposition,
    /// Lower-case ASCII alphanumeric extension of the file name; empty if none, too long or not ASCII.
    pub ext: InlineStr<8>,
    /// A non-empty `filename`/`filename*` (disposition) or `name`/`name*` (content type) parameter exists.
    pub has_filename: bool,
    /// The body-fld-id is not `NIL`.
    pub has_content_id: bool,
    /// The nearest multipart ancestor, inside the same message, is `multipart/related`.
    pub in_related: bool,
    /// The transfer encoding.
    pub encoding: TransferEncoding,
    /// body-fld-octets, saturated at `u32::MAX`.
    pub octets: u32,
    /// Index, in the delivered slice, of the enclosing `message/rfc822` leaf; [`NO_OWNER`] at top level.
    pub owner: u16,
}

/// The structure of one message: its leaf parts, or why they could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Structure<'a> {
    /// The leaf parts in document order, borrowed from the reader's scratch (valid during the callback only).
    Parsed(&'a [LeafPart]),
    /// The structure could not be read.
    Unreadable(UnreadableReason),
}

/// One accepted response of a `UID FETCH ... (UID BODYSTRUCTURE)` (spec 06 section 6.2): valid during the
/// callback only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StructuredMessage<'a> {
    /// The UID: inside the requested range, strictly increasing within one command.
    pub uid: u32,
    /// The structure.
    pub structure: Structure<'a>,
}

/// One response of the verification fetch `UID FETCH <set> (UID X-GM-MSGID FLAGS)` (spec 07 section 6.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IdRecord {
    /// The message UID, inside the requested set.
    pub uid: u32,
    /// `X-GM-MSGID` (1 to 20 digits).
    pub gm_msgid: u64,
    /// `\Flagged` is among the flags.
    pub flagged: bool,
    /// `\Seen` is among the flags.
    pub seen: bool,
    /// `\Draft` is among the flags (spec 07 section 6.3, S7-8): the verification protects a message that became a
    /// draft after the plan was made. A server that never sends the atom reads as `false`.
    pub draft: bool,
}

/// What a finished `UID FETCH` returns, only after the tagged `OK`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FetchSummary {
    /// Responses handed to the callback.
    pub accepted: u32,
    /// Responses dropped (no UID, UID out of range or not increasing, repeated item, unparsable size, ...).
    pub skipped: u32,
    /// Plaintext bytes read for this command.
    pub bytes: u64,
    /// Labels dropped in accepted responses (invalid modified UTF-7, an invisible character, over 256 raw bytes,
    /// or past the 64th): the engine adds them to its `droppedLabels` counter.
    pub dropped_labels: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uid_range_bounds() {
        assert!(UidRange::new(1, 1).is_some());
        assert!(UidRange::new(0, 5).is_none());
        assert!(UidRange::new(5, 4).is_none());
        assert!(UidRange::new(1, MAX_UID_RANGE_WIDTH).is_some());
        assert!(UidRange::new(1, MAX_UID_RANGE_WIDTH + 1).is_none());
        assert!(UidRange::new(u32::MAX - 1, u32::MAX).is_some());
        let r = UidRange::new(7, 9).expect("range");
        assert_eq!((r.lo(), r.hi()), (7, 9));
    }

    #[test]
    fn flags_are_a_bit_set() {
        let f = FetchFlags::SEEN.union(FetchFlags::DRAFT);
        assert!(f.contains(FetchFlags::SEEN));
        assert!(f.contains(FetchFlags::DRAFT));
        assert!(!f.contains(FetchFlags::FLAGGED));
        assert_eq!(FetchFlags::empty().bits(), 0);
    }
}
