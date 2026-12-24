//! `classify`: the verdict on one planned item given what Gmail answered to the read-only verification
//! `UID FETCH <set> (UID X-GM-MSGID FLAGS)` (spec 07 section 8.3 step 2, D2).
//!
//! `classify` is pure: no I/O. [`verify_items`] is the driver: it asks Gmail about the items in `UidSet`s of at
//! most 500 UIDs on the read-only connection and calls `classify` once per item, with the record the server
//! returned for that UID, or `None` when the UID was absent from the answer. Nothing is written here.

use std::collections::HashMap;
use std::ops::ControlFlow;

use whosmailing_imap::{IdRecord, ImapError, MAX_SET_UIDS, UidSet};
use whosmailing_store::TrashMoveItem;

use super::conn::{Link, Stop, is_transient};
use super::problem::TrashProblem;

/// What the verification decides about one item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Same message, not protected: it may be moved.
    Verified,
    /// The UID is absent from All Mail: skipped, and left to the sync (D13).
    Gone,
    /// Starred in Gmail since the last sync and starred mail is protected (D10), or a draft since the plan (S7-8,
    /// always): skipped.
    Protected,
    /// The server's `X-GM-MSGID` for this UID (or the UID itself) is not the planned one: the local database does
    /// not describe this mailbox, so the whole run stops before anything is written (D2, I36).
    Mismatch,
}

/// Classifies `item` against the server's `answer` for its UID.
///
/// Inputs: the planned item, `Some(record)` when the answer held that UID, `None` when it did not, and whether
/// starred mail is protected (the plan's `protectStarred`). Output, in this order: no record is `Gone`; a record
/// for another UID or with another `X-GM-MSGID` is `Mismatch` (checked before the star, so a swapped message is
/// never reported as merely protected); a starred message with protection on is `Protected`; anything else is
/// `Verified`. A message that is a draft in Gmail is `Protected` whatever the plan says (S7-8: the plan's own
/// protection of drafts is from local flags that may be stale), checked after the identity.
pub(crate) fn classify(
    item: &TrashMoveItem,
    answer: Option<&IdRecord>,
    protect_starred: bool,
) -> Verdict {
    let Some(record) = answer else {
        return Verdict::Gone;
    };
    if record.uid != item.uid || record.gm_msgid != item.gm_msgid {
        return Verdict::Mismatch;
    }
    if record.draft || (record.flagged && protect_starred) {
        return Verdict::Protected;
    }
    Verdict::Verified
}

/// Most UIDs of one verification or observation fetch (spec 07 D7).
pub(crate) const FETCH_UIDS: usize = MAX_SET_UIDS as usize;

/// `UID FETCH <set> (UID X-GM-MSGID FLAGS)` for ascending `uids` (at most [`FETCH_UIDS`]): the records the server
/// answered, by UID. A throttled answer is waited out and the command repeated; a lost connection is renewed
/// (within the run's reconnect budget) and the command repeated. Read-only. It does not look at the cancel token:
/// the observation of a move in flight must complete (spec 07 section 8.3).
///
/// Errors: `Stop::Cancelled`, `Stop::Throttled`, `Stop::Failed(..)` for anything no retry cures.
pub(crate) async fn fetch_ids(
    link: &mut Link,
    uids: &[u32],
) -> Result<HashMap<u32, IdRecord>, Stop> {
    let set = UidSet::from_sorted(uids).map_err(|_| {
        Stop::Failed(crate::error::EngineError::Internal(
            "a fetch set is not canonical",
        ))
    })?;
    loop {
        let mut found: HashMap<u32, IdRecord> = HashMap::with_capacity(uids.len());
        let outcome = link
            .session()?
            .uid_fetch_ids(&set, |record| {
                found.insert(record.uid, record);
                ControlFlow::Continue(())
            })
            .await;
        match outcome {
            Ok(summary) => {
                link.progress_bytes(summary.bytes);
                link.completed();
                return Ok(found);
            }
            Err(ImapError::Throttled) => link.throttled().await?,
            Err(e) if is_transient(&e) => link.lost(e).await?,
            Err(e) => return Err(e.into()),
        }
    }
}

/// What the verification decided, item by item.
#[derive(Debug, Default)]
pub(crate) struct Verification {
    /// The items that may move, ascending by UID.
    pub verified: Vec<TrashMoveItem>,
    /// The items no longer in All Mail.
    pub gone: Vec<(u16, u32)>,
    /// The items that became starred.
    pub protected: Vec<(u16, u32)>,
}

