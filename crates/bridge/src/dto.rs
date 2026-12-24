//! Wire DTOs (spec 02-ui.md section 3.1 and 3.2): the shapes that cross the wasm boundary and the
//! Tauri IPC. Own types, converted from and to the `whosmailing-model` types (they carry display
//! fields the model does not have, and the model API stays free of `ts-rs`).
//!
//! Rules: every struct is camelCase, every enum is camelCase, `Option` is always serialized as
//! `null`, `u64` fields are typed `number` in TypeScript (all values stay below 2^53), field order
//! is the struct order (the golden files compare text). `make types` exports one `.ts` file per type.

use serde::{Deserialize, Serialize};

use crate::source::{AccountInfo, SourceInfo};

/// Group-by axis.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum Axis {
    /// Registrable domain.
    Domain,
    /// Sender address.
    Sender,
    /// Single message (leaf only).
    Message,
    /// Calendar year.
    Year,
    /// User label (multi-membership).
    Label,
    /// Full host.
    Subdomain,
}

/// What the rectangle area represents.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum Surface {
    /// Sum of message sizes.
    Size,
    /// Number of messages.
    Count,
}

/// Received / sent filter.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum BoxFilter {
    /// Every message.
    All,
    /// Messages without the sent flag.
    Received,
    /// Messages with the sent flag.
    Sent,
}

/// Read-state filter.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum ReadFilter {
    /// Every message.
    All,
    /// Unread only.
    Unread,
    /// Read only.
    Read,
}

/// Selection and order of the returned nodes.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum SortKey {
    /// The surface metric.
    Surface,
    /// Message count.
    Count,
    /// Bytes.
    Bytes,
    /// Last message day.
    LastDate,
    /// Label text.
    Label,
}

/// What kind of host a label carries (enrichment, spec 3.2).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum HostKind {
    /// A DNS name.
    Dns,
    /// A bracketed IPv4 literal (or any bracketed literal other than the IPv6 sentinel).
    Ipv4,
    /// The `[ipv6]` sentinel host.
    Ipv6,
    /// No host: year and label axes, and the empty label.
    None,
}

/// One selected `(axis, key)` on the drill-down path.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct PathStep {
    /// Axis of the step (equals `groupBy[depth]`).
    pub axis: Axis,
    /// Key on that axis.
    pub key: u32,
}

/// A level request.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct Query {
    /// Rectangle area metric.
    pub surface: Surface,
    /// Received / sent filter (wire name `box`).
    #[serde(rename = "box")]
    #[cfg_attr(feature = "ts", ts(rename = "box"))]
    pub box_filter: BoxFilter,
    /// Read-state filter.
    pub read: ReadFilter,
    /// Mailbox ids to include; empty = all.
    pub sources: Vec<u16>,
    /// Ordered axes: non-empty, no duplicate, `message` only last.
    pub group_by: Vec<Axis>,
    /// Keys already selected: `path[i].axis == groupBy[i]`, `path.length < groupBy.length`.
    pub path: Vec<PathStep>,
    /// Substring on the current level's labels.
    pub search: Option<String>,
    /// Maximum nodes, clamped to `1..=500` by the model.
    pub limit: u32,
    /// Order of the returned nodes.
    pub sort: SortKey,
    /// Descending order.
    pub descending: bool,
    /// Generation of the level the keys come from; required for a `message` node.
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub generation: Option<u64>,
}

/// One displayed group.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct NodeView {
    /// Group key on `axis`.
    pub key: u32,
    /// Axis of the group.
    pub axis: Axis,
    /// Sanitized canonical text; `""` for id 0 (the UI shows a placeholder).
    pub label: String,
    /// What to show: the Unicode host only when not suspicious, else equal to `label`.
    pub display_label: String,
    /// Sender: display name; subdomain: registrable domain; message: `YYYY-MM-DD`.
    pub sublabel: Option<String>,
    /// Kind of host carried by the label.
    pub host_kind: HostKind,
    /// `hostKind` is `dns` and the host is a mixed-script or look-alike host.
    pub suspicious: bool,
    /// Sender axis: the display name contains another address.
    pub impersonates: bool,
    /// Messages.
    pub count: u32,
    /// Sum of sizes.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub bytes: u64,
    /// Unread messages.
    pub unread: u32,
    /// First message day (days since 1970); 4294967295 when the group is empty.
    pub first_day: u32,
    /// Last message day (days since 1970); 0 when the group is empty.
    pub last_day: u32,
    /// `#rrggbb` from the palette.
    pub color: String,
    /// A next axis exists.
    pub drillable: bool,
}

