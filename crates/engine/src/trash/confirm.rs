//! The confirmation seam (spec 07 section 8.5, D20, I44): the engine asks a [`MoveConfirmer`] once per real run,
//! after the read-only verification and before any write-capable connection exists, and moves nothing unless it
//! answers [`ConfirmAnswer::Confirmed`].
//!
//! What the confirmer is shown ([`ConfirmFacts`]) is built here, by the engine, from the run's own list, the
//! verification result and the digest-bound record. The request that started the run contributes only a batch id
//! and a code, so a caller cannot influence a character of it. Any failure to ask (no window, a closed channel, a
//! panic in the implementation, a timeout, a cancel) is [`ConfirmAnswer::Declined`]: the safe answer is "no".

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tokio_util::sync::CancellationToken;
use whosmailing_bridge::TrashRuleRecord;
use whosmailing_store::TrashMoveItem;

/// Longest label or party text shown by the confirmation, in characters (ellipsis included).
pub const CONFIRM_TEXT_CHARS: usize = 80;
/// Most sample rows shown by the confirmation (the largest messages of the record's sample).
pub const CONFIRM_SAMPLE_ROWS: usize = 3;

/// The user's answer. No payload: there is nothing to forge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmAnswer {
    /// Move the verified messages.
    Confirmed,
    /// Move nothing.
    Declined,
}

/// What the user is asked to confirm. Built by the engine (see the module documentation).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmFacts {
    /// The batch.
    pub batch_id: i64,
    /// The items verified in this run and about to move (S1).
    pub count: u32,
    /// The sum of their sizes in bytes, saturating.
    pub bytes: u64,
    /// First day of the plan (days since 1970); 0 = unknown.
    pub first_day: u32,
    /// Last day of the plan (days since 1970); 0 = unknown.
    pub last_day: u32,
    /// The account's address as the store holds it (ASCII only, so no look-alike host can reach the window),
    /// sanitized again and clipped to [`CONFIRM_TEXT_CHARS`] characters. Built by the engine, never from the request
    /// (spec 07 S7-9).
    pub account: String,
    /// How many of the `count` messages are sent mail (flag `SENT`): non-zero only for a batch planned on the Sent
    /// box. Counted once per run from the run's own verified list (S1) against the loaded model, whose `SENT` bit
    /// never changes after the scan (S7-9).
    pub sent: u32,
    /// The record's label, sanitized again and clipped to [`CONFIRM_TEXT_CHARS`] characters.
    pub label: String,
    /// At most [`CONFIRM_SAMPLE_ROWS`] rows of the record's sample, largest first, text sanitized and clipped.
    pub sample: Vec<ConfirmSample>,
    /// What the plan left out, from the record.
    pub left_out: LeftOut,
    /// Items this run's verification found absent from All Mail (skipped).
    pub gone: u32,
    /// Items this run's verification protected (starred or draft; skipped).
    pub protected: u32,
    /// The batch was already `Confirmed`, `Running` or `Aborted`: the window says it is a resumption.
    pub resumed: bool,
}

/// One message of the sample shown to the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmSample {
    /// Size in bytes.
    pub size: u64,
    /// Day (days since 1970).
    pub day: u32,
    /// Sender or recipient display text, sanitized and clipped.
    pub party: String,
}

/// What the plan left out, counted (the record's exclusions).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeftOut {
    /// Starred messages.
    pub starred: u32,
    /// Drafts.
    pub drafts: u32,
    /// Sent messages.
    pub sent: u32,
}

/// Asked once per real run, after the read-only verification and before any write-capable connection exists
/// (never for a dry run). Any failure to ask (no window, a closed channel, a panic in the implementation caught by
/// the run, a timeout) is [`ConfirmAnswer::Declined`].
pub trait MoveConfirmer: Send + Sync + 'static {
    /// Shows `facts` to the user and returns the answer. The returned future may take minutes (a person reads it);
    /// the run bounds it by `ApplyOptions::confirm_timeout` and by the cancel token.
    fn confirm(
        &self,
        facts: ConfirmFacts,
    ) -> Pin<Box<dyn Future<Output = ConfirmAnswer> + Send + '_>>;
}

/// The CLI's confirmer: the user already gave the explicit `--confirm` code (and `--real-account` against the
/// production endpoints), so it always answers [`ConfirmAnswer::Confirmed`]. Constructed only in
/// `crates/cli/src/cmd/trash.rs`.
#[derive(Clone, Copy, Debug, Default)]
pub struct CliConfirm;

impl MoveConfirmer for CliConfirm {
    fn confirm(
        &self,
        _facts: ConfirmFacts,
    ) -> Pin<Box<dyn Future<Output = ConfirmAnswer> + Send + '_>> {
        Box::pin(async { ConfirmAnswer::Confirmed })
    }
}

