//! QA of step 2, bridge layer (spec `docs/specs/02-ui.md` sections 3, 5 and 13.5; query semantics of
//! `docs/specs/00-requirements.md` "Filters and axes" and `docs/specs/01-core-model.md` section 2).
//!
//! Black box over the public API: `dispatch` (the wire), `Session`, `init`. Models are built through the
//! public `whosmailing_model` mutation API so every expected figure is hand computed or comes from a naive
//! oracle written in this file (no call to the code under test to compute an expectation).
//!
//! Sections: 1 hand-built model (filters, axes, sort, Others, detail); 2 wire edge cases (empty model, caps,
//! JSON boundaries, paths, ids); 3 hostile text (sanitizing, enrichment); 4 generated queries with
//! metamorphic invariants on the contract and demo sessions; 5 concurrency and determinism; 6 the
//! cross-layer digest (the same digest is asserted by the shell test and by the wasm headless test).

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde_json::{Value, json};
use whosmailing_bridge::dto::Mode;
use whosmailing_bridge::{
    ERROR_CODES, InitConfig, InitSource, Session, SourceInfo, dispatch, init, init_with,
    normalize_response,
};
use whosmailing_headers::is_invisible_or_control;
use whosmailing_model::attach::{AttachKind, AttachSummary};
use whosmailing_model::dates::days_from_civil;
use whosmailing_model::{Flags, MessageInput, Model, PartyInput};

// ---------------------------------------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------------------------------------

fn day(y: i64, m: u32, d: u32) -> u32 {
    u32::try_from(days_from_civil(y, m, d)).expect("day in range")
}

fn wrap(model: Model) -> Session {
    Session::from_model(model, SourceInfo::Contract, vec![], Mode::Wasm, 0)
}

fn contract() -> &'static Session {
    static S: OnceLock<Session> = OnceLock::new();
    S.get_or_init(|| {
        let cfg = InitConfig {
            source: InitSource::Contract,
            demo_count: None,
            demo_seed: None,
        };
        Session::from_config(&cfg, Mode::Wasm).expect("contract session")
    })
}

fn demo(count: u32) -> Session {
    let cfg = InitConfig {
        source: InitSource::Demo,
        demo_count: Some(count),
        demo_seed: Some("7".into()),
    };
    Session::from_config(&cfg, Mode::Wasm).expect("demo session")
}

fn base(group_by: &[&str]) -> Value {
    json!({
        "surface": "size", "box": "all", "read": "all", "sources": [],
        "groupBy": group_by, "path": [], "search": null, "limit": 50,
        "sort": "surface", "descending": true, "generation": null
    })
}

fn with(mut q: Value, key: &str, v: Value) -> Value {
    q[key] = v;
    q
}

fn call(s: &Session, op: &str, payload: &Value) -> Value {
    let text = dispatch(Some(s), op, &payload.to_string());
    serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("dispatch returned non JSON ({e}): {text}"))
}

fn level_raw(s: &Session, q: &Value) -> Value {
    call(s, "queryLevel", q)
}

fn level(s: &Session, q: &Value) -> Value {
    let r = level_raw(s, q);
    match r.get("ok") {
        Some(v) => {
            let mut v = v.clone();
            v["elapsedUs"] = json!(0); // wall time: the one field that legitimately differs between runs
            v
        }
        None => panic!("queryLevel failed: {r}\nquery: {q}"),
    }
}

fn detail_raw(s: &Session, q: &Value, axis: &str, key: u64) -> Value {
    call(
        s,
        "nodeDetail",
        &json!({"query": q, "node": {"axis": axis, "key": key}}),
    )
}

fn detail(s: &Session, q: &Value, axis: &str, key: u64) -> Value {
    let r = detail_raw(s, q, axis, key);
    match r.get("ok") {
        Some(v) => v.clone(),
        None => panic!("nodeDetail failed: {r}"),
    }
}

fn code(v: &Value) -> String {
    v["error"]["code"]
        .as_str()
        .unwrap_or_else(|| panic!("expected an error envelope, got {v}"))
        .to_owned()
}

fn nodes(l: &Value) -> &Vec<Value> {
    l["nodes"].as_array().expect("nodes array")
}

fn labels(l: &Value) -> Vec<String> {
    nodes(l)
        .iter()
        .map(|n| n["label"].as_str().unwrap().to_owned())
        .collect()
}

/// `(label, count, bytes, unread)` per node.
fn summary(l: &Value) -> Vec<(String, u64, u64, u64)> {
    nodes(l)
        .iter()
        .map(|n| {
            (
                n["label"].as_str().unwrap().to_owned(),
                n["count"].as_u64().unwrap(),
                n["bytes"].as_u64().unwrap(),
                n["unread"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn row(l: &str, c: u64, b: u64, u: u64) -> (String, u64, u64, u64) {
    (l.to_owned(), c, b, u)
}

fn key_of(l: &Value, label: &str) -> u64 {
    nodes(l)
        .iter()
        .find(|n| n["label"] == label)
        .unwrap_or_else(|| panic!("no node `{label}` in {:?}", labels(l)))["key"]
        .as_u64()
        .unwrap()
}

fn totals(l: &Value) -> (u64, u64, u64) {
    (
        l["totals"]["count"].as_u64().unwrap(),
        l["totals"]["bytes"].as_u64().unwrap(),
        l["totals"]["unread"].as_u64().unwrap(),
    )
}

/// xorshift64* (integer only).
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

// ---------------------------------------------------------------------------------------------------------
// 1. hand-built model
// ---------------------------------------------------------------------------------------------------------

const ANN: PartyInput<'static> = PartyInput {
    addr: "a@x.com",
    name: "Ann",
    host: "x.com",
    domain: "x.com",
};
const ANN_SUB: PartyInput<'static> = PartyInput {
    addr: "a@sub.x.com",
    name: "Ann",
    host: "sub.x.com",
    domain: "x.com",
};
const BEE: PartyInput<'static> = PartyInput {
    addr: "b@y.org",
    name: "Bee",
    host: "y.org",
    domain: "y.org",
};
const CAT: PartyInput<'static> = PartyInput {
    addr: "c@z.net",
    name: "",
    host: "z.net",
    domain: "z.net",
};

/// One row of the hand-built model.
struct Spec {
    src: u16,
    size: u32,
    day: u32,
    flags: u16,
    party: Option<PartyInput<'static>>,
    labels: &'static [&'static str],
}

fn specs() -> Vec<Spec> {
    let s = Flags::SEEN;
    let t = Flags::SENT;
    vec![
        // r0
        Spec {
            src: 0,
            size: 100,
            day: day(2020, 3, 1),
            flags: s,
            party: Some(ANN),
            labels: &["Work"],
        },
        // r1 unread
        Spec {
            src: 1,
            size: 200,
            day: day(2020, 6, 1),
            flags: 0,
            party: Some(ANN),
            labels: &["Work", "Receipts"],
        },
        // r2 unread, sub host
        Spec {
            src: 0,
            size: 350,
            day: day(2021, 1, 5),
            flags: 0,
            party: Some(ANN_SUB),
            labels: &[],
        },
        // r3 sent, read
        Spec {
            src: 1,
            size: 1000,
            day: day(2021, 2, 2),
            flags: t | s,
            party: Some(BEE),
            labels: &["Receipts"],
        },
        // r4 sent, unread
        Spec {
            src: 0,
            size: 2000,
            day: day(2022, 2, 2),
            flags: t,
            party: Some(BEE),
            labels: &[],
        },
        // r5 no party, read
        Spec {
            src: 1,
            size: 50,
            day: day(2022, 7, 7),
            flags: s,
            party: None,
            labels: &[],
        },
        // r6 spam: never aggregated
        Spec {
            src: 0,
            size: 99_999,
            day: day(2022, 8, 8),
            flags: s | Flags::SPAM,
            party: Some(ANN),
            labels: &[],
        },
        // r7, r8: a domain whose rows are 4 years apart
        Spec {
            src: 0,
            size: 10,
            day: day(2012, 5, 5),
            flags: s,
            party: Some(CAT),
            labels: &[],
        },
        Spec {
            src: 0,
            size: 20,
            day: day(2016, 5, 5),
            flags: s,
            party: Some(CAT),
            labels: &[],
        },
        // r9 sent mail without a To: party id 0
        Spec {
            src: 1,
            size: 5,
            day: day(2022, 1, 1),
            flags: t | s,
            party: None,
            labels: &[],
        },
    ]
}

fn hand_model() -> Model {
    let mut m = Model::new();
    let rows = specs();
    for (i, r) in rows.iter().enumerate() {
        let input = MessageInput {
            src: r.src,
            uid: 100 + u32::try_from(i).unwrap(),
            gm_msgid: 0,
            size: r.size,
            day: r.day,
            flags: Flags(r.flags),
            labels: r.labels,
            party: r.party,
        };
        m.append(&[input]);
    }
    let mut pdf = AttachSummary::default();
    pdf.add(AttachKind::Pdf, 5_000);
    let mut img = AttachSummary::default();
    img.add(AttachKind::Image, 300);
    img.add(AttachKind::Image, 400);
    let mut arc = AttachSummary::default();
    arc.add(AttachKind::Archive, 9_000);
    let mut other = AttachSummary::default();
    other.add(AttachKind::Other, 1);
    m.set_attachments(0, pdf).unwrap();
    m.set_attachments(1, img).unwrap();
    m.set_attachments(2, AttachSummary::default()).unwrap(); // scanned, nothing attached
    m.set_attachments(3, arc).unwrap();
    m.set_attachments(4, other).unwrap();
    m
}

fn hand() -> &'static Session {
    static S: OnceLock<Session> = OnceLock::new();
    S.get_or_init(|| wrap(hand_model()))
}

#[test]
fn hand_domain_level_default_view() {
    let l = level(hand(), &base(&["domain", "sender", "message"]));
    assert_eq!(
        summary(&l),
        vec![
            row("y.org", 2, 3000, 1),
            row("x.com", 3, 650, 2),
            row("", 2, 55, 0),
            row("z.net", 2, 30, 0),
        ]
    );
    assert_eq!(
        totals(&l),
        (9, 3735, 3),
        "spam row r6 must never be counted"
    );
    assert_eq!(l["axis"], "domain");
    assert_eq!(l["depth"], 0);
    assert_eq!(l["groupCount"], 4);
    assert!(l["others"].is_null());
    assert_eq!(l["multiMembership"], false);
    // drillable: every non-last axis level
    assert!(nodes(&l).iter().all(|n| n["drillable"] == true));
}

#[test]
fn hand_surface_count_orders_by_messages_not_bytes() {
    let q = with(base(&["domain", "message"]), "surface", json!("count"));
    let l = level(hand(), &q);
    let s = summary(&l);
    assert_eq!(s[0], row("x.com", 3, 650, 2));
    let rest: Vec<_> = s[1..].iter().map(|r| r.1).collect();
    assert_eq!(rest, vec![2, 2, 2], "the three 2-message groups follow");
    // Ties are broken by ascending key (documented), stable across calls.
    let keys: Vec<u64> = nodes(&l)[1..]
        .iter()
        .map(|n| n["key"].as_u64().unwrap())
        .collect();
    assert!(
        keys.windows(2).all(|w| w[0] < w[1]),
        "tie order by key: {keys:?}"
    );
}

