//! The verification fetch of the Trash move (spec 07 sections 5.1 and 12): `UID FETCH <set> (UID X-GM-MSGID FLAGS)`
//! answers, in ascending UID order, `* seq FETCH (UID u X-GM-MSGID m FLAGS (...) [MODSEQ (k)])` for every message of
//! the set that exists, then `OK Success`. It reads All Mail (from the scan layout and its overlay) and Trash (from
//! the store).
//!
//! The command is checked byte for byte: one canonical set of at most 500 UIDs (`uidset::canonical`) and the item
//! list `(UID X-GM-MSGID FLAGS)`. Every other list stays `NO [CANNOT]`, is logged with `items_exact: false` and fails
//! `assert_read_only` (they never reach this file). `Fault::IdsPoison` breaks the answers, and the step-4 faults
//! (throttling, drops, delays, slow link, unsolicited updates) apply as they do to the other scan-mode commands.
//! `ExternalDelete`, `ExternalStar` and `ExternalDraft` fire here, once, just before the first answer;
//! `ExternalStarAfterVerify` fires once, right after the first complete answer that lists its UID.

use std::fmt::Write as _;
use std::io;

use tokio::io::{AsyncRead, AsyncWrite};

use super::fetch::{Progress, SEGMENT_BYTES, Served, THROTTLED_TEXT, modseq_of, unsolicited_line};
use super::parser::Token;
use super::uidset;
use super::{Command, Connection, Flow};
use crate::config::IdsPoison;
use crate::faults::FetchPlan;
use crate::log::FetchStatus;
use crate::state::lock;
use crate::trash::mailbox::bits_to_flags;

/// The item list of the verification fetch, parentheses included.
pub(super) const IDS_ITEMS: &str = "(UID X-GM-MSGID FLAGS)";
/// The 21-digit `X-GM-MSGID` of `IdsPoison::HugeMsgId` (one digit over what `u64` holds).
const HUGE_MSGID: &str = "184467440737095516150";
/// Flags of `IdsPoison::ManyFlags` (a reader allows 32).
const MANY_FLAGS: u32 = 33;
/// Bytes of the flag of `IdsPoison::LongFlag` (a reader allows 64).
const LONG_FLAG_BYTES: usize = 65;
/// Unknown items of `IdsPoison::ExtraItems` (a reader allows eight items in all).
const EXTRA_ITEMS: u32 = 9;

/// The ranges of a command that is byte for byte `UID FETCH <set> (UID X-GM-MSGID FLAGS)` with `<set>` canonical.
pub(super) fn ids_exact(command: &Command) -> Option<Vec<(u32, u32)>> {
    if command.verb != "UID FETCH" {
        return None;
    }
    let [Token::Atom(set), Token::List(items)] = command.args.as_slice() else {
        return None;
    };
    let [Token::Atom(first), Token::Atom(second), Token::Atom(third)] = items.as_slice() else {
        return None;
    };
    if first != "UID" || second != "X-GM-MSGID" || third != "FLAGS" {
        return None;
    }
    let ranges = uidset::canonical(set)?;
    (command.raw == format!("UID FETCH {set} {IDS_ITEMS}")).then_some(ranges)
}

/// One message of an ids answer.
struct Row {
    seq: u32,
    uid: u32,
    msgid: u64,
    flags: Vec<String>,
    modseq: u64,
}

