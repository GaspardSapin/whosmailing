//! Dictionaries (spec §1.2): five string pools, the address side tables, and the
//! interned label sets.
//!
//! Every pool reserves id 0 for "unknown / none" (the empty string). Pools are
//! append-only: ids never change, so they can double as SQLite primary keys.

use core::hash::BuildHasher;
use hashbrown::{DefaultHashBuilder, HashTable};

use crate::intern::{InternError, StrPool};
use crate::model::{IdKind, ModelError};

/// Party fields as normalized by the caller (lowercase address and hosts).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct PartyInput<'a> {
    /// Full address `local@host`, lowercase. Empty = unknown party (id 0).
    pub addr: &'a str,
    /// Display name (empty when absent). First non-empty name wins per address.
    pub name: &'a str,
    /// Full lowercase host (the "subdomain" axis).
    pub host: &'a str,
    /// Registrable domain of `host`.
    pub domain: &'a str,
}

/// Interned label sets: each set is a sorted, deduplicated list of label ids.
/// Id 0 is the empty set.
#[derive(Clone)]
pub struct LabelSets {
    members: Vec<u32>,
    ends: Vec<u32>,
    index: HashTable<u32>,
    hasher: DefaultHashBuilder,
}

#[inline]
fn set_slice<'a>(members: &'a [u32], ends: &[u32], id: u32) -> Option<&'a [u32]> {
    let i = id as usize;
    let end = *ends.get(i)? as usize;
    let start = if i == 0 { 0 } else { ends[i - 1] as usize };
    members.get(start..end)
}

impl LabelSets {
    /// Creates the table holding only the empty set (id 0).
    pub fn new() -> Self {
        let mut s = Self {
            members: Vec::new(),
            ends: Vec::new(),
            index: HashTable::new(),
            hasher: DefaultHashBuilder::default(),
        };
        s.intern_sorted(&[]);
        s
    }

    /// Sorts and deduplicates `labels` in place, then interns the set.
    ///
    /// Input: label ids in any order, duplicates allowed. Output: the set id
    /// (identical for any permutation of the same labels).
    pub fn intern_set(&mut self, labels: &mut Vec<u32>) -> u32 {
        labels.sort_unstable();
        labels.dedup();
        self.intern_sorted(labels)
    }

    /// Interns a set that is already sorted and deduplicated (not checked: an
    /// unsorted input yields a distinct, non-canonical set).
    pub fn intern_sorted(&mut self, sorted: &[u32]) -> u32 {
        let Self {
            members,
            ends,
            index,
            hasher,
        } = self;
        let hash = hasher.hash_one(sorted);
        if let Some(&id) = index.find(hash, |&id| set_slice(members, ends, id) == Some(sorted)) {
            return id;
        }
        let id = u32::try_from(ends.len()).expect("LabelSets: more than u32::MAX sets");
        members.extend_from_slice(sorted);
        ends.push(u32::try_from(members.len()).expect("LabelSets: too many members"));
        let (members, ends): (&[u32], &[u32]) = (members, ends);
        index.insert_unique(hash, id, |&k| {
            hasher.hash_one(set_slice(members, ends, k).unwrap_or(&[]))
        });
        id
    }

    /// Interns a sorted, deduplicated set like [`LabelSets::intern_sorted`], but a
    /// full or unallocatable table is an error, never a panic or an abort. The
    /// table is left unchanged on error (for store reload of untrusted data, G19).
    ///
    /// # Errors
    /// [`InternError::Full`] past 2^32 sets or 2^32 members in total;
    /// [`InternError::OutOfMemory`].
    pub fn try_intern_sorted(&mut self, sorted: &[u32]) -> Result<u32, InternError> {
        self.try_intern_sorted_within(sorted, u32::MAX as usize, u32::MAX as usize)
    }

