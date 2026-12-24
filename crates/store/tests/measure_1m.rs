//! One-off measurement at 1M demo rows (ignored by default; run in release):
//!
//! ```sh
//! cargo test --release -p whosmailing-store --test measure_1m -- --ignored --nocapture
//! ```
//! Prints save time, reload time (best and median of 5), DB file size and the
//! `< 2 s` reload verdict (spec §5.3 snapshot decision).

mod common;

use std::time::Instant;

use whosmailing_model::{DemoConfig, generate};
use whosmailing_store::Store;

#[test]
#[ignore = "1M-row measurement; run with --release --ignored --nocapture"]
fn measure_save_and_reload_1m() {
    let cfg = DemoConfig::default();
    let t = Instant::now();
    let model = generate(&cfg);
    let gen_ms = t.elapsed().as_millis();

    let (_dir, path) = common::temp_db("measure.db");
    let mut store = Store::open(&path).unwrap();
    let acc = store.ensure_account(&cfg.account).unwrap();
    store
        .ensure_mailbox(acc, whosmailing_model::demo::DEMO_MAILBOX, 1)
        .unwrap();
    let t = Instant::now();
    let stats = store.save_model(&model).unwrap();
    let save_ms = t.elapsed().as_millis();
    drop(store);
    let db_bytes = std::fs::metadata(&path).unwrap().len();

    let mut reload_ms = Vec::new();
    for _ in 0..5 {
        let t = Instant::now();
        let store = Store::open(&path).unwrap();
        let loaded = store.load_model().unwrap();
        reload_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(loaded.len(), model.len());
    }
    let loaded = Store::open(&path).unwrap().load_model().unwrap();
    assert_eq!(loaded, model);
    reload_ms.sort_by(f64::total_cmp);

    println!("rows               : {}", model.len());
    println!("generate           : {gen_ms} ms");
    println!(
        "save_model         : {save_ms} ms ({} tx, {:.0} rows/s)",
        stats.transactions,
        f64::from(stats.rows) / (save_ms.max(1) as f64 / 1000.0)
    );
    println!(
        "db file            : {db_bytes} bytes ({:.1} MiB, {:.1} B/row)",
        db_bytes as f64 / 1_048_576.0,
        db_bytes as f64 / f64::from(model.len())
    );
    println!(
        "reload (open+load) : best {:.0} ms, median {:.0} ms, worst {:.0} ms",
        reload_ms[0], reload_ms[2], reload_ms[4]
    );
    println!("reload < 2 s       : {}", reload_ms[2] < 2000.0);
}
