//! The structure reader of the attachments pass: the items loop of a `UID FETCH ... (UID BODYSTRUCTURE)`
//! response and the bounded walk over the structure (spec `docs/specs/06-attachments.md` sections 6.3 and 6.4).
//!
//! This file and `command.rs` are the only non-test files of the crate that may spell the structure item
//! (`check-net` check 4). The one command it serves is produced by `command.rs`; nothing in this file names a
//! command.
//!
//! Every byte of a structure is hostile (invariant I26). The walk is one forward pass over the one contiguous
//! response the framer cut, with `O(depth)` stack (at most 16 frames) and no allocation per part: it fills a
//! reusable [`Scratch`] whose vectors are reserved once at their caps (1,024 leaves). The bounds:
//!
//! * bytes of the structure outside literals: 128 KiB (`TooLong`); a literal is a slice of the buffer, never
//!   copied past the 1 KiB examined for a file name;
//! * nesting: 16 levels of multipart and `message/rfc822` (`TooDeep`); nodes: 1,024 (`TooManyParts`);
//! * parameters: 32 pairs per list, the rest consumed and ignored; extension data: 32 items;
//! * interpreted strings: type 32, subtype 63, parameter name 32, parameter value 1,024 (longer: the name is
//!   present with an empty extension), disposition 16, encoding 24; a longer media type is `TooLong`;
//! * numbers: at most 20 digits (`Grammar` over that), octets saturate at `u32::MAX`;
//! * the envelope of a `message/rfc822`: skipped as one value within 16 KiB;
//! * response items: at most 8, `UID` and the structure exactly once; any other item (the mod-sequence that
//!   CONDSTORE adds) is skipped as one value within the cursor's budget.
//!
//! A structure that breaks a bound or the grammar after the `UID` is known is delivered as
//! `Structure::Unreadable`, never an error: the connection stays in sync. A response whose items are broken, or
//! whose structure fails before its `UID` was read, is counted as skipped (a `UID` found by guessing inside
//! attacker-controlled text would let a message mark another one).

use std::ops::ControlFlow;

use tokio::io::AsyncRead;
use tokio::time::Instant;

use super::cursor::{Cursor, Malformed};
use super::mime_words::{NAME_BUFFER_BYTES, NameAsm, NameFacts, Value};
use super::parse::{self, Frame};
use super::reader::{CommandTimeouts, FETCH_REFUSED, FetchOutcome, FetchReader, Step, completion};
use super::{
    Disposition, InlineStr, LeafPart, MAX_STRUCTURE_BYTES, MAX_STRUCTURE_DEPTH,
    MAX_STRUCTURE_PARTS, NO_OWNER, Structure, StructuredMessage, TransferEncoding, UidRange,
    UnreadableReason,
};
use crate::error::ImapError;

/// Longest media type, subtype, parameter name, disposition and encoding that are interpreted.
const MAX_TYPE_BYTES: usize = 32;
const MAX_SUBTYPE_BYTES: usize = 63;
const MAX_PARAM_NAME_BYTES: usize = 32;
const MAX_DISPOSITION_BYTES: usize = 16;
const MAX_ENCODING_BYTES: usize = 24;
/// Parameter pairs read per list; the rest are consumed and ignored.
const MAX_PARAMS: usize = 32;
/// Extension items read per part; more is `TooLong`.
const MAX_EXTENSION_ITEMS: usize = 32;
/// Bytes the envelope of a `message/rfc822` may span outside literals.
const ENVELOPE_SKIP_BYTES: usize = 16 * 1024;
/// Items of one response.
const MAX_ITEMS: usize = 8;
/// The parent of a part that has no multipart ancestor inside its message.
const NO_PARENT: u16 = u16::MAX;

/// The reusable memory of the structure reader: the leaves of the message being read, the multipart each one
/// hangs under, and the buffer a file name is decoded into. Reserved once; it never grows (the node cap is
/// the capacity).
pub(crate) struct Scratch {
    parts: Vec<LeafPart>,
    parents: Vec<u16>,
    name: Box<[u8; NAME_BUFFER_BYTES]>,
}

impl Scratch {
    /// A scratch with room for [`MAX_STRUCTURE_PARTS`] leaves.
    pub(crate) fn new() -> Scratch {
        Scratch {
            parts: Vec::with_capacity(MAX_STRUCTURE_PARTS),
            parents: Vec::with_capacity(MAX_STRUCTURE_PARTS),
            name: Box::new([0; NAME_BUFFER_BYTES]),
        }
    }

    /// The leaf capacity (a test checks that it never grows).
    pub(crate) fn capacity(&self) -> usize {
        self.parts.capacity().max(self.parents.capacity())
    }
}

/// Why a walk stopped.
#[derive(Clone, Copy, Debug)]
struct Fail(UnreadableReason);