    /// `try_intern_sorted` with explicit limits (the unit tests shrink them).
    fn try_intern_sorted_within(
        &mut self,
        sorted: &[u32],
        max_members: usize,
        max_id: usize,
    ) -> Result<u32, InternError> {
        let Self {
            members,
            ends,
            index,
            hasher,
        } = self;
        let hash = hasher.hash_one(sorted);
        if let Some(&id) = index.find(hash, |&id| set_slice(members, ends, id) == Some(sorted)) {
            return Ok(id);
        }
        let total = members
            .len()
            .checked_add(sorted.len())
            .filter(|&n| n <= max_members);
        let (Some(total), true) = (total, ends.len() <= max_id) else {
            return Err(InternError::Full);
        };
        let (Ok(id), Ok(end)) = (u32::try_from(ends.len()), u32::try_from(total)) else {
            return Err(InternError::Full);
        };
        members
            .try_reserve(sorted.len())
            .map_err(|_| InternError::OutOfMemory)?;
        ends.try_reserve(1).map_err(|_| InternError::OutOfMemory)?;
        {
            let (members, ends): (&[u32], &[u32]) = (members, ends);
            index
                .try_reserve(1, |&k| {
                    hasher.hash_one(set_slice(members, ends, k).unwrap_or(&[]))
                })
                .map_err(|_| InternError::OutOfMemory)?;
        }
        members.extend_from_slice(sorted);
        ends.push(end);
        let (members, ends): (&[u32], &[u32]) = (members, ends);
        index.insert_unique(hash, id, |&k| {
            hasher.hash_one(set_slice(members, ends, k).unwrap_or(&[]))
        });
        Ok(id)
    }

    /// Returns the id of a sorted, deduplicated set if it was interned.
    pub fn lookup(&self, sorted: &[u32]) -> Option<u32> {
        let hash = self.hasher.hash_one(sorted);
        self.index
            .find(hash, |&id| {
                set_slice(&self.members, &self.ends, id) == Some(sorted)
            })
            .copied()
    }

    /// Returns the members of set `id` (sorted label ids).
    ///
    /// # Panics
    /// When `id >= self.len()` (programming error). Use [`LabelSets::try_get`] for untrusted ids.
    #[inline]
    pub fn get(&self, id: u32) -> &[u32] {
        match set_slice(&self.members, &self.ends, id) {
            Some(s) => s,
            None => panic!(
                "LabelSets::get: id {id} out of range (len {})",
                self.ends.len()
            ),
        }
    }

    /// Returns the members of set `id`, or `None` when out of range.
    #[inline]
    pub fn try_get(&self, id: u32) -> Option<&[u32]> {
        set_slice(&self.members, &self.ends, id)
    }

    /// Returns `true` when set `id` contains `label` (false for an unknown set).
    pub fn contains(&self, id: u32, label: u32) -> bool {
        self.try_get(id)
            .is_some_and(|m| m.binary_search(&label).is_ok())
    }

    /// Number of sets, the empty set included (always ≥ 1).
    #[inline]
    pub fn len(&self) -> u32 {
        self.ends.len() as u32
    }

    /// Returns `true` when only the empty set exists.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.ends.len() <= 1
    }

    /// Iterates `(id, members)` in id order.
    pub fn iter(&self) -> impl Iterator<Item = (u32, &[u32])> + '_ {
        (0..self.len()).map(move |id| (id, self.get(id)))
    }

    /// Approximate heap bytes used.
    pub fn heap_bytes(&self) -> usize {
        (self.members.capacity() + self.ends.capacity()) * 4 + self.index.capacity() * 5
    }
}

impl Default for LabelSets {
    /// Same as [`LabelSets::new`].
    fn default() -> Self {
        Self::new()
    }
}

impl PartialEq for LabelSets {
    /// Equal when the same sets have the same ids.
    fn eq(&self, other: &Self) -> bool {
        self.members == other.members && self.ends == other.ends
    }
}

impl Eq for LabelSets {}

impl core::fmt::Debug for LabelSets {
    /// Prints the size only.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("LabelSets")
            .field("len", &self.len())
            .finish()
    }
}

/// All dictionaries of a model: pools, address side tables and label sets.
///
/// Mutate only through the methods below so the side tables stay aligned with
/// the pools (`addr_*` have one entry per address id, `host_domain` one per host id).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dictionaries {
    addresses: StrPool,
    names: StrPool,
    hosts: StrPool,
    domains: StrPool,
    labels: StrPool,
    label_sets: LabelSets,
    addr_name: Vec<u32>,
    addr_host: Vec<u32>,
    addr_domain: Vec<u32>,
    host_domain: Vec<u32>,
    addr_name_dirty: Vec<u32>,
}

