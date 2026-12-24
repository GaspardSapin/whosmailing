//! `SELECT` and `UID MOVE` of the Trash move (spec 07 sections 5.2 and 12), served only when the fake runs with
//! `TrashMoveMode::On` or `OnWithoutMove`. With the mode `Off` neither verb reaches this file: both are answered
//! `NO [CANNOT] not implemented`, as before step 7.
//!
//! * `SELECT "<name>"` opens any listed, selectable mailbox read-write (the oracle, not the fake, rejects a `SELECT`
//!   that is not `\All`) and answers the counters and `OK [READ-WRITE]`.
//! * `UID MOVE <set> "<destination>"` needs a `SELECT`ed `\All` mailbox that holds a scan layout and the `\Trash`
//!   mailbox as destination. For each existing UID of the set, ascending, the message leaves All Mail (a delete of
//!   the overlay) and is appended to Trash with the next Trash UID, the same `X-GM-MSGID`, its flags and the label
//!   `\Trash`. The answer is `* OK [COPYUID <trash validity> <source set> <destination set>]`, one `* n EXPUNGE` per
//!   message (the sequence number shifts as each is removed) and the tagged `OK`. A UID that does not exist is skipped
//!   silently. A set that parses is served even when it is not canonical (a real server would), and the record says
//!   it was not. Moving out of Trash, or anywhere but Trash, is `NO [CANNOT]`.
//!
//! Every `UID MOVE` is recorded (`MoveRecord`), whatever it answered, and the move and the Trash append are one step
//! under the Trash lock, so a concurrent `UID MOVE` or test mutation sees the mailbox before or after it.

use std::io;
use std::sync::Arc;

use tokio::io::{AsyncRead, AsyncWrite};

use super::fetch::parse_set;
use super::parser::Token;
use super::uidset;
use super::{Command, Connection, Flow, State, response};
use crate::config::TrashMoveMode;
use crate::faults::MoveRefusal;
use crate::layout::Moved;
use crate::log::{self, MAX_MOVE_UIDS, MoveAnswer, MoveRecord, SelectRecord};
use crate::mailstore::wire_name;
use crate::mutate::{Mutation, Options};
use crate::state::lock;
use crate::trash::mailbox::flags_to_bits;

/// Bytes of the client text kept in a record (a canonical set is at most 8,192).
const MAX_RECORDED_TEXT: usize = 8200;
/// Bytes of the raw text kept for a `SELECT` that did not parse.
const MAX_UNPARSED_SELECT_TEXT: usize = 256;
/// Untagged lines of `Fault::MoveHugeResponse`, 1 KiB each: 320 KiB, over a client's 256 KiB response cap.
const HUGE_RESPONSE_LINES: usize = 320;
/// Bytes of one such line, CRLF included.
const HUGE_LINE_BYTES: usize = 1024;
/// The `COPYUID` of `Fault::MoveBadCopyUid`: a zero validity, a descending set with a UID nobody asked for and a
/// number over `u32`, none of it canonical.
const BAD_COPYUID: &str =
    "* OK [COPYUID 0 4294967295,1:00 99999999999999999999] Fake: hostile COPYUID\r\n";