/// How the run's wait for the confirmer ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    /// The user said yes.
    Confirmed,
    /// The user said no, or the confirmer failed (panic, error), or `confirm_timeout` passed.
    Declined,
    /// The run was cancelled while the window was open.
    Cancelled,
}

/// Asks `confirmer` and waits for at most `timeout`, racing `cancel`. The call runs in its own task so that a panic
/// in the implementation is a `JoinError` (a `Declined`), never a panic of the run. Nothing is retried.
pub(crate) async fn ask(
    confirmer: &Arc<dyn MoveConfirmer>,
    facts: ConfirmFacts,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Asked {
    let callee = Arc::clone(confirmer);
    let mut task = tokio::spawn(async move { callee.confirm(facts).await });
    let answer = tokio::select! {
        biased;
        () = cancel.cancelled() => None,
        joined = tokio::time::timeout(timeout, &mut task) => Some(joined),
    };
    match answer {
        None => {
            task.abort();
            Asked::Cancelled
        }
        Some(Ok(Ok(ConfirmAnswer::Confirmed))) => Asked::Confirmed,
        // A refusal, a panic in the implementation (`JoinError`) or the timeout.
        Some(Ok(Ok(ConfirmAnswer::Declined) | Err(_)) | Err(_)) => {
            task.abort();
            Asked::Declined
        }
    }
}

/// Removes control and invisible characters (they become U+FFFD) and clips to `max` characters.
fn clean(text: &str, max: usize) -> String {
    whosmailing_bridge::text::sanitize_clip(text, max)
}

/// Whose mail the window is about (S7-9): the account's address and how many of the verified messages are sent mail.
#[derive(Clone, Copy)]
pub(crate) struct Whose<'a> {
    /// The account's address from the store.
    pub account: &'a str,
    /// Sent messages among the verified ones.
    pub sent: u32,
}

/// The facts of a run (spec 07 section 8.5 rule 1): `verified` is the set S1 of this run, taken from the run's own
/// in-memory list; the label, the days, the sample and the exclusions come from the digest-bound `record`.
pub(crate) fn facts(
    batch_id: i64,
    whose: Whose<'_>,
    verified: &[TrashMoveItem],
    record: &TrashRuleRecord,
    gone: u32,
    protected: u32,
    resumed: bool,
) -> ConfirmFacts {
    ConfirmFacts {
        batch_id,
        account: clean(whose.account, CONFIRM_TEXT_CHARS),
        sent: whose
            .sent
            .min(u32::try_from(verified.len()).unwrap_or(u32::MAX)),
        count: u32::try_from(verified.len()).unwrap_or(u32::MAX),
        bytes: verified
            .iter()
            .fold(0u64, |sum, i| sum.saturating_add(u64::from(i.size))),
        first_day: record.first_day,
        last_day: record.last_day,
        label: clean(&record.label, CONFIRM_TEXT_CHARS),
        sample: record
            .sample
            .iter()
            .take(CONFIRM_SAMPLE_ROWS)
            .map(|row| ConfirmSample {
                size: row.size,
                day: row.day,
                party: clean(&row.party, CONFIRM_TEXT_CHARS),
            })
            .collect(),
        left_out: LeftOut {
            starred: record.exclusions.starred,
            drafts: record.exclusions.drafts,
            sent: record.exclusions.sent,
        },
        gone,
        protected,
        resumed,
    }
}

#[cfg(feature = "fake-endpoints")]
pub use scripted::{Script, ScriptedConfirmer};

/// A confirmer for tests, behind `fake-endpoints` (so absent from every release graph, which `make check-net`
/// proves). Tests in `tests/` may also define their own doubles.
#[cfg(feature = "fake-endpoints")]
mod scripted {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use super::{ConfirmAnswer, ConfirmFacts, Future, MoveConfirmer, Pin};
    use std::time::Duration;

    /// What the confirmer does at one call.
    pub enum Script {
        /// Answers at once.
        Answer(ConfirmAnswer),
        /// Answers after a delay.
        After(Duration, ConfirmAnswer),
        /// Never answers.
        Never,
        /// Panics inside the implementation.
        Panic,
    }

    type Hook = Box<dyn Fn(&ConfirmFacts) + Send + Sync>;

    /// Answers in order, records every [`ConfirmFacts`], and can delay, never answer or panic. When the script runs
    /// out it declines.
    pub struct ScriptedConfirmer {
        script: Mutex<VecDeque<Script>>,
        seen: Mutex<Vec<ConfirmFacts>>,
        hook: Mutex<Option<Hook>>,
    }

    impl ScriptedConfirmer {
        /// A confirmer that plays `script`, one entry per call.
        pub fn new(script: impl IntoIterator<Item = Script>) -> Self {
            ScriptedConfirmer {
                script: Mutex::new(script.into_iter().collect()),
                seen: Mutex::new(Vec::new()),
                hook: Mutex::new(None),
            }
        }

        /// Says yes once.
        pub fn confirming() -> Self {
            Self::new([Script::Answer(ConfirmAnswer::Confirmed)])
        }

