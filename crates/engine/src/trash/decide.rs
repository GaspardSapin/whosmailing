//! `decide_plan` and `decide_apply`: what the Trash move does, from stored state (spec 07 section 8.2).
//!
//! Pure: no I/O, no clock (the caller passes `now`). Every refusal happens before any connection exists
//! (invariant I37 and I42). The tables, row by row, in this order.
//!
//! `decide_plan`:
//!
//! 1. a run is active in this process: `Refuse(Busy)`;
//! 2. the database holds demo data: `Refuse(DemoDatabase)`;
//! 3. the account has no All Mail mailbox row, or `last_full_scan_at` is `NULL`: `Refuse(NoCompleteScan)`;
//! 4. nothing is left after the protections: `Refuse(PlanEmpty)`;
//! 5. more than `min(max_messages, MAX_BATCH_MESSAGES)` messages: `Refuse(PlanTooLarge)`;
//! 6. otherwise `Go`.
//!
//! `decide_apply`:
//!
//! 1. the batch is unknown or another account's: `Refuse(BatchNotFound)`;
//! 2. demo data: `Refuse(DemoDatabase)`;
//! 3. a run is active: `Refuse(Busy)`; `<db>.lock` held by another process: `Refuse(LockHeld)`;
//! 4. state `Done`: `Refuse(AlreadyDone)`;
//! 5. a `Draft` older than 24 hours: `Refuse(PlanExpired)`; a `v` 1 record (D22): `Refuse(PlanExpired)`;
//! 6. the stored `UIDVALIDITY` of the mailbox differs from the plan's: `Refuse(FullScanNeeded)`; no complete
//!    scan (no mailbox row or `last_full_scan_at` `NULL`): `Refuse(NoCompleteScan)`;
//! 7. the recomputed digest differs from the recorded one (or the recorded one is unreadable):
//!    `Refuse(PlanChanged)`;
//! 8. the record does not protect drafts, or does not protect starred mail and the caller did not allow that:
//!    `Refuse(UnprotectedPlan)`, **before** the dry-run branch, so a dry run of such a batch reports no code
//!    (S7-2);
//! 9. no code: `DryRun`; a code that is not the digest's: `Refuse(ConfirmMismatch)`;
//! 10. the code matches: `Move`, from a `Draft` or as a resume (`Confirmed`, `Running` without a lock, `Aborted`).

use whosmailing_store::{BatchState, MailboxState, confirm_code, draft_expired};

use super::MAX_BATCH_MESSAGES;
use super::problem::TrashProblem;

/// Everything `decide_plan` reads.
pub(crate) struct PlanDecideInput<'a> {
    /// A run (scan, sync, attachments or Trash move) is active in this process.
    pub run_active: bool,
    /// The database holds demo data (`demo_seed` meta key).
    pub demo: bool,
    /// The stored state of the account's All Mail mailbox; `None` when it has no row.
    pub all_mail: Option<&'a MailboxState>,
    /// Messages left after exclusions (`FrozenPlan::eligible`).
    pub eligible: u32,
    /// The caller's cap (`PlanOptions::max_messages`); never above [`MAX_BATCH_MESSAGES`].
    pub max_messages: u32,
}

/// What `decide_plan` returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlanDecision {
    /// Write the `Draft`.
    Go,
    /// Refuse; nothing is written.
    Refuse(TrashProblem),
}

/// Decides whether a selection becomes a `Draft`. Input: see [`PlanDecideInput`]. Output: the [`PlanDecision`] by
/// the table of the module documentation.
pub(crate) fn decide_plan(i: &PlanDecideInput<'_>) -> PlanDecision {
    if i.run_active {
        return PlanDecision::Refuse(TrashProblem::Busy);
    }
    if i.demo {
        return PlanDecision::Refuse(TrashProblem::DemoDatabase);
    }
    if !i.all_mail.is_some_and(|m| m.last_full_scan_at.is_some()) {
        return PlanDecision::Refuse(TrashProblem::NoCompleteScan);
    }
    if i.eligible == 0 {
        return PlanDecision::Refuse(TrashProblem::PlanEmpty);
    }
    if i.eligible > i.max_messages.min(MAX_BATCH_MESSAGES) {
        return PlanDecision::Refuse(TrashProblem::PlanTooLarge);
    }
    PlanDecision::Go
}

