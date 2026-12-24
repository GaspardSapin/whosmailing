//! Trash move wire types of step 7 (spec `docs/specs/07-trash.md` section 9): the plan, the verification report,
//! the run status, the summary, the batch list and the stored rule record.
//!
//! Plain serde data, camelCase JSON, `Option` always serialized (as `null`), **integers and booleans only, no float**,
//! except two kinds of display text: the node label and the sample party, both built from the user's own data and
//! sanitized and clipped here (invariant I41). No field holds a token, a URL, a path, a mailbox name, a UID, a limit,
//! an `includeStarred` switch or any text from the server (I9, I37, I41). Values stay below 2^53, so a `u64` is a
//! JSON number and a TypeScript `number`.
//!
//! The requests use `deny_unknown_fields`: the webview can name an account, a [`Query`], a [`PathStep`], a batch id and
//! a confirm code, nothing else.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::dto::{Axis, PathStep, Query};
use crate::error::BackendError;
use crate::language::UiLanguage;
use crate::text::sanitize_clip;

/// Longest node label kept in a plan or a rule record, in `char`s (ellipsis included).
pub const MAX_TRASH_MOVE_LABEL_CHARS: usize = 200;
/// Longest party text of a sample row, in `char`s (ellipsis included).
pub const MAX_TRASH_MOVE_PARTY_CHARS: usize = 256;
/// Most sample rows in a plan or a verification report (the largest messages, largest first).
pub const MAX_TRASH_MOVE_SAMPLE: usize = 10;
/// Length of a confirm code, in lower-case hexadecimal characters (spec 07 section 7.3).
pub const CONFIRM_CODE_LEN: usize = 12;
/// Length of the full digest stored in a rule record, in lower-case hexadecimal characters (SHA-256).
pub const DIGEST_HEX_LEN: usize = 64;
/// A plan above this many messages asks the user to type the count (`TrashPlan::needs_typed_count`).
pub const TYPED_COUNT_ABOVE: u32 = 1_000;
/// Largest `rule_json` the bridge reads back, in bytes (I38).
pub const MAX_RULE_JSON_BYTES: usize = 64 * 1024;
/// The version of the rule record this build writes (spec 07 section 7.2, `v` 2 since 2026-12-20).
pub const RULE_RECORD_VERSION: u8 = 2;
/// The older version this build still reads, for display only: `apply` refuses it (`planExpired`, D22).
pub const LEGACY_RULE_RECORD_VERSION: u8 = 1;

/// The label of a plan from the user's own display text: sanitized (control and invisible characters become U+FFFD) and
/// clipped to [`MAX_TRASH_MOVE_LABEL_CHARS`].
pub fn trash_label(text: &str) -> String {
    sanitize_clip(text, MAX_TRASH_MOVE_LABEL_CHARS)
}

/// True when `code` is a well-formed confirm code: exactly [`CONFIRM_CODE_LEN`] lower-case hexadecimal characters.
pub fn is_confirm_code(code: &str) -> bool {
    code.len() == CONFIRM_CODE_LEN && is_lower_hex(code)
}

fn is_lower_hex(s: &str) -> bool {
    s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The request of `trash_plan`: an account, the view the user is looking at and the selected node. The engine
/// freezes the rows of that node into a draft batch. There is no limit, path, mailbox or `includeStarred` field (I37).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct TrashPlanRequest {
    /// `accounts.id` of the account.
    pub account_id: u32,
    /// The query of the view (axes, filters, the path above the node).
    pub query: Query,
    /// The selected node: its axis and key.
    pub node: PathStep,
}

/// The request of `trash_apply`: `confirmCode` null is a dry run (verification only, nothing written); a code of
/// twelve lower-case hex characters asks for the move.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct TrashApplyRequest {
    /// `accounts.id` of the account.
    pub account_id: u32,
    /// The batch returned by `trash_plan`.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub batch_id: i64,
    /// `null` for a dry run, else the confirm code of the plan.
    pub confirm_code: Option<String>,
    /// The language of the page, hence of the native confirmation window (spec 12 D7). Required; the only thing the
    /// page says about that window, which holds no text of the page. Not part of the rule record, the digest or the
    /// confirm code.
    pub language: UiLanguage,
}

impl TrashApplyRequest {
    /// Checks the shape of the request before the engine sees it: a positive batch id and, when present, a confirm
    /// code of twelve lower-case hex characters.
    ///
    /// Errors: `badRequest`.
    pub fn validate(&self) -> Result<(), BackendError> {
        if self.batch_id < 1 {
            return Err(BackendError::bad_request("the batch id must be positive"));
        }
        match &self.confirm_code {
            Some(code) if !is_confirm_code(code) => Err(BackendError::bad_request(
                "the confirm code must be 12 lower-case hexadecimal characters",
            )),
            _ => Ok(()),
        }
    }

