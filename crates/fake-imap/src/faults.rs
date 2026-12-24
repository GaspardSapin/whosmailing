//! Fault injection: the runtime state behind `FakeGmail::set_faults`, and the injection points the IMAP and
//! HTTP code query.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::config::{
    ChangesPoison, Consent, Fault, GreetingFault, IdsPoison, PoisonKind, SearchPoison,
    StructurePoison, TokenFault,
};
use crate::mutate::{Mutation, Overlay};

/// Length of the oversize response line (over any client line bound of this project: 256 KiB).
pub(crate) const OVERSIZE_LINE_BYTES: usize = 1024 * 1024;
/// The literal size announced by `Fault::OversizeLiteral`.
pub(crate) const OVERSIZE_LITERAL_ANNOUNCED: u64 = 1024 * 1024 * 1024;
/// Bytes actually sent after that announcement.
pub(crate) const OVERSIZE_LITERAL_SENT: usize = 64 * 1024;
/// Most bytes `Fault::EndlessLine` writes before closing (it also stops when the client does).
pub(crate) const ENDLESS_LINE_CAP: usize = 64 * 1024 * 1024;
/// Pause between two bytes of `Fault::SlowLoris` (and of `TokenFault::SlowBody`).
pub(crate) const SLOW_BYTE_DELAY: Duration = Duration::from_millis(100);
/// Bytes of the body of `TokenFault::HugeBody` (the clients cap at 64 KiB).
pub(crate) const HUGE_BODY_BYTES: usize = 70 * 1024;

/// The hostile behavior applied to the response of a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResponseFault {
    OversizeLine,
    OversizeLiteral,
    EndlessLine,
    Truncate,
    SlowLoris,
}

/// The mutable behavior of a running fake: faults, token lifetime, consent.
#[derive(Debug)]
pub(crate) struct Behavior {
    faults: Vec<Fault>,
    auth_failures_left: u32,
    bye_pending: bool,
    token_ttl: Duration,
    consent: Consent,
    /// Scan-mode commands (`UID FETCH`, `UID SEARCH`) received so far (the index of the next one), since the
    /// faults were set.
    fetches_seen: u32,
    /// `DropMidFetch` commands still to cut.
    drops_left: u32,
    /// `EXAMINE`s of a scan mailbox so far, since the faults were set.
    examines_seen: u32,
    /// `UID MOVE` commands that reached the fault stage so far (the index of the next one is this plus one).
    moves_seen: u32,
    /// The `UIDVALIDITY` the next `SELECT` of a scan mailbox must switch to (`SelectUidValidityChange`).
    select_validity_pending: Option<u32>,
    /// Whether the external mutations (`ExternalDelete`, `ExternalStar`) are still to be applied.
    external_pending: bool,
    /// UIDs of `ExternalStarAfterVerify` still waiting for the first complete answer that lists them.
    star_after_pending: Vec<u32>,
    /// Moves whose messages are still visible to every session (`Fault::ViewDelay(ms)`).
    veils: Vec<Veil>,
    /// `AUTHENTICATE PLAIN` attempts still to refuse (`Fault::PlainRefuseNext`).
    plain_refusals_left: u32,
    /// Successful `AUTHENTICATE PLAIN` since the faults were set.
    plain_successes: u32,
}

/// What the faults decide for one `AUTHENTICATE PLAIN` attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlainVerdict {
    /// No fault applies: the password decides.
    Check,
    /// `NO [ALERT] Application-specific password required` (`Fault::PlainRefuseNext`, `Fault::AuthFailures`).
    RefuseAlert,
    /// `NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)` (`Fault::AppPasswordRevokedAfter`).
    Revoked,
}

/// Messages a `UID MOVE` took out of All Mail that the server still shows (`Fault::ViewDelay(ms)`).
#[derive(Debug)]
struct Veil {
    /// The mailbox as it was just before the move (flags and sequence numbers of the veiled messages).
    before: Arc<Overlay>,
    /// The moved UIDs, ascending.
    uids: Vec<u32>,
    /// The moment the move becomes visible to everyone.
    until: Instant,
}