/// Appends the response of one message, broken as the poison says (`stray` is a UID and a sequence number above
/// the set).
fn write_response(
    out: &mut Vec<u8>,
    row: &Row,
    modseq: Option<u64>,
    poison: Option<IdsPoison>,
    stray: (u32, u32),
) {
    let (stray_uid, stray_seq) = stray;
    let mut line = String::with_capacity(160);
    if poison == Some(IdsPoison::Garbage) {
        let _ = write!(
            line,
            "* {} FETCH (UID {} X-GM-MSGID ((((\u{1} {{zz}}\r\n",
            row.seq, row.uid
        );
        out.extend_from_slice(line.as_bytes());
        return;
    }
    if poison == Some(IdsPoison::OutOfRangeUid) {
        let _ = write!(
            line,
            "* {stray_seq} FETCH (UID {stray_uid} X-GM-MSGID 1 FLAGS ())\r\n"
        );
    }
    let _ = write!(line, "* {} FETCH (UID {}", row.seq, row.uid);
    match poison {
        Some(IdsPoison::NoMsgId) => {}
        Some(IdsPoison::WrongMsgId) => {
            let _ = write!(line, " X-GM-MSGID {}", row.msgid.wrapping_add(1));
        }
        Some(IdsPoison::HugeMsgId) => {
            let _ = write!(line, " X-GM-MSGID {HUGE_MSGID}");
        }
        _ => {
            let _ = write!(line, " X-GM-MSGID {}", row.msgid);
        }
    }
    if poison != Some(IdsPoison::NoFlags) {
        let flags = match poison {
            Some(IdsPoison::ManyFlags) => (0..MANY_FLAGS)
                .map(|i| format!("$f{i}"))
                .collect::<Vec<_>>()
                .join(" "),
            Some(IdsPoison::LongFlag) => format!("${}", "a".repeat(LONG_FLAG_BYTES - 1)),
            _ => row.flags.join(" "),
        };
        let _ = write!(line, " FLAGS ({flags})");
    }
    if poison == Some(IdsPoison::RepeatedItem) {
        let _ = write!(line, " X-GM-MSGID {}", row.msgid.wrapping_add(1));
    }
    if poison == Some(IdsPoison::ExtraItems) {
        for i in 0..EXTRA_ITEMS {
            let _ = write!(line, " X-FAKE-{i} {i}");
        }
    }
    if let Some(modseq) = modseq {
        let _ = write!(line, " MODSEQ ({modseq})");
    }
    line.push_str(")\r\n");
    if poison == Some(IdsPoison::Unsolicited) {
        let _ = write!(
            line,
            "* {} FETCH (UID {} FLAGS (\\Seen))\r\n",
            row.seq, row.uid
        );
    }
    out.extend_from_slice(line.as_bytes());
    if poison == Some(IdsPoison::DuplicateUid) {
        out.extend_from_slice(line.as_bytes());
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Connection<S> {
    /// Serves one exact ids command on the mailbox `mailbox` of `account` (`fetch.rs` has logged and validated it).
    pub(super) async fn ids_fetch(
        &mut self,
        tag: &str,
        (account, mailbox): (usize, usize),
        ranges: &[(u32, u32)],
        index: Option<usize>,
    ) -> io::Result<Flow> {
        let shared = std::sync::Arc::clone(&self.shared);
        let acct = shared.accounts.get(account);
        let selected = acct.and_then(|a| a.mailboxes.get(mailbox));
        let fallback_modseq = selected.and_then(|m| m.highest_modseq).unwrap_or(1);
        let scan = selected.and_then(|m| m.scan.clone());
        let is_trash = acct.is_some_and(|a| {
            let store = lock(&a.trash);
            store.active && store.mailbox == Some(mailbox)
        });
        if let Some(scan) = &scan {
            // A deletion or a star between the plan and this verification, once per `set_faults`.
            let external = lock(&self.shared.behavior).take_external();
            let fired = !external.is_empty();
            for op in external {
                let options = crate::mutate::Options {
                    base_highest: fallback_modseq,
                    expunge_bumps_modseq: self.shared.expunge_bumps_modseq,
                };
                // An unknown UID is the fault's own business: the rest still applies.
                let _ = scan.mutate(&[op], options);
            }
            if fired {
                // These faults happen "before the answer": this very answer shows them.
                self.refresh_view(account);
            }
        }
        let mut rows: Vec<Row> = Vec::new();
        if let Some(scan) = &scan {
            let state = self.seen(mailbox, scan);
            for &(lo, hi) in ranges {
                for (uid, seq) in state.uids.range(lo, hi) {
                    let message = state.compose(scan, uid);
                    rows.push(Row {
                        seq,
                        uid,
                        msgid: message.gm_msgid,
                        flags: message.flags.iter().map(|f| (*f).to_owned()).collect(),
                        modseq: state.modseq(uid, fallback_modseq),
                    });
                }
            }
            // Messages a delayed move took out that the server still shows (`Fault::ViewDelay`).
            let veiled = lock(&self.shared.behavior).take_veiled(ranges);
            if !veiled.is_empty() {
                for (before, uids) in veiled {
                    for uid in uids {
                        let Some(seq) = before.uids.seq(uid) else {
                            continue;
                        };
                        if state.uids.contains(uid) {
                            continue;
                        }
                        let message = before.compose(scan, uid);
                        rows.push(Row {
                            seq,
                            uid,
                            msgid: message.gm_msgid,
                            flags: message.flags.iter().map(|f| (*f).to_owned()).collect(),
                            modseq: before.modseq(uid, fallback_modseq),
                        });
                    }
                }
                rows.sort_by_key(|r| r.uid);
            }
        } else if is_trash && let Some(acct) = acct {
            let store = lock(&acct.trash);
            for &(lo, hi) in ranges {
                for (seq, entry) in store.range(lo, hi) {
                    rows.push(Row {
                        seq,
                        uid: entry.uid,
                        msgid: entry.gm_msgid,
                        flags: bits_to_flags(entry.flags)
                            .into_iter()
                            .map(str::to_owned)
                            .collect(),
                        modseq: modseq_of(entry.uid, fallback_modseq),
                    });
                }
            }
        }
        let served_uids: Vec<u32> = if scan.is_some() {
            rows.iter().map(|r| r.uid).collect()
        } else {
            Vec::new()
        };
        let plan = lock(&self.shared.behavior).plan_fetch(rows.len() as u64);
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
        let top = ranges.last().map_or(1, |r| r.1);
        let stray = if top < u32::MAX {
            top + 1
        } else {
            ranges.first().map_or(1, |r| r.0.saturating_sub(1))
        };
        let mut progress = Progress::default();
        let result = self
            .serve_ids(
                tag,
                &rows,
                (stray, fallback_modseq),
                (&plan, index),
                &mut progress,
            )
            .await;
        let status = match &result {
            Ok(Served::Done) => FetchStatus::Completed,
            _ => FetchStatus::Interrupted,
        };
        lock(&self.shared.commands).finish_fetch(index, progress.messages, progress.bytes, status);
        if let (Ok(Served::Done), Some(scan)) = (&result, &scan) {
            // A star after this verification answer (the window is open): the next verification must see it.
            let later = lock(&self.shared.behavior).take_star_after_verify(&served_uids);
            let options = crate::mutate::Options {
                base_highest: fallback_modseq,
                expunge_bumps_modseq: self.shared.expunge_bumps_modseq,
            };
            for op in later {
                let _ = scan.mutate(&[op], options);
            }
        }
        match result? {
            Served::Done => Ok(Flow::Continue),
            Served::Cut => Ok(Flow::Close),
        }
    }

    /// Writes the responses of `rows`, then the tagged line.
    async fn serve_ids(
        &mut self,
        tag: &str,
        rows: &[Row],
        (stray_uid, fallback_modseq): (u32, u64),
        (plan, index): (&FetchPlan, Option<usize>),
        progress: &mut Progress,
    ) -> io::Result<Served> {
        let buffer_all = self.answer_prologue(plan).await;
        let stray_seq = u32::try_from(rows.len())
            .unwrap_or(u32::MAX)
            .saturating_add(1);
        let stray = (stray_uid, stray_seq);
        let mut out: Vec<u8> = Vec::with_capacity(SEGMENT_BYTES);
        let mut pending = 0u32;
        let mut produced = 0u32;
        for row in rows {
            let modseq = self.condstore.then_some(row.modseq);
            if plan.drop_after == Some(produced) {
                // Cut inside a response: half of it.
                let mut whole = Vec::new();
                write_response(&mut whole, row, modseq, None, stray);
                out.extend_from_slice(whole.get(..whole.len() / 2).unwrap_or_default());
                self.flush(&mut out, plan, progress).await?;
                progress.messages += pending;
                return Ok(Served::Cut);
            }
            write_response(&mut out, row, modseq, plan.ids_poison, stray);
            if plan.ids_poison == Some(IdsPoison::DuplicateUid) {
                pending += 1;
                produced += 1;
            }
            pending += 1;
            produced += 1;
            if let Some(every) = plan.unsolicited_every
                && produced.is_multiple_of(every)
            {
                let inside = (produced / every) % 2 == 1;
                let line = if inside {
                    unsolicited_line(row.seq, row.uid, modseq)
                } else {
                    let outside = modseq.map(|_| fallback_modseq);
                    unsolicited_line(stray_seq, stray_uid, outside)
                };
                out.extend_from_slice(line.as_bytes());
            }
            if !buffer_all && out.len() >= SEGMENT_BYTES {
                self.flush(&mut out, plan, progress).await?;
                progress.messages += pending;
                pending = 0;
            }
        }
        self.answer_epilogue(tag, out, plan, (index, pending, buffer_all), progress)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> Row {
        Row {
            seq: 3,
            uid: 17,
            msgid: 1_000,
            flags: vec!["\\Seen".to_owned(), "\\Flagged".to_owned()],
            modseq: 9,
        }
    }

    fn text(poison: Option<IdsPoison>, modseq: Option<u64>) -> String {
        let mut out = Vec::new();
        write_response(&mut out, &row(), modseq, poison, (99, 4));
        String::from_utf8_lossy(&out).into_owned()
    }

    #[test]
    fn an_honest_response_has_the_documented_shape() {
        assert_eq!(
            text(None, None),
            "* 3 FETCH (UID 17 X-GM-MSGID 1000 FLAGS (\\Seen \\Flagged))\r\n"
        );
        assert_eq!(
            text(None, Some(9)),
            "* 3 FETCH (UID 17 X-GM-MSGID 1000 FLAGS (\\Seen \\Flagged) MODSEQ (9))\r\n"
        );
    }

    #[test]
    fn every_poison_changes_exactly_what_it_says() {
        assert!(text(Some(IdsPoison::WrongMsgId), None).contains("X-GM-MSGID 1001"));
        assert!(text(Some(IdsPoison::HugeMsgId), None).contains(HUGE_MSGID));
        assert!(!text(Some(IdsPoison::NoMsgId), None).contains("X-GM-MSGID"));
        assert!(!text(Some(IdsPoison::NoFlags), None).contains("FLAGS"));
        let repeated = text(Some(IdsPoison::RepeatedItem), None);
        assert_eq!(repeated.matches("X-GM-MSGID").count(), 2);
        assert_eq!(text(Some(IdsPoison::DuplicateUid), None).lines().count(), 2);
        let stray = text(Some(IdsPoison::OutOfRangeUid), None);
        assert!(stray.starts_with("* 4 FETCH (UID 99 "), "{stray}");
        let many = text(Some(IdsPoison::ManyFlags), None);
        assert_eq!(many.matches("$f").count(), 33);
        let long = text(Some(IdsPoison::LongFlag), None);
        assert!(long.contains(&format!("${}", "a".repeat(64))));
        assert_eq!(
            text(Some(IdsPoison::ExtraItems), None)
                .matches("X-FAKE-")
                .count(),
            9
        );
        let unsolicited = text(Some(IdsPoison::Unsolicited), None);
        assert!(unsolicited.ends_with("* 3 FETCH (UID 17 FLAGS (\\Seen))\r\n"));
        assert!(text(Some(IdsPoison::Garbage), None).contains("((((\u{1}"));
    }

    fn command(set: &str, items: &str) -> Command {
        let line = format!("UID FETCH {set} {items}");
        let mut builder = super::super::parser::Builder::new();
        builder.feed(format!("{set} {items}").as_bytes()).ok();
        let args = builder.finish().unwrap_or_default();
        Command {
            tag: "T".into(),
            verb: "UID FETCH".into(),
            args,
            raw: line,
        }
    }

    #[test]
    fn only_the_exact_line_over_a_canonical_set_is_an_ids_fetch() {
        let ok = command("5,9:12", IDS_ITEMS);
        assert_eq!(ids_exact(&ok), Some(vec![(5, 5), (9, 12)]));
        for (set, items) in [
            ("1,2", IDS_ITEMS),
            ("1:*", IDS_ITEMS),
            ("5", "(UID FLAGS X-GM-MSGID)"),
            ("5", "(UID X-GM-MSGID)"),
            ("5", "(uid X-GM-MSGID FLAGS)"),
            ("5", "(UID X-GM-MSGID FLAGS X-GM-LABELS)"),
            ("5", "(UID X-GM-MSGID FLAGS) (CHANGEDSINCE 5)"),
            ("5", "(UID X-GM-MSGID FLAGS BODY.PEEK[])"),
        ] {
            assert_eq!(ids_exact(&command(set, items)), None, "{set} {items}");
        }
        let mut spaced = command("5", IDS_ITEMS);
        spaced.raw = "UID FETCH 5  (UID X-GM-MSGID FLAGS)".into();
        assert_eq!(ids_exact(&spaced), None, "byte for byte");
    }
}
