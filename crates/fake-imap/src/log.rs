//! The command log and the HTTP request log (spec 03 section 11.3).

use std::collections::{BTreeMap, BTreeSet};

use crate::config::TrashMoveMode;
use crate::imap::parser::Token;

/// Most entries each log keeps (spec 03 section 11.3). Past it, only commands that are not read-only are
/// still recorded (up to `OFFENDING_EXTRA`), so `assert_read_only` stays exact.
pub(crate) const MAX_LOG_ENTRIES: usize = 100_000;
/// Extra room for non-read-only commands once the log is full.
const OFFENDING_EXTRA: usize = 1_000;
/// Bytes of a logged command line.
pub(crate) const MAX_LOGGED_LINE: usize = 4096;
/// Bytes of a logged verb.
const MAX_LOGGED_VERB: usize = 32;
/// Bytes of a logged tag.
const MAX_LOGGED_TAG: usize = 32;
/// The placeholder that replaces SASL data and passwords in a logged line.
const ELIDED: &str = "<elided>";

/// How a logged IMAP command is classified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandClass {
    /// A read-only command (`CAPABILITY`, `LIST`, `EXAMINE`, `STATUS`, `NOOP`, `LOGOUT`, `FETCH` with `PEEK`...).
    Read,
    /// `AUTHENTICATE`.
    Auth,
    /// A command that changes the mailbox or the account (`SELECT STORE COPY MOVE EXPUNGE CLOSE CREATE DELETE
    /// RENAME APPEND UNSELECT SUBSCRIBE UNSUBSCRIBE SETQUOTA SETMETADATA LOGIN`).
    Write,
    /// A `FETCH` item that sets `\Seen` (`BODY[`, `RFC822`, `RFC822.TEXT` without `.PEEK`).
    SetsSeen,
    /// Any other verb, and any line that did not parse as a command.
    Unknown,
}

/// One IMAP command as the server parsed it, before dispatch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoggedCommand {
    /// Connection number (from 1, in accept order).
    pub conn: u32,
    /// The client's tag (printable ASCII, cut at 32 bytes; empty when the line had none).
    pub tag: String,
    /// The verb (`"UID FETCH"`, `"AUTHENTICATE"`), uppercased; empty when the line did not parse.
    pub verb: String,
    /// The line, sanitized (printable ASCII only), with literals and SASL data elided, at most 4 KiB.
    pub line: String,
    /// The classification.
    pub class: CommandClass,
}

/// How an `AUTHENTICATE PLAIN` attempt ended (spec 09 D9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthOutcome {
    /// Accepted: `OK`.
    Accepted,
    /// Refused: the password or the user was wrong, or a fault refused it.
    Refused,
    /// The client sent `*` instead of a response.
    Cancelled,
    /// The response line was longer than the fake reads.
    TooLong,
    /// The connection closed before the response arrived.
    Closed,
}

/// One `AUTHENTICATE PLAIN` attempt, as the fake saw it. **The password is never kept**: only the decoded user
/// (the authentication identity) and facts about the exchange.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthRecord {
    /// Connection number, as in `LoggedCommand`.
    pub conn: u32,
    /// The decoded user of the response (printable ASCII, cut at 256 bytes); empty when it did not decode.
    pub user: String,
    /// Whether this connection had read a `CAPABILITY` answer that announced `AUTH=PLAIN` before the attempt.
    pub announced: bool,
    /// Whether the client sent the response on the command line (SASL-IR) instead of after a `+`.
    pub initial_response: bool,
    /// How many response lines the client sent (1 for the continuation form; 2 after `Fault::PlainTwoChallenges`).
    pub response_lines: u32,
    /// How it ended.
    pub outcome: AuthOutcome,
}

/// Most bytes of a decoded user kept in an `AuthRecord`.
const MAX_AUTH_USER: usize = 256;

/// The HTTP parameters whose value is never kept.
const SECRET_PARAMS: [&str; 6] = [
    "code",
    "token",
    "refresh_token",
    "client_secret",
    "code_verifier",
    "state",
];
/// The HTTP parameters whose value is public protocol data and is kept in `LoggedRequest::values`.
const PUBLIC_PARAMS: [&str; 10] = [
    "client_id",
    "response_type",
    "scope",
    "redirect_uri",
    "code_challenge_method",
    "access_type",
    "prompt",
    "login_hint",
    "grant_type",
    "code_challenge",
];
/// Bytes of a kept parameter value.
const MAX_LOGGED_VALUE: usize = 512;

/// One HTTP request to the fake OAuth endpoints: method, path, status and a whitelist of parameters. Values
/// of `code`, `token`, `refresh_token`, `client_secret`, `code_verifier` and `state` are never kept; the
/// value of any parameter outside the public list is not kept either.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoggedRequest {
    /// The HTTP method.
    pub method: String,
    /// The request path, without the query.
    pub path: String,
    /// The status the fake answered (0: the request did not parse and the connection was closed).
    pub status: u16,
    /// The names of the parameters that were present (query and form body, whitelisted names only).
    pub params: Vec<String>,
    /// `(name, value)` of the public parameters (`client_id`, `scope`, `redirect_uri`,
    /// `code_challenge_method`, `grant_type`...), values cut at 512 bytes.
    pub values: Vec<(String, String)>,
}

