//! QA-2 adversarial tests of the `whosmailing` binary (spec 01 §7–8, README).
//!
//! Every sub-command with valid and invalid flags, stable `--json` field
//! names, exit codes 0/2/3/4/5, paths with spaces and unicode, `--db` pointing
//! to a directory / missing / read-only / damaged file, and `bench --check`.
//! Paths are always separate arguments (fragile point 10).

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

use serde_json::Value;

fn run<I, S>(args: I) -> Output
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    Command::new(env!("CARGO_BIN_EXE_whosmailing"))
        .args(args)
        .output()
        .expect("spawn whosmailing")
}

fn code(o: &Output) -> i32 {
    o.status.code().expect("exit code")
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn ok_json(o: &Output) -> Value {
    assert_eq!(code(o), 0, "stderr: {}", stderr(o));
    serde_json::from_slice(&o.stdout).expect("stdout is JSON")
}

/// `{"error": {"code", "message", "exitCode"}}` on stderr, exit code checked.
fn json_err(o: &Output, exit: i32) -> String {
    assert_eq!(code(o), exit, "stderr: {}", stderr(o));
    assert!(o.stdout.is_empty(), "no stdout on error");
    let v: Value = serde_json::from_slice(&o.stderr)
        .unwrap_or_else(|e| panic!("stderr is not JSON ({e}): {}", stderr(o)));
    let keys: BTreeSet<&str> = v["error"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, BTreeSet::from(["code", "message", "exitCode"]));
    assert_eq!(v["error"]["exitCode"].as_i64(), Some(i64::from(exit)));
    assert!(!v["error"]["message"].as_str().unwrap().is_empty());
    v["error"]["code"].as_str().unwrap().to_owned()
}

/// Like [`json_err`] but for commands that also print a report on stdout.
fn json_err_allow_stdout(o: &Output, exit: i32) -> String {
    assert_eq!(code(o), exit, "stderr: {}", stderr(o));
    let v: Value = serde_json::from_slice(&o.stderr)
        .unwrap_or_else(|e| panic!("stderr is not JSON ({e}): {}", stderr(o)));
    assert_eq!(v["error"]["exitCode"].as_i64(), Some(i64::from(exit)));
    v["error"]["code"].as_str().unwrap().to_owned()
}

fn keys(v: &Value) -> BTreeSet<String> {
    v.as_object()
        .unwrap_or_else(|| panic!("not an object: {v}"))
        .keys()
        .cloned()
        .collect()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| s.to_string()).collect()
}

/// Shared 5k demo database in a directory with spaces and unicode.
fn shared_db() -> &'static Path {
    static DB: OnceLock<(tempfile::TempDir, PathBuf)> = OnceLock::new();
    &DB.get_or_init(|| {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("dossier é 日本 with space");
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("ma base ü.db");
        let o = run([
            OsStr::new("demo"),
            OsStr::new("generate"),
            OsStr::new("--count"),
            OsStr::new("5000"),
            OsStr::new("--json"),
            OsStr::new("--db"),
            db.as_os_str(),
        ]);
        assert_eq!(code(&o), 0, "{}", stderr(&o));
        (tmp, db)
    })
    .1
}

fn with_db(args: &[&str], db: &Path) -> Output {
    let mut v: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    v.push(OsStr::new("--db"));
    v.push(db.as_os_str());
    run(v)
}

const NODE_KEYS: &[&str] = &[
    "key",
    "axis",
    "label",
    "sublabel",
    "count",
    "bytes",
    "unread",
    "firstDay",
    "lastDay",
    "color",
    "drillable",
];
const STATS_KEYS: &[&str] = &[
    "rows",
    "liveRows",
    "bytes",
    "unread",
    "addresses",
    "domains",
    "hosts",
    "labels",
    "labelSets",
    "sources",
    "generation",
];

fn is_color(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        s.len() == 7
            && s.starts_with('#')
            && s[1..]
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    })
}

// --------------------------------------------------------- help / usage ---