    /// True when the request is a dry run (no confirm code).
    pub fn is_dry_run(&self) -> bool {
        self.confirm_code.is_none()
    }
}

/// What a plan left out by the default protections (spec 07 D10), counted.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct TrashExclusions {
    /// Starred messages left out.
    pub starred: u32,
    /// Drafts left out.
    pub drafts: u32,
    /// Sent messages left out.
    pub sent: u32,
}

/// One message of a sample: the size, the day and the party, as display text.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct TrashSample {
    /// Size in bytes.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub size: u64,
    /// Message day, days since 1970-01-01 UTC.
    pub day: u32,
    /// The party's address as sanitized display text (untrusted: render it through `<Text dir="ltr">`).
    pub party: String,
    /// The party's host is a look-alike: show the ASCII form, never the Unicode one.
    pub party_is_suspicious: bool,
}

impl TrashSample {
    /// A sample row whose `party` is sanitized and clipped here, so no caller can forget it.
    pub fn new(size: u64, day: u32, party: &str, party_is_suspicious: bool) -> Self {
        Self {
            size,
            day,
            party: sanitize_clip(party, MAX_TRASH_MOVE_PARTY_CHARS),
            party_is_suspicious,
        }
    }
}

/// The frozen plan returned by `trash_plan`. Nothing was sent to Gmail.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct TrashPlan {
    /// The draft batch.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub batch_id: i64,
    /// The selected node's display text, sanitized and clipped (untrusted).
    pub label: String,
    /// Messages frozen in the batch.
    pub count: u32,
    /// Their total size in bytes.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub bytes: u64,
    /// First message day (days since 1970).
    pub first_day: u32,
    /// Last message day (days since 1970).
    pub last_day: u32,
    /// What the default protections left out.
    pub exclusions: TrashExclusions,
    /// At most ten messages, largest first.
    pub sample: Vec<TrashSample>,
    /// Twelve lower-case hex characters: the digest of the frozen list.
    pub confirm_code: String,
    /// Unix seconds after which the draft is refused (`planExpired`).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub expires_at: i64,
    /// Days since the last sync or scan; `null` when unknown.
    pub stale_days: Option<u32>,
    /// `count` is above 1,000: the dialog asks the user to type it.
    pub needs_typed_count: bool,
    /// The desktop can show its native confirmation window on this system (spec 08 D5): `false` on a platform where
    /// the window has not been verified, where a move is refused (`unsupportedPlatform`) and the dialog points to the
    /// command line. The plan and the dry run work either way.
    pub native_confirm: bool,
}

/// The stage of a Trash move run.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum TrashStage {
    /// Read-only check of the frozen list against Gmail.
    Verifying,
    /// The desktop's own confirmation window is open (spec 07 D20, section 11.5): nothing is written until it is
    /// answered.
    AwaitingConfirmation,
    /// `UID MOVE` commands are being sent.
    Moving,
    /// The outcome of a move is being read back (read-only).
    Observing,
}

/// The counters of a Trash move run (`ScanStatus.trash`): numbers, booleans and enums only (I41).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct TrashRunStatus {
    /// The batch being verified or moved.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub batch_id: i64,
    /// A dry run: nothing is written.
    pub dry_run: bool,
    /// Current stage.
    pub stage: TrashStage,
    /// Items in the batch.
    pub items_total: u32,
    /// Items verified so far.
    pub verified: u32,
    /// Items no longer in All Mail.
    pub gone: u32,
    /// Items that became starred and are left alone.
    pub protected: u32,
    /// Items observed moved.
    pub moved: u32,
    /// Items sent and still present when observed.
    pub failed: u32,
    /// `UID MOVE` commands sent.
    pub moves_sent: u32,
    /// Reconnections made in this run.
    pub reconnects: u32,
    /// How the run ended: `null` while it runs, the dry run's [`TrashVerifyReport`] or the move's
    /// [`TrashSummary`] in a terminal phase. This is how the UI, which only polls `scan_status`, gets the
    /// verified size, the sample and the moved size (spec 07 section 9 lists `ScanSummary.trash` only, which
    /// no Tauri command returns).
    pub outcome: Option<TrashOutcome>,
}

/// The result of a dry run (`ScanSummary.trash` when the run was a dry run): what would move.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct TrashVerifyReport {
    /// Items checked.
    pub checked: u32,
    /// Items that would move.
    pub verified: u32,
    /// Their total size in bytes.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub verified_bytes: u64,
    /// Items no longer in All Mail.
    pub gone: u32,
    /// Items that became starred and are left alone.
    pub protected: u32,
    /// At most ten verified messages, largest first.
    pub sample: Vec<TrashSample>,
    /// The confirm code of the batch (the same as the plan's).
    pub confirm_code: String,
}