impl From<Malformed> for Fail {
    fn from(_: Malformed) -> Fail {
        Fail(UnreadableReason::Grammar)
    }
}

const GRAMMAR: Fail = Fail(UnreadableReason::Grammar);
const TOO_LONG: Fail = Fail(UnreadableReason::TooLong);

/// What an interpreted string was.
enum Text<'a> {
    Nil,
    Value(&'a [u8]),
    TooLong,
}

/// The cursor of a structure with its byte accounting.
struct Reader<'a> {
    c: Cursor<'a>,
    /// Offset where the structure value started.
    start: usize,
    /// Literal bytes inside the value so far (they do not count against [`MAX_STRUCTURE_BYTES`]).
    literal_bytes: usize,
}

impl<'a> Reader<'a> {
    /// Fails with `TooLong` once the structure spans more than 128 KiB outside literals.
    fn check_size(&self) -> Result<(), Fail> {
        let outside = self
            .c
            .pos()
            .saturating_sub(self.start)
            .saturating_sub(self.literal_bytes);
        if outside > MAX_STRUCTURE_BYTES {
            Err(TOO_LONG)
        } else {
            Ok(())
        }
    }

    /// Consumes `NIL` when the cursor is on it (it must end at a space or a closing parenthesis).
    fn eat_nil(&mut self) -> Result<bool, Fail> {
        if !self.c.eat_ignore_case(b"NIL") {
            return Ok(false);
        }
        match self.c.peek() {
            Some(b' ' | b')') => Ok(true),
            _ => Err(GRAMMAR),
        }
    }

    /// A quoted string (escapes not resolved), a literal, or `NIL` (`None`).
    fn string(&mut self) -> Result<Option<&'a [u8]>, Fail> {
        match self.c.peek() {
            Some(b'"') => {
                let (raw, _) = self.c.quoted()?;
                self.check_size()?;
                Ok(Some(raw))
            }
            Some(b'{') => {
                let bytes = self.c.literal()?;
                self.literal_bytes = self.literal_bytes.saturating_add(bytes.len());
                self.check_size()?;
                Ok(Some(bytes))
            }
            Some(b'N' | b'n') if self.eat_nil()? => Ok(None),
            _ => Err(GRAMMAR),
        }
    }

    /// A string that is interpreted: at most `max` bytes.
    fn text(&mut self, max: usize) -> Result<Text<'a>, Fail> {
        Ok(match self.string()? {
            None => Text::Nil,
            Some(bytes) if bytes.len() > max => Text::TooLong,
            Some(bytes) => Text::Value(bytes),
        })
    }

    /// Skips one value that is not interpreted.
    fn skip(&mut self) -> Result<(), Fail> {
        if self.c.peek() == Some(b'{') {
            self.string()?;
        } else {
            self.c.skip_value()?;
            self.check_size()?;
        }
        Ok(())
    }

    /// Skips the envelope of a `message/rfc822` within its own 16 KiB.
    fn skip_envelope(&mut self) -> Result<(), Fail> {
        let saved = self.c.skip_budget();
        self.c = self.c.clone().with_skip_budget(ENVELOPE_SKIP_BYTES);
        let skipped = self.c.skip_value();
        self.c = self.c.clone().with_skip_budget(saved);
        skipped?;
        self.check_size()
    }

    /// Reads a number token, saturated at `u32::MAX`.
    fn number(&mut self) -> Result<u32, Fail> {
        Ok(u32::try_from(self.c.number()?).unwrap_or(u32::MAX))
    }

    /// Skips the extension data of a multipart: everything up to and including the closing parenthesis.
    fn skip_to_close(&mut self) -> Result<(), Fail> {
        let mut items = 0_usize;
        loop {
            match self.c.peek() {
                Some(b')') => return self.c.expect(b')').map_err(Fail::from),
                Some(b' ') => {
                    self.c.expect(b' ')?;
                    items += 1;
                    if items > MAX_EXTENSION_ITEMS {
                        return Err(TOO_LONG);
                    }
                    self.skip()?;
                }
                _ => return Err(GRAMMAR),
            }
        }
    }
}

/// The walk: the reader, the scratch and the node count.
struct Walker<'a, 's> {
    r: Reader<'a>,
    parts: &'s mut Vec<LeafPart>,
    parents: &'s mut Vec<u16>,
    name_buf: &'s mut [u8],
    nodes: usize,
}