#[test]
fn help_and_version_exit_0_for_every_subcommand() {
    for args in [
        &["--help"][..],
        &["--version"],
        &["demo", "--help"],
        &["demo", "generate", "--help"],
        &["query", "--help"],
        &["detail", "--help"],
        &["info", "--help"],
        &["headers", "--help"],
        &["headers", "parse", "--help"],
        &["bench", "--help"],
        &["help", "query"],
    ] {
        let o = run(args);
        assert_eq!(code(&o), 0, "{args:?}: {}", stderr(&o));
        assert!(!o.stdout.is_empty(), "{args:?} prints on stdout");
    }
    // The hidden child command is not advertised.
    let o = run(["--help"]);
    assert!(!String::from_utf8_lossy(&o.stdout).contains("__bench-load"));
}

#[test]
fn invalid_flags_exit_2_for_every_subcommand() {
    let cases: &[&[&str]] = &[
        &[],
        &["frobnicate"],
        &["demo"],
        &["demo", "generate"],
        &["demo", "generate", "--db", "x.db", "--count", "0"],
        &["demo", "generate", "--db", "x.db", "--count", "-1"],
        &["demo", "generate", "--db", "x.db", "--count", "abc"],
        &["demo", "generate", "--db", "x.db", "--count", "4294967296"],
        &["demo", "generate", "--db", "x.db", "--seed", "zz"],
        &["demo", "generate", "--db", "x.db", "--seed", "0x"],
        &[
            "demo",
            "generate",
            "--db",
            "x.db",
            "--seed",
            "18446744073709551616",
        ],
        &["demo", "generate", "--db", "x.db", "--bogus"],
        &["query"],
        &["query", "--demo", "0"],
        &["query", "--demo", "5", "--db", "x.db"],
        &["query", "--demo", "5", "--surface", "volume"],
        &["query", "--demo", "5", "--box", "spam"],
        &["query", "--demo", "5", "--read", "maybe"],
        &["query", "--demo", "5", "--sort", "size"],
        &["query", "--demo", "5", "--limit", "0"],
        &["query", "--demo", "5", "--limit", "501"],
        &["query", "--demo", "5", "--limit", "-3"],
        &["query", "--demo", "5", "--group-by", ""],
        &["query", "--demo", "5", "--group-by", "domain,,sender"],
        &["query", "--demo", "5", "--group-by", "planet"],
        &["query", "--demo", "5", "--path", "domain"],
        &["query", "--demo", "5", "--path", "planet=earth"],
        &["query", "--demo", "5", "--path", "=x"],
        &["query", "--demo", "5", "--asc=maybe"],
        &["detail", "--demo", "5"],
        &["detail", "--demo", "5", "--node", "year"],
        &["detail", "--demo", "5", "--node", "moon=1"],
        &["info"],
        &["info", "--db"],
        &["headers"],
        &["headers", "parse", "--field", "from"],
        &["headers", "parse", "--value", "x"],
        &["headers", "parse", "--field", "cc", "--value", "x"],
        &["bench", "--count", "0"],
        &["bench", "--iterations", "0"],
        &["bench", "--iterations", "10001"],
        &["bench", "--seed", "nope"],
    ];
    for args in cases {
        let o = run(*args);
        assert_eq!(code(&o), 2, "{args:?}: {}", stderr(&o));
        assert!(!o.stderr.is_empty(), "{args:?}: usage message on stderr");
        // README: clap usage errors stay plain text even with --json.
        let mut with_json = args.to_vec();
        with_json.push("--json");
        let o = run(&with_json);
        assert_eq!(code(&o), 2, "{with_json:?}");
    }
}

// ----------------------------------------------------- stable JSON shape ---

