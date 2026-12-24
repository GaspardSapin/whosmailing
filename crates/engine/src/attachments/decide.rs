//! `decide`: what an attachments pass does, from the stored state of the mailbox and the server's counters
//! (spec 06 section 8.2).
//!
//! Pure: no I/O, no clock. The table, row by row, in this order:
//!
//! 1. the database holds demo data: `Refuse(DemoDatabase)`;
//! 2. no `last_full_scan_at`: `Refuse(NoCompleteScan)`;
//! 3. `UIDVALIDITY` differs, or `UIDNEXT` is not above the highest stored UID: `Refuse(FullScanNeeded)`;
//! 4. nothing to scan (no unscanned live row, or, with `rescan`, no live row at all): `UpToDate`;
//! 5. otherwise `Run { rows }`: the unscanned live rows, or all live rows with `rescan` (the reset has been or
//!    will be done before planning).
//!
//! A refusal writes nothing. The pass never scans or syncs: when the stored rows mean nothing (rows 2 and 3) a
//! scan or a sync decides what to do next.

use whosmailing_imap::MailboxStatus;
use whosmailing_store::MailboxState;

use crate::scan::{ScanProblem, uidnext_regressed};

/// Everything the decision reads.
pub(crate) struct AttachDecideInput<'a> {
    /// The database holds demo data (`demo_seed` meta key). Decided before any connection is opened.
    pub demo: bool,
    /// The stored state of the mailbox.
    pub stored: &'a MailboxState,
    /// The control `EXAMINE` of this run.
    pub server: &'a MailboxStatus,
    /// `--rescan`: every live row is to be scanned again.
    pub rescan: bool,
    /// Live rows of the mailbox in the model.
    pub live_rows: u64,
    /// Of those, rows without `ATTACH_SCANNED` (all of them after a rescan reset).
    pub unscanned_live: u64,
}

/// What `decide_attachments` returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AttachDecision {
    /// Run the pass over `rows` rows (known exactly: progress is exact, spec 06 D16).
    Run {
        /// Rows the pass will ask Gmail about.
        rows: u64,
    },
    /// Nothing is left to do: record the pass as complete and finish without a data connection.
    UpToDate,
    /// Refuse to start; nothing is written.
    Refuse(ScanProblem),
}

