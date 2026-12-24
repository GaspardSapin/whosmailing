//! Smoke test of the `whosmailing` binary (spec §11 "cli"): a 20k demo database
//! in a temporary directory whose name contains a space (fragile point 10),
//! every path passed as a separate argument, never through a shell string.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use whosmailing_model::{Axis, LevelResult, NodeDetail};

const COUNT: u32 = 20_000;

fn whosmailing(args: &[&str], paths: &[(&str, &Path)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_whosmailing"));
    cmd.args(args);
    for (flag, path) in paths {
        cmd.arg(flag).arg(path);
    }
    cmd.output().expect("spawn whosmailing")
}

fn code(o: &Output) -> i32 {
    o.status.code().expect("exit code")
}

fn ok_json(o: &Output) -> Value {
    assert_eq!(code(o), 0, "stderr: {}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).expect("stdout is JSON")
}

/// `{"error": {"code", "message", "exitCode"}}` on stderr with `--json`.
fn err_code(o: &Output) -> String {
    let v: Value = serde_json::from_slice(&o.stderr).unwrap_or_else(|e| {
        panic!(
            "stderr is not JSON ({e}): {}",
            String::from_utf8_lossy(&o.stderr)
        )
    });
    assert_eq!(v["error"]["exitCode"].as_i64(), Some(i64::from(code(o))));
    v["error"]["code"].as_str().unwrap().to_owned()
}

fn temp_dir_with_space() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("dir with space");
    std::fs::create_dir_all(&dir).unwrap();
    (tmp, dir)
}

#[test]
fn demo_query_detail_info_pipeline() {
    let (_tmp, dir) = temp_dir_with_space();
    let db = dir.join("demo 20k.db");

    // demo generate
    let o = whosmailing(
        &["demo", "generate", "--count", "20000", "--json"],
        &[("--db", &db)],
    );
    let v = ok_json(&o);
    assert_eq!(v["rowsWritten"].as_u64(), Some(u64::from(COUNT)));
    assert_eq!(v["stats"]["rows"].as_u64(), Some(u64::from(COUNT)));
    assert!(db.is_file());

    // refuses to overwrite without --force (exit 3), accepts with --force
    let o = whosmailing(
        &["demo", "generate", "--count", "1000", "--json"],
        &[("--db", &db)],
    );
    assert_eq!(code(&o), 3);
    assert_eq!(err_code(&o), "exists");

    // query --json parses as LevelResult
    let o = whosmailing(&["query", "--json"], &[("--db", &db)]);
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    let level: LevelResult = serde_json::from_slice(&o.stdout).expect("LevelResult");
    assert_eq!(level.axis, Axis::Domain);
    assert_eq!(level.depth, 0);
    assert_eq!(level.totals.count, COUNT);
    assert!(!level.nodes.is_empty() && level.nodes.len() <= 50);
    let top = level.nodes[0].label.clone();
    assert!(!top.is_empty());

    // drill one level with a resolved path
    let path = format!("domain={top}");
    let o = whosmailing(
        &[
            "query",
            "--json",
            "--path",
            &path,
            "--limit",
            "5",
            "--surface",
            "count",
        ],
        &[("--db", &db)],
    );
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    let drill: LevelResult = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(drill.axis, Axis::Sender);
    assert_eq!(drill.depth, 1);
    assert!(drill.nodes.len() <= 5);
    assert_eq!(drill.totals.count, level.nodes[0].count);

    // year / label axes and human output
    let o = whosmailing(
        &["query", "--group-by", "year,label", "--path", "year=2024"],
        &[("--db", &db)],
    );
    assert_eq!(code(&o), 0);
    let text = String::from_utf8(o.stdout).unwrap();
    assert!(text.starts_with("Level 1 (label)"), "{text}");

    // detail --json parses as NodeDetail
    let node = format!("domain={top}");
    let o = whosmailing(&["detail", "--json", "--node", &node], &[("--db", &db)]);
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    let d: NodeDetail = serde_json::from_slice(&o.stdout).expect("NodeDetail");
    assert_eq!(d.node.label, top);
    assert!(d.share_of_level > 0.0 && d.share_of_level <= 1.0);
    assert!(!d.per_year.is_empty());

    // detail human output
    let o = whosmailing(&["detail", "--node", &node], &[("--db", &db)]);
    assert_eq!(code(&o), 0);
    assert!(String::from_utf8(o.stdout).unwrap().contains("Per year"));

    // info
    let v = ok_json(&whosmailing(&["info", "--json"], &[("--db", &db)]));
    assert_eq!(v["schemaVersion"].as_u64(), Some(1));
    assert_eq!(v["stats"]["liveRows"].as_u64(), Some(u64::from(COUNT)));
    assert!(v["dbBytes"].as_u64().unwrap() > 0);

    // exit 4: unknown label, duplicate axis, path deeper than group-by
    let o = whosmailing(
        &["query", "--json", "--path", "domain=no-such-domain.invalid"],
        &[("--db", &db)],
    );
    assert_eq!(code(&o), 4);
    assert_eq!(err_code(&o), "unknownLabel");
    let o = whosmailing(
        &["query", "--json", "--group-by", "domain,domain"],
        &[("--db", &db)],
    );
    assert_eq!(code(&o), 4);
    assert_eq!(err_code(&o), "duplicateAxis");
    let o = whosmailing(
        &[
            "detail",
            "--json",
            "--group-by",
            "domain",
            "--node",
            "sender=x@y.z",
        ],
        &[("--db", &db)],
    );
    assert_eq!(code(&o), 4);

    // --force overwrites
    let v = ok_json(&whosmailing(
        &["demo", "generate", "--count", "1000", "--force", "--json"],
        &[("--db", &db)],
    ));
    assert_eq!(v["rowsWritten"].as_u64(), Some(1000));
}

#[test]
fn headers_parse() {
    let v = ok_json(&whosmailing(
        &[
            "headers",
            "parse",
            "--json",
            "--field",
            "from",
            "--value",
            "\"Doe, John\" <John@News.Example.CO.UK>, b@y.com",
        ],
        &[],
    ));
    let list = v.as_array().expect("array");
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["addr"], "john@news.example.co.uk");
    assert_eq!(list[0]["name"], "Doe, John");
    assert_eq!(list[0]["domain"], "news.example.co.uk");
    assert_eq!(list[0]["registrable"], "example.co.uk");

    let v = ok_json(&whosmailing(
        &[
            "headers",
            "parse",
            "--json",
            "--field",
            "date",
            "--value",
            "Tue, 1 Dec 2026 10:20:30 +0100",
        ],
        &[],
    ));
    assert_eq!(v["utc"], "2026-12-01T09:20:30Z");

    let v = ok_json(&whosmailing(
        &[
            "headers",
            "parse",
            "--json",
            "--field",
            "to",
            "--value",
            "undisclosed-recipients:;",
        ],
        &[],
    ));
    assert_eq!(v.as_array().map(Vec::len), Some(0));
}

