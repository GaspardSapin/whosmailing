//! DTO <-> model conversions (spec 02-ui.md section 3.1).
//!
//! The wire types own their serde shape; the model types stay free of display fields. Results go
//! through [`crate::enrich`] (sanitizing, host kind, suspicious, impersonation) on the way out.

use whosmailing_model as m;

use crate::dto::{
    AttachStat, AttachmentSplit, Axis, BoxFilter, LevelResult, ModelStats, NodeDetail, NodeView,
    OthersBucket, PathStep, Query, ReadFilter, SortKey, Surface, Totals, YearBucket,
};
use crate::enrich;

impl From<Axis> for m::Axis {
    fn from(a: Axis) -> Self {
        match a {
            Axis::Domain => m::Axis::Domain,
            Axis::Sender => m::Axis::Sender,
            Axis::Message => m::Axis::Message,
            Axis::Year => m::Axis::Year,
            Axis::Label => m::Axis::Label,
            Axis::Subdomain => m::Axis::Subdomain,
        }
    }
}

impl From<m::Axis> for Axis {
    fn from(a: m::Axis) -> Self {
        match a {
            m::Axis::Domain => Axis::Domain,
            m::Axis::Sender => Axis::Sender,
            m::Axis::Message => Axis::Message,
            m::Axis::Year => Axis::Year,
            m::Axis::Label => Axis::Label,
            m::Axis::Subdomain => Axis::Subdomain,
        }
    }
}

impl From<PathStep> for m::PathStep {
    fn from(p: PathStep) -> Self {
        m::PathStep {
            axis: p.axis.into(),
            key: p.key,
        }
    }
}

/// Wire query to model query.
pub(crate) fn query(q: &Query) -> m::Query {
    m::Query {
        surface: match q.surface {
            Surface::Size => m::Surface::Size,
            Surface::Count => m::Surface::Count,
        },
        box_filter: match q.box_filter {
            BoxFilter::All => m::BoxFilter::All,
            BoxFilter::Received => m::BoxFilter::Received,
            BoxFilter::Sent => m::BoxFilter::Sent,
        },
        read: match q.read {
            ReadFilter::All => m::ReadFilter::All,
            ReadFilter::Unread => m::ReadFilter::Unread,
            ReadFilter::Read => m::ReadFilter::Read,
        },
        sources: q.sources.clone(),
        group_by: q.group_by.iter().map(|&a| a.into()).collect(),
        path: q.path.iter().map(|&p| p.into()).collect(),
        search: q.search.clone(),
        limit: q.limit,
        sort: match q.sort {
            SortKey::Surface => m::SortKey::Surface,
            SortKey::Count => m::SortKey::Count,
            SortKey::Bytes => m::SortKey::Bytes,
            SortKey::LastDate => m::SortKey::LastDate,
            SortKey::Label => m::SortKey::Label,
        },
        descending: q.descending,
        generation: q.generation,
    }
}

/// Model node to enriched wire node.
pub(crate) fn node(n: &m::Node) -> NodeView {
    let e = enrich::enrich(n.axis.into(), &n.label, n.sublabel.as_deref());
    NodeView {
        key: n.key,
        axis: n.axis.into(),
        label: e.label,
        display_label: e.display_label,
        sublabel: e.sublabel,
        host_kind: e.host_kind,
        suspicious: e.suspicious,
        impersonates: e.impersonates,
        count: n.count,
        bytes: n.bytes,
        unread: n.unread,
        first_day: n.first_day,
        last_day: n.last_day,
        color: n.color.to_hex(),
        drillable: n.drillable,
    }
}

fn totals(t: &m::Totals) -> Totals {
    Totals {
        count: t.count,
        bytes: t.bytes,
        unread: t.unread,
    }
}

fn others(o: &m::OthersBucket) -> OthersBucket {
    OthersBucket {
        groups: o.groups,
        count: o.count,
        bytes: o.bytes,
        unread: o.unread,
    }
}

/// Model level to wire level (`elapsed_us` is the model's: 0 on wasm).
pub(crate) fn level(r: &m::LevelResult) -> LevelResult {
    LevelResult {
        generation: r.generation,
        axis: r.axis.into(),
        depth: r.depth,
        nodes: r.nodes.iter().map(node).collect(),
        others: r.others.as_ref().map(others),
        totals: totals(&r.totals),
        group_count: r.group_count,
        multi_membership: r.multi_membership,
        elapsed_us: r.elapsed_us,
    }
}

fn attach_stat(s: &m::AttachStat) -> AttachStat {
    AttachStat {
        count: s.count,
        bytes: s.bytes,
    }
}

/// Model node detail to wire node detail.
pub(crate) fn detail(d: &m::NodeDetail) -> NodeDetail {
    NodeDetail {
        node: node(&d.node),
        share_of_level: d.share_of_level,
        first_year: d.first_year,
        last_year: d.last_year,
        per_year: d
            .per_year
            .iter()
            .map(|y| YearBucket {
                year: y.year,
                count: y.count,
                bytes: y.bytes,
            })
            .collect(),
        top_senders: d.top_senders.iter().map(node).collect(),
        attachments: AttachmentSplit {
            scanned: d.attachments.scanned,
            with_attachments: d.attachments.with_attachments,
            pdf: attach_stat(&d.attachments.pdf),
            images: attach_stat(&d.attachments.images),
            archives: attach_stat(&d.attachments.archives),
            other: attach_stat(&d.attachments.other),
        },
    }
}

/// Model statistics to their wire form.
pub(crate) fn stats(s: &m::ModelStats) -> ModelStats {
    ModelStats {
        rows: s.rows,
        live_rows: s.live_rows,
        bytes: s.bytes,
        unread: s.unread,
        addresses: s.addresses,
        domains: s.domains,
        hosts: s.hosts,
        labels: s.labels,
        label_sets: s.label_sets,
        sources: s.sources,
        generation: s.generation,
    }
}