/// How a move ended.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum TrashSummaryState {
    /// Nothing is left queued, sending or failed.
    Done,
    /// Stopped or partly failed: the same code resumes it.
    Aborted,
    /// The user cancelled the native confirmation window: nothing was written and the batch is still staged.
    Declined,
}

/// The result of a move (`ScanSummary.trash` when the run was not a dry run).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct TrashSummary {
    /// The batch.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub batch_id: i64,
    /// How the run ended.
    pub state: TrashSummaryState,
    /// Messages observed in Gmail's Trash.
    pub moved: u32,
    /// Their total size in bytes.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub moved_bytes: u64,
    /// Items no longer in All Mail before the move.
    pub gone: u32,
    /// Items left alone because they became starred.
    pub protected: u32,
    /// Items sent and still present when observed.
    pub failed: u32,
    /// Unix seconds of the last move; `null` when nothing moved.
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub moved_at: Option<i64>,
}

/// What `ScanSummary.trash` holds: the report of a dry run or the summary of a move. Untagged on the wire; the
/// two shapes share no field name set (`checked` against `state`), and both reject unknown fields.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(untagged)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum TrashOutcome {
    /// A dry run.
    Verify(TrashVerifyReport),
    /// A move.
    Summary(TrashSummary),
}

/// The state of a batch in the list.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum TrashBatchState {
    /// Planned, not confirmed.
    Draft,
    /// Confirmed, not started.
    Confirmed,
    /// Being moved (or interrupted without a clean stop).
    Running,
    /// Finished.
    Done,
    /// Stopped or discarded; resumable when it was confirmed.
    Aborted,
}

/// One batch of the list.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct TrashBatchView {
    /// The batch id.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub id: i64,
    /// State of the batch.
    pub state: TrashBatchState,
    /// The node's display text, sanitized and clipped (untrusted).
    pub label: String,
    /// Messages frozen in the batch.
    pub count: u32,
    /// Their total size in bytes.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub bytes: u64,
    /// Unix seconds of the plan.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub created_at: i64,
    /// Unix seconds of the confirmation; `null` for a draft.
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub confirmed_at: Option<i64>,
    /// Items observed moved.
    pub moved: u32,
    /// Items that were gone.
    pub gone: u32,
    /// Items left alone (starred).
    pub protected: u32,
    /// Items that failed.
    pub failed: u32,
    /// The desktop can show its native confirmation window on this system (spec 08 D5), as in [`TrashPlan`]: a
    /// batch resumed from the list has no plan in hand, so the fact travels with the list. The engine says `true`
    /// (it has no window); the shell overwrites it on a platform where the window was never seen. A page that does
    /// not get a `true` offers no move.
    pub native_confirm: bool,
}

/// The `rule_json` of a batch (spec 07 section 7.2): only numbers, booleans, the axis, the label and a short sample. It is never
/// trusted for what moves: the items table is the list, the digest binds the record to it. Read back from a database
/// that may be hostile, hence [`TrashRuleRecord::from_json`] checks size, version, shape and text.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrashRuleRecord {
    /// Record version, [`RULE_RECORD_VERSION`].
    pub v: u8,
    /// The node's display text, sanitized and clipped to [`MAX_TRASH_MOVE_LABEL_CHARS`].
    pub label: String,
    /// The axis of the selected node.
    pub axis: Axis,
    /// `accounts.id`.
    pub account_id: u32,
    /// `mailboxes.id` of All Mail.
    pub mailbox: u16,
    /// `UIDVALIDITY` of the mailbox at plan time.
    pub uidvalidity: u32,
    /// Items frozen.
    pub count: u32,
    /// Their total size in bytes.
    pub bytes: u64,
    /// First message day (days since 1970).
    pub first_day: u32,
    /// Last message day (days since 1970).
    pub last_day: u32,
    /// What was left out, counted.
    pub exclusions: TrashExclusions,
    /// Starred mail is protected at verification (false only for the CLI's `--include-starred`). `v` 2.
    pub protect_starred: bool,
    /// Drafts are protected at verification (S7-8). `v` 2; always false for a `v` 1 record.
    pub protect_drafts: bool,
    /// The largest messages, largest first, at most [`MAX_TRASH_MOVE_SAMPLE`]. `v` 2; empty for a `v` 1 record.
    pub sample: Vec<TrashSample>,
    /// Unix seconds of the last sync or scan at plan time; `null` when unknown.
    pub last_sync_at: Option<i64>,
    /// SHA-256 of the frozen list, 64 lower-case hex characters.
    pub digest: String,
}

/// Reads only the `v` field of a stored record, whatever else it holds.
#[derive(Deserialize)]
struct VersionProbe {
    v: u8,
}

/// `exclusions` of a `v` 1 record: the counts plus the starred protection.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LegacyExclusions {
    starred: u32,
    drafts: u32,
    sent: u32,
    protect_starred: bool,
}