/// Verifies `items` (ascending by UID, one mailbox) against Gmail, `FETCH_UIDS` at a time.
///
/// Stops at the first `X-GM-MSGID` mismatch with `TrashProblem::VerifyMismatch`: nothing is written. The
/// counters are published after every set.
///
/// Errors: as [`fetch_ids`], plus `Failed(Trash(VerifyMismatch))`.
pub(crate) async fn verify_items(
    link: &mut Link,
    items: &[TrashMoveItem],
    protect_starred: bool,
    publish: impl Fn(&Verification, usize),
) -> Result<Verification, Stop> {
    let mut out = Verification::default();
    let mut done = 0usize;
    for chunk in items.chunks(FETCH_UIDS) {
        link.check_cancel()?;
        let uids: Vec<u32> = chunk.iter().map(|i| i.uid).collect();
        let answered = fetch_ids(link, &uids).await?;
        for item in chunk {
            match classify(item, answered.get(&item.uid), protect_starred) {
                Verdict::Verified => out.verified.push(*item),
                Verdict::Gone => out.gone.push((item.mailbox, item.uid)),
                Verdict::Protected => out.protected.push((item.mailbox, item.uid)),
                Verdict::Mismatch => return Err(TrashProblem::VerifyMismatch.into()),
            }
        }
        done = done.saturating_add(chunk.len());
        publish(&out, done);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item() -> TrashMoveItem {
        TrashMoveItem {
            mailbox: 0,
            uid: 77,
            gm_msgid: 1_234_567_890_123,
            size: 5_000,
        }
    }

    fn record(uid: u32, gm_msgid: u64, flagged: bool) -> IdRecord {
        IdRecord {
            uid,
            gm_msgid,
            flagged,
            seen: false,
            draft: false,
        }
    }

    #[test]
    fn same_message_is_verified() {
        let it = item();
        for seen in [false, true] {
            let r = IdRecord {
                seen,
                ..record(it.uid, it.gm_msgid, false)
            };
            assert_eq!(classify(&it, Some(&r), true), Verdict::Verified);
        }
    }

    #[test]
    fn an_absent_uid_is_gone() {
        assert_eq!(classify(&item(), None, true), Verdict::Gone);
        assert_eq!(classify(&item(), None, false), Verdict::Gone);
    }

    #[test]
    fn a_different_message_id_stops_the_run() {
        let it = item();
        for gm in [it.gm_msgid + 1, it.gm_msgid - 1, 1, u64::MAX] {
            assert_eq!(
                classify(&it, Some(&record(it.uid, gm, false)), true),
                Verdict::Mismatch
            );
        }
        // A swapped message that is also starred is a mismatch, not a protection.
        assert_eq!(
            classify(&it, Some(&record(it.uid, it.gm_msgid + 1, true)), true),
            Verdict::Mismatch
        );
    }

    #[test]
    fn a_record_for_another_uid_is_a_mismatch() {
        let it = item();
        assert_eq!(
            classify(&it, Some(&record(it.uid + 1, it.gm_msgid, false)), true),
            Verdict::Mismatch
        );
    }

    #[test]
    fn a_star_protects_unless_the_plan_includes_starred_mail() {
        let it = item();
        let r = record(it.uid, it.gm_msgid, true);
        assert_eq!(classify(&it, Some(&r), true), Verdict::Protected);
        assert_eq!(classify(&it, Some(&r), false), Verdict::Verified);
    }

    #[test]
    fn a_draft_is_protected_even_when_starred_mail_is_not() {
        let it = item();
        let r = IdRecord {
            draft: true,
            ..record(it.uid, it.gm_msgid, false)
        };
        for protect_starred in [true, false] {
            assert_eq!(classify(&it, Some(&r), protect_starred), Verdict::Protected);
        }
        // A swapped message that is a draft is still a mismatch, and a gone one is gone.
        let swapped = IdRecord {
            draft: true,
            ..record(it.uid, it.gm_msgid + 1, false)
        };
        assert_eq!(classify(&it, Some(&swapped), false), Verdict::Mismatch);
        assert_eq!(classify(&it, None, false), Verdict::Gone);
    }

    #[test]
    fn an_item_with_an_unknown_message_id_never_verifies() {
        let it = TrashMoveItem {
            gm_msgid: 0,
            ..item()
        };
        // Gmail never answers 0, so such an item stops the run instead of moving an unchecked message.
        assert_eq!(
            classify(&it, Some(&record(it.uid, 5, false)), true),
            Verdict::Mismatch
        );
    }
}
