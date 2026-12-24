//! `query_level` on the hand-built 50-row fixture (known answers per axis,
//! path, search, Others, limit clamp, Message order, Label multi-membership,
//! errors) plus a proptest against a naive reference implementation.

mod common;

use common::*;
use proptest::prelude::*;
use whosmailing_model::*;

#[test]
fn domain_level_by_size_and_count() {
    let m = fixture();
    let r = m.query_level(&q(&[Axis::Domain, Axis::Sender])).unwrap();
    assert_eq!(r.axis, Axis::Domain);
    assert_eq!(r.depth, 0);
    assert_eq!(
        summary(&r),
        vec![
            row("github.com", 10, 30_000, 0),
            row("apple.com", 30, 25_000, 15),
            row("gmail.com", 5, 10_000, 0),
            row("", 2, 200, 2),
        ]
    );
    assert_eq!(
        r.totals,
        Totals {
            count: 47,
            bytes: 65_200,
            unread: 17
        }
    );
    assert_eq!(r.group_count, 4);
    assert!(r.others.is_none());
    assert!(!r.multi_membership);
    assert!(r.nodes.iter().all(|n| n.drillable));
    assert_eq!(r.nodes[1].color, domain_color("apple.com"));
    assert_eq!(r.nodes[3].color, UNKNOWN_COLOR);
    assert_eq!(r.nodes[1].first_day, Y2019);
    assert_eq!(r.nodes[1].last_day, Y2020 + 29);

    let r = m
        .query_level(&Query {
            surface: Surface::Count,
            ..q(&[Axis::Domain])
        })
        .unwrap();
    let labels: Vec<_> = r.nodes.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(labels, ["apple.com", "github.com", "gmail.com", ""]);
    assert!(r.nodes.iter().all(|n| !n.drillable));
}

#[test]
fn sender_and_subdomain_levels() {
    let m = fixture();
    let r = m.query_level(&q(&[Axis::Sender])).unwrap();
    assert_eq!(
        summary(&r),
        vec![
            row("bob@github.com", 10, 30_000, 0),
            row("alice@mail.apple.com", 20, 20_000, 5),
            row("carol@gmail.com", 5, 10_000, 0),
            row("news@apple.com", 10, 5_000, 10),
            row("", 2, 200, 2),
        ]
    );
    assert_eq!(r.nodes[1].sublabel.as_deref(), Some("Alice Apple"));
    assert_eq!(r.nodes[3].sublabel, None);
    assert_eq!(r.nodes[1].color, domain_color("apple.com"));

    let r = m.query_level(&q(&[Axis::Subdomain])).unwrap();
    assert_eq!(
        summary(&r),
        vec![
            row("github.com", 10, 30_000, 0),
            row("mail.apple.com", 20, 20_000, 5),
            row("gmail.com", 5, 10_000, 0),
            row("apple.com", 10, 5_000, 10),
            row("", 2, 200, 2),
        ]
    );
    assert_eq!(r.nodes[1].sublabel.as_deref(), Some("apple.com"));
    assert_eq!(r.nodes[1].color, domain_color("apple.com"));
}

#[test]
fn year_level() {
    let m = fixture();
    let r = m.query_level(&q(&[Axis::Year])).unwrap();
    assert_eq!(
        summary(&r),
        vec![
            row("2021", 15, 40_000, 0),
            row("2019", 22, 20_200, 7),
            row("2020", 10, 5_000, 10),
        ]
    );
    assert_eq!(r.nodes[0].key, 2021);
    assert_eq!(r.nodes[0].color, text_color("2021"));
}

#[test]
fn label_level_is_multi_membership() {
    let m = fixture();
    let r = m.query_level(&q(&[Axis::Label])).unwrap();
    assert!(r.multi_membership);
    assert_eq!(
        summary(&r),
        vec![
            row("Work", 10, 30_000, 0),
            row("Receipts", 14, 22_000, 5),
            row("", 17, 20_200, 2),
            row("Inbox", 10, 10_000, 5),
            row("Newsletters", 10, 5_000, 10),
        ]
    );
    let sum: u32 = r.nodes.iter().map(|n| n.count).sum();
    assert_eq!(sum, 61);
    assert_eq!(r.totals.count, 47);
    let none = r.nodes.iter().find(|n| n.key == 0).unwrap();
    assert_eq!(none.color, UNKNOWN_COLOR);
}

