//! `decide`: which kind of run follows from the stored state and the server's counters (spec 05 section 7.1).
//!
//! Pure: no I/O, no clock. The table of section 7.1, row by row, in this order:
//!
//! 1. `restart`: `Auto` scans from zero; `SyncOnly` refuses (`FullScanNeeded`): it never starts a full download.
//! 2. `UIDVALIDITY` differs, or `UIDNEXT <= max_uid_hi`: `Auto` scans from zero, `SyncOnly` refuses
//!    (`FullScanNeeded`).
//! 3. No `last_full_scan_at`: `Auto` scans (resumes or starts, as in step 4), `SyncOnly` refuses (`NoCompleteScan`).
//! 4. Server without `HIGHESTMODSEQ`: `Err(Imap(MissingCapability("CONDSTORE")))`, in both modes.
//! 5. Otherwise a sync, or "up to date" when nothing can have changed.

use whosmailing_imap::{ImapError, MailboxStatus};
use whosmailing_store::{ChunkSummary, MailboxState};

use crate::error::EngineError;
use crate::scan::{RunMode, ScanProblem, range_to_plan, uidnext_regressed};

/// The capability whose absence fails a sync (`MissingCapability`).
const CONDSTORE: &str = "CONDSTORE";

/// Everything the decision reads.
pub(crate) struct DecideInput<'a> {
    /// The stored state of the mailbox.
    pub stored: &'a MailboxState,
    /// The chunk table summary.
    pub chunks: &'a ChunkSummary,
    /// The control `EXAMINE` of this run (`T0`).
    pub server: &'a MailboxStatus,
    /// `--restart`.
    pub restart: bool,
    /// `Auto` or `SyncOnly`.
    pub mode: RunMode,
    /// `--verify`.
    pub verify: bool,
    /// Live rows of the mailbox in the model.
    pub local_rows: u64,
}

/// Where the change detection starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Since {
    /// `CHANGEDSINCE <base>`: the stored sync base.
    Base(u64),
    /// The base is unusable (missing, zero, or above the server's): `CHANGEDSINCE 1`, reported as `modseqReset`.
    Reset,
}

impl Since {
    /// The `n` of `CHANGEDSINCE n`: the base, or 1 after a reset. Always `>= 1`.
    pub(crate) fn changedsince(self) -> u64 {
        match self {
            Since::Base(m) => m,
            Since::Reset => 1,
        }
    }
}

/// The plan of a sync run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SyncPlan {
    /// `max_uid_hi` of the chunk table before this run's tail (0 when nothing is planned).
    pub known_hi: u32,
    /// Where the change detection starts.
    pub since: Since,
    /// The tail `lo..=hi` to fetch as new mail, `None` when empty.
    pub tail: Option<(u32, u32)>,
}

/// What `decide` returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    /// A full scan; `reset` discards the stored scan (restart, `UIDVALIDITY` change, `UIDNEXT` regression).
    Scan {
        /// Discard the stored scan first.
        reset: bool,
    },
    /// A sync.
    Sync(SyncPlan),
    /// Nothing to do: write `last_sync_at` and finish.
    UpToDate(SyncPlan),
    /// Refuse to start (`NoCompleteScan`, `FullScanNeeded`).
    Refuse(ScanProblem),
}

/// `true` when the stored scan cannot be continued or synced: the `UIDVALIDITY` changed, or the server's
/// `UIDNEXT` is not above the highest UID of the stored chunks (it can never go backwards). The one rule behind
/// row 2 of the table, shared with the scan's start sequence.
///
/// Inputs: the stored and the server `UIDVALIDITY`, `max_uid_hi` of the chunk table and the server's `UIDNEXT`.
pub(crate) fn needs_full_rescan(
    stored_uidvalidity: u32,
    server_uidvalidity: u32,
    max_uid_hi: Option<u32>,
    uid_next: u32,
) -> bool {
    stored_uidvalidity != server_uidvalidity || uidnext_regressed(max_uid_hi, uid_next)
}

/// The change-detection start: the stored base when it is usable, else a reset. A base is unusable when it is
/// missing, zero (`CHANGEDSINCE` needs `>= 1`), or above the server's `HIGHESTMODSEQ` (the server lost or
/// renumbered its history).
fn since_of(stored: Option<u64>, server: u64) -> Since {
    match stored {
        Some(m) if (1..=server).contains(&m) => Since::Base(m),
        _ => Since::Reset,
    }
}

