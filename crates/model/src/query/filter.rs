//! Query validation and compilation into a [`RowFilter`] (spec §2.3 step 1).

use core::ops::Range;

use super::error::QueryError;
use super::types::{Axis, BoxFilter, PathStep, Query, ReadFilter};
use crate::columns::Columns;
use crate::dates::year_day_range;
use crate::flags::Flags;
use crate::model::Model;

/// `(mask, want)` pair for the flag test `flags & mask == want`.
///
/// Excluded rows (`SPAM | TRASH | TOMBSTONE`) never pass; Box and Read filters add
/// the `SENT` and `SEEN` bits.
pub(crate) fn flag_mask(box_filter: BoxFilter, read: ReadFilter) -> (u16, u16) {
    let mut mask = Flags::EXCLUDED;
    let mut want = 0;
    match box_filter {
        BoxFilter::All => {}
        BoxFilter::Received => mask |= Flags::SENT,
        BoxFilter::Sent => {
            mask |= Flags::SENT;
            want |= Flags::SENT;
        }
    }
    match read {
        ReadFilter::All => {}
        ReadFilter::Unread => mask |= Flags::SEEN,
        ReadFilter::Read => {
            mask |= Flags::SEEN;
            want |= Flags::SEEN;
        }
    }
    (mask, want)
}

/// Compiled per-row predicate: flags, sources and path equality checks.
#[derive(Clone, Debug)]
pub(crate) struct RowFilter {
    mask: u16,
    want: u16,
    sources: Option<Vec<bool>>,
    domain: Option<u32>,
    sender: Option<u32>,
    host: Option<u32>,
    days: Option<(u32, u32)>,
    label_sets: Option<Vec<bool>>,
    row: Option<u32>,
}

impl RowFilter {
    /// Rows to visit: the single selected message, or every row.
    pub(crate) fn range(&self, len: usize) -> Range<usize> {
        match self.row {
            Some(r) if (r as usize) < len => r as usize..r as usize + 1,
            Some(_) => 0..0,
            None => 0..len,
        }
    }

    /// Returns `true` when row `i` passes flags, sources and path checks.
    #[inline(always)]
    pub(crate) fn pass(&self, c: &Columns, i: usize) -> bool {
        if c.flags[i] & self.mask != self.want {
            return false;
        }
        if let Some(s) = &self.sources
            && !s.get(c.src[i] as usize).copied().unwrap_or(false)
        {
            return false;
        }
        if let Some(d) = self.domain
            && c.domain[i] != d
        {
            return false;
        }
        if let Some(a) = self.sender
            && c.sender[i] != a
        {
            return false;
        }
        if let Some(h) = self.host
            && c.host[i] != h
        {
            return false;
        }
        if let Some((lo, hi)) = self.days {
            let d = c.day[i];
            if d < lo || d >= hi {
                return false;
            }
        }
        if let Some(ls) = &self.label_sets
            && !ls.get(c.labels[i] as usize).copied().unwrap_or(false)
        {
            return false;
        }
        true
    }

    fn add_step(&mut self, m: &Model, step: PathStep) {
        match step.axis {
            Axis::Domain => self.domain = Some(step.key),
            Axis::Sender => self.sender = Some(step.key),
            Axis::Subdomain => self.host = Some(step.key),
            Axis::Year => self.days = year_day_range(step.key),
            Axis::Message => self.row = Some(step.key),
            Axis::Label => {
                let sets = m.dict.label_sets();
                let v = (0..sets.len())
                    .map(|s| {
                        let members = sets.get(s);
                        if step.key == 0 {
                            members.is_empty()
                        } else {
                            members.binary_search(&step.key).is_ok()
                        }
                    })
                    .collect();
                self.label_sets = Some(v);
            }
        }
    }
}

/// A validated, compiled query level.
#[derive(Clone, Debug)]
pub(crate) struct Compiled {
    /// Axis grouped at this level (`group_by[path.len()]`).
    pub axis: Axis,
    /// `path.len()`.
    pub depth: u32,
    /// Row predicate (path + optional extra step).
    pub filter: RowFilter,
    /// Whether nodes of this level can be drilled into.
    pub drillable: bool,
}

/// Validates `group_by` shape (empty, duplicates, Message position).
fn check_group_by(group_by: &[Axis]) -> Result<(), QueryError> {
    if group_by.is_empty() {
        return Err(QueryError::EmptyGroupBy);
    }
    for (i, &a) in group_by.iter().enumerate() {
        if group_by[..i].contains(&a) {
            return Err(QueryError::DuplicateAxis(a));
        }
    }
    if let Some(p) = group_by.iter().position(|&a| a == Axis::Message)
        && p + 1 != group_by.len()
    {
        return Err(QueryError::MessageNotLast);
    }
    Ok(())
}