#[test]
fn hand_box_filter_all_received_sent() {
    let g = ["domain", "message"];
    let received = level(hand(), &with(base(&g), "box", json!("received")));
    assert_eq!(
        summary(&received),
        vec![
            row("x.com", 3, 650, 2),
            row("", 1, 50, 0),
            row("z.net", 2, 30, 0)
        ]
    );
    let sent = level(hand(), &with(base(&g), "box", json!("sent")));
    // sent mail: the "sender" is the FIRST To recipient (the party), and a sent mail without To is id 0
    assert_eq!(
        summary(&sent),
        vec![row("y.org", 2, 3000, 1), row("", 1, 5, 0)]
    );
    let all = level(hand(), &base(&g));
    let (rc, rb, ru) = totals(&received);
    let (sc, sb, su) = totals(&sent);
    assert_eq!(
        (rc + sc, rb + sb, ru + su),
        totals(&all),
        "received + sent == all"
    );
}

#[test]
fn hand_sent_mail_sender_axis_is_the_recipient() {
    let l = level(
        hand(),
        &with(base(&["sender", "message"]), "box", json!("sent")),
    );
    assert_eq!(
        summary(&l),
        vec![row("b@y.org", 2, 3000, 1), row("", 1, 5, 0)]
    );
    assert_eq!(nodes(&l)[0]["sublabel"], "Bee");
}

#[test]
fn hand_read_filter_all_unread_read() {
    let g = ["domain", "message"];
    let unread = level(hand(), &with(base(&g), "read", json!("unread")));
    assert_eq!(
        summary(&unread),
        vec![row("y.org", 1, 2000, 1), row("x.com", 2, 550, 2)]
    );
    let read = level(hand(), &with(base(&g), "read", json!("read")));
    assert_eq!(
        summary(&read),
        vec![
            row("y.org", 1, 1000, 0),
            row("x.com", 1, 100, 0),
            row("", 2, 55, 0),
            row("z.net", 2, 30, 0)
        ]
    );
    let (uc, ub, uu) = totals(&unread);
    let (rc, rb, ru) = totals(&read);
    assert_eq!(
        (uc + rc, ub + rb, uu + ru),
        totals(&level(hand(), &base(&g)))
    );
    assert_eq!(uu, uc, "every row of an unread level is unread");
    assert_eq!(ru, 0);
}

#[test]
fn hand_box_and_read_combine() {
    let q = with(
        with(base(&["domain", "message"]), "box", json!("sent")),
        "read",
        json!("unread"),
    );
    assert_eq!(summary(&level(hand(), &q)), vec![row("y.org", 1, 2000, 1)]);
}

#[test]
fn hand_sources_filter() {
    let g = ["domain", "message"];
    let s1 = level(hand(), &with(base(&g), "sources", json!([1])));
    assert_eq!(
        summary(&s1),
        vec![
            row("y.org", 1, 1000, 0),
            row("x.com", 1, 200, 1),
            row("", 2, 55, 0)
        ]
    );
    let s0 = level(hand(), &with(base(&g), "sources", json!([0])));
    assert_eq!(
        summary(&s0),
        vec![
            row("y.org", 1, 2000, 1),
            row("x.com", 2, 450, 1),
            row("z.net", 2, 30, 0)
        ]
    );
    // duplicates and the full list behave like "all"
    let all = level(hand(), &base(&g));
    assert_eq!(
        level(hand(), &with(base(&g), "sources", json!([0, 0, 1, 1]))),
        all
    );
    // a mailbox that does not exist: an empty level, not an error
    let none = level(hand(), &with(base(&g), "sources", json!([7])));
    assert!(nodes(&none).is_empty());
    assert_eq!(totals(&none), (0, 0, 0));
    assert!(none["others"].is_null());
    let top = level(hand(), &with(base(&g), "sources", json!([65535])));
    assert!(nodes(&top).is_empty());
}

#[test]
fn hand_sender_and_subdomain_axes() {
    let s = level(hand(), &base(&["sender", "message"]));
    assert_eq!(
        summary(&s),
        vec![
            row("b@y.org", 2, 3000, 1),
            row("a@sub.x.com", 1, 350, 1),
            row("a@x.com", 2, 300, 1),
            row("", 2, 55, 0),
            row("c@z.net", 2, 30, 0),
        ]
    );
    let by_label: BTreeMap<_, _> = nodes(&s)
        .iter()
        .map(|n| {
            (
                n["label"].as_str().unwrap().to_owned(),
                n["sublabel"].clone(),
            )
        })
        .collect();
    assert_eq!(by_label["a@x.com"], "Ann");
    assert_eq!(
        by_label["c@z.net"],
        Value::Null,
        "no display name: null, never an empty string"
    );
    assert_eq!(by_label[""], Value::Null);

    let h = level(hand(), &base(&["subdomain", "message"]));
    assert_eq!(
        summary(&h),
        vec![
            row("y.org", 2, 3000, 1),
            row("sub.x.com", 1, 350, 1),
            row("x.com", 2, 300, 1),
            row("", 2, 55, 0),
            row("z.net", 2, 30, 0),
        ]
    );
    let sub = nodes(&h)
        .iter()
        .find(|n| n["label"] == "sub.x.com")
        .unwrap();
    assert_eq!(
        sub["sublabel"], "x.com",
        "subdomain sublabel is the registrable domain"
    );
}

#[test]
fn hand_year_axis_and_period() {
    let l = level(hand(), &base(&["year", "message"]));
    assert_eq!(
        summary(&l),
        vec![
            row("2022", 3, 2055, 1),
            row("2021", 2, 1350, 1),
            row("2020", 2, 300, 1),
            row("2016", 1, 20, 0),
            row("2012", 1, 10, 0),
        ]
    );
    let n2021 = nodes(&l).iter().find(|n| n["label"] == "2021").unwrap();
    assert_eq!(n2021["key"], 2021);
    assert_eq!(n2021["firstDay"], day(2021, 1, 5));
    assert_eq!(n2021["lastDay"], day(2021, 2, 2));
    assert_eq!(n2021["hostKind"], "none");
}

#[test]
fn hand_label_axis_is_multi_membership() {
    let l = level(hand(), &base(&["label", "message"]));
    assert_eq!(l["multiMembership"], true);
    let s: BTreeMap<_, _> = summary(&l).into_iter().map(|r| (r.0.clone(), r)).collect();
    // r0 Work; r1 Work+Receipts; r3 Receipts
    assert_eq!(s["Work"], row("Work", 2, 300, 1));
    assert_eq!(s["Receipts"], row("Receipts", 2, 1200, 1));
    // rows without a user label fall in id 0 (r2, r4, r5, r7, r8, r9)
    assert_eq!(s[""], row("", 6, 2000 + 350 + 50 + 10 + 20 + 5, 2));
    let sum: u64 = s.values().map(|r| r.1).sum();
    assert_eq!(sum, 10, "Work 2 + Receipts 2 + none 6");
    assert_eq!(
        totals(&l).0,
        9,
        "totals count distinct rows, not memberships"
    );
}

#[test]
fn hand_others_bucket_and_limits() {
    let g = ["domain", "message"];
    let l = level(hand(), &with(base(&g), "limit", json!(2)));
    assert_eq!(
        summary(&l),
        vec![row("y.org", 2, 3000, 1), row("x.com", 3, 650, 2)]
    );
    assert_eq!(
        l["others"],
        json!({"groups": 2, "count": 4, "bytes": 85, "unread": 0})
    );
    assert_eq!(l["groupCount"], 4);
    // limit 0 is clamped to 1, a huge limit to the number of groups
    let one = level(hand(), &with(base(&g), "limit", json!(0)));
    assert_eq!(nodes(&one).len(), 1);
    assert_eq!(one["others"]["groups"], 3);
    let big = level(hand(), &with(base(&g), "limit", json!(u32::MAX)));
    assert_eq!(nodes(&big).len(), 4);
    assert!(big["others"].is_null());
    // exact boundary: limit == group count has no Others bucket
    let exact = level(hand(), &with(base(&g), "limit", json!(4)));
    assert!(exact["others"].is_null());
    let below = level(hand(), &with(base(&g), "limit", json!(3)));
    assert_eq!(below["others"]["groups"], 1);
}

#[test]
fn hand_sorts_and_directions() {
    let g = ["domain", "message"];
    let by = |sort: &str, desc: bool| {
        labels(&level(
            hand(),
            &with(
                with(base(&g), "sort", json!(sort)),
                "descending",
                json!(desc),
            ),
        ))
    };
    assert_eq!(by("label", false), ["", "x.com", "y.org", "z.net"]);
    assert_eq!(by("label", true), ["z.net", "y.org", "x.com", ""]);
    // last mail: y.org 2022-02-02, "" 2022-07-07, x.com 2021-01-05, z.net 2016
    assert_eq!(by("lastDate", true), ["", "y.org", "x.com", "z.net"]);
    assert_eq!(by("lastDate", false), ["z.net", "x.com", "y.org", ""]);
    assert_eq!(by("bytes", true), ["y.org", "x.com", "", "z.net"]);
    assert_eq!(by("bytes", false), ["z.net", "", "x.com", "y.org"]);
    // count ascending: ties (2,2,2) in ascending key order, then x.com
    let asc = by("count", false);
    assert_eq!(asc.last().unwrap(), "x.com");
}

#[test]
fn hand_drill_down_filters_the_child_level() {
    let top = level(hand(), &base(&["domain", "sender", "message"]));
    let x = key_of(&top, "x.com");
    let q = with(
        base(&["domain", "sender", "message"]),
        "path",
        json!([{"axis": "domain", "key": x}]),
    );
    let l = level(hand(), &q);
    assert_eq!(l["axis"], "sender");
    assert_eq!(l["depth"], 1);
    assert_eq!(
        summary(&l),
        vec![row("a@sub.x.com", 1, 350, 1), row("a@x.com", 2, 300, 1)]
    );
    assert_eq!(
        totals(&l),
        (3, 650, 2),
        "child totals equal the parent node"
    );
    // two levels deep: the message leaf
    let sx = key_of(&l, "a@x.com");
    let q2 = with(
        base(&["domain", "sender", "message"]),
        "path",
        json!([{"axis": "domain", "key": x}, {"axis": "sender", "key": sx}]),
    );
    let leaf = level(hand(), &q2);
    assert_eq!(leaf["axis"], "message");
    assert_eq!(
        summary(&leaf),
        vec![row("a@x.com", 1, 200, 1), row("a@x.com", 1, 100, 0)]
    );
    assert!(nodes(&leaf).iter().all(|n| n["drillable"] == false));
    // sublabel of a message node is its date
    assert_eq!(nodes(&leaf)[0]["sublabel"], "2020-06-01");
    assert_eq!(nodes(&leaf)[1]["sublabel"], "2020-03-01");
}

#[test]
fn hand_path_into_a_node_that_has_no_rows_under_the_filters_is_an_empty_level() {
    let top = level(hand(), &base(&["domain", "sender", "message"]));
    let y = key_of(&top, "y.org");
    // y.org only has sent mail: under box=received its node still exists in the dictionary
    let q = with(
        with(
            base(&["domain", "sender", "message"]),
            "box",
            json!("received"),
        ),
        "path",
        json!([{"axis": "domain", "key": y}]),
    );
    let l = level(hand(), &q);
    assert!(nodes(&l).is_empty());
    assert_eq!(totals(&l), (0, 0, 0));
    assert_eq!(l["groupCount"], 0);
    assert!(l["others"].is_null());
}

