//! `ReadOnlyCommand`: every command step 3 may send, as data, and the one grammar that both builds the command
//! text and lets the `WriteGuard` recognize it (spec 03 section 6.3, layers 1 and 3).
//!
//! There is no variant for `SELECT`, `LOGIN`, `CLOSE` or any write. The guard parses each outgoing line with
//! [`ReadOnlyCommand::parse`]: a line is allowed exactly when it parses, so the allow-list and the encoder cannot
//! drift (a unit test round-trips every variant).
//!
//! Step 4 adds one shape, the `UID FETCH` of the scan ([`ReadOnlyCommand::UidFetchHeaders`], invariant I10): the
//! whole item list is one constant ([`FETCH_ITEMS`]) compared byte for byte, never a set of allowed items.
//!
//! Step 5 adds exactly two more (spec 05 invariant I17): [`ReadOnlyCommand::UidFetchChanges`], the flags and labels
//! read `UID FETCH <lo>:<hi> (UID FLAGS X-GM-LABELS) (CHANGEDSINCE <n>)`, and [`ReadOnlyCommand::UidSearchRange`],
//! `UID SEARCH UID <lo>:<hi>`. Both are compared byte for byte; no `SEARCH` criterion but `UID <range>` exists.
//!
//! Step 6 adds the fourth and last shape (spec 06 invariant I24): [`ReadOnlyCommand::UidFetchStructure`],
//! `UID FETCH <lo>:<hi> (UID BODYSTRUCTURE)`, the item list again one constant ([`STRUCTURE_ITEMS`]). No body byte is
//! ever requested: `BODY`, `BODY[...]`, `RFC822*` and any second item stay refused.
//!
//! Step 7 adds the fifth and last read shape (spec 07 invariant I35): [`ReadOnlyCommand::UidFetchIds`],
//! `UID FETCH <set> (UID X-GM-MSGID FLAGS)`, the item list one constant ([`IDS_ITEMS`]) and `<set>` a canonical
//! [`UidSet`] of at most 500 UIDs. `SELECT` and `MOVE` stay refused here: the two write lines live in
//! `trash/command.rs`, behind another guard policy.

use crate::fetch::{SEARCH_WINDOW_UIDS, UidRange, UidSet, UidSetError};
use crate::options::AuthMechanism;
use crate::status::MAX_HIGHEST_MODSEQ;

/// The one item list of the scan, a constant: the guard compares the whole line to it, case-sensitively.
pub(crate) const FETCH_ITEMS: &str = concat!(
    "(UID RFC822.SIZE INTERNALDATE FLAGS X-GM-LABELS X-GM-MSGID X-GM-THRID ",
    "BODY.PEEK[HEADER.FIELDS (FROM TO DATE)])"
);

/// The item list of the changes read of a sync (spec 05 section 6.1), a constant compared byte for byte.
pub(crate) const CHANGES_ITEMS: &str = "(UID FLAGS X-GM-LABELS)";

/// The item list of the structure read of the attachments pass (spec 06 section 5.1), a constant compared byte
/// for byte: metadata computed by the server, never a message body, and it never sets `\Seen`.
pub(crate) const STRUCTURE_ITEMS: &str = "(UID BODYSTRUCTURE)";

/// The item list of the verification read of the Trash move (spec 07 section 5.1), a constant compared byte for
/// byte: the identity and the flags of a message, nothing else.
pub(crate) const IDS_ITEMS: &str = "(UID X-GM-MSGID FLAGS)";

/// What follows [`CHANGES_ITEMS`] and precedes the base number in the changes read: one space and the modifier.
const CHANGES_MODIFIER_PREFIX: &str = "(CHANGEDSINCE ";

/// Longest tag the guard accepts, in characters.
pub(crate) const MAX_TAG_CHARS: usize = 16;

/// The `STATUS` items the guard accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatusItem {
    /// `MESSAGES`.
    Messages,
    /// `RECENT`.
    Recent,
    /// `UIDNEXT`.
    UidNext,
    /// `UIDVALIDITY`.
    UidValidity,
    /// `UNSEEN`.
    Unseen,
    /// `HIGHESTMODSEQ`.
    HighestModSeq,
}

impl StatusItem {
    /// The protocol keyword.
    pub(crate) fn keyword(self) -> &'static str {
        match self {
            StatusItem::Messages => "MESSAGES",
            StatusItem::Recent => "RECENT",
            StatusItem::UidNext => "UIDNEXT",
            StatusItem::UidValidity => "UIDVALIDITY",
            StatusItem::Unseen => "UNSEEN",
            StatusItem::HighestModSeq => "HIGHESTMODSEQ",
        }
    }

    /// Reads a keyword, ASCII case-insensitively.
    fn from_keyword(word: &str) -> Option<StatusItem> {
        [
            StatusItem::Messages,
            StatusItem::Recent,
            StatusItem::UidNext,
            StatusItem::UidValidity,
            StatusItem::Unseen,
            StatusItem::HighestModSeq,
        ]
        .into_iter()
        .find(|item| item.keyword().eq_ignore_ascii_case(word))
    }
}

/// A command of step 3. Data only: nothing here can reach the socket except through the guarded stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReadOnlyCommand {
    /// `CAPABILITY`.
    Capability,
    /// `NOOP`.
    Noop,
    /// `LOGOUT`.
    Logout,
    /// `AUTHENTICATE XOAUTH2` (the credentials travel as SASL lines, see the guard).
    AuthenticateXoauth2,
    /// `AUTHENTICATE PLAIN` with no initial response (spec 09 D1): the password travels as the one SASL line
    /// after the server's `+`, on a connection opened for PLAIN only (see the guard).
    AuthenticatePlain,
    /// `ENABLE CONDSTORE`.
    EnableCondstore,
    /// `LIST "" "*"`: the pattern and the reference are constants, the user's text is never a pattern.
    List,
    /// `EXAMINE "<mailbox>"`, optionally with `(CONDSTORE)`.
    Examine {
        /// The decoded (unescaped) wire name.
        mailbox: String,
        /// Whether `(CONDSTORE)` follows.
        condstore: bool,
    },
    /// `STATUS "<mailbox>" (<items>)`.
    Status {
        /// The decoded (unescaped) wire name.
        mailbox: String,
        /// The requested items, at least one.
        items: Vec<StatusItem>,
    },
    /// `UID FETCH <lo>:<hi> <FETCH_ITEMS>`: the one read of the scan (spec 04 section 5.1).
    UidFetchHeaders {
        /// The inclusive UID range.
        range: UidRange,
    },
    /// `UID FETCH <lo>:<hi> (UID FLAGS X-GM-LABELS) (CHANGEDSINCE <since>)`: the flags and labels of the messages
    /// whose mod-sequence is above `since` (spec 05 section 5.1).
    UidFetchChanges {
        /// The inclusive UID range.
        range: UidRange,
        /// The sync base, `1..=MAX_HIGHEST_MODSEQ`.
        since: u64,
    },
    /// `UID SEARCH UID <lo>:<hi>`: the UIDs that exist inside the window (spec 05 section 5.1).
    UidSearchRange {
        /// The inclusive UID range, at most `SEARCH_WINDOW_UIDS` wide.
        range: UidRange,
    },
    /// `UID FETCH <lo>:<hi> (UID BODYSTRUCTURE)`: the MIME structure of each message of the window, nothing else
    /// (spec 06 section 5.1).
    UidFetchStructure {
        /// The inclusive UID range, at most `MAX_UID_RANGE_WIDTH` wide (the engine asks for at most 20,000).
        range: UidRange,
    },
    /// `UID FETCH <set> (UID X-GM-MSGID FLAGS)`: the identity and flags of at most 500 listed messages (spec 07
    /// section 5.1).
    UidFetchIds {
        /// The canonical set, at most `MAX_SET_UIDS` UIDs.
        set: UidSet,
    },
}

/// Why the `SEARCH` forms other than `UID SEARCH UID <lo>:<hi>` are refused.
const SEARCH_REFUSAL: &str = "only UID SEARCH UID lo:hi is allowed";