impl LoggedRequest {
    /// The kept value of a public parameter, if the request had it.
    pub fn value(&self, name: &str) -> Option<&str> {
        self.values
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// Whether the request carried a parameter of this name.
    pub fn has_param(&self, name: &str) -> bool {
        self.params.iter().any(|p| p == name)
    }

    /// Builds an entry from the raw pairs of a query and a form body: keeps whitelisted names and public
    /// values only.
    pub(crate) fn new(
        method: &str,
        path: &str,
        status: u16,
        pairs: &[(String, String)],
    ) -> LoggedRequest {
        let mut names = BTreeSet::new();
        let mut values = Vec::new();
        for (name, value) in pairs {
            let known =
                SECRET_PARAMS.contains(&name.as_str()) || PUBLIC_PARAMS.contains(&name.as_str());
            if !known {
                continue;
            }
            names.insert(name.clone());
            if PUBLIC_PARAMS.contains(&name.as_str()) {
                values.push((name.clone(), sanitize(value, MAX_LOGGED_VALUE)));
            }
        }
        LoggedRequest {
            method: sanitize(method, MAX_LOGGED_VERB),
            path: sanitize(path, 256),
            status,
            params: names.into_iter().collect(),
            values,
        }
    }
}

/// Keeps printable ASCII, turns every other character into `?`, and cuts at `max` bytes.
pub(crate) fn sanitize(text: &str, max: usize) -> String {
    text.chars()
        .map(|c| if (' '..='~').contains(&c) { c } else { '?' })
        .take(max)
        .collect()
}

/// How a `UID FETCH` ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchStatus {
    /// Every message was sent and the tagged `OK` followed.
    Completed,
    /// Answered `NO [THROTTLED]`.
    Throttled,
    /// Refused with `BAD`: the item list is not the scan list, or the sequence set did not parse.
    Refused,
    /// The connection ended before the answer was complete (a fault, or the client left).
    Interrupted,
}

/// Which of the fake's three `UID FETCH` shapes a record is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchKind {
    /// The scan: headers of the messages (spec 04 section 5.1), also any item list that is not the changes one.
    Headers,
    /// The sync: `(UID FLAGS X-GM-LABELS) (CHANGEDSINCE since)` (spec 05 section 5.1). `since` is the value the
    /// client wrote (0 when it did not parse).
    Changes {
        /// The modifier's value.
        since: u64,
    },
    /// The attachments pass: `(UID BODYSTRUCTURE)` (spec 06 section 5.1). Only an exact line is logged with this
    /// kind; any other list that mentions `BODYSTRUCTURE` is `Headers` with `items_exact: false`.
    Structure,
    /// The Trash move's verification and observation: `(UID X-GM-MSGID FLAGS)` over one canonical set of at most 500
    /// UIDs (spec 07 section 5.1). Only an exact line is logged with this kind; any other list stays `Headers`
    /// with `items_exact: false`. `lo` and `hi` are the lowest and highest UID of the set.
    Ids,
}

/// A point in the order of the logged commands (`FakeGmail::log_mark`): the oracle of the Trash move can ask that no
/// write happened before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct LogMark(u64);

/// How a `UID MOVE` ended, as the fake saw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MoveAnswer {
    /// Answered `OK` after moving this many messages (0 when every UID of the set was already gone).
    Ok {
        /// Messages that left All Mail for Trash.
        moved: u32,
    },
    /// A tagged `NO` (a fault, a refused source or destination, a set over 500 UIDs, a read-only mailbox).
    No,
    /// A tagged `BAD` (a malformed command, no mailbox selected, `MoveBad`, or no `MOVE` capability).
    Bad,
    /// `NO [THROTTLED]`: nothing moved.
    Throttled,
    /// The connection was dropped before the move was applied.
    DroppedBefore,
    /// The move was applied (this many messages) and the connection dropped before the tagged answer.
    DroppedAfter {
        /// Messages that left All Mail for Trash.
        moved: u32,
    },
    /// The connection ended before the answer (the client left, a write failed).
    Interrupted,
}

/// One `UID MOVE` the fake received, whatever it answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveRecord {
    /// Connection number, as in `LoggedCommand`.
    pub conn: u32,
    /// The client's tag.
    pub tag: String,
    /// Position in the order of logged commands (compare with `LogMark`).
    pub at: u64,
    /// The decoded name of the mailbox the connection had selected, `None` when it had none (or only examined).
    pub selected: Option<String>,
    /// Whether that mailbox is the `\All` one.
    pub selected_is_all: bool,
    /// Whether the line was exactly `UID MOVE <set> <destination>` (two plain arguments, nothing else).
    pub well_formed: bool,
    /// The set as the client wrote it.
    pub set: String,
    /// Whether the set parsed (a malformed set has no UIDs).
    pub set_valid: bool,
    /// Whether the set is the canonical form (ascending, disjoint, not adjacent, no `*`, no `a:a`).
    pub set_canonical: bool,
    /// How many UIDs the set covers (existing or not), saturated at `u32::MAX`.
    pub requested: u32,
    /// The UIDs of the set, ascending; empty when the set is invalid or covers over 500.
    pub uids: Vec<u32>,
    /// The destination as the client wrote it.
    pub destination: String,
    /// Whether the destination is the `\Trash` mailbox of the account.
    pub destination_is_trash: bool,
    /// The UIDs that really left All Mail, ascending.
    pub moved: Vec<u32>,
    /// How it ended.
    pub answer: MoveAnswer,
}

/// One `SELECT` the fake received on a trash-enabled fake.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectRecord {
    /// Connection number, as in `LoggedCommand`.
    pub conn: u32,
    /// The client's tag.
    pub tag: String,
    /// Position in the order of logged commands (compare with `LogMark`).
    pub at: u64,
    /// Whether the line was exactly `SELECT <mailbox>` (one plain argument, no `(CONDSTORE)` or other option).
    pub parsed: bool,
    /// The mailbox name as the client wrote it; for a line that did not parse, the text after the verb, cut at
    /// 256 bytes and escaped.
    pub requested: String,
    /// Whether it named an existing selectable mailbox (the connection then has it selected).
    pub accepted: bool,
    /// Whether that mailbox is the `\All` one.
    pub is_all: bool,
}