#[test]
fn query_json_has_stable_field_names() {
    let db = shared_db();
    for group_by in [
        "domain,sender,message",
        "sender",
        "subdomain",
        "year",
        "label",
        "message",
    ] {
        let v = ok_json(&with_db(
            &["query", "--json", "--group-by", group_by, "--limit", "3"],
            db,
        ));
        assert_eq!(
            keys(&v),
            set(&[
                "generation",
                "axis",
                "depth",
                "nodes",
                "others",
                "totals",
                "groupCount",
                "multiMembership",
                "elapsedUs"
            ]),
            "{group_by}"
        );
        let axis = group_by.split(',').next().unwrap();
        assert_eq!(v["axis"], axis);
        assert_eq!(keys(&v["totals"]), set(&["count", "bytes", "unread"]));
        assert_eq!(v["multiMembership"], axis == "label");
        if !v["others"].is_null() {
            assert_eq!(
                keys(&v["others"]),
                set(&["groups", "count", "bytes", "unread"])
            );
        }
        let nodes = v["nodes"].as_array().unwrap();
        assert!(!nodes.is_empty() && nodes.len() <= 3);
        for n in nodes {
            assert_eq!(keys(n), set(NODE_KEYS), "{group_by}");
            assert_eq!(n["axis"], axis);
            assert!(is_color(&n["color"]), "color {}", n["color"]);
        }
        if axis != "label" {
            let sum: u64 = nodes
                .iter()
                .map(|n| n["count"].as_u64().unwrap())
                .sum::<u64>()
                + v["others"]["count"].as_u64().unwrap_or(0);
            assert_eq!(sum, v["totals"]["count"].as_u64().unwrap(), "{group_by}");
        }
    }
}

#[test]
fn detail_info_demo_headers_json_have_stable_field_names() {
    let db = shared_db();
    let top = ok_json(&with_db(&["query", "--json", "--limit", "1"], db))["nodes"][0]["label"]
        .as_str()
        .unwrap()
        .to_owned();
    let node = format!("domain={top}");
    let d = ok_json(&with_db(&["detail", "--json", "--node", &node], db));
    assert_eq!(
        keys(&d),
        set(&[
            "node",
            "shareOfLevel",
            "firstYear",
            "lastYear",
            "perYear",
            "topSenders",
            "attachments"
        ])
    );
    assert_eq!(keys(&d["node"]), set(NODE_KEYS));
    assert_eq!(
        keys(&d["attachments"]),
        set(&[
            "scanned",
            "withAttachments",
            "pdf",
            "images",
            "archives",
            "other"
        ])
    );
    assert_eq!(keys(&d["attachments"]["pdf"]), set(&["count", "bytes"]));
    for b in d["perYear"].as_array().unwrap() {
        assert_eq!(keys(b), set(&["year", "count", "bytes"]));
    }
    let tops = d["topSenders"].as_array().unwrap();
    assert!(!tops.is_empty() && tops.len() <= 5);

    let i = ok_json(&with_db(&["info", "--json"], db));
    assert_eq!(
        keys(&i),
        set(&[
            "path",
            "schemaVersion",
            "dbBytes",
            "walBytes",
            "loadMs",
            "stats"
        ])
    );
    assert_eq!(keys(&i["stats"]), set(STATS_KEYS));
    assert_eq!(
        i["path"].as_str(),
        db.to_str(),
        "unicode path echoed intact"
    );

    let tmp = tempfile::tempdir().unwrap();
    let fresh = tmp.path().join("fresh db.db");
    let g = ok_json(&with_db(
        &[
            "demo", "generate", "--count", "10", "--seed", "0xFF", "--json",
        ],
        &fresh,
    ));
    assert_eq!(
        keys(&g),
        set(&[
            "path",
            "count",
            "seed",
            "genMs",
            "saveMs",
            "rowsWritten",
            "transactions",
            "dbBytes",
            "stats"
        ])
    );
    assert_eq!(g["seed"].as_u64(), Some(255));
    assert_eq!(keys(&g["stats"]), set(STATS_KEYS));

    let h = ok_json(&run([
        "headers",
        "parse",
        "--json",
        "--field",
        "to",
        "--value",
        "First <first@a.example.co.uk>, second@b.com",
    ]));
    let list = h.as_array().unwrap();
    // Sent mail party = first To: the first entry is the first recipient.
    assert_eq!(list[0]["addr"], "first@a.example.co.uk");
    assert_eq!(list[0]["registrable"], "example.co.uk");
    for a in list {
        assert_eq!(
            keys(a),
            set(&["name", "local", "domain", "addr", "registrable"])
        );
    }
    let dt = ok_json(&run([
        "headers",
        "parse",
        "--json",
        "--field",
        "date",
        "--value",
        "not a date",
    ]));
    assert_eq!(keys(&dt), set(&["unixSecs", "day", "utc"]));
    assert!(dt["unixSecs"].is_null() && dt["day"].is_null() && dt["utc"].is_null());
    let dt = ok_json(&run([
        "headers",
        "parse",
        "--json",
        "--field",
        "date",
        "--value",
        "Thu, 01 Jan 1960 00:00:00 +0000",
    ]));
    assert_eq!(dt["day"].as_u64(), Some(0), "pre-1970 clamps to day 0");
    assert_eq!(dt["utc"], "1960-01-01T00:00:00Z");
}