#[test]
fn hand_detail_domain_with_two_senders_years_and_attachments() {
    let q = base(&["domain", "sender", "message"]);
    let top = level(hand(), &q);
    let x = key_of(&top, "x.com");
    let d = detail(hand(), &q, "domain", x);
    assert_eq!(d["node"]["label"], "x.com");
    assert_eq!(d["node"]["count"], 3);
    let share = d["shareOfLevel"]
        .as_f64()
        .expect("shareOfLevel is a JSON number");
    assert!((share - 650.0 / 3735.0).abs() < 1e-12, "{share}");
    assert_eq!(d["firstYear"], 2020);
    assert_eq!(d["lastYear"], 2021);
    assert_eq!(
        d["perYear"],
        json!([{"year": 2020, "count": 2, "bytes": 300}, {"year": 2021, "count": 1, "bytes": 350}])
    );
    let senders: Vec<_> = d["topSenders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["label"].as_str().unwrap())
        .collect();
    assert_eq!(senders, ["a@sub.x.com", "a@x.com"]);
    let a = &d["attachments"];
    assert_eq!(a["scanned"], 3);
    assert_eq!(a["withAttachments"], 2);
    assert_eq!(a["pdf"]["bytes"], 5000);
    assert_eq!(a["pdf"]["count"], 1);
    assert_eq!(a["images"]["bytes"], 700);
    assert_eq!(a["archives"], json!({"count": 0, "bytes": 0}));
    assert_eq!(a["other"], json!({"count": 0, "bytes": 0}));

    let y = key_of(&top, "y.org");
    let dy = detail(hand(), &q, "domain", y);
    assert_eq!(dy["attachments"]["scanned"], 2);
    assert_eq!(dy["attachments"]["withAttachments"], 2);
    assert_eq!(dy["attachments"]["archives"]["bytes"], 9000);
    assert_eq!(dy["attachments"]["other"]["bytes"], 1);
}

#[test]
fn hand_detail_period_is_contiguous_with_zero_years() {
    let q = base(&["domain", "message"]);
    let top = level(hand(), &q);
    let z = key_of(&top, "z.net");
    let d = detail(hand(), &q, "domain", z);
    assert_eq!(
        (d["firstYear"].as_u64(), d["lastYear"].as_u64()),
        (Some(2012), Some(2016))
    );
    let years: Vec<_> = d["perYear"]
        .as_array()
        .unwrap()
        .iter()
        .map(|y| y["year"].as_u64().unwrap())
        .collect();
    assert_eq!(years, [2012, 2013, 2014, 2015, 2016]);
    let counts: Vec<_> = d["perYear"]
        .as_array()
        .unwrap()
        .iter()
        .map(|y| y["count"].as_u64().unwrap())
        .collect();
    assert_eq!(counts, [1, 0, 0, 0, 1]);
}

#[test]
fn hand_detail_sender_and_message_nodes_have_no_top_senders() {
    let q = base(&["sender", "message"]);
    let top = level(hand(), &q);
    let b = key_of(&top, "b@y.org");
    let d = detail(hand(), &q, "sender", b);
    assert!(d["topSenders"].as_array().unwrap().is_empty());
    assert_eq!(d["node"]["sublabel"], "Bee");

    let top = level(hand(), &base(&["domain", "message"]));
    let y = key_of(&top, "y.org");
    let lm = level(
        hand(),
        &with(
            base(&["domain", "message"]),
            "path",
            json!([{"axis": "domain", "key": y}]),
        ),
    );
    let m = nodes(&lm)[0]["key"].as_u64().unwrap();
    let q_leaf = with(
        with(
            base(&["domain", "message"]),
            "path",
            json!([{"axis": "domain", "key": y}]),
        ),
        "generation",
        lm["generation"].clone(),
    );
    let dm = detail(hand(), &q_leaf, "message", m);
    assert!(dm["topSenders"].as_array().unwrap().is_empty());
    assert_eq!(dm["node"]["count"], 1);
}

#[test]
fn hand_top_senders_are_capped_at_five_and_sorted() {
    let mut m = Model::new();
    for i in 0..7u32 {
        let addr = format!("s{i}@big.com");
        let party = PartyInput {
            addr: &addr,
            name: "",
            host: "big.com",
            domain: "big.com",
        };
        for k in 0..=i {
            m.append(&[MessageInput {
                src: 0,
                uid: i * 100 + k,
                gm_msgid: 0,
                size: 1000 + i,
                day: day(2020, 1, 1),
                flags: Flags(Flags::SEEN),
                labels: &[],
                party: Some(party),
            }]);
        }
    }
    let s = wrap(m);
    let q = base(&["domain", "sender", "message"]);
    let top = level(&s, &q);
    let d = detail(&s, &q, "domain", key_of(&top, "big.com"));
    let senders = d["topSenders"].as_array().unwrap();
    assert_eq!(senders.len(), 5);
    let bytes: Vec<u64> = senders
        .iter()
        .map(|n| n["bytes"].as_u64().unwrap())
        .collect();
    assert!(
        bytes.windows(2).all(|w| w[0] >= w[1]),
        "descending by surface: {bytes:?}"
    );
    assert_eq!(senders[0]["label"], "s6@big.com");
    // on the count surface the order is by messages
    let qc = with(q, "surface", json!("count"));
    let dc = detail(&s, &qc, "domain", key_of(&level(&s, &qc), "big.com"));
    assert_eq!(dc["topSenders"][0]["label"], "s6@big.com");
    assert_eq!(dc["shareOfLevel"], 1.0);
}

#[test]
fn hand_detail_share_follows_the_surface() {
    let q = with(base(&["domain", "message"]), "surface", json!("count"));
    let top = level(hand(), &q);
    let x = key_of(&top, "x.com");
    let d = detail(hand(), &q, "domain", x);
    assert!((d["shareOfLevel"].as_f64().unwrap() - 3.0 / 9.0).abs() < 1e-12);
}

#[test]
fn hand_message_detail_needs_the_right_generation() {
    let g = ["domain", "message"];
    let top = level(hand(), &base(&g));
    let y = key_of(&top, "y.org");
    let path = json!([{"axis": "domain", "key": y}]);
    let q = with(base(&g), "path", path);
    let leaf = level(hand(), &q);
    let m = nodes(&leaf)[0]["key"].as_u64().unwrap();
    let generation = leaf["generation"].clone();
    // no generation: missingGeneration; wrong generation: staleGeneration; the level's: ok
    assert_eq!(
        code(&detail_raw(hand(), &q, "message", m)),
        "missingGeneration"
    );
    let stale = with(
        q.clone(),
        "generation",
        json!(generation.as_u64().unwrap() + 1),
    );
    assert_eq!(
        code(&detail_raw(hand(), &stale, "message", m)),
        "staleGeneration"
    );
    let fresh = with(q, "generation", generation);
    assert_eq!(detail(hand(), &fresh, "message", m)["node"]["key"], m);
}

#[test]
fn hand_search_is_a_case_insensitive_substring_on_the_level_labels() {
    let g = ["domain", "message"];
    let s = |text: &str| level(hand(), &with(base(&g), "search", json!(text)));
    assert_eq!(labels(&s("X.C")), ["x.com"]);
    assert_eq!(labels(&s("x.c")), ["x.com"]);
    assert_eq!(
        labels(&s(".")),
        ["y.org", "x.com", "z.net"],
        "the empty-label group has no dot"
    );
    assert!(nodes(&s("nothing")).is_empty());
    assert_eq!(totals(&s("nothing")), (0, 0, 0));
    // search keeps totals exact: only matching rows count
    assert_eq!(totals(&s("x.com")), (3, 650, 2));
    // an empty string is the same as no search
    assert_eq!(s(""), level(hand(), &base(&g)));
    // regex and SQL metacharacters are plain text
    for meta in [
        "(",
        ".*",
        "[a-z]",
        "%",
        "_",
        "\\",
        "'; DROP TABLE x;--",
        "\u{0}",
        "\n",
    ] {
        let r = level_raw(hand(), &with(base(&g), "search", json!(meta)));
        assert!(r.get("ok").is_some(), "{meta:?}: {r}");
    }
    assert!(nodes(&s("%")).is_empty() && nodes(&s(".*")).is_empty());
    // on the sender axis the display name is searched too
    let by_name = level(
        hand(),
        &with(base(&["sender", "message"]), "search", json!("BEE")),
    );
    assert_eq!(labels(&by_name), ["b@y.org"]);
    // on the year axis the year text is searched
    let years = level(
        hand(),
        &with(base(&["year", "message"]), "search", json!("202")),
    );
    assert_eq!(labels(&years), ["2022", "2021", "2020"]);
}

#[test]
fn hand_search_with_unicode_case_folding_does_not_panic() {
    let g = ["domain", "message"];
    for text in [
        "\u{130}",
        "i\u{307}",
        "\u{df}",
        "SS",
        "\u{3a3}",
        "\u{3c2}",
        "\u{1f600}",
        "\u{202e}",
        "\u{200b}",
    ] {
        let r = level_raw(hand(), &with(base(&g), "search", json!(text)));
        assert!(r.get("ok").is_some(), "{text:?}: {r}");
    }
}

#[test]
fn hand_every_message_of_the_level_is_in_others_when_nodes_cannot_hold_them() {
    // the model always returns at least one node when there is a group: limit is clamped to 1
    let l = level(hand(), &with(base(&["message"]), "limit", json!(1)));
    assert_eq!(nodes(&l).len(), 1);
    let o = &l["others"];
    assert_eq!(o["groups"], 8, "9 messages, 1 shown");
    let sum = nodes(&l)[0]["count"].as_u64().unwrap() + o["count"].as_u64().unwrap();
    assert_eq!(sum, 9);
}

// ---------------------------------------------------------------------------------------------------------
// 2. wire edge cases
// ---------------------------------------------------------------------------------------------------------

#[test]
fn empty_model_every_axis_gives_an_empty_level() {
    let s = wrap(Model::new());
    for axis in ["domain", "sender", "subdomain", "year", "label", "message"] {
        let g: Vec<&str> = if axis == "message" {
            vec!["message"]
        } else {
            vec![axis, "message"]
        };
        let l = level(&s, &base(&g));
        assert!(nodes(&l).is_empty(), "{axis}");
        assert!(l["others"].is_null(), "{axis}");
        assert_eq!(totals(&l), (0, 0, 0), "{axis}");
        assert_eq!(l["groupCount"], 0, "{axis}");
    }
    assert_eq!(s.info().stats.rows, 0);
}

#[test]
fn empty_model_detail_is_an_error_or_finite_numbers_never_a_nan() {
    let s = wrap(Model::new());
    let q = base(&["domain", "message"]);
    for key in [0u64, 1, 5] {
        let r = detail_raw(&s, &q, "domain", key);
        if let Some(ok) = r.get("ok") {
            let share = &ok["shareOfLevel"];
            assert!(
                share.is_number(),
                "shareOfLevel must be a JSON number, got {share} (NaN serializes as null)"
            );
        } else {
            assert!(ERROR_CODES.contains(&code(&r).as_str()));
        }
    }
}

#[test]
fn detail_of_a_node_with_a_level_total_of_zero_keeps_the_share_a_number() {
    // Every row filtered out: the level total is 0 and so is the node. 0/0 must not leave the bridge as null.
    let q = with(base(&["domain", "message"]), "sources", json!([9]));
    let top = level(hand(), &base(&["domain", "message"]));
    let x = key_of(&top, "x.com");
    let r = detail_raw(hand(), &q, "domain", x);
    let ok = r
        .get("ok")
        .unwrap_or_else(|| panic!("a known key is not an error: {r}"));
    assert!(
        ok["shareOfLevel"].is_number(),
        "shareOfLevel = {} (spec: number in 0..1)",
        ok["shareOfLevel"]
    );
    assert_eq!(ok["node"]["count"], 0);
}

#[test]
fn one_message_model() {
    let mut m = Model::new();
    m.append(&[MessageInput {
        src: 0,
        uid: 1,
        gm_msgid: 0,
        size: 42,
        day: day(2024, 2, 29),
        flags: Flags(0),
        labels: &[],
        party: Some(ANN),
    }]);
    let s = wrap(m);
    let q = base(&["domain", "sender", "message"]);
    let l = level(&s, &q);
    assert_eq!(summary(&l), vec![row("x.com", 1, 42, 1)]);
    assert!(l["others"].is_null());
    let d = detail(&s, &q, "domain", key_of(&l, "x.com"));
    assert_eq!(d["shareOfLevel"], 1.0);
    assert_eq!(
        (d["firstYear"].as_u64(), d["lastYear"].as_u64()),
        (Some(2024), Some(2024))
    );
    assert_eq!(d["perYear"].as_array().unwrap().len(), 1);
    let leaf = level(&s, &with(base(&["message"]), "limit", json!(500)));
    assert_eq!(nodes(&leaf)[0]["sublabel"], "2024-02-29");
}

#[test]
fn five_hundred_groups_have_no_others_five_hundred_and_one_do() {
    for (n, expect_others) in [(500u32, false), (501, true), (1000, true)] {
        let mut m = Model::with_capacity(n as usize);
        for i in 0..n {
            let addr = format!("u@d{i}.com");
            let host = format!("d{i}.com");
            let party = PartyInput {
                addr: &addr,
                name: "",
                host: &host,
                domain: &host,
            };
            m.append(&[MessageInput {
                src: 0,
                uid: i,
                gm_msgid: 0,
                size: 100 + i,
                day: day(2020, 1, 1),
                flags: Flags(Flags::SEEN),
                labels: &[],
                party: Some(party),
            }]);
        }
        let s = wrap(m);
        let l = level(&s, &with(base(&["domain", "message"]), "limit", json!(500)));
        assert_eq!(nodes(&l).len(), 500, "n={n}");
        assert_eq!(l["others"].is_null(), !expect_others, "n={n}");
        assert_eq!(l["groupCount"], n);
        let (tc, tb, tu) = totals(&l);
        let nc: u64 = nodes(&l).iter().map(|x| x["count"].as_u64().unwrap()).sum();
        let nb: u64 = nodes(&l).iter().map(|x| x["bytes"].as_u64().unwrap()).sum();
        let nu: u64 = nodes(&l)
            .iter()
            .map(|x| x["unread"].as_u64().unwrap())
            .sum();
        let (oc, ob, ou) = if expect_others {
            let o = &l["others"];
            (
                o["count"].as_u64().unwrap(),
                o["bytes"].as_u64().unwrap(),
                o["unread"].as_u64().unwrap(),
            )
        } else {
            (0, 0, 0)
        };
        assert_eq!(
            (nc + oc, nb + ob, nu + ou),
            (tc, tb, tu),
            "n={n}: nodes + others == totals"
        );
        if expect_others {
            assert_eq!(l["others"]["groups"], n - 500);
        }
        // the largest first: sizes 100+i, so the biggest domain is d{n-1}
        assert_eq!(nodes(&l)[0]["label"], format!("d{}.com", n - 1));
    }
}

#[test]
fn query_validation_codes() {
    let s = hand();
    let g = &["domain", "sender", "message"];
    assert_eq!(code(&level_raw(s, &base(&[]))), "emptyGroupBy");
    assert_eq!(
        code(&level_raw(s, &base(&["domain", "domain"]))),
        "duplicateAxis"
    );
    assert_eq!(
        code(&level_raw(s, &base(&["domain", "sender", "domain"]))),
        "duplicateAxis"
    );
    assert_eq!(
        code(&level_raw(s, &base(&["message", "domain"]))),
        "messageNotLast"
    );
    assert_eq!(
        code(&level_raw(s, &base(&["message", "message"]))),
        "duplicateAxis"
    );
    let deep = with(
        base(g),
        "path",
        json!([{"axis":"domain","key":1},{"axis":"sender","key":1},{"axis":"message","key":1}]),
    );
    assert_eq!(code(&level_raw(s, &deep)), "pathTooDeep");
    let mismatch = with(base(g), "path", json!([{"axis":"year","key":2020}]));
    assert_eq!(code(&level_raw(s, &mismatch)), "pathAxisMismatch");
    let unknown = with(base(g), "path", json!([{"axis":"domain","key": u32::MAX}]));
    assert_eq!(code(&level_raw(s, &unknown)), "unknownKey");
    let unknown_year = with(
        base(&["year", "message"]),
        "path",
        json!([{"axis":"year","key": 1}]),
    );
    let r = level_raw(s, &unknown_year);
    assert!(
        r.get("error").is_some() || nodes(r.get("ok").unwrap()).is_empty(),
        "{r}"
    );
    // message key in the path without a generation
    let msg_path = with(base(&["domain", "message", "year"]), "path", json!([]));
    assert_eq!(code(&level_raw(s, &msg_path)), "messageNotLast");
}

#[test]
fn json_boundaries_are_bad_requests_not_panics() {
    let s = hand();
    let ok = base(&["domain", "message"]);
    let bad = |q: Value| code(&level_raw(s, &q));
    assert_eq!(
        bad(with(ok.clone(), "limit", json!(4_294_967_296u64))),
        "badRequest"
    );
    assert_eq!(bad(with(ok.clone(), "limit", json!(-1))), "badRequest");
    assert_eq!(bad(with(ok.clone(), "limit", json!(1.5))), "badRequest");
    assert_eq!(bad(with(ok.clone(), "limit", json!("5"))), "badRequest");
    assert_eq!(bad(with(ok.clone(), "limit", Value::Null)), "badRequest");
    assert_eq!(
        bad(with(ok.clone(), "sources", json!([65_536]))),
        "badRequest"
    );
    assert_eq!(bad(with(ok.clone(), "sources", json!([-1]))), "badRequest");
    assert_eq!(
        bad(with(
            ok.clone(),
            "path",
            json!([{"axis":"domain","key": 4_294_967_296u64}])
        )),
        "badRequest"
    );
    assert_eq!(bad(with(ok.clone(), "generation", json!(-1))), "badRequest");
    assert_eq!(
        bad(with(ok.clone(), "generation", json!(1.5))),
        "badRequest"
    );
    assert_eq!(
        bad(with(ok.clone(), "surface", json!("Size"))),
        "badRequest"
    );
    assert_eq!(bad(with(ok.clone(), "box", json!("sent "))), "badRequest");
    assert_eq!(
        bad(with(ok.clone(), "groupBy", json!(["domain", "nope"]))),
        "badRequest"
    );
    assert_eq!(bad(with(ok.clone(), "descending", json!(1))), "badRequest");
    let mut extra = ok.clone();
    extra["path"] = json!("/etc/passwd");
    assert_eq!(bad(extra), "badRequest");
    // generation = 2^53 + something: accepted as u64 (the wire says < 2^53 but must not panic)
    let r = level_raw(s, &with(ok, "generation", json!(u64::MAX)));
    assert!(r.get("ok").is_some() || r.get("error").is_some());
}

#[test]
fn raw_payload_hostility_never_panics_and_always_returns_an_envelope() {
    let s = hand();
    let deep_open = "[".repeat(200_000);
    let deep_obj = "{\"a\":".repeat(100_000);
    let payloads: Vec<String> = vec![
        String::new(),
        "null".into(),
        "[]".into(),
        "{}".into(),
        "\u{feff}{}".into(),
        "{\"limit\":".into(),
        deep_open,
        deep_obj,
        "{\"search\":\"\\ud800\"}".into(),
        "{\"search\":\"\\udc00\\ud800\"}".into(),
        format!("{{\"x\":\"{}\"}}", "a".repeat(5_000_000)),
        "\u{0}".into(),
        "1e999".into(),
    ];
    for p in &payloads {
        for op in [
            "queryLevel",
            "nodeDetail",
            "init",
            "",
            "queryLevel\u{0}",
            "QUERYLEVEL",
        ] {
            let text = dispatch(Some(s), op, p);
            let v: Value = serde_json::from_str(&text)
                .unwrap_or_else(|e| panic!("not JSON: {e}: {}", &text[..text.len().min(200)]));
            assert!(v.get("ok").is_some() ^ v.get("error").is_some());
            if let Some(c) = v["error"]["code"].as_str() {
                assert!(ERROR_CODES.contains(&c), "{c}");
            }
        }
    }
}

#[test]
fn a_lone_surrogate_in_the_search_box_is_a_bad_request_not_a_crash() {
    // JSON.stringify("\ud800") yields "\ud800" (a lone surrogate escape): serde_json rejects it.
    let text = r#"{"surface":"size","box":"all","read":"all","sources":[],"groupBy":["domain","message"],"path":[],"search":"\ud800","limit":5,"sort":"surface","descending":true,"generation":null}"#;
    let v: Value = serde_json::from_str(&dispatch(Some(hand()), "queryLevel", text)).unwrap();
    assert_eq!(code(&v), "badRequest");
}

#[test]
fn unknown_and_misspelled_ops_and_a_missing_session() {
    let q = base(&["domain", "message"]).to_string();
    let v: Value = serde_json::from_str(&dispatch(None, "queryLevel", &q)).unwrap();
    assert_eq!(code(&v), "notInitialized");
    let v: Value = serde_json::from_str(&dispatch(None, "nodeDetail", "garbage")).unwrap();
    assert_eq!(
        code(&v),
        "notInitialized",
        "no session beats a malformed payload"
    );
    let v: Value = serde_json::from_str(&dispatch(None, "init", &q)).unwrap();
    assert_eq!(
        code(&v),
        "badRequest",
        "init is not a call op; an unknown op is checked first"
    );
}

#[test]
fn init_validation_and_a_rejected_request_never_drops_the_session() {
    let mut dropped = false;
    for bad in [
        r#"{"source":"demo","demoCount":0,"demoSeed":null}"#,
        r#"{"source":"demo","demoCount":5000001,"demoSeed":null}"#,
        r#"{"source":"demo","demoCount":4294967296,"demoSeed":null}"#,
        r#"{"source":"demo","demoCount":10,"demoSeed":"-1"}"#,
        r#"{"source":"demo","demoCount":10,"demoSeed":"0x"}"#,
        r#"{"source":"demo","demoCount":10,"demoSeed":"18446744073709551616"}"#,
        r#"{"source":"auto","demoCount":10,"demoSeed":null,"path":"x"}"#,
        r#"{"source":"database","demoCount":null,"demoSeed":null}"#,
        "not json",
        "",
    ] {
        let (text, session) = init_with(bad, Mode::Wasm, || dropped = true);
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(code(&v), "badRequest", "{bad}");
        assert!(session.is_none());
    }
    assert!(!dropped, "before_load must not run for a rejected request");
    // boundaries that are accepted
    for (count, seed) in [
        (1u32, "0"),
        (3, "18446744073709551615"),
        (3, "0xFFFFFFFFFFFFFFFF"),
        (3, " 12 "),
    ] {
        let cfg = json!({"source": "demo", "demoCount": count, "demoSeed": seed}).to_string();
        let (text, session) = init(&cfg, Mode::Wasm);
        let v: Value = serde_json::from_str(&text).unwrap();
        assert!(v.get("ok").is_some(), "{count} {seed}: {text}");
        assert_eq!(v["ok"]["stats"]["rows"], count);
        assert!(session.is_some());
    }
    // the contract source ignores the demo fields entirely
    let (text, session) = init(
        r#"{"source":"contract","demoCount":0,"demoSeed":"zz"}"#,
        Mode::Tauri,
    );
    let v: Value = serde_json::from_str(&text).unwrap();
    assert!(v.get("ok").is_some(), "{text}");
    assert!(session.is_some());
}

#[test]
fn init_seed_is_a_string_and_roundtrips_above_2_pow_53() {
    let (text, _) = init(
        r#"{"source":"demo","demoCount":10,"demoSeed":"18446744073709551615"}"#,
        Mode::Wasm,
    );
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["ok"]["source"]["seed"], "18446744073709551615");
    assert_eq!(v["ok"]["source"]["kind"], "demo");
    assert_eq!(v["ok"]["source"]["count"], 10);
    assert_eq!(v["ok"]["accounts"][0]["email"], "demo@gmail.com");
    assert_eq!(v["ok"]["accounts"][0]["sources"], json!([0]));
    assert_eq!(v["ok"]["palette"]["colors"].as_array().unwrap().len(), 11);
}

