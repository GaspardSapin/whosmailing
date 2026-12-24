//! Attachment summaries (spec §1.4): a sparse table keyed by row id, holding
//! per-kind counts and decoded byte sizes. Only rows with `HAS_ATTACHMENT` have an entry.

use hashbrown::HashMap;

use crate::model::ModelError;

/// Attachment category; the discriminant indexes [`AttachSummary`] arrays.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum AttachKind {
    /// `application/pdf`.
    Pdf = 0,
    /// `image/*`.
    Image = 1,
    /// zip / 7z / rar / gzip / tar / bzip2 / xz.
    Archive = 2,
    /// Anything else.
    Other = 3,
}

impl AttachKind {
    /// All kinds in index order.
    pub const ALL: [AttachKind; 4] = [Self::Pdf, Self::Image, Self::Archive, Self::Other];

    /// Index into [`AttachSummary`] arrays (`0..4`).
    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Classifies a part by media type first, and by extension only when the media type is generic
    /// (spec 06 section 7, decision D8).
    ///
    /// Inputs: `media`, `type/subtype` in any case (parameters after `;` are ignored, surrounding spaces are
    /// trimmed), and `ext`, the file extension without the dot (any case, may be empty). Output: the kind. Total:
    /// it never fails and never allocates. An `image/png` named `scan.pdf` is an image; `application/zip` named
    /// `x.docx` is an archive; `application/octet-stream` named `x.pdf` is a PDF.
    pub fn classify_part(media: &str, ext: &str) -> Self {
        let media = media_base(media);
        if let Some(kind) = Self::from_media(media) {
            return kind;
        }
        if media.is_empty() || in_table(&GENERIC_MEDIA, media) {
            return Self::from_ext(ext);
        }
        Self::Other
    }

    /// The kind a non-generic media type names, `None` when the media type says nothing (it then is `Other`,
    /// or generic and decided by the extension).
    fn from_media(media: &str) -> Option<Self> {
        if in_table(&PDF_MEDIA, media) {
            Some(Self::Pdf)
        } else if has_prefix_ignore_case(media, IMAGE_MEDIA_PREFIX) {
            Some(Self::Image)
        } else if in_table(&ARCHIVE_MEDIA, media) {
            Some(Self::Archive)
        } else {
            None
        }
    }

    /// The kind an extension names; `Other` for an unknown or empty one.
    fn from_ext(ext: &str) -> Self {
        if in_table(&PDF_EXT, ext) {
            Self::Pdf
        } else if in_table(&IMAGE_EXT, ext) {
            Self::Image
        } else if in_table(&ARCHIVE_EXT, ext) {
            Self::Archive
        } else {
            Self::Other
        }
    }

    /// Classifies a MIME part from its media type and file name (spec §1.4 mapping). Since step 6 the media
    /// type comes first (a wrapper over [`AttachKind::classify_part`]).
    ///
    /// Inputs: `mime` such as `application/pdf` (any case, parameters allowed) and the
    /// file name (may be empty); the extension is the text after the last `.`. Output: the kind; never fails.
    pub fn classify(mime: &str, filename: &str) -> Self {
        let ext = filename.rsplit_once('.').map_or("", |(_, e)| e);
        Self::classify_part(mime, ext)
    }
}

/// Media types of PDF documents (exact, compared without case, parameters stripped).
const PDF_MEDIA: [&str; 6] = [
    "application/pdf",
    "application/x-pdf",
    "application/acrobat",
    "applications/vnd.pdf",
    "text/pdf",
    "text/x-pdf",
];
/// Every media type starting with this is an image (`image/svg+xml` and `image/vnd.*` included).
const IMAGE_MEDIA_PREFIX: &str = "image/";
/// Media types of archives and compressed files.
const ARCHIVE_MEDIA: [&str; 16] = [
    "application/zip",
    "application/x-zip",
    "application/x-zip-compressed",
    "application/x-7z-compressed",
    "application/x-rar-compressed",
    "application/vnd.rar",
    "application/gzip",
    "application/x-gzip",
    "application/x-gtar",
    "application/x-tar",
    "application/x-tar-gz",
    "application/x-bzip",
    "application/x-bzip2",
    "application/x-xz",
    "application/x-compressed",
    "application/zstd",
];
/// Media types that say nothing about the content: the extension decides (the empty string counts as generic
/// too).
pub const GENERIC_MEDIA: [&str; 7] = [
    "application/octet-stream",
    "binary/octet-stream",
    "application/x-download",
    "application/download",
    "application/force-download",
    "application/unknown",
    "application/x-unknown",
];
/// Extensions of PDF documents (lower case, no dot), used for a generic media type only.
const PDF_EXT: [&str; 1] = ["pdf"];
/// Extensions of images, used for a generic media type only.
const IMAGE_EXT: [&str; 14] = [
    "png", "jpg", "jpeg", "jpe", "gif", "webp", "heic", "heif", "bmp", "tif", "tiff", "svg",
    "avif", "ico",
];
/// Extensions of archives, used for a generic media type only.
const ARCHIVE_EXT: [&str; 11] = [
    "zip", "7z", "rar", "gz", "tgz", "tar", "bz2", "tbz2", "xz", "txz", "zst",
];