/// Name of the user-visible label that Gmail's `\Inbox` system label maps to.
pub const INBOX_LABEL: &str = "Inbox";

impl Dictionaries {
    /// Creates empty dictionaries (every pool holds only id 0).
    pub fn new() -> Self {
        Self {
            addresses: StrPool::new(),
            names: StrPool::new(),
            hosts: StrPool::new(),
            domains: StrPool::new(),
            labels: StrPool::new(),
            label_sets: LabelSets::new(),
            addr_name: vec![0],
            addr_host: vec![0],
            addr_domain: vec![0],
            host_domain: vec![0],
            addr_name_dirty: Vec::new(),
        }
    }

    /// Address pool (`local@host`, lowercase).
    pub fn addresses(&self) -> &StrPool {
        &self.addresses
    }
    /// Display-name pool.
    pub fn names(&self) -> &StrPool {
        &self.names
    }
    /// Full-host pool ("subdomain" axis).
    pub fn hosts(&self) -> &StrPool {
        &self.hosts
    }
    /// Registrable-domain pool.
    pub fn domains(&self) -> &StrPool {
        &self.domains
    }
    /// User-label pool (`Inbox` included).
    pub fn labels(&self) -> &StrPool {
        &self.labels
    }
    /// Interned label sets.
    pub fn label_sets(&self) -> &LabelSets {
        &self.label_sets
    }
    /// Interned label sets (mutable, crate only: members are not validated).
    pub(crate) fn label_sets_mut(&mut self) -> &mut LabelSets {
        &mut self.label_sets
    }

    /// Display-name id of address `addr` (0 when none or out of range).
    #[inline]
    pub fn addr_name(&self, addr: u32) -> u32 {
        self.addr_name.get(addr as usize).copied().unwrap_or(0)
    }
    /// Host id of address `addr` (0 when unknown or out of range).
    #[inline]
    pub fn addr_host(&self, addr: u32) -> u32 {
        self.addr_host.get(addr as usize).copied().unwrap_or(0)
    }
    /// Registrable-domain id of address `addr` (0 when unknown or out of range).
    #[inline]
    pub fn addr_domain(&self, addr: u32) -> u32 {
        self.addr_domain.get(addr as usize).copied().unwrap_or(0)
    }
    /// Registrable-domain id of host `host` (0 when unknown or out of range).
    #[inline]
    pub fn host_domain(&self, host: u32) -> u32 {
        self.host_domain.get(host as usize).copied().unwrap_or(0)
    }

    /// Side table address id → name id (one entry per address).
    pub fn addr_names(&self) -> &[u32] {
        &self.addr_name
    }
    /// Side table address id → host id.
    pub fn addr_hosts(&self) -> &[u32] {
        &self.addr_host
    }
    /// Side table address id → registrable-domain id.
    pub fn addr_domains(&self) -> &[u32] {
        &self.addr_domain
    }
    /// Side table host id → registrable-domain id.
    pub fn host_domains(&self) -> &[u32] {
        &self.host_domain
    }

    /// Addresses that received their first display name after being created, in
    /// order (append-only log; the store persists their new `name_id`).
    pub fn addr_name_dirty(&self) -> &[u32] {
        &self.addr_name_dirty
    }

    /// Drains and returns [`Dictionaries::addr_name_dirty`].
    pub fn take_addr_name_dirty(&mut self) -> Vec<u32> {
        core::mem::take(&mut self.addr_name_dirty)
    }

    /// Interns a registrable domain; returns its id.
    pub fn intern_domain(&mut self, domain: &str) -> u32 {
        self.domains.intern(domain)
    }

    /// Interns a host and links it to `domain` (first link wins); returns the host id.
    pub fn intern_host(&mut self, host: &str, domain: &str) -> u32 {
        if host.is_empty() {
            return 0;
        }
        let d = self.domains.intern(domain);
        let h = self.hosts.intern(host);
        if h as usize == self.host_domain.len() {
            self.host_domain.push(d);
        } else if self.host_domain[h as usize] == 0 && d != 0 {
            self.host_domain[h as usize] = d;
        }
        h
    }

