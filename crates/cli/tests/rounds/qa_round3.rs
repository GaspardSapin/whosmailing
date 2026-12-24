//! QA-4 adversarial suite for the round-3 CLI behaviour: `--force` backup chain up to the
//! `.bak.100` cap, slots held by odd entries, canonical IDN hosts through model grouping,
//! store, and `query`, and Windows stream-name paths.
//!
//! Written against the documented behaviour (`crates/cli/README.md`, SECURITY.md), not the
//! implementation. Tests that expose a confirmed defect are `#[ignore = "QA: ..."]`.
//!
//! `StoreError::Timeout` cannot be provoked from the command line: it needs a pass longer
//! than the 10 s base budget and the only public call that can take that long on a hostile
//! file is `Store::message_count`, which no CLI command calls. The store suite holds the
//! (`#[ignore]`d, 75 s) end-to-end test; the CLI maps it to exit 3 through its wildcard arm.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use whosmailing_headers::{Address, first_address};
use whosmailing_model::demo::DEMO_MAILBOX;
use whosmailing_model::{Axis, MessageInput, Model, PartyInput, Query};
use whosmailing_store::Store;

// ----------------------------------------------------------------- helpers ---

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

fn with_db(args: &[&str], db: &Path) -> Output {
    let mut v: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    v.push(OsStr::new("--db"));
    v.push(db.as_os_str());
    run(v)
}

fn json_err(o: &Output, exit: i32) -> (String, String) {
    assert_eq!(code(o), exit, "stderr: {}", stderr(o));
    let v: Value = serde_json::from_slice(&o.stderr)
        .unwrap_or_else(|e| panic!("stderr is not JSON ({e}): {}", stderr(o)));
    assert_eq!(v["error"]["exitCode"].as_i64(), Some(i64::from(exit)));
    (
        v["error"]["code"].as_str().unwrap().to_owned(),
        v["error"]["message"].as_str().unwrap().to_owned(),
    )
}

fn side(path: &Path, suffix: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(suffix);
    p.into()
}

fn demo(db: &Path, count: &str) {
    let o = with_db(&["demo", "generate", "--count", count, "--json"], db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
}

fn force(db: &Path, count: &str) -> Output {
    with_db(
        &["demo", "generate", "--count", count, "--force", "--json"],
        db,
    )
}

fn rows(db: &Path) -> usize {
    Store::open_read_only(db)
        .unwrap_or_else(|e| panic!("{}: {e}", db.display()))
        .load_model()
        .unwrap()
        .len() as usize
}

/// Names in `dir`, without the empty `-wal` / `-shm` files read-only handles may leave.
fn listing(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| !n.ends_with("-wal") && !n.ends_with("-shm") && !n.ends_with(".lock"))
        .collect();
    v.sort();
    v
}

fn contents(dir: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap())
        // `<db>.lock` is the expected sidecar of the `demo generate` replace lock.
        .filter(|e| !e.file_name().to_string_lossy().ends_with(".lock"))
        .map(|e| {
            let bytes = if e.file_type().unwrap().is_dir() {
                None
            } else {
                std::fs::read(e.path()).ok()
            };
            (e.file_name().to_string_lossy().into_owned(), bytes)
        })
        .collect()
}

fn slot(n: u32) -> String {
    if n == 0 {
        ".bak".to_owned()
    } else {
        format!(".bak.{n}")
    }
}

// ============================================================ .bak.N chain ===

/// A real chain of generations past one digit: slots `.bak`, `.bak.1` .. `.bak.12` each keep
/// the generation they were given, byte for byte, and nothing else appears in the directory.
#[test]
fn c01_a_long_chain_keeps_every_generation_in_its_own_slot() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("chain base.db");
    demo(&db, "10");
    let mut generations: Vec<(PathBuf, Vec<u8>, usize)> = Vec::new();
    let mut previous = std::fs::read(&db).unwrap();
    let mut previous_rows = 10;
    for i in 0..13u32 {
        let next_rows = 11 + i as usize;
        let o = force(&db, &next_rows.to_string());
        assert_eq!(code(&o), 0, "run {i}: {}", stderr(&o));
        let bak = side(&db, &slot(i));
        assert_eq!(
            std::fs::read(&bak).unwrap(),
            previous,
            "slot {} holds the wrong bytes",
            slot(i)
        );
        generations.push((bak, previous, previous_rows));
        previous = std::fs::read(&db).unwrap();
        previous_rows = next_rows;
    }
    assert_eq!(rows(&db), previous_rows);
    for (bak, bytes, n) in &generations {
        assert_eq!(&std::fs::read(bak).unwrap(), bytes, "{}", bak.display());
        assert_eq!(rows(bak), *n, "{}", bak.display());
    }
    let mut expected: Vec<String> = (0..13)
        .map(|i| format!("chain base.db{}", slot(i)))
        .collect();
    expected.push("chain base.db".to_owned());
    expected.sort();
    assert_eq!(listing(tmp.path()), expected);
}

