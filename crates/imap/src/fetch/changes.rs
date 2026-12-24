//! The changes-command loop of the `FetchReader` (spec `docs/specs/05-sync.md` sections 6.2 and 6.3).
//!
//! It reads the answer of the flags and labels read of a sync. Unlike the header read of the scan, the answer is
//! not ordered and may repeat a UID: a server that has `CONDSTORE` enabled may interleave unsolicited updates of
//! other messages, and a later answer carries the full new value of the earlier one, so the caller applies them
//! in arrival order. A response is accepted when its UID is inside the requested range and it carries `FLAGS`,
//! `X-GM-LABELS` or both; it is never the source of a new row (the engine only updates rows it has).
//!
//! The parser is the one of the header read (`parse.rs`): same cursor, same bounds, same `Malformed` outcome,
//! which makes the response `skipped`, never an error and never a panic. The one command this loop serves is
//! produced by `command.rs`; nothing in this file names a command.

use std::borrow::Cow;
use std::ops::ControlFlow;

use tokio::io::AsyncRead;
use tokio::time::Instant;

use super::parse::{self, Frame};
use super::reader::{CommandTimeouts, FETCH_REFUSED, FetchOutcome, FetchReader, Step};
use super::reader::{completion, recycle};
use super::{ChangedMessage, UidRange};
use crate::error::ImapError;

/// Responses accepted or skipped without parsing past this many per window width, plus [`EXTRA_RESPONSES`]: a
/// window of `w` UIDs holds at most `w` messages, twice that leaves room for repeats and unsolicited updates.
const RESPONSES_PER_UID: u64 = 2;
/// Responses allowed on top of `RESPONSES_PER_UID x width`.
const EXTRA_RESPONSES: u64 = 1_000;

/// The most `FETCH` responses one changes command reads before the rest are counted as skipped without being
/// parsed (spec 05 section 6.3, invariant I22).
fn response_cap(range: UidRange) -> u64 {
    let width = u64::from(range.hi()) - u64::from(range.lo()) + 1;
    width
        .saturating_mul(RESPONSES_PER_UID)
        .saturating_add(EXTRA_RESPONSES)
}