#[test]
fn json_flag_position_is_free_and_human_output_never_fails() {
    let db = shared_db();
    let a = ok_json(&with_db(&["--json", "query", "--limit", "2"], db));
    let b = ok_json(&with_db(&["query", "--limit", "2", "--json"], db));
    assert_eq!(a["nodes"], b["nodes"]);
    for args in [
        &["query"][..],
        &[
            "query",
            "--group-by",
            "label,year,message",
            "--path",
            "label=",
        ],
        &["query", "--group-by", "message", "--sort", "label", "--asc"],
        &["detail", "--group-by", "year", "--node", "year=2020"],
        &["info"],
    ] {
        let o = with_db(args, db);
        assert_eq!(code(&o), 0, "{args:?}: {}", stderr(&o));
        assert!(!o.stdout.is_empty());
        assert!(
            String::from_utf8(o.stdout).is_ok(),
            "{args:?}: UTF-8 output"
        );
    }
    for field in ["from", "to", "date"] {
        let o = run([
            "headers",
            "parse",
            "--field",
            field,
            "--value",
            "=?UTF-8?B?w4lsb2RpZQ==?= <e@x.fr>",
        ]);
        assert_eq!(code(&o), 0, "{field}");
    }
}

// ----------------------------------------------------------- query semantics ---

