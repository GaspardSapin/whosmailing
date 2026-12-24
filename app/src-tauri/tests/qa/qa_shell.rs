//! QA of step 2, desktop shell (spec `docs/specs/02-ui.md` sections 4.1, 5.1, 5.3 and 13.2), written against the
//! public `whosmailing_app::core` API only (no webview).
//!
//! - the cross-layer digest: the shell core (rayon `parallel` build) must reproduce, bit for bit, the digest the
//!   sequential bridge test (`crates/bridge/tests/qa_step2.rs`) pins and the wasm engine reproduces
//!   (`app/src/test/qa/cross.headless.test.ts`);
//! - a database round trip: the same data through SQLite and through memory answers identically;
//! - hostile sources: environment values, read-only files, directories, devices-like names;
//! - concurrency: queries during reloads never see an error or a torn session.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};
use whosmailing_app::core::{AppState, ShellConfig, init, node_detail, query_level};
use whosmailing_bridge::{InitConfig, InitSource, PathStep, Query};
use whosmailing_model::demo::{DEMO_MAILBOX, DemoConfig, generate};
use whosmailing_store::Store;

fn state_env(args: &[&str], env: &'static [(&'static str, &'static str)]) -> AppState {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    AppState::new(ShellConfig::from_args_env(args, move |k| {
        env.iter()
            .find(|(n, _)| *n == k)
            .map(|(_, v)| OsString::from(v))
    }))
}

fn cfg(source: InitSource, count: Option<u32>, seed: Option<&str>) -> InitConfig {
    InitConfig {
        source,
        demo_count: count,
        demo_seed: seed.map(str::to_owned),
    }
}

fn base(group_by: &[&str]) -> Value {
    json!({
        "surface": "size", "box": "all", "read": "all", "sources": [],
        "groupBy": group_by, "path": [], "search": null, "limit": 50,
        "sort": "surface", "descending": true, "generation": null
    })
}

fn to_query(v: &Value) -> Query {
    serde_json::from_value(v.clone()).expect("wire query")
}

fn level_json(state: &AppState, q: &Value) -> Value {
    let r = query_level(state, &to_query(q)).unwrap_or_else(|e| panic!("{e}: {q}"));
    let mut v = serde_json::to_value(&r).expect("serialize");
    v["elapsedUs"] = json!(0);
    v
}

struct Scratch(PathBuf);
impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("qa shell {tag} {}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch");
        Scratch(dir)
    }
    fn path(&self, n: &str) -> PathBuf {
        self.0.join(n)
    }
    fn listing(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_db(path: &Path, count: u32) {
    let c = DemoConfig {
        count,
        ..DemoConfig::default()
    };
    let model = generate(&c);
    let mut store = Store::open(path).expect("open");
    let acc = store.ensure_account(&c.account).expect("account");
    store.ensure_mailbox(acc, DEMO_MAILBOX, 1).expect("mailbox");
    store.save_model(&model).expect("save");
}

// ----------------------------------------------------------------------------------------------
// cross-layer digest
// ----------------------------------------------------------------------------------------------

fn fnv(bytes: &[u8], mut h: u64) -> u64 {
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn canonical(v: &Value) -> String {
    fn walk(v: &Value, key: Option<&str>, out: &mut String) {
        match v {
            Value::Object(map) => {
                out.push('{');
                for (i, (k, child)) in map.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&serde_json::to_string(k).unwrap());
                    out.push(':');
                    walk(child, Some(k), out);
                }
                out.push('}');
            }
            Value::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    walk(item, None, out);
                }
                out.push(']');
            }
            Value::Number(_) if key == Some("elapsedUs") || key == Some("loadMs") => out.push('0'),
            Value::Number(n) if key == Some("shareOfLevel") => {
                out.push_str(&format!("{:.0}", (n.as_f64().unwrap() * 1e9).round()));
            }
            other => out.push_str(&serde_json::to_string(other).unwrap()),
        }
    }
    let mut s = String::new();
    walk(v, None, &mut s);
    s
}

