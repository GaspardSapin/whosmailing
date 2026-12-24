//! The `CHANGEDSINCE` fetch of the sync (spec 05 sections 5.1 and 12): `UID FETCH <lo>:<hi> (UID FLAGS
//! X-GM-LABELS) (CHANGEDSINCE <n>)` answers, in ascending UID order, a `* seq FETCH (UID u FLAGS (..) X-GM-LABELS
//! (..) MODSEQ (m))` for every message of the window whose mod-sequence is above `n`, then `OK Success`.
//!
//! The command is checked byte for byte by `fetch.rs` before it gets here. The modifier enables CONDSTORE on the
//! connection (RFC 7162 section 3.1), so the `MODSEQ` of later header fetches appears too. Under
//! `Fault::NoCondstore` the modifier is an unknown one and the command is answered `BAD`.

use std::fmt::Write as _;
use std::io;
use std::sync::Arc;

use tokio::io::{AsyncRead, AsyncWrite};

use super::Connection;
use super::Flow;
use super::fetch::{MAX_MODSEQ, Progress, SEGMENT_BYTES, Served, THROTTLED_TEXT, unsolicited_line};
use crate::config::ChangesPoison;
use crate::faults::FetchPlan;
use crate::layout::ScanMailbox;
use crate::log::FetchStatus;
use crate::mailstore::{GeneratedMessage, label_wire};
use crate::mutate::Overlay;
use crate::state::lock;
#[cfg(test)]
use crate::{layout::MessageMix, mailstore::generate_headers};

/// A response that is not IMAP (`ChangesPoison::Garbage`).
const GARBAGE_LINE: &str = "* 1 FETCH (UID ((((\u{1} {zz}\r\n";

/// Appends `* seq FETCH (UID u FLAGS (..) X-GM-LABELS (..) MODSEQ (m))` for a message. Output: the line's
/// length in bytes.
fn write_change(out: &mut Vec<u8>, seq: u32, message: &GeneratedMessage, modseq: u64) -> usize {
    let mut line = String::with_capacity(160);
    let _ = write!(
        line,
        "* {seq} FETCH (UID {} FLAGS ({}) X-GM-LABELS (",
        message.uid,
        message.flags.join(" ")
    );
    for (i, label) in message.labels.iter().enumerate() {
        if i > 0 {
            line.push(' ');
        }
        label_wire(label, &mut line);
    }
    let _ = write!(line, ") MODSEQ ({modseq}))\r\n");
    out.extend_from_slice(line.as_bytes());
    line.len()
}

