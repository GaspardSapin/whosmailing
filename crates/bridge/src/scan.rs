//! Scan wire types of step 4 (spec 04-scan.md section 8.1): the progress of a scan, its summary and its report.
//!
//! Plain serde data, camelCase JSON, `Option` always serialized (as `null`), **integers only, no float**. No
//! field holds a token, an authorization URL, a client secret, a path, a mailbox name or a text from the server
//! (invariants I9, I12, I16): the engine builds these types from numbers and enums, and the shell and the CLI
//! print them as they are. Values stay below 2^53, so a `u64` is a JSON number and a TypeScript `number`.

use serde::{Deserialize, Serialize};

use crate::error::BackendError;
use crate::trash::{TrashOutcome, TrashRunStatus};

/// The phase of a scan.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum ScanPhase {
    /// No scan in this process.
    #[default]
    Idle,
    /// Control connection, `LIST`, `EXAMINE`.
    Connecting,
    /// Plan and model load.
    Planning,
    /// Workers are fetching.
    Scanning,
    /// Final state write.
    Finishing,
    /// Finished.
    Done,
    /// Stopped cleanly (cancel, daily budget, throttle): the progress is saved.
    Stopped,
    /// Failed (see `ScanStatus::error`).
    Failed,
}

/// Why a scan stopped cleanly. A stop is a state of the scan, not an error.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum ScanStopReason {
    /// The user cancelled.
    Cancelled,
    /// 90 % of the daily download budget was reached.
    DailyBudget,
    /// Eight throttles in a row.
    Throttled,
}

/// Which kind of run a status describes (spec `docs/specs/05-sync.md` D16, section 9).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum ScanKind {
    /// A full scan of All Mail (step 4), also the default of an idle status.
    #[default]
    Scan,
    /// An incremental sync (step 5): new mail, flag and label changes, deletions.
    Sync,
    /// The opt-in attachments pass (step 6): reads the structure of messages, never their content.
    Attachments,
    /// The Trash move (step 7): verifies a frozen batch and moves it to Gmail's Trash. Never started by `scan_start`.
    Trash,
}

/// Which run `scan_start` asks for (spec `docs/specs/06-attachments.md` section 10). A closed enum: the webview
/// cannot invent a mode, a rescan flag, a window size or a limit.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum ScanRunRequest {
    /// A scan, or a sync when the database holds a complete scan (the default).
    #[default]
    Auto,
    /// The attachments pass over a complete scan.
    Attachments,
}

/// The stage of a sync run.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum SyncStage {
    /// The tail of new UIDs is fetched.
    #[default]
    NewMessages,
    /// Read states and labels are updated (`CHANGEDSINCE`).
    Changes,
    /// Messages Gmail no longer lists are found and removed locally.
    Deletions,
}

/// The counters of a sync run: numbers and booleans only (invariant I23).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct SyncStatus {
    /// Current stage.
    pub stage: SyncStage,
    /// Rows appended by the tail.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub new_messages: u64,
    /// Rows whose read state or labels changed.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub updated: u64,
    /// Rows deleted because Gmail no longer lists them.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub removed: u64,
    /// Rows added back (listed by Gmail, absent locally).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub recovered: u64,
    /// Responses, windows or labels given up (makes `complete` false).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub changes_skipped: u64,
    /// Nothing had changed.
    pub up_to_date: bool,
    /// The sync base was unusable: every flag was read again.
    pub modseq_reset: bool,
    /// Every stage ended well and the base advanced (false while running).
    pub complete: bool,
}

/// The counters of an attachments pass: numbers and booleans only (invariants I9, I12, I23, I28): no file name,
/// media type, path or server text.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct AttachmentsStatus {
    /// Live rows without attachment data at the start (after a `--rescan` reset: all rows).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub rows_total: u64,
    /// Rows answered this run (readable or not).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub rows_done: u64,
    /// Rows in which at least one attachment was found this run.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub with_attachments: u64,
    /// Attachment parts found this run.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub parts: u64,
    /// Rows whose structure could not be read: recorded as scanned, with no attachment.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub unreadable: u64,
    /// Of those, rows whose structure exceeded the framer caps even alone (also counted in `unreadable`).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub oversized: u64,
    /// Windows bisected after a too-large response (informational).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub windows_split: u64,
    /// Rows Gmail did not answer: left unscanned (deleted meanwhile).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub absent: u64,
    /// Windows given up: makes `complete` false.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub windows_failed: u64,
    /// Nothing was left to do.
    pub up_to_date: bool,
    /// Every window ended well (false while running).
    pub complete: bool,
    /// The run started from a reset of the attachment data (`--rescan`).
    pub rescan: bool,
}