/// xorshift64*: the same generator and the same call order as the bridge test and the TypeScript twin.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        usize::try_from((self.next() >> 11) % u64::try_from(n).unwrap()).unwrap()
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

fn cross_queries() -> Vec<(String, Value)> {
    let boxes = ["all", "received", "sent"];
    let reads = ["all", "unread", "read"];
    let sorts = ["surface", "count", "bytes", "lastDate", "label"];
    let group_bys: Vec<Vec<&str>> = vec![
        vec!["domain", "sender", "message"],
        vec!["sender", "message"],
        vec!["subdomain", "year", "message"],
        vec!["year", "domain", "message"],
        vec!["label", "domain", "message"],
        vec!["domain", "label", "sender", "message"],
        vec!["message"],
    ];
    let mut r = Rng(0x5EED_5EED_1234_5678);
    let sources = [0u16, 1];
    let mut out = Vec::new();
    for i in 0..120 {
        let g = r.pick(&group_bys).clone();
        let mut q = base(&g);
        q["surface"] = json!(if r.below(2) == 0 { "size" } else { "count" });
        q["box"] = json!(r.pick(&boxes));
        q["read"] = json!(r.pick(&reads));
        q["sort"] = json!(r.pick(&sorts));
        q["descending"] = json!(r.below(2) == 0);
        q["limit"] = json!(*r.pick(&[1u32, 3, 25, 200, 500]));
        q["sources"] = match r.below(3) {
            0 => json!([r.pick(&sources)]),
            _ => json!([]),
        };
        out.push((format!("level-{i}"), q));
    }
    out
}

#[test]
fn shell_core_reproduces_the_cross_layer_digest() {
    let state = state_env(&["app"], &[]);
    init(&state, cfg(InitSource::Contract, None, None)).expect("init contract");
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut count = 0usize;
    for (name, q) in cross_queries() {
        let level = query_level(&state, &to_query(&q)).expect("level");
        let v = json!({"ok": serde_json::to_value(&level).unwrap()});
        h = fnv(name.as_bytes(), h);
        h = fnv(canonical(&v).as_bytes(), h);
        count += 1;
        let depth = q["path"].as_array().unwrap().len();
        if let Some(first) = level.nodes.first()
            && depth + 1 < q["groupBy"].as_array().unwrap().len()
        {
            let d = node_detail(
                &state,
                &to_query(&q),
                &PathStep {
                    axis: level.axis,
                    key: first.key,
                },
            )
            .expect("detail");
            let v = json!({"ok": serde_json::to_value(&d).unwrap()});
            h = fnv(canonical(&v).as_bytes(), h);
            count += 1;
        }
    }
    println!("shell digest {h:#018x} over {count}");
    assert_eq!(
        (h, count),
        (0xfbbb_73b9_3168_a8d8, 222),
        "the Tauri core (parallel) differs from the sequential bridge digest"
    );
}

// ----------------------------------------------------------------------------------------------
// a database answers like the memory it was saved from
// ----------------------------------------------------------------------------------------------

#[test]
fn a_database_and_the_demo_it_was_saved_from_answer_the_same_queries() {
    let dir = Scratch::new("roundtrip");
    let db = dir.path("m.db");
    write_db(&db, 3_000);
    let from_db = state_env(&["app", "--db", db.to_str().unwrap()], &[]);
    init(&from_db, cfg(InitSource::Auto, None, None)).expect("db init");
    let from_mem = state_env(&["app"], &[]);
    init(&from_mem, cfg(InitSource::Demo, Some(3_000), None)).expect("demo init");
    for (i, (_, q)) in cross_queries().into_iter().take(60).enumerate() {
        // the demo has one mailbox (id 0): keep `sources` valid for it
        let mut q = q;
        if q["sources"] == json!([1]) {
            q["sources"] = json!([]); // the demo has one mailbox (id 0)
        }
        assert_eq!(
            level_json(&from_db, &q),
            level_json(&from_mem, &q),
            "query {i}: {q}"
        );
    }
}