/// What the move step did, decided without an `.await` while the Trash lock was held.
enum Applied {
    /// The messages that left (with their Trash UIDs) and the `UIDVALIDITY` of Trash.
    Done(Vec<(Moved, u32)>, u32),
    /// Refused with this tagged text, nothing moved.
    Refused(&'static str),
    /// A message left All Mail and could not be placed in Trash (unreachable: `has_room` counted them).
    Lost,
}

/// What the checks before the faults decided.
enum Verdict {
    /// Serve it.
    Go { source: usize },
    /// Refuse with this tagged text and answer class.
    Refuse(&'static str, MoveAnswer),
}

impl<S: AsyncRead + AsyncWrite + Unpin> Connection<S> {
    /// `SELECT <mailbox>` (read-write). A failed one leaves no mailbox selected.
    pub(super) async fn select(&mut self, command: &Command, account: usize) -> io::Result<Flow> {
        let tag = command.tag.as_str();
        let [Token::Atom(_) | Token::Str(_)] = command.args.as_slice() else {
            // Recorded too, so that the oracle sees a SELECT with options or extra arguments.
            lock(&self.shared.commands).add_select(SelectRecord {
                conn: self.id,
                tag: log::logged_tag(tag),
                at: self.last_position,
                parsed: false,
                requested: log::sanitize(
                    command.raw.split_once(' ').map_or("", |(_, rest)| rest),
                    MAX_UNPARSED_SELECT_TEXT,
                ),
                accepted: false,
                is_all: false,
            });
            let reply = format!("{tag} BAD Could not parse command\r\n");
            return self.reply(reply.into_bytes()).await;
        };
        let name = command
            .args
            .first()
            .and_then(Token::text)
            .unwrap_or_default();
        self.state = State::Authenticated { account };
        let found = self.find_mailbox(account, name).map(|(index, mailbox)| {
            let all = mailbox
                .attributes
                .iter()
                .any(|a| a.eq_ignore_ascii_case("\\All"));
            (index, all)
        });
        let record = SelectRecord {
            conn: self.id,
            tag: log::logged_tag(tag),
            at: self.last_position,
            parsed: true,
            requested: log::sanitize(name, MAX_RECORDED_TEXT),
            accepted: found.is_some(),
            is_all: found.is_some_and(|(_, all)| all),
        };
        lock(&self.shared.commands).add_select(record);
        let Some((index, _)) = found else {
            let reply = format!("{tag} NO [NONEXISTENT] Unknown Mailbox (Failure)\r\n");
            return self.reply(reply.into_bytes()).await;
        };
        let Some(mut mailbox) = self
            .shared
            .accounts
            .get(account)
            .and_then(|a| a.mailboxes.get(index))
            .cloned()
        else {
            let reply = format!("{tag} BAD Command received in Invalid state.\r\n");
            return self.reply(reply.into_bytes()).await;
        };
        if let Some(scan) = mailbox.scan.clone() {
            // A new UIDVALIDITY between the client's EXAMINE and this SELECT (it stays for good).
            let new_validity = lock(&self.shared.behavior).take_select_uidvalidity();
            if let Some(value) = new_validity {
                let options = Options {
                    base_highest: mailbox.highest_modseq.unwrap_or(1),
                    expunge_bumps_modseq: self.shared.expunge_bumps_modseq,
                };
                let _ = scan.mutate(&[Mutation::NewUidValidity(value)], options);
            }
            scan.apply_counters(&mut mailbox);
        }
        self.apply_trash_counters(account, index, &mut mailbox);
        let no_condstore = lock(&self.shared.behavior).no_condstore();
        let with_modseq = self.condstore && self.shared.examine_reports_modseq && !no_condstore;
        self.state = State::Selected {
            account,
            mailbox: index,
        };
        self.open_view(account, index);
        let mut out = Vec::new();
        response::select_lines(&mailbox, with_modseq, &mut out);
        if no_condstore {
            out.extend_from_slice(response::NOMODSEQ_LINE.as_bytes());
        }
        out.extend_from_slice(format!("{tag} OK [READ-WRITE] Selected. (Success)\r\n").as_bytes());
        self.reply(out).await
    }

