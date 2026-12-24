//! WhosMailing UI bridge (spec `docs/specs/02-ui.md` section 3): the wire types, the `Session` that
//! wraps a `Model`, the display enrichment and the error codes shared by `crates/wasm` and
//! `app/src-tauri`.
//!
//! Pure and wasm-compatible: no filesystem, no threads, no `std::time::Instant`. Every wire type
//! is camelCase JSON, `Option` is always serialized (as `null`), and `u64` values below 2^53
//! travel as JSON numbers (the demo seed is the one string).
//!
//! Cargo features:
//! - `parallel`: forwards to `whosmailing-model/parallel` (the Tauri shell enables it, wasm does not).
//! - `ts`: derives `ts_rs::TS` on every DTO; used only by `make types`.
//!
//! Entry points: [`Session`] (load, query), [`dispatch`] (JSON text in, JSON text out) and, off wasm, [`LiveSession`]
//! (queries over a model that a scan keeps growing).

#![warn(missing_docs)]

/// Version of the bridge crate (`BackendInfo.version`, the wasm `version()`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod account;
pub mod api;
mod display;
pub mod dto;
pub mod error;
pub mod fixture;
pub mod language;
#[cfg(not(target_arch = "wasm32"))]
pub mod live;
pub mod scan;
pub mod session;
pub mod source;
pub mod text;
pub mod trash;

use display::{convert, enrich};

pub use account::{
    AccountMethod, ConnectedAccount, CredentialState, ExamineView, FolderList, FolderView,
    LoginPhase, LoginRequest, LoginStatus, LogoutResult, ReplacedAccess, SpecialUse,
    TokenStatusReason, TokenStatusView,
};
pub use api::{
    NodeDetailRequest, dispatch, envelope_err, envelope_ok, init, init_with, normalize_response,
};
pub use dto::{AttachStat, AttachmentSplit};
pub use dto::{
    Axis, BackendInfo, BoxFilter, HostKind, LevelResult, Mode, ModelStats, NodeDetail, NodeView,
    OthersBucket, Palette, PathStep, Query, ReadFilter, SortKey, Surface, Totals, YearBucket,
};
pub use error::{BackendError, DetailValue, ERROR_CODES};
pub use language::UiLanguage;
#[cfg(not(target_arch = "wasm32"))]
pub use live::{LiveSession, Queryable};
pub use scan::{
    AttachmentsStatus, ScanKind, ScanPhase, ScanReport, ScanRequest, ScanRunRequest, ScanStatus,
    ScanStopReason, ScanSummary, SyncStage, SyncStatus,
};
pub use session::Session;
pub use source::{AccountInfo, InitConfig, InitSource, SourceInfo};
pub use trash::{
    TrashApplyRequest, TrashBatchState, TrashBatchView, TrashExclusions, TrashOutcome, TrashPlan,
    TrashPlanRequest, TrashRefusal, TrashRuleRecord, TrashRunStatus, TrashSample, TrashStage,
    TrashSummary, TrashSummaryState, TrashVerifyReport,
};
