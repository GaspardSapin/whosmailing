//! `whosmailing sync` (spec `docs/specs/05-sync.md` section 10): bring a completely scanned database back in line with
//! Gmail, read-only.
//!
//! The same engine entry point and the same run loop as `scan` (`cmd/scan.rs`), with mode `SyncOnly`: a database
//! with no complete scan, or one whose `UIDVALIDITY` changed, is refused with exit 8 (`scanRefused`, reason
//! `noCompleteScan` or `fullScanNeeded`) instead of ever starting a full download. Output, progress, Ctrl-C and exit
//! codes are those of `scan`, with `report.status.kind == "sync"`.

use crate::args::SyncArgs;
use crate::cmd::scan::{RunSpec, execute};
use crate::error::CliError;

/// Runs `sync`.
///
/// # Errors
/// Any [`CliError`]; [`CliError::ScanIncomplete`] (exit 9) when the sync stopped or could not read every change.
pub fn run(a: &SyncArgs, json: bool) -> Result<(), CliError> {
    execute(&RunSpec::of_sync(a), json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser as _;
    use whosmailing_engine::RunMode;

    #[test]
    fn sync_runs_in_sync_only_mode_without_restart() {
        let cli = crate::args::Cli::try_parse_from([
            "whosmailing",
            "sync",
            "--db",
            "dir with space/x.db",
            "--verify",
            "--connections",
            "2",
        ])
        .unwrap();
        let crate::args::Command::Sync(a) = cli.command else {
            panic!("not a sync command");
        };
        let spec = RunSpec::of_sync(&a);
        assert_eq!(spec.mode, RunMode::SyncOnly);
        assert!(spec.verify && !spec.restart);
        assert_eq!(spec.connections, 2);
    }

    #[test]
    fn scan_runs_in_auto_mode() {
        let cli =
            crate::args::Cli::try_parse_from(["whosmailing", "scan", "--db", "x.db"]).unwrap();
        let crate::args::Command::Scan(a) = cli.command else {
            panic!("not a scan command");
        };
        assert_eq!(RunSpec::of_scan(&a).mode, RunMode::Auto);
    }
}