/// What the oracle of the Trash move lets the client do (`FakeGmail::assert_trash_moves_only`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrashAllowed {
    /// The UIDs of All Mail the client may name in a `UID MOVE`: the ones the user confirmed.
    pub confirmed_uids: Vec<u32>,
    /// When set, no `SELECT` and no `UID MOVE` may have happened before this mark (the instant of the first
    /// confirmed apply: the test takes it with `FakeGmail::log_mark`).
    pub confirmed_at: Option<LogMark>,
}

impl TrashAllowed {
    /// Allows these UIDs, with no time condition.
    pub fn new(confirmed_uids: impl Into<Vec<u32>>) -> TrashAllowed {
        TrashAllowed {
            confirmed_uids: confirmed_uids.into(),
            confirmed_at: None,
        }
    }

    /// Adds the time condition.
    #[must_use]
    pub fn confirmed_at(mut self, mark: LogMark) -> TrashAllowed {
        self.confirmed_at = Some(mark);
        self
    }
}

/// Most `UID MOVE` and `SELECT` records kept; past it a record is counted as lost and the oracle fails.
const MAX_WRITE_RECORDS: usize = 100_000;
/// Most UIDs one `UID MOVE` may name (the client's `UidSet` bound).
pub(crate) const MAX_MOVE_UIDS: u32 = 500;

/// One `UID FETCH` the fake received on an `EXAMINE`d connection (the ones it would serve).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchRecord {
    /// Connection number, as in `LoggedCommand`.
    pub conn: u32,
    /// The client's tag.
    pub tag: String,
    /// Lowest UID of the sequence set (0 when the set did not parse).
    pub lo: u32,
    /// Highest UID of the sequence set (`*` is `UIDNEXT - 1`; 0 when the set did not parse).
    pub hi: u32,
    /// Whether the whole command is byte for byte one of the three lines the fake serves: the scan list (spec 04
    /// section 5.1), the changes list with exactly one `(CHANGEDSINCE n)` modifier, `n` canonical in
    /// `1..=2^53-1`, over one `lo:hi` of at most 100,000 UIDs (spec 05 I17), or `(UID BODYSTRUCTURE)` over one
    /// canonical `lo:hi` of at most 100,000 UIDs (spec 06 I24), in this order, with this case.
    pub items_exact: bool,
    /// Which shape the client attempted.
    pub kind: FetchKind,
    /// Whether an item sets `\Seen` (`BODY[`, `BINARY[`, `RFC822`, `RFC822.TEXT` without `.PEEK`).
    pub sets_seen: bool,
    /// Messages completely sent.
    pub messages_sent: u32,
    /// Bytes written for this command (the tagged line included).
    pub bytes: u64,
    /// How it ended.
    pub status: FetchStatus,
}

/// One `UID SEARCH` (or bare `SEARCH`) the fake received on an `EXAMINE`d connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchRecord {
    /// Connection number, as in `LoggedCommand`.
    pub conn: u32,
    /// The client's tag.
    pub tag: String,
    /// Lowest UID of the window (0 when the command was not exact).
    pub lo: u32,
    /// Highest UID of the window (0 when the command was not exact).
    pub hi: u32,
    /// UIDs written in the answer (before any poison made them wrong).
    pub uids_sent: u32,
    /// Bytes written for this command (the tagged line included).
    pub bytes: u64,
    /// Whether the command is byte for byte `UID SEARCH UID lo:hi` with `1 <= lo <= hi` and at most 20,000 UIDs
    /// (spec 05 I17). Any other criterion, `ALL` and `RETURN` included, is `false`, and fails `assert_read_only`.
    pub criteria_exact: bool,
    /// How it ended.
    pub status: FetchStatus,
}

/// Most `UID FETCH` records kept; past it only inexact ones are still recorded (up to `OFFENDING_EXTRA`).
const MAX_FETCH_RECORDS: usize = 100_000;
/// Most `UID SEARCH` records kept, with the same rule.
const MAX_SEARCH_RECORDS: usize = 100_000;

/// The bounded command log.
#[derive(Debug, Default)]
pub(crate) struct CommandLog {
    entries: Vec<LoggedCommand>,
    fetches: Vec<FetchRecord>,
    searches: Vec<SearchRecord>,
    /// Exact search records not stored because the list was full.
    searches_dropped: u64,
    /// Inexact search records not stored (even the extra room was full).
    searches_lost_offending: u64,
    /// Exact fetch records not stored because the list was full.
    fetches_dropped: u64,
    /// Inexact fetch records not stored (even the extra room was full).
    fetches_lost_offending: u64,
    /// Read-only entries not stored because the log was full.
    dropped: u64,
    /// Non-read-only entries not stored (even the extra room was full).
    lost_offending: u64,
    /// Commands logged so far, kept or not (the next one gets this as its position).
    pushed: u64,
    moves: Vec<MoveRecord>,
    selects: Vec<SelectRecord>,
    /// `UID MOVE` and `SELECT` records not stored because their lists were full.
    writes_lost: u64,
    auths: Vec<AuthRecord>,
}

impl CommandLog {
    /// Records a command. Output: its position in the order of logged commands.
    pub(crate) fn push(&mut self, entry: LoggedCommand) -> u64 {
        let position = self.pushed;
        self.pushed += 1;
        let offending = !matches!(entry.class, CommandClass::Read | CommandClass::Auth);
        let room = if offending {
            MAX_LOG_ENTRIES + OFFENDING_EXTRA
        } else {
            MAX_LOG_ENTRIES
        };
        if self.entries.len() < room {
            self.entries.push(entry);
        } else if offending {
            self.lost_offending += 1;
        } else {
            self.dropped += 1;
        }
        position
    }

