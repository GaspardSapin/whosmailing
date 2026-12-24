//! `Columns`: the struct of arrays holding one `Vec` per message field (spec §1.1).
//!
//! All vectors always have the same length; a message is a row id `u32`.
//! 40 bytes per row.

use crate::flags::Flags;
use crate::model::ModelError;

/// One row's values, column by column (used to push a row in one call).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) struct Row {
    pub uid: u32,
    pub gm_msgid: u64,
    pub src: u16,
    pub flags: u16,
    pub size: u32,
    pub day: u32,
    pub sender: u32,
    pub domain: u32,
    pub host: u32,
    pub labels: u32,
}

/// Bytes per row across all columns.
pub const BYTES_PER_ROW: usize = 4 + 8 + 2 + 2 + 4 + 4 + 4 + 4 + 4 + 4;

/// Columnar message storage. Read-only from outside the crate; mutate through
/// [`crate::Model`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Columns {
    pub(crate) uid: Vec<u32>,
    pub(crate) gm_msgid: Vec<u64>,
    pub(crate) src: Vec<u16>,
    pub(crate) flags: Vec<u16>,
    pub(crate) size: Vec<u32>,
    pub(crate) day: Vec<u32>,
    pub(crate) sender: Vec<u32>,
    pub(crate) domain: Vec<u32>,
    pub(crate) host: Vec<u32>,
    pub(crate) labels: Vec<u32>,
}

impl Columns {
    /// Creates empty columns with room for `rows` rows each.
    pub fn with_capacity(rows: usize) -> Self {
        let mut c = Self::default();
        c.reserve(rows);
        c
    }

    /// Reserves room for `additional` more rows in every column (exact, no doubling).
    pub fn reserve(&mut self, additional: usize) {
        self.uid.reserve_exact(additional);
        self.gm_msgid.reserve_exact(additional);
        self.src.reserve_exact(additional);
        self.flags.reserve_exact(additional);
        self.size.reserve_exact(additional);
        self.day.reserve_exact(additional);
        self.sender.reserve_exact(additional);
        self.domain.reserve_exact(additional);
        self.host.reserve_exact(additional);
        self.labels.reserve_exact(additional);
    }

    /// Fallible [`Columns::reserve`] (exact, no doubling).
    ///
    /// # Errors
    /// [`ModelError::OutOfMemory`] when a column cannot grow (or its byte size
    /// overflows); earlier columns keep the capacity they got.
    pub fn try_reserve_exact(&mut self, additional: usize) -> Result<(), ModelError> {
        self.uid.try_reserve_exact(additional)?;
        self.gm_msgid.try_reserve_exact(additional)?;
        self.src.try_reserve_exact(additional)?;
        self.flags.try_reserve_exact(additional)?;
        self.size.try_reserve_exact(additional)?;
        self.day.try_reserve_exact(additional)?;
        self.sender.try_reserve_exact(additional)?;
        self.domain.try_reserve_exact(additional)?;
        self.host.try_reserve_exact(additional)?;
        self.labels.try_reserve_exact(additional)?;
        Ok(())
    }

    /// Fallible reserve with the allocator's growth policy: afterwards the next
    /// `additional` pushes cannot allocate.
    ///
    /// # Errors
    /// [`ModelError::OutOfMemory`].
    pub fn try_reserve(&mut self, additional: usize) -> Result<(), ModelError> {
        self.uid.try_reserve(additional)?;
        self.gm_msgid.try_reserve(additional)?;
        self.src.try_reserve(additional)?;
        self.flags.try_reserve(additional)?;
        self.size.try_reserve(additional)?;
        self.day.try_reserve(additional)?;
        self.sender.try_reserve(additional)?;
        self.domain.try_reserve(additional)?;
        self.host.try_reserve(additional)?;
        self.labels.try_reserve(additional)?;
        Ok(())
    }

    /// Number of rows.
    #[inline]
    pub fn len(&self) -> u32 {
        self.uid.len() as u32
    }

