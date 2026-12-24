//! Public input/output types of the query API (spec §2.1).
//!
//! With feature `serde`: structs serialize in camelCase, enum variants in lowercase.

use crate::color::Color;

/// What the rectangle area of a node represents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum Surface {
    /// Sum of `RFC822.SIZE`.
    #[default]
    Size,
    /// Number of messages.
    Count,
}

/// Received / sent filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum BoxFilter {
    /// Every message.
    #[default]
    All,
    /// Messages without `SENT`.
    Received,
    /// Messages with `SENT`.
    Sent,
}

/// Read-state filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum ReadFilter {
    /// Every message.
    #[default]
    All,
    /// `SEEN` clear.
    Unread,
    /// `SEEN` set.
    Read,
}

/// Group-by axis (spec §1.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum Axis {
    /// Registrable domain of the party; key = domain id.
    Domain,
    /// Party address; key = address id.
    Sender,
    /// Single message (leaf only); key = row id, bound to a generation.
    Message,
    /// Calendar year; key = the year (e.g. 2019).
    Year,
    /// User label (multi-membership); key = label id, 0 = no user label.
    Label,
    /// Full host of the party; key = host id.
    Subdomain,
}

impl Axis {
    /// All axes.
    pub const ALL: [Axis; 6] = [
        Axis::Domain,
        Axis::Sender,
        Axis::Message,
        Axis::Year,
        Axis::Label,
        Axis::Subdomain,
    ];

    /// Lowercase axis name (`"domain"`, `"sender"`, …).
    pub const fn name(self) -> &'static str {
        match self {
            Axis::Domain => "domain",
            Axis::Sender => "sender",
            Axis::Message => "message",
            Axis::Year => "year",
            Axis::Label => "label",
            Axis::Subdomain => "subdomain",
        }
    }

    /// Parses a lowercase axis name (ASCII case-insensitive). `None` when unknown.
    pub fn from_name(s: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|a| a.name().eq_ignore_ascii_case(s.trim()))
    }
}

impl core::fmt::Display for Axis {
    /// Writes [`Axis::name`].
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.name())
    }
}

/// Selection and order of the returned nodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum SortKey {
    /// The surface metric (bytes for `Size`, count for `Count`).
    #[default]
    Surface,
    /// Message count.
    Count,
    /// Bytes.
    Bytes,
    /// Last message day.
    LastDate,
    /// Label text (byte order; Year labels sort numerically).
    Label,
}

/// One selected `(axis, key)` on the drill-down path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct PathStep {
    /// Axis of this step (must equal `group_by[depth]`).
    pub axis: Axis,
    /// Key on that axis (see [`Axis`] for its meaning).
    pub key: u32,
}

/// An aggregation request.
///
/// `group_by` is ordered, non-empty, without duplicates, `Message` only last;
/// `path[i].axis == group_by[i]` and `path.len() < group_by.len()`.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase", default))]
pub struct Query {
    /// Rectangle area metric.
    pub surface: Surface,
    /// Received / sent filter.
    #[cfg_attr(feature = "serde", serde(rename = "box"))]
    pub box_filter: BoxFilter,
    /// Read-state filter.
    pub read: ReadFilter,
    /// Mailbox ids to include; empty = all.
    pub sources: Vec<u16>,
    /// Ordered drill-down axes.
    pub group_by: Vec<Axis>,
    /// Keys already selected, one per leading axis of `group_by`.
    pub path: Vec<PathStep>,
    /// Case-insensitive substring on the current level's labels (`None`/empty = off).
    pub search: Option<String>,
    /// Maximum returned nodes, clamped to `1..=500`.
    pub limit: u32,
    /// Selection and order of returned nodes.
    pub sort: SortKey,
    /// Descending order (ties are always broken by ascending key).
    pub descending: bool,
    /// Model generation; required when a `Message` key is referenced.
    pub generation: Option<u64>,
}

impl Default for Query {
    /// Size surface, no filter, `domain → sender → message`, top 50 by surface, descending.
    fn default() -> Self {
        Self {
            surface: Surface::Size,
            box_filter: BoxFilter::All,
            read: ReadFilter::All,
            sources: Vec::new(),
            group_by: vec![Axis::Domain, Axis::Sender, Axis::Message],
            path: Vec::new(),
            search: None,
            limit: 50,
            sort: SortKey::Surface,
            descending: true,
            generation: None,
        }
    }
}