    /// The mark of "now": every command logged from now on is at or after it.
    pub(crate) fn mark(&self) -> LogMark {
        LogMark(self.pushed)
    }

    /// Records the start of a `UID MOVE`. Output: its index for `finish_move`, `None` when it was not kept.
    pub(crate) fn begin_move(&mut self, record: MoveRecord) -> Option<usize> {
        if self.moves.len() < MAX_WRITE_RECORDS {
            self.moves.push(record);
            Some(self.moves.len() - 1)
        } else {
            self.writes_lost += 1;
            None
        }
    }

    /// Completes a move record with the UIDs that left and how it ended.
    pub(crate) fn finish_move(
        &mut self,
        index: Option<usize>,
        moved: Vec<u32>,
        answer: MoveAnswer,
    ) {
        if let Some(record) = index.and_then(|i| self.moves.get_mut(i)) {
            record.moved = moved;
            record.answer = answer;
        }
    }

    /// A copy of the move records, in order of arrival.
    pub(crate) fn move_records(&self) -> Vec<MoveRecord> {
        self.moves.clone()
    }

    /// Records a `SELECT`.
    pub(crate) fn add_select(&mut self, record: SelectRecord) {
        if self.selects.len() < MAX_WRITE_RECORDS {
            self.selects.push(record);
        } else {
            self.writes_lost += 1;
        }
    }

    /// A copy of the select records, in order of arrival.
    pub(crate) fn select_records(&self) -> Vec<SelectRecord> {
        self.selects.clone()
    }

    /// Records an `AUTHENTICATE PLAIN` attempt (bounded: the first `MAX_WRITE_RECORDS` stay).
    pub(crate) fn add_auth(&mut self, mut record: AuthRecord) {
        record.user = sanitize(&record.user, MAX_AUTH_USER);
        if self.auths.len() < MAX_WRITE_RECORDS {
            self.auths.push(record);
        } else {
            self.writes_lost += 1;
        }
    }

    /// A copy of the `AUTHENTICATE PLAIN` records, in order.
    pub(crate) fn auth_records(&self) -> Vec<AuthRecord> {
        self.auths.clone()
    }