#[test]
fn demo_with_one_message_and_boundary_counts() {
    let s = demo(1);
    let l = level(&s, &base(&["domain", "sender", "message"]));
    assert!(nodes(&l).len() <= 1);
    assert_eq!(totals(&l).0, 1);
    for axis in ["domain", "sender", "subdomain", "year", "label", "message"] {
        let g: Vec<&str> = if axis == "message" {
            vec!["message"]
        } else {
            vec![axis, "message"]
        };
        let l = level(&s, &base(&g));
        assert!(!nodes(&l).is_empty(), "{axis}");
    }
}

// ---------------------------------------------------------------------------------------------------------
// 3. hostile text and enrichment
// ---------------------------------------------------------------------------------------------------------

fn party_model(parties: &[PartyInput<'_>]) -> Session {
    let mut m = Model::new();
    for (i, p) in parties.iter().enumerate() {
        m.append(&[MessageInput {
            src: 0,
            uid: u32::try_from(i).unwrap(),
            gm_msgid: 0,
            size: 1000 + u32::try_from(i).unwrap(),
            day: day(2023, 3, 3),
            flags: Flags(Flags::SEEN),
            labels: &[],
            party: Some(*p),
        }]);
    }
    wrap(m)
}

/// Every text field of a node as seen by the UI.
fn texts(n: &Value) -> Vec<String> {
    let mut v = vec![
        n["label"].as_str().unwrap().to_owned(),
        n["displayLabel"].as_str().unwrap().to_owned(),
    ];
    if let Some(s) = n["sublabel"].as_str() {
        v.push(s.to_owned());
    }
    v
}

fn assert_node_text_is_safe(n: &Value) {
    for t in texts(n) {
        assert!(
            !t.chars().any(is_invisible_or_control),
            "invisible char survived in {t:?}"
        );
        assert!(
            t.chars().count() <= 256,
            "text of {} chars",
            t.chars().count()
        );
    }
    let c = n["color"].as_str().unwrap();
    assert!(
        c.len() == 7
            && c.starts_with('#')
            && c[1..]
                .chars()
                .all(|x| x.is_ascii_hexdigit() && !x.is_ascii_uppercase()),
        "color {c}"
    );
    if n["suspicious"] == true {
        assert_eq!(
            n["displayLabel"], n["label"],
            "a suspicious host is shown by its ASCII label"
        );
        assert_eq!(n["hostKind"], "dns");
    }
    if n["impersonates"] == true {
        assert_eq!(n["axis"], "sender");
    }
}

#[test]
fn hostile_labels_names_and_addresses_are_sanitized_and_clipped() {
    let huge_name = "N\u{202e}\u{200b}".repeat(300_000);
    let long_host = format!("{}.com", "h".repeat(400));
    let long_addr = format!("{}@{}", "l".repeat(400), long_host);
    let parties = [
        PartyInput {
            addr: "rlo\u{202e}@evil.example",
            name: "Pay\u{200b}Pal\u{202e}",
            host: "evil.example",
            domain: "evil.example",
        },
        PartyInput {
            addr: "nul\u{0}@x.example",
            name: "tab\tnew\nline\r",
            host: "x.example",
            domain: "x.example",
        },
        PartyInput {
            addr: "a@b.example",
            name: &huge_name,
            host: "b.example",
            domain: "b.example",
        },
        PartyInput {
            addr: &long_addr,
            name: "",
            host: &long_host,
            domain: &long_host,
        },
        PartyInput {
            addr: "<img src=x onerror=alert(1)>@h.example",
            name: "<script>alert(1)</script>",
            host: "h.example",
            domain: "h.example",
        },
        PartyInput {
            addr: "bidi@\u{5d0}\u{5d1}.example",
            name: "\u{2066}iso\u{2069}",
            host: "\u{5d0}\u{5d1}.example",
            domain: "\u{5d0}\u{5d1}.example",
        },
        PartyInput {
            addr: "zw\u{200d}j@z.example",
            name: "\u{feff}bom\u{2028}ls\u{2029}ps\u{85}nel",
            host: "z.example",
            domain: "z.example",
        },
        PartyInput {
            addr: "e@\u{1f600}.example",
            name: "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}",
            host: "\u{1f600}.example",
            domain: "\u{1f600}.example",
        },
    ];
    let s = party_model(&parties);
    for axis in ["domain", "sender", "subdomain"] {
        let q = base(&[axis, "message"]);
        let text = dispatch(Some(&s), "queryLevel", &q.to_string());
        assert!(
            text.len() < 200_000,
            "{axis}: a level of 8 groups is {} bytes",
            text.len()
        );
        let v: Value = serde_json::from_str(&text).unwrap();
        for n in nodes(&v["ok"]) {
            assert_node_text_is_safe(n);
        }
        // the message leaf and the detail go through the same enrichment
        let top = &v["ok"];
        for n in nodes(top) {
            let d = detail(&s, &q, axis, n["key"].as_u64().unwrap());
            assert_node_text_is_safe(&d["node"]);
            for t in d["topSenders"].as_array().unwrap() {
                assert_node_text_is_safe(t);
            }
        }
    }
    let leaf = level(&s, &base(&["message"]));
    for n in nodes(&leaf) {
        assert_node_text_is_safe(n);
    }
}

#[test]
fn clipped_text_ends_with_one_ellipsis_and_no_split_char() {
    let long = "\u{e9}".repeat(1000);
    let host = format!("{long}.com");
    let s = party_model(&[PartyInput {
        addr: "a@x.example",
        name: &long,
        host: "x.example",
        domain: &host,
    }]);
    let l = level(&s, &base(&["domain", "message"]));
    let label = nodes(&l)[0]["label"].as_str().unwrap();
    assert_eq!(label.chars().count(), 256);
    assert!(label.ends_with('\u{2026}'));
    assert_eq!(label.chars().filter(|&c| c == '\u{2026}').count(), 1);
    // exactly 256 chars is untouched, 257 is clipped
    for (n, clipped) in [(255usize, false), (256, false), (257, true)] {
        let name = "n".repeat(n);
        let s = party_model(&[PartyInput {
            addr: "a@x.example",
            name: &name,
            host: "x.example",
            domain: "x.example",
        }]);
        let l = level(&s, &base(&["sender", "message"]));
        let sub = nodes(&l)[0]["sublabel"].as_str().unwrap().to_owned();
        assert_eq!(sub.chars().count(), n.min(256), "n={n}");
        assert_eq!(sub.ends_with('\u{2026}'), clipped, "n={n}");
    }
}

#[test]
fn host_kinds_and_suspicious_flags() {
    let punycode_rlo = "xn--ab-g4t.com"; // a<RLO>b.com
    let punycode_zwj = "xn--ab-m1t.com"; // a<ZWJ>b.com
    let parties = [
        PartyInput {
            addr: "d@[ipv6]",
            name: "",
            host: "[ipv6]",
            domain: "[ipv6]",
        },
        PartyInput {
            addr: "p@[192.0.2.1]",
            name: "",
            host: "[192.0.2.1]",
            domain: "[192.0.2.1]",
        },
        PartyInput {
            addr: "q@[ipv6x]",
            name: "",
            host: "[ipv6x]",
            domain: "[ipv6x]",
        },
        PartyInput {
            addr: "u@xn--bcher-kva.de",
            name: "",
            host: "xn--bcher-kva.de",
            domain: "xn--bcher-kva.de",
        },
        PartyInput {
            addr: "u@xn--pple-43d.com",
            name: "",
            host: "xn--pple-43d.com",
            domain: "xn--pple-43d.com",
        },
        PartyInput {
            addr: "u@xn--.com",
            name: "",
            host: "xn--.com",
            domain: "xn--.com",
        },
        PartyInput {
            addr: "u@xn--zzzzzzzz--.net",
            name: "",
            host: "xn--zzzzzzzz--.net",
            domain: "xn--zzzzzzzz--.net",
        },
        PartyInput {
            addr: "u@XN--BCHER-KVA.DE",
            name: "",
            host: "XN--BCHER-KVA.DE",
            domain: "XN--BCHER-KVA.DE",
        },
        PartyInput {
            addr: "u@a.com",
            name: "",
            host: punycode_rlo,
            domain: punycode_rlo,
        },
        PartyInput {
            addr: "u@b.com",
            name: "",
            host: punycode_zwj,
            domain: punycode_zwj,
        },
    ];
    let s = party_model(&parties);
    let l = level(&s, &base(&["domain", "message"]));
    let by: BTreeMap<String, &Value> = nodes(&l)
        .iter()
        .map(|n| (n["label"].as_str().unwrap().to_owned(), n))
        .collect();
    assert_eq!(by["[ipv6]"]["hostKind"], "ipv6");
    assert_eq!(by["[192.0.2.1]"]["hostKind"], "ipv4");
    assert_eq!(
        by["[ipv6x]"]["hostKind"], "ipv4",
        "any other bracketed host"
    );
    assert_eq!(by["[ipv6]"]["suspicious"], false);
    assert_eq!(by["xn--bcher-kva.de"]["hostKind"], "dns");
    assert_eq!(by["xn--bcher-kva.de"]["displayLabel"], "b\u{fc}cher.de");
    assert_eq!(by["xn--bcher-kva.de"]["suspicious"], false);
    assert_eq!(
        by["xn--pple-43d.com"]["suspicious"], true,
        "Cyrillic a in a Latin word"
    );
    assert_eq!(by["xn--pple-43d.com"]["displayLabel"], "xn--pple-43d.com");
    for n in nodes(&l) {
        assert_node_text_is_safe(n);
    }
    // an IDN that decodes to bidi/zero-width text is never rendered raw
    for label in [punycode_rlo, punycode_zwj] {
        let n = by[label];
        assert!(
            !n["displayLabel"]
                .as_str()
                .unwrap()
                .chars()
                .any(is_invisible_or_control),
            "{label}: {}",
            n["displayLabel"]
        );
    }
    // the same host on the sender axis keeps `local@` in front of the Unicode form
    let sl = level(&s, &base(&["sender", "message"]));
    let sender = nodes(&sl)
        .iter()
        .find(|n| n["label"] == "u@xn--bcher-kva.de")
        .unwrap();
    assert_eq!(sender["displayLabel"], "u@b\u{fc}cher.de");
    assert_eq!(sender["hostKind"], "dns");
    let v6 = nodes(&sl)
        .iter()
        .find(|n| n["label"] == "d@[ipv6]")
        .unwrap();
    assert_eq!(v6["hostKind"], "ipv6");
}

#[test]
fn impersonation_is_flagged_on_the_sender_axis_only() {
    let parties = [
        PartyInput {
            addr: "promo@evil.example",
            name: "support@apple.com",
            host: "evil.example",
            domain: "evil.example",
        },
        PartyInput {
            addr: "support@apple.com",
            name: "Apple Support <support@apple.com>",
            host: "apple.com",
            domain: "apple.com",
        },
        PartyInput {
            addr: "x@honest.example",
            name: "Honest Person",
            host: "honest.example",
            domain: "honest.example",
        },
        PartyInput {
            addr: "y@other.example",
            name: "Support@Apple.com",
            host: "other.example",
            domain: "other.example",
        },
    ];
    let s = party_model(&parties);
    let l = level(&s, &base(&["sender", "message"]));
    let flag = |label: &str| {
        nodes(&l).iter().find(|n| n["label"] == label).unwrap()["impersonates"].clone()
    };
    assert_eq!(flag("promo@evil.example"), true);
    assert_eq!(flag("x@honest.example"), false);
    assert_eq!(flag("y@other.example"), true, "case-insensitive");
    assert_eq!(
        flag("support@apple.com"),
        false,
        "the name carries the sender's own address"
    );
    for axis in ["domain", "subdomain", "message"] {
        let g: Vec<&str> = if axis == "message" {
            vec!["message"]
        } else {
            vec![axis, "message"]
        };
        let o = level(&s, &base(&g));
        assert!(
            nodes(&o).iter().all(|n| n["impersonates"] == false),
            "{axis}"
        );
    }
}

#[test]
fn year_and_label_nodes_have_no_host_semantics() {
    let l = level(contract(), &base(&["label", "message"]));
    for n in nodes(&l) {
        assert_eq!(n["hostKind"], "none");
        assert_eq!(n["suspicious"], false);
        assert_eq!(n["impersonates"], false);
    }
    // the hostile and the 400-char label of the contract fixture
    let hostile = nodes(&l)
        .iter()
        .find(|n| n["label"].as_str().unwrap().starts_with("Pay"))
        .expect("hostile label present");
    assert_eq!(hostile["label"], "Pay\u{fffd}\u{fffd}Pal");
    let long = nodes(&l)
        .iter()
        .find(|n| n["label"].as_str().unwrap().starts_with("LLL"))
        .expect("long label present");
    assert_eq!(long["label"].as_str().unwrap().chars().count(), 256);
    // the id-0 group: empty label, never null
    assert!(nodes(&l).iter().any(|n| n["label"] == "" && n["key"] == 0));
}

// ---------------------------------------------------------------------------------------------------------
// 4. generated queries: invariants on the contract and the demo sessions
// ---------------------------------------------------------------------------------------------------------

const AXES: [&str; 5] = ["domain", "sender", "subdomain", "year", "label"];
const SORTS: [&str; 5] = ["surface", "count", "bytes", "lastDate", "label"];
const BOXES: [&str; 3] = ["all", "received", "sent"];
const READS: [&str; 3] = ["all", "unread", "read"];

/// A valid group-by of 1..=3 distinct axes plus the message leaf.
fn gen_group_by(r: &mut Rng) -> Vec<&'static str> {
    let mut pool = AXES.to_vec();
    let n = 1 + r.below(3);
    let mut out = Vec::new();
    for _ in 0..n {
        let i = r.below(pool.len());
        out.push(pool.remove(i));
    }
    out.push("message");
    out
}