    /// Interns a party (address + name + host + domain) and returns its address id.
    ///
    /// Input: caller-normalized fields. An empty `addr` yields id 0 (unknown) and
    /// interns nothing. A new address takes `name`, `host`, `domain`; an existing
    /// one keeps its links, except that it takes `name` if it had none yet (the
    /// address is then logged in [`Dictionaries::addr_name_dirty`]).
    pub fn intern_party(&mut self, p: &PartyInput<'_>) -> u32 {
        if p.addr.is_empty() {
            return 0;
        }
        let a = self.addresses.intern(p.addr);
        if a as usize == self.addr_name.len() {
            let h = self.intern_host(p.host, p.domain);
            let d = if h != 0 {
                self.host_domain[h as usize]
            } else {
                self.domains.intern(p.domain)
            };
            let n = self.names.intern(p.name);
            self.addr_name.push(n);
            self.addr_host.push(h);
            self.addr_domain.push(d);
        } else if !p.name.is_empty() && self.addr_name[a as usize] == 0 {
            self.addr_name[a as usize] = self.names.intern(p.name);
            self.addr_name_dirty.push(a);
        }
        a
    }

    /// Interns one user label name; returns its id (`""` → 0).
    pub fn intern_label(&mut self, name: &str) -> u32 {
        self.labels.intern(name)
    }

    /// Interns a label set from raw label names and returns the set id.
    ///
    /// Input: label names as received; `scratch` is a reusable buffer (cleared here).
    /// Rules: empty names are skipped; `\Inbox` (any case) becomes [`INBOX_LABEL`];
    /// every other name starting with `\` is a Gmail system label and is skipped
    /// (system labels are flags, see [`crate::Flags::from_gmail_label`]).
    pub fn intern_label_names(&mut self, names: &[&str], scratch: &mut Vec<u32>) -> u32 {
        scratch.clear();
        for &raw in names {
            let name = match raw.strip_prefix('\\') {
                Some(sys) if sys.eq_ignore_ascii_case("Inbox") => INBOX_LABEL,
                Some(_) => continue,
                None => raw,
            };
            if !name.is_empty() {
                scratch.push(self.labels.intern(name));
            }
        }
        self.label_sets.intern_set(scratch)
    }

    /// Interns a label set from label ids (sorted and deduplicated in place).
    ///
    /// # Errors
    /// [`ModelError::UnknownId`] when a label id is not in the label pool.
    pub fn intern_label_set(&mut self, labels: &mut Vec<u32>) -> Result<u32, ModelError> {
        self.check(IdKind::Label, labels.iter().copied())?;
        Ok(self.label_sets.intern_set(labels))
    }

    fn check(&self, kind: IdKind, ids: impl IntoIterator<Item = u32>) -> Result<(), ModelError> {
        let len = match kind {
            IdKind::Address => self.addresses.len(),
            IdKind::Name => self.names.len(),
            IdKind::Host => self.hosts.len(),
            IdKind::Domain => self.domains.len(),
            IdKind::Label => self.labels.len(),
            IdKind::LabelSet => self.label_sets.len(),
        };
        for id in ids {
            if id >= len {
                return Err(ModelError::UnknownId { kind, id, len });
            }
        }
        Ok(())
    }

    // ---- store reload: push entries in id order --------------------------------

    /// Store reload: interns a display name; returns its id (the caller checks it
    /// equals the persisted id, an id gap meaning corruption).
    pub fn push_name(&mut self, value: &str) -> u32 {
        self.names.intern(value)
    }

    /// Store reload: interns a registrable domain; returns its id.
    pub fn push_domain(&mut self, value: &str) -> u32 {
        self.domains.intern(value)
    }

    /// Store reload: interns a user label; returns its id.
    pub fn push_label(&mut self, value: &str) -> u32 {
        self.labels.intern(value)
    }

    /// Store reload: interns a host linked to an existing domain id; returns the host id.
    ///
    /// # Errors
    /// [`ModelError::UnknownId`] when `domain_id` is not in the domain pool.
    pub fn push_host(&mut self, value: &str, domain_id: u32) -> Result<u32, ModelError> {
        self.check(IdKind::Domain, [domain_id])?;
        let h = self.hosts.intern(value);
        if h as usize == self.host_domain.len() {
            self.host_domain.push(domain_id);
        }
        Ok(h)
    }