/// Why a `UID MOVE` is refused by a fault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MoveRefusal {
    /// `NO [code] ...` (the code may be empty).
    No(String),
    /// `BAD`.
    Bad,
    /// `NO [THROTTLED] ...`.
    Throttled,
}

/// What the faults decide for one `UID MOVE`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MovePlan {
    /// Wait before anything else.
    pub slow: Duration,
    /// Drop the connection before applying.
    pub drop_before: bool,
    /// Apply, then drop the connection before the tagged answer.
    pub drop_after: bool,
    /// Refuse and apply nothing.
    pub refusal: Option<MoveRefusal>,
    /// Move only this many UIDs.
    pub partial: Option<u32>,
    /// Keep the moved messages visible for this long (`Fault::ViewDelay`).
    pub visible_for: Option<Duration>,
    /// Add one `EXPUNGE` line beyond the moved messages.
    pub extra_expunge: bool,
    /// Replace the `COPYUID` with a hostile one.
    pub bad_copyuid: bool,
    /// Pad the answer past a client's response cap.
    pub huge_response: bool,
}

/// Longest `ViewDelay`, in milliseconds.
pub(crate) const MAX_VIEW_DELAY_MS: u64 = 60_000;

/// Longest `MoveNo` code kept.
const MAX_REFUSAL_CODE: usize = 32;

/// What the faults decide for one scan-mode command (`UID FETCH` of headers or changes, `UID SEARCH`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FetchPlan {
    /// Answer `NO [THROTTLED]` instead of serving.
    pub throttled: bool,
    /// Wait before the first byte.
    pub delay: Duration,
    /// Cut after this many complete messages.
    pub drop_after: Option<u32>,
    /// Bytes per second of the slow link.
    pub slow_bytes_per_sec: Option<u64>,
    /// Broken messages of this command.
    pub poisons: Vec<(u32, PoisonKind)>,
    /// Inject an unsolicited update every this many messages.
    pub unsolicited_every: Option<u32>,
    /// How a `UID SEARCH` answer is broken.
    pub search_poison: Option<SearchPoison>,
    /// How a `CHANGEDSINCE` answer is broken.
    pub changes_poison: Option<ChangesPoison>,
    /// How every `BODYSTRUCTURE` response of this command is broken.
    pub structure_poison: Option<StructurePoison>,
    /// How the `BODYSTRUCTURE` response of one UID is broken (wins over `structure_poison`).
    pub structure_poisons: Vec<(u32, StructurePoison)>,
    /// How every ids response of this command is broken.
    pub ids_poison: Option<IdsPoison>,
}

/// What the faults decide for an `EXAMINE` of a scan mailbox.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ExamineOverrides {
    /// `EXISTS` to report instead of the real count.
    pub exists: Option<u32>,
    /// `UIDVALIDITY` to report instead of the real value.
    pub uid_validity: Option<u32>,
}

impl Behavior {
    /// The state at start: no fault, the configured lifetime and consent.
    pub(crate) fn new(token_ttl: Duration, consent: Consent) -> Behavior {
        Behavior {
            faults: Vec::new(),
            auth_failures_left: 0,
            bye_pending: false,
            token_ttl,
            consent,
            fetches_seen: 0,
            drops_left: 0,
            examines_seen: 0,
            moves_seen: 0,
            select_validity_pending: None,
            external_pending: false,
            star_after_pending: Vec::new(),
            veils: Vec::new(),
            plain_refusals_left: 0,
            plain_successes: 0,
        }
    }