#[test]
fn box_and_read_filters() {
    let m = fixture();
    let sent = m
        .query_level(&Query {
            box_filter: BoxFilter::Sent,
            ..q(&[Axis::Domain])
        })
        .unwrap();
    assert_eq!(summary(&sent), vec![row("gmail.com", 5, 10_000, 0)]);
    let received = m
        .query_level(&Query {
            box_filter: BoxFilter::Received,
            ..q(&[Axis::Domain])
        })
        .unwrap();
    assert_eq!(received.totals.count, 42);
    let unread = m
        .query_level(&Query {
            read: ReadFilter::Unread,
            ..q(&[Axis::Domain])
        })
        .unwrap();
    assert_eq!(
        summary(&unread),
        vec![row("apple.com", 15, 10_000, 15), row("", 2, 200, 2)]
    );
    let read = m
        .query_level(&Query {
            read: ReadFilter::Read,
            ..q(&[Axis::Domain])
        })
        .unwrap();
    assert_eq!(read.totals.count, 30);
    assert_eq!(read.totals.unread, 0);
}

#[test]
fn sources_filter() {
    let m = fixture();
    let odd = m
        .query_level(&Query {
            sources: vec![1],
            ..q(&[Axis::Domain])
        })
        .unwrap();
    // Odd row ids among the 47 aggregated rows (excluded: 47, 48, 49).
    assert_eq!(odd.totals.count, 23);
    let none = m
        .query_level(&Query {
            sources: vec![7],
            ..q(&[Axis::Domain])
        })
        .unwrap();
    assert_eq!(none.totals.count, 0);
    assert!(none.nodes.is_empty());
    assert_eq!(none.group_count, 0);
}

#[test]
fn drill_path() {
    let m = fixture();
    let apple = key(&m, Axis::Domain, "apple.com");
    let r = m
        .query_level(&Query {
            path: vec![PathStep {
                axis: Axis::Domain,
                key: apple,
            }],
            ..q(&[Axis::Domain, Axis::Sender, Axis::Message])
        })
        .unwrap();
    assert_eq!(r.axis, Axis::Sender);
    assert_eq!(r.depth, 1);
    assert_eq!(
        summary(&r),
        vec![
            row("alice@mail.apple.com", 20, 20_000, 5),
            row("news@apple.com", 10, 5_000, 10),
        ]
    );
    assert!(r.nodes.iter().all(|n| n.drillable));

    let r = m
        .query_level(&Query {
            path: vec![PathStep {
                axis: Axis::Year,
                key: 2021,
            }],
            ..q(&[Axis::Year, Axis::Label])
        })
        .unwrap();
    assert_eq!(
        summary(&r),
        vec![
            row("Work", 10, 30_000, 0),
            row("Receipts", 4, 12_000, 0),
            row("", 5, 10_000, 0),
        ]
    );

    let receipts = key(&m, Axis::Label, "receipts");
    let r = m
        .query_level(&Query {
            path: vec![PathStep {
                axis: Axis::Label,
                key: receipts,
            }],
            ..q(&[Axis::Label, Axis::Domain])
        })
        .unwrap();
    assert_eq!(
        summary(&r),
        vec![
            row("github.com", 4, 12_000, 0),
            row("apple.com", 10, 10_000, 5)
        ]
    );
    let r = m
        .query_level(&Query {
            path: vec![PathStep {
                axis: Axis::Label,
                key: 0,
            }],
            ..q(&[Axis::Label, Axis::Year])
        })
        .unwrap();
    assert_eq!(r.totals.count, 17);
}

