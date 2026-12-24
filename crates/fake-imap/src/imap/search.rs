//! `UID SEARCH UID <lo>:<hi>` (spec 05 sections 5.1 and 12): the sync's deletion check. The answer is one
//! `* SEARCH <uid> <uid> ...` line with the UIDs of the window that exist, ascending (`* SEARCH` when none),
//! then `OK Success`.
//!
//! Only that exact command is served, byte for byte, over one canonical `lo:hi` of at most 20,000 UIDs. Any
//! other criterion (`ALL`, `NOT SEEN`, `RETURN (...)`, `CHARSET`...), and a bare `SEARCH`, is answered `NO
//! [CANNOT]` and recorded with `criteria_exact: false`, which fails `assert_read_only`. Only an `EXAMINE`d
//! connection is judged and served. The faults of `Fault::PoisonSearch` break the answer in the ways a
//! hostile or buggy server could.

use std::fmt::Write as _;
use std::io;

use tokio::io::{AsyncRead, AsyncWrite};

use super::fetch::{OK_TEXT, Progress, THROTTLED_TEXT, canonical_range, unsolicited_line};
use super::{Command, Connection, Flow};
use crate::config::SearchPoison;
use crate::log::{self, FetchStatus, SearchRecord};
use crate::state::lock;

use super::parser::Token;

/// Most UIDs of one window (`20,000 x 11 bytes` stays under the client's 256 KiB line cap).
const SEARCH_WINDOW_UIDS: u32 = 20_000;
/// Lines of the `SearchPoison::TooMany` answer (the client allows four).
const TOO_MANY_LINES: usize = 5;
/// Bytes of a `SearchPoison::SplitLine` answer written one at a time.
const SPLIT_BYTES: usize = 4096;
/// The text the `Garbage` poison appends to the numbers.
const GARBAGE_TAIL: &str = "x9";

/// The window of a command that is byte for byte `UID SEARCH UID lo:hi` with `lo:hi` canonical.
fn search_exact(command: &Command) -> Option<(u32, u32)> {
    if command.verb != "UID SEARCH" {
        return None;
    }
    let [Token::Atom(keyword), Token::Atom(set)] = command.args.as_slice() else {
        return None;
    };
    if keyword != "UID" {
        return None;
    }
    let range = canonical_range(set, SEARCH_WINDOW_UIDS)?;
    (command.raw == format!("UID SEARCH UID {set}")).then_some(range)
}

/// One `* SEARCH` line: the numbers one space apart, then `tail` (a space is added before it), then CRLF.
fn search_line(numbers: &[u32], tail: Option<&str>) -> String {
    let mut line = String::from("* SEARCH");
    for n in numbers {
        let _ = write!(line, " {n}");
    }
    if let Some(tail) = tail {
        line.push(' ');
        line.push_str(tail);
    }
    line.push_str("\r\n");
    line
}

/// The answer lines for the UIDs of a window, shaped by the poison (`None`: the honest answer). `hi` is the
/// top of the window.
fn render(uids: &[u32], hi: u32, poison: Option<SearchPoison>) -> String {
    let mut list = uids.to_vec();
    match poison {
        Some(SearchPoison::Empty) => list.clear(),
        Some(SearchPoison::Truncated) => list.truncate(list.len() / 2),
        Some(SearchPoison::Unsorted) => list.reverse(),
        Some(SearchPoison::Duplicate) => {
            if let Some(dup) = list.get(1).or_else(|| list.first()).copied() {
                list.insert(2.min(list.len()), dup);
            }
        }
        Some(SearchPoison::OutOfRange) => list.push(hi.saturating_add(1)),
        Some(SearchPoison::Garbage) => return search_line(&list, Some(GARBAGE_TAIL)),
        Some(SearchPoison::TooMany) => {
            let per_line = list.len().div_ceil(TOO_MANY_LINES).max(1);
            let mut chunks = list.chunks(per_line);
            let mut text = String::new();
            for _ in 0..TOO_MANY_LINES {
                text.push_str(&search_line(chunks.next().unwrap_or_default(), None));
            }
            return text;
        }
        Some(SearchPoison::SplitLine) | None => {}
    }
    search_line(&list, None)
}