/// Verbs that are refused with a reason of their own (`LOGIN` first: the app never handles a password).
const REFUSED_VERBS: &[(&str, &str)] = &[
    ("LOGIN", "LOGIN is never allowed"),
    ("SELECT", "SELECT opens a mailbox read-write"),
    ("EXPUNGE", "write command"),
    ("CLOSE", "CLOSE can expunge"),
    ("UNSELECT", "not allowed"),
    ("STORE", "write command"),
    ("COPY", "write command"),
    ("MOVE", "write command"),
    ("CREATE", "write command"),
    ("DELETE", "write command"),
    ("RENAME", "write command"),
    ("APPEND", "write command"),
    ("SUBSCRIBE", "write command"),
    ("UNSUBSCRIBE", "write command"),
    ("SETMETADATA", "write command"),
    ("SETQUOTA", "write command"),
    ("SETACL", "write command"),
    ("IDLE", "IDLE is not allowed"),
    ("COMPRESS", "COMPRESS is not allowed"),
    ("FETCH", "bare FETCH is not allowed"),
    ("SEARCH", SEARCH_REFUSAL),
    ("STARTTLS", "STARTTLS is not allowed"),
];

/// Whether `tag` is 1 to 16 ASCII letters and digits.
pub(crate) fn valid_tag(tag: &[u8]) -> bool {
    (1..=MAX_TAG_CHARS).contains(&tag.len()) && tag.iter().all(u8::is_ascii_alphanumeric)
}

/// Quotes `text` as an IMAP quoted string: `"` and `\` are escaped.
pub(crate) fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        if c == '"' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

impl ReadOnlyCommand {
    /// The line without its CRLF: `<tag> <command>`.
    ///
    /// Input: a tag the caller has validated with [`valid_tag`].
    pub(crate) fn encode(&self, tag: &str) -> String {
        let body = match self {
            ReadOnlyCommand::Capability => "CAPABILITY".to_owned(),
            ReadOnlyCommand::Noop => "NOOP".to_owned(),
            ReadOnlyCommand::Logout => "LOGOUT".to_owned(),
            ReadOnlyCommand::AuthenticateXoauth2 => "AUTHENTICATE XOAUTH2".to_owned(),
            ReadOnlyCommand::AuthenticatePlain => "AUTHENTICATE PLAIN".to_owned(),
            ReadOnlyCommand::EnableCondstore => "ENABLE CONDSTORE".to_owned(),
            ReadOnlyCommand::List => "LIST \"\" \"*\"".to_owned(),
            ReadOnlyCommand::Examine { mailbox, condstore } => {
                let suffix = if *condstore { " (CONDSTORE)" } else { "" };
                format!("EXAMINE {}{suffix}", quote(mailbox))
            }
            ReadOnlyCommand::Status { mailbox, items } => {
                let list: Vec<&str> = items.iter().map(|i| i.keyword()).collect();
                format!("STATUS {} ({})", quote(mailbox), list.join(" "))
            }
            ReadOnlyCommand::UidFetchHeaders { range } => {
                format!("UID FETCH {}:{} {FETCH_ITEMS}", range.lo(), range.hi())
            }
            ReadOnlyCommand::UidFetchChanges { range, since } => format!(
                "UID FETCH {}:{} {CHANGES_ITEMS} {CHANGES_MODIFIER_PREFIX}{since})",
                range.lo(),
                range.hi()
            ),
            ReadOnlyCommand::UidSearchRange { range } => {
                format!("UID SEARCH UID {}:{}", range.lo(), range.hi())
            }
            ReadOnlyCommand::UidFetchStructure { range } => {
                format!("UID FETCH {}:{} {STRUCTURE_ITEMS}", range.lo(), range.hi())
            }
            ReadOnlyCommand::UidFetchIds { set } => {
                format!("UID FETCH {} {IDS_ITEMS}", set.to_text())
            }
        };
        format!("{tag} {body}")
    }

    /// The mechanism of an `AUTHENTICATE` line, `None` for every other command.
    pub(crate) fn authenticate_mechanism(&self) -> Option<AuthMechanism> {
        match self {
            ReadOnlyCommand::AuthenticateXoauth2 => Some(AuthMechanism::Xoauth2),
            ReadOnlyCommand::AuthenticatePlain => Some(AuthMechanism::Plain),
            _ => None,
        }
    }

    /// Recognizes a command line (without tag and CRLF). This is the allow-list of the `WriteGuard`.
    ///
    /// Errors: a static reason when the line is not exactly one of the allowed commands: a byte outside printable
    /// ASCII, a literal, a refused verb (`LOGIN`, `SELECT`, every write), an unknown verb, or arguments that do not
    /// fit the grammar of its command.
    pub(crate) fn parse(line: &[u8]) -> Result<ReadOnlyCommand, &'static str> {
        if !line.iter().all(|b| (0x20..=0x7E).contains(b)) {
            return Err("control or non-ASCII byte");
        }
        if ends_with_literal(line) {
            return Err("literal");
        }
        let text = std::str::from_utf8(line).map_err(|_| "control or non-ASCII byte")?;
        let (verb, args) = match text.split_once(' ') {
            Some((verb, args)) => (verb, Some(args)),
            None => (text, None),
        };
        let is = |expected: &str| verb.eq_ignore_ascii_case(expected);
        if is("CAPABILITY") {
            return no_args(args, ReadOnlyCommand::Capability);
        }
        if is("NOOP") {
            return no_args(args, ReadOnlyCommand::Noop);
        }
        if is("LOGOUT") {
            return no_args(args, ReadOnlyCommand::Logout);
        }
        if is("AUTHENTICATE") {
            // Exactly one mechanism word and nothing after it: no initial response (no SASL-IR), no second word.
            return match args {
                Some(a) if a.eq_ignore_ascii_case("XOAUTH2") => {
                    Ok(ReadOnlyCommand::AuthenticateXoauth2)
                }
                Some(a) if a.eq_ignore_ascii_case("PLAIN") => {
                    Ok(ReadOnlyCommand::AuthenticatePlain)
                }
                _ => Err("unexpected arguments"),
            };
        }
        if is("ENABLE") {
            return exact_word(args, "CONDSTORE", ReadOnlyCommand::EnableCondstore);
        }
        if is("LIST") {
            return match args {
                Some("\"\" \"*\"") => Ok(ReadOnlyCommand::List),
                _ => Err("LIST arguments"),
            };
        }
        if is("EXAMINE") {
            return parse_examine(args);
        }
        if is("STATUS") {
            return parse_status(args);
        }
        if is("UID") {
            return parse_uid(verb, args);
        }
        for (refused, reason) in REFUSED_VERBS {
            if is(refused) {
                return Err(reason);
            }
        }
        Err("unknown command")
    }
}

/// `Ok(command)` when the verb had no arguments.
fn no_args(args: Option<&str>, command: ReadOnlyCommand) -> Result<ReadOnlyCommand, &'static str> {
    match args {
        None => Ok(command),
        Some(_) => Err("unexpected arguments"),
    }
}

/// `Ok(command)` when the only argument is `word` (case-insensitive).
fn exact_word(
    args: Option<&str>,
    word: &str,
    command: ReadOnlyCommand,
) -> Result<ReadOnlyCommand, &'static str> {
    match args {
        Some(a) if a.eq_ignore_ascii_case(word) => Ok(command),
        _ => Err("unexpected arguments"),
    }
}

/// `EXAMINE <quoted> [(CONDSTORE)]`.
fn parse_examine(args: Option<&str>) -> Result<ReadOnlyCommand, &'static str> {
    let args = args.ok_or("EXAMINE needs a mailbox")?;
    let (mailbox, rest) = parse_quoted(args)?;
    let condstore = match rest {
        "" => false,
        r if r.eq_ignore_ascii_case(" (CONDSTORE)") => true,
        _ => return Err("EXAMINE arguments"),
    };
    Ok(ReadOnlyCommand::Examine { mailbox, condstore })
}

/// `STATUS <quoted> (<item> ...)`.
fn parse_status(args: Option<&str>) -> Result<ReadOnlyCommand, &'static str> {
    let args = args.ok_or("STATUS needs a mailbox")?;
    let (mailbox, rest) = parse_quoted(args)?;
    let list = rest
        .strip_prefix(" (")
        .and_then(|r| r.strip_suffix(')'))
        .ok_or("STATUS arguments")?;
    let mut items = Vec::new();
    for word in list.split(' ') {
        items.push(StatusItem::from_keyword(word).ok_or("STATUS item")?);
    }
    Ok(ReadOnlyCommand::Status { mailbox, items })
}