#[test]
fn message_leaf_order_others_and_limit() {
    let m = fixture();
    let apple = key(&m, Axis::Domain, "apple.com");
    let alice = key(&m, Axis::Sender, "alice@mail.apple.com");
    let base = Query {
        path: vec![
            PathStep {
                axis: Axis::Domain,
                key: apple,
            },
            PathStep {
                axis: Axis::Sender,
                key: alice,
            },
        ],
        limit: 5,
        ..q(&[Axis::Domain, Axis::Sender, Axis::Message])
    };
    let r = m.query_level(&base).unwrap();
    assert_eq!(r.axis, Axis::Message);
    let keys: Vec<u32> = r.nodes.iter().map(|n| n.key).collect();
    assert_eq!(keys, [19, 18, 17, 16, 15]); // same size → latest day first
    assert!(r.nodes.iter().all(|n| n.count == 1 && !n.drillable));
    assert_eq!(r.nodes[0].label, "alice@mail.apple.com");
    assert_eq!(
        r.nodes[0].sublabel.as_deref(),
        Some(dates::format_ymd(Y2019 + 19).as_str())
    );
    assert_eq!(r.group_count, 20);
    assert_eq!(
        r.others,
        Some(OthersBucket {
            groups: 15,
            count: 15,
            bytes: 15_000,
            unread: 5
        })
    );
    let asc = m
        .query_level(&Query {
            descending: false,
            ..base.clone()
        })
        .unwrap();
    let keys: Vec<u32> = asc.nodes.iter().map(|n| n.key).collect();
    assert_eq!(keys, [0, 1, 2, 3, 4]);

    // Whole fixture by message: biggest first, excluded rows never appear.
    let all = m
        .query_level(&Query {
            limit: 3,
            ..q(&[Axis::Message])
        })
        .unwrap();
    let keys: Vec<u32> = all.nodes.iter().map(|n| n.key).collect();
    assert_eq!(keys, [39, 38, 37]);
    let last = m
        .query_level(&Query {
            limit: 2,
            sort: SortKey::LastDate,
            ..q(&[Axis::Message])
        })
        .unwrap();
    let keys: Vec<u32> = last.nodes.iter().map(|n| n.key).collect();
    assert_eq!(keys, [44, 43]);
    let by_label = m
        .query_level(&Query {
            limit: 3,
            sort: SortKey::Label,
            descending: false,
            ..q(&[Axis::Message])
        })
        .unwrap();
    let keys: Vec<u32> = by_label.nodes.iter().map(|n| n.key).collect();
    assert_eq!(keys, [45, 46, 0]); // "" < "alice…", ties by row id
}

#[test]
fn limit_is_clamped_and_others_sum() {
    let m = fixture();
    let r = m
        .query_level(&Query {
            limit: 0,
            ..q(&[Axis::Domain])
        })
        .unwrap();
    assert_eq!(r.nodes.len(), 1);
    assert_eq!(r.nodes[0].label, "github.com");
    let o = r.others.unwrap();
    assert_eq!(o.groups, 3);
    assert_eq!(r.nodes[0].count + o.count, r.totals.count);
    assert_eq!(r.nodes[0].bytes + o.bytes, r.totals.bytes);
    assert_eq!(r.nodes[0].unread + o.unread, r.totals.unread);
    let r = m
        .query_level(&Query {
            limit: 100_000,
            ..q(&[Axis::Domain])
        })
        .unwrap();
    assert_eq!(r.nodes.len(), 4);
    assert!(r.nodes.len() <= MAX_LIMIT_USIZE);
}

const MAX_LIMIT_USIZE: usize = query::MAX_LIMIT as usize;

#[test]
fn sort_keys() {
    let m = fixture();
    let labels = |sort, descending| {
        m.query_level(&Query {
            sort,
            descending,
            ..q(&[Axis::Domain])
        })
        .unwrap()
        .nodes
        .into_iter()
        .map(|n| n.label)
        .collect::<Vec<_>>()
    };
    assert_eq!(
        labels(SortKey::Label, false),
        ["", "apple.com", "github.com", "gmail.com"]
    );
    assert_eq!(
        labels(SortKey::Label, true),
        ["gmail.com", "github.com", "apple.com", ""]
    );
    assert_eq!(
        labels(SortKey::Count, true),
        ["apple.com", "github.com", "gmail.com", ""]
    );
    assert_eq!(
        labels(SortKey::Bytes, false),
        ["", "gmail.com", "apple.com", "github.com"]
    );
    // Last dates: gmail (2021, day 44) > github (2021, day 39) > apple (2020) > "" (2019).
    assert_eq!(
        labels(SortKey::LastDate, true),
        ["gmail.com", "github.com", "apple.com", ""]
    );
    let years: Vec<u32> = m
        .query_level(&Query {
            sort: SortKey::Label,
            descending: false,
            ..q(&[Axis::Year])
        })
        .unwrap()
        .nodes
        .iter()
        .map(|n| n.key)
        .collect();
    assert_eq!(years, [2019, 2020, 2021]);
}