    /// Store reload: interns an address with its side-table links; returns the address id.
    ///
    /// An already-present address keeps its existing links (the returned id then
    /// differs from the expected one, which the store reports as corruption).
    ///
    /// # Errors
    /// [`ModelError::UnknownId`] when a referenced name/host/domain id does not exist.
    pub fn push_address(
        &mut self,
        value: &str,
        name_id: u32,
        host_id: u32,
        domain_id: u32,
    ) -> Result<u32, ModelError> {
        self.check(IdKind::Name, [name_id])?;
        self.check(IdKind::Host, [host_id])?;
        self.check(IdKind::Domain, [domain_id])?;
        let a = self.addresses.intern(value);
        if a as usize == self.addr_name.len() {
            self.addr_name.push(name_id);
            self.addr_host.push(host_id);
            self.addr_domain.push(domain_id);
        }
        Ok(a)
    }

    /// Store reload: interns a label set given its members; returns the set id.
    ///
    /// # Errors
    /// [`ModelError::UnknownId`] when a member is not in the label pool.
    pub fn push_label_set(&mut self, members: &[u32]) -> Result<u32, ModelError> {
        let mut v = members.to_vec();
        self.intern_label_set(&mut v)
    }

    // ---- fallible store reload (untrusted files, G19/G6) ---------------------
    //
    // Same results as the `push_*` methods above, but a full pool or a failed
    // allocation is an error instead of a panic or an abort. Every allocation of a
    // call happens before the first pool is changed.

    /// Fallible [`Dictionaries::push_name`].
    ///
    /// # Errors
    /// [`ModelError::PoolFull`], [`ModelError::OutOfMemory`].
    pub fn try_push_name(&mut self, value: &str) -> Result<u32, ModelError> {
        self.names
            .try_intern(value)
            .map_err(|e| pool_err(IdKind::Name, e))
    }

    /// Fallible [`Dictionaries::push_domain`].
    ///
    /// # Errors
    /// [`ModelError::PoolFull`], [`ModelError::OutOfMemory`].
    pub fn try_push_domain(&mut self, value: &str) -> Result<u32, ModelError> {
        self.domains
            .try_intern(value)
            .map_err(|e| pool_err(IdKind::Domain, e))
    }

    /// Fallible [`Dictionaries::push_label`].
    ///
    /// # Errors
    /// [`ModelError::PoolFull`], [`ModelError::OutOfMemory`].
    pub fn try_push_label(&mut self, value: &str) -> Result<u32, ModelError> {
        self.labels
            .try_intern(value)
            .map_err(|e| pool_err(IdKind::Label, e))
    }

    /// Fallible [`Dictionaries::push_host`].
    ///
    /// # Errors
    /// [`ModelError::UnknownId`], [`ModelError::PoolFull`], [`ModelError::OutOfMemory`].
    pub fn try_push_host(&mut self, value: &str, domain_id: u32) -> Result<u32, ModelError> {
        self.check(IdKind::Domain, [domain_id])?;
        self.host_domain.try_reserve(1)?;
        let h = self
            .hosts
            .try_intern(value)
            .map_err(|e| pool_err(IdKind::Host, e))?;
        if h as usize == self.host_domain.len() {
            self.host_domain.push(domain_id);
        }
        Ok(h)
    }

    /// Fallible [`Dictionaries::push_address`].
    ///
    /// # Errors
    /// [`ModelError::UnknownId`], [`ModelError::PoolFull`], [`ModelError::OutOfMemory`].
    pub fn try_push_address(
        &mut self,
        value: &str,
        name_id: u32,
        host_id: u32,
        domain_id: u32,
    ) -> Result<u32, ModelError> {
        self.check(IdKind::Name, [name_id])?;
        self.check(IdKind::Host, [host_id])?;
        self.check(IdKind::Domain, [domain_id])?;
        self.addr_name.try_reserve(1)?;
        self.addr_host.try_reserve(1)?;
        self.addr_domain.try_reserve(1)?;
        let a = self
            .addresses
            .try_intern(value)
            .map_err(|e| pool_err(IdKind::Address, e))?;
        if a as usize == self.addr_name.len() {
            self.addr_name.push(name_id);
            self.addr_host.push(host_id);
            self.addr_domain.push(domain_id);
        }
        Ok(a)
    }

