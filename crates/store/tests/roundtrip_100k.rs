//! Round trip at 100k demo rows: save → load gives identical columns, pools,
//! label sets, attachments and `query_level` results (spec §11, fragile point 1).

mod common;

use whosmailing_model::{Axis, DemoConfig, PathStep, Query, generate};
use whosmailing_store::{BATCH_ROWS, Store};

#[test]
fn roundtrip_100k_demo_rows() {
    let model = generate(&DemoConfig {
        count: 100_000,
        ..DemoConfig::default()
    });
    let (_dir, path) = common::temp_db("roundtrip.db");
    let mut store = Store::open(&path).unwrap();
    let account = store.ensure_account("demo@gmail.com").unwrap();
    assert_eq!(
        store
            .ensure_mailbox(account, whosmailing_model::demo::DEMO_MAILBOX, 1)
            .unwrap(),
        0
    );
    let stats = store.save_model(&model).unwrap();
    assert_eq!(stats.rows, 100_000);
    assert_eq!(stats.transactions, 100_000 / BATCH_ROWS);
    assert_eq!(store.message_count().unwrap(), 100_000);

    // WAL truncated by the checkpoint after save_model (fragile point 12).
    let wal = path.with_file_name("roundtrip.db-wal");
    let wal_len = std::fs::metadata(&wal).map_or(0, |m| m.len());
    assert_eq!(wal_len, 0, "WAL not truncated");

    drop(store);
    let store = Store::open(&path).unwrap();
    let loaded = store.load_model().unwrap();

    common::assert_same_data(&model, &loaded);
    assert_eq!(model, loaded, "Model::eq");
    assert!(loaded.attachment_table().len() > 10_000);
    common::assert_same_levels(&model, &loaded);

    // A drilled query, a detail and a filtered query agree as well.
    let top = common::level(&model, &Query::default()).nodes[0].key;
    let q = Query {
        path: vec![PathStep {
            axis: Axis::Domain,
            key: top,
        }],
        ..Query::default()
    };
    assert_eq!(common::level(&model, &q), common::level(&loaded, &q));
    let node = PathStep {
        axis: Axis::Domain,
        key: top,
    };
    assert_eq!(
        model.node_detail(&Query::default(), node).unwrap(),
        loaded.node_detail(&Query::default(), node).unwrap()
    );
    assert_eq!(model.stats(), loaded.stats());
}