fn gen_query(r: &mut Rng, s: &Session, sources_pool: &[u16]) -> Value {
    let group_by = gen_group_by(r);
    let mut q = base(&group_by);
    q["surface"] = json!(if r.below(2) == 0 { "size" } else { "count" });
    q["box"] = json!(r.pick(&BOXES));
    q["read"] = json!(r.pick(&READS));
    q["sort"] = json!(r.pick(&SORTS));
    q["descending"] = json!(r.below(2) == 0);
    q["limit"] = json!(*r.pick(&[1u32, 2, 5, 17, 50, 200, 500]));
    q["sources"] = match r.below(4) {
        0 => json!([r.pick(sources_pool)]),
        1 => json!([sources_pool[0], sources_pool[sources_pool.len() - 1]]),
        _ => json!([]),
    };
    // a random path: drill through random nodes while levels are non-empty
    let depth = r.below(group_by.len() - 1 + 1).min(group_by.len() - 1);
    for axis in group_by.iter().take(depth) {
        let probe = with(q.clone(), "limit", json!(500));
        let l = level(s, &probe);
        let ns = nodes(&l);
        if ns.is_empty() {
            break;
        }
        let pick = &ns[r.below(ns.len())];
        let mut path = q["path"].as_array().unwrap().clone();
        path.push(json!({"axis": axis, "key": pick["key"]}));
        q["path"] = Value::Array(path);
    }
    if r.below(3) == 0 {
        let probe = with(q.clone(), "limit", json!(500));
        let l = level(s, &probe);
        let ns = nodes(&l);
        if !ns.is_empty() {
            let label = ns[r.below(ns.len())]["label"].as_str().unwrap().to_owned();
            let take: String = label
                .chars()
                .skip(r.below(3))
                .take(1 + r.below(4))
                .collect();
            if !take.is_empty() {
                q["search"] = json!(take);
            }
        }
    }
    q
}