/// Decides the kind of run.
///
/// Input: see [`DecideInput`]. Output: the [`Decision`]. A `Sync` or `UpToDate` plan carries `known_hi`
/// (`max_uid_hi`, 0 when nothing is planned), `since` and the `tail` (`range_to_plan`, so `None` exactly when
/// `UIDNEXT == known_hi + 1`). `UpToDate` needs all of: `HIGHESTMODSEQ` equal to the stored base, no tail, no
/// pending or failed chunk, `local_rows == EXISTS` and no `--verify`.
///
/// Errors: `Imap(MissingCapability("CONDSTORE"))` when a sync is needed and the server reports no
/// `HIGHESTMODSEQ`.
pub(crate) fn decide(input: &DecideInput<'_>) -> Result<Decision, EngineError> {
    let DecideInput {
        stored,
        chunks,
        server,
        restart,
        mode,
        verify,
        local_rows,
    } = *input;
    let sync_only = mode == RunMode::SyncOnly;

    // Row 1: an explicit restart is a full scan, which `SyncOnly` never starts.
    if restart {
        return Ok(if sync_only {
            Decision::Refuse(ScanProblem::FullScanNeeded)
        } else {
            Decision::Scan { reset: true }
        });
    }
    // Row 2: the stored scan describes another mailbox.
    if needs_full_rescan(
        stored.uidvalidity,
        server.uid_validity,
        chunks.max_uid_hi,
        server.uid_next,
    ) {
        return Ok(if sync_only {
            Decision::Refuse(ScanProblem::FullScanNeeded)
        } else {
            Decision::Scan { reset: true }
        });
    }
    // Row 3: no complete scan to build on.
    if stored.last_full_scan_at.is_none() {
        return Ok(if sync_only {
            Decision::Refuse(ScanProblem::NoCompleteScan)
        } else {
            Decision::Scan { reset: false }
        });
    }
    // Row 4: change detection needs the server's modification sequence.
    let Some(highest) = server.highest_modseq else {
        return Err(EngineError::Imap(ImapError::MissingCapability(CONDSTORE)));
    };
    // Row 5: a sync.
    let since = since_of(stored.highest_modseq, highest);
    let plan = SyncPlan {
        known_hi: chunks.max_uid_hi.unwrap_or(0),
        since,
        tail: range_to_plan(chunks.max_uid_hi, server.uid_next),
    };
    let up_to_date = since == Since::Base(highest)
        && plan.tail.is_none()
        && chunks.pending == 0
        && chunks.failed == 0
        && local_rows == u64::from(server.exists)
        && !verify;
    Ok(if up_to_date {
        Decision::UpToDate(plan)
    } else {
        Decision::Sync(plan)
    })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const UV: u32 = 77;

    fn stored() -> MailboxState {
        MailboxState {
            uidvalidity: UV,
            uidnext: Some(1_001),
            highest_modseq: Some(500),
            max_uid: 1_000,
            exists_count: Some(900),
            last_full_scan_at: Some(1_700_000_000),
            last_sync_at: None,
            special_use: Some("all".to_owned()),
        }
    }

    fn chunks() -> ChunkSummary {
        ChunkSummary {
            pending: 0,
            done: 20,
            failed: 0,
            rows_done: 900,
            bytes_done: 1,
            max_uid_hi: Some(1_000),
        }
    }

    fn server() -> MailboxStatus {
        MailboxStatus {
            exists: 900,
            recent: 0,
            uid_validity: UV,
            uid_next: 1_001,
            highest_modseq: Some(500),
            read_only: true,
        }
    }

    fn go(
        stored: &MailboxState,
        chunks: &ChunkSummary,
        server: &MailboxStatus,
        mode: RunMode,
        restart: bool,
        verify: bool,
        local_rows: u64,
    ) -> Result<Decision, EngineError> {
        decide(&DecideInput {
            stored,
            chunks,
            server,
            restart,
            mode,
            verify,
            local_rows,
        })
    }

    fn auto(s: &MailboxState, c: &ChunkSummary, v: &MailboxStatus, local: u64) -> Decision {
        go(s, c, v, RunMode::Auto, false, false, local).unwrap()
    }

    fn only(s: &MailboxState, c: &ChunkSummary, v: &MailboxStatus, local: u64) -> Decision {
        go(s, c, v, RunMode::SyncOnly, false, false, local).unwrap()
    }

    fn plan(since: Since, tail: Option<(u32, u32)>) -> SyncPlan {
        SyncPlan {
            known_hi: 1_000,
            since,
            tail,
        }
    }

    #[test]
    fn nothing_changed_is_up_to_date_in_both_modes() {
        let want = Decision::UpToDate(plan(Since::Base(500), None));
        assert_eq!(auto(&stored(), &chunks(), &server(), 900), want);
        assert_eq!(only(&stored(), &chunks(), &server(), 900), want);
    }

    #[test]
    fn each_condition_of_up_to_date_is_needed() {
        let (s, c, v) = (stored(), chunks(), server());
        // The modseq moved.
        let moved = MailboxStatus {
            highest_modseq: Some(501),
            ..v
        };
        assert_eq!(
            auto(&s, &c, &moved, 900),
            Decision::Sync(plan(Since::Base(500), None))
        );
        // New mail: UIDNEXT moved, the tail is planned.
        let grown = MailboxStatus {
            uid_next: 1_011,
            exists: 910,
            ..v
        };
        assert_eq!(
            auto(&s, &c, &grown, 900),
            Decision::Sync(plan(Since::Base(500), Some((1_001, 1_010))))
        );
        // The local count disagrees with EXISTS: the gate will search.
        assert_eq!(
            auto(&s, &c, &v, 899),
            Decision::Sync(plan(Since::Base(500), None))
        );
        assert_eq!(
            auto(&s, &c, &v, 901),
            Decision::Sync(plan(Since::Base(500), None))
        );
        // A pending or a failed chunk of an earlier killed tail.
        for c in [
            ChunkSummary { pending: 1, ..c },
            ChunkSummary { failed: 1, ..c },
        ] {
            assert_eq!(
                auto(&s, &c, &v, 900),
                Decision::Sync(plan(Since::Base(500), None))
            );
        }
        // --verify always syncs.
        assert_eq!(
            go(&s, &c, &v, RunMode::Auto, false, true, 900).unwrap(),
            Decision::Sync(plan(Since::Base(500), None))
        );
    }

    #[test]
    fn an_unusable_base_is_a_reset() {
        let (c, v) = (chunks(), server());
        let sync_reset = Decision::Sync(plan(Since::Reset, None));
        // Never stored.
        let none = MailboxState {
            highest_modseq: None,
            ..stored()
        };
        assert_eq!(auto(&none, &c, &v, 900), sync_reset);
        // Zero cannot be sent as CHANGEDSINCE.
        let zero = MailboxState {
            highest_modseq: Some(0),
            ..stored()
        };
        assert_eq!(auto(&zero, &c, &v, 900), sync_reset);
        // Above the server's value: the history was lost.
        let above = MailboxState {
            highest_modseq: Some(501),
            ..stored()
        };
        assert_eq!(auto(&above, &c, &v, 900), sync_reset);
        // Even a forged huge value (a negative column read back as u64).
        let huge = MailboxState {
            highest_modseq: Some(u64::MAX),
            ..stored()
        };
        assert_eq!(auto(&huge, &c, &v, 900), sync_reset);
        // A reset is never "up to date", even with everything else equal.
        assert_eq!(Since::Reset.changedsince(), 1);
        assert_eq!(Since::Base(42).changedsince(), 42);
    }

    #[test]
    fn restart_scans_from_zero_and_sync_only_refuses_it() {
        let (s, c, v) = (stored(), chunks(), server());
        assert_eq!(
            go(&s, &c, &v, RunMode::Auto, true, false, 900).unwrap(),
            Decision::Scan { reset: true }
        );
        assert_eq!(
            go(&s, &c, &v, RunMode::SyncOnly, true, false, 900).unwrap(),
            Decision::Refuse(ScanProblem::FullScanNeeded)
        );
    }

    #[test]
    fn a_changed_uidvalidity_or_a_uidnext_regression_needs_a_full_scan() {
        let (s, c, v) = (stored(), chunks(), server());
        let other = MailboxStatus {
            uid_validity: UV + 1,
            ..v
        };
        let back = MailboxStatus {
            uid_next: 1_000,
            ..v
        };
        let far_back = MailboxStatus { uid_next: 3, ..v };
        for bad in [other, back, far_back] {
            assert_eq!(auto(&s, &c, &bad, 900), Decision::Scan { reset: true });
            assert_eq!(
                only(&s, &c, &bad, 900),
                Decision::Refuse(ScanProblem::FullScanNeeded)
            );
        }
        // The uidvalidity check comes before the complete-scan check and before the CONDSTORE check.
        let incomplete = MailboxState {
            last_full_scan_at: None,
            ..s.clone()
        };
        assert_eq!(
            only(&incomplete, &c, &other, 900),
            Decision::Refuse(ScanProblem::FullScanNeeded)
        );
        let no_modseq = MailboxStatus {
            highest_modseq: None,
            ..other
        };
        assert_eq!(
            auto(&s, &c, &no_modseq, 900),
            Decision::Scan { reset: true }
        );
    }

    #[test]
    fn a_scan_that_never_completed_resumes_or_is_refused() {
        let (c, v) = (chunks(), server());
        let s = MailboxState {
            last_full_scan_at: None,
            ..stored()
        };
        assert_eq!(auto(&s, &c, &v, 900), Decision::Scan { reset: false });
        assert_eq!(
            only(&s, &c, &v, 900),
            Decision::Refuse(ScanProblem::NoCompleteScan)
        );
        // A database with nothing at all (a fresh mailbox row): the same answer.
        let fresh = MailboxState {
            uidvalidity: UV,
            ..MailboxState::default()
        };
        let nothing = ChunkSummary::default();
        assert_eq!(
            auto(&fresh, &nothing, &v, 0),
            Decision::Scan { reset: false }
        );
        assert_eq!(
            only(&fresh, &nothing, &v, 0),
            Decision::Refuse(ScanProblem::NoCompleteScan)
        );
    }

    #[test]
    fn a_server_without_a_modseq_fails_a_sync_in_both_modes() {
        let (s, c) = (stored(), chunks());
        let v = MailboxStatus {
            highest_modseq: None,
            ..server()
        };
        for mode in [RunMode::Auto, RunMode::SyncOnly] {
            let err = go(&s, &c, &v, mode, false, false, 900).unwrap_err();
            assert!(
                matches!(
                    err,
                    EngineError::Imap(ImapError::MissingCapability("CONDSTORE"))
                ),
                "{err:?}"
            );
        }
        // But a scan that never completed does not need it: that is a plain step-4 scan.
        let incomplete = MailboxState {
            last_full_scan_at: None,
            ..s
        };
        assert_eq!(
            auto(&incomplete, &c, &v, 900),
            Decision::Scan { reset: false }
        );
    }

    #[test]
    fn a_killed_tail_is_a_sync_whose_tail_is_only_what_is_new() {
        // The previous sync planned 1_001..=1_010 and died: those chunks are pending, max_uid_hi covers them.
        let c = ChunkSummary {
            pending: 1,
            max_uid_hi: Some(1_010),
            ..chunks()
        };
        let v = MailboxStatus {
            uid_next: 1_011,
            exists: 910,
            ..server()
        };
        assert_eq!(
            auto(&stored(), &c, &v, 900),
            Decision::Sync(SyncPlan {
                known_hi: 1_010,
                since: Since::Base(500),
                tail: None,
            })
        );
        // More mail arrived since.
        let v = MailboxStatus {
            uid_next: 1_021,
            exists: 920,
            ..v
        };
        assert_eq!(
            auto(&stored(), &c, &v, 900),
            Decision::Sync(SyncPlan {
                known_hi: 1_010,
                since: Since::Base(500),
                tail: Some((1_011, 1_020)),
            })
        );
    }

    #[test]
    fn an_empty_complete_mailbox_is_up_to_date() {
        let s = MailboxState {
            highest_modseq: Some(3),
            ..stored()
        };
        let c = ChunkSummary::default();
        let v = MailboxStatus {
            exists: 0,
            uid_next: 1,
            highest_modseq: Some(3),
            ..server()
        };
        assert_eq!(
            auto(&s, &c, &v, 0),
            Decision::UpToDate(SyncPlan {
                known_hi: 0,
                since: Since::Base(3),
                tail: None,
            })
        );
    }

    #[test]
    fn needs_full_rescan_is_the_shared_rule() {
        assert!(!needs_full_rescan(1, 1, None, 1));
        assert!(!needs_full_rescan(1, 1, Some(10), 11));
        assert!(needs_full_rescan(1, 2, Some(10), 11));
        assert!(needs_full_rescan(1, 1, Some(10), 10));
    }

    fn arb_state() -> impl Strategy<Value = MailboxState> {
        (
            0u32..4,
            proptest::option::of(0u64..2_000),
            proptest::option::of(0i64..10),
        )
            .prop_map(|(uv, modseq, full)| MailboxState {
                uidvalidity: uv,
                highest_modseq: modseq,
                last_full_scan_at: full,
                ..MailboxState::default()
            })
    }

    fn arb_chunks() -> impl Strategy<Value = ChunkSummary> {
        (0u32..3, 0u32..3, proptest::option::of(0u32..200)).prop_map(|(pending, failed, hi)| {
            ChunkSummary {
                pending,
                failed,
                max_uid_hi: hi,
                ..ChunkSummary::default()
            }
        })
    }

    fn arb_server() -> impl Strategy<Value = MailboxStatus> {
        (
            0u32..4,
            1u32..260,
            proptest::option::of(0u64..2_000),
            0u32..300,
        )
            .prop_map(|(uv, next, modseq, exists)| MailboxStatus {
                exists,
                recent: 0,
                uid_validity: uv,
                uid_next: next,
                highest_modseq: modseq,
                read_only: true,
            })
    }

    proptest! {
        /// `decide` is total (never panics) and its answers obey the table, for any stored state.
        #[test]
        fn decide_is_total_and_follows_the_table(
            s in arb_state(), c in arb_chunks(), v in arb_server(),
            restart: bool, verify: bool, local in 0u64..400, sync_only: bool,
        ) {
            let mode = if sync_only { RunMode::SyncOnly } else { RunMode::Auto };
            let out = go(&s, &c, &v, mode, restart, verify, local);
            let rescan = restart || needs_full_rescan(s.uidvalidity, v.uid_validity, c.max_uid_hi, v.uid_next);
            match out {
                Err(e) => {
                    prop_assert!(
                        matches!(e, EngineError::Imap(ImapError::MissingCapability("CONDSTORE"))),
                        "{:?}", e
                    );
                    prop_assert!(!rescan && s.last_full_scan_at.is_some() && v.highest_modseq.is_none());
                }
                Ok(Decision::Scan { reset }) => {
                    prop_assert!(!sync_only, "SyncOnly never scans");
                    prop_assert_eq!(reset, rescan);
                    prop_assert!(rescan || s.last_full_scan_at.is_none());
                }
                Ok(Decision::Refuse(problem)) => {
                    prop_assert!(sync_only);
                    if rescan {
                        prop_assert_eq!(problem, ScanProblem::FullScanNeeded);
                    } else {
                        prop_assert_eq!(problem, ScanProblem::NoCompleteScan);
                        prop_assert!(s.last_full_scan_at.is_none());
                    }
                }
                Ok(Decision::Sync(p) | Decision::UpToDate(p)) => {
                    prop_assert!(!rescan && s.last_full_scan_at.is_some());
                    let highest = v.highest_modseq.expect("checked by decide");
                    prop_assert_eq!(p.known_hi, c.max_uid_hi.unwrap_or(0));
                    prop_assert_eq!(p.tail, range_to_plan(c.max_uid_hi, v.uid_next));
                    prop_assert!(p.since.changedsince() >= 1);
                    if let Since::Base(m) = p.since {
                        prop_assert!((1..=highest).contains(&m));
                    }
                    if let Some((lo, hi)) = p.tail {
                        prop_assert_eq!(lo, p.known_hi + 1);
                        prop_assert_eq!(hi, v.uid_next - 1);
                    }
                }
            }
        }

        /// `UpToDate` holds exactly when nothing at all can have changed.
        #[test]
        fn up_to_date_means_nothing_can_have_changed(
            s in arb_state(), c in arb_chunks(), v in arb_server(), verify: bool, local in 0u64..400,
        ) {
            if let Ok(Decision::UpToDate(p)) = go(&s, &c, &v, RunMode::Auto, false, verify, local) {
                prop_assert!(!verify);
                prop_assert_eq!(p.tail, None);
                prop_assert_eq!((c.pending, c.failed), (0, 0));
                prop_assert_eq!(local, u64::from(v.exists));
                prop_assert_eq!(Some(p.since.changedsince()), v.highest_modseq);
                prop_assert_eq!(s.highest_modseq, v.highest_modseq);
            }
        }
    }
}
