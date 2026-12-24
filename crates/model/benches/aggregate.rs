//! Aggregation benchmarks on the default 1M-row demo (spec §8):
//! `level/*`, `drill/*`, `filter/*`, `search/*`, `detail/*`.
//!
//! Run `cargo bench -p whosmailing-model --bench aggregate` (add
//! `--no-default-features` for the sequential / wasm-proxy path).

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use whosmailing_model::{
    Axis, BoxFilter, DemoConfig, Model, PathStep, Query, ReadFilter, generate,
};

fn q(group_by: &[Axis]) -> Query {
    Query {
        group_by: group_by.to_vec(),
        ..Query::default()
    }
}

fn top_domain(m: &Model) -> u32 {
    m.query_level(&q(&[Axis::Domain]))
        .expect("domain level")
        .nodes[0]
        .key
}

fn benches(c: &mut Criterion) {
    let m = generate(&DemoConfig::default());
    let top = top_domain(&m);
    let top_step = PathStep {
        axis: Axis::Domain,
        key: top,
    };

    let mut level = c.benchmark_group("level");
    for (name, axis) in [
        ("domain", Axis::Domain),
        ("sender", Axis::Sender),
        ("subdomain", Axis::Subdomain),
        ("year", Axis::Year),
        ("label", Axis::Label),
    ] {
        let query = q(&[axis]);
        level.bench_function(name, |b| {
            b.iter(|| black_box(m.query_level(&query).unwrap()))
        });
    }
    let leaf = Query {
        path: vec![top_step],
        generation: Some(m.generation()),
        ..q(&[Axis::Domain, Axis::Message])
    };
    level.bench_function("message_top_domain", |b| {
        b.iter(|| black_box(m.query_level(&leaf).unwrap()))
    });
    level.finish();

    let drill = Query {
        path: vec![top_step],
        ..q(&[Axis::Domain, Axis::Sender, Axis::Message])
    };
    c.benchmark_group("drill")
        .bench_function("domain_sender", |b| {
            b.iter(|| black_box(m.query_level(&drill).unwrap()))
        });

    let filtered = Query {
        box_filter: BoxFilter::Sent,
        read: ReadFilter::Unread,
        ..q(&[Axis::Domain])
    };
    c.benchmark_group("filter")
        .bench_function("unread_sent_domain", |b| {
            b.iter(|| black_box(m.query_level(&filtered).unwrap()))
        });

    let search = Query {
        search: Some("gmail".to_owned()),
        ..q(&[Axis::Sender])
    };
    c.benchmark_group("search")
        .bench_function("sender_gmail", |b| {
            b.iter(|| black_box(m.query_level(&search).unwrap()))
        });

    let detail = q(&[Axis::Domain, Axis::Sender, Axis::Message]);
    c.benchmark_group("detail")
        .bench_function("top_domain", |b| {
            b.iter(|| black_box(m.node_detail(&detail, top_step).unwrap()))
        });
}

criterion_group!(group, benches);
criterion_main!(group);