/// The request of `scan_start`: the account id and a closed run kind, never a path, a mailbox name or an option the
/// webview could abuse.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct ScanRequest {
    /// `accounts.id` of the account to scan.
    pub account_id: u32,
    /// Which run to start (default `auto`; an unknown value is a deserialization error).
    #[serde(default)]
    pub run: ScanRunRequest,
}

/// A snapshot of the progress of a scan: numbers and enums only (invariant I12).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct ScanStatus {
    /// Current phase.
    pub phase: ScanPhase,
    /// What this run is: a full scan or a sync (default `scan`).
    pub kind: ScanKind,
    /// `accounts.id` of the scanned account; `null` in phase `idle`.
    pub account_id: Option<u32>,
    /// Seconds since the start.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub elapsed_secs: u64,
    /// `EXISTS` at `EXAMINE`, an estimate; `null` before the `EXAMINE`.
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub messages_total: Option<u64>,
    /// Rows committed, resumed rows included.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub messages_done: u64,
    /// `0..=100`, an estimate.
    pub percent: u8,
    /// Chunks planned.
    pub chunks_total: u32,
    /// Chunks committed.
    pub chunks_done: u32,
    /// Chunks that failed (retried on the next run).
    pub chunks_failed: u32,
    /// Bytes downloaded by this run.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub bytes_downloaded: u64,
    /// Bytes downloaded today (UTC), all runs.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub bytes_today: u64,
    /// The configured daily limit in bytes.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub daily_limit_bytes: u64,
    /// Sliding-window mean, messages per second.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub messages_per_sec: u64,
    /// Seconds left; `null` when the rate is 0.
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub eta_secs: Option<u64>,
    /// Connections fetching now.
    pub connections_active: u8,
    /// Connections allowed now.
    pub connections_target: u8,
    /// Seconds left of a backoff; `null` when not throttled.
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub throttled_for_secs: Option<u64>,
    /// The run continued a stored scan.
    pub resumed: bool,
    /// The stored scan was discarded (`UIDVALIDITY` changed, or `--restart`).
    pub restarted: bool,
    /// Messages skipped as unreadable.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub skipped_messages: u64,
    /// Labels dropped (invalid or over the cap).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub dropped_labels: u64,
    /// Set when the phase is `stopped`.
    pub stop_reason: Option<ScanStopReason>,
    /// Set when the phase is `failed`.
    pub error: Option<BackendError>,
    /// Moves at every writer commit (chunk, updates, removals, recovery, compaction): the UI refreshes on it.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub revision: u64,
    /// The sync counters; non-null iff `kind` is `sync`.
    pub sync: Option<SyncStatus>,
    /// The attachments counters; non-null iff `kind` is `attachments`.
    pub attachments: Option<AttachmentsStatus>,
    /// The Trash move counters; non-null iff `kind` is `trash`.
    pub trash: Option<TrashRunStatus>,
}

/// What the database says about the scan of an account (local, no network).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct ScanSummary {
    /// Messages persisted.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub messages: u64,
    /// A full scan finished with no pending or failed chunk.
    pub complete: bool,
    /// Unix seconds of the last complete scan; `null` when none.
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub last_scan_at: Option<i64>,
    /// Unix seconds of the last sync that ended well; `null` when none.
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub last_sync_at: Option<i64>,
    /// Unix seconds of the last attachments pass that left no unscanned live row; `null` when none.
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub attachments_done_at: Option<i64>,
    /// Chunks still pending.
    pub chunks_pending: u32,
    /// Chunks in state failed.
    pub chunks_failed: u32,
    /// The result of a Trash move run (a dry run's report or a move's summary); `null` for every other run.
    pub trash: Option<TrashOutcome>,
}

