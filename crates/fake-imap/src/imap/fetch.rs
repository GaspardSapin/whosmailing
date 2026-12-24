//! The `UID FETCH` of the scan (spec 04 sections 5.1 and 12) and of the sync (spec 05 section 12): the sequence
//! set, the exact item lists, the Gmail response shape and the faults that break it.
//!
//! Exactly four commands are served (the fourth, `UID FETCH <set> (UID X-GM-MSGID FLAGS)` of the Trash move, in
//! `ids.rs`), byte for byte the ones the client's guard allows:
//! `UID FETCH <set> (UID RFC822.SIZE INTERNALDATE FLAGS X-GM-LABELS X-GM-MSGID X-GM-THRID BODY.PEEK[HEADER.FIELDS (FROM TO DATE)])`
//! (this file), `UID FETCH <lo>:<hi> (UID FLAGS X-GM-LABELS) (CHANGEDSINCE <n>)` (`changes.rs`) and, since step 6,
//! `UID FETCH <lo>:<hi> (UID BODYSTRUCTURE)` (`structure.rs`).
//! Anything else is answered `NO [CANNOT]` and recorded with `items_exact: false`, which fails `assert_read_only`.
//! Only an `EXAMINE`d connection is served (`BAD` in the authenticated state, as Gmail does).

use std::fmt::Write as _;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};

use super::parser::Token;
use super::{Command, Connection, Flow};
use crate::config::PoisonKind;
use crate::faults::FetchPlan;
use crate::layout::ScanMailbox;
use crate::log::{self, FetchKind, FetchRecord, FetchStatus};
use crate::mailstore::{GeneratedMessage, internal_date_text, label_wire};
use crate::mutate::Overlay;
use crate::state::lock;

/// The item list of the scan, one atom each, in order. The guard of `whosmailing-imap` compares the whole line.
pub(crate) const SCAN_ITEMS: [&str; 8] = [
    "UID",
    "RFC822.SIZE",
    "INTERNALDATE",
    "FLAGS",
    "X-GM-LABELS",
    "X-GM-MSGID",
    "X-GM-THRID",
    "BODY.PEEK[HEADER.FIELDS (FROM TO DATE)]",
];
/// Bytes buffered before a write (a response of 5,000 messages is a few megabytes).
pub(super) const SEGMENT_BYTES: usize = 64 * 1024;
/// Most ranges of one sequence set.
const MAX_SET_RANGES: usize = 1024;
/// Announced size of the literal of `PoisonKind::OversizeLiteral` (2 GiB).
const POISON_LITERAL_ANNOUNCED: u64 = 2 * 1024 * 1024 * 1024;
/// Bytes sent after that announcement.
const POISON_LITERAL_SENT: usize = 64 * 1024;
/// The tagged line text of a served command (Gmail says `Success`).
pub(super) const OK_TEXT: &str = "OK Success";
/// The tagged text of a throttled command (Gmail's wording, spec 04 section 12).
pub(super) const THROTTLED_TEXT: &str =
    "NO [THROTTLED] Account exceeded command or bandwidth limits. (Failure)";
/// A response that is not IMAP: a control byte, unbalanced parentheses, a bad literal marker.
const GARBAGE_TAIL: &str = "RFC822.SIZE ((((\u{1} {zz}";
/// An unknown item nested 7 lists deep (the parser allows 8).
const UNKNOWN_ITEM: &str = " X-FAKE-UNKNOWN (((((((a b) c) d) e) f) g) h)";

/// Whether the arguments of a `UID FETCH` (`set`, then the item list) are exactly the scan list: one
/// parenthesized list whose atoms equal `SCAN_ITEMS`, case-sensitively and in order.
pub(crate) fn items_exact(args: &[Token]) -> bool {
    let [_, Token::List(items)] = args else {
        return false;
    };
    items.len() == SCAN_ITEMS.len()
        && items
            .iter()
            .zip(SCAN_ITEMS)
            .all(|(token, want)| matches!(token, Token::Atom(have) if have == want))
}

/// The item list of the changes fetch, between its parentheses.
pub(super) const CHANGES_ITEMS: &str = "UID FLAGS X-GM-LABELS";
/// Most UIDs of one changes window (the client's `UidRange` bound).
pub(super) const CHANGES_WINDOW_UIDS: u32 = 100_000;
/// Largest `CHANGEDSINCE` value and `MODSEQ` the clients accept (2^53 - 1).
pub(super) const MAX_MODSEQ: u64 = (1 << 53) - 1;