impl<'a> Walker<'a, '_> {
    /// One `body`: `(` then a multipart or a single part. `parent` is the multipart this body hangs under
    /// (inside the same message), `owner` the enclosing `message/rfc822` leaf.
    fn body(&mut self, depth: u8, parent: u16, owner: u16) -> Result<(), Fail> {
        if depth >= MAX_STRUCTURE_DEPTH {
            return Err(Fail(UnreadableReason::TooDeep));
        }
        self.nodes += 1;
        if self.nodes > MAX_STRUCTURE_PARTS {
            return Err(Fail(UnreadableReason::TooManyParts));
        }
        let id = u16::try_from(self.nodes).unwrap_or(NO_PARENT);
        self.r.check_size()?;
        self.r.c.expect(b'(')?;
        if self.r.c.peek() == Some(b'(') {
            self.multipart(depth, id, owner)
        } else {
            self.leaf(depth, parent, owner)
        }
    }

    /// `1*body SP subtype [extension data] )`.
    fn multipart(&mut self, depth: u8, id: u16, owner: u16) -> Result<(), Fail> {
        let first = self.parts.len();
        loop {
            self.body(depth + 1, id, owner)?;
            match self.r.c.peek() {
                Some(b'(') => {}
                Some(b' ') if self.r.c.rest().get(1) == Some(&b'(') => self.r.c.expect(b' ')?,
                _ => break,
            }
        }
        self.r.c.expect(b' ')?;
        let related = match self.r.text(MAX_SUBTYPE_BYTES)? {
            Text::Value(subtype) => subtype.eq_ignore_ascii_case(b"related"),
            Text::Nil => false,
            Text::TooLong => return Err(TOO_LONG),
        };
        if related {
            for (part, parent) in self.parts.iter_mut().zip(self.parents.iter()).skip(first) {
                if *parent == id {
                    part.in_related = true;
                }
            }
        }
        self.r.skip_to_close()
    }

    /// A single part, after its opening parenthesis.
    fn leaf(&mut self, depth: u8, parent: u16, owner: u16) -> Result<(), Fail> {
        let kind = self.media_part(MAX_TYPE_BYTES)?;
        let subtype = self.media_part(MAX_SUBTYPE_BYTES)?;
        let media = InlineStr::<96>::from_lower_parts(&[kind, b"/", subtype]).ok_or(GRAMMAR)?;
        let content_type_name = self.params(b"name")?;
        self.r.c.expect(b' ')?;
        let has_content_id = self.r.string()?.is_some();
        self.r.c.expect(b' ')?;
        self.r.string()?;
        self.r.c.expect(b' ')?;
        let encoding = match self.r.text(MAX_ENCODING_BYTES)? {
            Text::Value(word) => encoding_of(word),
            Text::Nil | Text::TooLong => TransferEncoding::Unknown,
        };
        self.r.c.expect(b' ')?;
        let octets = self.r.number()?;

        // The slot is taken now, so that the parts of an enclosed message come after their wrapper.
        let index = self.parts.len();
        self.parts.push(LeafPart {
            media,
            disposition: Disposition::None,
            ext: content_type_name.ext,
            has_filename: content_type_name.present,
            has_content_id,
            in_related: false,
            encoding,
            octets,
            owner,
        });
        self.parents.push(parent);

        if media.as_str() == "message/rfc822" {
            self.r.c.expect(b' ')?;
            self.r.skip_envelope()?;
            self.r.c.expect(b' ')?;
            let wrapper = u16::try_from(index).map_err(|_| Fail(UnreadableReason::TooManyParts))?;
            self.body(depth + 1, NO_PARENT, wrapper)?;
            self.r.c.expect(b' ')?;
            self.r.number()?;
        } else if kind.eq_ignore_ascii_case(b"text")
            && self.r.c.peek() == Some(b' ')
            && self.r.c.rest().get(1).is_some_and(u8::is_ascii_digit)
        {
            self.r.c.expect(b' ')?;
            self.r.number()?;
        }

        let mut disposition = Disposition::None;
        let mut disposition_name = NameFacts::default();
        let mut items = 0_usize;
        loop {
            match self.r.c.peek() {
                Some(b')') => {
                    self.r.c.expect(b')')?;
                    break;
                }
                Some(b' ') => {
                    self.r.c.expect(b' ')?;
                    if items >= MAX_EXTENSION_ITEMS {
                        return Err(TOO_LONG);
                    }
                    // md5, disposition, language, location, anything more.
                    if items == 1 {
                        (disposition, disposition_name) = self.disposition()?;
                    } else {
                        self.r.skip()?;
                    }
                    items += 1;
                }
                _ => return Err(GRAMMAR),
            }
        }
        if let Some(part) = self.parts.get_mut(index) {
            part.disposition = disposition;
            if disposition_name.present {
                part.has_filename = true;
                part.ext = disposition_name.ext;
            }
        }
        Ok(())
    }

    /// The type or the subtype of a media type (at most `max` bytes, printable ASCII, not empty) and the space
    /// that follows it.
    fn media_part(&mut self, max: usize) -> Result<&'a [u8], Fail> {
        let part = match self.r.text(max)? {
            Text::Value(bytes) if !bytes.is_empty() && bytes.iter().all(u8::is_ascii_graphic) => {
                bytes
            }
            Text::TooLong => return Err(TOO_LONG),
            _ => return Err(GRAMMAR),
        };
        self.r.c.expect(b' ')?;
        Ok(part)
    }

    /// A parameter list or `NIL`: the facts about the parameter `base` (`name` or `filename`).
    fn params(&mut self, base: &'static [u8]) -> Result<NameFacts, Fail> {
        if self.r.c.peek() != Some(b'(') {
            return if self.r.eat_nil()? {
                Ok(NameFacts::default())
            } else {
                Err(GRAMMAR)
            };
        }
        self.r.c.expect(b'(')?;
        if self.r.c.peek() == Some(b')') {
            self.r.c.expect(b')')?;
            return Ok(NameFacts::default());
        }
        let mut asm = NameAsm::new(base, &mut *self.name_buf);
        let mut pairs = 0_usize;
        loop {
            let name = self.r.text(MAX_PARAM_NAME_BYTES)?;
            self.r.c.expect(b' ')?;
            let value = self.r.string()?;
            pairs += 1;
            if let (Text::Value(name), true) = (name, pairs <= MAX_PARAMS) {
                let value = match value {
                    None => Value::Nil,
                    Some(bytes) if bytes.len() > NAME_BUFFER_BYTES => Value::Oversized,
                    Some(bytes) => Value::Text(bytes),
                };
                asm.feed(name, value);
            }
            match self.r.c.peek() {
                Some(b' ') => self.r.c.expect(b' ')?,
                Some(b')') => {
                    self.r.c.expect(b')')?;
                    break;
                }
                _ => return Err(GRAMMAR),
            }
        }
        Ok(asm.finish())
    }

    /// `NIL` or `(type [params])`.
    fn disposition(&mut self) -> Result<(Disposition, NameFacts), Fail> {
        match self.r.c.peek() {
            Some(b'(') => {
                self.r.c.expect(b'(')?;
                let kind = match self.r.text(MAX_DISPOSITION_BYTES)? {
                    Text::Value(word) if word.eq_ignore_ascii_case(b"attachment") => {
                        Disposition::Attachment
                    }
                    Text::Value(word) if word.eq_ignore_ascii_case(b"inline") => {
                        Disposition::Inline
                    }
                    _ => Disposition::Other,
                };
                let mut facts = NameFacts::default();
                if self.r.c.peek() == Some(b' ') {
                    self.r.c.expect(b' ')?;
                    facts = self.params(b"filename")?;
                    let mut extra = 0_usize;
                    while self.r.c.peek() == Some(b' ') {
                        self.r.c.expect(b' ')?;
                        extra += 1;
                        if extra > MAX_EXTENSION_ITEMS {
                            return Err(TOO_LONG);
                        }
                        self.r.skip()?;
                    }
                }
                self.r.c.expect(b')')?;
                Ok((kind, facts))
            }
            Some(b'N' | b'n') if self.r.eat_nil()? => Ok((Disposition::None, NameFacts::default())),
            _ => {
                self.r.skip()?;
                Ok((Disposition::None, NameFacts::default()))
            }
        }
    }
}

