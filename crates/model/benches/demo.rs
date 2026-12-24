//! Demo generator benchmark (spec §8): `demo/generate_1m` (sample size 10).
//!
//! Target: ≤ 0.3 s with `parallel`, ≤ 1.0 s with `--no-default-features`.

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use whosmailing_model::{DemoConfig, generate};

fn benches(c: &mut Criterion) {
    let cfg = DemoConfig::default();
    let mut g = c.benchmark_group("demo");
    g.sample_size(10);
    g.bench_function("generate_1m", |b| b.iter(|| black_box(generate(&cfg))));
    g.finish();
}

criterion_group!(group, benches);
criterion_main!(group);