/// `UID` is allowed only as `UID FETCH <lo>:<hi> <FETCH_ITEMS>`, `UID FETCH <lo>:<hi> <CHANGES_ITEMS> (CHANGEDSINCE
/// <n>)`, `UID FETCH <lo>:<hi> <STRUCTURE_ITEMS>` or `UID SEARCH UID <lo>:<hi>`, in capitals, with nothing else on
/// the line.
///
/// Every other sub-command is refused with the reason of its own verb.
fn parse_uid(verb: &str, args: Option<&str>) -> Result<ReadOnlyCommand, &'static str> {
    let args = args.ok_or("UID needs a sub-command")?;
    let (sub, rest) = match args.split_once(' ') {
        Some((sub, rest)) => (sub, Some(rest)),
        None => (args, None),
    };
    if verb == "UID" && sub == "FETCH" {
        return parse_uid_fetch(rest);
    }
    if verb == "UID" && sub == "SEARCH" {
        return parse_uid_search(rest);
    }
    if sub.eq_ignore_ascii_case("FETCH") {
        return Err("UID FETCH must be spelled in capitals");
    }
    if sub.eq_ignore_ascii_case("SEARCH") {
        return Err("UID SEARCH must be spelled in capitals");
    }
    for (refused, reason) in REFUSED_VERBS {
        if sub.eq_ignore_ascii_case(refused) {
            return Err(reason);
        }
    }
    Err("UID sub-command is not allowed")
}

/// `<lo>:<hi> <FETCH_ITEMS>`, `<lo>:<hi> <STRUCTURE_ITEMS>`, `<lo>:<hi> <CHANGES_ITEMS> (CHANGEDSINCE <n>)` or
/// `<set> <IDS_ITEMS>`: the range (or the canonical set), one space, then the constant item list byte for byte (and,
/// for the changes read, the one modifier).
fn parse_uid_fetch(rest: Option<&str>) -> Result<ReadOnlyCommand, &'static str> {
    let rest = rest.ok_or("UID FETCH needs a range")?;
    let (range_text, items) = rest.split_once(' ').ok_or("UID FETCH needs its items")?;
    if items == IDS_ITEMS {
        let set = UidSet::parse(range_text).map_err(uid_set_reason)?;
        return Ok(ReadOnlyCommand::UidFetchIds { set });
    }
    let range = parse_range(range_text)?;
    if items == FETCH_ITEMS {
        return Ok(ReadOnlyCommand::UidFetchHeaders { range });
    }
    if items == STRUCTURE_ITEMS {
        return Ok(ReadOnlyCommand::UidFetchStructure { range });
    }
    let modifier = items
        .strip_prefix(CHANGES_ITEMS)
        .and_then(|after| after.strip_prefix(' '))
        .and_then(|after| after.strip_prefix(CHANGES_MODIFIER_PREFIX))
        .and_then(|after| after.strip_suffix(')'));
    match modifier {
        Some(since_text) => Ok(ReadOnlyCommand::UidFetchChanges {
            range,
            since: parse_since(since_text)?,
        }),
        None => Err("UID FETCH items are not an allowed item list"),
    }
}

/// `UID <lo>:<hi>` after `UID SEARCH `: the one criterion, a window of at most `SEARCH_WINDOW_UIDS` UIDs.
fn parse_uid_search(rest: Option<&str>) -> Result<ReadOnlyCommand, &'static str> {
    let range_text = rest
        .and_then(|r| r.strip_prefix("UID "))
        .ok_or(SEARCH_REFUSAL)?;
    let range = parse_range(range_text)?;
    if range.hi() - range.lo() >= SEARCH_WINDOW_UIDS {
        return Err("UID SEARCH window is too wide");
    }
    Ok(ReadOnlyCommand::UidSearchRange { range })
}

/// The static reason of a refused UID set.
fn uid_set_reason(error: UidSetError) -> &'static str {
    match error {
        UidSetError::Empty => "UID set is empty",
        UidSetError::TooMany => "UID set has more than 500 UIDs",
        UidSetError::NotAscending => "UID set is not ascending",
        UidSetError::Zero => "UID set holds zero",
        UidSetError::Malformed => "UID set is malformed",
        UidSetError::NotCanonical => "UID set is not canonical",
        UidSetError::TooLong => "UID set text is too long",
    }
}

/// `<lo>:<hi>`: two UIDs, `lo <= hi`, at most the width `UidRange` allows.
fn parse_range(text: &str) -> Result<UidRange, &'static str> {
    let (lo_text, hi_text) = text.split_once(':').ok_or("UID range must be lo:hi")?;
    let lo = parse_uid_number(lo_text)?;
    let hi = parse_uid_number(hi_text)?;
    UidRange::new(lo, hi).ok_or("UID range out of bounds")
}

/// The base of `CHANGEDSINCE`: decimal digits, no sign, no leading zero, `1..=MAX_HIGHEST_MODSEQ`.
fn parse_since(text: &str) -> Result<u64, &'static str> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) || bytes.first() == Some(&b'0') {
        return Err("CHANGEDSINCE value");
    }
    match text.parse::<u64>() {
        Ok(n) if (1..=MAX_HIGHEST_MODSEQ).contains(&n) => Ok(n),
        _ => Err("CHANGEDSINCE value"),
    }
}

/// A UID: decimal digits only, no sign, no leading zero, no space, fitting `u32`, at least 1.
fn parse_uid_number(text: &str) -> Result<u32, &'static str> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) || bytes.first() == Some(&b'0') {
        return Err("UID number");
    }
    text.parse::<u32>().map_err(|_| "UID number")
}

/// Reads a quoted string at the start of `text`: printable ASCII, `\"` and `\\` as the only escapes, not empty.
///
/// Returns the unescaped content and the text after the closing quote.
pub(crate) fn parse_quoted(text: &str) -> Result<(String, &str), &'static str> {
    let body = text
        .strip_prefix('"')
        .ok_or("mailbox must be a quoted string")?;
    let mut out = String::new();
    let mut chars = body.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => {
                if out.is_empty() {
                    return Err("empty mailbox name");
                }
                return Ok((out, body.get(i + 1..).unwrap_or("")));
            }
            '\\' => match chars.next() {
                Some((_, escaped @ ('"' | '\\'))) => out.push(escaped),
                _ => return Err("bad escape in a quoted string"),
            },
            other => out.push(other),
        }
    }
    Err("unterminated quoted string")
}