#[test]
fn a_database_account_is_one_local_account() {
    let dir = Scratch::new("account");
    let db = dir.path("acc.db");
    write_db(&db, 200);
    let st = state_env(&["app", "--db", db.to_str().unwrap()], &[]);
    let info = init(&st, cfg(InitSource::Auto, None, None)).unwrap();
    let text = serde_json::to_value(&info).unwrap();
    assert_eq!(text["source"]["kind"], "database");
    assert_eq!(
        text["source"]["file"], "acc.db",
        "file name only, never the path"
    );
    assert!(
        !text.to_string().contains("qa shell"),
        "no directory leaks into BackendInfo"
    );
    assert_eq!(text["accounts"].as_array().unwrap().len(), 1);
    assert_eq!(text["accounts"][0]["email"], "");
}

#[test]
fn a_read_only_database_file_opens_and_keeps_its_bytes() {
    let dir = Scratch::new("readonly");
    let db = dir.path("ro.db");
    write_db(&db, 300);
    // checkpoint leftovers must not matter: only the main file is compared
    let bytes = fs::read(&db).unwrap();
    let mut perms = fs::metadata(&db).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&db, perms.clone()).unwrap();
    let st = state_env(&["app", "--db", db.to_str().unwrap()], &[]);
    let r = init(&st, cfg(InitSource::Auto, None, None));
    #[allow(clippy::permissions_set_readonly_false)]
    {
        perms.set_readonly(false);
        fs::set_permissions(&db, perms).unwrap();
    }
    let info = r.unwrap_or_else(|e| panic!("a read-only database must open read-only: {e}"));
    assert_eq!(info.stats.rows, 300);
    assert_eq!(fs::read(&db).unwrap(), bytes);
}

#[test]
fn directories_and_odd_paths_are_errors_not_panics() {
    let dir = Scratch::new("odd");
    fs::create_dir(dir.path("adir.db")).unwrap();
    fs::write(dir.path("empty.db"), b"").unwrap();
    fs::write(dir.path("junk.db"), vec![0xFFu8; 4096]).unwrap();
    fs::write(dir.path("sqlite-header-only.db"), b"SQLite format 3\0").unwrap();
    let before = dir.listing();
    for name in [
        "adir.db",
        "empty.db",
        "junk.db",
        "sqlite-header-only.db",
        "missing.db",
    ] {
        let p = dir.path(name);
        let st = state_env(&["app", "--db", p.to_str().unwrap()], &[]);
        let before_bytes = fs::read(&p).ok();
        let e = init(&st, cfg(InitSource::Auto, None, None))
            .err()
            .unwrap_or_else(|| panic!("{name} must be refused"));
        assert!(
            [
                "corrupt",
                "io",
                "notFound",
                "invalidInput",
                "sqlite",
                "store",
                "schemaTooNew"
            ]
            .contains(&e.code.as_str()),
            "{name}: {e}"
        );
        assert!(
            st.session().is_none(),
            "{name}: no session after a failed load"
        );
        assert_eq!(fs::read(&p).ok(), before_bytes, "{name}: untouched");
        let q = query_level(&st, &to_query(&base(&["domain", "message"])));
        assert_eq!(q.err().unwrap().code, "notInitialized");
    }
    assert_eq!(dir.listing(), before, "no file created or deleted");
}