    /// Replaces the faults; the counters (`Bye`, `AuthFailures`) restart.
    pub(crate) fn set_faults(&mut self, faults: Vec<Fault>) {
        self.auth_failures_left = faults
            .iter()
            .map(|f| match f {
                Fault::AuthFailures(n) => *n,
                _ => 0,
            })
            .fold(0u32, u32::saturating_add);
        self.bye_pending = faults.contains(&Fault::Bye);
        self.fetches_seen = 0;
        self.examines_seen = 0;
        self.moves_seen = 0;
        self.select_validity_pending = faults.iter().find_map(|f| match f {
            Fault::SelectUidValidityChange(v) if *v != 0 => Some(*v),
            _ => None,
        });
        self.external_pending = faults.iter().any(|f| {
            matches!(
                f,
                Fault::ExternalDelete(_) | Fault::ExternalStar(_) | Fault::ExternalDraft(_)
            )
        });
        self.star_after_pending = faults
            .iter()
            .filter_map(|f| match f {
                Fault::ExternalStarAfterVerify(uid) => Some(*uid),
                _ => None,
            })
            .collect();
        self.drops_left = faults
            .iter()
            .find_map(|f| match f {
                Fault::DropMidFetch { times, .. } => Some(*times),
                _ => None,
            })
            .unwrap_or(0);
        self.veils.clear();
        self.plain_refusals_left = faults
            .iter()
            .map(|f| match f {
                Fault::PlainRefuseNext(n) => *n,
                _ => 0,
            })
            .fold(0u32, u32::saturating_add);
        self.plain_successes = 0;
        self.faults = faults;
    }

    /// Decides the faults of one scan-mode command that would send `message_count` messages (or UIDs), and
    /// counts it: header fetches, `CHANGEDSINCE` fetches and searches share one counter.
    pub(crate) fn plan_fetch(&mut self, message_count: u64) -> FetchPlan {
        let index = self.fetches_seen;
        self.fetches_seen = self.fetches_seen.saturating_add(1);
        let mut plan = FetchPlan {
            delay: self.faults.iter().fold(Duration::ZERO, |sum, f| match f {
                Fault::FetchDelay(ms) => sum.saturating_add(Duration::from_millis(*ms)),
                _ => sum,
            }),
            ..FetchPlan::default()
        };
        for fault in &self.faults {
            match fault {
                Fault::Throttled {
                    after_fetches,
                    count,
                } => {
                    let end = u64::from(*after_fetches) + u64::from(*count);
                    if index >= *after_fetches && u64::from(index) < end {
                        plan.throttled = true;
                    }
                }
                Fault::SlowLink { bytes_per_sec } => {
                    plan.slow_bytes_per_sec = Some((*bytes_per_sec).max(1));
                }
                Fault::PoisonUid { uid, kind } => plan.poisons.push((*uid, *kind)),
                Fault::UnsolicitedUpdates { every } => {
                    plan.unsolicited_every = Some((*every).max(1))
                }
                Fault::PoisonSearch(kind) => plan.search_poison = Some(*kind),
                Fault::PoisonChanges(kind) => plan.changes_poison = Some(*kind),
                Fault::PoisonStructure(kind) => plan.structure_poison = Some(*kind),
                Fault::PoisonStructureUid { uid, kind } => {
                    plan.structure_poisons.push((*uid, *kind));
                }
                Fault::IdsPoison(kind) => plan.ids_poison = Some(*kind),
                _ => {}
            }
        }
        if !plan.throttled && self.drops_left > 0 {
            let after = self.faults.iter().find_map(|f| match f {
                Fault::DropMidFetch { after_messages, .. } => Some(*after_messages),
                _ => None,
            });
            if let Some(after) = after
                && message_count > u64::from(after)
            {
                self.drops_left -= 1;
                plan.drop_after = Some(after);
            }
        }
        plan
    }