/// One displayed group (treemap rectangle).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct Node {
    /// Group key on `axis`.
    pub key: u32,
    /// Axis of the group.
    pub axis: Axis,
    /// Display text; `""` for id 0 (the UI shows a localized placeholder).
    pub label: String,
    /// Secondary text (display name, registrable domain, `YYYY-MM-DD`).
    pub sublabel: Option<String>,
    /// Messages.
    pub count: u32,
    /// Sum of sizes.
    pub bytes: u64,
    /// Unread messages.
    pub unread: u32,
    /// First message day (`u32::MAX` when the group is empty).
    pub first_day: u32,
    /// Last message day (0 when the group is empty).
    pub last_day: u32,
    /// Display color.
    pub color: Color,
    /// `true` when a next axis exists (never for `Message`).
    pub drillable: bool,
}

/// Distinct-row totals of a level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct Totals {
    /// Distinct matching rows.
    pub count: u32,
    /// Their bytes.
    pub bytes: u64,
    /// Their unread rows.
    pub unread: u32,
}

/// Groups beyond the returned top-N, summed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct OthersBucket {
    /// Number of groups folded in.
    pub groups: u32,
    /// Their messages (multi-counted on the Label axis).
    pub count: u32,
    /// Their bytes.
    pub bytes: u64,
    /// Their unread messages.
    pub unread: u32,
}

/// Result of [`crate::Model::query_level`].
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct LevelResult {
    /// Model generation the keys belong to.
    pub generation: u64,
    /// Axis of this level (`group_by[depth]`).
    pub axis: Axis,
    /// `path.len()`.
    pub depth: u32,
    /// At most `limit` nodes, ordered by `(sort, descending)`.
    pub nodes: Vec<Node>,
    /// Remaining groups, if any (not drillable).
    pub others: Option<OthersBucket>,
    /// Distinct-row totals of the level.
    pub totals: Totals,
    /// Non-empty groups before top-N.
    pub group_count: u32,
    /// `true` on the Label axis: Σ nodes may exceed totals.
    pub multi_membership: bool,
    /// Query wall time in µs (0 on wasm32).
    pub elapsed_us: u64,
}

/// Per-year histogram bucket.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct YearBucket {
    /// Calendar year.
    pub year: u16,
    /// Messages that year.
    pub count: u32,
    /// Bytes that year.
    pub bytes: u64,
}

/// Count and bytes of one attachment kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct AttachStat {
    /// Attachment parts of this kind.
    pub count: u32,
    /// Their decoded bytes.
    pub bytes: u64,
}

/// Attachment split of a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct AttachmentSplit {
    /// Rows with `ATTACH_SCANNED` (attachment data is known).
    pub scanned: u32,
    /// Rows with `HAS_ATTACHMENT`.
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

/// Result of [`crate::Model::node_detail`].
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct NodeDetail {
    /// The node itself (same numbers as in its level).
    pub node: Node,
    /// Node surface metric / level total surface metric (distinct rows), `0..=1`.
    pub share_of_level: f64,
    /// Year of the first message (0 when empty).
    pub first_year: u16,
    /// Year of the last message (0 when empty).
    pub last_year: u16,
    /// Contiguous `first_year..=last_year`, zero buckets included.
    pub per_year: Vec<YearBucket>,
    /// Up to 5 senders by surface; empty for Sender and Message nodes.
    pub top_senders: Vec<Node>,
    /// Attachment split.
    pub attachments: AttachmentSplit,
}

/// Global model statistics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct ModelStats {
    /// Rows, tombstones included.
    pub rows: u32,
    /// Rows without `TOMBSTONE`.
    pub live_rows: u32,
    /// Bytes of live rows.
    pub bytes: u64,
    /// Unread live rows.
    pub unread: u32,
    /// Address pool size (id 0 included).
    pub addresses: u32,
    /// Domain pool size (id 0 included).
    pub domains: u32,
    /// Host pool size (id 0 included).
    pub hosts: u32,
    /// Label pool size (id 0 included).
    pub labels: u32,
    /// Label-set count (empty set included).
    pub label_sets: u32,
    /// Distinct mailbox ids among live rows.
    pub sources: u32,
    /// Current generation.
    pub generation: u64,
}