#[test]
fn hostile_demo_count_values_in_the_environment() {
    for bad in [
        "+5",
        "-5",
        "0",
        "00",
        "5000001",
        "٣",
        "５",
        "5\n5",
        "0x10",
        "1e3",
        "9999999999",
        "99999999999",
        "NaN",
        "5.0",
        "\u{0}",
        "5 5",
    ] {
        let env: &'static [(&str, &str)] = Box::leak(Box::new([(
            "WHOSMAILING_DEMO_COUNT",
            Box::leak(bad.to_owned().into_boxed_str()) as &str,
        )]));
        let st = state_env(&["app"], env);
        let r = init(&st, cfg(InitSource::Auto, None, None));
        let e = r
            .err()
            .unwrap_or_else(|| panic!("{bad:?} must be rejected"));
        assert_eq!(e.code, "badRequest", "{bad:?}");
        assert!(st.session().is_none());
    }
    for (good, rows) in [("1", 1u32), ("  12  ", 12), ("0007", 7)] {
        let env: &'static [(&str, &str)] = Box::leak(Box::new([(
            "WHOSMAILING_DEMO_COUNT",
            Box::leak(good.to_owned().into_boxed_str()) as &str,
        )]));
        let st = state_env(&["app"], env);
        let info = init(&st, cfg(InitSource::Auto, None, None))
            .unwrap_or_else(|e| panic!("{good:?}: {e}"));
        assert_eq!(info.stats.rows, rows, "{good:?}");
    }
    // the request's own count beats the environment, and a bad environment is ignored when it is not used
    let env: &'static [(&str, &str)] = &[("WHOSMAILING_DEMO_COUNT", "zzz")];
    let st = state_env(&["app"], env);
    assert_eq!(
        init(&st, cfg(InitSource::Demo, Some(9), None))
            .unwrap()
            .stats
            .rows,
        9
    );
    assert_eq!(
        init(&st, cfg(InitSource::Contract, None, None))
            .unwrap()
            .stats
            .rows,
        2000
    );
}

#[test]
fn the_source_kind_picks_the_data_not_the_environment() {
    let dir = Scratch::new("kind");
    let db = dir.path("k.db");
    write_db(&db, 50);
    let st = state_env(&["app", "--db", db.to_str().unwrap()], &[]);
    assert_eq!(
        init(&st, cfg(InitSource::Demo, Some(7), None))
            .unwrap()
            .stats
            .rows,
        7,
        "demo ignores --db"
    );
    assert_eq!(
        init(&st, cfg(InitSource::Contract, None, None))
            .unwrap()
            .stats
            .rows,
        2000
    );
    assert_eq!(
        init(&st, cfg(InitSource::Auto, None, None))
            .unwrap()
            .stats
            .rows,
        50
    );
}

// ----------------------------------------------------------------------------------------------
// reload and concurrency
// ----------------------------------------------------------------------------------------------

#[test]
fn queries_during_reloads_always_find_a_whole_session() {
    let st = Arc::new(state_env(&["app"], &[]));
    init(&st, cfg(InitSource::Demo, Some(400), Some("1"))).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let q = to_query(&base(&["domain", "sender", "message"]));
    std::thread::scope(|s| {
        for _ in 0..4 {
            let (st, stop, q) = (&st, &stop, &q);
            s.spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let r = query_level(st, q).expect("a query never fails during a reload");
                    // every session in play has 300..=500 rows: totals must match one of them
                    assert!(
                        (300..=500).contains(&r.totals.count),
                        "torn session: {}",
                        r.totals.count
                    );
                }
            });
        }
        for i in 0..6u32 {
            init(
                &st,
                cfg(
                    InitSource::Demo,
                    Some(300 + (i % 3) * 100),
                    Some(&i.to_string()),
                ),
            )
            .unwrap();
        }
        stop.store(true, Ordering::Relaxed);
    });
}

#[test]
fn a_rejected_reload_keeps_the_old_data_for_queries() {
    let st = state_env(&["app"], &[]);
    init(&st, cfg(InitSource::Demo, Some(120), None)).unwrap();
    let before = level_json(&st, &base(&["domain", "message"]));
    for bad in [
        cfg(InitSource::Demo, Some(0), None),
        cfg(InitSource::Demo, Some(5), Some("x")),
        cfg(InitSource::Demo, Some(5_000_001), None),
    ] {
        assert_eq!(init(&st, bad).err().unwrap().code, "badRequest");
        assert_eq!(level_json(&st, &base(&["domain", "message"])), before);
    }
}