/// Whether the line ends with `{digits}` or `{digits+}`: the announcement of a literal.
pub(crate) fn ends_with_literal(line: &[u8]) -> bool {
    let Some(body) = line.strip_suffix(b"}") else {
        return false;
    };
    let body = body.strip_suffix(b"+").unwrap_or(body);
    let digits = body.iter().rev().take_while(|b| b.is_ascii_digit()).count();
    digits > 0
        && body
            .len()
            .checked_sub(digits + 1)
            .and_then(|at| body.get(at))
            == Some(&b'{')
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn parse(line: &str) -> Result<ReadOnlyCommand, &'static str> {
        ReadOnlyCommand::parse(line.as_bytes())
    }

    fn every_command() -> Vec<ReadOnlyCommand> {
        vec![
            ReadOnlyCommand::Capability,
            ReadOnlyCommand::Noop,
            ReadOnlyCommand::Logout,
            ReadOnlyCommand::AuthenticateXoauth2,
            ReadOnlyCommand::AuthenticatePlain,
            ReadOnlyCommand::EnableCondstore,
            ReadOnlyCommand::List,
            ReadOnlyCommand::Examine {
                mailbox: "INBOX".to_owned(),
                condstore: false,
            },
            ReadOnlyCommand::Examine {
                mailbox: "[Gmail]/Messages envoy&AOk-s".to_owned(),
                condstore: true,
            },
            ReadOnlyCommand::Examine {
                mailbox: "a \"quoted\" \\ name".to_owned(),
                condstore: false,
            },
            ReadOnlyCommand::UidFetchHeaders {
                range: UidRange::new(1, 5_000).unwrap(),
            },
            ReadOnlyCommand::UidFetchHeaders {
                range: UidRange::new(u32::MAX - 9_999, u32::MAX).unwrap(),
            },
            ReadOnlyCommand::UidFetchChanges {
                range: UidRange::new(1, 100_000).unwrap(),
                since: 1,
            },
            ReadOnlyCommand::UidFetchChanges {
                range: UidRange::new(u32::MAX - 9_999, u32::MAX).unwrap(),
                since: MAX_HIGHEST_MODSEQ,
            },
            ReadOnlyCommand::UidFetchStructure {
                range: UidRange::new(1, 20_000).unwrap(),
            },
            ReadOnlyCommand::UidFetchStructure {
                range: UidRange::new(u32::MAX - 9_999, u32::MAX).unwrap(),
            },
            ReadOnlyCommand::UidFetchIds {
                set: UidSet::from_sorted(&[5]).unwrap(),
            },
            ReadOnlyCommand::UidFetchIds {
                set: UidSet::from_sorted(&[5, 9, 10, 11, 12, 40]).unwrap(),
            },
            ReadOnlyCommand::UidFetchIds {
                set: UidSet::from_sorted(&(u32::MAX - 499..=u32::MAX).collect::<Vec<_>>()).unwrap(),
            },
            ReadOnlyCommand::UidSearchRange {
                range: UidRange::new(1, SEARCH_WINDOW_UIDS).unwrap(),
            },
            ReadOnlyCommand::UidSearchRange {
                range: UidRange::new(u32::MAX, u32::MAX).unwrap(),
            },
            ReadOnlyCommand::Status {
                mailbox: "INBOX".to_owned(),
                items: vec![StatusItem::HighestModSeq],
            },
            ReadOnlyCommand::Status {
                mailbox: "x".to_owned(),
                items: vec![
                    StatusItem::Messages,
                    StatusItem::Recent,
                    StatusItem::UidNext,
                    StatusItem::UidValidity,
                    StatusItem::Unseen,
                    StatusItem::HighestModSeq,
                ],
            },
        ]
    }

    #[test]
    fn every_variant_round_trips_through_the_grammar() {
        for command in every_command() {
            let line = command.encode("A0001");
            let (tag, rest) = line.split_once(' ').unwrap();
            assert!(valid_tag(tag.as_bytes()));
            assert_eq!(
                ReadOnlyCommand::parse(rest.as_bytes()),
                Ok(command),
                "{line}"
            );
        }
    }

    #[test]
    fn async_imap_text_is_accepted() {
        // The exact texts async-imap 0.12 produces for the calls the session makes.
        assert_eq!(parse("CAPABILITY"), Ok(ReadOnlyCommand::Capability));
        assert_eq!(parse("LIST \"\" \"*\""), Ok(ReadOnlyCommand::List));
        assert_eq!(
            parse("EXAMINE \"[Gmail]/All Mail\""),
            Ok(ReadOnlyCommand::Examine {
                mailbox: "[Gmail]/All Mail".to_owned(),
                condstore: false
            })
        );
        assert_eq!(
            parse("STATUS \"INBOX\" (HIGHESTMODSEQ)"),
            Ok(ReadOnlyCommand::Status {
                mailbox: "INBOX".to_owned(),
                items: vec![StatusItem::HighestModSeq]
            })
        );
        assert_eq!(
            parse("authenticate xoauth2"),
            Ok(ReadOnlyCommand::AuthenticateXoauth2)
        );
        assert_eq!(
            parse("authenticate plain"),
            Ok(ReadOnlyCommand::AuthenticatePlain)
        );
        assert_eq!(
            parse("AUTHENTICATE PLAIN"),
            Ok(ReadOnlyCommand::AuthenticatePlain)
        );
        assert_eq!(parse("LOGOUT"), Ok(ReadOnlyCommand::Logout));
    }

    #[test]
    fn every_forbidden_verb_is_refused() {
        for verb in [
            "LOGIN a b",
            "login me@gmail.com secret",
            "SELECT \"INBOX\"",
            "EXPUNGE",
            "UID EXPUNGE 1:*",
            "CLOSE",
            "UNSELECT",
            "STORE 1 +FLAGS (\\Deleted)",
            "UID STORE 1 +FLAGS (\\Deleted)",
            "COPY 1 \"Trash\"",
            "UID COPY 1 \"Trash\"",
            "MOVE 1 \"Trash\"",
            "UID MOVE 1 \"[Gmail]/Trash\"",
            "CREATE \"x\"",
            "DELETE \"x\"",
            "RENAME \"x\" \"y\"",
            "APPEND \"x\" {5}",
            "SUBSCRIBE \"x\"",
            "UNSUBSCRIBE \"x\"",
            "SETMETADATA \"x\" (/private/comment \"y\")",
            "SETQUOTA \"\" (STORAGE 1)",
            "SETACL \"x\" me lrswipcda",
            "IDLE",
            "COMPRESS DEFLATE",
            "UID FETCH 1:* (BODY[])",
            "UID SEARCH ALL",
            "UID FETCH",
            "UID",
            "FETCH 1 BODY[]",
            "SEARCH ALL",
            "STARTTLS",
            "X-WHATEVER",
            "",
        ] {
            assert!(parse(verb).is_err(), "{verb:?} must be refused");
        }
        assert_eq!(parse("LOGIN a b"), Err("LOGIN is never allowed"));
    }

    #[test]
    fn arguments_must_fit_the_grammar_exactly() {
        for bad in [
            "CAPABILITY now",
            "NOOP 1",
            "LOGOUT now",
            "AUTHENTICATE PLAIN AGE=",
            "AUTHENTICATE PLAIN =",
            "AUTHENTICATE PLAIN XOAUTH2",
            "AUTHENTICATE PLAIN ",
            "AUTHENTICATE  PLAIN",
            "AUTHENTICATE PLAINX",
            "AUTHENTICATE LOGIN",
            "AUTHENTICATE",
            "AUTHENTICATE XOAUTH2 dXNlcj0=",
            "ENABLE UTF8=ACCEPT",
            "ENABLE CONDSTORE QRESYNC",
            "LIST \"\" \"%\"",
            "LIST \"\" \"*\" RETURN (STATUS (MESSAGES))",
            "LIST \"INBOX\" \"*\"",
            "EXAMINE",
            "EXAMINE INBOX",
            "EXAMINE \"\"",
            "EXAMINE \"INBOX\" (QRESYNC (1 2))",
            "EXAMINE \"INBOX",
            "EXAMINE \"IN\\BOX\"",
            "EXAMINE \"INBOX\" x",
            "STATUS \"INBOX\"",
            "STATUS \"INBOX\" ()",
            "STATUS \"INBOX\" (MESSAGES FOO)",
            "STATUS \"INBOX\" (MESSAGES",
            "STATUS \"INBOX\" (MESSAGES) x",
        ] {
            assert!(parse(bad).is_err(), "{bad:?} must be refused");
        }
    }

    #[test]
    fn literals_and_control_bytes_are_refused() {
        assert_eq!(parse("EXAMINE {5}"), Err("literal"));
        assert_eq!(parse("EXAMINE {5+}"), Err("literal"));
        assert_eq!(parse("EXAMINE {123456789012}"), Err("literal"));
        assert!(ReadOnlyCommand::parse(b"NOOP\x01").is_err());
        assert!(ReadOnlyCommand::parse(b"NOOP\x7f").is_err());
        assert!(ReadOnlyCommand::parse("EXAMINE \"caf\u{e9}\"".as_bytes()).is_err());
        assert!(ReadOnlyCommand::parse(b"EXAMINE \"a\tb\"").is_err());
        // A brace that is not a literal announcement is just text the grammar then rejects or accepts.
        assert!(!ends_with_literal(b"EXAMINE \"{5}\""));
        assert!(!ends_with_literal(b"}"));
        assert!(!ends_with_literal(b"{}"));
        assert!(!ends_with_literal(b"{+}"));
    }

    #[test]
    fn tags_are_one_to_sixteen_alphanumerics() {
        assert!(valid_tag(b"A0001"));
        assert!(valid_tag(b"a"));
        assert!(valid_tag(b"0123456789abcdef"));
        assert!(!valid_tag(b""));
        assert!(!valid_tag(b"0123456789abcdefg"));
        assert!(!valid_tag(b"A 1"));
        assert!(!valid_tag(b"A*"));
        assert!(!valid_tag(b"A\x00"));
    }

    /// The one line of the scan, without the tag.
    fn fetch_line(lo: u32, hi: u32) -> String {
        format!("UID FETCH {lo}:{hi} {FETCH_ITEMS}")
    }

    fn range(lo: u32, hi: u32) -> UidRange {
        UidRange::new(lo, hi).unwrap()
    }

    #[test]
    fn the_exact_scan_line_is_accepted_and_nothing_else_of_its_shape() {
        assert_eq!(
            fetch_line(1, 5000),
            "UID FETCH 1:5000 (UID RFC822.SIZE INTERNALDATE FLAGS X-GM-LABELS X-GM-MSGID X-GM-THRID BODY.PEEK[HEADER.FIELDS (FROM TO DATE)])"
        );
        assert_eq!(
            parse(&fetch_line(1, 5000)),
            Ok(ReadOnlyCommand::UidFetchHeaders {
                range: range(1, 5000)
            })
        );
        assert_eq!(
            parse(&fetch_line(7, 7)),
            Ok(ReadOnlyCommand::UidFetchHeaders { range: range(7, 7) })
        );
        assert_eq!(
            parse(&fetch_line(4_294_957_296, u32::MAX)),
            Ok(ReadOnlyCommand::UidFetchHeaders {
                range: range(4_294_957_296, u32::MAX)
            })
        );
        // The widest range the type allows (100,000 UIDs) passes; one more does not.
        assert!(parse(&fetch_line(1, 100_000)).is_ok());
        assert!(parse(&fetch_line(1, 100_001)).is_err());
    }

    #[test]
    fn every_deviation_of_the_scan_line_is_refused() {
        let items = FETCH_ITEMS;
        let mut bad: Vec<String> = vec![
            // Items: missing, extra, reordered, other body forms.
            "UID FETCH 1:5".to_owned(),
            "UID FETCH 1:5 ".to_owned(),
            "UID FETCH 1:5 ()".to_owned(),
            "UID FETCH 1:5 (UID)".to_owned(),
            "UID FETCH 1:5 (BODY[])".to_owned(),
            "UID FETCH 1:5 (BODY[HEADER])".to_owned(),
            "UID FETCH 1:5 (BODY[TEXT])".to_owned(),
            "UID FETCH 1:5 (BODY.PEEK[])".to_owned(),
            "UID FETCH 1:5 (RFC822)".to_owned(),
            "UID FETCH 1:5 (RFC822.TEXT)".to_owned(),
            "UID FETCH 1:5 (RFC822.HEADER)".to_owned(),
            "UID FETCH 1:5 (ALL)".to_owned(),
            "UID FETCH 1:5 (BODYSTRUCTURE)".to_owned(),
            "UID FETCH 1:5 ALL".to_owned(),
            format!("UID FETCH 1:5 {}", items.replace("BODY.PEEK[", "BODY[")),
            format!("UID FETCH 1:5 {}", items.replace(" X-GM-THRID", "")),
            format!("UID FETCH 1:5 {}", items.replace("(UID ", "(")),
            format!("UID FETCH 1:5 {}", items.replace("FLAGS", "FLAGS MODSEQ")),
            format!(
                "UID FETCH 1:5 {}",
                items.replace("(FROM TO DATE)", "(FROM TO DATE SUBJECT)")
            ),
            format!(
                "UID FETCH 1:5 {}",
                items.replace("(FROM TO DATE)", "(TO FROM DATE)")
            ),
            format!("UID FETCH 1:5 {}", items.replace("HEADER.FIELDS", "HEADER")),
            format!(
                "UID FETCH 1:5 {}",
                items.replace("UID RFC822.SIZE", "RFC822.SIZE UID")
            ),
            format!("UID FETCH 1:5 {}", items.to_ascii_lowercase()),
            format!("UID FETCH 1:5 {} (RFC822)", items),
            format!("UID FETCH 1:5 {items} "),
            format!("UID FETCH 1:5  {items}"),
            format!("UID FETCH 1:5 {}", items.replace(' ', "  ")),
            format!("UID FETCH 1:5 {}<0.100>", items),
            format!("UID FETCH 1:5 {}", items.replace(")]", ")]<0.99>)")),
            // Verb and spacing: capitals only, single spaces.
            format!("uid fetch 1:5 {items}"),
            format!("Uid Fetch 1:5 {items}"),
            format!("UID fetch 1:5 {items}"),
            format!("UID  FETCH 1:5 {items}"),
            format!(" UID FETCH 1:5 {items}"),
            format!("UID\tFETCH 1:5 {items}"),
            format!("FETCH 1:5 {items}"),
            format!("UID FETCH1:5 {items}"),
            // Numbers: zero, leading zero, sign, space, hex, reversed, open ended, lists, overflow.
            fetch_line_text("0:5"),
            fetch_line_text("1:0"),
            fetch_line_text("00:5"),
            fetch_line_text("01:5"),
            fetch_line_text("1:05"),
            fetch_line_text("+1:5"),
            fetch_line_text("1:+5"),
            fetch_line_text("-1:5"),
            fetch_line_text("1: 5"),
            fetch_line_text("1 :5"),
            fetch_line_text("1:5:7"),
            fetch_line_text("0x1:5"),
            fetch_line_text("1:*"),
            fetch_line_text("*:5"),
            fetch_line_text("*"),
            fetch_line_text("1"),
            fetch_line_text("1,2:5"),
            fetch_line_text("1:5,7"),
            fetch_line_text("5:1"),
            fetch_line_text("1:"),
            fetch_line_text(":5"),
            fetch_line_text(":"),
            fetch_line_text(""),
            fetch_line_text("4294967296:4294967297"),
            fetch_line_text("1:4294967296"),
            fetch_line_text("1:99999999999999999999"),
            fetch_line_text("\u{661}:5"),
            // A range wider than 100,000 UIDs.
            fetch_line_text("1:100001"),
            fetch_line_text("500:200000"),
            // Other UID sub-commands keep their own refusal.
            "UID STORE 1:5 +FLAGS (\\Seen)".to_owned(),
            "UID COPY 1:5 \"x\"".to_owned(),
            "UID MOVE 1:5 \"x\"".to_owned(),
            "UID EXPUNGE 1:5".to_owned(),
            "UID SEARCH ALL".to_owned(),
            "UID SORT (DATE) UTF-8 ALL".to_owned(),
            "UID".to_owned(),
            "UID ".to_owned(),
            "UID FETCH".to_owned(),
            "UID FETCH ".to_owned(),
            // Literals and control bytes.
            format!("UID FETCH 1:5 {items} {{5}}"),
            format!("UID FETCH 1:5 {items} {{5+}}"),
            format!("UID FETCH 1:5 {items}\u{7}"),
            format!("UID FETCH 1:5 {items}\t"),
            format!("UID FETCH 1:5 {items}\u{e9}"),
        ];
        bad.push(format!("{}\0", fetch_line(1, 5)));
        for line in &bad {
            assert!(parse(line).is_err(), "{line:?} must be refused");
        }
        for (line, reason) in [
            ("UID STORE 1:5 +FLAGS (\\Seen)", "write command"),
            ("UID COPY 1:5 \"x\"", "write command"),
            ("UID MOVE 1:5 \"x\"", "write command"),
            ("UID EXPUNGE 1:5", "write command"),
            ("UID SEARCH ALL", SEARCH_REFUSAL),
            ("SEARCH UID 1:5", SEARCH_REFUSAL),
            ("UID SEARCH", SEARCH_REFUSAL),
            (
                "uid fetch 1:5 (UID)",
                "UID FETCH must be spelled in capitals",
            ),
        ] {
            assert_eq!(parse(line), Err(reason), "{line}");
        }
    }

    fn fetch_line_text(range_text: &str) -> String {
        format!("UID FETCH {range_text} {FETCH_ITEMS}")
    }

    // ---- step 5: the two new lines (spec 05 section 6.1) ----

    /// The changes line of the sync, without the tag.
    fn changes_line(lo: u32, hi: u32, since: u64) -> String {
        format!("UID FETCH {lo}:{hi} {CHANGES_ITEMS} (CHANGEDSINCE {since})")
    }

    /// The search line of the sync, without the tag.
    fn search_line(lo: u32, hi: u32) -> String {
        format!("UID SEARCH UID {lo}:{hi}")
    }

    #[test]
    fn the_exact_changes_line_is_accepted() {
        assert_eq!(
            changes_line(1, 100_000, 1_464_065),
            "UID FETCH 1:100000 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 1464065)"
        );
        for (lo, hi, since) in [
            (1, 100_000, 1_464_065),
            (7, 7, 1),
            (4_294_867_296, u32::MAX, MAX_HIGHEST_MODSEQ),
            (20_000, 20_000, 9),
        ] {
            assert_eq!(
                parse(&changes_line(lo, hi, since)),
                Ok(ReadOnlyCommand::UidFetchChanges {
                    range: range(lo, hi),
                    since
                })
            );
        }
        assert!(parse(&changes_line(1, 100_001, 5)).is_err());
    }

    #[test]
    fn every_deviation_of_the_changes_line_is_refused() {
        let ok = changes_line(1, 50, 5);
        assert!(parse(&ok).is_ok());
        let mut bad: Vec<String> = vec![
            // The modifier: value, spelling and what may follow it.
            changes_line(1, 50, 0),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 007)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 05)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 9007199254740992)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 18446744073709551616)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE -5)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE +5)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5 VANISHED)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (VANISHED)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5) (VANISHED)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE )".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE  5)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5 )".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) CHANGEDSINCE 5".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (changedsince 5)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5)x".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5) ".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS)(CHANGEDSINCE 5)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS)  (CHANGEDSINCE 5)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS) ".to_owned(),
            // The items: any difference is another command.
            "UID FETCH 1:50 (FLAGS) (CHANGEDSINCE 5)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS) (CHANGEDSINCE 5)".to_owned(),
            "UID FETCH 1:50 (UID X-GM-LABELS FLAGS) (CHANGEDSINCE 5)".to_owned(),
            "UID FETCH 1:50 (FLAGS UID X-GM-LABELS) (CHANGEDSINCE 5)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS MODSEQ) (CHANGEDSINCE 5)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS BODY.PEEK[]) (CHANGEDSINCE 5)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS BODY[]) (CHANGEDSINCE 5)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS RFC822) (CHANGEDSINCE 5)".to_owned(),
            "UID FETCH 1:50 (UID FLAGS X-GM-LABELS  X-GM-MSGID) (CHANGEDSINCE 5)".to_owned(),
            "UID FETCH 1:50 (uid flags x-gm-labels) (CHANGEDSINCE 5)".to_owned(),
            "UID FETCH 1:50 UID FLAGS X-GM-LABELS (CHANGEDSINCE 5)".to_owned(),
            "UID FETCH 1:50 (BODY[]) (CHANGEDSINCE 5)".to_owned(),
            // The set: one lo:hi only.
            changes_line_text("1:*"),
            changes_line_text("*:5"),
            changes_line_text("*"),
            changes_line_text("1"),
            changes_line_text("1:5,7"),
            changes_line_text("0:5"),
            changes_line_text("5:1"),
            changes_line_text("01:5"),
            changes_line_text("1:100001"),
            changes_line_text("1: 5"),
            changes_line_text(""),
            // Verb, case and spacing.
            ok.to_ascii_lowercase(),
            ok.replace("UID FETCH", "uid fetch"),
            ok.replace("UID FETCH", "UID  FETCH"),
            ok.replace("UID FETCH", "FETCH"),
            ok.replace("UID FETCH", "UID STORE"),
            format!(" {ok}"),
            format!("{ok} {{5}}"),
            format!("{ok} {{5+}}"),
            format!("{ok}\t"),
            format!("{ok}\u{e9}"),
            format!("{ok}\0"),
        ];
        bad.push(ok.replace("1:50", "1:50 1:50"));
        for line in &bad {
            assert!(parse(line).is_err(), "{line:?} must be refused");
        }
        assert_eq!(
            parse("uid fetch 1:5 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 5)"),
            Err("UID FETCH must be spelled in capitals")
        );
    }

    fn changes_line_text(set: &str) -> String {
        format!("UID FETCH {set} {CHANGES_ITEMS} (CHANGEDSINCE 5)")
    }

    #[test]
    fn the_exact_search_line_is_accepted() {
        assert_eq!(search_line(1, 20_000), "UID SEARCH UID 1:20000");
        for (lo, hi) in [
            (1, 20_000),
            (5, 5),
            (4_294_947_296, u32::MAX),
            (20_001, 40_000),
        ] {
            assert_eq!(
                parse(&search_line(lo, hi)),
                Ok(ReadOnlyCommand::UidSearchRange {
                    range: range(lo, hi)
                })
            );
        }
        // One UID over the window is refused, with a reason of its own.
        assert_eq!(
            parse(&search_line(1, 20_001)),
            Err("UID SEARCH window is too wide")
        );
        assert_eq!(
            parse(&search_line(500, 100_000)),
            Err("UID SEARCH window is too wide")
        );
    }

    #[test]
    fn every_other_search_is_refused() {
        for bad in [
            "UID SEARCH ALL",
            "UID SEARCH UID 1:5 NOT SEEN",
            "UID SEARCH UID 1:5 ",
            "UID SEARCH UID 1:5 ALL",
            "UID SEARCH NOT SEEN UID 1:5",
            "UID SEARCH RETURN (ALL) UID 1:5",
            "UID SEARCH RETURN (ALL) ALL",
            "UID SEARCH CHARSET UTF-8 UID 1:5",
            "UID SEARCH MODSEQ 5",
            "UID SEARCH UID 1:5 MODSEQ 5",
            "UID SEARCH SEEN",
            "UID SEARCH UNSEEN",
            "UID SEARCH DELETED",
            "UID SEARCH BODY x",
            "UID SEARCH TEXT x",
            "UID SEARCH X-GM-RAW x",
            "UID SEARCH UID 5:1",
            "UID SEARCH UID 0:5",
            "UID SEARCH UID 01:5",
            "UID SEARCH UID 1:*",
            "UID SEARCH UID *:5",
            "UID SEARCH UID *",
            "UID SEARCH UID 5",
            "UID SEARCH UID 1:5,7",
            "UID SEARCH UID 1,2:5",
            "UID SEARCH UID 1: 5",
            "UID SEARCH UID 1:+5",
            "UID SEARCH UID -1:5",
            "UID SEARCH UID 4294967296:4294967297",
            "UID SEARCH UID 1:99999999999999999999",
            "UID SEARCH UID 1:20001",
            "UID SEARCH UID 1:100001",
            "UID SEARCH UID  1:5",
            "UID SEARCH  UID 1:5",
            "UID SEARCH uid 1:5",
            "UID SEARCH UID",
            "UID SEARCH UID ",
            "UID SEARCH UID :",
            "UID SEARCH ",
            "UID SEARCH",
            "uid search UID 1:5",
            "Uid Search UID 1:5",
            "UID search UID 1:5",
            "UID\tSEARCH UID 1:5",
            " UID SEARCH UID 1:5",
            "SEARCH UID 1:5",
            "SEARCH ALL",
            "UID SORT (DATE) UTF-8 UID 1:5",
            "UID THREAD REFERENCES UTF-8 UID 1:5",
            "UID SEARCH UID 1:5 {5}",
            "UID SEARCH UID 1:5 {5+}",
            "UID SEARCH UID 1:5\u{7}",
            "UID SEARCH UID 1:5\u{e9}",
            "UID SEARCH UID 1:5\0",
        ] {
            assert!(parse(bad).is_err(), "{bad:?} must be refused");
        }
        assert_eq!(parse("UID SEARCH ALL"), Err(SEARCH_REFUSAL));
        assert_eq!(parse("UID SEARCH UID 1:5 NOT SEEN"), Err("UID number"));
    }

    // ---- step 6: the structure line (spec 06 section 5.1) ----

    /// The structure line of the attachments pass, without the tag.
    fn structure_line(lo: u32, hi: u32) -> String {
        format!("UID FETCH {lo}:{hi} {STRUCTURE_ITEMS}")
    }

    fn structure_line_text(set: &str) -> String {
        format!("UID FETCH {set} {STRUCTURE_ITEMS}")
    }

    #[test]
    fn the_exact_structure_line_is_accepted() {
        assert_eq!(
            structure_line(1, 20_000),
            "UID FETCH 1:20000 (UID BODYSTRUCTURE)"
        );
        for (lo, hi) in [(1, 20_000), (7, 7), (4_294_957_296, u32::MAX), (1, 100_000)] {
            assert_eq!(
                parse(&structure_line(lo, hi)),
                Ok(ReadOnlyCommand::UidFetchStructure {
                    range: range(lo, hi)
                })
            );
        }
        assert!(parse(&structure_line(1, 100_001)).is_err());
    }

    #[test]
    fn every_deviation_of_the_structure_line_is_refused() {
        let ok = structure_line(1, 50);
        assert!(parse(&ok).is_ok());
        let mut bad: Vec<String> = vec![
            // Items: spec 06 section 5.1, one row each.
            "UID FETCH 1:50 (BODYSTRUCTURE)".to_owned(),
            "UID FETCH 1:50 (BODYSTRUCTURE UID)".to_owned(),
            "UID FETCH 1:50 (UID BODYSTRUCTURE FLAGS)".to_owned(),
            "UID FETCH 1:50 (UID BODYSTRUCTURE X-GM-LABELS)".to_owned(),
            "UID FETCH 1:50 (UID BODY)".to_owned(),
            "UID FETCH 1:50 (UID BODY[])".to_owned(),
            "UID FETCH 1:50 (UID BODY.PEEK[])".to_owned(),
            "UID FETCH 1:50 (UID BODY.PEEK[1.MIME])".to_owned(),
            "UID FETCH 1:50 (UID BODYSTRUCTURE BODY.PEEK[1])".to_owned(),
            "UID FETCH 1:50 (UID BODYSTRUCTURE BODY[])".to_owned(),
            "UID FETCH 1:50 (UID BODYSTRUCTURE RFC822)".to_owned(),
            "UID FETCH 1:50 (UID BODYSTRUCTURE MODSEQ)".to_owned(),
            "UID FETCH 1:50 (UID RFC822)".to_owned(),
            "UID FETCH 1:50 (UID RFC822.TEXT)".to_owned(),
            "UID FETCH 1:50 (UID BODYSTRUCTURE) (CHANGEDSINCE 5)".to_owned(),
            "UID FETCH 1:50 (UID BODYSTRUCTURE) (VANISHED)".to_owned(),
            "UID FETCH 1:50 (UID  BODYSTRUCTURE)".to_owned(),
            "UID FETCH 1:50 (UID BODYSTRUCTURE )".to_owned(),
            "UID FETCH 1:50 ( UID BODYSTRUCTURE)".to_owned(),
            "UID FETCH 1:50 (uid bodystructure)".to_owned(),
            "UID FETCH 1:50 (UID BodyStructure)".to_owned(),
            "UID FETCH 1:50 UID BODYSTRUCTURE".to_owned(),
            "UID FETCH 1:50 (UID BODYSTRUCTURE) ".to_owned(),
            "UID FETCH 1:50 (UID BODYSTRUCTURE)<0.100>".to_owned(),
            "UID FETCH 1:50 (UID BODYSTRUCTURES)".to_owned(),
            "UID FETCH 1:50 (UID UID BODYSTRUCTURE)".to_owned(),
            "UID FETCH 1:50 (UID BODYSTRUCTURE BODYSTRUCTURE)".to_owned(),
            "UID FETCH 1:50  (UID BODYSTRUCTURE)".to_owned(),
            "UID FETCH 1:50".to_owned(),
            // The set: one lo:hi only.
            structure_line_text("1:*"),
            structure_line_text("*:5"),
            structure_line_text("*"),
            structure_line_text("1"),
            structure_line_text("1,2:5"),
            structure_line_text("1:5,7"),
            structure_line_text("0:5"),
            structure_line_text("5:1"),
            structure_line_text("01:5"),
            structure_line_text("1:100001"),
            structure_line_text("1: 5"),
            structure_line_text(""),
            // Verb, case and spacing.
            ok.to_ascii_lowercase(),
            ok.replace("UID FETCH", "uid fetch"),
            ok.replace("UID FETCH", "UID  FETCH"),
            ok.replace("UID FETCH", "FETCH"),
            ok.replace("UID FETCH", "UID STORE"),
            format!(" {ok}"),
            format!("{ok} {{5}}"),
            format!("{ok} {{5+}}"),
            format!("{ok}\t"),
            format!("{ok}\u{e9}"),
            format!("{ok}\0"),
        ];
        bad.push(ok.replace("1:50", "1:50 1:50"));
        for line in &bad {
            assert!(parse(line).is_err(), "{line:?} must be refused");
        }
        assert_eq!(
            parse("uid fetch 1:5 (UID BODYSTRUCTURE)"),
            Err("UID FETCH must be spelled in capitals")
        );
    }

    #[test]
    fn the_other_shapes_do_not_turn_into_the_structure_line() {
        assert!(matches!(
            parse(&fetch_line(1, 5)),
            Ok(ReadOnlyCommand::UidFetchHeaders { .. })
        ));
        assert!(matches!(
            parse(&changes_line(1, 5, 9)),
            Ok(ReadOnlyCommand::UidFetchChanges { .. })
        ));
        assert!(matches!(
            parse(&structure_line(1, 5)),
            Ok(ReadOnlyCommand::UidFetchStructure { .. })
        ));
    }

    proptest! {
        /// Any single-byte mutation, insertion or deletion of the structure line is refused, unless it only moves
        /// a number to another valid range (the re-encoded command is then the mutated text).
        #[test]
        fn mutated_structure_lines_are_refused_unless_they_are_the_same_shape(
            at in 0_usize..60,
            byte in 0x20_u8..0x7F,
            kind in 0_u8..3,
        ) {
            let line = structure_line(1, 5000);
            let mut bytes = line.clone().into_bytes();
            let at = at % bytes.len();
            match kind {
                0 => bytes[at] = byte,
                1 => bytes.insert(at, byte),
                _ => { bytes.remove(at); }
            }
            match ReadOnlyCommand::parse(&bytes) {
                Ok(command @ ReadOnlyCommand::UidFetchStructure { .. }) => {
                    prop_assert_eq!(
                        command.encode("T1"),
                        format!("T1 {}", String::from_utf8_lossy(&bytes))
                    );
                    prop_assert!(bytes.ends_with(STRUCTURE_ITEMS.as_bytes()));
                }
                Ok(other) => prop_assert!(false, "another command: {other:?}"),
                Err(_) => prop_assert!(bytes != line.as_bytes()),
            }
        }

        #[test]
        fn any_valid_structure_range_round_trips(lo in 1_u32..=u32::MAX, width in 0_u32..100_000) {
            let hi = lo.saturating_add(width);
            if let Some(range) = UidRange::new(lo, hi) {
                let command = ReadOnlyCommand::UidFetchStructure { range };
                let line = command.encode("A1");
                prop_assert_eq!(
                    ReadOnlyCommand::parse(line.split_once(' ').unwrap().1.as_bytes()),
                    Ok(command)
                );
            }
        }
    }

    proptest! {
        /// Any single-byte mutation, insertion or deletion of the changes line is refused, unless it only moves
        /// a number to another valid one (the re-encoded command is then the mutated text).
        #[test]
        fn mutated_changes_lines_are_refused_unless_they_are_the_same_shape(
            at in 0_usize..100,
            byte in 0x20_u8..0x7F,
            kind in 0_u8..3,
        ) {
            let line = changes_line(1, 5000, 1_464_065);
            let mut bytes = line.clone().into_bytes();
            let at = at % bytes.len();
            match kind {
                0 => bytes[at] = byte,
                1 => bytes.insert(at, byte),
                _ => { bytes.remove(at); }
            }
            match ReadOnlyCommand::parse(&bytes) {
                Ok(command @ ReadOnlyCommand::UidFetchChanges { .. }) => {
                    prop_assert_eq!(
                        command.encode("T1"),
                        format!("T1 {}", String::from_utf8_lossy(&bytes))
                    );
                    prop_assert!(bytes.windows(CHANGES_ITEMS.len()).any(|w| w == CHANGES_ITEMS.as_bytes()));
                }
                Ok(other) => prop_assert!(false, "another command: {other:?}"),
                Err(_) => prop_assert!(bytes != line.as_bytes()),
            }
        }

        /// The same for the search line.
        #[test]
        fn mutated_search_lines_are_refused_unless_they_are_the_same_shape(
            at in 0_usize..40,
            byte in 0x20_u8..0x7F,
            kind in 0_u8..3,
        ) {
            let line = search_line(1, 5000);
            let mut bytes = line.clone().into_bytes();
            let at = at % bytes.len();
            match kind {
                0 => bytes[at] = byte,
                1 => bytes.insert(at, byte),
                _ => { bytes.remove(at); }
            }
            match ReadOnlyCommand::parse(&bytes) {
                Ok(command @ ReadOnlyCommand::UidSearchRange { .. }) => {
                    prop_assert_eq!(
                        command.encode("T1"),
                        format!("T1 {}", String::from_utf8_lossy(&bytes))
                    );
                    prop_assert!(bytes.starts_with(b"UID SEARCH UID "));
                }
                Ok(other) => prop_assert!(false, "another command: {other:?}"),
                Err(_) => prop_assert!(bytes != line.as_bytes()),
            }
        }

        #[test]
        fn any_valid_changes_and_search_range_round_trips(
            lo in 1_u32..=u32::MAX,
            width in 0_u32..100_000,
            since in 1_u64..=MAX_HIGHEST_MODSEQ,
        ) {
            let hi = lo.saturating_add(width);
            if let Some(range) = UidRange::new(lo, hi) {
                let command = ReadOnlyCommand::UidFetchChanges { range, since };
                let line = command.encode("A1");
                prop_assert_eq!(
                    ReadOnlyCommand::parse(line.split_once(' ').unwrap().1.as_bytes()),
                    Ok(command)
                );
                let command = ReadOnlyCommand::UidSearchRange { range };
                let line = command.encode("A1");
                let parsed = ReadOnlyCommand::parse(line.split_once(' ').unwrap().1.as_bytes());
                if hi - lo < SEARCH_WINDOW_UIDS {
                    prop_assert_eq!(parsed, Ok(command));
                } else {
                    prop_assert!(parsed.is_err());
                }
            }
        }
    }

    proptest! {
        /// Any single-byte mutation, insertion or deletion of the exact line is refused, except the changes of
        /// the range digits that give another valid range.
        #[test]
        fn mutated_scan_lines_are_refused_unless_they_are_the_same_command(
            at in 0_usize..140,
            byte in 0x20_u8..0x7F,
            kind in 0_u8..3,
        ) {
            let line = fetch_line(1, 5000);
            let mut bytes = line.clone().into_bytes();
            let at = at % bytes.len();
            match kind {
                0 => bytes[at] = byte,
                1 => bytes.insert(at, byte),
                _ => { bytes.remove(at); }
            }
            let result = ReadOnlyCommand::parse(&bytes);
            if bytes == line.as_bytes() {
                prop_assert!(result.is_ok());
            } else if let Ok(ReadOnlyCommand::UidFetchHeaders { range }) = result {
                // Only the range may differ; the re-encoded command is the mutated text.
                let again = ReadOnlyCommand::UidFetchHeaders { range }.encode("T1");
                prop_assert_eq!(again, format!("T1 {}", String::from_utf8_lossy(&bytes)));
                prop_assert!(bytes.ends_with(FETCH_ITEMS.as_bytes()));
            } else {
                prop_assert!(result.is_err());
            }
        }

        #[test]
        fn any_valid_range_round_trips(lo in 1_u32..=u32::MAX, width in 0_u32..100_000) {
            let hi = lo.saturating_add(width);
            if let Some(range) = UidRange::new(lo, hi) {
                let command = ReadOnlyCommand::UidFetchHeaders { range };
                let line = command.encode("A1");
                let rest = line.split_once(' ').unwrap().1;
                prop_assert_eq!(ReadOnlyCommand::parse(rest.as_bytes()), Ok(command));
            }
        }

        #[test]
        fn random_text_after_uid_never_parses_as_anything_but_the_four_reads(tail in "[ -~]{0,160}") {
            let line = format!("UID {tail}");
            if let Ok(command) = ReadOnlyCommand::parse(line.as_bytes()) {
                match command {
                    ReadOnlyCommand::UidFetchHeaders { .. } => prop_assert!(line.ends_with(FETCH_ITEMS)),
                    ReadOnlyCommand::UidFetchChanges { .. } => prop_assert!(line.contains(CHANGES_ITEMS)),
                    ReadOnlyCommand::UidSearchRange { .. } => prop_assert!(line.starts_with("UID SEARCH UID ")),
                    ReadOnlyCommand::UidFetchStructure { .. } => prop_assert!(line.ends_with(STRUCTURE_ITEMS)),
                    other => prop_assert!(false, "unexpected {other:?}"),
                }
            }
        }

        #[test]
        fn any_mailbox_name_round_trips_or_is_refused_cleanly(name in "[ -~]{1,40}") {
            let command = ReadOnlyCommand::Examine { mailbox: name, condstore: false };
            let line = command.encode("T1");
            let rest = line.split_once(' ').unwrap().1;
            prop_assert_eq!(ReadOnlyCommand::parse(rest.as_bytes()), Ok(command));
        }

        #[test]
        fn parse_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..200)) {
            let _ = ReadOnlyCommand::parse(&bytes);
        }
    }

    #[test]
    fn the_ids_read_has_one_exact_shape() {
        let good = "UID FETCH 5,9:12,40 (UID X-GM-MSGID FLAGS)";
        assert_eq!(
            parse(good),
            Ok(ReadOnlyCommand::UidFetchIds {
                set: UidSet::from_sorted(&[5, 9, 10, 11, 12, 40]).unwrap()
            })
        );
        let over_cap = format!("UID FETCH 1:501 {IDS_ITEMS}");
        let long_set = (1..=501)
            .map(|n| (n * 2).to_string())
            .collect::<Vec<_>>()
            .join(",");
        for line in [
            "UID FETCH 5 (UID X-GM-MSGID)",
            "UID FETCH 5 (UID FLAGS X-GM-MSGID)",
            "UID FETCH 5 (UID X-GM-MSGID FLAGS X-GM-LABELS)",
            "UID FETCH 5 (UID X-GM-MSGID FLAGS BODY.PEEK[])",
            "UID FETCH 5 (UID X-GM-MSGID FLAGS) (CHANGEDSINCE 5)",
            "UID FETCH 5 (UID X-GM-MSGID FLAGS) ",
            "UID FETCH 5 (uid x-gm-msgid flags)",
            "UID FETCH 5 UID X-GM-MSGID FLAGS",
            "UID FETCH 1:* (UID X-GM-MSGID FLAGS)",
            "UID FETCH * (UID X-GM-MSGID FLAGS)",
            "UID FETCH 9,5 (UID X-GM-MSGID FLAGS)",
            "UID FETCH 5,5 (UID X-GM-MSGID FLAGS)",
            "UID FETCH 1:5,3:8 (UID X-GM-MSGID FLAGS)",
            "UID FETCH 1,2 (UID X-GM-MSGID FLAGS)",
            "UID FETCH 01 (UID X-GM-MSGID FLAGS)",
            "UID FETCH 0 (UID X-GM-MSGID FLAGS)",
            "UID FETCH 5: (UID X-GM-MSGID FLAGS)",
            "UID FETCH  (UID X-GM-MSGID FLAGS)",
            "UID FETCH 5,  (UID X-GM-MSGID FLAGS)",
            "uid fetch 5 (UID X-GM-MSGID FLAGS)",
            "UID fetch 5 (UID X-GM-MSGID FLAGS)",
            "FETCH 5 (UID X-GM-MSGID FLAGS)",
            "UID FETCH 5 (UID X-GM-MSGID FLAGS) {9}",
            "UID FETCH 5\t(UID X-GM-MSGID FLAGS)",
            "UID FETCH 5 (UID X-GM-MSGID FLAGS)\0",
            over_cap.as_str(),
        ] {
            assert!(parse(line).is_err(), "{line:?} must be refused");
        }
        assert!(parse(&format!("UID FETCH {long_set} {IDS_ITEMS}")).is_err());
        // The five lines of the grammar still do not accept each other's items.
        assert!(parse("UID FETCH 1:5 (UID X-GM-MSGID FLAGS)").is_ok());
        assert!(parse("UID FETCH 1:5 (UID FLAGS X-GM-LABELS)").is_err());
    }

    #[test]
    fn the_read_only_grammar_still_refuses_the_two_trash_lines() {
        for line in [
            "SELECT \"[Gmail]/All Mail\"",
            "SELECT \"INBOX\"",
            "UID MOVE 5 \"[Gmail]/Trash\"",
            "UID MOVE 5,9:12 \"[Gmail]/Trash\"",
            "uid move 5 \"[Gmail]/Trash\"",
            "MOVE 5 \"[Gmail]/Trash\"",
        ] {
            assert!(parse(line).is_err(), "{line:?}");
        }
    }

    proptest! {
        #[test]
        fn ids_lines_round_trip_for_any_canonical_set(
            uids in prop::collection::btree_set(1_u32..=u32::MAX, 1..=500)
        ) {
            let uids: Vec<u32> = uids.into_iter().collect();
            let command = ReadOnlyCommand::UidFetchIds { set: UidSet::from_sorted(&uids).unwrap() };
            let line = command.encode("A0007");
            let (_, rest) = line.split_once(' ').unwrap();
            prop_assert_eq!(ReadOnlyCommand::parse(rest.as_bytes()), Ok(command));
        }
    }
}