/// A `v` 1 record (no `protectDrafts`, no `sample`, the starred switch inside `exclusions`), read for display only.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LegacyRuleRecord {
    v: u8,
    label: String,
    axis: Axis,
    account_id: u32,
    mailbox: u16,
    uidvalidity: u32,
    count: u32,
    bytes: u64,
    first_day: u32,
    last_day: u32,
    exclusions: LegacyExclusions,
    last_sync_at: Option<i64>,
    digest: String,
}

impl LegacyRuleRecord {
    /// The same data in the current shape, still marked `v` 1 so that `apply` can refuse it.
    fn into_current(self) -> TrashRuleRecord {
        TrashRuleRecord {
            v: self.v,
            label: self.label,
            axis: self.axis,
            account_id: self.account_id,
            mailbox: self.mailbox,
            uidvalidity: self.uidvalidity,
            count: self.count,
            bytes: self.bytes,
            first_day: self.first_day,
            last_day: self.last_day,
            exclusions: TrashExclusions {
                starred: self.exclusions.starred,
                drafts: self.exclusions.drafts,
                sent: self.exclusions.sent,
            },
            protect_starred: self.exclusions.protect_starred,
            protect_drafts: false,
            sample: Vec::new(),
            last_sync_at: self.last_sync_at,
            digest: self.digest,
        }
    }
}

impl TrashRuleRecord {
    /// The JSON text stored in the `rule_json` column of a batch.
    ///
    /// Errors: `internal` when the record is not valid ([`Self::check`]), is not of the current version (a `v` 1 record
    /// is never written back) or serializes above [`MAX_RULE_JSON_BYTES`].
    pub fn to_json(&self) -> Result<String, BackendError> {
        self.check()
            .map_err(|e| BackendError::internal(&e.to_string()))?;
        if !self.is_current() {
            return Err(BackendError::internal(
                "only a current rule record is written",
            ));
        }
        let text = serde_json::to_string(self)
            .map_err(|_| BackendError::internal("the rule record could not be serialized"))?;
        if text.len() > MAX_RULE_JSON_BYTES {
            return Err(BackendError::internal("the rule record is too large"));
        }
        Ok(text)
    }

    /// Parses and checks a stored `rule_json`. Bounded: the text is refused above [`MAX_RULE_JSON_BYTES`] before any
    /// parsing, the shape is fixed and rejects unknown fields (so nesting cannot be used to hide data), and the values
    /// are checked by [`Self::check`].
    ///
    /// Errors: `corrupt` for every violation, never a panic.
    pub fn from_json(text: &str) -> Result<Self, BackendError> {
        if text.len() > MAX_RULE_JSON_BYTES {
            return Err(BackendError::new("corrupt", "the rule record is too large"));
        }
        let malformed = || BackendError::new("corrupt", "the rule record is malformed");
        let probe: VersionProbe = serde_json::from_str(text).map_err(|_| malformed())?;
        let record = match probe.v {
            RULE_RECORD_VERSION => serde_json::from_str::<Self>(text).map_err(|_| malformed())?,
            LEGACY_RULE_RECORD_VERSION => serde_json::from_str::<LegacyRuleRecord>(text)
                .map_err(|_| malformed())?
                .into_current(),
            _ => {
                return Err(BackendError::new(
                    "corrupt",
                    "the rule record version is not supported",
                ));
            }
        };
        record.check()?;
        Ok(record)
    }

    /// True for a record of the current version. A `v` 1 record is read for display only and is never applied.
    pub fn is_current(&self) -> bool {
        self.v == RULE_RECORD_VERSION
    }

    /// Checks the values: version 1 or 2, a non-empty list, a label of at most 200 `char`s without control or
    /// invisible character, `firstDay <= lastDay`, at most ten sample rows with clean text, a digest of 64 lower-case
    /// hex characters.
    ///
    /// Errors: `corrupt`.
    pub fn check(&self) -> Result<(), BackendError> {
        let bad = |message: &str| Err(BackendError::new("corrupt", message));
        if self.v != RULE_RECORD_VERSION && self.v != LEGACY_RULE_RECORD_VERSION {
            return bad("the rule record version is not supported");
        }
        if self.sample.len() > MAX_TRASH_MOVE_SAMPLE
            || self.sample.iter().any(|row| {
                row.party.chars().count() > MAX_TRASH_MOVE_PARTY_CHARS
                    || row
                        .party
                        .chars()
                        .any(whosmailing_headers::is_invisible_or_control)
            })
        {
            return bad("the rule record sample is not valid");
        }
        if self.count == 0 {
            return bad("the rule record holds no message");
        }
        if self.label.chars().count() > MAX_TRASH_MOVE_LABEL_CHARS
            || self
                .label
                .chars()
                .any(whosmailing_headers::is_invisible_or_control)
        {
            return bad("the rule record label is not clean text");
        }
        if self.first_day > self.last_day {
            return bad("the rule record period is reversed");
        }
        if self.digest.len() != DIGEST_HEX_LEN || !is_lower_hex(&self.digest) {
            return bad("the rule record digest is malformed");
        }
        Ok(())
    }

