//! TypeScript export (`make types`, `make types-check`; feature `ts`).
//!
//! Every DTO carries `#[ts(export, export_to = "bindings.ts")]`, so `cargo test --features ts
//! export_bindings` already merges all the types into one file through the derive-generated tests
//! (ts-rs sorts the declarations and imports, so the file is deterministic). This test exports the
//! roots explicitly, with their dependencies, so the output does not depend on those generated test
//! names, and asserts that every wire type reached `bindings.ts`.

#![cfg(feature = "ts")]

use std::fs;

use ts_rs::{Config, TS};
use whosmailing_bridge::{
    BackendError, BackendInfo, ExamineView, FolderList, InitConfig, LevelResult, LoginRequest,
    LoginStatus, LogoutResult, NodeDetail, NodeDetailRequest, Query, ScanReport, ScanRequest,
    TokenStatusView, TrashApplyRequest, TrashBatchView, TrashPlan, TrashPlanRequest, UiLanguage,
};

/// Types the UI barrel (`app/src/backend/types.ts`) re-exports (the account types are step 3, spec 03 section 8.1).
const EXPECTED: &[&str] = &[
    "AccountInfo",
    "AccountMethod",
    "ReplacedAccess",
    "AttachStat",
    "AttachmentSplit",
    "AttachmentsStatus",
    "Axis",
    "BackendError",
    "BackendInfo",
    "BackendMode",
    "BoxFilter",
    "ConnectedAccount",
    "CredentialState",
    "ExamineView",
    "FolderList",
    "FolderView",
    "HostKind",
    "InitConfig",
    "InitSource",
    "LevelResult",
    "LoginPhase",
    "LoginRequest",
    "LoginStatus",
    "LogoutResult",
    "ModelStats",
    "NodeDetail",
    "NodeDetailRequest",
    "NodeView",
    "OthersBucket",
    "Palette",
    "PathStep",
    "TrashApplyRequest",
    "TrashBatchState",
    "TrashBatchView",
    "TrashExclusions",
    "TrashOutcome",
    "TrashPlan",
    "TrashPlanRequest",
    "TrashRunStatus",
    "TrashSample",
    "TrashStage",
    "TrashSummary",
    "TrashSummaryState",
    "TrashVerifyReport",
    "Query",
    "ReadFilter",
    "ScanKind",
    "ScanPhase",
    "ScanReport",
    "ScanRequest",
    "ScanRunRequest",
    "ScanStatus",
    "ScanStopReason",
    "ScanSummary",
    "SortKey",
    "SourceInfo",
    "SpecialUse",
    "Surface",
    "SyncStage",
    "SyncStatus",
    "TokenStatusReason",
    "TokenStatusView",
    "Totals",
    "UiLanguage",
    "YearBucket",
];

#[test]
fn export_bindings_all_roots() {
    let cfg = Config::from_env();
    Query::export_all(&cfg).unwrap();
    LevelResult::export_all(&cfg).unwrap();
    NodeDetail::export_all(&cfg).unwrap();
    NodeDetailRequest::export_all(&cfg).unwrap();
    BackendInfo::export_all(&cfg).unwrap();
    BackendError::export_all(&cfg).unwrap();
    InitConfig::export_all(&cfg).unwrap();
    LoginRequest::export_all(&cfg).unwrap();
    LoginStatus::export_all(&cfg).unwrap();
    FolderList::export_all(&cfg).unwrap();
    LogoutResult::export_all(&cfg).unwrap();
    ExamineView::export_all(&cfg).unwrap();
    TokenStatusView::export_all(&cfg).unwrap();
    ScanRequest::export_all(&cfg).unwrap();
    ScanReport::export_all(&cfg).unwrap();
    TrashPlanRequest::export_all(&cfg).unwrap();
    TrashApplyRequest::export_all(&cfg).unwrap();
    TrashPlan::export_all(&cfg).unwrap();
    TrashBatchView::export_all(&cfg).unwrap();
    UiLanguage::export_all(&cfg).unwrap();
    let text = fs::read_to_string(cfg.out_dir().join("bindings.ts")).expect("bindings.ts");
    for name in EXPECTED {
        assert!(
            text.contains(&format!("export type {name} = ")),
            "{name} is missing from bindings.ts"
        );
    }
    assert_eq!(
        text.matches("export type ").count(),
        EXPECTED.len(),
        "bindings.ts declares a type that EXPECTED does not list"
    );
}