    /// Returns `true` when there is no row.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.uid.is_empty()
    }

    /// IMAP UIDs.
    pub fn uid(&self) -> &[u32] {
        &self.uid
    }
    /// `X-GM-MSGID` values (0 = unknown).
    pub fn gm_msgid(&self) -> &[u64] {
        &self.gm_msgid
    }
    /// Mailbox ids.
    pub fn src(&self) -> &[u16] {
        &self.src
    }
    /// Raw [`Flags`] bits.
    pub fn flags(&self) -> &[u16] {
        &self.flags
    }
    /// `RFC822.SIZE` in bytes.
    pub fn size(&self) -> &[u32] {
        &self.size
    }
    /// UTC day numbers.
    pub fn day(&self) -> &[u32] {
        &self.day
    }
    /// Party address ids.
    pub fn sender(&self) -> &[u32] {
        &self.sender
    }
    /// Party registrable-domain ids (denormalized).
    pub fn domain(&self) -> &[u32] {
        &self.domain
    }
    /// Party host ids (denormalized).
    pub fn host(&self) -> &[u32] {
        &self.host
    }
    /// Label-set ids.
    pub fn labels(&self) -> &[u32] {
        &self.labels
    }

    /// Flags of `row` as a [`Flags`] value, `None` when out of range.
    pub fn flags_of(&self, row: u32) -> Option<Flags> {
        self.flags.get(row as usize).map(|&f| Flags(f))
    }

    /// Bytes reserved by the column vectors (capacity, not length).
    pub fn heap_bytes(&self) -> usize {
        self.uid.capacity() * 4
            + self.gm_msgid.capacity() * 8
            + self.src.capacity() * 2
            + self.flags.capacity() * 2
            + self.size.capacity() * 4
            + self.day.capacity() * 4
            + self.sender.capacity() * 4
            + self.domain.capacity() * 4
            + self.host.capacity() * 4
            + self.labels.capacity() * 4
    }

    /// Appends one row; returns its id.
    pub(crate) fn push(&mut self, r: Row) -> u32 {
        let id = self.len();
        self.uid.push(r.uid);
        self.gm_msgid.push(r.gm_msgid);
        self.src.push(r.src);
        self.flags.push(r.flags);
        self.size.push(r.size);
        self.day.push(r.day);
        self.sender.push(r.sender);
        self.domain.push(r.domain);
        self.host.push(r.host);
        self.labels.push(r.labels);
        id
    }

    /// Resizes every column to `len` rows (new rows zeroed).
    pub(crate) fn resize(&mut self, len: usize) {
        self.uid.resize(len, 0);
        self.gm_msgid.resize(len, 0);
        self.src.resize(len, 0);
        self.flags.resize(len, 0);
        self.size.resize(len, 0);
        self.day.resize(len, 0);
        self.sender.resize(len, 0);
        self.domain.resize(len, 0);
        self.host.resize(len, 0);
        self.labels.resize(len, 0);
    }

    /// Removes rows flagged `TOMBSTONE`, keeping order.
    ///
    /// Output: `old row → new row` map (`u32::MAX` for removed rows).
    pub(crate) fn compact(&mut self) -> Vec<u32> {
        let keep: Vec<bool> = self
            .flags
            .iter()
            .map(|&f| f & Flags::TOMBSTONE == 0)
            .collect();
        let mut next = 0u32;
        let map = keep
            .iter()
            .map(|&k| {
                if k {
                    next += 1;
                    next - 1
                } else {
                    u32::MAX
                }
            })
            .collect();
        fn retain<T>(v: &mut Vec<T>, keep: &[bool]) {
            let mut i = 0;
            v.retain(|_| {
                let k = keep[i];
                i += 1;
                k
            });
        }
        retain(&mut self.uid, &keep);
        retain(&mut self.gm_msgid, &keep);
        retain(&mut self.src, &keep);
        retain(&mut self.flags, &keep);
        retain(&mut self.size, &keep);
        retain(&mut self.day, &keep);
        retain(&mut self.sender, &keep);
        retain(&mut self.domain, &keep);
        retain(&mut self.host, &keep);
        retain(&mut self.labels, &keep);
        map
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_and_compact() {
        let mut c = Columns::with_capacity(4);
        for i in 0..5u32 {
            let flags = if i % 2 == 1 { Flags::TOMBSTONE } else { 0 };
            c.push(Row {
                uid: i + 1,
                flags,
                ..Row::default()
            });
        }
        assert_eq!(c.len(), 5);
        let map = c.compact();
        assert_eq!(map, vec![0, u32::MAX, 1, u32::MAX, 2]);
        assert_eq!(c.uid(), &[1, 3, 5]);
        assert_eq!(c.labels().len(), 3);
        assert_eq!(BYTES_PER_ROW, 40);
    }

    /// G6: an impossible reservation is an error, never an abort; a usable one
    /// leaves room for the pushes that follow.
    #[test]
    fn try_reserve_is_fallible() {
        let mut c = Columns::default();
        assert_eq!(
            c.try_reserve_exact(usize::MAX),
            Err(ModelError::OutOfMemory)
        );
        assert_eq!(c.try_reserve(usize::MAX), Err(ModelError::OutOfMemory));
        c.try_reserve_exact(10).unwrap();
        assert!(c.uid.capacity() >= 10 && c.labels.capacity() >= 10);
        c.try_reserve(100).unwrap();
        let cap = c.uid.capacity();
        assert!(cap >= 100);
        for i in 0..100 {
            c.push(Row {
                uid: i,
                ..Row::default()
            });
        }
        assert_eq!(c.uid.capacity(), cap, "no reallocation after try_reserve");
    }
}
