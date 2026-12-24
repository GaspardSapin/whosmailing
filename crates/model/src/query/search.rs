//! Search compilation (spec §2.3 step 1): the needle becomes a `Vec<bool>` over
//! the current axis' key space, computed from the dictionaries before the row
//! pass. Search is therefore a row filter and totals stay exact.

use super::types::Axis;
use crate::columns::Columns;
use crate::dates::{MIN_YEAR, YEAR_SLOTS, year_slot};
use crate::dict::{Dictionaries, LabelSets};

/// Key space a search mask is indexed by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Space {
    /// Domain ids (`domain` column).
    Domain,
    /// Address ids (`sender` column): Sender and Message axes.
    Address,
    /// Host ids (`host` column).
    Host,
    /// Year slots (`day` column).
    YearSlot,
    /// Label ids (members of the `labels` set).
    Label,
}

/// Compiled search mask.
#[derive(Clone, Debug)]
pub(crate) struct Search {
    pub space: Space,
    pub mask: Vec<bool>,
}

/// Case-insensitive substring test. `needle_lower` must already be lowercased
/// with `str::to_lowercase`. ASCII haystacks are compared without allocating;
/// others are lowercased with `str::to_lowercase`.
pub(crate) fn contains_ci(hay: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if hay.is_ascii() {
        let n = needle_lower.as_bytes();
        if !needle_lower.is_ascii() || n.len() > hay.len() {
            return false;
        }
        return hay
            .as_bytes()
            .windows(n.len())
            .any(|w| w.iter().zip(n).all(|(&a, &b)| a.to_ascii_lowercase() == b));
    }
    hay.to_lowercase().contains(needle_lower)
}

fn pool_mask(pool: &crate::StrPool, needle: &str) -> Vec<bool> {
    pool.iter().map(|(_, s)| contains_ci(s, needle)).collect()
}

/// Builds the search mask for `axis`. Output: `None` when the needle is empty.
pub(crate) fn compile_search(d: &Dictionaries, axis: Axis, needle: Option<&str>) -> Option<Search> {
    let needle = needle?;
    if needle.is_empty() {
        return None;
    }
    let needle = needle.to_lowercase();
    let (space, mask) = match axis {
        Axis::Domain => (Space::Domain, pool_mask(d.domains(), &needle)),
        Axis::Subdomain => (Space::Host, pool_mask(d.hosts(), &needle)),
        Axis::Label => (Space::Label, pool_mask(d.labels(), &needle)),
        Axis::Sender | Axis::Message => {
            let names = pool_mask(d.names(), &needle);
            let mask = d
                .addresses()
                .iter()
                .map(|(id, a)| {
                    contains_ci(a, &needle)
                        || names
                            .get(d.addr_name(id) as usize)
                            .copied()
                            .unwrap_or(false)
                })
                .collect();
            (Space::Address, mask)
        }
        Axis::Year => {
            let mask = (0..YEAR_SLOTS)
                .map(|s| {
                    (u32::from(MIN_YEAR) + s as u32)
                        .to_string()
                        .contains(&needle)
                })
                .collect();
            (Space::YearSlot, mask)
        }
    };
    Some(Search { space, mask })
}

impl Search {
    /// Mask lookup (false for out-of-range ids).
    #[inline(always)]
    pub(crate) fn hit(&self, key: usize) -> bool {
        self.mask.get(key).copied().unwrap_or(false)
    }

    /// Returns `true` when row `i` matches the search (Label: any member matches,
    /// or the empty set matches key 0).
    #[inline]
    pub(crate) fn row_passes(&self, c: &Columns, sets: &LabelSets, i: usize) -> bool {
        match self.space {
            Space::Domain => self.hit(c.domain[i] as usize),
            Space::Address => self.hit(c.sender[i] as usize),
            Space::Host => self.hit(c.host[i] as usize),
            Space::YearSlot => self.hit(year_slot(c.day[i])),
            Space::Label => {
                let members = sets.try_get(c.labels[i]).unwrap_or(&[]);
                if members.is_empty() {
                    self.hit(0)
                } else {
                    members.iter().any(|&l| self.hit(l as usize))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_insensitive_contains() {
        assert!(contains_ci("Notifications.Apple.com", "apple"));
        assert!(contains_ci("x", ""));
        assert!(!contains_ci("abc", "abcd"));
        assert!(contains_ci("Élodie Martin", "élodie"));
        assert!(contains_ci("ÉLODIE", "élo"));
        assert!(!contains_ci("elodie", "élo"));
        assert!(contains_ci("gmail.com", "GMAIL".to_lowercase().as_str()));
    }
}