    /// Decides the faults of one `UID MOVE` and counts it (the first one has index 1).
    pub(crate) fn plan_move(&mut self) -> MovePlan {
        self.moves_seen = self.moves_seen.saturating_add(1);
        let index = self.moves_seen;
        let mut plan = MovePlan::default();
        let mut no: Option<String> = None;
        let mut bad = false;
        let mut throttled = false;
        for fault in &self.faults {
            match fault {
                Fault::MoveSlow(ms) => {
                    plan.slow = plan.slow.saturating_add(Duration::from_millis(*ms));
                }
                Fault::MoveDropBefore(n) if *n == index => plan.drop_before = true,
                Fault::MoveDropAfter(n) if *n == index => plan.drop_after = true,
                Fault::MoveNo(code) => no = Some(refusal_code(code)),
                Fault::MoveBad => bad = true,
                Fault::MoveThrottled(n) if index <= *n => throttled = true,
                Fault::MovePartial(k) => plan.partial = Some(*k),
                Fault::ViewDelay(ms) if *ms > 0 => {
                    let ms = (*ms).min(MAX_VIEW_DELAY_MS);
                    plan.visible_for = Some(Duration::from_millis(ms));
                }
                Fault::MoveExtraExpunge => plan.extra_expunge = true,
                Fault::MoveBadCopyUid => plan.bad_copyuid = true,
                Fault::MoveHugeResponse => plan.huge_response = true,
                _ => {}
            }
        }
        plan.refusal = if bad {
            Some(MoveRefusal::Bad)
        } else if let Some(code) = no {
            Some(MoveRefusal::No(code))
        } else if throttled {
            Some(MoveRefusal::Throttled)
        } else {
            None
        };
        plan
    }

    /// Whether a `NOOP` leaves a session's view as it is (`Fault::ViewNewConnectionOnly`).
    pub(crate) fn view_new_connection_only(&self) -> bool {
        self.faults.contains(&Fault::ViewNewConnectionOnly)
    }

    /// Remembers that the messages `uids` just left All Mail but are still shown, when the plan says so.
    pub(crate) fn veil_move(&mut self, before: Arc<Overlay>, uids: Vec<u32>, plan: &MovePlan) {
        let Some(delay) = plan.visible_for else {
            return;
        };
        if uids.is_empty() {
            return;
        }
        self.veils.push(Veil {
            before,
            uids,
            until: Instant::now() + delay,
        });
    }

