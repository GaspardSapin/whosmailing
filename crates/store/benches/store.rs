//! SQLite store benchmarks (spec §8): `store/write_100k`, `store/reload_1m`.
//!
//! Default demo seed; databases live in a temporary directory.

use std::hint::black_box;

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use whosmailing_model::{DemoConfig, generate};
use whosmailing_store::Store;

fn benches(c: &mut Criterion) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut group = c.benchmark_group("store");
    group.sample_size(10);

    // Write: save_model of 100k demo rows into a fresh database file per iteration.
    let model_100k = generate(&DemoConfig {
        count: 100_000,
        ..DemoConfig::default()
    });
    let mut n = 0u32;
    group.bench_function("write_100k", |b| {
        b.iter_batched(
            || {
                n += 1;
                let path = dir.path().join(format!("write_{n}.db"));
                Store::open(&path).expect("open")
            },
            |mut store| black_box(store.save_model(&model_100k).expect("save")),
            BatchSize::PerIteration,
        );
    });
    drop(model_100k);

    // Reload: open + load_model of a 1M-row database written once.
    let path = dir.path().join("reload_1m.db");
    {
        let model = generate(&DemoConfig::default());
        let mut store = Store::open(&path).expect("open");
        store.save_model(&model).expect("save");
    }
    group.bench_function("reload_1m", |b| {
        b.iter(|| {
            let store = Store::open(&path).expect("open");
            black_box(store.load_model().expect("load"))
        });
    });
    group.finish();
}

criterion_group!(group, benches);
criterion_main!(group);