#[test]
fn search_is_a_row_filter() {
    let m = fixture();
    let s = |axis: Axis, needle: &str| {
        m.query_level(&Query {
            search: Some(needle.into()),
            ..q(&[axis])
        })
        .unwrap()
    };
    let r = s(Axis::Domain, "APP");
    assert_eq!(summary(&r), vec![row("apple.com", 30, 25_000, 15)]);
    assert_eq!(r.totals.count, 30);
    let r = s(Axis::Sender, "bob");
    assert_eq!(summary(&r), vec![row("bob@github.com", 10, 30_000, 0)]);
    let r = s(Axis::Sender, "alice apple"); // display name
    assert_eq!(r.nodes.len(), 1);
    assert_eq!(r.nodes[0].label, "alice@mail.apple.com");
    let r = s(Axis::Subdomain, "mail.apple");
    assert_eq!(summary(&r), vec![row("mail.apple.com", 20, 20_000, 5)]);
    let r = s(Axis::Year, "202");
    assert_eq!(r.totals.count, 25);
    assert_eq!(r.nodes.len(), 2);
    let r = s(Axis::Label, "rec");
    assert_eq!(summary(&r), vec![row("Receipts", 14, 22_000, 5)]);
    assert_eq!(r.totals.count, 14);
    let r = s(Axis::Message, "carol");
    assert_eq!(r.group_count, 5);
    let r = s(Axis::Domain, "zzz");
    assert!(r.nodes.is_empty());
    assert_eq!(r.totals, Totals::default());
    let r = s(Axis::Domain, "");
    assert_eq!(r.totals.count, 47);
}

#[test]
fn query_errors() {
    let m = fixture();
    let err = |q: Query| m.query_level(&q).unwrap_err();
    assert_eq!(err(q(&[])), QueryError::EmptyGroupBy);
    assert_eq!(
        err(q(&[Axis::Year, Axis::Year])),
        QueryError::DuplicateAxis(Axis::Year)
    );
    assert_eq!(
        err(q(&[Axis::Message, Axis::Domain])),
        QueryError::MessageNotLast
    );
    assert_eq!(
        err(Query {
            path: vec![PathStep {
                axis: Axis::Domain,
                key: 1
            }],
            ..q(&[Axis::Domain])
        }),
        QueryError::PathTooDeep
    );
    assert_eq!(
        err(Query {
            path: vec![PathStep {
                axis: Axis::Sender,
                key: 1
            }],
            ..q(&[Axis::Domain, Axis::Sender])
        }),
        QueryError::PathAxisMismatch {
            depth: 0,
            expected: Axis::Domain,
            got: Axis::Sender
        }
    );
    assert_eq!(
        err(Query {
            path: vec![PathStep {
                axis: Axis::Domain,
                key: 999
            }],
            ..q(&[Axis::Domain, Axis::Sender])
        }),
        QueryError::UnknownKey {
            axis: Axis::Domain,
            key: 999
        }
    );
    assert_eq!(
        err(Query {
            path: vec![PathStep {
                axis: Axis::Year,
                key: 1969
            }],
            ..q(&[Axis::Year, Axis::Sender])
        }),
        QueryError::UnknownKey {
            axis: Axis::Year,
            key: 1969
        }
    );
}

