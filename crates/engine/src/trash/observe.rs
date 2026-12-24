//! The outcome of a move, by read-only observation (spec 07 D8, section 5.4): after a `UID MOVE`, whatever it
//! answered or even when its answer was lost, `UID FETCH <same set> (UID X-GM-MSGID FLAGS)` says which UIDs are still
//! in All Mail. Absent means moved; present means the move did not happen **as far as this view shows**. The `MOVE`
//! answer (`COPYUID`, the `EXPUNGE` count) never decides anything.
//!
//! Gmail shows a session the mailbox as it was at `EXAMINE` or at its last `NOOP` (a real move showed that messages
//! already in the Trash are observed "present" on the read connection that had `EXAMINE`d before the move). So the
//! observation of a slice ([`settle`]) is: `NOOP` then the fetch on the read connection; the UIDs still present are
//! fetched again on a **new** read-only connection after a wait, up to four rounds and [`ObservePolicy`]'s waits in
//! all. A UID found absent in any round is moved. Only a UID present after the last round is "still shown", and it is
//! recorded `Failed` by the caller, which never sends a second `UID MOVE` for it in the same run. These connections
//! are planned renewals, not recoveries: they do not spend the reconnect budget.
//!
//! The resume path (a rerun, [`observe`] on the run's own fresh connection) is one fetch: the connection is new.

use std::time::Duration;

use super::conn::{Link, Stop};
use super::verify::{FETCH_UIDS, fetch_ids};

/// Which of the asked UIDs are still in All Mail.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Observation {
    /// UIDs the server no longer lists in All Mail, ascending.
    pub absent: Vec<u32>,
    /// UIDs still listed, ascending.
    pub present: Vec<u32>,
}

/// Splits `asked` (ascending UIDs) by what the answers `listed` contain. Pure.
pub(crate) fn split(asked: &[u32], listed: impl Fn(u32) -> bool) -> Observation {
    let mut out = Observation::default();
    for &uid in asked {
        if listed(uid) {
            out.present.push(uid);
        } else {
            out.absent.push(uid);
        }
    }
    out
}

/// The waits between the observation rounds of a slice (spec 07 section 5.4): before round 2, 3 and 4. Four rounds
/// in all, 10 s of waiting in all by default; a test knob in `ApplyOptions`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObservePolicy {
    /// The wait before each round after the first one; its length is the number of extra rounds.
    pub waits: [Duration; 3],
}

impl Default for ObservePolicy {
    /// 1 s, 3 s, 6 s.
    fn default() -> Self {
        ObservePolicy {
            waits: [
                Duration::from_secs(1),
                Duration::from_secs(3),
                Duration::from_secs(6),
            ],
        }
    }
}

impl ObservePolicy {
    /// No wait at all: the rounds still run (tests that do not model a delay).
    pub const fn instant() -> ObservePolicy {
        ObservePolicy {
            waits: [Duration::ZERO; 3],
        }
    }
}

/// What [`settle`] found.
#[derive(Debug, Default)]
pub(crate) struct Settled {
    /// UIDs found absent in some round, ascending.
    pub absent: Vec<u32>,
    /// UIDs still present when the rounds ended (or the observation was cut short), ascending.
    pub present: Vec<u32>,
    /// Why the observation ended before its last round, when it did: the caller records `absent` first, then
    /// stops the run with this. `present` then holds the UIDs nobody could look at: they stay `Sending`.
    pub stop: Option<Stop>,
}

/// Observes the slice `uids` (ascending) with a fresh view, as the module text says. Never writes, never sends a
/// second `MOVE`; whatever was seen absent before a stop is returned with it.
pub(crate) async fn settle(link: &mut Link, uids: &[u32], policy: &ObservePolicy) -> Settled {
    let mut out = Settled {
        present: uids.to_vec(),
        ..Settled::default()
    };
    if let Err(stop) = link.refresh_view().await {
        out.stop = Some(stop);
        return out;
    }
    for round in 0..=policy.waits.len() {
        if round > 0 {
            let wait = policy.waits.get(round - 1).copied().unwrap_or_default();
            let step = async {
                link.pause(wait).await?;
                link.renew_planned().await
            }
            .await;
            if let Err(stop) = step {
                out.stop = Some(stop);
                break;
            }
        }
        match observe(link, &out.present).await {
            Ok(seen) => {
                out.absent.extend(seen.absent);
                out.present = seen.present;
            }
            Err(stop) => {
                out.stop = Some(stop);
                break;
            }
        }
        if out.present.is_empty() {
            break;
        }
    }
    out.absent.sort_unstable();
    out
}

/// Observes `uids` (ascending), `FETCH_UIDS` at a time.
///
/// Errors: as [`fetch_ids`].
pub(crate) async fn observe(link: &mut Link, uids: &[u32]) -> Result<Observation, Stop> {
    let mut out = Observation::default();
    for chunk in uids.chunks(FETCH_UIDS) {
        let answered = fetch_ids(link, chunk).await?;
        let part = split(chunk, |uid| answered.contains_key(&uid));
        out.absent.extend(part.absent);
        out.present.extend(part.present);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_means_moved_and_present_means_not() {
        let listed = [2u32, 4, 9];
        let o = split(&[1, 2, 3, 4, 9, 10], |u| listed.contains(&u));
        assert_eq!(o.absent, [1, 3, 10]);
        assert_eq!(o.present, [2, 4, 9]);
        assert_eq!(split(&[], |_| true), Observation::default());
    }
}