/// Decides what the pass does.
///
/// Input: see [`AttachDecideInput`]. Output: the [`AttachDecision`], by the table of the module documentation.
/// `UIDNEXT` is judged against the highest UID persisted (`stored.max_uid`): it can never go backwards inside one
/// `UIDVALIDITY`, so a server `UIDNEXT` at or below it means the stored rows describe another mailbox.
pub(crate) fn decide_attachments(i: &AttachDecideInput<'_>) -> AttachDecision {
    if i.demo {
        return AttachDecision::Refuse(ScanProblem::DemoDatabase);
    }
    if i.stored.last_full_scan_at.is_none() {
        return AttachDecision::Refuse(ScanProblem::NoCompleteScan);
    }
    if i.stored.uidvalidity != i.server.uid_validity
        || uidnext_regressed(Some(i.stored.max_uid), i.server.uid_next)
    {
        return AttachDecision::Refuse(ScanProblem::FullScanNeeded);
    }
    let rows = if i.rescan {
        i.live_rows
    } else {
        i.unscanned_live
    };
    if rows == 0 {
        AttachDecision::UpToDate
    } else {
        AttachDecision::Run { rows }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALIDITY: u32 = 7;
    const MAX_UID: u32 = 500;

    fn stored() -> MailboxState {
        MailboxState {
            uidvalidity: VALIDITY,
            uidnext: Some(MAX_UID + 1),
            highest_modseq: Some(9),
            max_uid: MAX_UID,
            exists_count: Some(400),
            last_full_scan_at: Some(1_000),
            last_sync_at: None,
            special_use: Some("all".to_owned()),
        }
    }

    fn server(uid_validity: u32, uid_next: u32) -> MailboxStatus {
        MailboxStatus {
            exists: 400,
            recent: 0,
            uid_validity,
            uid_next,
            highest_modseq: Some(9),
            read_only: true,
        }
    }

    /// An input over the healthy state with the given counts.
    struct Case {
        demo: bool,
        stored: MailboxState,
        server: MailboxStatus,
        rescan: bool,
        live_rows: u64,
        unscanned_live: u64,
    }

    impl Case {
        fn healthy(live_rows: u64, unscanned_live: u64) -> Case {
            Case {
                demo: false,
                stored: stored(),
                server: server(VALIDITY, MAX_UID + 1),
                rescan: false,
                live_rows,
                unscanned_live,
            }
        }

        fn decide(&self) -> AttachDecision {
            decide_attachments(&AttachDecideInput {
                demo: self.demo,
                stored: &self.stored,
                server: &self.server,
                rescan: self.rescan,
                live_rows: self.live_rows,
                unscanned_live: self.unscanned_live,
            })
        }
    }

    #[test]
    fn unscanned_rows_make_a_run_of_exactly_those_rows() {
        assert_eq!(
            Case::healthy(400, 400).decide(),
            AttachDecision::Run { rows: 400 }
        );
        assert_eq!(
            Case::healthy(400, 1).decide(),
            AttachDecision::Run { rows: 1 }
        );
    }

    #[test]
    fn nothing_unscanned_is_up_to_date() {
        assert_eq!(Case::healthy(400, 0).decide(), AttachDecision::UpToDate);
        assert_eq!(Case::healthy(0, 0).decide(), AttachDecision::UpToDate);
    }

    #[test]
    fn a_rescan_runs_over_every_live_row() {
        let mut c = Case::healthy(400, 0);
        c.rescan = true;
        assert_eq!(c.decide(), AttachDecision::Run { rows: 400 });
        // After the reset, every live row is unscanned: the same answer.
        let mut c = Case::healthy(400, 400);
        c.rescan = true;
        assert_eq!(c.decide(), AttachDecision::Run { rows: 400 });
        // The count of unscanned rows does not matter for a rescan.
        let mut c = Case::healthy(400, 17);
        c.rescan = true;
        assert_eq!(c.decide(), AttachDecision::Run { rows: 400 });
    }

    #[test]
    fn a_rescan_of_an_empty_mailbox_is_up_to_date() {
        let mut c = Case::healthy(0, 0);
        c.rescan = true;
        assert_eq!(c.decide(), AttachDecision::UpToDate);
    }

    #[test]
    fn demo_data_is_refused_first() {
        let mut c = Case::healthy(400, 400);
        c.demo = true;
        assert_eq!(
            c.decide(),
            AttachDecision::Refuse(ScanProblem::DemoDatabase)
        );
        // Before every other row of the table.
        c.stored.last_full_scan_at = None;
        c.server = server(VALIDITY + 1, 1);
        assert_eq!(
            c.decide(),
            AttachDecision::Refuse(ScanProblem::DemoDatabase)
        );
    }

    #[test]
    fn no_complete_scan_is_refused() {
        let mut c = Case::healthy(400, 400);
        c.stored.last_full_scan_at = None;
        assert_eq!(
            c.decide(),
            AttachDecision::Refuse(ScanProblem::NoCompleteScan)
        );
        // Also when there is nothing to scan, and before the identity checks (a restarted scan clears it).
        c.unscanned_live = 0;
        c.server = server(VALIDITY + 1, 1);
        assert_eq!(
            c.decide(),
            AttachDecision::Refuse(ScanProblem::NoCompleteScan)
        );
    }

    #[test]
    fn a_changed_uidvalidity_needs_a_full_scan() {
        let mut c = Case::healthy(400, 400);
        c.server = server(VALIDITY + 1, MAX_UID + 1);
        assert_eq!(
            c.decide(),
            AttachDecision::Refuse(ScanProblem::FullScanNeeded)
        );
        c.rescan = true;
        assert_eq!(
            c.decide(),
            AttachDecision::Refuse(ScanProblem::FullScanNeeded)
        );
        c.unscanned_live = 0;
        assert_eq!(
            c.decide(),
            AttachDecision::Refuse(ScanProblem::FullScanNeeded)
        );
    }

    #[test]
    fn a_uidnext_that_went_backwards_needs_a_full_scan() {
        for uid_next in [1, MAX_UID - 1, MAX_UID] {
            let mut c = Case::healthy(400, 400);
            c.server = server(VALIDITY, uid_next);
            assert_eq!(
                c.decide(),
                AttachDecision::Refuse(ScanProblem::FullScanNeeded),
                "UIDNEXT {uid_next}"
            );
        }
        // UIDNEXT just above the highest stored UID is the healthy state, and so is any larger one (new mail).
        for uid_next in [MAX_UID + 1, MAX_UID + 1_000] {
            let mut c = Case::healthy(400, 400);
            c.server = server(VALIDITY, uid_next);
            assert_eq!(
                c.decide(),
                AttachDecision::Run { rows: 400 },
                "UIDNEXT {uid_next}"
            );
        }
    }

    #[test]
    fn an_empty_scanned_mailbox_is_not_a_regression() {
        let mut c = Case::healthy(0, 0);
        c.stored.max_uid = 0;
        c.stored.uidnext = Some(1);
        c.server = server(VALIDITY, 1);
        assert_eq!(c.decide(), AttachDecision::UpToDate);
    }
}
