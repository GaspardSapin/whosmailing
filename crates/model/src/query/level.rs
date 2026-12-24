//! Group-by levels on dense accumulators, top-N selection and the Others bucket
//! (spec §2.3 steps 2–4).

use core::cmp::Ordering;

use super::filter::Compiled;
use super::search::Search;
use super::types::{Axis, Node, OthersBucket, Query, SortKey, Surface, Totals};
use crate::color::{Color, UNKNOWN_COLOR, domain_color, text_color};
use crate::dates::{MIN_YEAR, YEAR_SLOTS, format_ymd, year_slot};
use crate::exec::{fold_parts, parts_for};
use crate::flags::Flags;
use crate::model::Model;

/// Maximum nodes per level.
pub const MAX_LIMIT: u32 = 500;

/// Per-group accumulator (24 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Acc {
    pub count: u32,
    pub unread: u32,
    pub bytes: u64,
    pub first_day: u32,
    pub last_day: u32,
}

impl Acc {
    pub(crate) const EMPTY: Acc = Acc {
        count: 0,
        unread: 0,
        bytes: 0,
        first_day: u32::MAX,
        last_day: 0,
    };

    /// Adds one row.
    #[inline(always)]
    pub(crate) fn add(&mut self, size: u32, day: u32, flags: u16) {
        self.count += 1;
        self.unread += u32::from(flags & Flags::SEEN == 0);
        self.bytes += u64::from(size);
        self.first_day = self.first_day.min(day);
        self.last_day = self.last_day.max(day);
    }

    /// Merges another accumulator.
    #[inline]
    pub(crate) fn merge(&mut self, o: &Acc) {
        self.count += o.count;
        self.unread += o.unread;
        self.bytes += o.bytes;
        self.first_day = self.first_day.min(o.first_day);
        self.last_day = self.last_day.max(o.last_day);
    }

    /// Surface metric.
    #[inline]
    pub(crate) fn metric(&self, s: Surface) -> u64 {
        match s {
            Surface::Size => self.bytes,
            Surface::Count => u64::from(self.count),
        }
    }

    pub(crate) fn totals(&self) -> Totals {
        Totals {
            count: self.count,
            bytes: self.bytes,
            unread: self.unread,
        }
    }
}

const _: () = assert!(core::mem::size_of::<Acc>() == 24);

/// Clamps a requested limit to `1..=MAX_LIMIT`.
pub(crate) fn clamp_limit(limit: u32) -> usize {
    limit.clamp(1, MAX_LIMIT) as usize
}

fn merge_vecs(mut a: (Vec<Acc>, Acc), b: (Vec<Acc>, Acc)) -> (Vec<Acc>, Acc) {
    for (x, y) in a.0.iter_mut().zip(b.0.iter()) {
        x.merge(y);
    }
    a.1.merge(&b.1);
    a
}