/// The end of a scan: its last status and what the database holds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct ScanReport {
    /// The final status (phase `done` or `stopped`).
    pub status: ScanStatus,
    /// The summary of the account's scan.
    pub summary: ScanSummary,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status() -> ScanStatus {
        ScanStatus {
            phase: ScanPhase::Done,
            account_id: Some(1),
            elapsed_secs: 58,
            messages_total: Some(12_000),
            messages_done: 12_000,
            percent: 100,
            chunks_total: 4,
            chunks_done: 4,
            bytes_downloaded: 9_210_044,
            bytes_today: 9_210_044,
            daily_limit_bytes: 2_500_000_000,
            connections_target: 6,
            ..ScanStatus::default()
        }
    }

    #[test]
    fn report_serializes_like_the_spec_example() {
        let report = ScanReport {
            status: status(),
            summary: ScanSummary {
                messages: 12_000,
                complete: true,
                last_scan_at: Some(1_796_461_800),
                last_sync_at: None,
                attachments_done_at: None,
                chunks_pending: 0,
                chunks_failed: 0,
                trash: None,
            },
        };
        assert_eq!(
            serde_json::to_string(&report).unwrap(),
            concat!(
                r#"{"status":{"phase":"done","kind":"scan","accountId":1,"elapsedSecs":58,"messagesTotal":12000,"#,
                r#""messagesDone":12000,"percent":100,"chunksTotal":4,"chunksDone":4,"chunksFailed":0,"#,
                r#""bytesDownloaded":9210044,"bytesToday":9210044,"dailyLimitBytes":2500000000,"#,
                r#""messagesPerSec":0,"etaSecs":null,"connectionsActive":0,"connectionsTarget":6,"#,
                r#""throttledForSecs":null,"resumed":false,"restarted":false,"skippedMessages":0,"#,
                r#""droppedLabels":0,"stopReason":null,"error":null,"revision":0,"sync":null,"attachments":null,"trash":null},"#,
                r#""summary":{"messages":12000,"complete":true,"lastScanAt":1796461800,"lastSyncAt":null,"attachmentsDoneAt":null,"#,
                r#""chunksPending":0,"chunksFailed":0,"trash":null}}"#
            )
        );
    }

    #[test]
    fn default_status_is_idle_and_empty() {
        let s = ScanStatus::default();
        assert_eq!(s.phase, ScanPhase::Idle);
        assert_eq!(s.account_id, None);
        assert_eq!(s.messages_total, None);
        assert_eq!(s.error, None);
    }

    #[test]
    fn every_phase_and_stop_reason_uses_its_camel_case_name() {
        let phases = [
            (ScanPhase::Idle, "idle"),
            (ScanPhase::Connecting, "connecting"),
            (ScanPhase::Planning, "planning"),
            (ScanPhase::Scanning, "scanning"),
            (ScanPhase::Finishing, "finishing"),
            (ScanPhase::Done, "done"),
            (ScanPhase::Stopped, "stopped"),
            (ScanPhase::Failed, "failed"),
        ];
        for (phase, name) in phases {
            assert_eq!(
                serde_json::to_string(&phase).unwrap(),
                format!("\"{name}\"")
            );
        }
        let reasons = [
            (ScanStopReason::Cancelled, "cancelled"),
            (ScanStopReason::DailyBudget, "dailyBudget"),
            (ScanStopReason::Throttled, "throttled"),
        ];
        for (reason, name) in reasons {
            assert_eq!(
                serde_json::to_string(&reason).unwrap(),
                format!("\"{name}\"")
            );
        }
    }

    #[test]
    fn a_sync_status_serializes_like_the_spec_example() {
        let mut s = status();
        s.kind = ScanKind::Sync;
        s.revision = 4;
        s.sync = Some(SyncStatus {
            stage: SyncStage::Deletions,
            new_messages: 1,
            updated: 3,
            removed: 1,
            complete: true,
            ..SyncStatus::default()
        });
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains(r#""kind":"sync""#), "{json}");
        assert!(
            json.ends_with(concat!(
                r#""error":null,"revision":4,"sync":{"stage":"deletions","newMessages":1,"updated":3,"#,
                r#""removed":1,"recovered":0,"changesSkipped":0,"upToDate":false,"modseqReset":false,"#,
                r#""complete":true},"attachments":null,"trash":null}"#
            )),
            "{json}"
        );
        let back: ScanStatus = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn kind_and_stage_use_their_camel_case_names_and_default_to_scan() {
        assert_eq!(ScanStatus::default().kind, ScanKind::Scan);
        assert_eq!(ScanStatus::default().sync, None);
        assert_eq!(ScanStatus::default().revision, 0);
        assert_eq!(ScanSummary::default().last_sync_at, None);
        for (kind, name) in [
            (ScanKind::Scan, "scan"),
            (ScanKind::Sync, "sync"),
            (ScanKind::Attachments, "attachments"),
        ] {
            assert_eq!(serde_json::to_string(&kind).unwrap(), format!("\"{name}\""));
        }
        for (stage, name) in [
            (SyncStage::NewMessages, "newMessages"),
            (SyncStage::Changes, "changes"),
            (SyncStage::Deletions, "deletions"),
        ] {
            assert_eq!(
                serde_json::to_string(&stage).unwrap(),
                format!("\"{name}\"")
            );
        }
    }

    #[test]
    fn request_rejects_unknown_fields_and_negative_ids() {
        assert!(serde_json::from_str::<ScanRequest>(r#"{"accountId":3}"#).is_ok());
        for bad in [
            r#"{"accountId":3,"path":"/x"}"#,
            r#"{"accountId":-1}"#,
            r#"{}"#,
        ] {
            assert!(serde_json::from_str::<ScanRequest>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn request_run_defaults_to_auto_and_rejects_unknown_values() {
        let r: ScanRequest = serde_json::from_str(r#"{"accountId":3}"#).unwrap();
        assert_eq!(r.run, ScanRunRequest::Auto);
        let r: ScanRequest =
            serde_json::from_str(r#"{"accountId":3,"run":"attachments"}"#).unwrap();
        assert_eq!(r.run, ScanRunRequest::Attachments);
        for bad in [
            r#"{"accountId":3,"run":"rescan"}"#,
            r#"{"accountId":3,"run":"Attachments"}"#,
            r#"{"accountId":3,"run":1}"#,
            r#"{"accountId":3,"run":null}"#,
            r#"{"accountId":3,"run":"auto","rescan":true}"#,
        ] {
            assert!(serde_json::from_str::<ScanRequest>(bad).is_err(), "{bad}");
        }
        assert_eq!(
            serde_json::to_string(&ScanRequest {
                account_id: 1,
                run: ScanRunRequest::Attachments
            })
            .unwrap(),
            r#"{"accountId":1,"run":"attachments"}"#
        );
    }

    #[test]
    fn an_attachments_status_serializes_with_camel_case_integers_and_booleans() {
        let mut s = status();
        s.kind = ScanKind::Attachments;
        s.attachments = Some(AttachmentsStatus {
            rows_total: 12_500,
            rows_done: 12_500,
            with_attachments: 2_500,
            parts: 4_000,
            complete: true,
            ..AttachmentsStatus::default()
        });
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains(r#""kind":"attachments""#), "{json}");
        assert!(
            json.ends_with(concat!(
                r#""sync":null,"attachments":{"rowsTotal":12500,"rowsDone":12500,"withAttachments":2500,"#,
                r#""parts":4000,"unreadable":0,"oversized":0,"windowsSplit":0,"absent":0,"windowsFailed":0,"#,
                r#""upToDate":false,"complete":true,"rescan":false},"trash":null}"#
            )),
            "{json}"
        );
        let back: ScanStatus = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
        assert_eq!(ScanStatus::default().attachments, None);
        assert_eq!(ScanSummary::default().attachments_done_at, None);
    }

    /// I9, I12, I16: no DTO has a field that could carry a secret, a URL, a path, a mailbox or server text, and no
    /// number is a float. The DTOs are serialized around sentinels and the JSON is scanned.
    #[test]
    fn no_dto_has_a_field_that_could_carry_a_secret_a_path_or_server_text() {
        let mut s = status();
        s.phase = ScanPhase::Failed;
        s.stop_reason = Some(ScanStopReason::Throttled);
        s.throttled_for_secs = Some(30);
        s.eta_secs = Some(9);
        s.error = Some(BackendError::new("imapProtocol", "failed"));
        s.kind = ScanKind::Sync;
        s.sync = Some(SyncStatus {
            stage: SyncStage::Changes,
            updated: 7,
            modseq_reset: true,
            ..SyncStatus::default()
        });
        s.attachments = Some(AttachmentsStatus {
            rows_done: 5,
            oversized: 1,
            windows_split: 2,
            ..AttachmentsStatus::default()
        });
        let report = ScanReport {
            status: s,
            summary: ScanSummary::default(),
        };
        let json = serde_json::to_string(&report).unwrap();
        let lower = json.to_ascii_lowercase();
        for forbidden in [
            "token\"", "secret", "password", "\"url\"", "authurl", "\"path\"", "mailbox",
            "\"name\"", "label", "bearer", "http",
        ] {
            // `droppedLabels` is a counter: the one allowed use of the word.
            let lower = lower.replace("droppedlabels", "");
            assert!(!lower.contains(forbidden), "{forbidden} in {json}");
        }
        assert!(
            !json.contains('.'),
            "a float (or a dotted text) crossed the wire: {json}"
        );
    }
}