#[test]
fn resolve_key_and_stats() {
    let m = fixture();
    assert_eq!(m.resolve_key(Axis::Year, "2019"), Some(2019));
    assert_eq!(m.resolve_key(Axis::Year, "1800"), None);
    assert_eq!(
        m.resolve_key(Axis::Domain, "APPLE.COM"),
        m.dict().domains().lookup("apple.com")
    );
    assert_eq!(m.resolve_key(Axis::Domain, ""), Some(0));
    assert_eq!(
        m.resolve_key(Axis::Label, "work"),
        m.dict().labels().lookup("Work")
    );
    assert_eq!(m.resolve_key(Axis::Message, "12"), Some(12));
    assert_eq!(m.resolve_key(Axis::Message, "50"), None);
    assert_eq!(m.resolve_key(Axis::Sender, "nobody@x.com"), None);
    let s = m.stats();
    assert_eq!(s.rows, 50);
    assert_eq!(s.live_rows, 50);
    assert_eq!(s.sources, 2);
    assert_eq!(s.addresses, 5);
    assert_eq!(s.domains, 4);
    assert_eq!(s.hosts, 5);
    assert_eq!(s.labels, 5);
    assert_eq!(s.generation, 0);
    // Live rows, excluded ones included: A 5 + B 10 + E 2 + F 2 + G 1.
    assert_eq!(s.unread, 20);
}

#[cfg(feature = "serde")]
#[test]
fn serde_shapes() {
    let m = fixture();
    let q = Query {
        box_filter: BoxFilter::Received,
        sort: SortKey::LastDate,
        ..q(&[Axis::Domain, Axis::Message])
    };
    let v = serde_json::to_value(&q).unwrap();
    assert_eq!(v["box"], "received");
    assert_eq!(v["groupBy"], serde_json::json!(["domain", "message"]));
    assert_eq!(v["sort"], "lastdate");
    let back: Query = serde_json::from_value(v).unwrap();
    assert_eq!(back, q);
    // Missing fields take defaults.
    let partial: Query = serde_json::from_str(r#"{"groupBy":["year"],"limit":3}"#).unwrap();
    assert_eq!(partial.group_by, vec![Axis::Year]);
    assert_eq!(partial.limit, 3);
    assert_eq!(partial.surface, Surface::Size);

    let r = m.query_level(&q).unwrap();
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["nodes"][0]["color"], domain_color("github.com").to_hex());
    assert!(v["nodes"][0].get("firstDay").is_some());
    assert!(v.get("multiMembership").is_some());
    let back: LevelResult = serde_json::from_value(v).unwrap();
    assert_eq!(back, r);

    let e = serde_json::to_value(QueryError::UnknownKey {
        axis: Axis::Domain,
        key: 9,
    })
    .unwrap();
    assert_eq!(e["code"], "unknownKey");
    assert_eq!(e["message"], "unknown key 9 on axis `domain`");
}

// ---------------------------------------------------------------------------
// Property test: random small models and queries vs a naive reference.
// ---------------------------------------------------------------------------

const PARTIES: [Option<PartyInput<'static>>; 6] = [
    None,
    Some(ALICE),
    Some(NEWS),
    Some(BOB),
    Some(CAROL),
    Some(PartyInput {
        addr: "dave@news.gmail.com",
        name: "Dave Gmail",
        host: "news.gmail.com",
        domain: "gmail.com",
    }),
];
const LABEL_NAMES: [&str; 4] = ["Inbox", "Work", "Receipts", "Travel"];
const NEEDLES: [&str; 6] = ["", "a", "gmail", "202", "WOR", "news"];

#[derive(Clone, Debug)]
struct RowSpec {
    party: usize,
    flags: u16,
    labels: u8,
    day_off: u32,
    size: u32,
    src: u16,
}

fn row_spec() -> impl Strategy<Value = RowSpec> {
    (
        0..6usize,
        any::<u16>(),
        0..16u8,
        0..3000u32,
        0..100_000u32,
        0..3u16,
    )
        .prop_map(|(party, f, labels, day_off, size, src)| RowSpec {
            party,
            flags: f & (Flags::SEEN | Flags::SENT | Flags::SPAM | Flags::TRASH | Flags::TOMBSTONE),
            labels,
            day_off,
            size,
            src,
        })
}