/// A decimal number as a client writes it: digits only, no sign, no leading zero, at most 16 digits.
pub(super) fn canonical_number(text: &str) -> Option<u64> {
    if text.is_empty() || text.len() > 16 || text.starts_with('0') {
        return None;
    }
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// One `lo:hi` of canonical numbers with `1 <= lo <= hi` and at most `max_width` UIDs.
pub(super) fn canonical_range(text: &str, max_width: u32) -> Option<(u32, u32)> {
    let (a, b) = text.split_once(':')?;
    let lo = u32::try_from(canonical_number(a)?).ok()?;
    let hi = u32::try_from(canonical_number(b)?).ok()?;
    (lo >= 1 && lo <= hi && hi - lo < max_width).then_some((lo, hi))
}

/// The `(CHANGEDSINCE n)` the client attempted: `Some(n)` (0 when `n` is not a number) when the third argument
/// is a list that starts with `CHANGEDSINCE`.
fn changes_attempt(args: &[Token]) -> Option<u64> {
    let Some(Token::List(modifier)) = args.get(2) else {
        return None;
    };
    let Some(Token::Atom(name)) = modifier.first() else {
        return None;
    };
    name.eq_ignore_ascii_case("CHANGEDSINCE").then(|| {
        modifier
            .get(1)
            .and_then(Token::text)
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    })
}

/// The window and `n` of a command that is byte for byte `UID FETCH lo:hi (UID FLAGS X-GM-LABELS) (CHANGEDSINCE n)`
/// with `lo:hi` canonical and at most 100,000 UIDs and `n` canonical in `1..=2^53-1`.
fn changes_exact(command: &Command) -> Option<((u32, u32), u64)> {
    let [Token::Atom(set), Token::List(_), Token::List(modifier)] = command.args.as_slice() else {
        return None;
    };
    let range = canonical_range(set, CHANGES_WINDOW_UIDS)?;
    let since = canonical_number(modifier.get(1).and_then(Token::text)?)?;
    let line = format!("UID FETCH {set} ({CHANGES_ITEMS}) (CHANGEDSINCE {since})");
    ((1..=MAX_MODSEQ).contains(&since) && command.raw == line).then_some((range, since))
}

/// An unsolicited update line, as a CONDSTORE server may send during any command.
pub(super) fn unsolicited_line(seq: u32, uid: u32, modseq: Option<u64>) -> String {
    match modseq {
        Some(m) => format!("* {seq} FETCH (UID {uid} FLAGS (\\Seen) MODSEQ ({m}))\r\n"),
        None => format!("* {seq} FETCH (UID {uid} FLAGS (\\Seen))\r\n"),
    }
}

/// Parses a sequence set (`1:100`, `5`, `1,4:9`, `1:*`) of UIDs into merged ascending ranges. `*` is
/// `uid_max`. Output: `None` for an empty set, a 0, a non-number, or more than `MAX_SET_RANGES` ranges.
pub(crate) fn parse_set(text: &str, uid_max: u32) -> Option<Vec<(u32, u32)>> {
    let number = |part: &str| -> Option<u32> {
        if part == "*" {
            return Some(uid_max.max(1));
        }
        if part.is_empty() || part.len() > 10 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        part.parse::<u32>().ok().filter(|n| *n >= 1)
    };
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for piece in text.split(',') {
        let (a, b) = match piece.split_once(':') {
            Some((a, b)) => (number(a)?, number(b)?),
            None => {
                let n = number(piece)?;
                (n, n)
            }
        };
        ranges.push((a.min(b), a.max(b)));
        if ranges.len() > MAX_SET_RANGES {
            return None;
        }
    }
    ranges.sort_unstable();
    let mut merged: Vec<(u32, u32)> = Vec::new();
    for (lo, hi) in ranges {
        match merged.last_mut() {
            Some((_, last_hi)) if lo <= last_hi.saturating_add(1) => *last_hi = (*last_hi).max(hi),
            _ => merged.push((lo, hi)),
        }
    }
    (!merged.is_empty()).then_some(merged)
}

/// The deterministic `MODSEQ` of an untouched message: in `1..=highest`.
pub(crate) fn modseq_of(uid: u32, highest: u64) -> u64 {
    u64::from(uid).wrapping_mul(2_654_435_761) % highest.max(1) + 1
}

/// Appends one `* seq FETCH (...)` response to `out`. Output: the offset in `out` where the header literal's
/// data starts (the end of `out` for a response without a literal).
fn write_message(
    out: &mut Vec<u8>,
    seq: u32,
    message: &GeneratedMessage,
    modseq: Option<u64>,
    poison: Option<PoisonKind>,
) -> usize {
    let mut head = String::with_capacity(512);
    if poison == Some(PoisonKind::Garbage) {
        let _ = write!(
            head,
            "* {seq} FETCH (UID {} {GARBAGE_TAIL}\r\n",
            message.uid
        );
        out.extend_from_slice(head.as_bytes());
        return out.len();
    }
    let size = if poison == Some(PoisonKind::BadNumber) {
        "4x2".to_owned()
    } else {
        message.size.to_string()
    };
    let date = internal_date_text(
        message.internal_date,
        message.zone_minutes,
        !message.uid.is_multiple_of(2),
    );
    let _ = write!(
        head,
        "* {seq} FETCH (UID {} RFC822.SIZE {size} INTERNALDATE \"{date}\" FLAGS (",
        message.uid
    );
    head.push_str(&message.flags.join(" "));
    head.push_str(") X-GM-LABELS (");
    for (i, label) in message.labels.iter().enumerate() {
        if i > 0 {
            head.push(' ');
        }
        label_wire(label, &mut head);
    }
    let _ = write!(
        head,
        ") X-GM-MSGID {} X-GM-THRID {}",
        message.gm_msgid, message.gm_thrid
    );
    if poison == Some(PoisonKind::UnknownItem) {
        head.push_str(UNKNOWN_ITEM);
    }
    if let Some(modseq) = modseq {
        let _ = write!(head, " MODSEQ ({modseq})");
    }
    // Gmail echoes the section without `.PEEK`.
    head.push_str(" BODY[HEADER.FIELDS (FROM TO DATE)] ");
    if poison == Some(PoisonKind::OversizeLiteral) {
        let _ = write!(head, "{{{POISON_LITERAL_ANNOUNCED}}}\r\n");
        out.extend_from_slice(head.as_bytes());
        let start = out.len();
        out.resize(start + POISON_LITERAL_SENT, b'x');
        return start;
    }
    let _ = write!(head, "{{{}}}\r\n", message.header.len());
    out.extend_from_slice(head.as_bytes());
    let start = out.len();
    out.extend_from_slice(&message.header);
    out.extend_from_slice(b")\r\n");
    start
}

/// How serving the messages ended.
pub(super) enum Served {
    /// Every message and the tagged line were written.
    Done,
    /// A fault ended the response early and the connection must close.
    Cut,
}

/// What was written so far, kept outside the serving function so a failed write still reports it.
#[derive(Default)]
pub(super) struct Progress {
    pub(super) messages: u32,
    pub(super) bytes: u64,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Connection<S> {
    /// `UID FETCH <set> <items>`: the scan (spec 04 section 12) or, with the exact changes line, the sync's
    /// `CHANGEDSINCE` fetch (spec 05 section 12, served by `changes.rs`).
    pub(super) async fn uid_fetch(
        &mut self,
        command: &Command,
        account: usize,
    ) -> io::Result<Flow> {
        let tag = command.tag.as_str();
        let Some(mailbox) = self.open_mailbox() else {
            let reply = format!("{tag} BAD Command received in Invalid state.\r\n");
            return self.reply(reply.into_bytes()).await;
        };
        let Some(selected) = self
            .shared
            .accounts
            .get(account)
            .and_then(|a| a.mailboxes.get(mailbox))
        else {
            let reply = format!("{tag} BAD Command received in Invalid state.\r\n");
            return self.reply(reply.into_bytes()).await;
        };
        let scan = selected.scan.clone();
        let highest_modseq = selected.highest_modseq.unwrap_or(1);
        // `*` is the last UID: the mutated mailbox's UIDNEXT, else the configured one (a hostile value stays).
        let uid_max = scan
            .as_ref()
            .map(|s| s.snapshot())
            .filter(|state| state.mutated)
            .map_or(selected.uid_next, |state| state.uid_next)
            .saturating_sub(1);

        // Byte for byte: the verb, one space, the set, one space, the item list (and modifier), nothing else.
        let attempt = changes_attempt(&command.args);
        let changes = attempt.and_then(|_| changes_exact(command));
        let structure = super::structure::structure_exact(command);
        let ids = if attempt.is_none() && structure.is_none() {
            super::ids::ids_exact(command)
        } else {
            None
        };
        let exact = match attempt {
            Some(_) => changes.is_some(),
            None if structure.is_some() || ids.is_some() => true,
            None => {
                items_exact(&command.args)
                    && command
                        .args
                        .first()
                        .and_then(Token::text)
                        .is_some_and(|set| {
                            command.raw == format!("UID FETCH {set} ({})", SCAN_ITEMS.join(" "))
                        })
            }
        };
        let ranges = match (changes, structure) {
            (Some((range, _)), _) => Some(vec![range]),
            (None, Some(range)) => Some(vec![range]),
            (None, None) if ids.is_some() => ids.clone(),
            (None, None) => command
                .args
                .first()
                .and_then(Token::text)
                .and_then(|set| parse_set(set, uid_max)),
        };
        let (lo, hi) = ranges
            .as_deref()
            .map(|r| {
                let lo = r.first().map_or(0, |x| x.0);
                let hi = r.last().map_or(0, |x| x.1);
                (lo, hi)
            })
            .unwrap_or((0, 0));
        let record = FetchRecord {
            conn: self.id,
            tag: log::logged_tag(tag),
            lo,
            hi,
            items_exact: exact,
            kind: match (attempt, structure) {
                (Some(since), _) => FetchKind::Changes { since },
                (None, Some(_)) => FetchKind::Structure,
                (None, None) if ids.is_some() => FetchKind::Ids,
                (None, None) => FetchKind::Headers,
            },
            sets_seen: command.args.iter().any(log::token_sets_seen),
            messages_sent: 0,
            bytes: 0,
            status: FetchStatus::Interrupted,
        };
        let index = lock(&self.shared.commands).begin_fetch(record);
        let (true, Some(ranges)) = (exact, ranges) else {
            let text = if exact {
                "BAD Invalid sequence set"
            } else {
                "NO [CANNOT] this fake serves only the scan, changes, structure and ids lines"
            };
            let reply = format!("{tag} {text}\r\n");
            lock(&self.shared.commands).finish_fetch(
                index,
                0,
                reply.len() as u64,
                FetchStatus::Refused,
            );
            return self.reply(reply.into_bytes()).await;
        };
        if let Some((range, since)) = changes {
            return self
                .changes_fetch(tag, scan, highest_modseq, range, since, index)
                .await;
        }
        if let Some(range) = structure {
            return self
                .structure_fetch(tag, scan, highest_modseq, range, index)
                .await;
        }

        if ids.is_some() {
            return self
                .ids_fetch(tag, (account, mailbox), &ranges, index)
                .await;
        }

        let view = scan.as_ref().map(|s| (Arc::clone(s), s.snapshot()));
        let count: u64 = view.as_ref().map_or(0, |(_, state)| {
            ranges
                .iter()
                .map(|(a, b)| state.uids.range(*a, *b).count() as u64)
                .sum()
        });
        let plan = lock(&self.shared.behavior).plan_fetch(count);
        if plan.throttled {
            let reply = format!("{tag} {THROTTLED_TEXT}\r\n");
            lock(&self.shared.commands).finish_fetch(
                index,
                0,
                reply.len() as u64,
                FetchStatus::Throttled,
            );
            return self.reply(reply.into_bytes()).await;
        }
        let mut progress = Progress::default();
        let result = self
            .serve_messages(
                tag,
                view.as_ref().map(|(s, state)| (s.as_ref(), state.as_ref())),
                &ranges,
                highest_modseq,
                (&plan, index),
                &mut progress,
            )
            .await;
        let status = match &result {
            Ok(Served::Done) => FetchStatus::Completed,
            _ => FetchStatus::Interrupted,
        };
        lock(&self.shared.commands).finish_fetch(index, progress.messages, progress.bytes, status);
        match result? {
            Served::Done => Ok(Flow::Continue),
            Served::Cut => Ok(Flow::Close),
        }
    }

    /// Waits the fetch delay and the generic delay. Output: whether the answer must be built whole before it
    /// is sent (a hostile response shape wraps one whole answer; `send` then applies the generic `Delay`).
    pub(super) async fn answer_prologue(&mut self, plan: &FetchPlan) -> bool {
        if !plan.delay.is_zero() {
            tokio::time::sleep(plan.delay).await;
        }
        let (buffer_all, generic_delay) = {
            let behavior = lock(&self.shared.behavior);
            (behavior.response_fault().is_some(), behavior.delay())
        };
        if !buffer_all && !generic_delay.is_zero() {
            tokio::time::sleep(generic_delay).await;
        }
        buffer_all
    }

    /// Appends the tagged line, completes the log record before it leaves, and writes what is left.
    pub(super) async fn answer_epilogue(
        &mut self,
        tag: &str,
        mut out: Vec<u8>,
        plan: &FetchPlan,
        (index, pending, buffer_all): (Option<usize>, u32, bool),
        progress: &mut Progress,
    ) -> io::Result<Served> {
        out.extend_from_slice(format!("{tag} {OK_TEXT}\r\n").as_bytes());
        // The record is complete before the tagged line leaves, so a test that has read the line sees it.
        lock(&self.shared.commands).finish_fetch(
            index,
            progress.messages + pending,
            progress.bytes + out.len() as u64,
            FetchStatus::Completed,
        );
        if buffer_all {
            let total = out.len() as u64;
            let open = self.send(&out).await?;
            progress.bytes += total;
            progress.messages += pending;
            return Ok(if open { Served::Done } else { Served::Cut });
        }
        self.flush(&mut out, plan, progress).await?;
        progress.messages += pending;
        Ok(Served::Done)
    }

    /// Writes the responses of every existing UID of `ranges`, then the tagged line.
    async fn serve_messages(
        &mut self,
        tag: &str,
        view: Option<(&ScanMailbox, &Overlay)>,
        ranges: &[(u32, u32)],
        highest_modseq: u64,
        (plan, index): (&FetchPlan, Option<usize>),
        progress: &mut Progress,
    ) -> io::Result<Served> {
        let buffer_all = self.answer_prologue(plan).await;
        let overall_lo = ranges.first().map_or(1, |r| r.0);
        let overall_hi = ranges.last().map_or(1, |r| r.1);
        let stray_uid = if overall_hi < u32::MAX {
            overall_hi + 1
        } else {
            overall_lo.saturating_sub(1)
        };
        let mut out: Vec<u8> = Vec::with_capacity(SEGMENT_BYTES + 8192);
        let mut pending = 0u32;
        let mut produced = 0u32;
        if let Some((scan, state)) = view {
            for &(lo, hi) in ranges {
                for (uid, seq) in state.uids.range(lo, hi) {
                    let message = state.compose(scan, uid);
                    let poison = plan
                        .poisons
                        .iter()
                        .find(|(u, _)| *u == uid)
                        .map(|(_, kind)| *kind);
                    let modseq = self.condstore.then(|| state.modseq(uid, highest_modseq));
                    if plan.drop_after == Some(produced) {
                        // Cut inside the header literal: the head, then half of the header bytes.
                        let mut whole = Vec::new();
                        let start = write_message(&mut whole, seq, &message, modseq, None);
                        let keep = start + message.header.len() / 2;
                        out.extend_from_slice(whole.get(..keep).unwrap_or_default());
                        self.flush(&mut out, plan, progress).await?;
                        progress.messages += pending;
                        return Ok(Served::Cut);
                    }
                    if poison == Some(PoisonKind::OutOfRangeUid) {
                        let stray = format!(
                            "* {seq} FETCH (UID {stray_uid} RFC822.SIZE 1 BODY[HEADER.FIELDS (FROM TO DATE)] NIL)\r\n"
                        );
                        out.extend_from_slice(stray.as_bytes());
                    }
                    write_message(&mut out, seq, &message, modseq, poison);
                    match poison {
                        Some(PoisonKind::OversizeLiteral) => {
                            self.flush(&mut out, plan, progress).await?;
                            progress.messages += pending;
                            return Ok(Served::Cut);
                        }
                        Some(PoisonKind::DuplicateUid) => {
                            write_message(&mut out, seq, &message, modseq, None);
                            pending += 1;
                            produced += 1;
                        }
                        _ => {}
                    }
                    pending += 1;
                    produced += 1;
                    if let Some(every) = plan.unsolicited_every
                        && produced.is_multiple_of(every)
                    {
                        // Alternately a message of the window and one outside it.
                        let inside = (produced / every) % 2 == 1;
                        let line = if inside {
                            unsolicited_line(seq, uid, modseq)
                        } else {
                            let outside = modseq.map(|_| highest_modseq);
                            unsolicited_line(seq.saturating_add(1), stray_uid, outside)
                        };
                        out.extend_from_slice(line.as_bytes());
                    }
                    if !buffer_all && out.len() >= SEGMENT_BYTES {
                        self.flush(&mut out, plan, progress).await?;
                        progress.messages += pending;
                        pending = 0;
                    }
                }
            }
        }
        self.answer_epilogue(tag, out, plan, (index, pending, buffer_all), progress)
            .await
    }

    /// Writes and empties the buffer, at the pace of the slow link when there is one.
    pub(super) async fn flush(
        &mut self,
        out: &mut Vec<u8>,
        plan: &FetchPlan,
        progress: &mut Progress,
    ) -> io::Result<()> {
        let bytes = std::mem::take(out);
        let Some(rate) = plan.slow_bytes_per_sec else {
            self.write_raw(&bytes).await?;
            progress.bytes += bytes.len() as u64;
            return Ok(());
        };
        let chunk = usize::try_from(rate / 20).unwrap_or(usize::MAX).max(1);
        for piece in bytes.chunks(chunk) {
            self.write_raw(piece).await?;
            progress.bytes += piece.len() as u64;
            let micros = (piece.len() as u64).saturating_mul(1_000_000) / rate;
            tokio::time::sleep(Duration::from_micros(micros)).await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atom(s: &str) -> Token {
        Token::Atom(s.to_owned())
    }

    fn scan_args() -> Vec<Token> {
        vec![
            atom("1:5"),
            Token::List(SCAN_ITEMS.iter().map(|i| atom(i)).collect()),
        ]
    }

    #[test]
    fn the_scan_list_is_exact_and_nothing_else_is() {
        assert!(items_exact(&scan_args()));
        let mut lower = scan_args();
        if let Some(Token::List(items)) = lower.get_mut(1) {
            items[0] = atom("uid");
        }
        assert!(!items_exact(&lower));
        let mut missing = scan_args();
        if let Some(Token::List(items)) = missing.get_mut(1) {
            items.pop();
        }
        assert!(!items_exact(&missing));
        let mut extra = scan_args();
        if let Some(Token::List(items)) = extra.get_mut(1) {
            items.push(atom("FLAGS"));
        }
        assert!(!items_exact(&extra));
        let mut swapped = scan_args();
        if let Some(Token::List(items)) = swapped.get_mut(1) {
            items.swap(0, 1);
        }
        assert!(!items_exact(&swapped));
        assert!(!items_exact(&[atom("1"), atom("UID")]));
        assert!(!items_exact(&[atom("1")]));
        let mut peekless = scan_args();
        if let Some(Token::List(items)) = peekless.get_mut(1) {
            items[7] = atom("BODY[HEADER.FIELDS (FROM TO DATE)]");
        }
        assert!(!items_exact(&peekless));
    }

    #[test]
    fn sequence_sets_parse_merge_and_refuse_garbage() {
        assert_eq!(parse_set("1:100", 500), Some(vec![(1, 100)]));
        assert_eq!(parse_set("7", 500), Some(vec![(7, 7)]));
        assert_eq!(parse_set("100:1", 500), Some(vec![(1, 100)]));
        assert_eq!(parse_set("1:*", 500), Some(vec![(1, 500)]));
        assert_eq!(parse_set("*", 500), Some(vec![(500, 500)]));
        assert_eq!(parse_set("9,1:3,4:5", 500), Some(vec![(1, 5), (9, 9)]));
        assert_eq!(parse_set("1:5,3:9", 500), Some(vec![(1, 9)]));
        for bad in [
            "",
            "0",
            "1:0",
            "a",
            "1:",
            ":1",
            "1,,2",
            "-1",
            "+1",
            "1:2:3",
            "99999999999",
            " 1",
        ] {
            assert_eq!(parse_set(bad, 500), None, "{bad:?}");
        }
        let many = (1..=2000)
            .map(|n| (n * 3).to_string())
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(parse_set(&many, 10_000), None);
    }

    #[test]
    fn modseq_stays_in_range() {
        for uid in [1u32, 2, 1_000_000, u32::MAX] {
            let m = modseq_of(uid, 77);
            assert!((1..=77).contains(&m));
        }
        assert_eq!(modseq_of(5, 0), 1);
    }
}