#[test]
fn bench_json() {
    let (_tmp, dir) = temp_dir_with_space();
    let db = dir.join("bench.db");
    let v = ok_json(&whosmailing(
        &["bench", "--count", "20000", "--iterations", "2", "--json"],
        &[("--db", &db)],
    ));
    assert_eq!(v["count"].as_u64(), Some(u64::from(COUNT)));
    for key in [
        "seed",
        "threads",
        "gen_ms",
        "write_ms",
        "write_rows_per_s",
        "db_bytes",
        "reload_ms",
        "rss_loaded_mb",
        "peak_rss_loaded_mb",
        "detail_ms",
    ] {
        assert!(!v[key].is_null(), "missing {key}");
    }
    let queries = v["queries"].as_array().expect("queries");
    assert_eq!(queries.len(), 9);
    for q in queries {
        assert!(q["name"].is_string() && q["p50_ms"].is_number() && q["max_ms"].is_number());
        assert!(q["p50_ms"].as_f64() <= q["max_ms"].as_f64());
    }
    for t in ["reload_lt_2s", "query_lt_200ms", "rss_lt_150mb"] {
        assert!(v["targets"][t].is_boolean(), "missing target {t}");
    }
    assert!(v["peak_rss_loaded_mb"].as_f64() >= v["rss_loaded_mb"].as_f64());
    // --db given: the database is kept
    assert!(db.is_file());
    assert_eq!(v["db_path"].as_str(), db.to_str());
}

#[test]
fn usage_errors_exit_2() {
    for args in [
        &["query", "--demo", "10", "--group-by", "planet"][..],
        &["query", "--demo", "10", "--limit", "0"],
        &["query"],
        &["frobnicate"],
        &["headers", "parse", "--field", "subject", "--value", "x"],
    ] {
        let o = whosmailing(args, &[]);
        assert_eq!(code(&o), 2, "{args:?}");
    }
    let o = whosmailing(&["--help"], &[]);
    assert_eq!(code(&o), 0);
}

#[test]
fn store_errors_exit_3() {
    let (_tmp, dir) = temp_dir_with_space();
    let missing = dir.join("missing.db");
    let o = whosmailing(&["info", "--json"], &[("--db", &missing)]);
    assert_eq!(code(&o), 3);
    assert_eq!(err_code(&o), "notFound");
    assert!(!missing.exists(), "info must not create a database");

    let garbage = dir.join("not a database.db");
    std::fs::write(&garbage, vec![b'x'; 4096]).unwrap();
    let o = whosmailing(&["query", "--json"], &[("--db", &garbage)]);
    assert_eq!(code(&o), 3);
    assert_eq!(err_code(&o), "sqlite");
}
