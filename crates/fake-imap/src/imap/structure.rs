//! The `BODYSTRUCTURE` fetch of the attachments pass (spec 06 sections 5 and 13): `UID FETCH <lo>:<hi> (UID
//! BODYSTRUCTURE)` answers, in ascending UID order, a `* seq FETCH (UID u BODYSTRUCTURE <value> [MODSEQ (m)])` for
//! every message of the window, then `OK Success`. The value is the structure the generator wrote for the message
//! (`GeneratedMessage::structure`); `MODSEQ` follows only once CONDSTORE is enabled on the connection.
//!
//! The command is checked byte for byte: one canonical `lo:hi` of at most 100,000 UIDs and the item list
//! `(UID BODYSTRUCTURE)`, nothing else. Every other list that mentions `BODYSTRUCTURE` or `BODY` stays `NO
//! [CANNOT]`, is logged with `items_exact: false` and fails `assert_read_only` (they never reach this file).
//! `Fault::PoisonStructure` and `Fault::PoisonStructureUid` break the responses; the step-4 faults (throttling,
//! drops, delays, slow link, unsolicited updates) apply as they do to the other scan-mode commands.

use std::io;
use std::sync::Arc;

use tokio::io::{AsyncRead, AsyncWrite};

use super::fetch::{
    Progress, SEGMENT_BYTES, Served, THROTTLED_TEXT, canonical_range, unsolicited_line,
};
use super::parser::Token;
use super::{Command, Connection, Flow};
use crate::config::StructurePoison;
use crate::faults::FetchPlan;
use crate::layout::ScanMailbox;
use crate::log::FetchStatus;
use crate::mutate::Overlay;
use crate::state::lock;
use crate::structure;

/// The item list of the structure fetch, parentheses included.
pub(super) const STRUCTURE_ITEMS: &str = "(UID BODYSTRUCTURE)";
/// Most UIDs of one structure window (the client's `UidRange` bound).
pub(super) const STRUCTURE_WINDOW_UIDS: u32 = 100_000;

/// The window of a command that is byte for byte `UID FETCH lo:hi (UID BODYSTRUCTURE)` with `lo:hi` canonical
/// and at most 100,000 UIDs.
pub(super) fn structure_exact(command: &Command) -> Option<(u32, u32)> {
    if command.verb != "UID FETCH" {
        return None;
    }
    let [Token::Atom(set), Token::List(items)] = command.args.as_slice() else {
        return None;
    };
    let [Token::Atom(first), Token::Atom(second)] = items.as_slice() else {
        return None;
    };
    if first != "UID" || second != "BODYSTRUCTURE" {
        return None;
    }
    let range = canonical_range(set, STRUCTURE_WINDOW_UIDS)?;
    (command.raw == format!("UID FETCH {set} {STRUCTURE_ITEMS}")).then_some(range)
}

/// Appends `* seq FETCH (UID u BODYSTRUCTURE <value> MODSEQ (m))` (`UID` and `MODSEQ` when given).
fn write_response(
    out: &mut Vec<u8>,
    seq: u32,
    uid: Option<u32>,
    value: &[u8],
    modseq: Option<u64>,
) {
    let head = match uid {
        Some(uid) => format!("* {seq} FETCH (UID {uid} BODYSTRUCTURE "),
        None => format!("* {seq} FETCH (BODYSTRUCTURE "),
    };
    out.extend_from_slice(head.as_bytes());
    out.extend_from_slice(value);
    if let Some(modseq) = modseq {
        out.extend_from_slice(format!(" MODSEQ ({modseq})").as_bytes());
    }
    out.extend_from_slice(b")\r\n");
}