/// Checks that `key` exists on `axis` in the current model.
pub(crate) fn check_key(m: &Model, axis: Axis, key: u32) -> Result<(), QueryError> {
    let d = &m.dict;
    let ok = match axis {
        Axis::Domain => key < d.domains().len(),
        Axis::Sender => key < d.addresses().len(),
        Axis::Subdomain => key < d.hosts().len(),
        Axis::Label => key < d.labels().len(),
        Axis::Year => year_day_range(key).is_some(),
        Axis::Message => m
            .cols
            .flags_of(key)
            .is_some_and(|f| !f.contains(Flags::TOMBSTONE)),
    };
    if ok {
        Ok(())
    } else {
        Err(QueryError::UnknownKey { axis, key })
    }
}

/// Validates `q` (plus an optional node step at the current level) and compiles it.
///
/// Generation is checked only when a `Message` key is referenced: pool ids are
/// stable across `compact()`, row ids are not.
pub(crate) fn compile(
    m: &Model,
    q: &Query,
    extra: Option<PathStep>,
) -> Result<Compiled, QueryError> {
    check_group_by(&q.group_by)?;
    if q.path.len() >= q.group_by.len() {
        return Err(QueryError::PathTooDeep);
    }
    let depth = q.path.len();
    let axis = q.group_by[depth];
    for (i, step) in q.path.iter().chain(extra.iter()).enumerate() {
        let expected = q.group_by[i];
        if step.axis != expected {
            return Err(QueryError::PathAxisMismatch {
                depth: i as u32,
                expected,
                got: step.axis,
            });
        }
    }
    let refs_message = q
        .path
        .iter()
        .chain(extra.iter())
        .any(|s| s.axis == Axis::Message);
    if refs_message {
        match q.generation {
            None => return Err(QueryError::MissingGeneration),
            Some(g) if g != m.generation => {
                return Err(QueryError::StaleGeneration {
                    expected: g,
                    current: m.generation,
                });
            }
            Some(_) => {}
        }
    }
    for step in q.path.iter().chain(extra.iter()) {
        check_key(m, step.axis, step.key)?;
    }

    let (mask, want) = flag_mask(q.box_filter, q.read);
    let sources = if q.sources.is_empty() {
        None
    } else {
        let max = q.sources.iter().copied().max().unwrap_or(0) as usize;
        let mut v = vec![false; max + 1];
        for &s in &q.sources {
            v[s as usize] = true;
        }
        Some(v)
    };
    let mut filter = RowFilter {
        mask,
        want,
        sources,
        domain: None,
        sender: None,
        host: None,
        days: None,
        label_sets: None,
        row: None,
    };
    for step in q.path.iter().chain(extra.iter()) {
        filter.add_step(m, *step);
    }
    Ok(Compiled {
        axis,
        depth: depth as u32,
        filter,
        drillable: axis != Axis::Message && depth + 1 < q.group_by.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_masks_for_all_box_read_combos() {
        let boxes = [BoxFilter::All, BoxFilter::Received, BoxFilter::Sent];
        let reads = [ReadFilter::All, ReadFilter::Unread, ReadFilter::Read];
        let samples: Vec<u16> = (0u16..1 << 11).collect();
        for b in boxes {
            for r in reads {
                let (mask, want) = flag_mask(b, r);
                for &f in &samples {
                    let fl = Flags(f);
                    let expect_box = match b {
                        BoxFilter::All => true,
                        BoxFilter::Received => !fl.is_sent(),
                        BoxFilter::Sent => fl.is_sent(),
                    };
                    let expect_read = match r {
                        ReadFilter::All => true,
                        ReadFilter::Unread => fl.is_unread(),
                        ReadFilter::Read => !fl.is_unread(),
                    };
                    let expect = !fl.is_excluded() && expect_box && expect_read;
                    assert_eq!(f & mask == want, expect, "{b:?} {r:?} flags {f:#x}");
                }
            }
        }
    }

    #[test]
    fn group_by_validation() {
        assert_eq!(check_group_by(&[]), Err(QueryError::EmptyGroupBy));
        assert_eq!(
            check_group_by(&[Axis::Domain, Axis::Year, Axis::Domain]),
            Err(QueryError::DuplicateAxis(Axis::Domain))
        );
        assert_eq!(
            check_group_by(&[Axis::Message, Axis::Domain]),
            Err(QueryError::MessageNotLast)
        );
        assert_eq!(check_group_by(&[Axis::Domain, Axis::Message]), Ok(()));
    }
}
