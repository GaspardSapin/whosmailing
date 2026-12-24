//! `Model`: the façade owning columns, dictionaries, attachment table and the
//! optional UID index (spec §1, §2.2). Queries live in [`crate::query`].

use core::ops::Range;

use crate::attach::{AttachSummary, AttachTable};
use crate::columns::{Columns, Row};
use crate::dates::MAX_DAY;
use crate::dict::{Dictionaries, PartyInput};
use crate::flags::Flags;
use crate::uid_index::{self, MAX_TAIL, UidIndex};

/// Which dictionary an id refers to (for [`ModelError::UnknownId`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum IdKind {
    /// Address pool.
    Address,
    /// Display-name pool.
    Name,
    /// Host pool.
    Host,
    /// Registrable-domain pool.
    Domain,
    /// User-label pool.
    Label,
    /// Label-set table.
    LabelSet,
}

impl core::fmt::Display for IdKind {
    /// Writes the lowercase kind name.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            IdKind::Address => "address",
            IdKind::Name => "name",
            IdKind::Host => "host",
            IdKind::Domain => "domain",
            IdKind::Label => "label",
            IdKind::LabelSet => "label set",
        })
    }
}

/// Errors of the mutation API (bad row ids or dictionary ids from the caller).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ModelError {
    /// `row` is not a row of the current generation.
    #[error("row {row} out of range (model has {rows} rows)")]
    RowOutOfRange {
        /// Offending row id.
        row: u32,
        /// Current row count.
        rows: u32,
    },
    /// A dictionary id does not exist.
    #[error("unknown {kind} id {id} (pool has {len} entries)")]
    UnknownId {
        /// Dictionary the id refers to.
        kind: IdKind,
        /// Offending id.
        id: u32,
        /// Current pool length.
        len: u32,
    },
    /// A dictionary cannot take one more entry: its text would exceed 4 GiB or it
    /// would hold more than 2^32 entries (ids and offsets are `u32`).
    #[error("the {kind} dictionary is full (more than 4 GiB of text or 2^32 entries)")]
    PoolFull {
        /// Dictionary that is full.
        kind: IdKind,
    },
    /// An allocation failed (fallible reserve of the columns or dictionaries).
    #[error("out of memory")]
    OutOfMemory,
}

impl From<std::collections::TryReserveError> for ModelError {
    fn from(_: std::collections::TryReserveError) -> Self {
        Self::OutOfMemory
    }
}

/// One message to append (scan, sync, tests). Strings are borrowed; ids are
/// interned by [`Model::append`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct MessageInput<'a> {
    /// Mailbox id (`mailboxes.id` in SQLite).
    pub src: u16,
    /// IMAP UID.
    pub uid: u32,
    /// `X-GM-MSGID` (0 if unknown).
    pub gm_msgid: u64,
    /// `RFC822.SIZE` in bytes.
    pub size: u32,
    /// UTC day number (see [`crate::dates::day_from_unix_secs`]); clamped to `MAX_DAY`.
    pub day: u32,
    /// Flags (`TOMBSTONE` is cleared on append).
    pub flags: Flags,
    /// User label names; `\Inbox` → `Inbox`, other `\…` system labels are skipped
    /// (see [`Dictionaries::intern_label_names`]).
    pub labels: &'a [&'a str],
    /// The party (§1.6); `None` = unknown (id 0).
    pub party: Option<PartyInput<'a>>,
}

/// One row with ids already interned (store reload). `domain`/`host` are derived
/// from `party` by [`Model::push_raw`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct RawRow {
    /// Mailbox id.
    pub src: u16,
    /// IMAP UID.
    pub uid: u32,
    /// `X-GM-MSGID`.
    pub gm_msgid: u64,
    /// `RFC822.SIZE`.
    pub size: u32,
    /// UTC day number (clamped to `MAX_DAY`).
    pub day: u32,
    /// Flags.
    pub flags: Flags,
    /// Label-set id.
    pub label_set: u32,
    /// Party address id.
    pub party: u32,
}