fn sums(ns: &[Value]) -> (u64, u64, u64) {
    ns.iter().fold((0, 0, 0), |a, n| {
        (
            a.0 + n["count"].as_u64().unwrap(),
            a.1 + n["bytes"].as_u64().unwrap(),
            a.2 + n["unread"].as_u64().unwrap(),
        )
    })
}

/// The comparison tuple of the model's documented order: `(primary, secondary, key)`; ties end on the key.
fn metric(n: &Value, q: &Value) -> (u64, u64, u64) {
    let key = n["key"].as_u64().unwrap();
    let (bytes, count, last) = (
        n["bytes"].as_u64().unwrap(),
        n["count"].as_u64().unwrap(),
        n["lastDay"].as_u64().unwrap(),
    );
    if n["axis"] == "message" {
        // leaf (spec 01 2.3 step 5): Surface/Count/Bytes by (size, day), LastDate by (day, size)
        return match q["sort"].as_str().unwrap() {
            "lastDate" => (last, bytes, key),
            _ => (bytes, last, key),
        };
    }
    let primary = match q["sort"].as_str().unwrap() {
        "surface" => {
            if q["surface"] == "size" {
                bytes
            } else {
                count
            }
        }
        "count" => count,
        "bytes" => bytes,
        "lastDate" => last,
        _ => 0,
    };
    (primary, 0, key)
}

fn check_level_invariants(s: &Session, q: &Value) {
    let l = level(s, q);
    let ns = nodes(&l);
    let group_by = q["groupBy"].as_array().unwrap();
    let depth = q["path"].as_array().unwrap().len();
    let axis = group_by[depth].as_str().unwrap();
    let limit = (q["limit"].as_u64().unwrap()).clamp(1, 500) as usize;
    assert_eq!(l["axis"], axis, "{q}");
    assert_eq!(l["depth"], depth);
    assert!(ns.len() <= limit);
    assert!(l["groupCount"].as_u64().unwrap() as usize >= ns.len());
    assert_eq!(l["multiMembership"], axis == "label");
    // others present exactly when groups were cut
    let cut = l["groupCount"].as_u64().unwrap() as usize > ns.len();
    assert_eq!(!l["others"].is_null(), cut, "{q}");
    if cut {
        assert_eq!(ns.len(), limit, "a cut level fills its limit: {q}");
        assert_eq!(
            l["others"]["groups"].as_u64().unwrap() as usize,
            l["groupCount"].as_u64().unwrap() as usize - ns.len()
        );
    }
    // nodes + others == totals (not for the multi-membership label axis, where nodes may overlap)
    let (nc, nb, nu) = sums(ns);
    let (oc, ob, ou) = if cut {
        let o = &l["others"];
        (
            o["count"].as_u64().unwrap(),
            o["bytes"].as_u64().unwrap(),
            o["unread"].as_u64().unwrap(),
        )
    } else {
        (0, 0, 0)
    };
    let (tc, tb, tu) = totals(&l);
    if axis == "label" {
        assert!(
            nc + oc >= tc && nb + ob >= tb,
            "label memberships cover the distinct rows: {q}"
        );
        assert!(ns.iter().all(|n| n["count"].as_u64().unwrap() <= tc));
    } else {
        assert_eq!(
            (nc + oc, nb + ob, nu + ou),
            (tc, tb, tu),
            "nodes + others == totals: {q}"
        );
    }
    assert!(tu <= tc);
    // ordering: strictly increasing by (metric, key) in the requested direction
    let desc = q["descending"].as_bool().unwrap();
    if q["sort"] != "label" {
        for w in ns.windows(2) {
            let (a, b) = (metric(&w[0], q), metric(&w[1], q));
            // primary then secondary follow the direction; the key always ascends
            let head = |m: (u64, u64, u64)| (m.0, m.1);
            let ordered = if desc {
                head(a) > head(b)
            } else {
                head(a) < head(b)
            };
            assert!(
                ordered || (head(a) == head(b) && a.2 < b.2),
                "order {a:?} then {b:?} (desc={desc}): {q}"
            );
        }
    } else {
        for w in ns.windows(2) {
            let (a, b) = (
                w[0]["label"].as_str().unwrap(),
                w[1]["label"].as_str().unwrap(),
            );
            if axis == "year" {
                let (ka, kb) = (w[0]["key"].as_u64().unwrap(), w[1]["key"].as_u64().unwrap());
                assert!(if desc { ka > kb } else { ka < kb });
            } else if a != b {
                // the model compares raw (post-sanitize labels may merge distinct ids: only check the equal-label tie rule)
            }
        }
    }
    // per node invariants
    for n in ns {
        assert_node_text_is_safe(n);
        assert!(
            n["count"].as_u64().unwrap() >= 1,
            "an empty group is never returned: {q}"
        );
        assert!(n["unread"].as_u64().unwrap() <= n["count"].as_u64().unwrap());
        assert!(
            n["firstDay"].as_u64().unwrap() <= n["lastDay"].as_u64().unwrap(),
            "{n}"
        );
        assert!(n["lastDay"].as_u64().unwrap() <= 65_535);
        assert_eq!(n["axis"], axis);
        let last_level = depth + 1 == group_by.len();
        assert_eq!(
            n["drillable"],
            !(last_level || axis == "message"),
            "drillable rule at depth {depth}"
        );
        if axis == "year" {
            assert_eq!(n["label"], n["key"].as_u64().unwrap().to_string());
        }
    }
    // the limit is a prefix of the full ordering
    if limit < 500 {
        let full = level(s, &with(q.clone(), "limit", json!(500)));
        let fns = nodes(&full);
        assert_eq!(
            &fns[..ns.len().min(fns.len())],
            &ns[..ns.len().min(fns.len())],
            "limit {limit} is a prefix of limit 500: {q}"
        );
    }
    // determinism
    assert_eq!(level(s, q), l, "same query, same answer");
}