impl<S: AsyncRead + AsyncWrite + Unpin> Connection<S> {
    /// Serves one exact structure command (`fetch.rs` has logged and validated it). `fallback_modseq` is the
    /// mailbox's configured `HIGHESTMODSEQ`, the ceiling of the modseq of messages nothing touched.
    pub(super) async fn structure_fetch(
        &mut self,
        tag: &str,
        scan: Option<Arc<ScanMailbox>>,
        fallback_modseq: u64,
        (lo, hi): (u32, u32),
        index: Option<usize>,
    ) -> io::Result<Flow> {
        let view = scan.map(|s| {
            let state = s.snapshot();
            (s, state)
        });
        let entries: Vec<(u32, u32)> = view
            .as_ref()
            .map_or_else(Vec::new, |(_, state)| state.uids.range(lo, hi).collect());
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
            .serve_structures(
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

    /// Writes the structure responses (`entries`: uid, sequence number), then the tagged line.
    async fn serve_structures(
        &mut self,
        tag: &str,
        view: Option<(&ScanMailbox, &Overlay)>,
        entries: &[(u32, u32)],
        (hi, fallback_modseq): (u32, u64),
        (plan, index): (&FetchPlan, Option<usize>),
        progress: &mut Progress,
    ) -> io::Result<Served> {
        let buffer_all = self.answer_prologue(plan).await;
        let stray_uid = hi.saturating_add(1);
        let stray_seq = view.map_or(1, |(_, state)| state.uids.len().saturating_add(1));
        let mut out: Vec<u8> = Vec::with_capacity(SEGMENT_BYTES + 8192);
        let mut pending = 0u32;
        let mut produced = 0u32;
        if let Some((scan, state)) = view {
            for &(uid, seq) in entries {
                let valid = scan.structure_of(uid);
                let modseq = self.condstore.then(|| state.modseq(uid, fallback_modseq));
                let poison = plan
                    .structure_poisons
                    .iter()
                    .find(|(u, _)| *u == uid)
                    .map(|(_, kind)| *kind)
                    .or(plan.structure_poison);
                if plan.drop_after == Some(produced) {
                    // Cut inside a response: half of it.
                    let mut whole = Vec::new();
                    write_response(&mut whole, seq, Some(uid), &valid, modseq);
                    out.extend_from_slice(whole.get(..whole.len() / 2).unwrap_or_default());
                    self.flush(&mut out, plan, progress).await?;
                    progress.messages += pending;
                    return Ok(Served::Cut);
                }
                match poison {
                    None => write_response(&mut out, seq, Some(uid), &valid, modseq),
                    Some(StructurePoison::Garbage) => {
                        out.extend_from_slice(
                            format!("* {seq} FETCH (UID {uid} BODYSTRUCTURE ").as_bytes(),
                        );
                        out.extend_from_slice(
                            &structure::poisoned_value(StructurePoison::Garbage, &valid)
                                .unwrap_or_default(),
                        );
                        out.extend_from_slice(b"\r\n");
                    }
                    Some(StructurePoison::TruncatedLiteral) => {
                        out.extend_from_slice(
                            format!("* {seq} FETCH (UID {uid} BODYSTRUCTURE ").as_bytes(),
                        );
                        out.extend_from_slice(
                            &structure::poisoned_value(StructurePoison::TruncatedLiteral, &valid)
                                .unwrap_or_default(),
                        );
                        self.flush(&mut out, plan, progress).await?;
                        progress.messages += pending;
                        return Ok(Served::Cut);
                    }
                    Some(StructurePoison::OutOfRangeUid) => {
                        write_response(&mut out, stray_seq, Some(stray_uid), b"NIL", None);
                        write_response(&mut out, seq, Some(uid), &valid, modseq);
                    }
                    Some(StructurePoison::DuplicateUid) => {
                        write_response(&mut out, seq, Some(uid), &valid, modseq);
                        write_response(&mut out, seq, Some(uid), &valid, modseq);
                        pending += 1;
                        produced += 1;
                    }
                    Some(StructurePoison::NoUid) => {
                        write_response(&mut out, seq, None, &valid, modseq);
                    }
                    Some(kind) => {
                        let value = structure::poisoned_value(kind, &valid).unwrap_or_default();
                        write_response(&mut out, seq, Some(uid), &value, modseq);
                    }
                }
                pending += 1;
                produced += 1;
                if let Some(every) = plan.unsolicited_every
                    && produced.is_multiple_of(every)
                {
                    let inside = (produced / every) % 2 == 1;
                    let line = if inside {
                        unsolicited_line(seq, uid, modseq)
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
        }
        self.answer_epilogue(tag, out, plan, (index, pending, buffer_all), progress)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_response_has_the_gmail_shape_with_or_without_modseq() {
        let mut out = Vec::new();
        write_response(&mut out, 12, Some(345), b"NIL", Some(9));
        write_response(&mut out, 13, Some(346), b"NIL", None);
        write_response(&mut out, 14, None, b"NIL", None);
        assert_eq!(
            String::from_utf8_lossy(&out),
            "* 12 FETCH (UID 345 BODYSTRUCTURE NIL MODSEQ (9))\r\n* 13 FETCH (UID 346 BODYSTRUCTURE NIL)\r\n* 14 FETCH (BODYSTRUCTURE NIL)\r\n"
        );
    }
}
