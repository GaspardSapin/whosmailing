//! String interning benchmarks (spec §8): `intern/addresses_200k` (200,000
//! distinct addresses into a fresh pool) and `intern/label_sets_1m_lookups`
//! (1,000,000 `intern_set` calls on already-interned sets).

use std::fmt::Write;
use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use whosmailing_model::{LabelSets, StrPool};

fn benches(c: &mut Criterion) {
    let addresses: Vec<String> = (0..200_000u32)
        .map(|i| {
            let mut s = String::new();
            let _ = write!(s, "user.{i}@host{}.example.com", i % 997);
            s
        })
        .collect();

    // 158 sets like the demo: optional label 1 + up to two of labels 2..=13.
    let mut sets = LabelSets::new();
    let mut templates: Vec<Vec<u32>> = Vec::new();
    for inbox in 0..2u32 {
        for a in 2..14u32 {
            for b in a..14u32 {
                let mut v = vec![a, b];
                if inbox == 1 {
                    v.push(1);
                }
                sets.intern_set(&mut v.clone());
                v.reverse();
                templates.push(v);
            }
        }
    }

    let mut g = c.benchmark_group("intern");
    g.bench_function("addresses_200k", |b| {
        b.iter(|| {
            let mut p = StrPool::with_capacity(addresses.len() + 1, 6 << 20);
            for a in &addresses {
                black_box(p.intern(a));
            }
            p
        })
    });
    g.bench_function("label_sets_1m_lookups", |b| {
        let mut scratch = Vec::with_capacity(4);
        b.iter(|| {
            let mut acc = 0u64;
            for i in 0..1_000_000usize {
                scratch.clear();
                scratch.extend_from_slice(&templates[i % templates.len()]);
                acc += u64::from(sets.intern_set(&mut scratch));
            }
            black_box(acc)
        })
    });
    g.finish();
}

criterion_group!(group, benches);
criterion_main!(group);