    /// The confirm code: the first [`CONFIRM_CODE_LEN`] characters of the digest, or `None` when the digest is
    /// malformed.
    pub fn confirm_code(&self) -> Option<&str> {
        let code = self.digest.get(..CONFIRM_CODE_LEN)?;
        (self.digest.len() == DIGEST_HEX_LEN && is_lower_hex(&self.digest)).then_some(code)
    }
}

/// A reason of a `trashRefused` error (`details.reason`, spec 07 section 9). The wire value is the camelCase name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrashRefusal {
    /// The database holds demo data.
    DemoDatabase,
    /// No complete scan of All Mail.
    NoCompleteScan,
    /// The mailbox generation changed: a full scan is needed.
    FullScanNeeded,
    /// Nothing is left after the exclusions.
    PlanEmpty,
    /// More than 100,000 messages.
    PlanTooLarge,
    /// The draft is older than 24 hours.
    PlanExpired,
    /// The stored list no longer matches its digest.
    PlanChanged,
    /// The code is not the batch's.
    ConfirmMismatch,
    /// Unknown batch, or another account's.
    BatchNotFound,
    /// The batch is finished.
    AlreadyDone,
    /// Gmail does not show All Mail over IMAP.
    AllMailHidden,
    /// Gmail does not show Trash over IMAP.
    TrashHidden,
    /// The server has no `MOVE`.
    MoveUnsupported,
    /// A move on the real account without `--real-account` (CLI only).
    RealAccountNotAllowed,
    /// The record does not protect starred mail or drafts: the desktop will not apply it (D10, S7-2); the CLI does.
    UnprotectedPlan,
    /// The native confirmation window is not verified on this platform: the desktop refuses a move (spec 08 D5). The
    /// CLI is unaffected.
    UnsupportedPlatform,
}

impl TrashRefusal {
    /// Every reason, in the order of the spec.
    pub const ALL: [Self; 16] = [
        Self::DemoDatabase,
        Self::NoCompleteScan,
        Self::FullScanNeeded,
        Self::PlanEmpty,
        Self::PlanTooLarge,
        Self::PlanExpired,
        Self::PlanChanged,
        Self::ConfirmMismatch,
        Self::BatchNotFound,
        Self::AlreadyDone,
        Self::AllMailHidden,
        Self::TrashHidden,
        Self::MoveUnsupported,
        Self::RealAccountNotAllowed,
        Self::UnprotectedPlan,
        Self::UnsupportedPlatform,
    ];

    /// The wire name (`details.reason`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DemoDatabase => "demoDatabase",
            Self::NoCompleteScan => "noCompleteScan",
            Self::FullScanNeeded => "fullScanNeeded",
            Self::PlanEmpty => "planEmpty",
            Self::PlanTooLarge => "planTooLarge",
            Self::PlanExpired => "planExpired",
            Self::PlanChanged => "planChanged",
            Self::ConfirmMismatch => "confirmMismatch",
            Self::BatchNotFound => "batchNotFound",
            Self::AlreadyDone => "alreadyDone",
            Self::AllMailHidden => "allMailHidden",
            Self::TrashHidden => "trashHidden",
            Self::MoveUnsupported => "moveUnsupported",
            Self::RealAccountNotAllowed => "realAccountNotAllowed",
            Self::UnprotectedPlan => "unprotectedPlan",
            Self::UnsupportedPlatform => "unsupportedPlatform",
        }
    }

    /// Parses a wire name.
    pub fn from_wire(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.as_str() == name)
    }

    /// The `trashRefused` error with `details.reason` (static text only).
    pub fn to_error(self) -> BackendError {
        BackendError::with_text_detail(
            "trashRefused",
            "the trash move refused the request",
            "reason",
            self.as_str(),
        )
    }
}

