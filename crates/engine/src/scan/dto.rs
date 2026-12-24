//! The scan DTOs are the wire types of `whosmailing-bridge` (spec `docs/specs/04-scan.md` section 8.1), so that
//! `whosmailing scan --json` prints exactly what the UI receives. Re-exported here so the rest of the engine
//! names them through one path.

pub use whosmailing_bridge::{ScanPhase, ScanReport, ScanStatus, ScanStopReason, ScanSummary};
