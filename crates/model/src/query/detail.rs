//! Node detail (spec §2.3 step 6): (a) level totals for `share_of_level`;
//! (b) node rows: totals, per-year histogram, attachment split and top-5 senders.

use hashbrown::HashMap;

use super::error::QueryError;
use super::filter::{Compiled, RowFilter, compile};
use super::level::{Acc, group_order, make_node, top_n};
use super::search::{Search, compile_search};
use super::types::{
    AttachStat, AttachmentSplit, Axis, NodeDetail, PathStep, Query, SortKey, YearBucket,
};
use crate::attach::AttachKind;
use crate::dates::{MIN_YEAR, YEAR_SLOTS, year_of_day, year_slot};
use crate::exec::{fold_parts, parts_for};
use crate::flags::Flags;
use crate::model::Model;

/// Top senders returned in a detail.
pub const TOP_SENDERS: usize = 5;

/// Distinct-row totals of the rows passing `filter` and `search`.
pub(crate) fn fold_totals(
    m: &Model,
    filter: &RowFilter,
    search: Option<&Search>,
    parallel: bool,
) -> Acc {
    let cols = &m.cols;
    let sets = m.dict.label_sets();
    let range = filter.range(cols.len() as usize);
    let off = range.start;
    fold_parts(
        range.len(),
        parts_for(range.len(), 1, 24),
        parallel,
        || Acc::EMPTY,
        |acc, r| {
            for i in r.start + off..r.end + off {
                if filter.pass(cols, i) && search.is_none_or(|s| s.row_passes(cols, sets, i)) {
                    acc.add(cols.size[i], cols.day[i], cols.flags[i]);
                }
            }
        },
        |mut a, b| {
            a.merge(&b);
            a
        },
    )
}

/// Accumulator of the node pass.
struct DetailAcc {
    total: Acc,
    per_year: Vec<Acc>,
    scanned: u32,
    with_attachments: u32,
    kinds: [AttachStat; 4],
    senders: Option<HashMap<u32, Acc>>,
}

impl DetailAcc {
    fn new(want_senders: bool) -> Self {
        Self {
            total: Acc::EMPTY,
            per_year: vec![Acc::EMPTY; YEAR_SLOTS],
            scanned: 0,
            with_attachments: 0,
            kinds: [AttachStat::default(); 4],
            senders: want_senders.then(HashMap::new),
        }
    }

    fn merge(mut self, o: DetailAcc) -> Self {
        self.total.merge(&o.total);
        for (a, b) in self.per_year.iter_mut().zip(o.per_year.iter()) {
            a.merge(b);
        }
        self.scanned += o.scanned;
        self.with_attachments += o.with_attachments;
        for (a, b) in self.kinds.iter_mut().zip(o.kinds.iter()) {
            a.count += b.count;
            a.bytes += b.bytes;
        }
        if let (Some(mine), Some(theirs)) = (&mut self.senders, o.senders) {
            for (k, v) in theirs {
                mine.entry(k).or_insert(Acc::EMPTY).merge(&v);
            }
        }
        self
    }
}

fn node_pass(m: &Model, c: &Compiled, want_senders: bool, parallel: bool) -> DetailAcc {
    let cols = &m.cols;
    let range = c.filter.range(cols.len() as usize);
    let off = range.start;
    let f = &c.filter;
    fold_parts(
        range.len(),
        parts_for(range.len(), YEAR_SLOTS, 24),
        parallel,
        || DetailAcc::new(want_senders),
        |acc, r| {
            for i in r.start + off..r.end + off {
                if !f.pass(cols, i) {
                    continue;
                }
                let (size, day, flags) = (cols.size[i], cols.day[i], cols.flags[i]);
                acc.total.add(size, day, flags);
                acc.per_year[year_slot(day)].add(size, day, flags);
                if flags & Flags::ATTACH_SCANNED != 0 {
                    acc.scanned += 1;
                }
                if flags & Flags::HAS_ATTACHMENT != 0 {
                    acc.with_attachments += 1;
                    if let Some(s) = m.attach.get(i as u32) {
                        for k in AttachKind::ALL {
                            let st = &mut acc.kinds[k.index()];
                            st.count += u32::from(s.count[k.index()]);
                            st.bytes += u64::from(s.bytes[k.index()]);
                        }
                    }
                }
                if let Some(map) = &mut acc.senders {
                    map.entry(cols.sender[i])
                        .or_insert(Acc::EMPTY)
                        .add(size, day, flags);
                }
            }
        },
        DetailAcc::merge,
    )
}

/// Computes the detail of `node` at the level described by `q`.
pub(crate) fn run_detail(
    m: &Model,
    q: &Query,
    node: PathStep,
    parallel: bool,
) -> Result<NodeDetail, QueryError> {
    let level = compile(m, q, None)?;
    let with_node = compile(m, q, Some(node))?;
    let search = compile_search(&m.dict, level.axis, q.search.as_deref());

    let level_tot = fold_totals(m, &level.filter, search.as_ref(), parallel);
    let want_senders = !matches!(node.axis, Axis::Sender | Axis::Message);
    let acc = node_pass(m, &with_node, want_senders, parallel);

    let node_out = make_node(m, node.axis, node.key, &acc.total, level.drillable);
    let level_metric = level_tot.metric(q.surface);
    let share_of_level = if level_metric == 0 {
        0.0
    } else {
        (acc.total.metric(q.surface) as f64 / level_metric as f64).min(1.0)
    };

    let (first_year, last_year, per_year) = if acc.total.count == 0 {
        (0, 0, Vec::new())
    } else {
        let fy = year_of_day(acc.total.first_day);
        let ly = year_of_day(acc.total.last_day);
        let per_year = (fy..=ly)
            .map(|y| {
                let a = &acc.per_year[usize::from(y - MIN_YEAR)];
                YearBucket {
                    year: y,
                    count: a.count,
                    bytes: a.bytes,
                }
            })
            .collect();
        (fy, ly, per_year)
    };

    let top_senders = match acc.senders {
        Some(map) => {
            let mut v: Vec<(u32, crate::query::level::Acc)> = map.into_iter().collect();
            let order_q = Query {
                sort: SortKey::Surface,
                descending: true,
                ..q.clone()
            };
            let _ = top_n(
                &mut v,
                TOP_SENDERS,
                group_order(m, Axis::Sender, &order_q),
                |g| g.1,
            );
            v.iter()
                .map(|(k, a)| make_node(m, Axis::Sender, *k, a, false))
                .collect()
        }
        None => Vec::new(),
    };

    let [pdf, images, archives, other] = acc.kinds;
    Ok(NodeDetail {
        node: node_out,
        share_of_level,
        first_year,
        last_year,
        per_year,
        top_senders,
        attachments: AttachmentSplit {
            scanned: acc.scanned,
            with_attachments: acc.with_attachments,
            pdf,
            images,
            archives,
            other,
        },
    })
}
