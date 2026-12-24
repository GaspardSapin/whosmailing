//! Message axis (leaf level, spec §2.3 step 5): no accumulator, each part keeps
//! a bounded candidate buffer of the best `limit` rows, buffers are merged and
//! the best `limit` rows become nodes (`count = 1`); everything else is Others.

use core::cmp::Ordering;

use super::filter::Compiled;
use super::level::{Acc, clamp_limit, make_node};
use super::search::Search;
use super::types::{Axis, Node, OthersBucket, Query, SortKey, Totals};
use crate::exec::{fold_parts, parts_for};
use crate::model::Model;

/// Row order for the Message axis. Surface/Count/Bytes: size then day;
/// LastDate: day then size; Label: party address. Direction follows
/// `descending`; ties are broken by ascending row id (total order).
fn row_order<'a>(m: &'a Model, q: &Query) -> impl Fn(&u32, &u32) -> Ordering + Sync + 'a {
    let c = &m.cols;
    let (sort, desc) = (q.sort, q.descending);
    move |&a: &u32, &b: &u32| {
        let (ia, ib) = (a as usize, b as usize);
        let primary = match sort {
            SortKey::Surface | SortKey::Count | SortKey::Bytes => {
                (c.size[ia], c.day[ia]).cmp(&(c.size[ib], c.day[ib]))
            }
            SortKey::LastDate => (c.day[ia], c.size[ia]).cmp(&(c.day[ib], c.size[ib])),
            SortKey::Label => {
                let pa = m.dict.addresses().try_get(c.sender[ia]).unwrap_or("");
                let pb = m.dict.addresses().try_get(c.sender[ib]).unwrap_or("");
                pa.cmp(pb)
            }
        };
        let primary = if desc { primary.reverse() } else { primary };
        primary.then(a.cmp(&b))
    }
}

/// Keeps the best `limit` rows of `buf` (unordered).
fn prune(buf: &mut Vec<u32>, limit: usize, cmp: &impl Fn(&u32, &u32) -> Ordering) {
    if buf.len() > limit {
        buf.select_nth_unstable_by(limit, cmp);
        buf.truncate(limit);
    }
}

/// Runs the Message level: returns nodes, others, totals, group count (= matching rows).
pub(crate) fn run_leaf(
    m: &Model,
    q: &Query,
    c: &Compiled,
    search: Option<&Search>,
    parallel: bool,
) -> (Vec<Node>, Option<OthersBucket>, Totals, u32) {
    let cols = &m.cols;
    let limit = clamp_limit(q.limit);
    let cmp = row_order(m, q);
    let range = c.filter.range(cols.len() as usize);
    let off = range.start;
    let f = &c.filter;
    let parts = parts_for(range.len(), limit, 4);
    let (mut rows, tot) = fold_parts(
        range.len(),
        parts,
        parallel,
        || (Vec::<u32>::with_capacity(limit * 2), Acc::EMPTY),
        |acc, r| {
            for i in r.start + off..r.end + off {
                if !f.pass(cols, i) {
                    continue;
                }
                if let Some(s) = search
                    && !s.hit(cols.sender[i] as usize)
                {
                    continue;
                }
                acc.1.add(cols.size[i], cols.day[i], cols.flags[i]);
                acc.0.push(i as u32);
                if acc.0.len() >= limit * 2 {
                    prune(&mut acc.0, limit, &cmp);
                }
            }
        },
        |mut a, b| {
            a.0.extend_from_slice(&b.0);
            prune(&mut a.0, limit, &cmp);
            a.1.merge(&b.1);
            a
        },
    );
    prune(&mut rows, limit, &cmp);
    rows.sort_unstable_by(&cmp);

    let mut sel = Acc::EMPTY;
    let nodes: Vec<Node> = rows
        .iter()
        .map(|&r| {
            let i = r as usize;
            let mut a = Acc::EMPTY;
            a.add(cols.size[i], cols.day[i], cols.flags[i]);
            sel.merge(&a);
            make_node(m, Axis::Message, r, &a, false)
        })
        .collect();
    let others = (tot.count > sel.count).then(|| OthersBucket {
        groups: tot.count - sel.count,
        count: tot.count - sel.count,
        bytes: tot.bytes - sel.bytes,
        unread: tot.unread - sel.unread,
    });
    (nodes, others, tot.totals(), tot.count)
}