/// The facts of a stored batch `decide_apply` needs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BatchFacts {
    /// The account that owns the batch.
    pub account_id: u32,
    /// The batch state.
    pub state: BatchState,
    /// Unix seconds of the plan.
    pub created_at: i64,
    /// The `UIDVALIDITY` the plan recorded in `rule_json`.
    pub plan_uidvalidity: u32,
    /// The digest `rule_json` recorded; `None` when it is missing or not 64 lower-case hex characters.
    pub recorded_digest: Option<[u8; 32]>,
    /// The record is a `v` 1 record (D22): read for display only, never applied.
    pub legacy_record: bool,
    /// The record protects starred mail at verification.
    pub protect_starred: bool,
    /// The record protects drafts at verification.
    pub protect_drafts: bool,
}

/// Everything `decide_apply` reads.
pub(crate) struct ApplyDecideInput<'a> {
    /// The stored batch; `None` when no such batch exists.
    pub batch: Option<BatchFacts>,
    /// The account the caller asked about.
    pub account_id: u32,
    /// The database holds demo data.
    pub demo: bool,
    /// A run is active in this process.
    pub run_active: bool,
    /// `<db>.lock` is held by another process.
    pub lock_held: bool,
    /// The clock, in Unix seconds.
    pub now: i64,
    /// The stored state of the batch's mailbox; `None` when it has no row.
    pub mailbox: Option<&'a MailboxState>,
    /// The digest recomputed from the stored items (`Store::trash_move_digest`).
    pub recomputed_digest: [u8; 32],
    /// The confirm code the caller gave; `None` asks for a dry run.
    pub code: Option<&'a str>,
    /// The caller accepts a record that does not protect starred mail (the CLI's `--include-starred` batches).
    pub allow_unprotected_starred: bool,
}

/// Where a move starts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MoveFrom {
    /// A `Draft`: it becomes `Confirmed`, then `Running`.
    Draft,
    /// A `Confirmed`, `Running` (no lock) or `Aborted` batch: `trash_move_requeue` first, then verify again.
    Resume,
}

/// What `decide_apply` returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ApplyDecision {
    /// Verify only: the `Draft` stays a `Draft`, nothing is written, no write connection exists.
    DryRun,
    /// Verify, then move.
    Move {
        /// Where the batch starts.
        from: MoveFrom,
    },
    /// Refuse; nothing is written.
    Refuse(TrashProblem),
}