/// Distinct-row totals of a level.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct Totals {
    /// Distinct matching rows.
    pub count: u32,
    /// Their bytes.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub bytes: u64,
    /// Their unread rows.
    pub unread: u32,
}

/// Groups beyond the returned top-N, summed.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct OthersBucket {
    /// Number of groups folded in.
    pub groups: u32,
    /// Their messages.
    pub count: u32,
    /// Their bytes.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub bytes: u64,
    /// Their unread messages.
    pub unread: u32,
}

/// One level of the drill-down.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct LevelResult {
    /// Model generation the keys belong to.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub generation: u64,
    /// Axis of this level (`groupBy[depth]`).
    pub axis: Axis,
    /// `path.length`.
    pub depth: u32,
    /// At most `limit` nodes.
    pub nodes: Vec<NodeView>,
    /// Remaining groups, if any.
    pub others: Option<OthersBucket>,
    /// Distinct-row totals.
    pub totals: Totals,
    /// Non-empty groups before the top-N cut.
    pub group_count: u32,
    /// `true` on the label axis: the sum of the nodes may exceed the totals.
    pub multi_membership: bool,
    /// Model time in microseconds; 0 on wasm.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub elapsed_us: u64,
}

/// Per-year histogram bucket.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct YearBucket {
    /// Calendar year.
    pub year: u16,
    /// Messages that year.
    pub count: u32,
    /// Bytes that year.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub bytes: u64,
}

/// Count and bytes of one attachment kind.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct AttachStat {
    /// Attachment parts of this kind.
    pub count: u32,
    /// Their decoded bytes.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub bytes: u64,
}

/// Attachment split of a node.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct AttachmentSplit {
    /// Rows whose attachment data is known.
    pub scanned: u32,
    /// Rows with at least one attachment.
    pub with_attachments: u32,
    /// PDF parts.
    pub pdf: AttachStat,
    /// Image parts.
    pub images: AttachStat,
    /// Archive parts.
    pub archives: AttachStat,
    /// Other parts.
    pub other: AttachStat,
}

/// Detail of one node of a level.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct NodeDetail {
    /// The node itself.
    pub node: NodeView,
    /// Node surface over level surface, `0..=1`.
    pub share_of_level: f64,
    /// Year of the first message (0 when empty).
    pub first_year: u16,
    /// Year of the last message (0 when empty).
    pub last_year: u16,
    /// Contiguous `firstYear..=lastYear`, zero buckets included.
    pub per_year: Vec<YearBucket>,
    /// Up to 5 senders; empty for sender and message nodes.
    pub top_senders: Vec<NodeView>,
    /// Attachment split.
    pub attachments: AttachmentSplit,
}

/// Global model statistics.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct ModelStats {
    /// Rows, tombstones included.
    pub rows: u32,
    /// Rows without tombstone.
    pub live_rows: u32,
    /// Bytes of live rows.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub bytes: u64,
    /// Unread live rows.
    pub unread: u32,
    /// Address pool size.
    pub addresses: u32,
    /// Domain pool size.
    pub domains: u32,
    /// Host pool size.
    pub hosts: u32,
    /// Label pool size.
    pub labels: u32,
    /// Label-set count.
    pub label_sets: u32,
    /// Distinct mailbox ids among live rows.
    pub sources: u32,
    /// Current generation.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub generation: u64,
}

/// The fixed tile palette and ink colors (the only channel of these constants to the UI, spec 6).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct Palette {
    /// The 11 domain colors, `#rrggbb`, in palette order.
    pub colors: Vec<String>,
    /// The `others` tile color.
    pub others: String,
    /// The color of id 0 (unknown).
    pub unknown: String,
    /// Ink of the tile text.
    pub ink: String,
    /// Alpha of the secondary ink (second line of a tile).
    pub ink_secondary_alpha: f64,
}

/// Which backend produced the data.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts", rename = "BackendMode")
)]
pub enum Mode {
    /// The Tauri desktop shell.
    Tauri,
    /// The browser (wasm in a Web Worker).
    Wasm,
}

/// What `init` returns: where the data comes from and the constants the UI needs.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct BackendInfo {
    /// Transport.
    pub mode: Mode,
    /// Bridge crate version.
    pub version: String,
    /// Origin of the data.
    pub source: SourceInfo,
    /// Model statistics at load time.
    pub stats: ModelStats,
    /// Accounts (exactly one in step 2).
    pub accounts: Vec<AccountInfo>,
    /// The tile palette.
    pub palette: Palette,
    /// Load time in milliseconds; 0 on wasm (the frontend measures it).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub load_ms: u64,
}