    /// The veiled messages an ids fetch of `ranges` names, as `(old view, uids)` pairs. A veil whose time is up is
    /// dropped first.
    pub(crate) fn take_veiled(&mut self, ranges: &[(u32, u32)]) -> Vec<(Arc<Overlay>, Vec<u32>)> {
        let now = Instant::now();
        self.veils.retain(|v| now < v.until);
        let mut out = Vec::new();
        for veil in &self.veils {
            let named: Vec<u32> = veil
                .uids
                .iter()
                .copied()
                .filter(|uid| ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(uid)))
                .collect();
            if named.is_empty() {
                continue;
            }
            out.push((Arc::clone(&veil.before), named));
        }
        out
    }

    /// The `UIDVALIDITY` the next `SELECT` of a scan mailbox switches to, once per `set_faults`.
    pub(crate) fn take_select_uidvalidity(&mut self) -> Option<u32> {
        self.select_validity_pending.take()
    }

    /// The external mutations to apply before the next verification fetch, once per `set_faults`.
    pub(crate) fn take_external(&mut self) -> Vec<Mutation> {
        if !std::mem::take(&mut self.external_pending) {
            return Vec::new();
        }
        self.faults
            .iter()
            .filter_map(|f| match f {
                Fault::ExternalDelete(uid) => Some(Mutation::Delete(*uid)),
                Fault::ExternalStar(uid) => Some(Mutation::SetFlagged(*uid, true)),
                Fault::ExternalDraft(uid) => Some(Mutation::SetDraft(*uid, true)),
                _ => None,
            })
            .collect()
    }

    /// The `ExternalStarAfterVerify` mutations whose UID is among `served` (the UIDs of one complete ids answer),
    /// each once per `set_faults`.
    pub(crate) fn take_star_after_verify(&mut self, served: &[u32]) -> Vec<Mutation> {
        let (now, later): (Vec<u32>, Vec<u32>) = std::mem::take(&mut self.star_after_pending)
            .into_iter()
            .partition(|uid| served.contains(uid));
        self.star_after_pending = later;
        now.into_iter()
            .map(|uid| Mutation::SetFlagged(uid, true))
            .collect()
    }

    /// Decides what an `EXAMINE` of a scan mailbox reports, and counts it.
    pub(crate) fn examine_overrides(&mut self) -> ExamineOverrides {
        let index = self.examines_seen;
        self.examines_seen = self.examines_seen.saturating_add(1);
        let mut out = ExamineOverrides::default();
        for fault in &self.faults {
            match fault {
                Fault::ExistsLie { reported } => out.exists = Some(*reported),
                Fault::UidValidityChange {
                    after_examines,
                    new_value,
                } if index >= *after_examines => out.uid_validity = Some(*new_value),
                _ => {}
            }
        }
        out
    }

    /// Whether the server pretends to have no CONDSTORE (`Fault::NoCondstore`).
    pub(crate) fn no_condstore(&self) -> bool {
        self.faults.contains(&Fault::NoCondstore)
    }

    /// `Some(n)` when a new connection must be refused with `BYE Too many` above `n` open connections.
    pub(crate) fn too_many_over(&self) -> Option<u32> {
        self.faults.iter().find_map(|f| match f {
            Fault::ByeTooMany { over } => Some(*over),
            _ => None,
        })
    }

    /// The lifetime of the next issued access token: the `TokenExpiresAfter` fault in force, else the
    /// configured lifetime.
    pub(crate) fn token_ttl(&self) -> Duration {
        self.faults
            .iter()
            .find_map(|f| match f {
                Fault::TokenExpiresAfter(ttl) => Some(*ttl),
                _ => None,
            })
            .unwrap_or(self.token_ttl)
    }

    /// The current consent behavior.
    pub(crate) fn consent(&self) -> Consent {
        self.consent
    }

    /// Changes the consent behavior.
    pub(crate) fn set_consent(&mut self, consent: Consent) {
        self.consent = consent;
    }

    /// Milliseconds to wait before an answer.
    pub(crate) fn delay(&self) -> Duration {
        self.faults
            .iter()
            .find_map(|f| match f {
                Fault::Delay(ms) => Some(Duration::from_millis(*ms)),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// `Some(n)` when each connection must be dropped on its `n + 1`-th command.
    pub(crate) fn drop_after(&self) -> Option<u32> {
        self.faults.iter().find_map(|f| match f {
            Fault::DropAfter(n) => Some(*n),
            _ => None,
        })
    }

    /// Consumes the pending `Bye`, if any.
    pub(crate) fn take_bye(&mut self) -> bool {
        std::mem::take(&mut self.bye_pending)
    }

    /// Consumes one authentication failure, if any is left.
    pub(crate) fn take_auth_failure(&mut self) -> bool {
        if self.auth_failures_left == 0 {
            return false;
        }
        self.auth_failures_left -= 1;
        true
    }

    /// Whether the pre-authentication capability hides `AUTH=PLAIN` (`Fault::PlainNotAnnounced`).
    pub(crate) fn plain_not_announced(&self) -> bool {
        self.faults.contains(&Fault::PlainNotAnnounced)
    }

    /// Whether a second `+` follows the client's PLAIN response (`Fault::PlainTwoChallenges`).
    pub(crate) fn plain_two_challenges(&self) -> bool {
        self.faults.contains(&Fault::PlainTwoChallenges)
    }

    /// Decides one `AUTHENTICATE PLAIN` attempt before the password is looked at; consumes a refusal.
    pub(crate) fn plain_verdict(&mut self) -> PlainVerdict {
        if self.take_auth_failure() || self.take_plain_refusal() {
            return PlainVerdict::RefuseAlert;
        }
        let revoked_after = self.faults.iter().find_map(|f| match f {
            Fault::AppPasswordRevokedAfter(n) => Some(*n),
            _ => None,
        });
        match revoked_after {
            Some(n) if self.plain_successes >= n => PlainVerdict::Revoked,
            _ => PlainVerdict::Check,
        }
    }

    /// Counts one successful `AUTHENTICATE PLAIN`.
    pub(crate) fn plain_succeeded(&mut self) {
        self.plain_successes = self.plain_successes.saturating_add(1);
    }

    fn take_plain_refusal(&mut self) -> bool {
        if self.plain_refusals_left == 0 {
            return false;
        }
        self.plain_refusals_left -= 1;
        true
    }

    /// The hostile response behavior in force, if any.
    pub(crate) fn response_fault(&self) -> Option<ResponseFault> {
        self.faults.iter().find_map(|f| match f {
            Fault::OversizeLine => Some(ResponseFault::OversizeLine),
            Fault::OversizeLiteral => Some(ResponseFault::OversizeLiteral),
            Fault::EndlessLine => Some(ResponseFault::EndlessLine),
            Fault::Truncate => Some(ResponseFault::Truncate),
            Fault::SlowLoris => Some(ResponseFault::SlowLoris),
            _ => None,
        })
    }

    /// The wrong greeting in force, if any.
    pub(crate) fn greeting(&self) -> Option<GreetingFault> {
        self.faults.iter().find_map(|f| match f {
            Fault::Greeting(g) => Some(*g),
            _ => None,
        })
    }

    /// The token-endpoint faults in force.
    pub(crate) fn token_faults(&self) -> Vec<TokenFault> {
        self.faults
            .iter()
            .filter_map(|f| match f {
                Fault::Token(t) => Some(*t),
                _ => None,
            })
            .collect()
    }
}

/// A refusal code made safe for the wire: ASCII letters, digits and dashes, upper-cased, at most 32 bytes.
fn refusal_code(code: &str) -> String {
    code.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(MAX_REFUSAL_CODE)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn behavior() -> Behavior {
        Behavior::new(Duration::from_secs(60), Consent::Approve)
    }

    #[test]
    fn bye_is_consumed_once() {
        let mut b = behavior();
        b.set_faults(vec![Fault::Bye]);
        assert!(b.take_bye());
        assert!(!b.take_bye());
    }

    #[test]
    fn auth_failures_count_down_and_reset_with_set_faults() {
        let mut b = behavior();
        b.set_faults(vec![Fault::AuthFailures(2)]);
        assert!(b.take_auth_failure());
        assert!(b.take_auth_failure());
        assert!(!b.take_auth_failure());
        b.set_faults(vec![Fault::AuthFailures(1)]);
        assert!(b.take_auth_failure());
        b.set_faults(Vec::new());
        assert!(!b.take_auth_failure());
    }

    #[test]
    fn token_expiry_fault_changes_the_lifetime() {
        let mut b = behavior();
        b.set_faults(vec![Fault::TokenExpiresAfter(Duration::from_millis(10))]);
        assert_eq!(b.token_ttl(), Duration::from_millis(10));
        b.set_faults(Vec::new());
        assert_eq!(b.token_ttl(), Duration::from_secs(60));
    }

    #[test]
    fn queries_find_their_fault() {
        let mut b = behavior();
        b.set_faults(vec![
            Fault::Delay(5),
            Fault::DropAfter(3),
            Fault::Truncate,
            Fault::Greeting(GreetingFault::Bye),
            Fault::Token(TokenFault::HugeBody),
        ]);
        assert_eq!(b.delay(), Duration::from_millis(5));
        assert_eq!(b.drop_after(), Some(3));
        assert_eq!(b.response_fault(), Some(ResponseFault::Truncate));
        assert_eq!(b.greeting(), Some(GreetingFault::Bye));
        assert_eq!(b.token_faults(), vec![TokenFault::HugeBody]);
    }

    #[test]
    fn throttling_hits_the_window_of_fetch_commands_and_then_recovers() {
        let mut b = behavior();
        b.set_faults(vec![Fault::Throttled {
            after_fetches: 2,
            count: 3,
        }]);
        let throttled: Vec<bool> = (0..8).map(|_| b.plan_fetch(10).throttled).collect();
        assert_eq!(
            throttled,
            [false, false, true, true, true, false, false, false]
        );
        // Setting the faults again restarts the count.
        b.set_faults(vec![Fault::Throttled {
            after_fetches: 0,
            count: 1,
        }]);
        assert!(b.plan_fetch(10).throttled);
        assert!(!b.plan_fetch(10).throttled);
    }

    #[test]
    fn drops_only_commands_long_enough_and_only_times_times() {
        let mut b = behavior();
        b.set_faults(vec![Fault::DropMidFetch {
            after_messages: 3,
            times: 2,
        }]);
        assert_eq!(b.plan_fetch(3).drop_after, None, "too short to be cut");
        assert_eq!(b.plan_fetch(4).drop_after, Some(3));
        assert_eq!(b.plan_fetch(100).drop_after, Some(3));
        assert_eq!(b.plan_fetch(100).drop_after, None);
    }

    #[test]
    fn examine_overrides_follow_their_counters() {
        let mut b = behavior();
        b.set_faults(vec![
            Fault::UidValidityChange {
                after_examines: 2,
                new_value: 99,
            },
            Fault::ExistsLie { reported: 7 },
        ]);
        let seen: Vec<ExamineOverrides> = (0..4).map(|_| b.examine_overrides()).collect();
        assert_eq!(
            seen.iter().map(|o| o.uid_validity).collect::<Vec<_>>(),
            [None, None, Some(99), Some(99)]
        );
        assert!(seen.iter().all(|o| o.exists == Some(7)));
    }

    #[test]
    fn plan_carries_the_sync_faults_and_one_counter_serves_every_command_kind() {
        let mut b = behavior();
        b.set_faults(vec![
            Fault::UnsolicitedUpdates { every: 0 },
            Fault::PoisonSearch(SearchPoison::Duplicate),
            Fault::PoisonChanges(ChangesPoison::Repeat),
            Fault::NoCondstore,
            Fault::Throttled {
                after_fetches: 1,
                count: 1,
            },
        ]);
        assert!(b.no_condstore());
        let first = b.plan_fetch(3);
        assert!(!first.throttled);
        assert_eq!(first.unsolicited_every, Some(1));
        assert_eq!(first.search_poison, Some(SearchPoison::Duplicate));
        assert_eq!(first.changes_poison, Some(ChangesPoison::Repeat));
        assert!(
            b.plan_fetch(3).throttled,
            "the second command, whatever its kind"
        );
        b.set_faults(Vec::new());
        assert!(!b.no_condstore());
        assert_eq!(b.plan_fetch(1), FetchPlan::default());
    }

    #[test]
    fn plan_carries_the_structure_poisons() {
        let mut b = behavior();
        b.set_faults(vec![
            Fault::PoisonStructure(StructurePoison::Nil),
            Fault::PoisonStructureUid {
                uid: 4,
                kind: StructurePoison::Garbage,
            },
        ]);
        let plan = b.plan_fetch(1);
        assert_eq!(plan.structure_poison, Some(StructurePoison::Nil));
        assert_eq!(plan.structure_poisons, vec![(4, StructurePoison::Garbage)]);
        b.set_faults(Vec::new());
        assert_eq!(b.plan_fetch(1), FetchPlan::default());
    }

    #[test]
    fn plan_collects_delay_slow_link_and_poisons() {
        let mut b = behavior();
        b.set_faults(vec![
            Fault::FetchDelay(5),
            Fault::FetchDelay(7),
            Fault::SlowLink { bytes_per_sec: 0 },
            Fault::PoisonUid {
                uid: 9,
                kind: PoisonKind::Garbage,
            },
            Fault::ByeTooMany { over: 4 },
        ]);
        let plan = b.plan_fetch(1);
        assert_eq!(plan.delay, Duration::from_millis(12));
        assert_eq!(plan.slow_bytes_per_sec, Some(1));
        assert_eq!(plan.poisons, vec![(9, PoisonKind::Garbage)]);
        assert_eq!(b.too_many_over(), Some(4));
    }

    #[test]
    fn move_faults_follow_their_ordinal_and_priority() {
        let mut b = behavior();
        b.set_faults(vec![
            Fault::MoveDropBefore(2),
            Fault::MoveDropAfter(3),
            Fault::MoveThrottled(1),
            Fault::MovePartial(4),
            Fault::MoveSlow(5),
        ]);
        let plans: Vec<MovePlan> = (0..4).map(|_| b.plan_move()).collect();
        assert_eq!(plans[0].refusal, Some(MoveRefusal::Throttled));
        assert!(plans[1].drop_before && plans[1].refusal.is_none());
        assert!(plans[2].drop_after && !plans[2].drop_before);
        assert!(!plans[3].drop_after && !plans[3].drop_before);
        assert!(plans.iter().all(|p| p.partial == Some(4)));
        assert_eq!(plans[0].slow, Duration::from_millis(5));
        b.set_faults(vec![
            Fault::MoveThrottled(9),
            Fault::MoveBad,
            Fault::MoveNo("x".into()),
        ]);
        assert_eq!(b.plan_move().refusal, Some(MoveRefusal::Bad), "BAD wins");
        b.set_faults(vec![
            Fault::MoveThrottled(9),
            Fault::MoveNo("cannot\r\n 1".into()),
        ]);
        assert_eq!(
            b.plan_move().refusal,
            Some(MoveRefusal::No("CANNOT1".into())),
            "the code is made wire-safe and NO wins over throttling"
        );
        b.set_faults(vec![Fault::MoveDropBefore(0)]);
        assert_eq!(b.plan_move(), MovePlan::default(), "0 never matches");
    }

    #[test]
    fn a_view_delay_veils_the_moved_uids_until_its_time_is_up_and_is_cut_to_a_minute() {
        use crate::layout::UidSet;
        let before = Arc::new(Overlay::pristine(UidSet::from_uids(&[1, 2, 3, 4], 10)));
        let mut b = behavior();
        b.set_faults(vec![Fault::ViewDelay(u64::MAX)]);
        let plan = b.plan_move();
        assert_eq!(
            plan.visible_for,
            Some(Duration::from_millis(MAX_VIEW_DELAY_MS))
        );
        b.set_faults(vec![Fault::ViewDelay(0)]);
        assert_eq!(b.plan_move().visible_for, None, "0 does nothing");
        b.set_faults(vec![Fault::ViewDelay(30)]);
        let plan = b.plan_move();
        b.veil_move(Arc::clone(&before), vec![2, 3], &plan);
        // Only the named UIDs of the ranges are veiled.
        assert!(b.take_veiled(&[(4, 9)]).is_empty());
        let veiled = b.take_veiled(&[(1, 2)]);
        assert_eq!(veiled.len(), 1);
        assert_eq!(veiled[0].1, [2]);
        std::thread::sleep(Duration::from_millis(60));
        assert!(b.take_veiled(&[(1, 9)]).is_empty(), "time is up");
        // `set_faults` ends every veil, and no delay means no veil.
        b.set_faults(vec![Fault::ViewDelay(60_000)]);
        let plan = b.plan_move();
        b.veil_move(before, vec![2], &plan);
        b.set_faults(Vec::new());
        assert!(b.take_veiled(&[(1, 9)]).is_empty());
    }

    #[test]
    fn one_shot_faults_fire_once_per_set_faults() {
        let mut b = behavior();
        b.set_faults(vec![
            Fault::SelectUidValidityChange(7),
            Fault::ExternalDelete(3),
            Fault::ExternalStar(4),
            Fault::ExternalDraft(5),
            Fault::ExternalStarAfterVerify(6),
        ]);
        assert_eq!(b.take_select_uidvalidity(), Some(7));
        assert_eq!(b.take_select_uidvalidity(), None);
        assert_eq!(
            b.take_external(),
            vec![
                Mutation::Delete(3),
                Mutation::SetFlagged(4, true),
                Mutation::SetDraft(5, true)
            ]
        );
        assert!(b.take_external().is_empty());
        // Waits for an answer that lists the UID, then fires once.
        assert!(b.take_star_after_verify(&[1, 2]).is_empty());
        assert_eq!(
            b.take_star_after_verify(&[2, 6]),
            vec![Mutation::SetFlagged(6, true)]
        );
        assert!(b.take_star_after_verify(&[6]).is_empty());
        b.set_faults(vec![Fault::SelectUidValidityChange(0)]);
        assert_eq!(b.take_select_uidvalidity(), None, "0 does nothing");
        b.set_faults(vec![Fault::IdsPoison(IdsPoison::NoFlags)]);
        assert_eq!(b.plan_fetch(1).ids_poison, Some(IdsPoison::NoFlags));
    }
}