/// Decides what `apply` does with a stored batch. Input: see [`ApplyDecideInput`]. Output: the [`ApplyDecision`]
/// by the table of the module documentation.
pub(crate) fn decide_apply(i: &ApplyDecideInput<'_>) -> ApplyDecision {
    use ApplyDecision::Refuse;
    let Some(batch) = i.batch.filter(|b| b.account_id == i.account_id) else {
        return Refuse(TrashProblem::BatchNotFound);
    };
    if i.demo {
        return Refuse(TrashProblem::DemoDatabase);
    }
    if i.run_active {
        return Refuse(TrashProblem::Busy);
    }
    if i.lock_held {
        return Refuse(TrashProblem::LockHeld);
    }
    if batch.state == BatchState::Done {
        return Refuse(TrashProblem::AlreadyDone);
    }
    if batch.state == BatchState::Draft && draft_expired(batch.created_at, i.now) {
        return Refuse(TrashProblem::PlanExpired);
    }
    if batch.legacy_record {
        return Refuse(TrashProblem::PlanExpired);
    }
    if i.mailbox
        .is_some_and(|m| m.uidvalidity != batch.plan_uidvalidity)
    {
        return Refuse(TrashProblem::FullScanNeeded);
    }
    if !i.mailbox.is_some_and(|m| m.last_full_scan_at.is_some()) {
        return Refuse(TrashProblem::NoCompleteScan);
    }
    if batch.recorded_digest != Some(i.recomputed_digest) {
        return Refuse(TrashProblem::PlanChanged);
    }
    if !batch.protect_drafts || (!batch.protect_starred && !i.allow_unprotected_starred) {
        return Refuse(TrashProblem::UnprotectedPlan);
    }
    match i.code {
        None => ApplyDecision::DryRun,
        Some(code) if code != confirm_code(&i.recomputed_digest) => {
            Refuse(TrashProblem::ConfirmMismatch)
        }
        Some(_) => ApplyDecision::Move {
            from: match batch.state {
                BatchState::Draft => MoveFrom::Draft,
                _ => MoveFrom::Resume,
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 2_000_000;
    const VALIDITY: u32 = 42;
    const ACCOUNT: u32 = 1;

    fn mailbox() -> MailboxState {
        MailboxState {
            uidvalidity: VALIDITY,
            uidnext: Some(500),
            highest_modseq: Some(9),
            max_uid: 499,
            exists_count: Some(400),
            last_full_scan_at: Some(1_000),
            last_sync_at: None,
            special_use: Some("all".to_owned()),
        }
    }

    fn digest() -> [u8; 32] {
        [7; 32]
    }

    // ------------------------------------------------------------------------------------ decide_plan --

    struct PlanCase {
        run_active: bool,
        demo: bool,
        all_mail: Option<MailboxState>,
        eligible: u32,
        max_messages: u32,
    }

    impl PlanCase {
        fn healthy() -> PlanCase {
            PlanCase {
                run_active: false,
                demo: false,
                all_mail: Some(mailbox()),
                eligible: 1_234,
                max_messages: MAX_BATCH_MESSAGES,
            }
        }

        fn decide(&self) -> PlanDecision {
            decide_plan(&PlanDecideInput {
                run_active: self.run_active,
                demo: self.demo,
                all_mail: self.all_mail.as_ref(),
                eligible: self.eligible,
                max_messages: self.max_messages,
            })
        }
    }

    #[test]
    fn plan_goes_on_a_healthy_database() {
        assert_eq!(PlanCase::healthy().decide(), PlanDecision::Go);
    }

    #[test]
    fn plan_refusals_follow_the_table_in_order() {
        let mut c = PlanCase::healthy();
        c.run_active = true;
        c.demo = true;
        c.all_mail = None;
        c.eligible = 0;
        // Everything is wrong at once: the first row wins, then each row in turn once fixed.
        assert_eq!(c.decide(), PlanDecision::Refuse(TrashProblem::Busy));
        c.run_active = false;
        assert_eq!(c.decide(), PlanDecision::Refuse(TrashProblem::DemoDatabase));
        c.demo = false;
        assert_eq!(
            c.decide(),
            PlanDecision::Refuse(TrashProblem::NoCompleteScan)
        );
        c.all_mail = Some(MailboxState {
            last_full_scan_at: None,
            ..mailbox()
        });
        assert_eq!(
            c.decide(),
            PlanDecision::Refuse(TrashProblem::NoCompleteScan)
        );
        c.all_mail = Some(mailbox());
        assert_eq!(c.decide(), PlanDecision::Refuse(TrashProblem::PlanEmpty));
        c.eligible = MAX_BATCH_MESSAGES + 1;
        assert_eq!(c.decide(), PlanDecision::Refuse(TrashProblem::PlanTooLarge));
        c.eligible = MAX_BATCH_MESSAGES;
        assert_eq!(c.decide(), PlanDecision::Go);
    }

    #[test]
    fn plan_cap_is_the_smaller_of_the_option_and_the_constant() {
        let mut c = PlanCase::healthy();
        c.max_messages = 10;
        c.eligible = 10;
        assert_eq!(c.decide(), PlanDecision::Go);
        c.eligible = 11;
        assert_eq!(c.decide(), PlanDecision::Refuse(TrashProblem::PlanTooLarge));
        // An option above the constant never raises the cap.
        c.max_messages = u32::MAX;
        c.eligible = MAX_BATCH_MESSAGES + 1;
        assert_eq!(c.decide(), PlanDecision::Refuse(TrashProblem::PlanTooLarge));
        // A cap of zero refuses everything.
        c.max_messages = 0;
        c.eligible = 1;
        assert_eq!(c.decide(), PlanDecision::Refuse(TrashProblem::PlanTooLarge));
    }

    // ----------------------------------------------------------------------------------- decide_apply --

    struct ApplyCase {
        batch: Option<BatchFacts>,
        account_id: u32,
        demo: bool,
        run_active: bool,
        lock_held: bool,
        now: i64,
        mailbox: Option<MailboxState>,
        recomputed: [u8; 32],
        code: Option<String>,
        allow_unprotected_starred: bool,
    }

    impl ApplyCase {
        fn healthy(state: BatchState) -> ApplyCase {
            ApplyCase {
                batch: Some(BatchFacts {
                    account_id: ACCOUNT,
                    state,
                    created_at: NOW - 60,
                    plan_uidvalidity: VALIDITY,
                    recorded_digest: Some(digest()),
                    legacy_record: false,
                    protect_starred: true,
                    protect_drafts: true,
                }),
                account_id: ACCOUNT,
                demo: false,
                run_active: false,
                lock_held: false,
                now: NOW,
                mailbox: Some(mailbox()),
                recomputed: digest(),
                code: None,
                allow_unprotected_starred: false,
            }
        }

        fn with_code(mut self) -> ApplyCase {
            self.code = Some(confirm_code(&digest()));
            self
        }

        fn decide(&self) -> ApplyDecision {
            decide_apply(&ApplyDecideInput {
                batch: self.batch,
                account_id: self.account_id,
                demo: self.demo,
                run_active: self.run_active,
                lock_held: self.lock_held,
                now: self.now,
                mailbox: self.mailbox.as_ref(),
                recomputed_digest: self.recomputed,
                code: self.code.as_deref(),
                allow_unprotected_starred: self.allow_unprotected_starred,
            })
        }

        fn batch_mut(&mut self) -> &mut BatchFacts {
            self.batch.as_mut().unwrap()
        }
    }

    fn refuse(p: TrashProblem) -> ApplyDecision {
        ApplyDecision::Refuse(p)
    }

    #[test]
    fn apply_without_a_code_is_a_dry_run_in_every_open_state() {
        for state in [
            BatchState::Draft,
            BatchState::Confirmed,
            BatchState::Running,
            BatchState::Aborted,
        ] {
            assert_eq!(
                ApplyCase::healthy(state).decide(),
                ApplyDecision::DryRun,
                "{state:?}"
            );
        }
    }

    #[test]
    fn apply_with_the_code_moves_from_a_draft_or_resumes() {
        assert_eq!(
            ApplyCase::healthy(BatchState::Draft).with_code().decide(),
            ApplyDecision::Move {
                from: MoveFrom::Draft
            }
        );
        for state in [
            BatchState::Confirmed,
            BatchState::Running,
            BatchState::Aborted,
        ] {
            assert_eq!(
                ApplyCase::healthy(state).with_code().decide(),
                ApplyDecision::Move {
                    from: MoveFrom::Resume
                },
                "{state:?}"
            );
        }
    }

    #[test]
    fn apply_refuses_an_unknown_or_foreign_batch_first() {
        let mut c = ApplyCase::healthy(BatchState::Draft).with_code();
        c.demo = true;
        c.run_active = true;
        c.batch = None;
        assert_eq!(c.decide(), refuse(TrashProblem::BatchNotFound));
        let mut c = ApplyCase::healthy(BatchState::Draft).with_code();
        c.account_id = ACCOUNT + 1;
        assert_eq!(c.decide(), refuse(TrashProblem::BatchNotFound));
    }

    #[test]
    fn apply_refusals_follow_the_table_in_order() {
        // One case with every condition wrong; each step fixes the first refusal and the next one shows.
        let mut c = ApplyCase::healthy(BatchState::Done);
        c.demo = true;
        c.run_active = true;
        c.lock_held = true;
        c.mailbox = Some(MailboxState {
            uidvalidity: VALIDITY + 1,
            last_full_scan_at: None,
            ..mailbox()
        });
        c.recomputed = [9; 32];
        c.code = Some("000000000000".to_owned());
        assert_eq!(c.decide(), refuse(TrashProblem::DemoDatabase));
        c.demo = false;
        assert_eq!(c.decide(), refuse(TrashProblem::Busy));
        c.run_active = false;
        assert_eq!(c.decide(), refuse(TrashProblem::LockHeld));
        c.lock_held = false;
        assert_eq!(c.decide(), refuse(TrashProblem::AlreadyDone));
        c.batch_mut().state = BatchState::Draft;
        c.now = NOW + whosmailing_store::DRAFT_LIFETIME_SECS;
        assert_eq!(c.decide(), refuse(TrashProblem::PlanExpired));
        c.now = NOW;
        assert_eq!(c.decide(), refuse(TrashProblem::FullScanNeeded));
        c.mailbox = Some(MailboxState {
            last_full_scan_at: None,
            ..mailbox()
        });
        assert_eq!(c.decide(), refuse(TrashProblem::NoCompleteScan));
        c.mailbox = Some(mailbox());
        assert_eq!(c.decide(), refuse(TrashProblem::PlanChanged));
        c.recomputed = digest();
        assert_eq!(c.decide(), refuse(TrashProblem::ConfirmMismatch));
        c.code = Some(confirm_code(&digest()));
        assert_eq!(
            c.decide(),
            ApplyDecision::Move {
                from: MoveFrom::Draft
            }
        );
    }

    #[test]
    fn a_draft_expires_after_exactly_24_hours_and_other_states_do_not() {
        let mut c = ApplyCase::healthy(BatchState::Draft);
        c.batch_mut().created_at = NOW - whosmailing_store::DRAFT_LIFETIME_SECS;
        assert_eq!(c.decide(), ApplyDecision::DryRun, "exactly 24 h is usable");
        c.batch_mut().created_at -= 1;
        assert_eq!(c.decide(), refuse(TrashProblem::PlanExpired));
        for state in [
            BatchState::Confirmed,
            BatchState::Running,
            BatchState::Aborted,
        ] {
            let mut c = ApplyCase::healthy(state).with_code();
            c.batch_mut().created_at = 0;
            assert_eq!(
                c.decide(),
                ApplyDecision::Move {
                    from: MoveFrom::Resume
                },
                "{state:?} does not expire"
            );
        }
    }

    #[test]
    fn a_missing_mailbox_row_is_no_complete_scan() {
        let mut c = ApplyCase::healthy(BatchState::Draft).with_code();
        c.mailbox = None;
        assert_eq!(c.decide(), refuse(TrashProblem::NoCompleteScan));
    }

    #[test]
    fn an_unreadable_recorded_digest_is_plan_changed() {
        let mut c = ApplyCase::healthy(BatchState::Draft).with_code();
        c.batch_mut().recorded_digest = None;
        assert_eq!(c.decide(), refuse(TrashProblem::PlanChanged));
        let mut c = ApplyCase::healthy(BatchState::Draft);
        c.batch_mut().recorded_digest = Some([8; 32]);
        assert_eq!(
            c.decide(),
            refuse(TrashProblem::PlanChanged),
            "even a dry run needs a matching digest"
        );
    }

    #[test]
    fn a_wrong_or_malformed_code_is_a_mismatch_never_a_move() {
        let right = confirm_code(&digest());
        let wrong = format!(
            "{}{}",
            &right[..11],
            if right.ends_with('0') { '1' } else { '0' }
        );
        for bad in [
            wrong.as_str(),
            "",
            "XYZ",
            &right.to_uppercase(),
            &right[..11],
            &format!("{right}0"),
            &format!(" {right}"),
        ] {
            let mut c = ApplyCase::healthy(BatchState::Draft);
            c.code = Some(bad.to_owned());
            let expected = if bad == right {
                ApplyDecision::Move {
                    from: MoveFrom::Draft,
                }
            } else {
                refuse(TrashProblem::ConfirmMismatch)
            };
            assert_eq!(c.decide(), expected, "{bad:?}");
        }
    }

    #[test]
    fn apply_decisions_never_depend_on_the_code_for_refusals_before_it() {
        // A wrong code does not hide a Done batch.
        let mut c = ApplyCase::healthy(BatchState::Done);
        c.code = Some("not a code".to_owned());
        assert_eq!(c.decide(), refuse(TrashProblem::AlreadyDone));
    }

    #[test]
    fn a_v1_record_is_plan_expired_but_a_done_v1_batch_is_already_done() {
        let mut c = ApplyCase::healthy(BatchState::Draft).with_code();
        c.batch_mut().legacy_record = true;
        assert_eq!(c.decide(), refuse(TrashProblem::PlanExpired));
        c.code = None;
        assert_eq!(
            c.decide(),
            refuse(TrashProblem::PlanExpired),
            "a dry run too"
        );
        let mut c = ApplyCase::healthy(BatchState::Done);
        c.batch_mut().legacy_record = true;
        assert_eq!(c.decide(), refuse(TrashProblem::AlreadyDone));
        // The legacy refusal comes before the digest, which a v1 record can never match.
        let mut c = ApplyCase::healthy(BatchState::Aborted).with_code();
        c.batch_mut().legacy_record = true;
        c.recomputed = [1; 32];
        assert_eq!(c.decide(), refuse(TrashProblem::PlanExpired));
    }

    #[test]
    fn an_unprotected_plan_is_refused_even_for_a_dry_run() {
        for code in [false, true] {
            let mut c = ApplyCase::healthy(BatchState::Draft);
            if code {
                c = c.with_code();
            }
            c.batch_mut().protect_starred = false;
            assert_eq!(
                c.decide(),
                refuse(TrashProblem::UnprotectedPlan),
                "starred, code {code}"
            );
            c.allow_unprotected_starred = true;
            assert_ne!(
                c.decide(),
                refuse(TrashProblem::UnprotectedPlan),
                "the CLI may, code {code}"
            );
            // Drafts are protected whatever the caller allows.
            c.batch_mut().protect_drafts = false;
            assert_eq!(
                c.decide(),
                refuse(TrashProblem::UnprotectedPlan),
                "drafts, code {code}"
            );
        }
    }

    #[test]
    fn the_digest_is_checked_before_the_protections() {
        let mut c = ApplyCase::healthy(BatchState::Draft).with_code();
        c.batch_mut().protect_starred = false;
        c.recomputed = [3; 32];
        assert_eq!(c.decide(), refuse(TrashProblem::PlanChanged));
    }
}