/// The cap is exact: with `.bak` and `.bak.1` .. `.bak.99` taken, the old database lands in
/// `.bak.100`, byte for byte; the very next `--force` is refused (`forceRefused`, exit 3, the
/// message names the cap) and changes nothing, in JSON and in human mode.
#[test]
fn c02_the_hundredth_slot_is_used_then_the_next_force_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("cap.db");
    demo(&db, "20");
    let original = std::fs::read(&db).unwrap();
    for n in 0..=99u32 {
        std::fs::write(side(&db, &slot(n)), format!("placeholder {n}")).unwrap();
    }
    assert!(!side(&db, ".bak.100").exists());

    let o = force(&db, "10");
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(std::fs::read(side(&db, ".bak.100")).unwrap(), original);
    assert_eq!(rows(&side(&db, ".bak.100")), 20);
    assert!(!side(&db, ".bak.101").exists());
    for n in 0..=99u32 {
        assert_eq!(
            std::fs::read(side(&db, &slot(n))).unwrap(),
            format!("placeholder {n}").into_bytes(),
            "slot {n} was touched"
        );
    }

    // All 101 names are taken now.
    let db_bytes = std::fs::read(&db).unwrap();
    let before = contents(tmp.path());
    let o = force(&db, "10");
    let (c, message) = json_err(&o, 3);
    assert_eq!(c, "forceRefused");
    assert!(
        message.contains("100"),
        "message must name the cap: {message}"
    );
    assert!(message.contains("taken"), "{message}");
    let human = with_db(&["demo", "generate", "--count", "10", "--force"], &db);
    assert_eq!(code(&human), 3, "{}", stderr(&human));
    assert!(stderr(&human).contains("100"), "{}", stderr(&human));
    assert_eq!(std::fs::read(&db).unwrap(), db_bytes, "database changed");
    assert_eq!(
        contents(tmp.path()),
        before,
        "directory changed by a refused --force"
    );
}

/// Freed slots are reused lowest first, whatever order they were freed in; a freed `.bak`
/// comes before any numbered slot.
#[test]
fn c03_freed_slots_are_refilled_lowest_first() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("gaps.db");
    demo(&db, "10");
    for i in 0..6u32 {
        let o = force(&db, &(11 + i).to_string());
        assert_eq!(code(&o), 0, "{}", stderr(&o));
    }
    // Slots 0..=5 are full (10..=15 rows); the live database has 16 rows.
    std::fs::remove_file(side(&db, ".bak.3")).unwrap();
    std::fs::remove_file(side(&db, ".bak.1")).unwrap();
    std::fs::remove_file(side(&db, ".bak")).unwrap();
    let rows_of_slot: BTreeMap<u32, usize> = (0..6u32)
        .filter(|n| ![0, 1, 3].contains(n))
        .map(|n| (n, rows(&side(&db, &slot(n)))))
        .collect();

    for (expected_slot, live_rows) in [(0u32, 16usize), (1, 30), (3, 31)] {
        let next = if live_rows == 16 { 30 } else { 31 };
        let o = force(&db, &next.to_string());
        assert_eq!(code(&o), 0, "{}", stderr(&o));
        assert_eq!(
            rows(&side(&db, &slot(expected_slot))),
            live_rows,
            "backup of the {live_rows}-row generation must be in {}",
            slot(expected_slot)
        );
    }
    // The untouched slots kept their own generation.
    for (n, r) in rows_of_slot {
        assert_eq!(rows(&side(&db, &slot(n))), r, "slot {n}");
    }
    // The next one has no gap left and goes to the end.
    let o = force(&db, "9");
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(rows(&side(&db, ".bak.6")), 31);
}