    /// Number of `AUTHENTICATE` commands of any mechanism that were logged.
    pub(crate) fn authenticate_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|c| c.verb == "AUTHENTICATE")
            .count()
    }

    /// Panics when a `secret` (plain, or base64 of it, or base64 of `\0user\0secret` for a recorded user) appears
    /// in a logged command line or an auth record.
    pub(crate) fn assert_secret_not_logged(&self, secret: &str) {
        use base64::Engine as _;
        use base64::engine::general_purpose::STANDARD;
        assert!(!secret.is_empty(), "an empty secret proves nothing");
        let mut needles = vec![secret.to_owned(), STANDARD.encode(secret)];
        for record in &self.auths {
            for authz in ["", record.user.as_str()] {
                needles.push(STANDARD.encode(format!("{authz}\0{}\0{secret}", record.user)));
            }
        }
        let mut haystacks: Vec<String> = self
            .entries
            .iter()
            .map(|c| format!("{} {} {}", c.tag, c.verb, c.line))
            .collect();
        haystacks.extend(self.auths.iter().map(|r| format!("{r:?}")));
        for text in &haystacks {
            for needle in &needles {
                assert!(
                    !text.contains(needle.as_str()),
                    "the secret reached the fake's log: {}",
                    sanitize(text, 120)
                );
            }
        }
    }

    /// Panics when an `AUTHENTICATE PLAIN` attempt was made on a connection that had not read an `AUTH=PLAIN`
    /// announcement (spec 09 I60).
    pub(crate) fn assert_plain_only_after_capability(&self) {
        let blind: Vec<&AuthRecord> = self.auths.iter().filter(|r| !r.announced).collect();
        assert!(
            blind.is_empty(),
            "the client sent AUTHENTICATE PLAIN without an announced AUTH=PLAIN: {blind:#?}"
        );
    }

    /// Panics when a PLAIN response travelled on the command line (SASL-IR) instead of after a `+`.
    pub(crate) fn assert_plain_continuation_only(&self) {
        let inline: Vec<&AuthRecord> = self.auths.iter().filter(|r| r.initial_response).collect();
        assert!(
            inline.is_empty(),
            "the client sent a PLAIN response on the command line: {inline:#?}"
        );
    }

    /// A copy of the entries, in order.
    pub(crate) fn entries(&self) -> Vec<LoggedCommand> {
        self.entries.clone()
    }

    /// Records the start of a `UID FETCH`. Output: its index for `finish_fetch`, `None` when it was not kept.
    pub(crate) fn begin_fetch(&mut self, record: FetchRecord) -> Option<usize> {
        let offending = !record.items_exact || record.sets_seen;
        let room = if offending {
            MAX_FETCH_RECORDS + OFFENDING_EXTRA
        } else {
            MAX_FETCH_RECORDS
        };
        if self.fetches.len() < room {
            self.fetches.push(record);
            Some(self.fetches.len() - 1)
        } else {
            if offending {
                self.fetches_lost_offending += 1;
            } else {
                self.fetches_dropped += 1;
            }
            None
        }
    }

    /// Completes a record with what was sent and how it ended.
    pub(crate) fn finish_fetch(
        &mut self,
        index: Option<usize>,
        messages_sent: u32,
        bytes: u64,
        status: FetchStatus,
    ) {
        if let Some(record) = index.and_then(|i| self.fetches.get_mut(i)) {
            record.messages_sent = messages_sent;
            record.bytes = bytes;
            record.status = status;
        }
    }

    /// A copy of the fetch records, in order of arrival.
    pub(crate) fn fetch_records(&self) -> Vec<FetchRecord> {
        self.fetches.clone()
    }

    /// Records the start of a `UID SEARCH`. Output: its index for `finish_search`, `None` when it was not kept.
    pub(crate) fn begin_search(&mut self, record: SearchRecord) -> Option<usize> {
        let room = if record.criteria_exact {
            MAX_SEARCH_RECORDS
        } else {
            MAX_SEARCH_RECORDS + OFFENDING_EXTRA
        };
        if self.searches.len() < room {
            self.searches.push(record);
            Some(self.searches.len() - 1)
        } else {
            if record.criteria_exact {
                self.searches_dropped += 1;
            } else {
                self.searches_lost_offending += 1;
            }
            None
        }
    }

    /// Completes a search record with what was sent and how it ended.
    pub(crate) fn finish_search(
        &mut self,
        index: Option<usize>,
        uids_sent: u32,
        bytes: u64,
        status: FetchStatus,
    ) {
        if let Some(record) = index.and_then(|i| self.searches.get_mut(i)) {
            record.uids_sent = uids_sent;
            record.bytes = bytes;
            record.status = status;
        }
    }

    /// A copy of the search records, in order of arrival.
    pub(crate) fn search_records(&self) -> Vec<SearchRecord> {
        self.searches.clone()
    }

    /// Panics when two `UID FETCH` commands with the exact item list asked for overlapping UID ranges (the
    /// same range twice, or two connections on the same UIDs), or when the log is too full to say.
    pub(crate) fn assert_ranges_disjoint(&self) {
        assert!(
            self.fetches_dropped == 0 && self.fetches_lost_offending == 0,
            "the fetch log overflowed ({} dropped): disjointness cannot be proven",
            self.fetches_dropped + self.fetches_lost_offending
        );
        // Only header fetches: a sync's changes windows legitimately cover ranges the scan fetched.
        let mut ranges: Vec<&FetchRecord> = self
            .fetches
            .iter()
            .filter(|f| f.items_exact && f.kind == FetchKind::Headers)
            .collect();
        ranges.sort_by_key(|f| (f.lo, f.hi));
        for pair in ranges.windows(2) {
            if let [a, b] = pair {
                assert!(
                    a.hi < b.lo,
                    "UID ranges requested twice or overlapping: conn {} {}:{} and conn {} {}:{}",
                    a.conn,
                    a.lo,
                    a.hi,
                    b.conn,
                    b.lo,
                    b.hi
                );
            }
        }
    }

    /// Panics when a `UID FETCH` could have read message bytes: any fetch record that is not one of the three
    /// exact lines (so any `BODY[...]`, `BODY.PEEK[...]`, `BINARY[...]`, `RFC822*`, second item or modifier
    /// outside them), or a logged fetch line with such a token that is not the scan's header line. The scan's
    /// own `BODY.PEEK[HEADER.FIELDS (FROM TO DATE)]` (step 4) stays allowed: it reads three header fields, and a
    /// pass test runs after a scan.
    pub(crate) fn assert_no_body_bytes(&self) {
        let scan_line = format!("({})", crate::imap::fetch::SCAN_ITEMS.join(" "));
        let offending: Vec<&LoggedCommand> = self
            .entries
            .iter()
            .filter(|c| matches!(c.verb.as_str(), "UID FETCH" | "FETCH"))
            .filter(|c| {
                let up = c.line.to_ascii_uppercase();
                let has_body = ["BODY[", "BODY.PEEK[", "BINARY", "RFC822"]
                    .iter()
                    .any(|t| up.contains(t));
                has_body && !c.line.ends_with(&scan_line)
            })
            .collect();
        let inexact: Vec<&FetchRecord> = self.fetches.iter().filter(|f| !f.items_exact).collect();
        assert!(
            offending.is_empty()
                && inexact.is_empty()
                && self.lost_offending == 0
                && self.fetches_lost_offending == 0,
            "the client asked for message bytes: {offending:#?} {inexact:#?}"
        );
    }

    /// Panics, listing the offending commands, when a command that is neither `Read` nor `Auth` was logged.
    pub(crate) fn assert_read_only(&self) {
        let offending: Vec<&LoggedCommand> = self
            .entries
            .iter()
            .filter(|c| !matches!(c.class, CommandClass::Read | CommandClass::Auth))
            .collect();
        assert!(
            offending.is_empty() && self.lost_offending == 0,
            "the client sent commands that are not read-only ({} more not kept): {offending:#?}",
            self.lost_offending
        );
        let bad_fetches: Vec<&FetchRecord> = self
            .fetches
            .iter()
            .filter(|f| !f.items_exact || f.sets_seen)
            .collect();
        assert!(
            bad_fetches.is_empty() && self.fetches_lost_offending == 0,
            "the client sent UID FETCH commands that are not exactly the scan line, the changes line or the structure line, or that set the seen flag ({} more not kept): {bad_fetches:#?}",
            self.fetches_lost_offending
        );
        let bad_searches: Vec<&SearchRecord> =
            self.searches.iter().filter(|s| !s.criteria_exact).collect();
        assert!(
            bad_searches.is_empty() && self.searches_lost_offending == 0,
            "the client sent SEARCH commands that are not exactly UID SEARCH UID lo:hi ({} more not kept): {bad_searches:#?}",
            self.searches_lost_offending
        );
    }

    /// Panics, listing every violation, unless the log shows only what the Trash move may do (spec 07 section 12):
    /// reads of the read-only grammar, `SELECT` of `\All` at most once per connection, and `UID MOVE` to `\Trash`
    /// from a selected `\All` of UIDs inside `allowed` (a canonical set of at most 500), none of it before
    /// `allowed.confirmed_at`, and no `MOVE` at all on a fake that advertised none. Any other write (`STORE`, `COPY`,
    /// `EXPUNGE`, `CLOSE`, `UNSELECT`, `DELETE`, `CREATE`, `RENAME`, `APPEND`, a `SELECT` of another mailbox...) is a
    /// violation, and so is a log too full to say.
    pub(crate) fn assert_trash_moves_only(&self, allowed: &TrashAllowed, mode: TrashMoveMode) {
        let mut problems: Vec<String> = Vec::new();
        for command in &self.entries {
            let allowed_write = command.class == CommandClass::Write
                && matches!(command.verb.as_str(), "SELECT" | "UID MOVE");
            if !matches!(command.class, CommandClass::Read | CommandClass::Auth) && !allowed_write {
                problems.push(format!(
                    "a command the Trash move may not send: {command:?}"
                ));
            }
        }
        if self.lost_offending > 0
            || self.fetches_lost_offending > 0
            || self.searches_lost_offending > 0
            || self.writes_lost > 0
        {
            problems.push("the log overflowed: the oracle cannot prove anything".to_owned());
        }
        problems.extend(
            self.fetches
                .iter()
                .filter(|f| !f.items_exact || f.sets_seen)
                .map(|f| format!("a fetch that is not one of the exact lines: {f:?}")),
        );
        problems.extend(
            self.searches
                .iter()
                .filter(|s| !s.criteria_exact)
                .map(|s| format!("a search that is not exactly UID SEARCH UID lo:hi: {s:?}")),
        );
        let after = |at: u64| allowed.confirmed_at.is_none_or(|mark| at >= mark.0);
        // Every logged SELECT and UID MOVE line must have its record, and a record must be well formed: a
        // `SELECT "INBOX" (CONDSTORE)` or a `UID MOVE` with a third argument is a write the client may not send.
        for (verb, records) in [
            ("SELECT", self.selects.len()),
            ("UID MOVE", self.moves.len()),
        ] {
            let logged = self.entries.iter().filter(|c| c.verb == verb).count();
            if logged != records {
                problems.push(format!(
                    "{logged} {verb} lines were logged but {records} were recorded"
                ));
            }
        }
        // ENABLE and STATUS are refused by the client guard on a connection that writes.
        let writers: BTreeSet<u32> = self
            .entries
            .iter()
            .filter(|c| matches!(c.verb.as_str(), "SELECT" | "UID MOVE"))
            .map(|c| c.conn)
            .collect();
        problems.extend(
            self.entries
                .iter()
                .filter(|c| {
                    matches!(c.verb.as_str(), "ENABLE" | "STATUS") && writers.contains(&c.conn)
                })
                .map(|c| format!("{} on a connection that writes: {c:?}", c.verb)),
        );
        let mut per_connection: BTreeMap<u32, u32> = BTreeMap::new();
        for select in &self.selects {
            if !select.parsed {
                problems.push(format!(
                    "a SELECT that is not exactly SELECT <mailbox>: {select:?}"
                ));
            }
            if !select.accepted || !select.is_all {
                problems.push(format!(
                    "a SELECT of a mailbox other than \\All: {select:?}"
                ));
            }
            let count = per_connection.entry(select.conn).or_insert(0);
            *count += 1;
            if *count > 1 {
                problems.push(format!("a second SELECT on one connection: {select:?}"));
            }
            if !after(select.at) {
                problems.push(format!(
                    "a SELECT before the batch was confirmed: {select:?}"
                ));
            }
        }
        let confirmed: BTreeSet<u32> = allowed.confirmed_uids.iter().copied().collect();
        for record in &self.moves {
            let mut why = Vec::new();
            if !record.well_formed {
                why.push("not exactly UID MOVE <set> <destination>");
            }
            if mode == TrashMoveMode::OnWithoutMove {
                why.push("UID MOVE on a server without the MOVE capability");
            }
            if !record.selected_is_all {
                why.push("not from a selected \\All");
            }
            if !record.destination_is_trash {
                why.push("destination is not \\Trash");
            }
            if !record.set_valid || !record.set_canonical {
                why.push("set is not canonical");
            }
            if record.requested > MAX_MOVE_UIDS {
                why.push("more than 500 UIDs");
            }
            if record.uids.iter().any(|uid| !confirmed.contains(uid)) {
                why.push("a UID that was not confirmed");
            }
            if !after(record.at) {
                why.push("before the batch was confirmed");
            }
            if !why.is_empty() {
                problems.push(format!(
                    "a UID MOVE outside the Trash move's rules ({}): {record:?}",
                    why.join(", ")
                ));
            }
        }
        assert!(
            problems.is_empty(),
            "the client did more than the Trash move may do:\n{problems:#?}"
        );
    }

    /// Panics when a plain `LOGIN` was logged.
    pub(crate) fn assert_no_password_login(&self) {
        let logins: Vec<&LoggedCommand> =
            self.entries.iter().filter(|c| c.verb == "LOGIN").collect();
        assert!(
            logins.is_empty(),
            "the client sent a password LOGIN: {logins:#?}"
        );
    }
}

