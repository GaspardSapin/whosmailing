//! Aggregation / query API (spec §2): `query_level`, `node_detail`,
//! `select_rows`, `resolve_key`, `stats`.
//!
//! Every query is one validated, compiled row filter plus one pass over the
//! columns (two for a detail), folded in parallel with feature `parallel`.

mod detail;
mod error;
mod filter;
mod leaf;
mod level;
mod search;
mod types;

pub use detail::TOP_SENDERS;
pub use error::QueryError;
pub use level::MAX_LIMIT;
pub use types::{
    AttachStat, AttachmentSplit, Axis, BoxFilter, LevelResult, ModelStats, Node, NodeDetail,
    OthersBucket, PathStep, Query, ReadFilter, SortKey, Surface, Totals, YearBucket,
};

use crate::dates::{MAX_YEAR, MIN_YEAR};
use crate::exec::{Stopwatch, fold_parts, parts_for};
use crate::flags::Flags;
use crate::model::Model;

impl Model {
    /// Aggregates one level of the drill-down described by `q`.
    ///
    /// Input: a query (see [`Query`] for the shape rules). Output: at most
    /// `limit` nodes ordered by `(sort, descending)`, the Others bucket, distinct-row
    /// totals and timing.
    ///
    /// # Errors
    /// [`QueryError`] for a malformed `group_by`/`path`, an unknown key, or a
    /// stale/missing generation when a `Message` key is referenced.
    pub fn query_level(&self, q: &Query) -> Result<LevelResult, QueryError> {
        self.query_level_exec(q, true)
    }

    /// `query_level` with an explicit execution mode (`parallel = false` forces
    /// the sequential path; used by parity tests).
    pub(crate) fn query_level_exec(
        &self,
        q: &Query,
        parallel: bool,
    ) -> Result<LevelResult, QueryError> {
        let sw = Stopwatch::start();
        let c = filter::compile(self, q, None)?;
        let search = search::compile_search(&self.dict, c.axis, q.search.as_deref());
        let (nodes, others, totals, group_count) = if c.axis == Axis::Message {
            leaf::run_leaf(self, q, &c, search.as_ref(), parallel)
        } else {
            level::run_level(self, q, &c, search.as_ref(), parallel)
        };
        Ok(LevelResult {
            generation: self.generation,
            axis: c.axis,
            depth: c.depth,
            nodes,
            others,
            totals,
            group_count,
            multi_membership: c.axis == Axis::Label,
            elapsed_us: sw.elapsed_us(),
        })
    }

    /// Details one node of the level described by `q`.
    ///
    /// Input: the level query and the node step (`node.axis` must be
    /// `group_by[path.len()]`). Output: the node, its share of the level surface
    /// (distinct rows), per-year histogram, top-5 senders (not for Sender/Message
    /// nodes) and attachment split. Node rows ignore `search`.
    ///
    /// # Errors
    /// Same as [`Model::query_level`], plus [`QueryError::PathAxisMismatch`] or
    /// [`QueryError::UnknownKey`] for a bad node.
    pub fn node_detail(&self, q: &Query, node: PathStep) -> Result<NodeDetail, QueryError> {
        detail::run_detail(self, q, node, true)
    }

    /// `node_detail` with an explicit execution mode.
    #[cfg(test)]
    pub(crate) fn node_detail_exec(
        &self,
        q: &Query,
        node: PathStep,
        parallel: bool,
    ) -> Result<NodeDetail, QueryError> {
        detail::run_detail(self, q, node, parallel)
    }

    /// Rows matching the filters and path, plus an optional extra step at the
    /// current level (used by trash, step 7).
    ///
    /// Without `extra` the rows are exactly those counted in the level totals
    /// (search applied); with `extra` they are the node's rows (search ignored,
    /// like [`Model::node_detail`]). Output: ascending row ids of the current generation.
    ///
    /// # Errors
    /// Same as [`Model::node_detail`].
    pub fn select_rows(&self, q: &Query, extra: Option<PathStep>) -> Result<Vec<u32>, QueryError> {
        let c = filter::compile(self, q, extra)?;
        let search = match extra {
            Some(_) => None,
            None => search::compile_search(&self.dict, c.axis, q.search.as_deref()),
        };
        let cols = &self.cols;
        let sets = self.dict.label_sets();
        let range = c.filter.range(cols.len() as usize);
        let off = range.start;
        let f = &c.filter;
        let s = search.as_ref();
        Ok(fold_parts(
            range.len(),
            parts_for(range.len(), 1, 1),
            true,
            Vec::new,
            |acc: &mut Vec<u32>, r| {
                for i in r.start + off..r.end + off {
                    if f.pass(cols, i) && s.is_none_or(|s| s.row_passes(cols, sets, i)) {
                        acc.push(i as u32);
                    }
                }
            },
            |mut a, b| {
                a.extend_from_slice(&b);
                a
            },
        ))
    }