/// In-memory mailbox metadata: columns + dictionaries + attachments.
///
/// `Send + Sync`, no interior mutability: share it as `Arc<RwLock<Model>>`.
/// Row ids are valid only within one [`Model::generation`].
#[derive(Clone, Default)]
pub struct Model {
    pub(crate) cols: Columns,
    pub(crate) dict: Dictionaries,
    pub(crate) attach: AttachTable,
    pub(crate) uid_index: Option<UidIndex>,
    pub(crate) generation: u64,
    label_scratch: Vec<u32>,
}

impl Model {
    /// Creates an empty model (generation 0).
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an empty model with exact room for `rows` rows (no doubling later).
    pub fn with_capacity(rows: usize) -> Self {
        Self {
            cols: Columns::with_capacity(rows),
            ..Self::default()
        }
    }

    /// Reserves exact room for `additional` more rows (call with IMAP `EXISTS`
    /// before a scan: avoids transient doubling, fragile point 6).
    pub fn reserve(&mut self, additional: usize) {
        self.cols.reserve(additional);
    }

    /// Fallible [`Model::with_capacity`]: exact room for `rows` rows, or
    /// [`ModelError::OutOfMemory`] instead of an abort (G6: `rows` may come from a file).
    ///
    /// # Errors
    /// [`ModelError::OutOfMemory`] (also when `rows * 40` bytes overflow).
    pub fn try_with_capacity(rows: usize) -> Result<Self, ModelError> {
        let mut m = Self::default();
        m.try_reserve_exact(rows)?;
        Ok(m)
    }

    /// Fallible [`Model::reserve`]: exact room for `additional` more rows.
    ///
    /// # Errors
    /// [`ModelError::OutOfMemory`]; the model is unchanged apart from capacity.
    pub fn try_reserve_exact(&mut self, additional: usize) -> Result<(), ModelError> {
        self.cols.try_reserve_exact(additional)
    }

    /// Like [`Model::try_reserve_exact`] but with the allocator's growth policy
    /// (capacity may double): call it every few thousand pushes so that the pushes
    /// in between never allocate (the store reload does, G6).
    ///
    /// # Errors
    /// [`ModelError::OutOfMemory`].
    pub fn try_reserve(&mut self, additional: usize) -> Result<(), ModelError> {
        self.cols.try_reserve(additional)
    }

    /// Dictionaries (read-only).
    pub fn dict(&self) -> &Dictionaries {
        &self.dict
    }

    /// Dictionaries (mutable): store reload pushes entries in id order.
    pub fn dict_mut(&mut self) -> &mut Dictionaries {
        &mut self.dict
    }

    /// Columns (read-only slices for the store and benches).
    pub fn columns(&self) -> &Columns {
        &self.cols
    }

    /// Attachment table (read-only, for the store).
    pub fn attachment_table(&self) -> &AttachTable {
        &self.attach
    }

    /// Number of rows (tombstones included).
    pub fn len(&self) -> u32 {
        self.cols.len()
    }

    /// Returns `true` when the model has no row.
    pub fn is_empty(&self) -> bool {
        self.cols.is_empty()
    }

    /// Current generation; incremented by every [`Model::compact`].
    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn push_row(&mut self, row: Row) -> u32 {
        let id = self.cols.push(row);
        if let Some(idx) = &mut self.uid_index {
            idx.on_push(&self.cols);
            if idx.tail_len(&self.cols) > MAX_TAIL {
                self.uid_index = Some(UidIndex::build(&self.cols));
            }
        }
        id
    }

