//! `StrPool`: an append-only string interner (spec §1.2).
//!
//! All strings live concatenated in one `String` arena; `ends[i]` is the end
//! offset of string `i`. The hash table stores ids only (the key bytes are stored
//! once, in the arena). Id `0` is always the empty string.

use core::hash::BuildHasher;
use hashbrown::{DefaultHashBuilder, HashTable};

/// Why a pool could not take one more entry (see [`StrPool::try_intern`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum InternError {
    /// The pool is full: its arena would exceed 4 GiB or it would hold more than
    /// 2^32 entries (ids and end offsets are `u32`).
    #[error("pool is full (more than 4 GiB of text or 2^32 entries)")]
    Full,
    /// The allocator refused to grow the pool.
    #[error("out of memory")]
    OutOfMemory,
}

/// Append-only string interner with dense `u32` ids; id 0 = `""`.
#[derive(Clone)]
pub struct StrPool {
    arena: String,
    ends: Vec<u32>,
    index: HashTable<u32>,
    hasher: DefaultHashBuilder,
}

/// Returns string `id` from an arena/ends pair, or `None` when out of range.
#[inline]
fn slice_of<'a>(arena: &'a str, ends: &[u32], id: u32) -> Option<&'a str> {
    let i = id as usize;
    let end = *ends.get(i)? as usize;
    let start = if i == 0 { 0 } else { ends[i - 1] as usize };
    arena.get(start..end)
}

impl StrPool {
    /// Creates a pool holding only the empty string (id 0).
    pub fn new() -> Self {
        Self::with_capacity(1, 0)
    }

    /// Creates a pool with room for `strings` entries totalling `bytes` bytes
    /// (avoids reallocation during a store reload). Id 0 = `""` is pre-inserted.
    pub fn with_capacity(strings: usize, bytes: usize) -> Self {
        let mut pool = Self {
            arena: String::with_capacity(bytes),
            ends: Vec::with_capacity(strings.max(1)),
            index: HashTable::with_capacity(strings.max(1)),
            hasher: DefaultHashBuilder::default(),
        };
        pool.intern("");
        pool
    }

    /// Interns `s` and returns its id (existing id when already present).
    ///
    /// # Panics
    /// When the arena would exceed 4 GiB, past 2^32 strings, or when memory runs
    /// out (unreachable for mailbox data). Untrusted input must go through
    /// [`StrPool::try_intern`] instead.
    pub fn intern(&mut self, s: &str) -> u32 {
        match self.try_intern(s) {
            Ok(id) => id,
            Err(e) => panic!("StrPool: {e}"),
        }
    }

    /// Interns `s` like [`StrPool::intern`], but reports a full or unallocatable
    /// pool as an error instead of panicking (or aborting): the pool is left
    /// unchanged. For data read from a file that is not trusted (store reload, G19).
    ///
    /// # Errors
    /// [`InternError::Full`] when the arena would exceed 4 GiB (`u32` end offsets) or
    /// the pool would hold more than 2^32 strings; [`InternError::OutOfMemory`] when
    /// the arena, the offset table or the hash table cannot grow.
    pub fn try_intern(&mut self, s: &str) -> Result<u32, InternError> {
        self.try_intern_within(s, u32::MAX as usize, u32::MAX as usize)
    }

    /// `try_intern` with explicit limits (the unit tests shrink them): the arena
    /// may end at `max_end` bytes at most, and ids go up to `max_id`.
    fn try_intern_within(
        &mut self,
        s: &str,
        max_end: usize,
        max_id: usize,
    ) -> Result<u32, InternError> {
        let Self {
            arena,
            ends,
            index,
            hasher,
        } = self;
        let hash = hasher.hash_one(s);
        if let Some(&id) = index.find(hash, |&id| slice_of(arena, ends, id) == Some(s)) {
            return Ok(id);
        }
        let end = arena.len().checked_add(s.len()).filter(|&e| e <= max_end);
        let (Some(end), true) = (end, ends.len() <= max_id) else {
            return Err(InternError::Full);
        };
        let (Ok(end), Ok(id)) = (u32::try_from(end), u32::try_from(ends.len())) else {
            return Err(InternError::Full);
        };
        // Every allocation happens here, before the pool is touched.
        arena
            .try_reserve(s.len())
            .map_err(|_| InternError::OutOfMemory)?;
        ends.try_reserve(1).map_err(|_| InternError::OutOfMemory)?;
        {
            let (arena, ends): (&str, &[u32]) = (arena, ends);
            index
                .try_reserve(1, |&k| {
                    hasher.hash_one(slice_of(arena, ends, k).unwrap_or(""))
                })
                .map_err(|_| InternError::OutOfMemory)?;
        }
        arena.push_str(s);
        ends.push(end);
        let (arena, ends): (&str, &[u32]) = (arena, ends);
        index.insert_unique(hash, id, |&k| {
            hasher.hash_one(slice_of(arena, ends, k).unwrap_or(""))
        });
        Ok(id)
    }

    /// Returns the id of `s` if it was interned, without inserting.
    pub fn lookup(&self, s: &str) -> Option<u32> {
        let hash = self.hasher.hash_one(s);
        self.index
            .find(hash, |&id| slice_of(&self.arena, &self.ends, id) == Some(s))
            .copied()
    }

    /// Returns string `id`.
    ///
    /// # Panics
    /// When `id >= self.len()` (programming error: ids come from this pool). Use
    /// [`StrPool::try_get`] for untrusted ids.
    #[inline]
    pub fn get(&self, id: u32) -> &str {
        match slice_of(&self.arena, &self.ends, id) {
            Some(s) => s,
            None => panic!(
                "StrPool::get: id {id} out of range (len {})",
                self.ends.len()
            ),
        }
    }