#[test]
fn commands_before_init_are_not_initialized() {
    let st = state_env(&["app"], &[]);
    let q = to_query(&base(&["domain", "message"]));
    assert_eq!(query_level(&st, &q).err().unwrap().code, "notInitialized");
    let step = PathStep {
        axis: whosmailing_bridge::Axis::Domain,
        key: 1,
    };
    assert_eq!(
        node_detail(&st, &q, &step).err().unwrap().code,
        "notInitialized"
    );
}

// QA: S2-Q1, decided (spec 02-ui 5.3): opening a WAL-mode database through `init` may leave SQLite's own
// `<db>-wal` and `<db>-shm` next to it, and nothing else: no other file, no directory, and the database file
// keeps its bytes. (The test used to expect no side file at all; the orchestrator amended the rule.)
#[test]
fn init_on_a_database_creates_only_sqlite_wal_and_shm_side_files() {
    let dir = Scratch::new("sidefiles");
    let db = dir.path("x.db");
    write_db(&db, 200);
    let before = dir.listing();
    let bytes_before = fs::read(&db).expect("read db");
    let st = state_env(&["app", "--db", db.to_str().unwrap()], &[]);
    init(&st, cfg(InitSource::Auto, None, None)).expect("init");
    let _ = query_level(&st, &to_query(&base(&["domain", "message"]))).expect("level");
    drop(st);
    let allowed = ["x.db-wal", "x.db-shm"];
    for entry in fs::read_dir(&dir.0).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(
            entry.file_type().unwrap().is_file(),
            "the shell must create no directory: {name}"
        );
        assert!(
            before.contains(&name) || allowed.contains(&name.as_str()),
            "the shell created a file other than SQLite's -wal/-shm: {name}"
        );
    }
    assert_eq!(
        fs::read(&db).unwrap(),
        bytes_before,
        "the database bytes changed"
    );
}

// ----------------------------------------------------------------------------------------------
// budgets (spec 13.4): measured at 1,000,000 messages; asserted only in release builds (the debug profile
// compiles the workspace crates without optimization, so its numbers say nothing about the product)
// ----------------------------------------------------------------------------------------------

#[test]
fn level_changes_at_one_million_messages_are_inside_the_budget() {
    let st = state_env(&["app"], &[]);
    let t0 = std::time::Instant::now();
    let rows: u32 = if cfg!(debug_assertions) {
        50_000
    } else {
        1_000_000
    };
    init(&st, cfg(InitSource::Demo, Some(rows), None)).expect("init demo");
    let init_ms = t0.elapsed().as_millis();
    let shapes: Vec<(&str, Value)> = vec![
        ("domain,sender", base(&["domain", "sender", "message"])),
        ("sender", base(&["sender", "message"])),
        ("subdomain", base(&["subdomain", "message"])),
        ("year", base(&["year", "message"])),
        ("label", base(&["label", "message"])),
        ("message leaf", base(&["message"])),
    ];
    let mut worst = 0u128;
    for (name, mut q) in shapes {
        q["limit"] = json!(200);
        let query = to_query(&q);
        let mut samples = Vec::new();
        let mut bytes = 0;
        for _ in 0..7 {
            let t = std::time::Instant::now();
            let r = query_level(&st, &query).expect("level");
            let text = serde_json::to_string(&r).expect("json");
            samples.push(t.elapsed().as_micros());
            bytes = text.len();
        }
        samples.sort_unstable();
        worst = worst.max(samples[3]);
        println!(
            "QA tauri-core 1M {name:<14} p50 {:>7.1} ms  max {:>7.1} ms  json {} KB",
            samples[3] as f64 / 1000.0,
            samples[6] as f64 / 1000.0,
            bytes / 1024
        );
    }
    println!("QA tauri-core 1M init {init_ms} ms");
    #[cfg(not(debug_assertions))]
    {
        assert!(
            worst < 200_000,
            "model + serialization {worst} us > 200 ms budget"
        );
        assert!(init_ms < 2_000, "demo generation {init_ms} ms");
    }
    let _ = worst;
}