/// The transfer encoding named by `word`, ASCII case-insensitively.
fn encoding_of(word: &[u8]) -> TransferEncoding {
    let is = |name: &[u8]| word.eq_ignore_ascii_case(name);
    if is(b"7bit") {
        TransferEncoding::SevenBit
    } else if is(b"8bit") {
        TransferEncoding::EightBit
    } else if is(b"binary") {
        TransferEncoding::Binary
    } else if is(b"base64") {
        TransferEncoding::Base64
    } else if is(b"quoted-printable") {
        TransferEncoding::QuotedPrintable
    } else if is(b"x-uuencode") || is(b"uuencode") || is(b"x-uue") || is(b"uue") || is(b"x-uu") {
        TransferEncoding::Uuencode
    } else {
        TransferEncoding::Unknown
    }
}

/// Walks the structure value under `c` into `scratch`, leaving `c` after it on success.
///
/// Errors: the reason the structure is unreadable; `c` is then unspecified.
fn walk<'a>(c: &mut Cursor<'a>, scratch: &mut Scratch) -> Result<(), UnreadableReason> {
    let saved = c.skip_budget();
    let mut reader = Reader {
        start: c.pos(),
        c: c.clone().with_skip_budget(MAX_STRUCTURE_BYTES),
        literal_bytes: 0,
    };
    let result = (|| {
        if reader.eat_nil()? {
            return Err(Fail(UnreadableReason::Nil));
        }
        let mut walker = Walker {
            r: reader,
            parts: &mut scratch.parts,
            parents: &mut scratch.parents,
            name_buf: scratch.name.as_mut_slice(),
            nodes: 0,
        };
        walker.body(0, NO_PARENT, NO_OWNER)?;
        walker.r.check_size()?;
        Ok::<_, Fail>(walker.r.c)
    })();
    match result {
        Ok(after) => {
            *c = after.with_skip_budget(saved);
            Ok(())
        }
        Err(Fail(reason)) => Err(reason),
    }
}