    /// Returns string `id`, or `None` when out of range.
    #[inline]
    pub fn try_get(&self, id: u32) -> Option<&str> {
        slice_of(&self.arena, &self.ends, id)
    }

    /// Number of strings, the pre-inserted `""` included (so always ≥ 1).
    #[inline]
    pub fn len(&self) -> u32 {
        self.ends.len() as u32
    }

    /// Returns `true` when the pool holds nothing but the pre-inserted empty string.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.ends.len() <= 1
    }

    /// Total bytes of all interned strings.
    pub fn arena_bytes(&self) -> usize {
        self.arena.len()
    }

    /// Iterates `(id, string)` in id order, id 0 included.
    pub fn iter(&self) -> impl Iterator<Item = (u32, &str)> + '_ {
        (0..self.len()).map(move |id| (id, self.get(id)))
    }

    /// Approximate heap bytes used (arena + ends + hash table).
    pub fn heap_bytes(&self) -> usize {
        self.arena.capacity()
            + self.ends.capacity() * 4
            + self.index.capacity() * (core::mem::size_of::<u32>() + 1)
    }
}

impl Default for StrPool {
    /// Same as [`StrPool::new`].
    fn default() -> Self {
        Self::new()
    }
}

impl PartialEq for StrPool {
    /// Two pools are equal when they hold the same strings with the same ids.
    fn eq(&self, other: &Self) -> bool {
        self.arena == other.arena && self.ends == other.ends
    }
}

impl Eq for StrPool {}

impl core::fmt::Debug for StrPool {
    /// Prints the size only (pools can hold hundreds of thousands of strings).
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("StrPool")
            .field("len", &self.len())
            .field("arena_bytes", &self.arena.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_string_is_id_zero() {
        let mut p = StrPool::new();
        assert_eq!(p.len(), 1);
        assert!(p.is_empty());
        assert_eq!(p.get(0), "");
        assert_eq!(p.intern(""), 0);
        assert_eq!(p.lookup(""), Some(0));
    }

    #[test]
    fn intern_dedups_and_keeps_order() {
        let mut p = StrPool::with_capacity(4, 32);
        let a = p.intern("apple.com");
        let b = p.intern("github.com");
        assert_eq!((a, b), (1, 2));
        assert_eq!(p.intern("apple.com"), 1);
        assert_eq!(p.get(2), "github.com");
        assert_eq!(p.lookup("nope"), None);
        assert_eq!(p.try_get(3), None);
        let all: Vec<_> = p.iter().collect();
        assert_eq!(all, vec![(0, ""), (1, "apple.com"), (2, "github.com")]);
    }

    #[test]
    fn unicode_strings() {
        let mut p = StrPool::new();
        let a = p.intern("élodie");
        let b = p.intern("bücher.de");
        let c = p.intern("日本語");
        assert_eq!(p.get(a), "élodie");
        assert_eq!(p.get(b), "bücher.de");
        assert_eq!(p.get(c), "日本語");
        assert_eq!(p.lookup("日本語"), Some(c));
    }

    #[test]
    #[should_panic(expected = "out of range")]
    fn get_out_of_range_panics() {
        StrPool::new().get(1);
    }

    #[test]
    fn million_interns() {
        let mut p = StrPool::new();
        let mut buf = String::new();
        for i in 0..1_000_000u32 {
            buf.clear();
            use core::fmt::Write;
            let _ = write!(buf, "user{i}@example.com");
            assert_eq!(p.intern(&buf), i + 1);
        }
        assert_eq!(p.len(), 1_000_001);
        assert_eq!(p.lookup("user999999@example.com"), Some(1_000_000));
        assert_eq!(p.get(1), "user0@example.com");
        let q = p.clone();
        assert_eq!(p, q);
    }
    #[test]
    fn try_intern_behaves_like_intern() {
        let mut a = StrPool::new();
        let mut b = StrPool::new();
        for w in ["x", "", "yy", "x", "日本", "yy"] {
            assert_eq!(a.try_intern(w), Ok(b.intern(w)));
        }
        assert_eq!(a, b);
    }

    /// G19: a pool that would outgrow its `u32` offsets reports `Full` and is
    /// left untouched; a string already present is still found.
    #[test]
    fn full_arena_is_an_error_not_a_panic() {
        let mut p = StrPool::new();
        assert_eq!(p.try_intern_within("abc", 5, usize::MAX), Ok(1));
        assert_eq!(p.try_intern_within("de", 5, usize::MAX), Ok(2));
        let (len, bytes) = (p.len(), p.arena_bytes());
        assert_eq!(
            p.try_intern_within("f", 5, usize::MAX),
            Err(InternError::Full)
        );
        assert_eq!((p.len(), p.arena_bytes()), (len, bytes));
        assert_eq!(p.lookup("f"), None);
        assert_eq!(p.try_intern_within("abc", 5, usize::MAX), Ok(1));
    }

    #[test]
    fn too_many_strings_is_an_error_not_a_panic() {
        let mut p = StrPool::new();
        assert_eq!(p.try_intern_within("a", usize::MAX, 2), Ok(1));
        assert_eq!(p.try_intern_within("b", usize::MAX, 2), Ok(2));
        assert_eq!(
            p.try_intern_within("c", usize::MAX, 2),
            Err(InternError::Full)
        );
        assert_eq!(p.len(), 3);
        assert_eq!(p.lookup("c"), None);
    }
}