    /// Appends messages, interning their party and labels.
    ///
    /// Output: the range of new row ids. `day` is clamped to `MAX_DAY`, `TOMBSTONE`
    /// is cleared. No per-message heap allocation (one reused label buffer).
    ///
    /// # Panics
    /// If the model would exceed `u32::MAX` rows (≈160 GB of columns).
    pub fn append(&mut self, msgs: &[MessageInput<'_>]) -> Range<u32> {
        let start = self.len();
        assert!(
            u32::try_from(start as usize + msgs.len()).is_ok(),
            "Model::append: more than u32::MAX rows"
        );
        self.cols.reserve(msgs.len());
        let mut scratch = core::mem::take(&mut self.label_scratch);
        for m in msgs {
            let party = m.party.map_or(0, |p| self.dict.intern_party(&p));
            let labels = self.dict.intern_label_names(m.labels, &mut scratch);
            self.push_row(Row {
                uid: m.uid,
                gm_msgid: m.gm_msgid,
                src: m.src,
                flags: m.flags.0 & !Flags::TOMBSTONE,
                size: m.size,
                day: m.day.min(MAX_DAY),
                sender: party,
                domain: self.dict.addr_domain(party),
                host: self.dict.addr_host(party),
                labels,
            });
        }
        self.label_scratch = scratch;
        start..self.len()
    }

    /// Appends one row whose ids are already interned (store reload).
    ///
    /// `domain`/`host` are derived from the party's side tables; `day` is clamped.
    ///
    /// # Errors
    /// [`ModelError::UnknownId`] when `party` or `label_set` does not exist.
    pub fn push_raw(&mut self, row: RawRow) -> Result<u32, ModelError> {
        let addrs = self.dict.addresses().len();
        if row.party >= addrs {
            return Err(ModelError::UnknownId {
                kind: IdKind::Address,
                id: row.party,
                len: addrs,
            });
        }
        let sets = self.dict.label_sets().len();
        if row.label_set >= sets {
            return Err(ModelError::UnknownId {
                kind: IdKind::LabelSet,
                id: row.label_set,
                len: sets,
            });
        }
        Ok(self.push_row(Row {
            uid: row.uid,
            gm_msgid: row.gm_msgid,
            src: row.src,
            flags: row.flags.0,
            size: row.size,
            day: row.day.min(MAX_DAY),
            sender: row.party,
            domain: self.dict.addr_domain(row.party),
            host: self.dict.addr_host(row.party),
            labels: row.label_set,
        }))
    }

    fn check_row(&self, row: u32) -> Result<usize, ModelError> {
        if row < self.len() {
            Ok(row as usize)
        } else {
            Err(ModelError::RowOutOfRange {
                row,
                rows: self.len(),
            })
        }
    }

    /// Sets then clears flag bits on `row` (`flags = (flags | set) & !clear`).
    ///
    /// # Errors
    /// [`ModelError::RowOutOfRange`] for a bad row id.
    pub fn set_flags(&mut self, row: u32, set: u16, clear: u16) -> Result<(), ModelError> {
        let i = self.check_row(row)?;
        self.cols.flags[i] = (self.cols.flags[i] | set) & !clear;
        Ok(())
    }

    /// Replaces the label set of `row` from label names (same rules as `append`).
    ///
    /// # Errors
    /// [`ModelError::RowOutOfRange`] for a bad row id.
    pub fn set_label_set(&mut self, row: u32, labels: &[&str]) -> Result<(), ModelError> {
        let i = self.check_row(row)?;
        let mut scratch = core::mem::take(&mut self.label_scratch);
        self.cols.labels[i] = self.dict.intern_label_names(labels, &mut scratch);
        self.label_scratch = scratch;
        Ok(())
    }

    /// Records the attachment summary of `row` and sets `ATTACH_SCANNED`.
    ///
    /// A non-empty summary also sets `HAS_ATTACHMENT` and stores the entry; an empty
    /// one clears `HAS_ATTACHMENT` and removes any entry (only rows with
    /// `HAS_ATTACHMENT` have an entry).
    ///
    /// # Errors
    /// [`ModelError::RowOutOfRange`] for a bad row id.
    pub fn set_attachments(&mut self, row: u32, s: AttachSummary) -> Result<(), ModelError> {
        let i = self.check_row(row)?;
        if s.is_empty() {
            self.attach.remove(row);
            self.cols.flags[i] =
                (self.cols.flags[i] | Flags::ATTACH_SCANNED) & !Flags::HAS_ATTACHMENT;
        } else {
            self.attach.insert(row, s);
            self.cols.flags[i] |= Flags::HAS_ATTACHMENT | Flags::ATTACH_SCANNED;
        }
        Ok(())
    }

    /// Like [`Model::set_attachments`] but the table grows fallibly (G6).
    ///
    /// # Errors
    /// [`ModelError::RowOutOfRange`] for a bad row id; [`ModelError::OutOfMemory`].
    pub fn try_set_attachments(&mut self, row: u32, s: AttachSummary) -> Result<(), ModelError> {
        self.check_row(row)?;
        if !s.is_empty() {
            self.attach.try_reserve_one()?;
        }
        self.set_attachments(row, s)
    }

    /// Forgets every attachment result (spec 06 D15, `--rescan`): clears `HAS_ATTACHMENT` and `ATTACH_SCANNED`
    /// of every row, tombstones included, and empties the attachment table. No other flag bit changes.
    pub fn reset_attachments(&mut self) {
        let mask = !(Flags::HAS_ATTACHMENT | Flags::ATTACH_SCANNED);
        for f in &mut self.cols.flags {
            *f &= mask;
        }
        self.attach.clear();
    }

    /// Attachment summary of `row` (`None` when absent or out of range).
    pub fn attachments(&self, row: u32) -> Option<&AttachSummary> {
        self.attach.get(row)
    }

    /// Marks `row` as gone server-side (`TOMBSTONE`): excluded from every query,
    /// removed by the next [`Model::compact`].
    ///
    /// # Errors
    /// [`ModelError::RowOutOfRange`] for a bad row id.
    pub fn tombstone(&mut self, row: u32) -> Result<(), ModelError> {
        self.set_flags(row, Flags::TOMBSTONE, 0)
    }

    /// Number of rows currently flagged `TOMBSTONE`.
    pub fn tombstones(&self) -> u32 {
        self.cols
            .flags
            .iter()
            .filter(|&&f| f & Flags::TOMBSTONE != 0)
            .count() as u32
    }

    /// Builds (or rebuilds) the `(src, uid) → row` index (≈ tens of ms at 1M rows;
    /// no allocation when rows are already in `(src, uid)` order).
    pub fn build_uid_index(&mut self) {
        self.uid_index = Some(UidIndex::build(&self.cols));
    }

    /// Drops the UID index and frees its memory.
    pub fn drop_uid_index(&mut self) {
        self.uid_index = None;
    }

    /// Returns `true` while a UID index is built.
    pub fn has_uid_index(&self) -> bool {
        self.uid_index.is_some()
    }

    /// Finds the row of `(src, uid)`, preferring a live row over a tombstoned one.
    ///
    /// Uses the UID index when built (binary search + short tail scan), a linear
    /// scan otherwise. Output: `None` when absent.
    pub fn find_row(&self, src: u16, uid: u32) -> Option<u32> {
        match &self.uid_index {
            Some(idx) => idx.find(&self.cols, src, uid),
            None => uid_index::find_linear(&self.cols, src, uid),
        }
    }

    /// Removes tombstoned rows, keeping order, and increments the generation.
    ///
    /// Output: `old row → new row` map (`u32::MAX` = removed). Attachment entries
    /// are remapped; a built UID index is rebuilt.
    pub fn compact(&mut self) -> Vec<u32> {
        let map = self.cols.compact();
        self.attach.remap(&map);
        if self.uid_index.is_some() {
            self.uid_index = Some(UidIndex::build(&self.cols));
        }
        self.generation += 1;
        map
    }

    /// Approximate heap bytes held by the model (columns, dictionaries,
    /// attachments, UID index).
    pub fn heap_bytes(&self) -> usize {
        self.cols.heap_bytes()
            + self.dict.heap_bytes()
            + self.attach.heap_bytes()
            + self.uid_index.as_ref().map_or(0, UidIndex::heap_bytes)
    }
}

impl PartialEq for Model {
    /// Equal when columns, dictionaries, attachments and generation are equal
    /// (the UID index is a cache and is ignored).
    fn eq(&self, other: &Self) -> bool {
        self.generation == other.generation
            && self.cols == other.cols
            && self.dict == other.dict
            && self.attach == other.attach
    }
}

impl core::fmt::Debug for Model {
    /// Prints sizes only.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Model")
            .field("rows", &self.len())
            .field("generation", &self.generation)
            .field("addresses", &self.dict.addresses().len())
            .field("domains", &self.dict.domains().len())
            .field("attachments", &self.attach.len())
            .finish()
    }
}