/// One response, parsed: its `UID` and what the walk said (the leaves are in the scratch on success).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Parsed {
    /// The `UID`, at least 1.
    pub(crate) uid: u32,
    /// `Ok` when the scratch holds the leaves, else why the structure is unreadable.
    pub(crate) structure: Result<(), UnreadableReason>,
}

/// Bit set of the items already seen (a repeated item makes the response malformed).
#[derive(Clone, Copy, Debug, Default)]
struct Seen(u8);

impl Seen {
    const UID: u8 = 1;
    const STRUCTURE: u8 = 1 << 1;
    const FLAGS: u8 = 1 << 2;

    /// Marks `item`; fails when it was already marked.
    fn mark(&mut self, item: u8) -> Result<(), Malformed> {
        if self.0 & item != 0 {
            return Err(Malformed);
        }
        self.0 |= item;
        Ok(())
    }

    fn has(self, item: u8) -> bool {
        self.0 & item != 0
    }
}

/// Parses the items of one structure response.
///
/// Input: `body`, the response from the opening parenthesis to the final CRLF, and the scratch (cleared here).
/// Items may come in any order: `UID`, the structure, a tolerated `FLAGS`, anything else (a `MODSEQ (n)` after
/// the structure included) skipped as one value.
/// Output: the `UID` and the walk's verdict. Errors: [`Malformed`] when the items break the grammar, more than
/// 8, a recognized item repeated, no `UID`, no structure, anything after the closing parenthesis but CRLF, or
/// the structure unreadable before the `UID` was known.
pub(crate) fn parse_response(body: &[u8], scratch: &mut Scratch) -> Result<Parsed, Malformed> {
    scratch.parts.clear();
    scratch.parents.clear();
    let mut c = Cursor::new(body);
    c.expect(b'(')?;
    let mut seen = Seen::default();
    let mut uid: Option<u32> = None;
    let mut items = 0_usize;
    loop {
        items += 1;
        if items > MAX_ITEMS {
            return Err(Malformed);
        }
        let name = c.take_until(32, |b| {
            matches!(b, b' ' | b'(' | b')' | b'[' | b'<' | b'\r')
        })?;
        c.expect(b' ')?;
        let is = |expected: &[u8]| name.eq_ignore_ascii_case(expected);
        if is(b"UID") {
            seen.mark(Seen::UID)?;
            let n = u32::try_from(c.number()?).map_err(|_| Malformed)?;
            if n == 0 {
                return Err(Malformed);
            }
            uid = Some(n);
        } else if is(b"BODYSTRUCTURE") {
            seen.mark(Seen::STRUCTURE)?;
            if let Err(reason) = walk(&mut c, scratch) {
                // The cursor is lost: the verdict stands only when the UID is already known.
                let uid = uid.ok_or(Malformed)?;
                return Ok(Parsed {
                    uid,
                    structure: Err(reason),
                });
            }
        } else if is(b"FLAGS") {
            seen.mark(Seen::FLAGS)?;
            c = c.with_skip_budget(MAX_STRUCTURE_BYTES);
            c.skip_value()?;
        } else {
            c = c.with_skip_budget(MAX_STRUCTURE_BYTES);
            c.skip_value()?;
        }
        match c.peek() {
            Some(b' ') => c.expect(b' ')?,
            Some(b')') => {
                c.expect(b')')?;
                break;
            }
            // The response ended where an item or the closing parenthesis belongs: an unbalanced structure
            // swallowed the parenthesis of the response. The framer already cut the response (the cursor
            // cannot pass its end), so with the UID known the row is unreadable, not unanswered.
            Some(b'\r') | None if seen.has(Seen::STRUCTURE) => {
                let uid = uid.ok_or(Malformed)?;
                return Ok(Parsed {
                    uid,
                    structure: Err(UnreadableReason::Grammar),
                });
            }
            _ => return Err(Malformed),
        }
    }
    c.expect(b'\r')?;
    c.expect(b'\n')?;
    if !c.rest().is_empty() || !seen.has(Seen::STRUCTURE) {
        return Err(Malformed);
    }
    Ok(Parsed {
        uid: uid.ok_or(Malformed)?,
        structure: Ok(()),
    })
}