/// A slot is "taken" by anything: a directory, a stray `-wal` / `-shm`, a dangling link.
/// The old database moves on to the next free number and every such entry is untouched.
#[test]
fn c04_slots_held_by_odd_entries_are_skipped_and_left_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("odd.db");
    demo(&db, "25");
    let original = std::fs::read(&db).unwrap();
    std::fs::write(side(&db, ".bak"), b"manual backup").unwrap();
    std::fs::create_dir(side(&db, ".bak.1")).unwrap();
    std::fs::write(side(&db, ".bak.1").join("keep.txt"), b"inside").unwrap();
    std::fs::write(side(&db, ".bak.2-wal"), b"stray wal").unwrap();
    std::fs::write(side(&db, ".bak.3-shm"), b"stray shm").unwrap();
    let dangling = side(&db, ".bak.4");
    let linked = {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(tmp.path().join("nowhere"), &dangling).is_ok()
        }
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_file(tmp.path().join("nowhere"), &dangling).is_ok()
        }
        #[cfg(not(any(unix, windows)))]
        {
            false
        }
    };
    let expected_slot = if linked { 5 } else { 4 };
    let before = contents(tmp.path());

    let o = force(&db, "10");
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let bak = side(&db, &slot(expected_slot));
    assert_eq!(
        std::fs::read(&bak).unwrap(),
        original,
        "{}",
        slot(expected_slot)
    );
    let after = contents(tmp.path());
    for (name, bytes) in &before {
        if name == "odd.db" {
            continue; // replaced by the new generation
        }
        assert_eq!(after.get(name), Some(bytes), "{name} was touched");
    }
    assert!(after.contains_key(&format!("odd.db{}", slot(expected_slot))));
    assert!(!side(&db, ".bak.101").exists());
}

// ===================================================== IDN grouping end to end ===

const BUECHER: &[&str] = &[
    "bücher.de",
    "BÜCHER.DE",
    "bücher.de.",
    "bücher。de",
    "xn--bcher-kva.de",
    "XN--BCHER-KVA.DE.",
    "bu\u{0308}cher.de",
    "ｂücher.de",
];
const PRIMER: &[&str] = &[
    "пример.рф",
    "ПРИМЕР.РФ",
    "xn--e1afmkfd.xn--p1ai",
    "Пример.рф.",
];
const EXAMPLE: &[&str] = &[
    "example.com",
    "EXAMPLE.COM.",
    "ｅｘａｍｐｌｅ．ｃｏｍ",
    "Example.Com",
];

struct Owned {
    addr: String,
    name: String,
    host: String,
    domain: String,
}

fn party(raw: &str) -> Owned {
    let a: Address = first_address(raw.as_bytes()).unwrap_or_else(|| panic!("{raw:?} dropped"));
    Owned {
        addr: a.addr(),
        name: a.name.clone(),
        host: a.domain.clone(),
        domain: a.registrable().to_owned(),
    }
}

/// Header values (as they would arrive in `From`) of the demo-like mail used below, with the
/// number of messages each domain must end up with.
fn raw_senders() -> (Vec<String>, BTreeMap<&'static str, u32>) {
    let mut raws = Vec::new();
    let mut counts = BTreeMap::new();
    for (key, spellings) in [
        ("xn--bcher-kva.de", BUECHER),
        ("xn--e1afmkfd.xn--p1ai", PRIMER),
        ("example.com", EXAMPLE),
    ] {
        for (i, s) in spellings.iter().enumerate() {
            // Two senders and a subdomain variant per spelling.
            raws.push(format!("\"News\" <news@{s}>"));
            raws.push(format!("Sales {i} <sales@{s}>"));
            raws.push(format!("mail <noreply@mail.{s}>"));
            *counts.entry(key).or_insert(0) += 3;
        }
    }
    raws.push("Apple <store@apple.com>".to_owned());
    raws.push("Spoof <store@\u{0430}pple.com>".to_owned());
    raws.push("Relay <x@[192.168.0.1]>".to_owned());
    counts.insert("apple.com", 1);
    counts.insert("xn--pple-43d.com", 1);
    counts.insert("[192.168.0.1]", 1);
    (raws, counts)
}

fn build_model(raws: &[String]) -> Model {
    let owned: Vec<Owned> = raws.iter().map(|r| party(r)).collect();
    let inputs: Vec<MessageInput> = owned
        .iter()
        .enumerate()
        .map(|(i, p)| MessageInput {
            src: 0,
            uid: i as u32 + 1,
            size: 1000 + i as u32,
            day: 20_000 + i as u32,
            party: Some(PartyInput {
                addr: &p.addr,
                name: &p.name,
                host: &p.host,
                domain: &p.domain,
            }),
            ..MessageInput::default()
        })
        .collect();
    let mut m = Model::new();
    m.append(&inputs);
    m
}

fn domain_counts(m: &Model, axis: Axis) -> BTreeMap<String, u32> {
    let r = m
        .query_level(&Query {
            group_by: vec![axis],
            limit: 500,
            ..Query::default()
        })
        .unwrap();
    assert!(r.others.is_none());
    r.nodes.into_iter().map(|n| (n.label, n.count)).collect()
}