impl<R: AsyncRead + Unpin> FetchReader<R> {
    /// Reads the responses of one changes command over `range` (already sent under `tag`) and hands every
    /// accepted one to `on_change`, in arrival order.
    ///
    /// A response is accepted when its items parse, its UID is inside `range`, and `FLAGS` or `X-GM-LABELS` is
    /// present; any other `FETCH` response is counted as skipped, never an error, and so is every response past
    /// `2 x width + 1,000`. The same UID may be delivered twice. Errors: `ServerBye`, `Throttled`,
    /// `AuthRejected`, `Protocol` (`BAD`, other `NO`, a continuation request), `TooLarge`, `Timeout`, `Network`.
    /// Changes already delivered stay delivered.
    pub(crate) async fn changes<F>(
        &mut self,
        tag: &str,
        range: UidRange,
        timeouts: CommandTimeouts,
        mut on_change: F,
    ) -> Result<FetchOutcome, ImapError>
    where
        F: FnMut(ChangedMessage<'_>) -> ControlFlow<()>,
    {
        self.begin_command();
        let deadline = Instant::now() + timeouts.total;
        let cap = response_cap(range);
        let mut responses = 0_u64;
        let mut outcome = FetchOutcome::default();
        let mut scratch: Vec<Cow<'static, str>> = Vec::new();
        loop {
            let len = self.next_response(deadline, timeouts.idle).await?;
            let step = match parse::classify(self.response(len), tag.as_bytes()) {
                Frame::Fetch(body) => {
                    responses = responses.saturating_add(1);
                    if responses > cap {
                        outcome.summary.skipped = outcome.summary.skipped.saturating_add(1);
                        Step::Continue
                    } else {
                        let mut labels: Vec<Cow<'_, str>> = std::mem::take(&mut scratch);
                        labels.clear();
                        let step = match parse::parse_items(body, &mut labels) {
                            Ok(items)
                                if (range.lo()..=range.hi()).contains(&items.uid)
                                    && (items.has_flags || items.has_labels) =>
                            {
                                outcome.summary.accepted =
                                    outcome.summary.accepted.saturating_add(1);
                                outcome.summary.dropped_labels = outcome
                                    .summary
                                    .dropped_labels
                                    .saturating_add(items.dropped_labels);
                                let flow = on_change(ChangedMessage {
                                    uid: items.uid,
                                    flags: items.has_flags.then_some(items.flags),
                                    labels: items.has_labels.then_some(labels.as_slice()),
                                    modseq: items.modseq,
                                });
                                if flow.is_break() {
                                    Step::Stop
                                } else {
                                    Step::Continue
                                }
                            }
                            _ => {
                                outcome.summary.skipped = outcome.summary.skipped.saturating_add(1);
                                Step::Continue
                            }
                        };
                        scratch = recycle(labels);
                        step
                    }
                }
                Frame::Bye => Step::Fail(ImapError::ServerBye),
                Frame::Tagged(status) => Step::Done(status),
                Frame::Continuation => {
                    Step::Fail(ImapError::Protocol("unexpected continuation request"))
                }
                // Unsolicited `EXISTS`, `EXPUNGE`, `RECENT`, a stray `SEARCH`: nothing to do with this command.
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
    use crate::fetch::harness::{Chunks, End};
    use crate::options::Limits;
    use std::time::Duration;

    fn timeouts() -> CommandTimeouts {
        CommandTimeouts {
            idle: Duration::from_millis(300),
            total: Duration::from_secs(5),
        }
    }

    fn range(lo: u32, hi: u32) -> UidRange {
        UidRange::new(lo, hi).unwrap()
    }

    /// Owned copy of what the callback saw.
    type Seen = Vec<(u32, Option<u8>, Option<Vec<String>>, Option<u64>)>;

    async fn run(
        data: &str,
        chunk: usize,
        window: UidRange,
    ) -> (Seen, Result<FetchOutcome, ImapError>) {
        let mut reader = FetchReader::new(
            Chunks::new(data.as_bytes().to_vec(), vec![chunk], End::Eof),
            &Limits::default(),
        );
        let mut seen = Seen::new();
        let result = reader
            .changes("A1", window, timeouts(), |m| {
                seen.push((
                    m.uid,
                    m.flags.map(|f| f.bits()),
                    m.labels.map(|l| l.iter().map(|x| x.to_string()).collect()),
                    m.modseq,
                ));
                ControlFlow::Continue(())
            })
            .await;
        (seen, result)
    }

    #[tokio::test]
    async fn flags_labels_and_modseq_come_through_in_any_order() {
        let data = concat!(
            "* 5 FETCH (UID 41 FLAGS (\\Seen) X-GM-LABELS (\\Inbox Work) MODSEQ (900))\r\n",
            "* 6 FETCH (MODSEQ (901) X-GM-LABELS () UID 42)\r\n",
            "* 7 FETCH (FLAGS (\\Flagged \\Answered) UID 43)\r\n",
            "A1 OK Success\r\n"
        );
        for chunk in [1, 5, 4096] {
            let (seen, result) = run(data, chunk, range(1, 100)).await;
            assert_eq!(
                seen,
                [
                    (
                        41,
                        Some(1),
                        Some(vec!["\\Inbox".into(), "Work".into()]),
                        Some(900)
                    ),
                    (42, None, Some(vec![]), Some(901)),
                    (43, Some(0b110), None, None),
                ],
                "chunk {chunk}"
            );
            let summary = result.unwrap().summary;
            assert_eq!((summary.accepted, summary.skipped), (3, 0));
            assert_eq!(summary.bytes, data.len() as u64);
        }
    }

    #[tokio::test]
    async fn repeats_and_disorder_are_delivered_in_arrival_order() {
        let data = concat!(
            "* 1 FETCH (UID 50 FLAGS () MODSEQ (5))\r\n",
            "* 1 FETCH (UID 20 FLAGS (\\Seen) MODSEQ (6))\r\n",
            "* 1 FETCH (UID 50 FLAGS (\\Seen) MODSEQ (7))\r\n",
            "A1 OK done\r\n"
        );
        let (seen, result) = run(data, 4096, range(1, 100)).await;
        let order: Vec<(u32, Option<u8>)> = seen.iter().map(|s| (s.0, s.1)).collect();
        assert_eq!(order, [(50, Some(0)), (20, Some(1)), (50, Some(1))]);
        assert_eq!(result.unwrap().summary.accepted, 3);
    }

    #[tokio::test]
    async fn out_of_range_and_empty_responses_are_skipped_not_errors() {
        let data = concat!(
            "* 1 FETCH (UID 0 FLAGS ())\r\n",
            "* 1 FETCH (UID 101 FLAGS ())\r\n",
            "* 1 FETCH (UID 9 MODSEQ (3))\r\n",
            "* 1 FETCH (FLAGS (\\Seen))\r\n",
            "* 1 FETCH (UID 9 FLAGS NIL)\r\n",
            "* 1 FETCH (UID 9 FLAGS (\\Seen) UID 9)\r\n",
            "* 1 FETCH (UID 9 FLAGS (\\Seen)\r\n",
            "* 1 FETCH (UID 9 MODSEQ (9007199254740992) FLAGS ())\r\n",
            "* 4 EXISTS\r\n",
            "* 3 EXPUNGE\r\n",
            "* SEARCH 1 2\r\n",
            "* 2 FETCH (UID 10 FLAGS (\\Draft))\r\n",
            "A1 OK done\r\n"
        );
        let (seen, result) = run(data, 4096, range(1, 100)).await;
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, 10);
        let summary = result.unwrap().summary;
        assert_eq!((summary.accepted, summary.skipped), (1, 8));
    }

    #[tokio::test]
    async fn the_response_cap_is_twice_the_width_plus_a_thousand() {
        let window = range(1, 10);
        assert_eq!(response_cap(window), 1_020);
        let mut data = String::new();
        for _ in 0..1_100 {
            data.push_str("* 1 FETCH (UID 5 FLAGS (\\Seen))\r\n");
        }
        data.push_str("A1 OK done\r\n");
        let (seen, result) = run(&data, 4096, window).await;
        assert_eq!(seen.len(), 1_020);
        let summary = result.unwrap().summary;
        assert_eq!((summary.accepted, summary.skipped), (1_020, 80));
    }

    #[tokio::test]
    async fn break_stops_without_reading_the_completion() {
        let data = "* 1 FETCH (UID 5 FLAGS ())\r\n* 2 FETCH (UID 6 FLAGS ())\r\nA1 OK done\r\n";
        let mut reader = FetchReader::new(
            Chunks::new(data.as_bytes().to_vec(), vec![4096], End::Eof),
            &Limits::default(),
        );
        let mut calls = 0;
        let outcome = reader
            .changes("A1", range(1, 10), timeouts(), |_| {
                calls += 1;
                ControlFlow::Break(())
            })
            .await
            .unwrap();
        assert_eq!(calls, 1);
        assert!(outcome.stopped_early);
    }

    #[tokio::test]
    async fn tagged_statuses_and_truncation_are_typed_errors() {
        for (line, expected) in [
            ("A1 NO [THROTTLED] slow\r\n", "Throttled"),
            ("A1 NO [AUTHENTICATIONFAILED] x\r\n", "AuthRejected"),
            ("A1 NO [CANNOT] x\r\n", "Protocol(\"FETCH refused\")"),
            ("A1 BAD x\r\n", "Protocol(\"FETCH refused\")"),
            ("* BYE bye\r\n", "ServerBye"),
            (
                "+ more\r\n",
                "Protocol(\"unexpected continuation request\")",
            ),
        ] {
            let (_, result) = run(line, 4096, range(1, 10)).await;
            assert_eq!(format!("{:?}", result.unwrap_err()), expected, "{line}");
        }
        let (seen, result) = run(
            "* 1 FETCH (UID 5 FLAGS ())\r\n* 2 FETCH (UID 6 FL",
            4096,
            range(1, 10),
        )
        .await;
        assert_eq!(seen.len(), 1);
        assert!(matches!(
            result,
            Err(ImapError::Network(whosmailing_net::NetError::Closed))
        ));
    }
}