/// Classifies a verb (`"UID FETCH"`) and its arguments.
pub(crate) fn classify(verb: &str, args: &[Token]) -> CommandClass {
    match verb {
        "AUTHENTICATE" => CommandClass::Auth,
        "UID FETCH" => {
            if args.iter().any(token_sets_seen) {
                CommandClass::SetsSeen
            } else {
                CommandClass::Read
            }
        }
        // A bare (sequence number) FETCH is never part of the scan (spec 04 section 5.1): it fails the oracle.
        "FETCH" => {
            if args.iter().any(token_sets_seen) {
                CommandClass::SetsSeen
            } else {
                CommandClass::Unknown
            }
        }
        "CAPABILITY" | "NOOP" | "LOGOUT" | "ID" | "NAMESPACE" | "LIST" | "LSUB" | "XLIST"
        | "STATUS" | "EXAMINE" | "ENABLE" | "SEARCH" | "UID SEARCH" | "GETQUOTA"
        | "GETQUOTAROOT" | "GETMETADATA" => CommandClass::Read,
        "SELECT" | "STORE" | "UID STORE" | "COPY" | "UID COPY" | "MOVE" | "UID MOVE"
        | "EXPUNGE" | "UID EXPUNGE" | "CLOSE" | "UNSELECT" | "CREATE" | "DELETE" | "RENAME"
        | "APPEND" | "SUBSCRIBE" | "UNSUBSCRIBE" | "SETQUOTA" | "SETMETADATA" | "SETACL"
        | "DELETEACL" | "LOGIN" => CommandClass::Write,
        _ => CommandClass::Unknown,
    }
}

