//! Shared helpers for the store integration tests.
#![allow(dead_code)]

use whosmailing_model::{Axis, LevelResult, Model, Query};

/// Asserts that two models hold identical columns, pools, side tables, label
/// sets and attachment summaries (generation and display-name log ignored).
pub fn assert_same_data(a: &Model, b: &Model) {
    assert_eq!(a.len(), b.len(), "row count");
    let (ca, cb) = (a.columns(), b.columns());
    assert_eq!(ca.uid(), cb.uid(), "uid column");
    assert_eq!(ca.gm_msgid(), cb.gm_msgid(), "gm_msgid column");
    assert_eq!(ca.src(), cb.src(), "src column");
    assert_eq!(ca.flags(), cb.flags(), "flags column");
    assert_eq!(ca.size(), cb.size(), "size column");
    assert_eq!(ca.day(), cb.day(), "day column");
    assert_eq!(ca.sender(), cb.sender(), "sender column");
    assert_eq!(ca.domain(), cb.domain(), "domain column");
    assert_eq!(ca.host(), cb.host(), "host column");
    assert_eq!(ca.labels(), cb.labels(), "labels column");
    let (da, db) = (a.dict(), b.dict());
    assert_eq!(da.addresses(), db.addresses(), "address pool");
    assert_eq!(da.names(), db.names(), "name pool");
    assert_eq!(da.hosts(), db.hosts(), "host pool");
    assert_eq!(da.domains(), db.domains(), "domain pool");
    assert_eq!(da.labels(), db.labels(), "label pool");
    assert_eq!(da.label_sets(), db.label_sets(), "label sets");
    assert_eq!(da.addr_names(), db.addr_names(), "addr_name");
    assert_eq!(da.addr_hosts(), db.addr_hosts(), "addr_host");
    assert_eq!(da.addr_domains(), db.addr_domains(), "addr_domain");
    assert_eq!(da.host_domains(), db.host_domains(), "host_domain");
    assert_eq!(
        a.attachment_table(),
        b.attachment_table(),
        "attachment table"
    );
}

/// `query_level` with the timing and generation zeroed (a reloaded model is
/// generation 0, a compacted original is not).
pub fn level(m: &Model, q: &Query) -> LevelResult {
    let mut r = m.query_level(q).expect("query_level");
    r.elapsed_us = 0;
    r.generation = 0;
    r
}

/// Asserts identical `query_level` results on each of the 6 axes.
pub fn assert_same_levels(a: &Model, b: &Model) {
    for axis in Axis::ALL {
        let q = Query {
            group_by: vec![axis],
            limit: 500,
            ..Query::default()
        };
        assert_eq!(level(a, &q), level(b, &q), "query_level on {axis}");
    }
}

/// A temporary database path (the directory lives as long as the guard).
pub fn temp_db(name: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(name);
    (dir, path)
}