impl<R: AsyncRead + Unpin> FetchReader<R> {
    /// Reads the responses of one structure command over `range` (already sent under `tag`) and hands every
    /// accepted one to `on_message`, in arrival order.
    ///
    /// A response is accepted when its items parse, it carries the structure exactly once, and its UID is inside
    /// `range` and strictly above the previous accepted UID; a structure that cannot be read is delivered as
    /// `Structure::Unreadable`. Any other `FETCH` response (an unsolicited flags update has no structure) is
    /// counted as skipped, never an error. Errors: `ServerBye`, `Throttled`, `AuthRejected`, `Protocol`
    /// (`BAD`, other `NO`, a continuation request), `TooLarge`, `Timeout`, `Network`. Messages already delivered
    /// stay delivered.
    pub(crate) async fn structure<F>(
        &mut self,
        tag: &str,
        range: UidRange,
        timeouts: CommandTimeouts,
        scratch: &mut Scratch,
        mut on_message: F,
    ) -> Result<FetchOutcome, ImapError>
    where
        F: FnMut(StructuredMessage<'_>) -> ControlFlow<()>,
    {
        self.begin_command();
        let deadline = Instant::now() + timeouts.total;
        let mut outcome = FetchOutcome::default();
        let mut last_uid = 0_u32;
        loop {
            let len = self.next_response(deadline, timeouts.idle).await?;
            let step = match parse::classify(self.response(len), tag.as_bytes()) {
                Frame::Fetch(body) => match parse_response(body, scratch) {
                    Ok(parsed)
                        if (range.lo()..=range.hi()).contains(&parsed.uid)
                            && parsed.uid > last_uid =>
                    {
                        last_uid = parsed.uid;
                        outcome.summary.accepted = outcome.summary.accepted.saturating_add(1);
                        let structure = match parsed.structure {
                            Ok(()) => Structure::Parsed(&scratch.parts),
                            Err(reason) => Structure::Unreadable(reason),
                        };
                        if on_message(StructuredMessage {
                            uid: parsed.uid,
                            structure,
                        })
                        .is_break()
                        {
                            Step::Stop
                        } else {
                            Step::Continue
                        }
                    }
                    _ => {
                        outcome.summary.skipped = outcome.summary.skipped.saturating_add(1);
                        Step::Continue
                    }
                },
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
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A response around a structure value.
    fn response(uid: u32, structure: &str) -> Vec<u8> {
        format!("(UID {uid} BODYSTRUCTURE {structure})\r\n").into_bytes()
    }

    fn parse(bytes: &[u8]) -> (Result<Parsed, Malformed>, Vec<LeafPart>) {
        let mut scratch = Scratch::new();
        let parsed = parse_response(bytes, &mut scratch);
        (parsed, scratch.parts.clone())
    }

    const TEXT: &str =
        "(\"TEXT\" \"PLAIN\" (\"CHARSET\" \"UTF-8\") NIL NIL \"7BIT\" 120 4 NIL NIL NIL NIL)";
    const HTML: &str =
        "(\"TEXT\" \"HTML\" (\"CHARSET\" \"UTF-8\") NIL NIL \"7BIT\" 640 12 NIL NIL NIL NIL)";
    const PDF: &str = "(\"APPLICATION\" \"PDF\" (\"NAME\" \"facture.pdf\") NIL NIL \"BASE64\" 91234 NIL (\"ATTACHMENT\" (\"FILENAME\" \"facture.pdf\")) NIL NIL)";

    #[test]
    fn the_example_of_the_spec_is_read() {
        let structure = format!(
            "(({TEXT}{HTML} \"ALTERNATIVE\" (\"BOUNDARY\" \"x\") NIL NIL NIL){PDF} \"MIXED\" (\"BOUNDARY\" \"y\") NIL NIL NIL)"
        );
        let mut bytes =
            format!("(UID 345 BODYSTRUCTURE {structure} MODSEQ (1464065))\r\n").into_bytes();
        let (parsed, parts) = parse(&bytes);
        let parsed = parsed.unwrap();
        assert_eq!((parsed.uid, parsed.structure), (345, Ok(())));
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0].media.as_str(), "text/plain");
        assert_eq!(parts[1].media.as_str(), "text/html");
        let pdf = &parts[2];
        assert_eq!(pdf.media.as_str(), "application/pdf");
        assert_eq!(pdf.disposition, Disposition::Attachment);
        assert_eq!(pdf.ext.as_str(), "pdf");
        assert!(pdf.has_filename && !pdf.has_content_id && !pdf.in_related);
        assert_eq!(pdf.encoding, TransferEncoding::Base64);
        assert_eq!(pdf.octets, 91_234);
        assert_eq!(pdf.owner, NO_OWNER);
        // Items in any order, a tolerated FLAGS, an unknown item.
        bytes =
            format!("(MODSEQ (5) FLAGS (\\Seen) X-UNKNOWN (1 2) BODYSTRUCTURE {TEXT} UID 7)\r\n")
                .into_bytes();
        let (parsed, parts) = parse(&bytes);
        assert_eq!(parsed.unwrap().uid, 7);
        assert_eq!(parts.len(), 1);
    }

    #[test]
    fn related_and_owner_are_computed() {
        let image = "(\"IMAGE\" \"PNG\" (\"NAME\" \"logo.png\") \"<logo@x>\" NIL \"BASE64\" 400 NIL (\"INLINE\" (\"FILENAME\" \"logo.png\")) NIL NIL)";
        let alt = format!("({TEXT}{HTML} \"ALTERNATIVE\" NIL NIL NIL)");
        let related = format!("({alt}{image} \"RELATED\" NIL NIL NIL)");
        let (parsed, parts) = parse(&response(1, &related));
        assert_eq!(parsed.unwrap().structure, Ok(()));
        let flags: Vec<(&str, bool, bool)> = parts
            .iter()
            .map(|p| (p.media.as_str(), p.in_related, p.has_content_id))
            .collect();
        // The text parts hang under the alternative, not under the related.
        assert_eq!(
            flags,
            [
                ("text/plain", false, false),
                ("text/html", false, false),
                ("image/png", true, true)
            ]
        );
        assert_eq!(parts[2].disposition, Disposition::Inline);

        // A forwarded message: the wrapper comes first, its parts name it as owner; `in_related` does not
        // cross the message boundary.
        let inner = format!("({TEXT}{PDF} \"MIXED\" NIL NIL NIL)");
        let wrapper = format!(
            "(\"MESSAGE\" \"RFC822\" NIL NIL NIL \"7BIT\" 5000 (\"Wed, 17 Jul 2024 02:44:25 -0700\" \"Re: x\" ((\"A\" NIL \"a\" \"b.example\")) NIL NIL ((NIL NIL \"c\" \"d.example\")) NIL NIL NIL \"<m@x>\") {inner} 40 NIL (\"ATTACHMENT\" (\"FILENAME\" \"fwd.eml\")) NIL NIL)"
        );
        let outer = format!("({wrapper}{image} \"RELATED\" NIL NIL NIL)");
        let (parsed, parts) = parse(&response(2, &outer));
        assert_eq!(parsed.unwrap().structure, Ok(()));
        let seen: Vec<(&str, u16, bool)> = parts
            .iter()
            .map(|p| (p.media.as_str(), p.owner, p.in_related))
            .collect();
        assert_eq!(
            seen,
            [
                ("message/rfc822", NO_OWNER, true),
                ("text/plain", 0, false),
                ("application/pdf", 0, false),
                ("image/png", NO_OWNER, true),
            ]
        );
        assert_eq!(parts[0].disposition, Disposition::Attachment);
        assert_eq!(parts[0].ext.as_str(), "eml");
        assert_eq!(parts[0].octets, 5000);
    }

    #[test]
    fn failures_are_verdicts_when_the_uid_is_known() {
        let deep = "(".repeat(40);
        let many = format!("({} \"MIXED\")", TEXT.repeat(1100));
        for (structure, reason) in [
            (deep.as_str(), UnreadableReason::TooDeep),
            (many.as_str(), UnreadableReason::TooManyParts),
            ("NIL", UnreadableReason::Nil),
            ("nil", UnreadableReason::Nil),
            ("NILX", UnreadableReason::Grammar),
            ("()", UnreadableReason::Grammar),
            ("(\"TEXT\")", UnreadableReason::Grammar),
            (
                "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 99999999999999999999999)",
                UnreadableReason::Grammar,
            ),
            ("\"x\"", UnreadableReason::Grammar),
        ] {
            let (parsed, _) = parse(&response(9, structure));
            let parsed = parsed.unwrap_or_else(|_| panic!("{structure:.60}"));
            assert_eq!(parsed.uid, 9, "{structure:.60}");
            assert_eq!(parsed.structure, Err(reason), "{structure:.60}");
        }
        // The same failure before the UID is known cannot be attributed: malformed.
        let mut scratch = Scratch::new();
        let late = b"(BODYSTRUCTURE NIL UID 9)\r\n";
        assert_eq!(parse_response(late, &mut scratch), Err(Malformed));
    }

    #[test]
    fn strings_may_be_literals_and_tokens_any_case() {
        let (parsed, parts) = parse(&response(
            3,
            "(\"text\" {5}\r\nPlain NIL NIL NIL \"7Bit\" 1 1)",
        ));
        assert_eq!(parsed.unwrap().structure, Ok(()));
        assert_eq!(parts[0].media.as_str(), "text/plain");
        assert_eq!(parts[0].encoding, TransferEncoding::SevenBit);
        // A text part without its line count is tolerated.
        let (parsed, parts) = parse(&response(3, "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1)"));
        assert_eq!(parsed.unwrap().structure, Ok(()));
        assert_eq!(parts.len(), 1);
    }

    #[test]
    fn broken_items_are_malformed() {
        for bad in [
            "(BODYSTRUCTURE X)\r\n".to_owned(),
            "(UID 1)\r\n".to_owned(),
            format!("(BODYSTRUCTURE {TEXT})\r\n"),
            format!("(UID 1 UID 2 BODYSTRUCTURE {TEXT})\r\n"),
            format!("(UID 1 BODYSTRUCTURE {TEXT} BODYSTRUCTURE {TEXT})\r\n"),
            format!("(UID 0 BODYSTRUCTURE {TEXT})\r\n"),
            format!("(UID 4294967296 BODYSTRUCTURE {TEXT})\r\n"),
            format!("(UID 1 BODYSTRUCTURE {TEXT} X ((((((((((1))))))))))\r\n"),
            format!("(UID 1 BODYSTRUCTURE {TEXT}) x\r\n"),
            format!("(UID 1 BODYSTRUCTURE {TEXT})\r\nx"),
            "(UID 1 BODY[] {1}\r\nx)\r\n".to_owned(),
            format!("(UID 1 BODY {TEXT})\r\n"),
            format!("(UID 1 FLAGS () FLAGS () BODYSTRUCTURE {TEXT})\r\n"),
            format!("(UID 1 A 1 B 2 C 3 D 4 E 5 F 6 G 7 BODYSTRUCTURE {TEXT})\r\n"),
            "()\r\n".to_owned(),
            "\r\n".to_owned(),
        ] {
            let mut scratch = Scratch::new();
            assert_eq!(
                parse_response(bad.as_bytes(), &mut scratch),
                Err(Malformed),
                "{bad:.80}"
            );
        }
        // The response ends before its closing parenthesis, after the structure: with the UID known the row is
        // unreadable (spec 06 D17), with the UID unknown it is malformed.
        for broken in [
            format!("(UID 1 BODYSTRUCTURE {TEXT}\r\n"),
            "(UID 1 BODYSTRUCTURE (\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1)\r\n".to_owned(),
        ] {
            let mut scratch = Scratch::new();
            let parsed = parse_response(broken.as_bytes(), &mut scratch).unwrap();
            assert_eq!(parsed.uid, 1);
            assert_eq!(
                parsed.structure,
                Err(UnreadableReason::Grammar),
                "{broken:.80}"
            );
        }
        let mut scratch = Scratch::new();
        let unknown = format!("(BODYSTRUCTURE {TEXT}\r\n");
        assert_eq!(
            parse_response(unknown.as_bytes(), &mut scratch),
            Err(Malformed)
        );
        // Eight items are fine.
        let ok = format!("(UID 1 A 1 B 2 C 3 D 4 E 5 F 6 BODYSTRUCTURE {TEXT})\r\n");
        let mut scratch = Scratch::new();
        assert!(parse_response(ok.as_bytes(), &mut scratch).is_ok());
    }

    #[test]
    fn the_scratch_never_grows() {
        let mut scratch = Scratch::new();
        let capacity = scratch.capacity();
        assert!(capacity >= MAX_STRUCTURE_PARTS);
        // 1,024 leaves exactly, then one more.
        let leaf = "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1)";
        let exact = format!("({} \"MIXED\")", leaf.repeat(MAX_STRUCTURE_PARTS - 1));
        let parsed = parse_response(&response(1, &exact), &mut scratch).unwrap();
        assert_eq!(parsed.structure, Ok(()));
        assert_eq!(scratch.parts.len(), MAX_STRUCTURE_PARTS - 1);
        let over = format!("({} \"MIXED\")", leaf.repeat(MAX_STRUCTURE_PARTS));
        let parsed = parse_response(&response(1, &over), &mut scratch).unwrap();
        assert_eq!(parsed.structure, Err(UnreadableReason::TooManyParts));
        assert_eq!(scratch.capacity(), capacity);
    }

    #[test]
    fn sixteen_levels_pass_and_seventeen_do_not() {
        let nested = |levels: usize| {
            // `levels - 1` multiparts around one text leaf.
            let mut s = TEXT.to_owned();
            for _ in 0..levels - 1 {
                s = format!("({s} \"MIXED\")");
            }
            s
        };
        let (parsed, parts) = parse(&response(1, &nested(16)));
        assert_eq!(parsed.unwrap().structure, Ok(()));
        assert_eq!(parts.len(), 1);
        let (parsed, _) = parse(&response(1, &nested(17)));
        assert_eq!(parsed.unwrap().structure, Err(UnreadableReason::TooDeep));
    }
}
