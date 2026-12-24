//! `(src, uid) → row` lookup for sync, CONDSTORE and trash (spec §1.5).
//!
//! Built on demand. Covers an indexed prefix of the rows (binary search) plus an
//! unindexed tail scanned linearly; the owner rebuilds it when the tail exceeds
//! [`MAX_TAIL`]. When rows are already in `(src, uid)` order (store reload), the
//! index is the identity permutation and allocates nothing.

use crate::columns::Columns;
use crate::flags::Flags;

/// Tail length above which the owner rebuilds the index.
pub const MAX_TAIL: u32 = 65_536;

/// Sorted permutation of row ids by `(src, uid)` over a prefix of the rows.
#[derive(Clone, Debug, Default)]
pub(crate) struct UidIndex {
    /// Row ids sorted by `(src, uid)`; empty when `rows_sorted`.
    sorted: Vec<u32>,
    /// Rows `0..indexed_len` are covered by the index.
    indexed_len: u32,
    /// Rows `0..indexed_len` are themselves in `(src, uid)` order.
    rows_sorted: bool,
}

#[inline]
fn key(c: &Columns, row: u32) -> (u16, u32) {
    (c.src[row as usize], c.uid[row as usize])
}

impl UidIndex {
    /// Builds the index over all current rows.
    pub(crate) fn build(c: &Columns) -> Self {
        let n = c.len();
        let already = (1..n as usize).all(|i| (c.src[i - 1], c.uid[i - 1]) <= (c.src[i], c.uid[i]));
        if already {
            return Self {
                sorted: Vec::new(),
                indexed_len: n,
                rows_sorted: true,
            };
        }
        let mut sorted: Vec<u32> = (0..n).collect();
        sorted.sort_unstable_by_key(|&r| (key(c, r), r));
        Self {
            sorted,
            indexed_len: n,
            rows_sorted: false,
        }
    }

    /// Number of rows not covered by the sorted prefix.
    pub(crate) fn tail_len(&self, c: &Columns) -> u32 {
        c.len().saturating_sub(self.indexed_len)
    }

    /// Notifies the index that one row was appended. Extends the identity prefix
    /// when the new row keeps the order; otherwise the row stays in the tail.
    pub(crate) fn on_push(&mut self, c: &Columns) {
        let n = c.len();
        if self.rows_sorted && self.indexed_len + 1 == n {
            let last = n - 1;
            if last == 0 || key(c, last - 1) <= key(c, last) {
                self.indexed_len = n;
            }
        }
    }

    /// Finds the row of `(src, uid)`; prefers a live row over a tombstoned one.
    pub(crate) fn find(&self, c: &Columns, src: u16, uid: u32) -> Option<u32> {
        let target = (src, uid);
        let mut fallback = None;
        let len = self.indexed_len as usize;
        let row_at = |i: usize| -> u32 {
            if self.rows_sorted {
                i as u32
            } else {
                self.sorted[i]
            }
        };
        let mut lo = 0usize;
        let mut hi = len;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if key(c, row_at(mid)) < target {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let mut i = lo;
        while i < len && key(c, row_at(i)) == target {
            let r = row_at(i);
            if c.flags[r as usize] & Flags::TOMBSTONE == 0 {
                return Some(r);
            }
            fallback.get_or_insert(r);
            i += 1;
        }
        for r in self.indexed_len..c.len() {
            if key(c, r) == target {
                if c.flags[r as usize] & Flags::TOMBSTONE == 0 {
                    return Some(r);
                }
                fallback.get_or_insert(r);
            }
        }
        fallback
    }

    /// Heap bytes used.
    pub(crate) fn heap_bytes(&self) -> usize {
        self.sorted.capacity() * 4
    }
}

/// Linear `(src, uid)` lookup without an index (live row preferred).
pub(crate) fn find_linear(c: &Columns, src: u16, uid: u32) -> Option<u32> {
    let mut fallback = None;
    for r in 0..c.len() {
        if key(c, r) == (src, uid) {
            if c.flags[r as usize] & Flags::TOMBSTONE == 0 {
                return Some(r);
            }
            fallback.get_or_insert(r);
        }
    }
    fallback
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::columns::Row;

    fn cols(keys: &[(u16, u32)]) -> Columns {
        let mut c = Columns::default();
        for &(src, uid) in keys {
            c.push(Row {
                src,
                uid,
                ..Row::default()
            });
        }
        c
    }

    #[test]
    fn identity_when_sorted() {
        let c = cols(&[(0, 1), (0, 2), (1, 1)]);
        let idx = UidIndex::build(&c);
        assert!(idx.rows_sorted);
        assert_eq!(idx.heap_bytes(), 0);
        assert_eq!(idx.find(&c, 1, 1), Some(2));
        assert_eq!(idx.find(&c, 0, 3), None);
    }

    #[test]
    fn permutation_and_tail() {
        let mut c = cols(&[(1, 5), (0, 9), (1, 2), (0, 1)]);
        let mut idx = UidIndex::build(&c);
        assert!(!idx.rows_sorted);
        assert_eq!(idx.find(&c, 0, 1), Some(3));
        assert_eq!(idx.find(&c, 1, 5), Some(0));
        c.push(Row {
            src: 2,
            uid: 1,
            ..Row::default()
        });
        idx.on_push(&c);
        assert_eq!(idx.tail_len(&c), 1);
        assert_eq!(idx.find(&c, 2, 1), Some(4));
        assert_eq!(find_linear(&c, 2, 1), Some(4));
    }

    #[test]
    fn live_row_preferred() {
        let mut c = cols(&[(0, 1), (0, 1)]);
        c.flags[0] = Flags::TOMBSTONE;
        let idx = UidIndex::build(&c);
        assert_eq!(idx.find(&c, 0, 1), Some(1));
        assert_eq!(find_linear(&c, 0, 1), Some(1));
        c.flags[1] = Flags::TOMBSTONE;
        assert_eq!(idx.find(&c, 0, 1), Some(0));
    }
}