fn build(rows: &[RowSpec]) -> Model {
    let label_lists: Vec<Vec<&str>> = (0..16u8)
        .map(|mask| {
            (0..4)
                .filter(|b| mask & (1 << b) != 0)
                .map(|b| LABEL_NAMES[b])
                .collect()
        })
        .collect();
    let msgs: Vec<MessageInput<'_>> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| MessageInput {
            src: r.src,
            uid: i as u32 + 1,
            gm_msgid: 0,
            size: r.size,
            day: Y2019 - 1500 + r.day_off,
            flags: Flags(r.flags),
            labels: &label_lists[r.labels as usize],
            party: PARTIES[r.party],
        })
        .collect();
    let mut m = Model::new();
    m.append(&msgs);
    for (i, r) in rows.iter().enumerate() {
        if r.flags & Flags::TOMBSTONE != 0 {
            m.tombstone(i as u32).unwrap();
        }
    }
    m
}

/// Group keys of row `i` on `axis` (Label: members or [0]).
fn row_keys(m: &Model, axis: Axis, i: usize) -> Vec<u32> {
    let c = m.columns();
    match axis {
        Axis::Domain => vec![c.domain()[i]],
        Axis::Sender => vec![c.sender()[i]],
        Axis::Subdomain => vec![c.host()[i]],
        Axis::Year => vec![u32::from(dates::year_of_day(c.day()[i]))],
        Axis::Message => vec![i as u32],
        Axis::Label => {
            let members = m.dict().label_sets().get(c.labels()[i]);
            if members.is_empty() {
                vec![0]
            } else {
                members.to_vec()
            }
        }
    }
}

/// Searchable texts of a key on `axis`.
fn key_texts(m: &Model, axis: Axis, key: u32) -> Vec<String> {
    let d = m.dict();
    match axis {
        Axis::Domain => vec![d.domains().get(key).to_owned()],
        Axis::Subdomain => vec![d.hosts().get(key).to_owned()],
        Axis::Label => vec![d.labels().get(key).to_owned()],
        Axis::Year => vec![key.to_string()],
        Axis::Sender | Axis::Message => {
            let a = if axis == Axis::Message {
                m.columns().sender()[key as usize]
            } else {
                key
            };
            vec![
                d.addresses().get(a).to_owned(),
                d.names().get(d.addr_name(a)).to_owned(),
            ]
        }
    }
}

type Agg = std::collections::BTreeMap<u32, (u32, u64, u32, u32, u32)>;

/// Naive reference: returns (groups, totals, matching rows).
fn reference(m: &Model, q: &Query) -> (Agg, Totals, Vec<u32>) {
    let c = m.columns();
    let axis = q.group_by[q.path.len()];
    let needle = q.search.as_deref().unwrap_or("").to_lowercase();
    let mut groups = Agg::new();
    let mut tot = Totals::default();
    let mut rows = Vec::new();
    for i in 0..c.len() as usize {
        let f = Flags(c.flags()[i]);
        if f.is_excluded() {
            continue;
        }
        let ok_box = match q.box_filter {
            BoxFilter::All => true,
            BoxFilter::Received => !f.is_sent(),
            BoxFilter::Sent => f.is_sent(),
        };
        let ok_read = match q.read {
            ReadFilter::All => true,
            ReadFilter::Unread => f.is_unread(),
            ReadFilter::Read => !f.is_unread(),
        };
        let ok_src = q.sources.is_empty() || q.sources.contains(&c.src()[i]);
        let ok_path = q
            .path
            .iter()
            .all(|s| row_keys(m, s.axis, i).contains(&s.key));
        if !(ok_box && ok_read && ok_src && ok_path) {
            continue;
        }
        let keys: Vec<u32> = row_keys(m, axis, i)
            .into_iter()
            .filter(|&k| {
                needle.is_empty()
                    || key_texts(m, axis, k)
                        .iter()
                        .any(|t| t.to_lowercase().contains(&needle))
            })
            .collect();
        if keys.is_empty() {
            continue;
        }
        let (size, day) = (c.size()[i], c.day()[i]);
        let unread = u32::from(f.is_unread());
        tot.count += 1;
        tot.bytes += u64::from(size);
        tot.unread += unread;
        rows.push(i as u32);
        for k in keys {
            let e = groups.entry(k).or_insert((0, 0, 0, u32::MAX, 0));
            e.0 += 1;
            e.1 += u64::from(size);
            e.2 += unread;
            e.3 = e.3.min(day);
            e.4 = e.4.max(day);
        }
    }
    (groups, tot, rows)
}