impl<S: AsyncRead + AsyncWrite + Unpin> Connection<S> {
    /// Serves one exact changes command (`fetch.rs` has logged and validated it). `fallback_modseq` is the
    /// mailbox's configured `HIGHESTMODSEQ`, the ceiling of the modseq of messages nothing touched.
    pub(super) async fn changes_fetch(
        &mut self,
        tag: &str,
        scan: Option<Arc<ScanMailbox>>,
        fallback_modseq: u64,
        (lo, hi): (u32, u32),
        since: u64,
        index: Option<usize>,
    ) -> io::Result<Flow> {
        if lock(&self.shared.behavior).no_condstore() {
            let reply = format!("{tag} BAD Unknown FETCH modifier\r\n");
            lock(&self.shared.commands).finish_fetch(
                index,
                0,
                reply.len() as u64,
                FetchStatus::Refused,
            );
            return self.reply(reply.into_bytes()).await;
        }
        self.condstore = true;
        let view = scan.map(|s| {
            let state = s.snapshot();
            (s, state)
        });
        let entries: Vec<(u32, u32, u64)> = view.as_ref().map_or_else(Vec::new, |(_, state)| {
            state
                .uids
                .range(lo, hi)
                .filter_map(|(uid, seq)| {
                    let modseq = state.modseq(uid, fallback_modseq);
                    (modseq > since).then_some((uid, seq, modseq))
                })
                .collect()
        });
        let plan = lock(&self.shared.behavior).plan_fetch(entries.len() as u64);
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
            .serve_changes(
                tag,
                view.as_ref().map(|(s, state)| (s.as_ref(), state.as_ref())),
                &entries,
                (hi, fallback_modseq),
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

    /// Writes the change responses (`entries`: uid, sequence number, modseq), then the tagged line.
    async fn serve_changes(
        &mut self,
        tag: &str,
        view: Option<(&ScanMailbox, &Overlay)>,
        entries: &[(u32, u32, u64)],
        (hi, fallback_modseq): (u32, u64),
        (plan, index): (&FetchPlan, Option<usize>),
        progress: &mut Progress,
    ) -> io::Result<Served> {
        let buffer_all = self.answer_prologue(plan).await;
        let stray_uid = hi.saturating_add(1);
        let stray_seq = view.map_or(1, |(_, state)| state.uids.len().saturating_add(1));
        let mut out: Vec<u8> = Vec::with_capacity(SEGMENT_BYTES + 1024);
        match plan.changes_poison {
            Some(ChangesPoison::Garbage) => out.extend_from_slice(GARBAGE_LINE.as_bytes()),
            Some(ChangesPoison::OutOfRange) => {
                let line = format!(
                    "* {stray_seq} FETCH (UID {stray_uid} FLAGS (\\Seen) X-GM-LABELS () MODSEQ ({fallback_modseq}))\r\n"
                );
                out.extend_from_slice(line.as_bytes());
            }
            Some(ChangesPoison::NoUid) => {
                let line =
                    format!("* {stray_seq} FETCH (FLAGS (\\Seen) MODSEQ ({fallback_modseq}))\r\n");
                out.extend_from_slice(line.as_bytes());
            }
            _ => {}
        }
        let mut pending = 0u32;
        let mut produced = 0u32;
        if let Some((scan, state)) = view {
            for &(uid, seq, modseq) in entries {
                let message = state.compose(scan, uid);
                if plan.drop_after == Some(produced) {
                    // Cut inside a response: half of its line.
                    let mut whole = Vec::new();
                    write_change(&mut whole, seq, &message, modseq);
                    out.extend_from_slice(whole.get(..whole.len() / 2).unwrap_or_default());
                    self.flush(&mut out, plan, progress).await?;
                    progress.messages += pending;
                    return Ok(Served::Cut);
                }
                let shown =
                    if produced == 0 && plan.changes_poison == Some(ChangesPoison::HugeModseq) {
                        MAX_MODSEQ + 1
                    } else {
                        modseq
                    };
                write_change(&mut out, seq, &message, shown);
                if plan.changes_poison == Some(ChangesPoison::Repeat) {
                    write_change(&mut out, seq, &message, shown);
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
                        unsolicited_line(seq, uid, Some(modseq))
                    } else {
                        unsolicited_line(stray_seq, stray_uid, Some(fallback_modseq))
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
        self.answer_epilogue(tag, out, plan, (index, pending, buffer_all), progress)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(uid: u32, flags: Vec<&'static str>, labels: &[&str]) -> GeneratedMessage {
        GeneratedMessage {
            flags,
            labels: labels.iter().map(|l| (*l).to_owned()).collect(),
            ..generate_headers(0, "x", &MessageMix::default(), uid)
        }
    }

    #[test]
    fn a_change_is_one_line_with_flags_labels_and_modseq() {
        let mut out = Vec::new();
        let m = message(
            9,
            vec!["\\Seen", "\\Flagged"],
            &["\\Inbox", "\u{c9}lectricit\u{e9} & Gaz", "Work"],
        );
        let len = write_change(&mut out, 4, &m, 77);
        let text = String::from_utf8_lossy(&out).into_owned();
        assert_eq!(
            text,
            "* 4 FETCH (UID 9 FLAGS (\\Seen \\Flagged) X-GM-LABELS (\\Inbox \"&AMk-lectricit&AOk- &- Gaz\" Work) MODSEQ (77))\r\n"
        );
        assert_eq!(len, text.len());
        let mut none = Vec::new();
        write_change(&mut none, 1, &message(2, vec![], &[]), 5);
        assert_eq!(
            String::from_utf8_lossy(&none),
            "* 1 FETCH (UID 2 FLAGS () X-GM-LABELS () MODSEQ (5))\r\n"
        );
    }
}