fn check_metamorphic(s: &Session, q: &Value, sources: &[u16]) {
    let all = with(
        with(with(q.clone(), "box", json!("all")), "read", json!("all")),
        "sources",
        json!([]),
    );
    let t_all = totals(&level(s, &all));
    // box partition
    let r = totals(&level(s, &with(all.clone(), "box", json!("received"))));
    let se = totals(&level(s, &with(all.clone(), "box", json!("sent"))));
    assert_eq!(
        (r.0 + se.0, r.1 + se.1, r.2 + se.2),
        t_all,
        "received + sent == all: {q}"
    );
    // read partition
    let u = totals(&level(s, &with(all.clone(), "read", json!("unread"))));
    let rd = totals(&level(s, &with(all.clone(), "read", json!("read"))));
    assert_eq!(
        (u.0 + rd.0, u.1 + rd.1, u.2 + rd.2),
        t_all,
        "unread + read == all: {q}"
    );
    assert_eq!(u.2, u.0);
    assert_eq!(rd.2, 0);
    // sources partition (every row has one mailbox)
    let mut by_src = (0, 0, 0);
    for &src in sources {
        let t = totals(&level(s, &with(all.clone(), "sources", json!([src]))));
        by_src = (by_src.0 + t.0, by_src.1 + t.1, by_src.2 + t.2);
    }
    assert_eq!(by_src, t_all, "sum over mailboxes == all: {q}");
    // adding a filter never adds rows
    let sent_unread = totals(&level(
        s,
        &with(
            with(all.clone(), "box", json!("sent")),
            "read",
            json!("unread"),
        ),
    ));
    assert!(sent_unread.0 <= se.0 && sent_unread.0 <= u.0);
}

fn check_drill_and_detail(s: &Session, q: &Value) {
    let depth = q["path"].as_array().unwrap().len();
    let group_by = q["groupBy"].as_array().unwrap();
    if depth + 1 >= group_by.len() {
        return;
    }
    let axis = group_by[depth].as_str().unwrap();
    let l = level(s, &with(q.clone(), "limit", json!(500)));
    let ns = nodes(&l);
    for n in ns.iter().take(3) {
        let key = n["key"].as_u64().unwrap();
        // child totals == the parent node (the label axis too: rows that carry the label)
        let mut path = q["path"].as_array().unwrap().clone();
        path.push(json!({"axis": axis, "key": key}));
        let child = with(
            with(q.clone(), "path", Value::Array(path)),
            "search",
            Value::Null,
        );
        let parent = with(q.clone(), "search", Value::Null);
        // with a search active the parent node counts only the matching rows: compare without it
        let pl = level(s, &with(parent.clone(), "limit", json!(500)));
        let pn = nodes(&pl).iter().find(|x| x["key"].as_u64() == Some(key));
        let cl = level(s, &child);
        if let Some(pn) = pn {
            let expect = (
                pn["count"].as_u64().unwrap(),
                pn["bytes"].as_u64().unwrap(),
                pn["unread"].as_u64().unwrap(),
            );
            assert_eq!(
                totals(&cl),
                expect,
                "child totals == parent node: {q} key {key}"
            );
        }
        // the detail of the same node
        let d = detail(s, &parent, axis, key);
        if let Some(pn) = pn {
            assert_eq!(&d["node"], pn, "detail.node == the level's node: {q}");
            let per: u64 = d["perYear"]
                .as_array()
                .unwrap()
                .iter()
                .map(|y| y["count"].as_u64().unwrap())
                .sum();
            assert_eq!(
                per,
                pn["count"].as_u64().unwrap(),
                "perYear sums to the count"
            );
            let perb: u64 = d["perYear"]
                .as_array()
                .unwrap()
                .iter()
                .map(|y| y["bytes"].as_u64().unwrap())
                .sum();
            assert_eq!(perb, pn["bytes"].as_u64().unwrap());
            let years: Vec<u64> = d["perYear"]
                .as_array()
                .unwrap()
                .iter()
                .map(|y| y["year"].as_u64().unwrap())
                .collect();
            assert!(
                years.windows(2).all(|w| w[1] == w[0] + 1),
                "contiguous years {years:?}"
            );
            if !years.is_empty() {
                assert_eq!(years[0], d["firstYear"].as_u64().unwrap());
                assert_eq!(*years.last().unwrap(), d["lastYear"].as_u64().unwrap());
            }
            let share = d["shareOfLevel"].as_f64().expect("share is a number");
            assert!((0.0..=1.0).contains(&share), "share {share}");
            let (t_c, t_b, _) = totals(&pl);
            let expect = if q["surface"] == "size" {
                if t_b == 0 {
                    0.0
                } else {
                    pn["bytes"].as_f64().unwrap() / t_b as f64
                }
            } else if t_c == 0 {
                0.0
            } else {
                pn["count"].as_f64().unwrap() / t_c as f64
            };
            if axis != "label" {
                assert!(
                    (share - expect).abs() < 1e-9,
                    "share {share} vs {expect}: {q}"
                );
            }
            let top = d["topSenders"].as_array().unwrap();
            assert!(top.len() <= 5);
            if axis == "sender" {
                assert!(top.is_empty());
            }
            let m = |x: &Value| {
                if q["surface"] == "size" {
                    x["bytes"].as_u64().unwrap()
                } else {
                    x["count"].as_u64().unwrap()
                }
            };
            assert!(
                top.windows(2).all(|w| m(&w[0]) >= m(&w[1])),
                "top senders sorted"
            );
            let tc: u64 = top.iter().map(|x| x["count"].as_u64().unwrap()).sum();
            assert!(tc <= pn["count"].as_u64().unwrap());
            for t in top {
                assert_eq!(t["axis"], "sender");
                assert_node_text_is_safe(t);
            }
            let a = &d["attachments"];
            assert!(a["withAttachments"].as_u64().unwrap() <= a["scanned"].as_u64().unwrap());
            assert!(a["scanned"].as_u64().unwrap() <= pn["count"].as_u64().unwrap());
        }
    }
}

fn run_generated(s: &Session, seed: u64, cases: usize, sources: &[u16]) {
    let mut r = Rng(seed);
    for _ in 0..cases {
        let q = gen_query(&mut r, s, sources);
        check_level_invariants(s, &q);
        if r.below(4) == 0 {
            check_metamorphic(s, &q, sources);
        }
        if r.below(3) == 0 {
            check_drill_and_detail(s, &q);
        }
    }
}

#[test]
fn generated_queries_hold_every_invariant_on_the_contract_data() {
    run_generated(contract(), 0xC0FFEE, 400, &[0, 1]);
}

#[test]
fn generated_queries_hold_every_invariant_on_a_demo_session() {
    let s = demo(20_000);
    run_generated(&s, 0xBADC0DE, 250, &[0]);
}

#[test]
fn search_is_a_row_filter_on_every_axis() {
    // totals(search) == sum of the matching groups' counts, case does not matter, empty == none.
    let s = contract();
    for axis in ["domain", "sender", "subdomain", "year"] {
        let g = [axis, "message"];
        let all = level(s, &with(base(&g), "limit", json!(500)));
        for n in nodes(&all).iter().take(12) {
            let label = n["label"].as_str().unwrap();
            let needle: String = label.chars().take(3).collect();
            if needle.is_empty() {
                continue;
            }
            let lower = level(
                s,
                &with(
                    with(base(&g), "limit", json!(500)),
                    "search",
                    json!(needle.to_lowercase()),
                ),
            );
            let upper = level(
                s,
                &with(
                    with(base(&g), "limit", json!(500)),
                    "search",
                    json!(needle.to_uppercase()),
                ),
            );
            assert_eq!(
                lower, upper,
                "{axis} {needle:?}: search is case-insensitive"
            );
            let hits: Vec<_> = nodes(&lower).iter().map(|x| x["key"].clone()).collect();
            assert!(
                hits.contains(&n["key"]),
                "{axis}: `{needle}` must find `{label}`"
            );
            if axis != "sender" {
                let covered = nodes(&lower)
                    .iter()
                    .map(|x| x["count"].as_u64().unwrap())
                    .sum::<u64>();
                assert_eq!(
                    covered,
                    totals(&lower).0,
                    "{axis} {needle:?}: totals follow the search"
                );
            }
        }
    }
}

/// Best-of-`runs` wall time of one `queryLevel` payload, after a warm-up call.
fn best_of(s: &Session, payload: &str, runs: usize) -> f64 {
    use std::time::Instant;
    let _ = dispatch(Some(s), "queryLevel", payload); // warm-up
    (0..runs)
        .map(|_| {
            let t = Instant::now();
            let out = dispatch(Some(s), "queryLevel", payload);
            let el = t.elapsed().as_secs_f64();
            std::hint::black_box(out);
            el
        })
        .fold(f64::MAX, f64::min)
}

fn search_payload(chars: usize, ch: &str) -> String {
    with(
        base(&["sender", "message"]),
        "search",
        json!(ch.repeat(chars)),
    )
    .to_string()
}

#[test]
fn a_search_over_256_chars_is_a_bad_request_and_exactly_256_is_served() {
    // Orchestrator decision S2-3: `Query.search` is capped at 256 Unicode scalar values.
    let s = contract();
    let reply = |payload: &str| -> Value {
        serde_json::from_str(&dispatch(Some(s), "queryLevel", payload)).unwrap()
    };
    for ch in ["q", "\u{e9}", "\u{1F600}", "\u{202e}"] {
        assert!(
            reply(&search_payload(256, ch)).get("ok").is_some(),
            "256 x {ch:?} must be served"
        );
        for n in [257usize, 4096, 64 * 1024, 1 << 20] {
            let v = reply(&search_payload(n, ch));
            assert_eq!(code(&v), "badRequest", "{n} x {ch:?}");
            assert!(
                v["error"]["message"].as_str().unwrap().contains("256"),
                "{v}"
            );
        }
    }
    // a combining sequence is several scalar values: 1 + 256 = 257
    let marks = format!("e{}", "\u{301}".repeat(256));
    let q = with(base(&["sender", "message"]), "search", json!(marks));
    assert_eq!(
        code(&reply(&q.to_string())),
        "badRequest",
        "257 scalar values"
    );
    // nodeDetail goes through the same check
    let q = with(
        base(&["domain", "message"]),
        "search",
        json!("x".repeat(257)),
    );
    let v: Value = serde_json::from_str(&dispatch(
        Some(s),
        "nodeDetail",
        &json!({"query": q, "node": {"axis": "domain", "key": 1}}).to_string(),
    ))
    .unwrap();
    assert_eq!(code(&v), "badRequest");
}

#[test]
fn an_over_cap_search_is_refused_cheaply_and_the_reachable_needle_is_linear() {
    // Timing policy (as in crates/headers/tests/linear_cases.rs): ratios between sizes, never an absolute
    // bound; warm-up, best of N, and an over-limit reading is re-measured (samples accumulate) before failing.
    let s = demo(20_000);
    let measure = |small: &str, large: &str, limit: f64| {
        let (mut bs, mut bl) = (f64::MAX, f64::MAX);
        for round in 0..6 {
            bs = bs.min(best_of(&s, small, 7));
            bl = bl.min(best_of(&s, large, 7));
            if bl <= bs * limit + 0.002 {
                return;
            }
            assert!(round < 5, "small {bs:.6}s, large {bl:.6}s, limit x{limit}");
        }
    };
    // The model must not run for a refused search: a refused 1 MiB query costs less than a served 256-char
    // one on the same model (only the JSON string is parsed).
    let served = search_payload(256, "q");
    let refused = search_payload(1 << 20, "q");
    let (mut r, mut v) = (f64::MAX, f64::MAX);
    for round in 0..6 {
        r = r.min(best_of(&s, &refused, 7));
        v = v.min(best_of(&s, &served, 7));
        if r <= v * 4.0 + 0.002 {
            break;
        }
        assert!(
            round < 5,
            "refused 1 MiB {r:.6}s vs served 256 chars {v:.6}s"
        );
    }
    // 257 vs 1 MiB refusals: the payload is 4096x larger, the cost may grow linearly with it (one string
    // parse) but never with the model: generous limit, ratio only.
    measure(&search_payload(257, "q"), &refused, 4096.0);
    // Reachable needles: 16 -> 256 chars (16x) costs at most about 16x x 3, ASCII and non-ASCII.
    for ch in ["q", "\u{e9}"] {
        measure(
            &search_payload(16, ch),
            &search_payload(256, ch),
            16.0 * 3.0,
        );
    }
}