#[test]
fn g01_every_spelling_lands_in_one_domain_node_of_the_model() {
    let (raws, expected) = raw_senders();
    let m = build_model(&raws);
    let got = domain_counts(&m, Axis::Domain);
    let want: BTreeMap<String, u32> = expected
        .iter()
        .map(|(k, v)| ((*k).to_owned(), *v))
        .collect();
    assert_eq!(got, want);
    // Look-alike and genuine domain are distinct buckets.
    assert!(got.contains_key("apple.com") && got.contains_key("xn--pple-43d.com"));

    // Hosts: one per (subdomain-or-not, domain); spellings of the same host merge.
    let hosts = domain_counts(&m, Axis::Subdomain);
    for key in ["xn--bcher-kva.de", "xn--e1afmkfd.xn--p1ai", "example.com"] {
        let plain = hosts.get(key).copied().unwrap_or(0);
        let mail = hosts.get(&format!("mail.{key}")).copied().unwrap_or(0);
        assert_eq!(plain + mail, expected[key], "{key}");
        assert_eq!(
            mail,
            expected[key] / 3,
            "{key}: one mail.* message per spelling"
        );
    }
    // Senders: news@ and sales@ per spelling collapse to one address per local part, except
    // `sales` which is shared too; noreply@mail.<domain> is its own sender.
    let senders = domain_counts(&m, Axis::Sender);
    for key in ["xn--bcher-kva.de", "xn--e1afmkfd.xn--p1ai", "example.com"] {
        assert_eq!(
            senders.get(&format!("news@{key}")).copied(),
            Some(expected[key] / 3),
            "{key}"
        );
        assert_eq!(
            senders.get(&format!("sales@{key}")).copied(),
            Some(expected[key] / 3),
            "{key}"
        );
        assert_eq!(
            senders.get(&format!("noreply@mail.{key}")).copied(),
            Some(expected[key] / 3),
            "{key}"
        );
    }
}

/// Same data through the store and the real binary: `query` (JSON and human) and `detail`.
#[test]
fn g02_the_binary_shows_one_domain_node_per_registrable_domain() {
    let (raws, expected) = raw_senders();
    let m = build_model(&raws);
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("idn grouping.db");
    {
        let mut store = Store::open(&db).unwrap();
        let account = store.ensure_account("qa@example.com").unwrap();
        assert_eq!(store.ensure_mailbox(account, DEMO_MAILBOX, 1).unwrap(), 0);
        store.save_model(&m).unwrap();
    }
    let o = with_db(
        &["query", "--group-by", "domain", "--limit", "500", "--json"],
        &db,
    );
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let nodes = v["nodes"].as_array().unwrap();
    let got: BTreeMap<String, u64> = nodes
        .iter()
        .map(|n| {
            (
                n["label"].as_str().unwrap().to_owned(),
                n["count"].as_u64().unwrap(),
            )
        })
        .collect();
    let want: BTreeMap<String, u64> = expected
        .iter()
        .map(|(k, v)| ((*k).to_owned(), u64::from(*v)))
        .collect();
    assert_eq!(got, want);
    // Labels are ASCII: what the CLI prints is the canonical key, never a raw look-alike.
    assert!(got.keys().all(|k| k.is_ascii()), "{got:?}");

    // Drilling by the canonical label works; the Unicode spelling is unknown to the database
    // (exit 4), which is the documented exact-label rule.
    let o = with_db(
        &[
            "query",
            "--group-by",
            "domain,sender",
            "--path",
            "domain=xn--bcher-kva.de",
            "--json",
        ],
        &db,
    );
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let o = with_db(
        &[
            "query",
            "--group-by",
            "domain,sender",
            "--path",
            "domain=bücher.de",
            "--json",
        ],
        &db,
    );
    assert_eq!(json_err(&o, 4).0, "unknownLabel");

    // Human output of the same query is plain ASCII for these rows.
    let o = with_db(&["query", "--group-by", "domain", "--limit", "500"], &db);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let text = String::from_utf8_lossy(&o.stdout);
    assert!(
        text.contains("xn--bcher-kva.de") && text.contains("xn--pple-43d.com"),
        "{text}"
    );
    assert!(
        !text.contains('\u{0430}'),
        "raw Cyrillic reached the terminal: {text}"
    );

    // The reloaded database groups exactly like the in-memory model.
    let reloaded = Store::open_read_only(&db).unwrap().load_model().unwrap();
    assert_eq!(
        domain_counts(&reloaded, Axis::Domain),
        domain_counts(&m, Axis::Domain)
    );
    assert_eq!(
        domain_counts(&reloaded, Axis::Sender),
        domain_counts(&m, Axis::Sender)
    );
}