    /// Resolves a display label to a key (CLI and tests).
    ///
    /// Year: the decimal year (`"2019"`). Message: the decimal row id of a live row.
    /// Domain/Sender/Subdomain: exact match after lowercasing. Label: exact match,
    /// then the first ASCII-case-insensitive match. The empty string resolves to
    /// key 0 on pool axes. Output: `None` when nothing matches.
    pub fn resolve_key(&self, axis: Axis, label: &str) -> Option<u32> {
        let d = &self.dict;
        match axis {
            Axis::Domain => d.domains().lookup(&label.to_lowercase()),
            Axis::Sender => d.addresses().lookup(&label.to_lowercase()),
            Axis::Subdomain => d.hosts().lookup(&label.to_lowercase()),
            Axis::Label => d.labels().lookup(label).or_else(|| {
                d.labels()
                    .iter()
                    .find(|(_, s)| s.eq_ignore_ascii_case(label))
                    .map(|(id, _)| id)
            }),
            Axis::Year => label
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|y| (u32::from(MIN_YEAR)..=u32::from(MAX_YEAR)).contains(y)),
            Axis::Message => label
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|&r| filter::check_key(self, Axis::Message, r).is_ok()),
        }
    }

    /// Global statistics (one pass over flags, sizes and sources).
    pub fn stats(&self) -> ModelStats {
        let c = &self.cols;
        let mut live = 0u32;
        let mut bytes = 0u64;
        let mut unread = 0u32;
        let mut seen_src = vec![false; usize::from(u16::MAX) + 1];
        for i in 0..c.len() as usize {
            let f = c.flags[i];
            if f & Flags::TOMBSTONE != 0 {
                continue;
            }
            live += 1;
            bytes += u64::from(c.size[i]);
            unread += u32::from(f & Flags::SEEN == 0);
            seen_src[usize::from(c.src[i])] = true;
        }
        let d = &self.dict;
        ModelStats {
            rows: c.len(),
            live_rows: live,
            bytes,
            unread,
            addresses: d.addresses().len(),
            domains: d.domains().len(),
            hosts: d.hosts().len(),
            labels: d.labels().len(),
            label_sets: d.label_sets().len(),
            sources: seen_src.iter().filter(|&&b| b).count() as u32,
            generation: self.generation,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::{DemoConfig, generate};

    fn strip(mut r: LevelResult) -> LevelResult {
        r.elapsed_us = 0;
        r
    }

    #[test]
    fn parallel_equals_sequential_on_demo() {
        let m = generate(&DemoConfig {
            count: 150_000,
            ..DemoConfig::default()
        });
        let top_domain = strip(m.query_level(&Query::default()).unwrap()).nodes[0].key;
        let mut queries = Vec::new();
        for axis in [
            Axis::Domain,
            Axis::Sender,
            Axis::Subdomain,
            Axis::Year,
            Axis::Label,
        ] {
            queries.push(Query {
                group_by: vec![axis, Axis::Message],
                ..Query::default()
            });
            queries.push(Query {
                group_by: vec![axis, Axis::Message],
                search: Some("o".into()),
                read: ReadFilter::Unread,
                sort: SortKey::Label,
                descending: false,
                limit: 7,
                ..Query::default()
            });
        }
        queries.push(Query {
            path: vec![PathStep {
                axis: Axis::Domain,
                key: top_domain,
            }],
            group_by: vec![Axis::Domain, Axis::Message],
            generation: Some(m.generation()),
            ..Query::default()
        });
        for q in &queries {
            let a = strip(m.query_level_exec(q, true).unwrap());
            let b = strip(m.query_level_exec(q, false).unwrap());
            assert_eq!(a, b, "{q:?}");
        }
        let q = Query::default();
        let node = PathStep {
            axis: Axis::Domain,
            key: top_domain,
        };
        assert_eq!(
            m.node_detail_exec(&q, node, true).unwrap(),
            m.node_detail_exec(&q, node, false).unwrap()
        );
    }
}