    /// `UID MOVE <set> <destination>` (see the module text).
    pub(super) async fn uid_move(&mut self, command: &Command, account: usize) -> io::Result<Flow> {
        let tag = command.tag.as_str();
        let (set_text, destination) = match command.args.as_slice() {
            [set, destination] => (
                set.text().unwrap_or_default(),
                destination.text().unwrap_or_default(),
            ),
            _ => ("", ""),
        };
        let well_formed = matches!(
            command.args.as_slice(),
            [
                Token::Atom(_) | Token::Str(_),
                Token::Atom(_) | Token::Str(_)
            ]
        );

        let shared = Arc::clone(&self.shared);
        let acct = shared.accounts.get(account);
        let open = self.open_mailbox();
        let selected = match self.state {
            State::Selected { mailbox, .. } => Some(mailbox),
            _ => None,
        };
        let source_box = selected.and_then(|i| acct.and_then(|a| a.mailboxes.get(i)));
        let source_is_all = source_box.is_some_and(|m| {
            m.scan.is_some() && m.attributes.iter().any(|a| a.eq_ignore_ascii_case("\\All"))
        });
        let uid_max = source_box
            .map(|m| m.scan.as_ref().map_or(m.uid_next, |s| s.uid_next()))
            .unwrap_or(1)
            .saturating_sub(1);
        let destination_index =
            acct.and_then(|a| a.mailboxes.iter().position(|m| wire_name(m) == destination));
        let destination_is_trash = destination_index.is_some_and(|d| {
            acct.is_some_and(|a| {
                let store = lock(&a.trash);
                store.active && store.mailbox == Some(d)
            })
        });
        let canonical = uidset::canonical(set_text);
        let ranges = canonical
            .clone()
            .or_else(|| parse_set(set_text, uid_max.max(1)));
        let requested = ranges.as_deref().map_or(0, uidset::covered);
        let uids = match &ranges {
            Some(r) if requested <= u64::from(MAX_MOVE_UIDS) => uidset::expand(r),
            _ => Vec::new(),
        };
        let record = MoveRecord {
            conn: self.id,
            tag: log::logged_tag(tag),
            at: self.last_position,
            selected: source_box.map(|m| m.name.clone()),
            selected_is_all: source_is_all,
            well_formed,
            set: log::sanitize(set_text, MAX_RECORDED_TEXT),
            set_valid: ranges.is_some(),
            set_canonical: canonical.is_some(),
            requested: u32::try_from(requested).unwrap_or(u32::MAX),
            uids: uids.clone(),
            destination: log::sanitize(destination, MAX_RECORDED_TEXT),
            destination_is_trash,
            moved: Vec::new(),
            answer: MoveAnswer::Interrupted,
        };
        let index = lock(&self.shared.commands).begin_move(record);

        let verdict = if self.shared.trash_move == TrashMoveMode::OnWithoutMove {
            Verdict::Refuse("BAD Unknown command", MoveAnswer::Bad)
        } else if !well_formed {
            Verdict::Refuse("BAD Could not parse command", MoveAnswer::Bad)
        } else if open.is_none() {
            Verdict::Refuse("BAD Command received in Invalid state.", MoveAnswer::Bad)
        } else if selected.is_none() {
            Verdict::Refuse("NO [READ-ONLY] Mailbox is read-only", MoveAnswer::No)
        } else if !source_is_all {
            Verdict::Refuse("NO [CANNOT] UID MOVE only from All Mail", MoveAnswer::No)
        } else if destination_index.is_none() {
            Verdict::Refuse("NO [TRYCREATE] Unknown destination mailbox", MoveAnswer::No)
        } else if !destination_is_trash {
            Verdict::Refuse("NO [CANNOT] UID MOVE only to Trash", MoveAnswer::No)
        } else if ranges.is_none() {
            Verdict::Refuse("BAD Invalid sequence set", MoveAnswer::Bad)
        } else if requested > u64::from(MAX_MOVE_UIDS) {
            Verdict::Refuse("NO [CANNOT] Too many UIDs in one MOVE", MoveAnswer::No)
        } else {
            Verdict::Go {
                source: selected.unwrap_or_default(),
            }
        };
        let source = match verdict {
            Verdict::Go { source } => source,
            Verdict::Refuse(text, answer) => {
                return self.finish_refused(tag, index, text, answer).await;
            }
        };

        let plan = lock(&self.shared.behavior).plan_move();
        if !plan.slow.is_zero() {
            tokio::time::sleep(plan.slow).await;
        }
        if plan.drop_before {
            lock(&self.shared.commands).finish_move(index, Vec::new(), MoveAnswer::DroppedBefore);
            return Ok(Flow::Close);
        }
        match plan.refusal {
            Some(MoveRefusal::Bad) => {
                return self
                    .finish_refused(tag, index, "BAD Fake: refused", MoveAnswer::Bad)
                    .await;
            }
            Some(MoveRefusal::No(code)) => {
                let text = if code.is_empty() {
                    "NO Fake: refused".to_owned()
                } else {
                    format!("NO [{code}] Fake: refused")
                };
                let reply = format!("{tag} {text}\r\n");
                lock(&self.shared.commands).finish_move(index, Vec::new(), MoveAnswer::No);
                return self.reply(reply.into_bytes()).await;
            }
            Some(MoveRefusal::Throttled) => {
                let text = super::fetch::THROTTLED_TEXT;
                let reply = format!("{tag} {text}\r\n");
                lock(&self.shared.commands).finish_move(index, Vec::new(), MoveAnswer::Throttled);
                return self.reply(reply.into_bytes()).await;
            }
            None => {}
        }

        // The mailbox as it was just before the move, for `Fault::ViewDelay`.
        let before = acct
            .and_then(|a| a.mailboxes.get(source))
            .and_then(|m| m.scan.as_ref())
            .map(|scan| scan.snapshot());
        // The move itself: one step under the Trash lock (no `.await` inside).
        let applied = {
            let scan = acct
                .and_then(|a| a.mailboxes.get(source))
                .and_then(|m| m.scan.clone());
            match (acct, scan) {
                (Some(acct), Some(scan)) => {
                    let mut store = lock(&acct.trash);
                    if !store.has_room(uids.len()) {
                        Applied::Refused("NO [CANNOT] Trash has no UID left")
                    } else {
                        let options = Options {
                            base_highest: acct
                                .mailboxes
                                .get(source)
                                .and_then(|m| m.highest_modseq)
                                .unwrap_or(1),
                            expunge_bumps_modseq: shared.expunge_bumps_modseq,
                        };
                        let limit = plan
                            .partial
                            .map(|k| usize::try_from(k).unwrap_or(usize::MAX));
                        match scan.move_out(&uids, limit, options) {
                            Ok(moved) => {
                                let mut placed = Vec::with_capacity(moved.len());
                                let mut lost = false;
                                for item in moved {
                                    let bits = flags_to_bits(&item.message.flags);
                                    match store.push(item.uid, item.message.gm_msgid, bits) {
                                        Some(trash_uid) => placed.push((item, trash_uid)),
                                        None => lost = true,
                                    }
                                }
                                if lost {
                                    Applied::Lost
                                } else {
                                    Applied::Done(placed, store.uid_validity)
                                }
                            }
                            Err(_) => Applied::Refused("NO [CANNOT] Could not move"),
                        }
                    }
                }
                _ => Applied::Refused("NO [CANNOT] UID MOVE only from All Mail"),
            }
        };
        let (placed, validity) = match applied {
            Applied::Done(placed, validity) => (placed, validity),
            Applied::Refused(text) => {
                return self.finish_refused(tag, index, text, MoveAnswer::No).await;
            }
            Applied::Lost => return self.finish_lost(index).await,
        };
        let moved_uids: Vec<u32> = placed.iter().map(|(m, _)| m.uid).collect();
        let count = u32::try_from(placed.len()).unwrap_or(u32::MAX);
        if let Some(before) = before {
            lock(&self.shared.behavior).veil_move(before, moved_uids.clone(), &plan);
        }
        // The session that moved is told by its own `EXPUNGE` lines: its view is current.
        self.refresh_view(account);
        if plan.drop_after {
            lock(&self.shared.commands).finish_move(
                index,
                moved_uids,
                MoveAnswer::DroppedAfter { moved: count },
            );
            return Ok(Flow::Close);
        }

        let mut out = String::new();
        if plan.huge_response {
            let filler = "x".repeat(HUGE_LINE_BYTES - "* OK [ALERT] \r\n".len());
            for _ in 0..HUGE_RESPONSE_LINES {
                out.push_str("* OK [ALERT] ");
                out.push_str(&filler);
                out.push_str("\r\n");
            }
        }
        if plan.bad_copyuid {
            out.push_str(BAD_COPYUID);
        } else if !placed.is_empty() {
            let trash_uids: Vec<u32> = placed.iter().map(|(_, uid)| *uid).collect();
            out.push_str(&format!(
                "* OK [COPYUID {validity} {} {}] Moved to Trash.\r\n",
                uidset::format(&moved_uids),
                uidset::format(&trash_uids)
            ));
        }
        for (item, _) in &placed {
            out.push_str(&format!("* {} EXPUNGE\r\n", item.expunge_seq));
        }
        if plan.extra_expunge {
            out.push_str("* 1 EXPUNGE\r\n");
        }
        out.push_str(&format!("{tag} OK Success\r\n"));
        // The record is complete before the tagged line leaves.
        lock(&self.shared.commands).finish_move(index, moved_uids, MoveAnswer::Ok { moved: count });
        self.reply(out.into_bytes()).await
    }

    /// Completes the record of a refused `UID MOVE` and sends its tagged line.
    async fn finish_refused(
        &mut self,
        tag: &str,
        index: Option<usize>,
        text: &str,
        answer: MoveAnswer,
    ) -> io::Result<Flow> {
        lock(&self.shared.commands).finish_move(index, Vec::new(), answer);
        self.reply(format!("{tag} {text}\r\n").into_bytes()).await
    }

    /// The unreachable case of a Trash that ran out of UIDs after `has_room` said there was room: the connection
    /// is closed (a message may already have left All Mail), never answered `OK`.
    async fn finish_lost(&mut self, index: Option<usize>) -> io::Result<Flow> {
        lock(&self.shared.commands).finish_move(index, Vec::new(), MoveAnswer::Interrupted);
        Ok(Flow::Close)
    }
}
