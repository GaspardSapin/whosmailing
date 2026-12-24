//! The counters of a Trash move run (spec 07 section 8.3 and 9): atomics written by the run, read by `status()` of
//! the scan slot as `ScanStatus.trash`. Numbers, booleans and enums only (invariant I41).

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};

use whosmailing_bridge::{TrashOutcome, TrashRunStatus, TrashStage};

const RELAXED: Ordering = Ordering::Relaxed;

fn stage_to_u8(s: TrashStage) -> u8 {
    match s {
        TrashStage::Verifying => 0,
        TrashStage::Moving => 1,
        TrashStage::Observing => 2,
        TrashStage::AwaitingConfirmation => 3,
        // The bridge's enum may grow; an unknown stage reads as the last one.
        #[allow(unreachable_patterns)]
        _ => 2,
    }
}

fn stage_from_u8(n: u8) -> TrashStage {
    match n {
        0 => TrashStage::Verifying,
        1 => TrashStage::Moving,
        3 => TrashStage::AwaitingConfirmation,
        _ => TrashStage::Observing,
    }
}

/// The live counters of the run. Inactive (and absent from the status) until [`TrashCounters::begin`].
#[derive(Debug, Default)]
pub struct TrashCounters {
    active: AtomicBool,
    batch_id: AtomicI64,
    dry_run: AtomicBool,
    stage: AtomicU8,
    items_total: AtomicU32,
    verified: AtomicU32,
    gone: AtomicU32,
    protected: AtomicU32,
    moved: AtomicU32,
    failed: AtomicU32,
    moves_sent: AtomicU32,
    reconnects: AtomicU32,
    outcome: Mutex<Option<TrashOutcome>>,
}

impl TrashCounters {
    /// The run is a Trash move run of `batch_id` over `items_total` items, starting in the verification stage.
    pub fn begin(&self, batch_id: i64, dry_run: bool, items_total: u32) {
        self.batch_id.store(batch_id, RELAXED);
        self.dry_run.store(dry_run, RELAXED);
        self.items_total.store(items_total, RELAXED);
        self.stage
            .store(stage_to_u8(TrashStage::Verifying), RELAXED);
        self.active.store(true, RELAXED);
    }

    /// `true` once [`TrashCounters::begin`] ran.
    pub fn is_active(&self) -> bool {
        self.active.load(RELAXED)
    }

    /// Moves to `stage`.
    pub fn set_stage(&self, stage: TrashStage) {
        self.stage.store(stage_to_u8(stage), RELAXED);
    }

    /// Sets what the stored batch already holds (a resumed run) and the verification verdicts of this run.
    pub fn set_verdicts(&self, verified: u32, gone: u32, protected: u32) {
        self.verified.store(verified, RELAXED);
        self.gone.store(gone, RELAXED);
        self.protected.store(protected, RELAXED);
    }

    /// Adds `n` items observed moved.
    pub fn add_moved(&self, n: u32) {
        self.moved.fetch_add(n, RELAXED);
    }

    /// Sets the moved count (a resumed run starts from the stored one).
    pub fn set_moved(&self, n: u32) {
        self.moved.store(n, RELAXED);
    }

    /// Adds `n` items observed still present after their move.
    pub fn add_failed(&self, n: u32) {
        self.failed.fetch_add(n, RELAXED);
    }

    /// One `UID MOVE` was sent.
    pub fn move_sent(&self) {
        self.moves_sent.fetch_add(1, RELAXED);
    }

    /// One reconnection was made.
    pub fn reconnected(&self) {
        self.reconnects.fetch_add(1, RELAXED);
    }

    /// Moved items so far.
    pub fn moved(&self) -> u32 {
        self.moved.load(RELAXED)
    }

    /// Records how the run ended; the next status carries it.
    pub fn set_outcome(&self, outcome: TrashOutcome) {
        *self.outcome.lock().unwrap_or_else(PoisonError::into_inner) = Some(outcome);
    }

    /// The status block, `None` while the run is not a Trash move run.
    pub fn status(&self) -> Option<TrashRunStatus> {
        self.is_active().then(|| TrashRunStatus {
            batch_id: self.batch_id.load(RELAXED),
            dry_run: self.dry_run.load(RELAXED),
            stage: stage_from_u8(self.stage.load(RELAXED)),
            items_total: self.items_total.load(RELAXED),
            verified: self.verified.load(RELAXED),
            gone: self.gone.load(RELAXED),
            protected: self.protected.load(RELAXED),
            moved: self.moved.load(RELAXED),
            failed: self.failed.load(RELAXED),
            moves_sent: self.moves_sent.load(RELAXED),
            reconnects: self.reconnects.load(RELAXED),
            outcome: self
                .outcome
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inactive_counters_have_no_status() {
        assert!(TrashCounters::default().status().is_none());
    }

    #[test]
    fn a_begun_run_reports_its_counters_and_outcome() {
        let c = TrashCounters::default();
        c.begin(7, true, 10);
        c.set_verdicts(6, 3, 1);
        c.add_moved(2);
        c.add_failed(1);
        c.move_sent();
        c.reconnected();
        c.set_stage(TrashStage::Moving);
        let s = c.status().unwrap();
        assert_eq!((s.batch_id, s.dry_run, s.items_total), (7, true, 10));
        assert_eq!((s.verified, s.gone, s.protected), (6, 3, 1));
        assert_eq!(
            (s.moved, s.failed, s.moves_sent, s.reconnects),
            (2, 1, 1, 1)
        );
        assert_eq!(s.stage, TrashStage::Moving);
        assert!(s.outcome.is_none());
    }
}