fn query_strategy() -> impl Strategy<Value = (Vec<Axis>, usize, u8, u8, u8, u8, usize, bool, u8)> {
    let axes = proptest::sample::subsequence(
        vec![
            Axis::Domain,
            Axis::Sender,
            Axis::Year,
            Axis::Label,
            Axis::Subdomain,
        ],
        1..=3,
    )
    .prop_shuffle();
    (
        axes,
        0..3usize,        // depth
        0..2u8,           // surface
        0..3u8,           // box
        0..3u8,           // read
        0..8u8,           // sources mask
        0..NEEDLES.len(), // needle
        any::<bool>(),    // append Message
        0..5u8,           // sort
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn matches_naive_reference(
        rows in proptest::collection::vec(row_spec(), 0..120),
        (mut group_by, depth, surface, bx, rd, srcmask, needle, with_msg, sort) in query_strategy(),
        limit in 1u32..6,
        pick in any::<u64>(),
    ) {
        let m = build(&rows);
        if with_msg {
            group_by.push(Axis::Message);
        }
        let depth = depth.min(group_by.len() - 1);
        // Path keys taken from live rows when possible (else key 0 / year 2019).
        let mut path = Vec::new();
        for (d, &axis) in group_by.iter().take(depth).enumerate() {
            let live: Vec<usize> = (0..m.len() as usize)
                .filter(|&i| !Flags(m.columns().flags()[i]).is_excluded())
                .collect();
            let key = if live.is_empty() {
                if axis == Axis::Year { 2019 } else { 0 }
            } else {
                let i = live[(pick as usize).wrapping_add(d * 7) % live.len()];
                let ks = row_keys(&m, axis, i);
                ks[(pick as usize >> 8) % ks.len()]
            };
            path.push(PathStep { axis, key });
        }
        let q = Query {
            surface: if surface == 0 { Surface::Size } else { Surface::Count },
            box_filter: [BoxFilter::All, BoxFilter::Received, BoxFilter::Sent][bx as usize],
            read: [ReadFilter::All, ReadFilter::Unread, ReadFilter::Read][rd as usize],
            sources: (0..3u16).filter(|s| srcmask & (1 << s) != 0).collect(),
            group_by,
            path,
            search: Some(NEEDLES[needle].to_owned()),
            limit: 500,
            sort: [SortKey::Surface, SortKey::Count, SortKey::Bytes, SortKey::LastDate, SortKey::Label][sort as usize],
            descending: pick % 2 == 0,
            generation: Some(m.generation()),
        };
        let r = m.query_level(&q).unwrap();
        let (groups, tot, rows_ref) = reference(&m, &q);
        prop_assert_eq!(r.totals, tot);
        prop_assert_eq!(r.group_count as usize, groups.len());
        prop_assert!(r.others.is_none());
        let got: Agg = r
            .nodes
            .iter()
            .map(|n| (n.key, (n.count, n.bytes, n.unread, n.first_day, n.last_day)))
            .collect();
        prop_assert_eq!(&got, &groups);
        prop_assert_eq!(m.select_rows(&q, None).unwrap(), rows_ref);

        // Small limit: nodes are a prefix of the full order and Σ + others == totals.
        let small = m.query_level(&Query { limit, ..q.clone() }).unwrap();
        prop_assert_eq!(&small.nodes[..], &r.nodes[..small.nodes.len()]);
        if r.axis != Axis::Label {
            let o = small.others.unwrap_or_default();
            let c: u32 = small.nodes.iter().map(|n| n.count).sum::<u32>() + o.count;
            let b: u64 = small.nodes.iter().map(|n| n.bytes).sum::<u64>() + o.bytes;
            let u: u32 = small.nodes.iter().map(|n| n.unread).sum::<u32>() + o.unread;
            prop_assert_eq!((c, b, u), (r.totals.count, r.totals.bytes, r.totals.unread));
            prop_assert_eq!(small.nodes.len() as u32 + o.groups, r.group_count);
        }
    }
}