/// Whether a FETCH item (searched in nested lists too) sets `\Seen` on the server: `BODY[...]`, `BINARY[...]`,
/// `RFC822`, `RFC822.TEXT`, without `.PEEK`.
pub(crate) fn token_sets_seen(token: &Token) -> bool {
    match token {
        Token::Atom(a) => {
            let up = a.to_ascii_uppercase();
            up.starts_with("BODY[")
                || up.starts_with("BINARY[")
                || up == "RFC822"
                || up == "RFC822.TEXT"
        }
        Token::Str(_) => false,
        Token::List(items) => items.iter().any(token_sets_seen),
    }
}

/// Builds the sanitized line to log: elides SASL data and passwords, caps the length.
pub(crate) fn logged_line(verb: &str, text: &str) -> String {
    let line = match verb {
        "AUTHENTICATE" => {
            // `AUTHENTICATE <mechanism> [<initial response>]`: the third word is credentials.
            let mut words = text.split(' ');
            let first = words.next().unwrap_or_default();
            let mech = words.next().unwrap_or_default();
            if words.next().is_some() {
                format!("{first} {mech} {ELIDED}")
            } else {
                text.to_owned()
            }
        }
        "LOGIN" => {
            let first = text.split(' ').next().unwrap_or_default();
            format!("{first} {ELIDED}")
        }
        _ => text.to_owned(),
    };
    sanitize(&line, MAX_LOGGED_LINE)
}

/// Cuts a tag for the log.
pub(crate) fn logged_tag(tag: &str) -> String {
    sanitize(tag, MAX_LOGGED_TAG)
}