impl fmt::Display for TrashRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::{BoxFilter, ReadFilter, SortKey, Surface};

    fn query() -> Query {
        Query {
            surface: Surface::Size,
            box_filter: BoxFilter::All,
            read: ReadFilter::All,
            sources: vec![],
            group_by: vec![Axis::Domain, Axis::Sender],
            path: vec![],
            search: None,
            limit: 100,
            sort: SortKey::Surface,
            descending: true,
            generation: None,
        }
    }

    fn record() -> TrashRuleRecord {
        TrashRuleRecord {
            v: 2,
            label: "example.com".to_owned(),
            axis: Axis::Domain,
            account_id: 1,
            mailbox: 3,
            uidvalidity: 42,
            count: 1_234,
            bytes: 987_654_321,
            first_day: 16_001,
            last_day: 20_800,
            exclusions: TrashExclusions {
                starred: 12,
                drafts: 0,
                sent: 3,
            },
            protect_starred: true,
            protect_drafts: true,
            sample: vec![TrashSample {
                size: 52_428_800,
                day: 20_100,
                party: "news@example.com".to_owned(),
                party_is_suspicious: false,
            }],
            last_sync_at: Some(1_797_100_000),
            digest: "3f9a1c07d2be".repeat(5) + "0123",
        }
    }

    #[test]
    fn a_stored_rule_record_keeps_its_bytes() {
        // Written by the code that made the Drafts already in users' databases: it must still parse and be written
        // back byte for byte. Never update this constant.
        const STORED: &str = r#"{"v":2,"label":"example.com","axis":"domain","accountId":1,"mailbox":3,"uidvalidity":42,"count":1234,"bytes":987654321,"firstDay":16001,"lastDay":20800,"exclusions":{"starred":12,"drafts":0,"sent":3},"protectStarred":true,"protectDrafts":true,"sample":[{"size":52428800,"day":20100,"party":"news@example.com","partyIsSuspicious":false}],"lastSyncAt":1797100000,"digest":"3f9a1c07d2be3f9a1c07d2be3f9a1c07d2be3f9a1c07d2be3f9a1c07d2be0123"}"#;
        let parsed = TrashRuleRecord::from_json(STORED).unwrap();
        assert_eq!(parsed, record());
        assert_eq!(record().to_json().unwrap(), STORED);
    }

    #[test]
    fn the_rule_record_serializes_like_the_spec_example() {
        assert_eq!(
            record().to_json().unwrap(),
            concat!(
                r#"{"v":2,"label":"example.com","axis":"domain","accountId":1,"mailbox":3,"uidvalidity":42,"#,
                r#""count":1234,"bytes":987654321,"firstDay":16001,"lastDay":20800,"#,
                r#""exclusions":{"starred":12,"drafts":0,"sent":3},"#,
                r#""protectStarred":true,"protectDrafts":true,"#,
                r#""sample":[{"size":52428800,"day":20100,"party":"news@example.com","partyIsSuspicious":false}],"#,
                r#""lastSyncAt":1797100000,"digest":"3f9a1c07d2be3f9a1c07d2be3f9a1c07d2be3f9a1c07d2be3f9a1c07d2be0123"}"#
            )
        );
    }

    #[test]
    fn the_rule_record_round_trips_and_gives_its_confirm_code() {
        let r = record();
        let back = TrashRuleRecord::from_json(&r.to_json().unwrap()).unwrap();
        assert_eq!(back, r);
        assert_eq!(back.confirm_code(), Some("3f9a1c07d2be"));
    }

    const LEGACY_JSON: &str = concat!(
        r#"{"v":1,"label":"example.com","axis":"domain","accountId":1,"mailbox":3,"uidvalidity":42,"#,
        r#""count":1234,"bytes":987654321,"firstDay":16001,"lastDay":20800,"#,
        r#""exclusions":{"starred":12,"drafts":0,"sent":3,"protectStarred":true},"#,
        r#""lastSyncAt":1797100000,"digest":"3f9a1c07d2be3f9a1c07d2be3f9a1c07d2be3f9a1c07d2be3f9a1c07d2be0123"}"#
    );

    #[test]
    fn a_v1_record_is_read_for_display_but_never_written_back() {
        let old = TrashRuleRecord::from_json(LEGACY_JSON).unwrap();
        assert_eq!(old.v, LEGACY_RULE_RECORD_VERSION);
        assert!(!old.is_current());
        assert!(old.protect_starred);
        assert!(!old.protect_drafts);
        assert!(old.sample.is_empty());
        assert_eq!(old.exclusions.starred, 12);
        assert_eq!(old.confirm_code(), Some("3f9a1c07d2be"));
        assert_eq!(old.to_json().unwrap_err().code, "internal");
    }

    #[test]
    fn a_v2_record_with_v1_fields_or_a_v1_record_with_v2_fields_is_corrupt() {
        let current = record().to_json().unwrap();
        let mixed_up = current.replace("\"v\":2", "\"v\":1");
        assert_eq!(
            TrashRuleRecord::from_json(&mixed_up).unwrap_err().code,
            "corrupt"
        );
        let widened = LEGACY_JSON.replace("\"v\":1", "\"v\":2");
        assert_eq!(
            TrashRuleRecord::from_json(&widened).unwrap_err().code,
            "corrupt"
        );
    }

    #[test]
    fn a_sample_of_eleven_rows_or_with_an_invisible_party_is_corrupt() {
        let mut r = record();
        r.sample = vec![r.sample[0].clone(); MAX_TRASH_MOVE_SAMPLE + 1];
        assert_eq!(r.to_json().unwrap_err().code, "internal");
        let mut r = record();
        r.sample[0].party = "a\u{202E}b".to_owned();
        assert_eq!(r.to_json().unwrap_err().code, "internal");
    }

    #[test]
    fn the_amendment_names_are_on_the_wire() {
        assert_eq!(
            serde_json::to_string(&TrashStage::AwaitingConfirmation).unwrap(),
            "\"awaitingConfirmation\""
        );
        assert_eq!(
            serde_json::to_string(&TrashSummaryState::Declined).unwrap(),
            "\"declined\""
        );
        assert_eq!(TrashRefusal::UnprotectedPlan.as_str(), "unprotectedPlan");
        assert_eq!(
            TrashRefusal::from_wire("unsupportedPlatform"),
            Some(TrashRefusal::UnsupportedPlatform)
        );
        assert_eq!(
            TrashRefusal::from_wire("unprotectedPlan"),
            Some(TrashRefusal::UnprotectedPlan)
        );
    }

    #[test]
    fn hostile_rule_records_are_corrupt_never_a_panic() {
        let good = record().to_json().unwrap();
        let cases = [
            "".to_owned(),
            "null".to_owned(),
            "[]".to_owned(),
            good.replace("\"v\":2", "\"v\":3"),
            good.replace("\"v\":2", "\"v\":0"),
            good.replace("\"count\":1234", "\"count\":0"),
            good.replace("\"count\":1234", "\"count\":-1"),
            good.replace("\"count\":1234", "\"count\":4294967296"),
            good.replace("\"firstDay\":16001", "\"firstDay\":30000"),
            good.replace("\"axis\":\"domain\"", "\"axis\":\"folder\""),
            good.replace("example.com", "a\u{202E}b"),
            good.replace("3f9a1c07d2be3f9a", "3F9A1C07D2BE3F9A"),
            good.replace("0123\"}", "\"}"),
            good.replace("}", ",\"includeStarred\":true}"),
            good.replace("\"drafts\":0", "\"drafts\":0,\"extra\":{\"a\":[[[[]]]]}"),
            format!("{}{}", "[".repeat(100_000), "]".repeat(100_000)),
            " ".repeat(MAX_RULE_JSON_BYTES + 1),
            good.replace("example.com", &"x".repeat(201)),
        ];
        for text in cases {
            let e = TrashRuleRecord::from_json(&text).unwrap_err();
            assert_eq!(e.code, "corrupt", "{text:.80}");
        }
    }

    #[test]
    fn a_label_of_exactly_the_cap_is_accepted() {
        let mut r = record();
        r.label = "x".repeat(MAX_TRASH_MOVE_LABEL_CHARS);
        assert!(TrashRuleRecord::from_json(&r.to_json().unwrap()).is_ok());
    }

    #[test]
    fn to_json_refuses_an_invalid_record() {
        let mut r = record();
        r.digest = "abc".to_owned();
        assert_eq!(r.to_json().unwrap_err().code, "internal");
        assert_eq!(r.confirm_code(), None);
    }

    #[test]
    fn the_label_is_sanitized_and_clipped() {
        let l = trash_label("Pay\u{200B}Pal\u{202E}");
        assert_eq!(l, "Pay\u{FFFD}Pal\u{FFFD}");
        let long = trash_label(&"é".repeat(500));
        assert_eq!(long.chars().count(), MAX_TRASH_MOVE_LABEL_CHARS);
        assert!(long.ends_with('\u{2026}'));
    }

    #[test]
    fn the_sample_party_is_sanitized() {
        let s = TrashSample::new(10, 20_000, "a\u{0}b\u{202E}@example.com", false);
        assert_eq!(s.party, "a\u{FFFD}b\u{FFFD}@example.com");
    }

    #[test]
    fn the_plan_request_rejects_unknown_fields() {
        let req = TrashPlanRequest {
            account_id: 1,
            query: query(),
            node: PathStep {
                axis: Axis::Domain,
                key: 7,
            },
        };
        let json = serde_json::to_string(&req).unwrap();
        let back: TrashPlanRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(back, req);
        for extra in ["includeStarred", "limit", "path", "mailbox", "uids"] {
            let hostile = json.replacen('{', &format!("{{\"{extra}\":true,"), 1);
            assert!(
                serde_json::from_str::<TrashPlanRequest>(&hostile).is_err(),
                "{extra}"
            );
        }
    }

    #[test]
    fn the_apply_request_checks_its_code() {
        let ok = |code: Option<&str>| TrashApplyRequest {
            account_id: 1,
            batch_id: 7,
            confirm_code: code.map(str::to_owned),
            language: UiLanguage::Fr,
        };
        assert!(ok(None).validate().is_ok());
        assert!(ok(None).is_dry_run());
        assert!(ok(Some("3f9a1c07d2be")).validate().is_ok());
        assert!(!ok(Some("3f9a1c07d2be")).is_dry_run());
        for bad in [
            "",
            "3f9a1c07d2b",
            "3f9a1c07d2bef",
            "3F9A1C07D2BE",
            "3f9a1c07d2bg",
            "3f9a1c07d2b\u{e9}",
        ] {
            assert_eq!(ok(Some(bad)).validate().unwrap_err().code, "badRequest");
        }
        let mut zero = ok(None);
        zero.batch_id = 0;
        assert_eq!(zero.validate().unwrap_err().code, "badRequest");
    }

    #[test]
    fn the_apply_request_wire_shape_and_unknown_fields() {
        let req: TrashApplyRequest = serde_json::from_str(
            r#"{"accountId":1,"batchId":7,"confirmCode":null,"language":"en"}"#,
        )
        .unwrap();
        assert!(req.is_dry_run());
        assert_eq!(req.language, UiLanguage::En);
        // The language is required and closed: a missing, unknown or null one refuses the whole request.
        for bad in [
            "",
            r#","language":null"#,
            r#","language":"zz""#,
            r#","language":"EN""#,
        ] {
            let json = format!(r#"{{"accountId":1,"batchId":7,"confirmCode":null{bad}}}"#);
            assert!(
                serde_json::from_str::<TrashApplyRequest>(&json).is_err(),
                "{json}"
            );
        }
        assert!(
            serde_json::from_str::<TrashApplyRequest>(
                r#"{"accountId":1,"batchId":7,"confirmCode":null,"language":"fr","dryRun":false}"#
            )
            .is_err()
        );
    }

    #[test]
    fn the_outcome_union_tells_its_two_shapes_apart() {
        let verify = TrashOutcome::Verify(TrashVerifyReport {
            checked: 10,
            verified: 8,
            verified_bytes: 1_000,
            gone: 1,
            protected: 1,
            sample: vec![TrashSample::new(900, 20_000, "a@example.com", false)],
            confirm_code: "3f9a1c07d2be".to_owned(),
        });
        let summary = TrashOutcome::Summary(TrashSummary {
            batch_id: 7,
            state: TrashSummaryState::Done,
            moved: 8,
            moved_bytes: 1_000,
            gone: 1,
            protected: 1,
            failed: 0,
            moved_at: Some(1_797_300_000),
        });
        for outcome in [verify, summary] {
            let json = serde_json::to_string(&outcome).unwrap();
            let back: TrashOutcome = serde_json::from_str(&json).unwrap();
            assert_eq!(back, outcome);
        }
    }

    #[test]
    fn the_status_and_summary_match_the_spec_example() {
        let status = TrashRunStatus {
            batch_id: 7,
            dry_run: false,
            stage: TrashStage::Observing,
            items_total: 1_234,
            verified: 1_220,
            gone: 9,
            protected: 5,
            moved: 1_220,
            failed: 0,
            moves_sent: 3,
            reconnects: 0,
            outcome: None,
        };
        assert_eq!(
            serde_json::to_string(&status).unwrap(),
            concat!(
                r#"{"batchId":7,"dryRun":false,"stage":"observing","itemsTotal":1234,"verified":1220,"gone":9,"#,
                r#""protected":5,"moved":1220,"failed":0,"movesSent":3,"reconnects":0,"outcome":null}"#
            )
        );
    }

    #[test]
    fn every_refusal_has_a_unique_camel_case_name_and_an_error() {
        let mut names: Vec<&str> = TrashRefusal::ALL.iter().map(|r| r.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), TrashRefusal::ALL.len());
        for r in TrashRefusal::ALL {
            assert_eq!(TrashRefusal::from_wire(r.as_str()), Some(r));
            let e = r.to_error();
            assert_eq!(e.code, "trashRefused");
            assert!(crate::error::ERROR_CODES.contains(&e.code.as_str()));
        }
        assert_eq!(TrashRefusal::from_wire("nope"), None);
    }

    #[test]
    fn no_dto_holds_a_path_url_uid_or_include_starred_field() {
        let plan = TrashPlan {
            batch_id: 1,
            label: "example.com".to_owned(),
            count: 2,
            bytes: 3,
            first_day: 1,
            last_day: 2,
            exclusions: TrashExclusions::default(),
            sample: vec![],
            confirm_code: "3f9a1c07d2be".to_owned(),
            expires_at: 10,
            stale_days: None,
            needs_typed_count: false,
            native_confirm: true,
        };
        let json = serde_json::to_string(&plan).unwrap();
        for forbidden in ["path", "uid", "url", "mailbox", "includeStarred", "token"] {
            assert!(
                !json.to_lowercase().contains(&forbidden.to_lowercase()),
                "{forbidden}"
            );
        }
        assert!(json.contains("\"staleDays\":null"));
        assert!(json.contains("\"nativeConfirm\":true"));
    }
}