    /// Fallible [`Dictionaries::push_label_set`]: `members` is interned as is when
    /// already strictly increasing (the usual case), otherwise sorted and
    /// deduplicated in a fallibly allocated copy.
    ///
    /// # Errors
    /// [`ModelError::UnknownId`], [`ModelError::PoolFull`], [`ModelError::OutOfMemory`].
    pub fn try_push_label_set(&mut self, members: &[u32]) -> Result<u32, ModelError> {
        self.check(IdKind::Label, members.iter().copied())?;
        let id = if members.windows(2).all(|w| w[0] < w[1]) {
            self.label_sets.try_intern_sorted(members)
        } else {
            let mut v = Vec::new();
            v.try_reserve_exact(members.len())?;
            v.extend_from_slice(members);
            v.sort_unstable();
            v.dedup();
            self.label_sets.try_intern_sorted(&v)
        };
        id.map_err(|e| pool_err(IdKind::LabelSet, e))
    }

    /// Approximate heap bytes used by all dictionaries.
    pub fn heap_bytes(&self) -> usize {
        self.addresses.heap_bytes()
            + self.names.heap_bytes()
            + self.hosts.heap_bytes()
            + self.domains.heap_bytes()
            + self.labels.heap_bytes()
            + self.label_sets.heap_bytes()
            + (self.addr_name.capacity()
                + self.addr_host.capacity()
                + self.addr_domain.capacity()
                + self.host_domain.capacity()
                + self.addr_name_dirty.capacity())
                * 4
    }
}

/// Maps a pool error onto the model error of dictionary `kind`.
fn pool_err(kind: IdKind, e: InternError) -> ModelError {
    match e {
        InternError::Full => ModelError::PoolFull { kind },
        InternError::OutOfMemory => ModelError::OutOfMemory,
    }
}