/// Large demo-like data with IDN senders appended: the demo generator's own domains and the IDN
/// ones coexist, the totals add up and nothing collapses into the wrong bucket.
#[test]
fn g03_idn_senders_appended_to_a_generated_demo_model_keep_their_own_buckets() {
    let mut m = whosmailing_model::generate(&whosmailing_model::DemoConfig {
        count: 3_000,
        seed: 21,
        ..whosmailing_model::DemoConfig::default()
    });
    let base_rows = m.len();
    let top = |m: &Model, limit: u32| -> Vec<(String, u32)> {
        m.query_level(&Query {
            group_by: vec![Axis::Domain],
            limit,
            ..Query::default()
        })
        .unwrap()
        .nodes
        .into_iter()
        .map(|n| (n.label, n.count))
        .collect()
    };
    // Count of the node named exactly `key`, found through the search filter (the demo has
    // more domains than the 500-node cap of one level).
    let count_of = |m: &Model, key: &str| -> u32 {
        let r = m
            .query_level(&Query {
                group_by: vec![Axis::Domain],
                search: Some(key.to_owned()),
                limit: 500,
                ..Query::default()
            })
            .unwrap();
        r.nodes
            .iter()
            .find(|n| n.label == key)
            .map_or(0, |n| n.count)
    };
    let demo_top = top(&m, 20);
    assert_eq!(demo_top.len(), 20);
    let (raws, expected) = raw_senders();
    let before: BTreeMap<&str, u32> = expected.keys().map(|k| (*k, count_of(&m, k))).collect();
    let owned: Vec<Owned> = raws.iter().map(|r| party(r)).collect();
    let inputs: Vec<MessageInput> = owned
        .iter()
        .enumerate()
        .map(|(i, p)| MessageInput {
            src: 0,
            uid: 1_000_000 + i as u32,
            size: 10,
            day: 20_000,
            party: Some(PartyInput {
                addr: &p.addr,
                name: &p.name,
                host: &p.host,
                domain: &p.domain,
            }),
            ..MessageInput::default()
        })
        .collect();
    m.append(&inputs);
    assert_eq!(m.len(), base_rows + inputs.len() as u32);
    for (key, n) in &expected {
        assert_eq!(count_of(&m, key), before[key] + n, "{key}");
    }
    // The demo's own biggest domains are unchanged (none of them is an IDN key).
    for (label, n) in demo_top {
        if !expected.contains_key(label.as_str()) {
            assert_eq!(count_of(&m, &label), n, "{label}");
        }
    }
}

// ================================================================ Windows paths ===

#[cfg(windows)]
mod windows {
    use super::*;

    /// G17 through the binary: a `:` in the path (NTFS alternate data stream) is a store error
    /// (exit 3), never a crash, and creates no file, stream or directory.
    #[test]
    fn n01_stream_names_are_refused_by_every_command_and_create_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real.db");
        demo(&real, "10");
        let before = contents(tmp.path());
        let streams = [
            tmp.path().join("real.db:alt"),
            tmp.path().join("real.db::$DATA"),
            tmp.path().join("new.db:stream"),
            tmp.path().join("a:b").join("x.db"),
        ];
        for p in &streams {
            for args in [
                &["info", "--json"][..],
                &["query", "--json"][..],
                &["detail", "--node", "domain=x", "--json"][..],
                &["demo", "generate", "--count", "10", "--json"][..],
                &["demo", "generate", "--count", "10", "--force", "--json"][..],
            ] {
                let o = with_db(args, p);
                let (c, message) = json_err(&o, 3);
                assert!(
                    ["invalidInput", "notFound", "exists", "forceRefused", "io"]
                        .contains(&c.as_str()),
                    "{args:?} on {}: code {c}, {message}",
                    p.display()
                );
                assert!(!message.is_empty());
                assert_eq!(
                    contents(tmp.path()),
                    before,
                    "{args:?} on {} changed the directory: {:?}",
                    p.display(),
                    listing(tmp.path())
                );
            }
        }
        // `bench` on a stream name.
        let o = with_db(&["bench", "--count", "100", "--json"], &streams[2]);
        assert_ne!(code(&o), 0);
        assert_eq!(contents(tmp.path()), before, "{:?}", listing(tmp.path()));
    }
}