/// The `type/subtype` of a Content-Type value: parameters (after the first `;`) dropped, spaces trimmed.
fn media_base(media: &str) -> &str {
    media.split(';').next().unwrap_or("").trim()
}

/// `true` when `value` equals one entry of `table`, ignoring ASCII case.
fn in_table(table: &[&str], value: &str) -> bool {
    table.iter().any(|e| e.eq_ignore_ascii_case(value))
}

/// `true` when `value` starts with `prefix`, ignoring ASCII case (never splits a character).
fn has_prefix_ignore_case(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
}

/// Per-kind attachment counts (saturating at 255) and decoded bytes (saturating).
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AttachSummary {
    /// Number of parts per kind, indexed by [`AttachKind::index`].
    pub count: [u8; 4],
    /// Decoded bytes per kind, indexed by [`AttachKind::index`].
    pub bytes: [u32; 4],
}

impl AttachSummary {
    /// Adds one part of `kind` with `bytes` decoded bytes (saturating).
    pub fn add(&mut self, kind: AttachKind, bytes: u32) {
        let i = kind.index();
        self.count[i] = self.count[i].saturating_add(1);
        self.bytes[i] = self.bytes[i].saturating_add(bytes);
    }

    /// Total part count over all kinds.
    pub fn total_count(&self) -> u32 {
        self.count.iter().map(|&c| u32::from(c)).sum()
    }

    /// Total decoded bytes over all kinds.
    pub fn total_bytes(&self) -> u64 {
        self.bytes.iter().map(|&b| u64::from(b)).sum()
    }

    /// Returns `true` when no part is recorded.
    pub fn is_empty(&self) -> bool {
        self.count == [0; 4]
    }
}

/// Sparse map row id → [`AttachSummary`].
///
/// Entries are kept in insertion order (`rows`/`data` parallel vectors) so that
/// iteration is deterministic; `slot` maps a row to its position.
#[derive(Clone, Default, Debug)]
pub struct AttachTable {
    slot: HashMap<u32, u32>,
    rows: Vec<u32>,
    data: Vec<AttachSummary>,
}

impl AttachTable {
    /// Creates an empty table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an empty table with room for `n` entries.
    pub fn with_capacity(n: usize) -> Self {
        Self {
            slot: HashMap::with_capacity(n),
            rows: Vec::with_capacity(n),
            data: Vec::with_capacity(n),
        }
    }

    /// Makes room for one more entry without aborting: afterwards one `insert`
    /// cannot allocate (G6).
    pub(crate) fn try_reserve_one(&mut self) -> Result<(), ModelError> {
        self.rows.try_reserve(1)?;
        self.data.try_reserve(1)?;
        self.slot
            .try_reserve(1)
            .map_err(|_| ModelError::OutOfMemory)
    }

    /// Inserts or replaces the summary of `row`.
    pub fn insert(&mut self, row: u32, s: AttachSummary) {
        if let Some(&i) = self.slot.get(&row) {
            self.data[i as usize] = s;
            return;
        }
        let i = self.data.len() as u32;
        self.slot.insert(row, i);
        self.rows.push(row);
        self.data.push(s);
    }

    /// Removes every entry.
    pub(crate) fn clear(&mut self) {
        self.slot.clear();
        self.rows.clear();
        self.data.clear();
    }