impl Default for Dictionaries {
    /// Same as [`Dictionaries::new`].
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_sets_order_insensitive() {
        let mut s = LabelSets::new();
        assert_eq!(s.intern_set(&mut vec![]), 0);
        let a = s.intern_set(&mut vec![3, 1, 2]);
        let b = s.intern_set(&mut vec![2, 3, 1, 1]);
        assert_eq!(a, b);
        assert_eq!(s.get(a), &[1, 2, 3]);
        assert_eq!(s.lookup(&[1, 2, 3]), Some(a));
        assert_eq!(s.lookup(&[1, 2]), None);
        assert!(s.contains(a, 2));
        assert!(!s.contains(a, 4));
        assert!(!s.contains(99, 1));
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn party_first_name_wins_and_dirty_log() {
        let mut d = Dictionaries::new();
        let p = PartyInput {
            addr: "a@news.x.com",
            name: "",
            host: "news.x.com",
            domain: "x.com",
        };
        let a = d.intern_party(&p);
        assert_eq!(a, 1);
        assert_eq!(d.addr_name(a), 0);
        assert!(d.addr_name_dirty().is_empty());
        let a2 = d.intern_party(&PartyInput { name: "Alice", ..p });
        assert_eq!(a2, a);
        assert_eq!(d.names().get(d.addr_name(a)), "Alice");
        assert_eq!(d.addr_name_dirty(), &[a]);
        d.intern_party(&PartyInput { name: "Bob", ..p });
        assert_eq!(d.names().get(d.addr_name(a)), "Alice");
        assert_eq!(d.take_addr_name_dirty(), vec![a]);
        assert!(d.addr_name_dirty().is_empty());
        assert_eq!(d.hosts().get(d.addr_host(a)), "news.x.com");
        assert_eq!(d.domains().get(d.addr_domain(a)), "x.com");
        assert_eq!(d.host_domain(d.addr_host(a)), d.addr_domain(a));
        assert_eq!(d.intern_party(&PartyInput::default()), 0);
    }

    #[test]
    fn system_labels_mapping() {
        let mut d = Dictionaries::new();
        let mut scratch = Vec::new();
        let s = d.intern_label_names(&["\\Inbox", "Work", "\\Sent", "", "Work"], &mut scratch);
        let members = d.label_sets().get(s).to_vec();
        let names: Vec<_> = members.iter().map(|&l| d.labels().get(l)).collect();
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"Inbox") && names.contains(&"Work"));
        assert_eq!(d.intern_label_names(&["\\Sent"], &mut scratch), 0);
    }

    #[test]
    fn push_api_validates_ids() {
        let mut d = Dictionaries::new();
        assert!(d.push_host("h.x.com", 5).is_err());
        let dom = d.push_domain("x.com");
        let h = d.push_host("h.x.com", dom).unwrap();
        let n = d.push_name("Hx");
        assert!(d.push_address("a@h.x.com", n, h, 9).is_err());
        let a = d.push_address("a@h.x.com", n, h, dom).unwrap();
        assert_eq!((dom, h, n, a), (1, 1, 1, 1));
        assert!(d.push_label_set(&[1]).is_err());
        let l = d.push_label("Work");
        assert_eq!(d.push_label_set(&[l]).unwrap(), 1);
    }
    #[test]
    fn try_push_matches_push() {
        let mut a = Dictionaries::new();
        let mut b = Dictionaries::new();
        let n = a.push_name("Hx");
        assert_eq!(b.try_push_name("Hx"), Ok(n));
        let dom = a.push_domain("x.com");
        assert_eq!(b.try_push_domain("x.com"), Ok(dom));
        let h = a.push_host("h.x.com", dom).unwrap();
        assert_eq!(b.try_push_host("h.x.com", dom), Ok(h));
        let ad = a.push_address("a@h.x.com", n, h, dom).unwrap();
        assert_eq!(b.try_push_address("a@h.x.com", n, h, dom), Ok(ad));
        let l1 = a.push_label("Work");
        let l2 = a.push_label("Home");
        assert_eq!(b.try_push_label("Work"), Ok(l1));
        assert_eq!(b.try_push_label("Home"), Ok(l2));
        let s = a.push_label_set(&[l1, l2]).unwrap();
        assert_eq!(b.try_push_label_set(&[l1, l2]), Ok(s));
        // Unsorted and duplicated input is normalised like `push_label_set`.
        assert_eq!(b.try_push_label_set(&[l2, l1, l2]), Ok(s));
        assert_eq!(a, b);
    }

    #[test]
    fn try_push_validates_ids_and_leaves_the_pools_alone() {
        let mut d = Dictionaries::new();
        assert!(matches!(
            d.try_push_host("h.x.com", 5),
            Err(ModelError::UnknownId { .. })
        ));
        let dom = d.try_push_domain("x.com").unwrap();
        let n = d.try_push_name("Hx").unwrap();
        let h = d.try_push_host("h.x.com", dom).unwrap();
        assert!(d.try_push_address("a@h.x.com", n, h, 9).is_err());
        assert!(d.try_push_label_set(&[1]).is_err());
        assert_eq!(d.addresses().len(), 1);
        assert_eq!(d.addr_names().len(), 1);
        assert_eq!(d.label_sets().len(), 1);
        // A duplicate value returns the existing id (the store reports the gap).
        assert_eq!(d.try_push_name("Hx"), Ok(n));
    }

    /// G19: a full label-set table reports `Full` and keeps its content.
    #[test]
    fn full_label_sets_are_an_error_not_a_panic() {
        let mut s = LabelSets::new();
        assert_eq!(s.try_intern_sorted_within(&[1, 2, 3], 4, usize::MAX), Ok(1));
        assert_eq!(
            s.try_intern_sorted_within(&[4, 5], 4, usize::MAX),
            Err(InternError::Full)
        );
        assert_eq!(s.try_intern_sorted_within(&[4], 4, usize::MAX), Ok(2));
        // Too many sets.
        assert_eq!(
            s.try_intern_sorted_within(&[], usize::MAX, 2),
            Ok(0),
            "the empty set already exists"
        );
        assert_eq!(
            s.try_intern_sorted_within(&[9], usize::MAX, 2),
            Err(InternError::Full)
        );
        assert_eq!(s.len(), 3);
        assert_eq!(s.lookup(&[9]), None);
        assert_eq!(s.get(1), &[1, 2, 3]);
    }
}