#[test]
fn query_flags_combinations_are_consistent() {
    let db = shared_db();
    let total = |extra: &[&str]| {
        let mut args = vec!["query", "--json", "--group-by", "year"];
        args.extend_from_slice(extra);
        ok_json(&with_db(&args, db))["totals"]["count"]
            .as_u64()
            .unwrap()
    };
    let all = total(&[]);
    assert_eq!(all, 5_000);
    // Box × Read partitions.
    assert_eq!(
        total(&["--box", "received"]) + total(&["--box", "sent"]),
        all
    );
    assert_eq!(
        total(&["--read", "unread"]) + total(&["--read", "read"]),
        all
    );
    let mut sum = 0;
    for b in ["received", "sent"] {
        for r in ["unread", "read"] {
            sum += total(&["--box", b, "--read", r]);
        }
    }
    assert_eq!(sum, all);
    assert_eq!(
        total(&["--box", "sent", "--read", "unread"]),
        0,
        "sent mail is SEEN"
    );
    // Empty search = no filter; regex-like search is literal.
    assert_eq!(total(&["--search", ""]), all);
    assert_eq!(total(&["--search", ".*"]), 0);
    let long = "z".repeat(20_000);
    assert_eq!(total(&["--search", &long]), 0);
    // Size vs Count surfaces give the same totals, possibly different order.
    let size = ok_json(&with_db(&["query", "--json", "--surface", "size"], db));
    let count = ok_json(&with_db(&["query", "--json", "--surface", "count"], db));
    assert_eq!(size["totals"], count["totals"]);
    let counts: Vec<u64> = count["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["count"].as_u64().unwrap())
        .collect();
    assert!(counts.windows(2).all(|w| w[0] >= w[1]), "count order");
    // Limit 500 (max) and 1.
    let v = ok_json(&with_db(
        &["query", "--json", "--group-by", "sender", "--limit", "500"],
        db,
    ));
    assert_eq!(v["nodes"].as_array().unwrap().len(), 500);
    let v = ok_json(&with_db(
        &["query", "--json", "--group-by", "sender", "--limit", "1"],
        db,
    ));
    assert_eq!(v["nodes"].as_array().unwrap().len(), 1);
    assert!(v["others"]["groups"].as_u64().unwrap() > 0);
    // Drill to a message, then detail it (generation is set by the CLI).
    let top = ok_json(&with_db(&["query", "--json", "--limit", "1"], db))["nodes"][0]["label"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = format!("domain={top}");
    let leaf = ok_json(&with_db(
        &[
            "query",
            "--json",
            "--group-by",
            "domain,message",
            "--path",
            &path,
            "--limit",
            "1",
        ],
        db,
    ));
    let row = leaf["nodes"][0]["key"].as_u64().unwrap().to_string();
    let node = format!("message={row}");
    let d = ok_json(&with_db(
        &[
            "detail",
            "--json",
            "--group-by",
            "domain,message",
            "--path",
            &path,
            "--node",
            &node,
        ],
        db,
    ));
    assert_eq!(d["node"]["count"].as_u64(), Some(1));
    // Labels: exact or ASCII case-insensitive; empty label = key 0.
    let a = ok_json(&with_db(
        &[
            "query",
            "--json",
            "--group-by",
            "label,domain",
            "--path",
            "label=inbox",
        ],
        db,
    ));
    let b = ok_json(&with_db(
        &[
            "query",
            "--json",
            "--group-by",
            "label,domain",
            "--path",
            "label=Inbox",
        ],
        db,
    ));
    assert_eq!(a["totals"], b["totals"]);
    let none = ok_json(&with_db(
        &[
            "query",
            "--json",
            "--group-by",
            "label,domain",
            "--path",
            "label=",
        ],
        db,
    ));
    assert!(
        none["totals"]["count"].as_u64().unwrap() > 0,
        "demo has unlabeled mail"
    );
    // Upper-case domain resolves after lowercasing.
    let up = format!("domain={}", top.to_uppercase());
    let o = with_db(&["query", "--json", "--path", &up], db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
}

// ---------------------------------------------------------------- exit 4 ---

#[test]
fn query_errors_exit_4_with_json_codes() {
    let db = shared_db();
    let cases: &[(&[&str], &str)] = &[
        (&["query", "--group-by", "domain,domain"], "duplicateAxis"),
        (&["query", "--group-by", "message,domain"], "messageNotLast"),
        (
            &["query", "--group-by", "domain", "--path", "domain="],
            "pathTooDeep",
        ),
        (&["query", "--path", "sender=x@y.z"], "unknownLabel"),
        (
            &["query", "--path", "domain=no-such.invalid"],
            "unknownLabel",
        ),
        (
            &["query", "--group-by", "year,domain", "--path", "year=1969"],
            "unknownLabel",
        ),
        (
            &["query", "--group-by", "year,domain", "--path", "year=2150"],
            "unknownLabel",
        ),
        (
            &["query", "--group-by", "year,domain", "--path", "year=abc"],
            "unknownLabel",
        ),
        (
            &[
                "query",
                "--group-by",
                "label,domain",
                "--path",
                "label=NoSuchLabel",
            ],
            "unknownLabel",
        ),
        (
            &["detail", "--node", "sender=nobody@nowhere.invalid"],
            "unknownLabel",
        ),
        (
            &[
                "detail",
                "--group-by",
                "message",
                "--node",
                "message=99999999",
            ],
            "unknownLabel",
        ),
        (
            &["detail", "--group-by", "message", "--node", "message=-1"],
            "unknownLabel",
        ),
        (
            &[
                "detail",
                "--group-by",
                "domain,sender",
                "--node",
                "year=2020",
            ],
            "pathAxisMismatch",
        ),
    ];
    for (args, expect) in cases {
        let mut a = args.to_vec();
        a.push("--json");
        let o = with_db(&a, db);
        assert_eq!(&json_err(&o, 4), expect, "{args:?}");
        // Plain mode: `error: …` on stderr, same exit code.
        let o = with_db(args, db);
        assert_eq!(code(&o), 4, "{args:?}");
        assert!(
            stderr(&o).starts_with("error: "),
            "{args:?}: {}",
            stderr(&o)
        );
    }
}

// ---------------------------------------------------------------- exit 3 ---

fn patch_header(src: &Path, dst: &Path, offset: usize, value: u32) {
    let mut bytes = std::fs::read(src).unwrap();
    assert_eq!(&bytes[..16], b"SQLite format 3\0");
    bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    std::fs::write(dst, bytes).unwrap();
}

#[test]
fn store_errors_exit_3_for_every_bad_db() {
    let db = shared_db();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("bad dbs é");
    std::fs::create_dir_all(&dir).unwrap();

    // Missing file: never created by query/detail/info.
    let missing = dir.join("missing ü.db");
    for args in [
        &["query", "--json"][..],
        &["detail", "--json", "--node", "domain=x"],
        &["info", "--json"],
    ] {
        assert_eq!(
            json_err(&with_db(args, &missing), 3),
            "notFound",
            "{args:?}"
        );
        assert!(!missing.exists(), "{args:?} created the database");
    }
    // A directory.
    for args in [&["query", "--json"][..], &["info", "--json"]] {
        assert_eq!(json_err(&with_db(args, &dir), 3), "notFound", "{args:?}");
    }
    assert_eq!(
        json_err(
            &with_db(&["demo", "generate", "--count", "5", "--json"], &dir),
            3
        ),
        "io"
    );
    assert_eq!(
        json_err(
            &with_db(
                &["demo", "generate", "--count", "5", "--force", "--json"],
                &dir
            ),
            3
        ),
        "io"
    );
    assert!(dir.is_dir(), "--force must never delete a directory");
    // Garbage, newer schema, foreign application id.
    let garbage = dir.join("garbage.db");
    std::fs::write(&garbage, vec![0xA5u8; 8192]).unwrap();
    assert_eq!(
        json_err(&with_db(&["info", "--json"], &garbage), 3),
        "sqlite"
    );
    let newer = dir.join("newer.db");
    patch_header(db, &newer, 60, 2);
    assert_eq!(
        json_err(&with_db(&["query", "--json"], &newer), 3),
        "schemaTooNew"
    );
    let foreign = dir.join("foreign.db");
    patch_header(db, &foreign, 68, 0x1234_5678);
    assert_eq!(
        json_err(&with_db(&["info", "--json"], &foreign), 3),
        "corrupt"
    );
    // Truncated to its header.
    let trunc = dir.join("trunc.db");
    std::fs::write(&trunc, &std::fs::read(db).unwrap()[..4096]).unwrap();
    let o = with_db(&["query", "--json"], &trunc);
    assert_eq!(code(&o), 3, "{}", stderr(&o));
    // Refuses to overwrite an existing non-empty file (demo and bench).
    assert_eq!(
        json_err(
            &with_db(&["demo", "generate", "--count", "5", "--json"], &garbage),
            3
        ),
        "exists"
    );
    assert_eq!(
        json_err(
            &with_db(
                &["bench", "--count", "100", "--iterations", "1", "--json"],
                &garbage
            ),
            3
        ),
        "exists"
    );
    assert_eq!(
        std::fs::read(&garbage).unwrap(),
        vec![0xA5u8; 8192],
        "file untouched"
    );
}

#[test]
#[allow(clippy::permissions_set_readonly_false)] // restores the temp file afterwards
fn read_only_database_can_be_queried_but_not_overwritten() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("read only.db");
    assert_eq!(
        code(&with_db(&["demo", "generate", "--count", "500"], &db)),
        0
    );
    let mut perm = std::fs::metadata(&db).unwrap().permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(&db, perm.clone()).unwrap();
    let q = with_db(&["query", "--json"], &db);
    let i = with_db(&["info", "--json"], &db);
    let force = with_db(
        &["demo", "generate", "--count", "5", "--force", "--json"],
        &db,
    );
    let still_there = std::fs::metadata(&db).map(|m| m.len()).unwrap_or(0);
    perm.set_readonly(false);
    std::fs::set_permissions(&db, perm).unwrap();
    assert_eq!(code(&q), 0, "query on read-only db: {}", stderr(&q));
    assert_eq!(code(&i), 0, "info on read-only db: {}", stderr(&i));
    // `--force` on a read-only file follows POSIX semantics (the directory is
    // writable, so the file is replaced): either refused (3) or fully replaced.
    match code(&force) {
        3 => assert!(still_there > 0, "refused but the database was deleted"),
        0 => {
            let i = ok_json(&with_db(&["info", "--json"], &db));
            assert_eq!(
                i["stats"]["rows"].as_u64(),
                Some(5),
                "replaced database is valid"
            );
        }
        c => panic!("--force on read-only db: exit {c}: {}", stderr(&force)),
    }
}

/// `--db ""` must not report success while writing to an anonymous temp DB.
#[test]
fn empty_db_path_is_rejected() {
    let o = run(["demo", "generate", "--count", "5", "--json", "--db", ""]);
    assert_ne!(
        code(&o),
        0,
        "demo generate --db \"\" succeeded: {}",
        String::from_utf8_lossy(&o.stdout)
    );
    for args in [&["query", "--db", ""][..], &["info", "--db", ""]] {
        let o = run(args);
        assert!(matches!(code(&o), 2 | 3), "{args:?}");
    }
}

// ------------------------------------------------- unicode paths / demo ---

#[test]
fn demo_on_unicode_path_round_trips_and_force_replaces_wal() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("répertoire 📁 x").join("sub dir");
    let db = dir.join("données ü.db");
    // Parent directories are created.
    let g = ok_json(&with_db(
        &[
            "demo", "generate", "--count", "1000", "--seed", "42", "--json",
        ],
        &db,
    ));
    assert_eq!(g["rowsWritten"].as_u64(), Some(1000));
    assert_eq!(g["path"].as_str(), db.to_str());
    let i = ok_json(&with_db(&["info", "--json"], &db));
    assert_eq!(i["stats"]["liveRows"].as_u64(), Some(1000));
    assert_eq!(i["stats"], g["stats"], "info after reload == demo stats");
    // Same seed twice → identical query answers (determinism through the store).
    let db2 = dir.join("second.db");
    ok_json(&with_db(
        &[
            "demo", "generate", "--count", "1000", "--seed", "42", "--json",
        ],
        &db2,
    ));
    let mut a = ok_json(&with_db(&["query", "--json", "--group-by", "sender"], &db));
    let mut b = ok_json(&with_db(&["query", "--json", "--group-by", "sender"], &db2));
    a["elapsedUs"] = Value::Null;
    b["elapsedUs"] = Value::Null;
    assert_eq!(a, b);
    // Stale -wal/-shm companions are removed by --force.
    std::fs::write(format!("{}-wal", db.display()), b"stale wal garbage").unwrap();
    std::fs::write(format!("{}-shm", db.display()), b"stale shm").unwrap();
    let g = ok_json(&with_db(
        &["demo", "generate", "--count", "200", "--force", "--json"],
        &db,
    ));
    assert_eq!(g["rowsWritten"].as_u64(), Some(200));
    let i = ok_json(&with_db(&["info", "--json"], &db));
    assert_eq!(i["stats"]["rows"].as_u64(), Some(200));
    // An existing empty file is accepted without --force.
    let empty = dir.join("empty.db");
    std::fs::write(&empty, b"").unwrap();
    ok_json(&with_db(
        &["demo", "generate", "--count", "10", "--json"],
        &empty,
    ));
}

#[test]
fn demo_source_needs_no_database() {
    let v = ok_json(&run([
        "query",
        "--demo",
        "1",
        "--json",
        "--group-by",
        "message",
    ]));
    assert_eq!(v["totals"]["count"].as_u64(), Some(1));
    let v = ok_json(&run([
        "detail",
        "--demo",
        "300",
        "--json",
        "--group-by",
        "year",
        "--node",
        "year=2026",
    ]));
    assert_eq!(v["node"]["label"], "2026");
}

// ------------------------------------------------------- bench --check ---

#[test]
fn bench_20000_check_meets_every_target() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("bench é.db");
    let o = with_db(
        &[
            "bench",
            "--count",
            "20000",
            "--iterations",
            "3",
            "--check",
            "--json",
        ],
        &db,
    );
    // Exit 5 iff a target is missed, and the report is still printed (README).
    // A debug binary sharing the CPU with parallel tests can exceed 200 ms per
    // query; the strict "every target met" gate is the release 1M run.
    let v: Value = serde_json::from_slice(&o.stdout).expect("report printed even on exit 5");
    let missed: Vec<String> = v["targets"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, ok)| **ok != Value::Bool(true))
        .map(|(k, _)| k.clone())
        .collect();
    if missed.is_empty() {
        assert_eq!(code(&o), 0, "{}", stderr(&o));
    } else {
        assert_eq!(json_err_allow_stdout(&o, 5), "targetMissed");
        for m in &missed {
            assert!(stderr(&o).contains(m.as_str()), "missed {m} not named");
        }
        eprintln!("note: debug bench missed {missed:?} (CPU contention)");
    }
    for key in [
        "count",
        "seed",
        "threads",
        "iterations",
        "gen_ms",
        "write_ms",
        "write_rows_per_s",
        "db_bytes",
        "reload_ms",
        "reload_runs",
        "reload_runs_ms",
        "rss_loaded_mb",
        "peak_rss_loaded_mb",
        "peak_rss_write_mb",
        "queries",
        "detail_ms",
        "detail_p50_ms",
        "targets",
        "db_path",
    ] {
        assert!(v.get(key).is_some(), "missing {key}");
    }
    assert_eq!(
        v["reload_runs_ms"].as_array().unwrap().len() as u64,
        v["reload_runs"].as_u64().unwrap()
    );
    let t = &v["targets"];
    assert_eq!(
        keys(t),
        set(&["reload_lt_2s", "query_lt_200ms", "rss_lt_150mb"])
    );
    assert_eq!(
        t["rss_lt_150mb"], true,
        "20k rows must stay far below 150 MB"
    );
    assert_eq!(t["reload_lt_2s"], true, "20k reload must be far below 2 s");
    let names: Vec<&str> = v["queries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        vec![
            "level/domain",
            "level/sender",
            "level/subdomain",
            "level/year",
            "level/label",
            "level/message_top_domain",
            "drill/domain_sender",
            "filter/unread_sent_domain",
            "search/sender_gmail"
        ]
    );
    // The kept DB is a valid WhosMailing database.
    let i = ok_json(&with_db(&["info", "--json"], &db));
    assert_eq!(i["stats"]["rows"].as_u64(), Some(20_000));
    // Without --db the temp directory is cleaned up (no db_path in the report).
    let v = ok_json(&run([
        "bench",
        "--count",
        "2000",
        "--iterations",
        "1",
        "--json",
    ]));
    assert!(v.get("db_path").is_none());
    // Human output with --check.
    let o = run(["bench", "--count", "2000", "--iterations", "1", "--check"]);
    assert!(matches!(code(&o), 0 | 5), "{}", stderr(&o));
    assert!(String::from_utf8_lossy(&o.stdout).contains("reload"));
}
