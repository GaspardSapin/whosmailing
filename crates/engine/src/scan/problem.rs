//! `ScanProblem`: the reasons a scan refuses to start or stops as failed (spec 04 section 6.1).
//! Static text only: nothing from the server (invariant I12).

/// A scan-specific failure. Marked `#[non_exhaustive]`: match with a wildcard arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ScanProblem {
    /// A scan of this `Engine` is already running (`scanBusy`).
    #[error("a scan is already running")]
    Busy,
    /// SPECIAL-USE `\All` is not listed: Gmail hides All Mail from IMAP (`scanRefused`, `allMailHidden`).
    #[error("the All Mail folder is hidden from IMAP")]
    AllMailHidden,
    /// SPECIAL-USE `\Sent` is not listed (`scanRefused`, `sentHidden`).
    #[error("the Sent folder is hidden from IMAP")]
    SentHidden,
    /// The database holds demo data (`demo_seed` meta key): `scanRefused`, `demoDatabase`.
    #[error("the database holds demo data")]
    DemoDatabase,
    /// `EXISTS` above 10,000,000 or a plan of more than 200,000 chunks (`scanRefused`, `mailboxTooLarge`).
    #[error("the mailbox is too large")]
    MailboxTooLarge,
    /// A worker's `EXAMINE` disagrees with the plan on `UIDVALIDITY` (`imapProtocol`).
    #[error("the mailbox identifier changed during the scan")]
    UidValidityChanged,
    /// More rows than `EXISTS + 1,000`, or the model heap above 1.5 GiB (`imapProtocol`).
    #[error("the server sent more messages than it announced")]
    LimitExceeded,
    /// The sync's totals check failed: what Gmail listed disagrees with `EXISTS` by more than
    /// `max(100, EXISTS / 50)`, so no deletion was applied (`imapProtocol`, spec 05 D10 and I18).
    #[error("the server's message list disagrees with its message count")]
    SyncInconsistent,
    /// `whosmailing sync` on a database with no complete scan (`scanRefused`, `noCompleteScan`, spec 05 section 7.1).
    #[error("no complete scan exists yet")]
    NoCompleteScan,
    /// `whosmailing sync` found the `UIDVALIDITY` changed or `UIDNEXT` behind the stored scan: only a full scan
    /// can follow (`scanRefused`, `fullScanNeeded`, spec 05 section 7.1).
    #[error("a full scan is needed")]
    FullScanNeeded,
}

impl ScanProblem {
    /// The stable wire code: `scanBusy`, `scanRefused` or `imapProtocol` (spec 04 section 8.2).
    pub fn code(&self) -> &'static str {
        match self {
            ScanProblem::Busy => "scanBusy",
            ScanProblem::AllMailHidden
            | ScanProblem::SentHidden
            | ScanProblem::DemoDatabase
            | ScanProblem::MailboxTooLarge
            | ScanProblem::NoCompleteScan
            | ScanProblem::FullScanNeeded => "scanRefused",
            ScanProblem::UidValidityChanged
            | ScanProblem::LimitExceeded
            | ScanProblem::SyncInconsistent => "imapProtocol",
        }
    }

    /// The `details.reason` of a `scanRefused` error (`allMailHidden`, `sentHidden`, `demoDatabase`,
    /// `mailboxTooLarge`, `noCompleteScan`, `fullScanNeeded`); `None for the other problems.
    pub fn refusal_reason(&self) -> Option<&'static str> {
        match self {
            ScanProblem::AllMailHidden => Some("allMailHidden"),
            ScanProblem::SentHidden => Some("sentHidden"),
            ScanProblem::DemoDatabase => Some("demoDatabase"),
            ScanProblem::MailboxTooLarge => Some("mailboxTooLarge"),
            ScanProblem::NoCompleteScan => Some("noCompleteScan"),
            ScanProblem::FullScanNeeded => Some("fullScanNeeded"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_reasons_follow_the_spec_table() {
        assert_eq!(ScanProblem::Busy.code(), "scanBusy");
        assert_eq!(ScanProblem::UidValidityChanged.code(), "imapProtocol");
        assert_eq!(ScanProblem::LimitExceeded.code(), "imapProtocol");
        assert_eq!(ScanProblem::SyncInconsistent.code(), "imapProtocol");
        assert_eq!(ScanProblem::SyncInconsistent.refusal_reason(), None);
        let refusals = [
            (ScanProblem::AllMailHidden, "allMailHidden"),
            (ScanProblem::SentHidden, "sentHidden"),
            (ScanProblem::DemoDatabase, "demoDatabase"),
            (ScanProblem::MailboxTooLarge, "mailboxTooLarge"),
            (ScanProblem::NoCompleteScan, "noCompleteScan"),
            (ScanProblem::FullScanNeeded, "fullScanNeeded"),
        ];
        for (problem, reason) in refusals {
            assert_eq!(problem.code(), "scanRefused");
            assert_eq!(problem.refusal_reason(), Some(reason));
        }
        assert_eq!(ScanProblem::Busy.refusal_reason(), None);
    }
}