    /// Removes the entry of `row`; returns it if present.
    pub fn remove(&mut self, row: u32) -> Option<AttachSummary> {
        let i = self.slot.remove(&row)? as usize;
        let s = self.data.swap_remove(i);
        self.rows.swap_remove(i);
        if let Some(&moved) = self.rows.get(i) {
            self.slot.insert(moved, i as u32);
        }
        Some(s)
    }

    /// Returns the summary of `row`, if any.
    #[inline]
    pub fn get(&self, row: u32) -> Option<&AttachSummary> {
        self.slot.get(&row).map(|&i| &self.data[i as usize])
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// Returns `true` when the table is empty.
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Iterates `(row, summary)` in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (u32, &AttachSummary)> + '_ {
        self.rows.iter().copied().zip(self.data.iter())
    }

    /// Applies a compaction map (`old row → new row`, `u32::MAX` = removed).
    pub(crate) fn remap(&mut self, old_to_new: &[u32]) {
        let mut rows = Vec::with_capacity(self.rows.len());
        let mut data = Vec::with_capacity(self.data.len());
        for (&r, &s) in self.rows.iter().zip(self.data.iter()) {
            match old_to_new.get(r as usize) {
                Some(&n) if n != u32::MAX => {
                    rows.push(n);
                    data.push(s);
                }
                _ => {}
            }
        }
        self.slot = rows
            .iter()
            .enumerate()
            .map(|(i, &r)| (r, i as u32))
            .collect();
        self.rows = rows;
        self.data = data;
    }

    /// Approximate heap bytes used.
    pub fn heap_bytes(&self) -> usize {
        self.slot.capacity() * 9 + self.rows.capacity() * 4 + self.data.capacity() * 20
    }
}

impl PartialEq for AttachTable {
    /// Equal when both map the same rows to the same summaries (order-insensitive).
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().all(|(r, s)| other.get(r) == Some(s))
    }
}

impl Eq for AttachTable {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_kinds() {
        assert_eq!(AttachKind::classify("application/pdf", ""), AttachKind::Pdf);
        assert_eq!(
            AttachKind::classify("IMAGE/PNG; name=x", ""),
            AttachKind::Image
        );
        assert_eq!(
            AttachKind::classify("application/zip", ""),
            AttachKind::Archive
        );
        assert_eq!(
            AttachKind::classify("application/octet-stream", "a.tar.gz"),
            AttachKind::Archive
        );
        assert_eq!(
            AttachKind::classify("application/octet-stream", "scan.PDF"),
            AttachKind::Pdf
        );
        assert_eq!(
            AttachKind::classify("text/plain", "x.txt"),
            AttachKind::Other
        );
    }

    #[test]
    fn summary_saturates() {
        let mut s = AttachSummary::default();
        assert!(s.is_empty());
        for _ in 0..300 {
            s.add(AttachKind::Pdf, u32::MAX / 2);
        }
        assert_eq!(s.count[0], 255);
        assert_eq!(s.bytes[0], u32::MAX);
        s.add(AttachKind::Image, 10);
        assert_eq!(s.total_count(), 256);
        assert_eq!(s.total_bytes(), u64::from(u32::MAX) + 10);
    }

    #[test]
    fn table_insert_remove_remap() {
        let mut t = AttachTable::new();
        let mut a = AttachSummary::default();
        a.add(AttachKind::Pdf, 5);
        let mut b = AttachSummary::default();
        b.add(AttachKind::Other, 7);
        t.insert(3, a);
        t.insert(8, b);
        t.insert(10, a);
        t.insert(3, b);
        assert_eq!(t.get(3), Some(&b));
        assert_eq!(t.remove(3), Some(b));
        assert_eq!(t.get(3), None);
        assert_eq!(t.get(10), Some(&a));
        assert_eq!(t.len(), 2);
        let mut map = vec![u32::MAX; 11];
        map[10] = 4;
        t.remap(&map);
        assert_eq!(t.len(), 1);
        assert_eq!(t.get(4), Some(&a));
    }

    #[test]
    fn try_reserve_one_then_insert() {
        let mut t = AttachTable::new();
        for row in 0..50u32 {
            t.try_reserve_one().unwrap();
            let mut s = AttachSummary::default();
            s.add(AttachKind::Pdf, row);
            t.insert(row, s);
        }
        assert_eq!(t.len(), 50);
        assert_eq!(t.get(7).map(|s| s.bytes[0]), Some(7));
    }
}