impl<S: AsyncRead + AsyncWrite + Unpin> Connection<S> {
    /// `UID SEARCH ...` and bare `SEARCH ...` on an `EXAMINE`d connection.
    pub(super) async fn uid_search(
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
        let ceiling = selected.highest_modseq.unwrap_or(1);
        let exact = search_exact(command);
        let (lo, hi) = exact.unwrap_or((0, 0));
        let record = SearchRecord {
            conn: self.id,
            tag: log::logged_tag(tag),
            lo,
            hi,
            uids_sent: 0,
            bytes: 0,
            criteria_exact: exact.is_some(),
            status: FetchStatus::Interrupted,
        };
        let index = lock(&self.shared.commands).begin_search(record);
        let Some((lo, hi)) = exact else {
            let reply = format!("{tag} NO [CANNOT] this fake serves only UID SEARCH UID lo:hi\r\n");
            lock(&self.shared.commands).finish_search(
                index,
                0,
                reply.len() as u64,
                FetchStatus::Refused,
            );
            return self.reply(reply.into_bytes()).await;
        };
        let state = scan.as_ref().map(|s| s.snapshot());
        let uids: Vec<u32> = state.as_ref().map_or_else(Vec::new, |state| {
            state.uids.range(lo, hi).map(|(uid, _)| uid).collect()
        });
        let plan = lock(&self.shared.behavior).plan_fetch(uids.len() as u64);
        if plan.throttled {
            let reply = format!("{tag} {THROTTLED_TEXT}\r\n");
            lock(&self.shared.commands).finish_search(
                index,
                0,
                reply.len() as u64,
                FetchStatus::Throttled,
            );
            return self.reply(reply.into_bytes()).await;
        }
        let buffer_all = self.answer_prologue(&plan).await;

        let mut out = String::new();
        let condstore = self.condstore;
        let injected = |state: Option<&crate::mutate::Overlay>| -> String {
            let mut text = String::new();
            if plan.unsolicited_every.is_some() {
                let inside = uids.first().copied().unwrap_or(lo);
                let seq = state.and_then(|s| s.uids.seq(inside)).unwrap_or(1);
                let modseq =
                    |uid: u32| condstore.then(|| state.map_or(ceiling, |s| s.modseq(uid, ceiling)));
                text.push_str(&unsolicited_line(seq, inside, modseq(inside)));
                let outside = hi.saturating_add(1);
                let outside_seq = state.map_or(1, |s| s.uids.len().saturating_add(1));
                text.push_str(&unsolicited_line(outside_seq, outside, modseq(outside)));
            }
            text
        };
        out.push_str(&injected(state.as_deref()));
        out.push_str(&render(&uids, hi, plan.search_poison));
        out.push_str(&injected(state.as_deref()));
        let mut bytes = out.into_bytes();

        let mut progress = Progress::default();
        if plan.drop_after.is_some() {
            // Cut inside the answer: the first half of it, then close.
            bytes.truncate(bytes.len() / 2);
            self.flush(&mut bytes, &plan, &mut progress).await?;
            lock(&self.shared.commands).finish_search(
                index,
                0,
                progress.bytes,
                FetchStatus::Interrupted,
            );
            return Ok(Flow::Close);
        }
        bytes.extend_from_slice(format!("{tag} {OK_TEXT}\r\n").as_bytes());
        // The record is complete before the tagged line leaves.
        lock(&self.shared.commands).finish_search(
            index,
            u32::try_from(uids.len()).unwrap_or(u32::MAX),
            bytes.len() as u64,
            FetchStatus::Completed,
        );
        if plan.search_poison == Some(SearchPoison::SplitLine) {
            let split = SPLIT_BYTES.min(bytes.len());
            let (head, tail) = bytes.split_at(split);
            for byte in head {
                self.write_raw(std::slice::from_ref(byte)).await?;
            }
            self.write_raw(tail).await?;
            return Ok(Flow::Continue);
        }
        if buffer_all {
            return self.reply(bytes).await;
        }
        self.flush(&mut bytes, &plan, &mut progress).await?;
        Ok(Flow::Continue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_honest_answer_is_one_ascending_line_or_a_bare_keyword() {
        assert_eq!(render(&[4, 9, 17], 20, None), "* SEARCH 4 9 17\r\n");
        assert_eq!(render(&[], 20, None), "* SEARCH\r\n");
    }

    #[test]
    fn every_poison_breaks_the_answer_in_its_own_way() {
        let uids = [4, 9, 17, 18];
        let render = |p| render(&uids, 20, Some(p));
        assert_eq!(render(SearchPoison::Empty), "* SEARCH\r\n");
        assert_eq!(render(SearchPoison::Truncated), "* SEARCH 4 9\r\n");
        assert_eq!(render(SearchPoison::Unsorted), "* SEARCH 18 17 9 4\r\n");
        assert_eq!(render(SearchPoison::Duplicate), "* SEARCH 4 9 9 17 18\r\n");
        assert_eq!(
            render(SearchPoison::OutOfRange),
            "* SEARCH 4 9 17 18 21\r\n"
        );
        assert_eq!(render(SearchPoison::Garbage), "* SEARCH 4 9 17 18 x9\r\n");
        let many = render(SearchPoison::TooMany);
        assert_eq!(many.matches("* SEARCH").count(), 5);
        let numbers: Vec<&str> = many.lines().flat_map(|l| l.split(' ').skip(2)).collect();
        assert_eq!(numbers, ["4", "9", "17", "18"]);
        assert_eq!(render(SearchPoison::SplitLine), "* SEARCH 4 9 17 18\r\n");
    }

    #[test]
    fn poisons_survive_degenerate_windows() {
        for poison in [
            SearchPoison::Empty,
            SearchPoison::Truncated,
            SearchPoison::Unsorted,
            SearchPoison::Duplicate,
            SearchPoison::OutOfRange,
            SearchPoison::Garbage,
            SearchPoison::TooMany,
            SearchPoison::SplitLine,
        ] {
            for uids in [&[][..], &[7][..], &[7, 8][..]] {
                let text = render(uids, 10, Some(poison));
                assert!(
                    text.starts_with("* SEARCH") && text.ends_with("\r\n"),
                    "{text:?}"
                );
            }
        }
        assert_eq!(
            render(&[7], 10, Some(SearchPoison::Duplicate)),
            "* SEARCH 7 7\r\n"
        );
    }
}