/// One pass over the rows, accumulating per group key plus distinct-row totals.
///
/// Output: `(accumulators indexed by key, totals)`.
pub(crate) fn fold_groups(
    m: &Model,
    c: &Compiled,
    search: Option<&Search>,
    parallel: bool,
) -> (Vec<Acc>, Acc) {
    let cols = &m.cols;
    let sets = m.dict.label_sets();
    let k = key_space(m, c.axis);
    let range = c.filter.range(cols.len() as usize);
    let off = range.start;
    let parts = parts_for(range.len(), k, core::mem::size_of::<Acc>());
    let f = &c.filter;
    let identity = || (vec![Acc::EMPTY; k], Acc::EMPTY);

    macro_rules! single_key {
        ($key:expr) => {
            fold_parts(
                range.len(),
                parts,
                parallel,
                identity,
                |acc: &mut (Vec<Acc>, Acc), r| {
                    for i in r.start + off..r.end + off {
                        if !f.pass(cols, i) {
                            continue;
                        }
                        let key: usize = $key(i);
                        if let Some(s) = search
                            && !s.hit(key)
                        {
                            continue;
                        }
                        let (size, day, flags) = (cols.size[i], cols.day[i], cols.flags[i]);
                        if let Some(a) = acc.0.get_mut(key) {
                            a.add(size, day, flags);
                        }
                        acc.1.add(size, day, flags);
                    }
                },
                merge_vecs,
            )
        };
    }

    match c.axis {
        Axis::Domain => single_key!(|i| cols.domain[i] as usize),
        Axis::Sender | Axis::Message => single_key!(|i| cols.sender[i] as usize),
        Axis::Subdomain => single_key!(|i| cols.host[i] as usize),
        Axis::Year => single_key!(|i| year_slot(cols.day[i])),
        Axis::Label => fold_parts(
            range.len(),
            parts,
            parallel,
            identity,
            |acc: &mut (Vec<Acc>, Acc), r| {
                for i in r.start + off..r.end + off {
                    if !f.pass(cols, i) {
                        continue;
                    }
                    let (size, day, flags) = (cols.size[i], cols.day[i], cols.flags[i]);
                    let members = sets.try_get(cols.labels[i]).unwrap_or(&[]);
                    let mut any = false;
                    if members.is_empty() {
                        if search.is_none_or(|s| s.hit(0)) {
                            acc.0[0].add(size, day, flags);
                            any = true;
                        }
                    } else {
                        for &l in members {
                            if search.is_none_or(|s| s.hit(l as usize))
                                && let Some(a) = acc.0.get_mut(l as usize)
                            {
                                a.add(size, day, flags);
                                any = true;
                            }
                        }
                    }
                    if any {
                        acc.1.add(size, day, flags);
                    }
                }
            },
            merge_vecs,
        ),
    }
}

/// Number of accumulator slots for `axis`.
pub(crate) fn key_space(m: &Model, axis: Axis) -> usize {
    let d = &m.dict;
    match axis {
        Axis::Domain => d.domains().len() as usize,
        Axis::Sender | Axis::Message => d.addresses().len() as usize,
        Axis::Subdomain => d.hosts().len() as usize,
        Axis::Label => d.labels().len() as usize,
        Axis::Year => YEAR_SLOTS,
    }
}

/// Converts an accumulator slot to the public node key (Year: slot → year).
#[inline]
pub(crate) fn slot_to_key(axis: Axis, slot: usize) -> u32 {
    match axis {
        Axis::Year => u32::from(MIN_YEAR) + slot as u32,
        _ => slot as u32,
    }
}

/// Text label of a group key (no allocation except for Year).
pub(crate) fn label_of(m: &Model, axis: Axis, key: u32) -> std::borrow::Cow<'_, str> {
    let d = &m.dict;
    let s = match axis {
        Axis::Domain => d.domains().try_get(key),
        Axis::Sender => d.addresses().try_get(key),
        Axis::Subdomain => d.hosts().try_get(key),
        Axis::Label => d.labels().try_get(key),
        Axis::Message => {
            let party = m.cols.sender.get(key as usize).copied().unwrap_or(0);
            d.addresses().try_get(party)
        }
        Axis::Year => return std::borrow::Cow::Owned(key.to_string()),
    };
    std::borrow::Cow::Borrowed(s.unwrap_or(""))
}

/// Color of the registrable domain `domain_id` (unknown → [`UNKNOWN_COLOR`]).
pub(crate) fn color_of_domain(m: &Model, domain_id: u32) -> Color {
    match m.dict.domains().try_get(domain_id) {
        Some(s) if domain_id != 0 => domain_color(s),
        _ => UNKNOWN_COLOR,
    }
}

