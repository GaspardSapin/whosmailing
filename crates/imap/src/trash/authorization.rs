//! `MoveAuthorization`: the list of UIDs a run may move (spec `docs/specs/07-trash.md` section 6.2, I36).

use std::ops::Range;

use crate::error::ImapError;
use crate::fetch::{MAX_SET_UIDS, UidSet};

/// Most UIDs one authorization may hold (spec 07 D7: 100,000 messages per batch).
pub const MAX_AUTHORIZED_UIDS: usize = 100_000;

/// Why an authorization was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AuthorizationError {
    /// No UID was given.
    #[error("empty authorization")]
    Empty,
    /// More than 100,000 UIDs.
    #[error("authorization too large")]
    TooMany,
    /// The UIDs are not strictly ascending.
    #[error("UIDs not strictly ascending")]
    NotAscending,
    /// A UID, or the `UIDVALIDITY`, is zero.
    #[error("UID zero")]
    Zero,
}

/// The only argument of `TrashMoveSession::uid_move_to_trash` that names mail: the `UIDVALIDITY` of the plan and the
/// ascending, deduplicated UIDs verified in this run (at most 100,000). The fields are private.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveAuthorization {
    uidvalidity: u32,
    uids: Vec<u32>,
}

impl MoveAuthorization {
    /// Builds the authorization. Called only by `engine/src/trash/mover.rs` (a source scan of `make check-net`
    /// enforces it).
    ///
    /// Input: the `UIDVALIDITY` and the UIDs. Errors: `Empty`, `TooMany` (more than 100,000), `NotAscending` (a UID
    /// is not above the one before it, which also refuses a duplicate), `Zero` (a UID or the `UIDVALIDITY` is 0).
    pub fn new(uidvalidity: u32, uids: Vec<u32>) -> Result<MoveAuthorization, AuthorizationError> {
        if uids.is_empty() {
            return Err(AuthorizationError::Empty);
        }
        if uids.len() > MAX_AUTHORIZED_UIDS {
            return Err(AuthorizationError::TooMany);
        }
        if uidvalidity == 0 {
            return Err(AuthorizationError::Zero);
        }
        let mut previous = 0_u32;
        for &uid in &uids {
            if uid == 0 {
                return Err(AuthorizationError::Zero);
            }
            if uid <= previous {
                return Err(AuthorizationError::NotAscending);
            }
            previous = uid;
        }
        Ok(MoveAuthorization { uidvalidity, uids })
    }

    /// The authorized UIDs, ascending.
    pub fn uids(&self) -> &[u32] {
        &self.uids
    }

    /// The `UIDVALIDITY` the authorization is bound to.
    pub fn uidvalidity(&self) -> u32 {
        self.uidvalidity
    }

    /// The canonical set of the slice `range` of the authorized UIDs: what one `UID MOVE` may carry. The only way
    /// the session builds the set of a command, so a command can never name a UID this authorization does not hold.
    ///
    /// Errors: `Protocol` when the range is empty, reaches past the list or holds more than 500 UIDs.
    pub(crate) fn set_for(&self, range: Range<usize>) -> Result<UidSet, ImapError> {
        let slice = self
            .uids
            .get(range)
            .filter(|s| !s.is_empty() && s.len() <= MAX_SET_UIDS as usize)
            .ok_or(ImapError::Protocol("move range outside the authorization"))?;
        UidSet::from_sorted(slice)
            .map_err(|_| ImapError::Protocol("move range outside the authorization"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_valid_authorization_keeps_what_it_was_given() {
        let auth = MoveAuthorization::new(42, vec![1, 5, 6, 40]).unwrap();
        assert_eq!(auth.uids(), [1, 5, 6, 40]);
        assert_eq!(auth.uidvalidity(), 42);
        let top = MoveAuthorization::new(u32::MAX, vec![u32::MAX]).unwrap();
        assert_eq!(top.uids(), [u32::MAX]);
    }

    #[test]
    fn every_violation_is_refused() {
        assert_eq!(
            MoveAuthorization::new(1, vec![]),
            Err(AuthorizationError::Empty)
        );
        assert_eq!(
            MoveAuthorization::new(0, vec![1]),
            Err(AuthorizationError::Zero)
        );
        assert_eq!(
            MoveAuthorization::new(1, vec![0]),
            Err(AuthorizationError::Zero)
        );
        assert_eq!(
            MoveAuthorization::new(1, vec![0, 1]),
            Err(AuthorizationError::Zero)
        );
        assert_eq!(
            MoveAuthorization::new(1, vec![1, 0]),
            Err(AuthorizationError::Zero)
        );
        for list in [vec![5, 5], vec![5, 4], vec![1, 3, 2], vec![2, 1]] {
            assert_eq!(
                MoveAuthorization::new(1, list.clone()),
                Err(AuthorizationError::NotAscending),
                "{list:?}"
            );
        }
        let too_many: Vec<u32> = (1..=MAX_AUTHORIZED_UIDS as u32 + 1).collect();
        assert_eq!(
            MoveAuthorization::new(1, too_many),
            Err(AuthorizationError::TooMany)
        );
        let at_cap: Vec<u32> = (1..=MAX_AUTHORIZED_UIDS as u32).collect();
        assert!(MoveAuthorization::new(1, at_cap).is_ok());
    }

    #[test]
    fn a_slice_becomes_a_canonical_set_of_at_most_500_uids() {
        let uids: Vec<u32> = (1..=1_200).map(|n| n * 2).collect();
        let auth = MoveAuthorization::new(7, uids).unwrap();
        let first = auth.set_for(0..500).unwrap();
        assert_eq!(first.len(), 500);
        assert!(first.contains(2) && first.contains(1000) && !first.contains(1002));
        let last = auth.set_for(1_100..1_200).unwrap();
        assert_eq!(last.len(), 100);
        assert!(last.contains(2_400));
        let reversed = Range { start: 5, end: 3 };
        for range in [0..501, 0..0, 1_190..1_201, 2_000..2_001, reversed] {
            assert!(auth.set_for(range.clone()).is_err(), "{range:?}");
        }
    }
}
