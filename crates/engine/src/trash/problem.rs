//! `TrashProblem`: the reasons a Trash move plan or run is refused or stops as failed (spec 07 sections 8.2 and
//! 9). Static text only: nothing from the server, the database or the user's selection (invariant I41).

/// A Trash move-specific refusal or failure. Marked `#[non_exhaustive]`: match with a wildcard arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TrashProblem {
    /// A run of this `Engine` is already active (`scanBusy`).
    #[error("a run is already active")]
    Busy,
    /// `<db>.lock` is held by another process (`busy`).
    #[error("the database is in use by another run")]
    LockHeld,
    /// The database holds demo data (`trashRefused`, `demoDatabase`).
    #[error("the database holds demo data")]
    DemoDatabase,
    /// No complete scan of All Mail exists (`trashRefused`, `noCompleteScan`).
    #[error("no complete scan exists yet")]
    NoCompleteScan,
    /// The `UIDVALIDITY` of the mailbox changed since the plan (`trashRefused`, `fullScanNeeded`).
    #[error("a full scan is needed")]
    FullScanNeeded,
    /// Nothing is left to move after the default protections (`trashRefused`, `planEmpty`).
    #[error("the selection holds nothing to move")]
    PlanEmpty,
    /// More messages than a batch may hold (`trashRefused`, `planTooLarge`).
    #[error("the selection is too large for one batch")]
    PlanTooLarge,
    /// The `Draft` is older than 24 hours (`trashRefused`, `planExpired`).
    #[error("the batch has expired")]
    PlanExpired,
    /// The stored items no longer match the recorded digest (`trashRefused`, `planChanged`).
    #[error("the batch changed since it was planned")]
    PlanChanged,
    /// The confirm code is not the batch's (`trashRefused`, `confirmMismatch`).
    #[error("the confirm code does not match the batch")]
    ConfirmMismatch,
    /// The batch does not exist or belongs to another account (`trashRefused`, `batchNotFound`).
    #[error("no such batch")]
    BatchNotFound,
    /// The batch is already done (`trashRefused`, `alreadyDone`).
    #[error("the batch is already done")]
    AlreadyDone,
    /// SPECIAL-USE `\All` is not listed (`trashRefused`, `allMailHidden`).
    #[error("the All Mail folder is hidden from IMAP")]
    AllMailHidden,
    /// SPECIAL-USE `\Trash` is not listed (`trashRefused`, `trashHidden`).
    #[error("the Trash folder is hidden from IMAP")]
    TrashHidden,
    /// The server does not advertise `MOVE` (`trashRefused`, `moveUnsupported`).
    #[error("the server does not support MOVE")]
    MoveUnsupported,
    /// The `UIDVALIDITY` at `EXAMINE` or `SELECT` differs from the plan's (`imapProtocol`).
    #[error("the mailbox identifier changed since the plan")]
    UidValidityChanged,
    /// A `X-GM-MSGID` differs from the plan's: the local database does not describe this mailbox (`imapProtocol`).
    #[error("the server's messages do not match the plan")]
    VerifyMismatch,
    /// A tagged `NO` or `BAD` to a `UID MOVE` (`imapProtocol`).
    #[error("the server refused the move")]
    MoveRefused,
    /// The record does not protect drafts, or does not protect starred mail and the caller may not apply that
    /// (`trashRefused`, `unprotectedPlan`, D10, S7-2).
    #[error("the batch does not protect starred mail or drafts")]
    UnprotectedPlan,
    /// The model does not match the rows selected from it (`internal`: a bug, never a user's data).
    #[error("the selection does not match the loaded data")]
    ModelMismatch,
}

impl TrashProblem {
    /// The stable wire code: `scanBusy`, `busy`, `trashRefused`, `imapProtocol` or `internal` (spec 07 section
    /// 9).
    pub fn code(&self) -> &'static str {
        match self {
            TrashProblem::Busy => "scanBusy",
            TrashProblem::LockHeld => "busy",
            TrashProblem::UidValidityChanged
            | TrashProblem::VerifyMismatch
            | TrashProblem::MoveRefused => "imapProtocol",
            TrashProblem::ModelMismatch => "internal",
            _ => "trashRefused",
        }
    }

    /// The `details.reason` of a `trashRefused` error; `None` for the other problems.
    pub fn refusal_reason(&self) -> Option<&'static str> {
        Some(match self {
            TrashProblem::DemoDatabase => "demoDatabase",
            TrashProblem::NoCompleteScan => "noCompleteScan",
            TrashProblem::FullScanNeeded => "fullScanNeeded",
            TrashProblem::PlanEmpty => "planEmpty",
            TrashProblem::PlanTooLarge => "planTooLarge",
            TrashProblem::PlanExpired => "planExpired",
            TrashProblem::PlanChanged => "planChanged",
            TrashProblem::ConfirmMismatch => "confirmMismatch",
            TrashProblem::BatchNotFound => "batchNotFound",
            TrashProblem::AlreadyDone => "alreadyDone",
            TrashProblem::AllMailHidden => "allMailHidden",
            TrashProblem::TrashHidden => "trashHidden",
            TrashProblem::MoveUnsupported => "moveUnsupported",
            TrashProblem::UnprotectedPlan => "unprotectedPlan",
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_reasons_follow_the_spec_table() {
        assert_eq!(TrashProblem::Busy.code(), "scanBusy");
        assert_eq!(TrashProblem::LockHeld.code(), "busy");
        for p in [
            TrashProblem::UidValidityChanged,
            TrashProblem::VerifyMismatch,
            TrashProblem::MoveRefused,
        ] {
            assert_eq!(p.code(), "imapProtocol");
            assert_eq!(p.refusal_reason(), None);
        }
        assert_eq!(TrashProblem::ModelMismatch.code(), "internal");
        let refusals = [
            (TrashProblem::DemoDatabase, "demoDatabase"),
            (TrashProblem::NoCompleteScan, "noCompleteScan"),
            (TrashProblem::FullScanNeeded, "fullScanNeeded"),
            (TrashProblem::PlanEmpty, "planEmpty"),
            (TrashProblem::PlanTooLarge, "planTooLarge"),
            (TrashProblem::PlanExpired, "planExpired"),
            (TrashProblem::PlanChanged, "planChanged"),
            (TrashProblem::ConfirmMismatch, "confirmMismatch"),
            (TrashProblem::BatchNotFound, "batchNotFound"),
            (TrashProblem::AlreadyDone, "alreadyDone"),
            (TrashProblem::AllMailHidden, "allMailHidden"),
            (TrashProblem::TrashHidden, "trashHidden"),
            (TrashProblem::MoveUnsupported, "moveUnsupported"),
            (TrashProblem::UnprotectedPlan, "unprotectedPlan"),
        ];
        for (problem, reason) in refusals {
            assert_eq!(problem.code(), "trashRefused");
            assert_eq!(problem.refusal_reason(), Some(reason));
        }
        assert_eq!(TrashProblem::Busy.refusal_reason(), None);
        assert_eq!(TrashProblem::LockHeld.refusal_reason(), None);
    }

    #[test]
    fn messages_are_static_text() {
        // No problem formats anything from outside: the text is a constant of the enum.
        assert_eq!(
            TrashProblem::PlanTooLarge.to_string(),
            "the selection is too large for one batch"
        );
    }
}