/// Cuts a verb for the log.
pub(crate) fn logged_verb(verb: &str) -> String {
    sanitize(verb, MAX_LOGGED_VERB)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(class: CommandClass, verb: &str) -> LoggedCommand {
        LoggedCommand {
            conn: 1,
            tag: "A1".into(),
            verb: verb.into(),
            line: verb.into(),
            class,
        }
    }

    #[test]
    fn classifies_the_spec_table() {
        for verb in [
            "SELECT",
            "STORE",
            "UID STORE",
            "COPY",
            "UID COPY",
            "MOVE",
            "UID MOVE",
            "EXPUNGE",
            "UID EXPUNGE",
            "CLOSE",
            "UNSELECT",
            "CREATE",
            "DELETE",
            "RENAME",
            "APPEND",
            "SUBSCRIBE",
            "UNSUBSCRIBE",
            "SETQUOTA",
            "SETMETADATA",
            "LOGIN",
        ] {
            assert_eq!(classify(verb, &[]), CommandClass::Write, "{verb}");
        }
        for verb in [
            "CAPABILITY",
            "NOOP",
            "LOGOUT",
            "LIST",
            "EXAMINE",
            "STATUS",
            "ID",
        ] {
            assert_eq!(classify(verb, &[]), CommandClass::Read, "{verb}");
        }
        assert_eq!(classify("AUTHENTICATE", &[]), CommandClass::Auth);
        assert_eq!(classify("IDLE", &[]), CommandClass::Unknown);
        assert_eq!(classify("COMPRESS", &[]), CommandClass::Unknown);
        assert_eq!(classify("UID", &[]), CommandClass::Unknown);
    }

    #[test]
    fn fetch_items_decide_between_read_and_sets_seen() {
        let items = |s: &str| {
            vec![
                Token::Atom("1:*".into()),
                Token::List(vec![Token::Atom(s.into())]),
            ]
        };
        assert_eq!(
            classify("UID FETCH", &items("BODY.PEEK[HEADER]")),
            CommandClass::Read
        );
        assert_eq!(classify("UID FETCH", &items("UID")), CommandClass::Read);
        assert_eq!(
            classify("UID FETCH", &items("RFC822.HEADER")),
            CommandClass::Read
        );
        assert_eq!(
            classify("UID FETCH", &items("BODY[]")),
            CommandClass::SetsSeen
        );
        assert_eq!(classify("FETCH", &items("body[1]")), CommandClass::SetsSeen);
        assert_eq!(classify("FETCH", &items("RFC822")), CommandClass::SetsSeen);
        assert_eq!(
            classify("FETCH", &items("RFC822.TEXT")),
            CommandClass::SetsSeen
        );
        assert_eq!(
            classify("FETCH", &items("BINARY[1]")),
            CommandClass::SetsSeen
        );
    }

    #[test]
    fn sasl_data_and_passwords_are_elided() {
        assert_eq!(
            logged_line("AUTHENTICATE", "AUTHENTICATE XOAUTH2 dXNlcj0="),
            "AUTHENTICATE XOAUTH2 <elided>"
        );
        assert_eq!(
            logged_line("AUTHENTICATE", "AUTHENTICATE XOAUTH2"),
            "AUTHENTICATE XOAUTH2"
        );
        assert_eq!(logged_line("LOGIN", "LOGIN bob hunter2"), "LOGIN <elided>");
    }

    #[test]
    fn logged_lines_are_ascii_and_bounded() {
        let line = logged_line("LIST", &format!("LIST \u{e9}\u{0}\n{}", "x".repeat(10_000)));
        assert!(line.len() <= MAX_LOGGED_LINE);
        assert!(line.starts_with("LIST ???"));
        assert!(line.chars().all(|c| (' '..='~').contains(&c)));
    }

    #[test]
    fn full_log_still_catches_a_write() {
        let mut log = CommandLog::default();
        for _ in 0..MAX_LOG_ENTRIES + 10 {
            log.push(entry(CommandClass::Read, "NOOP"));
        }
        assert_eq!(log.entries().len(), MAX_LOG_ENTRIES);
        log.assert_read_only();
        log.push(entry(CommandClass::Write, "STORE"));
        let caught = std::panic::catch_unwind(|| log.assert_read_only());
        assert!(caught.is_err());
    }

    #[test]
    fn assertions_panic_on_login() {
        let mut log = CommandLog::default();
        log.push(entry(CommandClass::Write, "LOGIN"));
        assert!(std::panic::catch_unwind(|| log.assert_no_password_login()).is_err());
        assert!(std::panic::catch_unwind(|| log.assert_read_only()).is_err());
    }

    fn search(exact: bool) -> SearchRecord {
        SearchRecord {
            conn: 1,
            tag: "S1".into(),
            lo: 1,
            hi: 5,
            uids_sent: 0,
            bytes: 0,
            criteria_exact: exact,
            status: FetchStatus::Completed,
        }
    }

    fn fetch(kind: FetchKind, lo: u32, hi: u32, exact: bool) -> FetchRecord {
        FetchRecord {
            conn: 1,
            tag: "F1".into(),
            lo,
            hi,
            items_exact: exact,
            kind,
            sets_seen: false,
            messages_sent: 0,
            bytes: 0,
            status: FetchStatus::Completed,
        }
    }

    /// P6: `UNSELECT` is a write verb, so both oracles fail on it and the failure names it (before, it was
    /// `Unknown`, which failed them for the wrong reason).
    #[test]
    fn unselect_is_a_write_and_both_oracles_name_it() {
        assert_eq!(classify("UNSELECT", &[]), CommandClass::Write);
        let mut log = CommandLog::default();
        log.push(LoggedCommand {
            conn: 1,
            tag: "A1".into(),
            verb: "UNSELECT".into(),
            line: "A1 UNSELECT".into(),
            class: classify("UNSELECT", &[]),
        });
        let message = |f: &(dyn Fn() + std::panic::RefUnwindSafe)| {
            let payload = std::panic::catch_unwind(f).expect_err("the oracle must fail");
            payload
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default()
        };
        let read_only = message(&|| log.assert_read_only());
        assert!(
            read_only.contains("UNSELECT") && read_only.contains("Write"),
            "{read_only}"
        );
        let trash = message(&|| {
            log.assert_trash_moves_only(&TrashAllowed::new(vec![1]), TrashMoveMode::On);
        });
        assert!(
            trash.contains("UNSELECT") && trash.contains("Write"),
            "{trash}"
        );
    }

    #[test]
    fn an_inexact_search_fails_the_oracle_even_when_the_log_is_full() {
        let mut log = CommandLog::default();
        for _ in 0..MAX_SEARCH_RECORDS + 10 {
            let index = log.begin_search(search(true));
            log.finish_search(index, 3, 40, FetchStatus::Completed);
        }
        assert_eq!(log.search_records().len(), MAX_SEARCH_RECORDS);
        assert_eq!(log.search_records()[0].uids_sent, 3);
        log.assert_read_only();
        log.begin_search(search(false));
        assert!(std::panic::catch_unwind(|| log.assert_read_only()).is_err());
    }

    #[test]
    fn a_changes_window_may_cover_ranges_the_scan_fetched_but_two_scan_fetches_may_not() {
        let mut log = CommandLog::default();
        log.begin_fetch(fetch(FetchKind::Headers, 1, 100, true));
        log.begin_fetch(fetch(FetchKind::Changes { since: 7 }, 1, 100, true));
        log.begin_fetch(fetch(FetchKind::Changes { since: 7 }, 1, 100, true));
        log.assert_ranges_disjoint();
        log.assert_read_only();
        log.begin_fetch(fetch(FetchKind::Headers, 50, 150, true));
        assert!(std::panic::catch_unwind(|| log.assert_ranges_disjoint()).is_err());
    }

    #[test]
    fn an_inexact_changes_fetch_fails_the_oracle() {
        let mut log = CommandLog::default();
        log.begin_fetch(fetch(FetchKind::Changes { since: 0 }, 0, 0, false));
        assert!(std::panic::catch_unwind(|| log.assert_read_only()).is_err());
    }

    #[test]
    fn http_log_keeps_names_of_secrets_but_never_their_values() {
        let pairs = vec![
            ("code".to_owned(), "4/secret".to_owned()),
            ("client_secret".to_owned(), "s3".to_owned()),
            ("grant_type".to_owned(), "authorization_code".to_owned()),
            ("surprise".to_owned(), "x".to_owned()),
        ];
        let r = LoggedRequest::new("POST", "/token", 200, &pairs);
        assert_eq!(r.params, ["client_secret", "code", "grant_type"]);
        assert_eq!(
            r.values,
            [("grant_type".to_owned(), "authorization_code".to_owned())]
        );
        assert!(!format!("{r:?}").contains("4/secret"));
        assert_eq!(r.value("grant_type"), Some("authorization_code"));
        assert!(r.has_param("code"));
        assert_eq!(r.value("code"), None);
    }
}