        /// Says yes to every call.
        pub fn always_confirming() -> Self {
            Self::new(std::iter::repeat_with(|| Script::Answer(ConfirmAnswer::Confirmed)).take(64))
        }

        /// Says no once.
        pub fn declining() -> Self {
            Self::new([Script::Answer(ConfirmAnswer::Declined)])
        }

        /// Runs `hook` with the facts at the start of every call, before the scripted behaviour (a test uses it to
        /// change the database while the window is "open").
        #[must_use]
        pub fn on_ask(self, hook: impl Fn(&ConfirmFacts) + Send + Sync + 'static) -> Self {
            if let Ok(mut slot) = self.hook.lock() {
                *slot = Some(Box::new(hook));
            }
            self
        }

        /// Every [`ConfirmFacts`] the confirmer was asked about, in order.
        pub fn facts(&self) -> Vec<ConfirmFacts> {
            self.seen.lock().map(|s| s.clone()).unwrap_or_default()
        }

        /// How many times it was asked.
        pub fn calls(&self) -> usize {
            self.seen.lock().map_or(0, |s| s.len())
        }
    }

    impl MoveConfirmer for ScriptedConfirmer {
        fn confirm(
            &self,
            facts: ConfirmFacts,
        ) -> Pin<Box<dyn Future<Output = ConfirmAnswer> + Send + '_>> {
            if let Ok(hook) = self.hook.lock()
                && let Some(hook) = hook.as_ref()
            {
                hook(&facts);
            }
            if let Ok(mut seen) = self.seen.lock() {
                seen.push(facts);
            }
            let step = self.script.lock().ok().and_then(|mut s| s.pop_front());
            Box::pin(async move {
                match step {
                    Some(Script::Answer(answer)) => answer,
                    Some(Script::After(delay, answer)) => {
                        tokio::time::sleep(delay).await;
                        answer
                    }
                    Some(Script::Never) => std::future::pending().await,
                    #[allow(
                        clippy::panic,
                        reason = "the point of this script step: the run must survive it"
                    )]
                    Some(Script::Panic) => panic!("the scripted confirmer panics on purpose"),
                    None => ConfirmAnswer::Declined,
                }
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use whosmailing_bridge::{TrashExclusions, TrashSample};

    use super::*;

    fn item(uid: u32, size: u32) -> TrashMoveItem {
        TrashMoveItem {
            mailbox: 0,
            uid,
            gm_msgid: u64::from(uid),
            size,
        }
    }

    fn record() -> TrashRuleRecord {
        TrashRuleRecord {
            v: 2,
            label: "example.com".into(),
            axis: whosmailing_bridge::Axis::Domain,
            account_id: 1,
            mailbox: 0,
            uidvalidity: 7,
            count: 900,
            bytes: 9_000_000,
            first_day: 10,
            last_day: 20,
            exclusions: TrashExclusions {
                starred: 1,
                drafts: 2,
                sent: 3,
            },
            protect_starred: true,
            protect_drafts: true,
            sample: (0..5)
                .map(|i| TrashSample::new(100 - i, 15, "a@example.com", false))
                .collect(),
            last_sync_at: None,
            digest: "0".repeat(64),
        }
    }

    #[test]
    fn the_facts_count_what_this_run_verified_not_the_record() {
        let verified = [item(1, 10), item(2, 20), item(3, u32::MAX)];
        let f = facts(
            5,
            Whose {
                account: "me@example.com",
                sent: 2,
            },
            &verified,
            &record(),
            4,
            6,
            true,
        );
        assert_eq!(f.count, 3, "S1, not the record's 900");
        assert_eq!(f.bytes, 30 + u64::from(u32::MAX));
        assert_eq!((f.gone, f.protected, f.resumed), (4, 6, true));
        assert_eq!(f.sample.len(), CONFIRM_SAMPLE_ROWS);
        assert_eq!((f.first_day, f.last_day), (10, 20));
        assert_eq!(
            f.left_out,
            LeftOut {
                starred: 1,
                drafts: 2,
                sent: 3
            }
        );
    }

    #[test]
    fn the_text_is_cleaned_and_clipped_again() {
        let mut r = record();
        r.label = "a\u{202E}b\0".repeat(100);
        r.sample[0].party = "x\u{200B}y".repeat(100);
        let f = facts(
            1,
            Whose {
                account: "me@example.com",
                sent: 0,
            },
            &[item(1, 1)],
            &r,
            0,
            0,
            false,
        );
        assert!(f.label.chars().count() <= CONFIRM_TEXT_CHARS);
        assert!(f.sample[0].party.chars().count() <= CONFIRM_TEXT_CHARS);
        for text in [&f.label, &f.sample[0].party] {
            assert!(
                !text
                    .chars()
                    .any(whosmailing_headers::is_invisible_or_control)
            );
        }
    }
}