/// Builds the public node for a group.
pub(crate) fn make_node(m: &Model, axis: Axis, key: u32, acc: &Acc, drillable: bool) -> Node {
    let d = &m.dict;
    let label = label_of(m, axis, key).into_owned();
    let (sublabel, color) = match axis {
        Axis::Domain => (None, color_of_domain(m, key)),
        Axis::Sender => {
            let name = d.names().try_get(d.addr_name(key)).unwrap_or("");
            let sub = (!name.is_empty()).then(|| name.to_owned());
            (sub, color_of_domain(m, d.addr_domain(key)))
        }
        Axis::Subdomain => {
            let dom = d.host_domain(key);
            let sub = d
                .domains()
                .try_get(dom)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            (sub, color_of_domain(m, dom))
        }
        Axis::Year => (None, text_color(&label)),
        Axis::Label => {
            let color = if key == 0 {
                UNKNOWN_COLOR
            } else {
                text_color(&label)
            };
            (None, color)
        }
        Axis::Message => {
            let i = key as usize;
            let day = m.cols.day.get(i).copied().unwrap_or(0);
            let dom = m.cols.domain.get(i).copied().unwrap_or(0);
            (Some(format_ymd(day)), color_of_domain(m, dom))
        }
    };
    Node {
        key,
        axis,
        label,
        sublabel,
        count: acc.count,
        bytes: acc.bytes,
        unread: acc.unread,
        first_day: acc.first_day,
        last_day: acc.last_day,
        color,
        drillable: drillable && axis != Axis::Message,
    }
}

/// Orders groups by `(sort, descending)`, ties broken by ascending key.
pub(crate) fn group_order<'a>(
    m: &'a Model,
    axis: Axis,
    q: &Query,
) -> impl Fn(&(u32, Acc), &(u32, Acc)) -> Ordering + 'a {
    let (sort, surface, desc) = (q.sort, q.surface, q.descending);
    move |a: &(u32, Acc), b: &(u32, Acc)| {
        let primary = match sort {
            SortKey::Surface => a.1.metric(surface).cmp(&b.1.metric(surface)),
            SortKey::Count => a.1.count.cmp(&b.1.count),
            SortKey::Bytes => a.1.bytes.cmp(&b.1.bytes),
            SortKey::LastDate => a.1.last_day.cmp(&b.1.last_day),
            SortKey::Label => match axis {
                Axis::Year => a.0.cmp(&b.0),
                _ => label_of(m, axis, a.0).cmp(&label_of(m, axis, b.0)),
            },
        };
        let primary = if desc { primary.reverse() } else { primary };
        primary.then(a.0.cmp(&b.0))
    }
}

/// Keeps the best `limit` entries (sorted) and returns the rest's sums as Others.
pub(crate) fn top_n<T>(
    items: &mut Vec<T>,
    limit: usize,
    cmp: impl Fn(&T, &T) -> Ordering,
    acc_of: impl Fn(&T) -> Acc,
) -> Option<OthersBucket> {
    let mut others = None;
    if items.len() > limit {
        items.select_nth_unstable_by(limit, &cmp);
        let mut o = OthersBucket::default();
        for it in &items[limit..] {
            let a = acc_of(it);
            o.groups += 1;
            o.count += a.count;
            o.bytes += a.bytes;
            o.unread += a.unread;
        }
        items.truncate(limit);
        others = Some(o);
    }
    items.sort_unstable_by(&cmp);
    others
}

/// Runs a non-Message level: returns nodes, others, totals, group count.
pub(crate) fn run_level(
    m: &Model,
    q: &Query,
    c: &Compiled,
    search: Option<&Search>,
    parallel: bool,
) -> (Vec<Node>, Option<OthersBucket>, Totals, u32) {
    let (accs, tot) = fold_groups(m, c, search, parallel);
    let mut groups: Vec<(u32, Acc)> = accs
        .iter()
        .enumerate()
        .filter(|(_, a)| a.count > 0)
        .map(|(slot, a)| (slot_to_key(c.axis, slot), *a))
        .collect();
    let group_count = groups.len() as u32;
    let limit = clamp_limit(q.limit);
    let others = top_n(&mut groups, limit, group_order(m, c.axis, q), |g| g.1);
    let nodes = groups
        .iter()
        .map(|(k, a)| make_node(m, c.axis, *k, a, c.drillable))
        .collect();
    (nodes, others, tot.totals(), group_count)
}