// ---------------------------------------------------------------------------------------------------------
// 5. concurrency and determinism
// ---------------------------------------------------------------------------------------------------------

#[test]
fn sessions_are_deterministic_and_threads_agree() {
    let a = demo(5_000);
    let b = demo(5_000);
    let q = base(&["domain", "sender", "message"]).to_string();
    let norm = |s: &Session| normalize_response(&dispatch(Some(s), "queryLevel", &q));
    assert_eq!(norm(&a), norm(&b), "same seed, same data");
    let expect = norm(&a);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|i| {
                let a = &a;
                let q = &q;
                let expect = &expect;
                scope.spawn(move || {
                    for k in 0..30 {
                        let _ = (i, k);
                        let text = dispatch(Some(a), "queryLevel", q);
                        assert_eq!(&normalize_response(&text), expect);
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().expect("no thread panicked");
        }
    });
    // a different seed gives different data
    let cfg = json!({"source": "demo", "demoCount": 5000, "demoSeed": "8"}).to_string();
    let (_, other) = init(&cfg, Mode::Wasm);
    assert_ne!(norm(&other.unwrap()), expect);
}

// ---------------------------------------------------------------------------------------------------------
// 6. cross-layer digest (bridge native here, Tauri core in qa_shell.rs, wasm in app/src/test/qa)
// ---------------------------------------------------------------------------------------------------------

/// FNV-1a 64 over bytes.
fn fnv(bytes: &[u8], mut h: u64) -> u64 {
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Canonical text of a response, identical in Rust and in TypeScript: compact JSON, keys sorted, `elapsedUs`
/// and `loadMs` zero, `shareOfLevel` rounded to 9 decimals as an integer.
fn canonical(v: &Value) -> String {
    fn walk(v: &Value, key: Option<&str>, out: &mut String) {
        match v {
            Value::Object(map) => {
                out.push('{');
                let mut first = true;
                for (k, child) in map {
                    if !first {
                        out.push(',');
                    }
                    first = false;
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
            Value::Number(n) if key == Some("elapsedUs") || key == Some("loadMs") => {
                let _ = n;
                out.push('0');
            }
            Value::Number(n) if key == Some("shareOfLevel") => {
                let scaled = (n.as_f64().unwrap() * 1e9).round();
                out.push_str(&format!("{scaled:.0}"));
            }
            other => out.push_str(&serde_json::to_string(other).unwrap()),
        }
    }
    let mut s = String::new();
    walk(v, None, &mut s);
    s
}

/// Deterministic query list shared by the three layers (the TypeScript twin is `cross.headless.test.ts`).
pub fn cross_queries() -> Vec<(String, Value)> {
    let mut out = Vec::new();
    let mut r = Rng(0x5EED_5EED_1234_5678);
    let sources = [0u16, 1];
    let group_bys: Vec<Vec<&str>> = vec![
        vec!["domain", "sender", "message"],
        vec!["sender", "message"],
        vec!["subdomain", "year", "message"],
        vec!["year", "domain", "message"],
        vec!["label", "domain", "message"],
        vec!["domain", "label", "sender", "message"],
        vec!["message"],
    ];
    for i in 0..120 {
        let g = r.pick(&group_bys).clone();
        let mut q = base(&g);
        q["surface"] = json!(if r.below(2) == 0 { "size" } else { "count" });
        q["box"] = json!(r.pick(&BOXES));
        q["read"] = json!(r.pick(&READS));
        q["sort"] = json!(r.pick(&SORTS));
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

/// Digest of the 120 level responses plus a detail for the first node of each, on a contract session.
pub fn cross_digest(s: &Session) -> (u64, usize) {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut count = 0;
    for (name, q) in cross_queries() {
        let text = dispatch(Some(s), "queryLevel", &q.to_string());
        let v: Value = serde_json::from_str(&text).unwrap();
        h = fnv(name.as_bytes(), h);
        h = fnv(canonical(&v).as_bytes(), h);
        count += 1;
        if let Some(first) = v["ok"]["nodes"].as_array().and_then(|n| n.first()) {
            let depth = q["path"].as_array().unwrap().len();
            if depth + 1 < q["groupBy"].as_array().unwrap().len() {
                let req =
                    json!({"query": q, "node": {"axis": v["ok"]["axis"], "key": first["key"]}});
                let text = dispatch(Some(s), "nodeDetail", &req.to_string());
                let d: Value = serde_json::from_str(&text).unwrap();
                h = fnv(canonical(&d).as_bytes(), h);
                count += 1;
            }
        }
    }
    (h, count)
}

/// Pinned by the first native run; the Tauri core and the wasm engine must reproduce it bit for bit.
pub const CROSS_DIGEST: u64 = 0xfbbb_73b9_3168_a8d8;
pub const CROSS_COUNT: usize = 222;

#[test]
fn cross_layer_digest_of_generated_queries_on_the_contract_data() {
    let (digest, count) = cross_digest(contract());
    println!("CROSS_DIGEST = {digest:#018x} over {count} responses");
    assert_eq!((digest, count), (CROSS_DIGEST, CROSS_COUNT));
}

// ---------------------------------------------------------------------------------------------------------
// 7. verification of the bridge fixes (security S2-2 stored Unicode hosts, S2-4 long names)
// ---------------------------------------------------------------------------------------------------------

fn level_of_domain(domain: &str) -> Value {
    let s = party_model(&[PartyInput {
        addr: "u@x.example",
        name: "",
        host: domain,
        domain,
    }]);
    let l = level(&s, &base(&["domain", "message"]));
    nodes(&l)[0].clone()
}

#[test]
fn stored_unicode_hosts_are_shown_in_ascii_unless_they_are_clean_idn() {
    // a database written before hosts were canonical stores the Unicode form
    let lookalike = level_of_domain("\u{430}pple.com"); // Cyrillic a
    assert_eq!(lookalike["suspicious"], true);
    assert_eq!(lookalike["label"], "xn--pple-43d.com");
    assert_eq!(lookalike["displayLabel"], "xn--pple-43d.com");
    let clean = level_of_domain("b\u{fc}cher.de");
    assert_eq!(clean["suspicious"], false);
    assert_eq!(
        clean["label"], "xn--bcher-kva.de",
        "the label is the canonical ASCII form"
    );
    assert_eq!(clean["displayLabel"], "b\u{fc}cher.de");
    // whole-script Cyrillic look-alike, Greek omicron, fullwidth, mixed case
    for host in ["\u{430}\u{440}\u{440}\u{435}.com", "g\u{3bf}\u{3bf}gle.com"] {
        let n = level_of_domain(host);
        assert!(
            n["label"].as_str().unwrap().is_ascii(),
            "{host:?}: {}",
            n["label"]
        );
        assert!(
            !n["displayLabel"]
                .as_str()
                .unwrap()
                .chars()
                .any(is_invisible_or_control)
        );
        if !host.eq_ignore_ascii_case("apple.com") {
            assert_eq!(n["suspicious"], true, "{host:?}");
            assert_eq!(n["displayLabel"], n["label"]);
        }
    }
    // fullwidth and upper case fold to plain ASCII under UTS 46: the same host, not a look-alike
    let n = level_of_domain("\u{ff41}pple.com");
    assert_eq!(n["label"], "apple.com");
    assert_eq!(n["suspicious"], false);
    // a stored host that is not a valid IDN host fails closed: flagged, text sanitized
    for host in [
        "a\u{200b}b.com",
        "a\u{202e}b.com",
        "\u{200d}.com",
        "ex ample.com",
        "a..b",
    ] {
        let n = level_of_domain(host);
        // flagged, or plain ASCII, or visibly tampered (the invisible char became U+FFFD): never shown raw
        let label = n["label"].as_str().unwrap();
        assert!(
            n["suspicious"] == true || label.is_ascii() || label.contains('\u{fffd}'),
            "{host:?}: {n}"
        );
        assert!(
            !n["label"]
                .as_str()
                .unwrap()
                .chars()
                .any(is_invisible_or_control),
            "{host:?}"
        );
        assert!(
            n["suspicious"] == false || n["displayLabel"] == n["label"],
            "{host:?}"
        );
    }
    // the sender axis: `local@ascii`
    let s = party_model(&[PartyInput {
        addr: "support@\u{430}pple.com",
        name: "Apple",
        host: "\u{430}pple.com",
        domain: "\u{430}pple.com",
    }]);
    let l = level(&s, &base(&["sender", "message"]));
    let n = &nodes(&l)[0];
    assert_eq!(n["label"], "support@xn--pple-43d.com");
    assert_eq!(n["suspicious"], true);
    assert_eq!(n["hostKind"], "dns");
}

#[test]
fn a_huge_stored_host_or_name_costs_in_proportion_not_more() {
    // 1 MiB host: flagged without IDNA work; 1 MiB name: clipped before NFKC/IDNA tokens.
    let time_host = |bytes: usize| {
        let host = format!("{}.com", "a".repeat(bytes));
        let s = party_model(&[PartyInput {
            addr: "u@x.example",
            name: "",
            host: &host,
            domain: &host,
        }]);
        let p = base(&["domain", "message"]).to_string();
        let n = {
            let v: Value = serde_json::from_str(&dispatch(Some(&s), "queryLevel", &p)).unwrap();
            nodes(&v["ok"])[0].clone()
        };
        assert_eq!(
            n["suspicious"], true,
            "a host over 1,024 bytes is not a host"
        );
        assert!(n["label"].as_str().unwrap().chars().count() <= 256);
        best_of(&s, &p, 5)
    };
    let time_name = |chars: usize| {
        let name = "support@apple.com ".repeat(chars / 18 + 1);
        let s = party_model(&[PartyInput {
            addr: "p@evil.example",
            name: &name,
            host: "evil.example",
            domain: "evil.example",
        }]);
        let p = base(&["sender", "message"]).to_string();
        let v: Value = serde_json::from_str(&dispatch(Some(&s), "queryLevel", &p)).unwrap();
        let n = &nodes(&v["ok"])[0];
        assert_eq!(n["impersonates"], true);
        assert!(n["sublabel"].as_str().unwrap().chars().count() <= 256);
        best_of(&s, &p, 5)
    };
    // 64 KiB vs 1 MiB is 16x the input: a linear cost gives a ratio of about 16 (less here, both are clipped), a
    // quadratic one about 256. The bound of 64 sits between them. Each side is the best of several rounds, and the
    // small one has a floor, so that timer noise on a loaded machine cannot inflate the ratio.
    const MAX_RATIO: f64 = 64.0;
    const FLOOR_SECS: f64 = 0.0002;
    for (name, f) in [
        ("host", &time_host as &dyn Fn(usize) -> f64),
        ("name", &time_name),
    ] {
        let (mut small, mut large) = (f64::MAX, f64::MAX);
        for round in 0..6 {
            small = small.min(f(64 * 1024));
            large = large.min(f(1 << 20));
            if large <= small.max(FLOOR_SECS) * MAX_RATIO {
                break;
            }
            assert!(round < 5, "{name}: 64 KiB {small:.5}s, 1 MiB {large:.5}s");
        }
    }
}
