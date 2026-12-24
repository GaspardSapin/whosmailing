//! The blocking part of the start sequence of an attachments pass (spec 06 sections 3 and 8.2): the mailbox, the
//! model (reused or loaded), the decision, the `--rescan` reset, the worklist and its shuffled windows.
//!
//! A refusal writes nothing but the bytes of the control connection (invariant I15), and the decision is taken
//! before any reset, so a refused `--rescan` clears nothing.

use std::sync::Arc;

use whosmailing_store::Store;

use super::AttachWork;
use super::decide::{AttachDecideInput, AttachDecision, decide_attachments};
use super::plan::{GAP_SPLIT_UIDS, live_counts, plan_windows, unscanned_uids};
use crate::error::EngineError;
use crate::live_model::{Fingerprint, LiveModelCache};
use crate::scan::{
    Chunk, ModelSource, PlanError, PlanInput, Prepared, RunPlan, ScanProblem, find_mailbox, shuffle,
};

/// The worklist of a pass, handed from the start sequence to the workers.
pub(crate) struct AttachPrep {
    /// The unscanned UIDs, shared by the workers (the windows are ranges over it).
    pub work: Arc<AttachWork>,
    /// Rows the pass will ask Gmail about (exact: progress is exact, spec 06 D16).
    pub rows: u64,
    /// The run started from a reset of the attachment data.
    pub rescan: bool,
}

fn out_of_memory() -> EngineError {
    EngineError::Store(whosmailing_store::StoreError::Io(std::io::Error::from(
        std::io::ErrorKind::OutOfMemory,
    )))
}

/// Decides, resets when asked, and plans the pass.
///
/// Inputs: the model cache, the open store (consumed, returned inside [`Prepared`]) and the planning input of
/// the start sequence (the control `EXAMINE`, `--rescan`, window sizes, shuffle seed, the day and the control
/// connection's bytes, which are credited whatever the outcome).
///
/// Errors: `Scan(NoCompleteScan | FullScanNeeded)` (nothing written but the control bytes),
/// `Scan(MailboxTooLarge)`, `Store(..)` (`Io(OutOfMemory)` when the worklist cannot be allocated).
pub(crate) fn prepare(
    cache: &LiveModelCache,
    mut store: Store,
    input: &PlanInput,
) -> Result<Prepared, EngineError> {
    let PlanInput {
        account,
        status,
        rescan,
        attach_window_rows,
        attach_window_uids,
        seed,
        day,
        control_bytes,
        ..
    } = *input;
    let credit = |store: &mut Store| -> Result<(), EngineError> {
        if control_bytes > 0 {
            store.add_imap_bytes(account, day, control_bytes)?;
        }
        Ok(())
    };
    // A pass never creates the mailbox: without a scan there is nothing to ask about.
    let Some(mailbox) = find_mailbox(&store, account)? else {
        credit(&mut store)?;
        return Err(ScanProblem::NoCompleteScan.into());
    };
    let state = store.mailbox_state(mailbox)?;
    // The refusals that need no row count come first, so that a refused start does not load the model.
    let early = decide_attachments(&AttachDecideInput {
        demo: false,
        stored: &state,
        server: &status,
        rescan,
        live_rows: 1,
        unscanned_live: 1,
    });
    if let AttachDecision::Refuse(problem) = early {
        credit(&mut store)?;
        return Err(problem.into());
    }

    let mut model = match cache
        .is_cached()
        .then(|| Fingerprint::read(&store))
        .transpose()?
        .and_then(|fingerprint| cache.reuse(&fingerprint))
    {
        Some(shared) => ModelSource::Reused(shared),
        None => ModelSource::Loaded(Box::new(store.load_model()?)),
    };
    let counts = model.read(|m| live_counts(m, mailbox))?;
    let decision = decide_attachments(&AttachDecideInput {
        demo: false,
        stored: &state,
        server: &status,
        rescan,
        live_rows: counts.live_rows,
        unscanned_live: counts.unscanned_live,
    });
    let up_to_date = match decision {
        AttachDecision::Refuse(problem) => {
            credit(&mut store)?;
            return Err(problem.into());
        }
        AttachDecision::UpToDate => true,
        AttachDecision::Run { .. } => false,
    };

    let mut uids: Vec<u32> = Vec::new();
    let mut chunks: Vec<Chunk> = Vec::new();
    if !up_to_date {
        if rescan {
            // The database first, then the model (spec 06 D15): a kill in between leaves the model of a dead
            // process behind, and the rerun resumes from the flags.
            store.reset_attachments(mailbox)?;
            let others = model.read(|m| m.columns().src().iter().any(|&src| src != mailbox))?;
            if others {
                // `Model::reset_attachments` clears every mailbox's rows: with a second account in the database
                // the model would drift from the store, so it is read again instead.
                cache.clear();
                model = ModelSource::Loaded(Box::new(store.load_model()?));
            } else {
                model.write(|m| m.reset_attachments())?;
            }
        }
        model
            .read(|m| unscanned_uids(m, mailbox, &mut uids))?
            .map_err(|_| out_of_memory())?;
        let windows = plan_windows(
            &uids,
            attach_window_rows,
            attach_window_uids,
            GAP_SPLIT_UIDS,
        )
        .map_err(|e| match e {
            PlanError::TooMany | PlanError::BadBounds => ScanProblem::MailboxTooLarge,
        })?;
        let mut pairs: Vec<(u32, u32)> = Vec::new();
        pairs
            .try_reserve_exact(windows.len())
            .map_err(|_| out_of_memory())?;
        pairs.extend(windows.iter().map(|w| (w.range.lo(), w.range.hi())));
        shuffle(&mut pairs, seed);
        chunks = pairs.into_iter().map(|(lo, hi)| Chunk { lo, hi }).collect();
    }
    let rows = uids.len() as u64;
    let bytes_today = store.imap_bytes(account, day)?;
    // The control connection's bytes are part of today's counter from here on (invariant I15).
    credit(&mut store)?;
    Ok(Prepared {
        store,
        model,
        mailbox,
        state,
        plan: if up_to_date {
            RunPlan::AttachUpToDate
        } else {
            RunPlan::Attachments
        },
        chunks_total: u32::try_from(chunks.len()).unwrap_or(u32::MAX),
        chunks,
        chunks_done: 0,
        rows_done: 0,
        bytes_today,
        resumed: false,
        restarted: false,
        local_rows: counts.live_rows,
        attach: Some(AttachPrep {
            work: Arc::new(AttachWork::new(uids)),
            rows,
            rescan,
        }),
    })
}
