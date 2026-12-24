//! QA-2 adversarial tests of the query API (spec 01 §1–2, §11).
//!
//! Written against the spec, not the implementation: empty models, unknown and
//! stale keys, limit boundaries, Others arithmetic, surfaces, every Box×Read
//! combination, the sent-mail party rule, tombstones and `compact`, Label
//! multi-membership, hostile search needles, extreme sizes and dates, and
//! parallel vs sequential execution.

use whosmailing_model::dates::{MAX_DAY, day_from_unix_secs, first_day_of_year, format_ymd};
use whosmailing_model::*;

// ---------------------------------------------------------------- helpers ---

fn q(group_by: &[Axis]) -> Query {
    Query {
        group_by: group_by.to_vec(),
        ..Query::default()
    }
}

fn step(axis: Axis, key: u32) -> PathStep {
    PathStep { axis, key }
}

/// Only the `parallel` determinism test uses it.
#[cfg(feature = "parallel")]
fn strip(mut r: LevelResult) -> LevelResult {
    r.elapsed_us = 0;
    r
}

fn y(year: i64) -> u32 {
    first_day_of_year(year) as u32
}

/// Owned party strings so generated parties can be borrowed by `MessageInput`.
struct OwnedParty {
    addr: String,
    name: String,
    host: String,
    domain: String,
}

impl OwnedParty {
    fn new(addr: &str, name: &str, host: &str, domain: &str) -> Self {
        Self {
            addr: addr.into(),
            name: name.into(),
            host: host.into(),
            domain: domain.into(),
        }
    }
    fn input(&self) -> PartyInput<'_> {
        PartyInput {
            addr: &self.addr,
            name: &self.name,
            host: &self.host,
            domain: &self.domain,
        }
    }
}

/// One row description for [`build`].
#[derive(Clone)]
struct R {
    party: Option<usize>,
    size: u32,
    day: u32,
    flags: u16,
    labels: Vec<String>,
    src: u16,
}

fn r(party: Option<usize>, size: u32, day: u32, flags: u16) -> R {
    R {
        party,
        size,
        day,
        flags,
        labels: Vec::new(),
        src: 0,
    }
}

fn build(parties: &[OwnedParty], rows: &[R]) -> Model {
    let label_refs: Vec<Vec<&str>> = rows
        .iter()
        .map(|r| r.labels.iter().map(String::as_str).collect())
        .collect();
    let inputs: Vec<MessageInput<'_>> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| MessageInput {
            src: row.src,
            uid: i as u32 + 1,
            gm_msgid: i as u64,
            size: row.size,
            day: row.day,
            flags: Flags(row.flags),
            labels: &label_refs[i],
            party: row.party.map(|p| parties[p].input()),
        })
        .collect();
    let mut m = Model::new();
    let range = m.append(&inputs);
    assert_eq!(range, 0..rows.len() as u32);
    m
}

/// Σ nodes + Others == totals (count, bytes, unread) and group bookkeeping.
fn assert_others_math(r: &LevelResult, ctx: &str) {
    let (mut c, mut b, mut u) = (0u64, 0u64, 0u64);
    for n in &r.nodes {
        c += u64::from(n.count);
        b += n.bytes;
        u += u64::from(n.unread);
    }
    let o = r.others.unwrap_or_default();
    assert_eq!(
        c + u64::from(o.count),
        u64::from(r.totals.count),
        "{ctx}: count"
    );
    assert_eq!(b + o.bytes, r.totals.bytes, "{ctx}: bytes");
    assert_eq!(
        u + u64::from(o.unread),
        u64::from(r.totals.unread),
        "{ctx}: unread"
    );
    assert_eq!(
        r.nodes.len() as u32 + o.groups,
        r.group_count,
        "{ctx}: group_count = nodes + others.groups"
    );
    if r.others.is_some() {
        assert!(o.groups > 0, "{ctx}: an Others bucket must not be empty");
    }
}

fn demo(count: u32) -> Model {
    generate(&DemoConfig {
        count,
        seed: 0xDEAD_BEEF,
        ..DemoConfig::default()
    })
}

/// Valid `group_by` for a level on `axis` (Message must be last).
fn level_on(axis: Axis) -> Vec<Axis> {
    if axis == Axis::Message {
        vec![Axis::Message]
    } else {
        vec![axis, Axis::Message]
    }
}

// ------------------------------------------------------------ empty model ---

#[test]
fn empty_model_answers_every_query_without_panic() {
    let m = Model::new();
    assert!(m.is_empty());
    for axis in Axis::ALL {
        for surface in [Surface::Size, Surface::Count] {
            let r = m
                .query_level(&Query {
                    surface,
                    ..q(&level_on(axis))
                })
                .unwrap_or_else(|e| panic!("{axis}: {e}"));
            assert!(r.nodes.is_empty(), "{axis}");
            assert_eq!(r.others, None, "{axis}");
            assert_eq!(r.totals, Totals::default(), "{axis}");
            assert_eq!(r.group_count, 0, "{axis}");
            assert_eq!(r.multi_membership, axis == Axis::Label);
        }
        let rows = m.select_rows(&q(&level_on(axis)), None).unwrap();
        assert!(rows.is_empty());
    }
    // Key 0 ("unknown") exists in every pool even when empty.
    for axis in [Axis::Domain, Axis::Sender, Axis::Subdomain, Axis::Label] {
        assert_eq!(m.resolve_key(axis, ""), Some(0), "{axis}");
        let d = m.node_detail(&q(&[axis]), step(axis, 0)).unwrap();
        assert_eq!(d.node.count, 0);
        assert_eq!(d.share_of_level, 0.0);
        assert!(d.per_year.is_empty());
        assert_eq!((d.first_year, d.last_year), (0, 0));
        assert!(d.top_senders.is_empty());
        assert_eq!(d.attachments, AttachmentSplit::default());
    }
    // A valid year on an empty model is an empty node, not an error.
    let d = m
        .node_detail(&q(&[Axis::Year]), step(Axis::Year, 2019))
        .unwrap();
    assert_eq!(d.node.count, 0);
    assert_eq!(d.node.label, "2019");
    // Message keys never exist on an empty model.
    assert_eq!(m.resolve_key(Axis::Message, "0"), None);
    let leaf = Query {
        generation: Some(0),
        ..q(&[Axis::Message])
    };
    assert_eq!(
        m.node_detail(&leaf, step(Axis::Message, 0)),
        Err(QueryError::UnknownKey {
            axis: Axis::Message,
            key: 0
        })
    );
    let s = m.stats();
    assert_eq!(
        s,
        ModelStats {
            addresses: 1,
            domains: 1,
            hosts: 1,
            labels: 1,
            label_sets: 1,
            ..ModelStats::default()
        }
    );
    // compact on an empty model: no rows, generation bumps.
    let mut m = m;
    assert!(m.compact().is_empty());
    assert_eq!(m.generation(), 1);
    assert_eq!(m.query_level(&Query::default()).unwrap().generation, 1);
}

// ------------------------------------------------- unknown / stale keys ---

fn small() -> Model {
    let parties = [
        OwnedParty::new("a@x.com", "A", "mail.x.com", "x.com"),
        OwnedParty::new("b@y.org", "", "y.org", "y.org"),
    ];
    let mut rows = vec![
        r(Some(0), 100, y(2019), Flags::SEEN),
        r(Some(1), 200, y(2020), 0),
        r(None, 300, y(2021), 0),
    ];
    rows[0].labels = vec!["Work".into()];
    build(&parties, &rows)
}

#[test]
fn drill_path_with_unknown_keys_is_an_error_per_axis() {
    let m = small();
    let s = m.stats();
    let unknown = [
        (Axis::Domain, s.domains),
        (Axis::Domain, u32::MAX),
        (Axis::Sender, s.addresses),
        (Axis::Sender, u32::MAX),
        (Axis::Subdomain, s.hosts),
        (Axis::Label, s.labels),
        (Axis::Label, u32::MAX),
        (Axis::Year, 0),
        (Axis::Year, 1969),
        (Axis::Year, 2150),
        (Axis::Year, u32::MAX),
    ];
    for (axis, key) in unknown {
        let query = Query {
            path: vec![step(axis, key)],
            ..q(&[axis, Axis::Message])
        };
        assert_eq!(
            m.query_level(&query),
            Err(QueryError::UnknownKey { axis, key }),
            "query_level {axis}={key}"
        );
        assert_eq!(
            m.select_rows(&query, None),
            Err(QueryError::UnknownKey { axis, key }),
            "select_rows {axis}={key}"
        );
        assert_eq!(
            m.node_detail(&q(&[axis]), step(axis, key)),
            Err(QueryError::UnknownKey { axis, key }),
            "node_detail {axis}={key}"
        );
    }
    // Boundary years are valid (clamped day range 1970..=2149).
    for year in [1970, 2149] {
        let query = Query {
            path: vec![step(Axis::Year, year)],
            ..q(&[Axis::Year, Axis::Domain])
        };
        assert!(m.query_level(&query).is_ok(), "year {year}");
    }
    // An unknown key deeper in the path is still detected after a valid one.
    let x = m.resolve_key(Axis::Domain, "x.com").unwrap();
    let query = Query {
        path: vec![step(Axis::Domain, x), step(Axis::Sender, 999)],
        ..q(&[Axis::Domain, Axis::Sender, Axis::Message])
    };
    assert_eq!(
        m.query_level(&query),
        Err(QueryError::UnknownKey {
            axis: Axis::Sender,
            key: 999
        })
    );
    // A valid key whose rows do not match the rest of the path is an empty level.
    let b = m.resolve_key(Axis::Sender, "b@y.org").unwrap();
    let query = Query {
        path: vec![step(Axis::Domain, x), step(Axis::Sender, b)],
        ..q(&[Axis::Domain, Axis::Sender, Axis::Message])
    };
    let res = m.query_level(&query).unwrap();
    assert_eq!(res.totals, Totals::default());
    assert!(res.nodes.is_empty());
}

#[test]
fn message_keys_need_the_current_generation() {
    let mut m = small();
    let leaf = q(&[Axis::Domain, Axis::Message]);
    let x = m.resolve_key(Axis::Domain, "x.com").unwrap();
    let in_x = Query {
        path: vec![step(Axis::Domain, x)],
        ..leaf.clone()
    };
    // No generation → MissingGeneration, for detail and select_rows alike.
    assert_eq!(
        m.node_detail(&in_x, step(Axis::Message, 0)),
        Err(QueryError::MissingGeneration)
    );
    assert_eq!(
        m.select_rows(&in_x, Some(step(Axis::Message, 0))),
        Err(QueryError::MissingGeneration)
    );
    let g0 = Query {
        generation: Some(0),
        ..in_x.clone()
    };
    assert_eq!(
        m.select_rows(&g0, Some(step(Axis::Message, 0))).unwrap(),
        vec![0]
    );
    // Out-of-range row id.
    for key in [3, u32::MAX] {
        assert_eq!(
            m.node_detail(&g0, step(Axis::Message, key)),
            Err(QueryError::UnknownKey {
                axis: Axis::Message,
                key
            })
        );
    }
    // A future generation is stale too.
    let g9 = Query {
        generation: Some(9),
        ..in_x.clone()
    };
    assert_eq!(
        m.node_detail(&g9, step(Axis::Message, 0)),
        Err(QueryError::StaleGeneration {
            expected: 9,
            current: 0
        })
    );
    // compact without any tombstone still bumps the generation and stales keys.
    let map = m.compact();
    assert_eq!(map, vec![0, 1, 2]);
    assert_eq!(m.generation(), 1);
    assert_eq!(
        m.select_rows(&g0, Some(step(Axis::Message, 0))),
        Err(QueryError::StaleGeneration {
            expected: 0,
            current: 1
        })
    );
    // A row in another node is a valid key but an empty node (the path filters it).
    let g1 = Query {
        generation: Some(1),
        ..in_x
    };
    let d = m.node_detail(&g1, step(Axis::Message, 1)).unwrap();
    assert_eq!(d.node.count, 0, "row 1 is not in x.com");
    let d = m.node_detail(&g1, step(Axis::Message, 0)).unwrap();
    assert_eq!((d.node.count, d.node.bytes), (1, 100));
    assert_eq!(d.share_of_level, 1.0);
}

#[test]
fn node_detail_rejects_nodes_not_on_the_current_axis() {
    let m = small();
    // Node axis must be group_by[path.len()].
    assert_eq!(
        m.node_detail(&q(&[Axis::Domain, Axis::Sender]), step(Axis::Sender, 1)),
        Err(QueryError::PathAxisMismatch {
            depth: 0,
            expected: Axis::Domain,
            got: Axis::Sender
        })
    );
    // A node on the last level is allowed; deeper is not possible.
    let x = m.resolve_key(Axis::Domain, "x.com").unwrap();
    let last = Query {
        path: vec![step(Axis::Domain, x)],
        ..q(&[Axis::Domain, Axis::Sender])
    };
    let a = m.resolve_key(Axis::Sender, "a@x.com").unwrap();
    let d = m.node_detail(&last, step(Axis::Sender, a)).unwrap();
    assert!(!d.node.drillable, "last axis is not drillable");
    assert_eq!(d.node.count, 1);
}

// ------------------------------------------------------- limit boundaries ---

/// 600 distinct domains, one message each, distinct sizes (1..=600 bytes).
fn six_hundred() -> Model {
    let parties: Vec<OwnedParty> = (0..600)
        .map(|i| {
            let d = format!("d{i:03}.com");
            OwnedParty::new(&format!("u@{d}"), "", &d, &d)
        })
        .collect();
    let rows: Vec<R> = (0..600)
        .map(|i| {
            r(
                Some(i),
                i as u32 + 1,
                y(2020),
                if i % 3 == 0 { 0 } else { Flags::SEEN },
            )
        })
        .collect();
    build(&parties, &rows)
}

#[test]
fn limit_0_1_500_501_on_group_and_leaf_levels() {
    let m = six_hundred();
    for axis in [Axis::Domain, Axis::Sender, Axis::Subdomain, Axis::Message] {
        for (limit, expect) in [(0u32, 1usize), (1, 1), (499, 499), (500, 500), (501, 500)] {
            let res = m
                .query_level(&Query {
                    limit,
                    ..q(&level_on(axis))
                })
                .unwrap();
            let ctx = format!("{axis} limit {limit}");
            assert_eq!(res.nodes.len(), expect, "{ctx}");
            assert_eq!(res.group_count, 600, "{ctx}");
            let o = res.others.expect("others present");
            assert_eq!(o.groups as usize, 600 - expect, "{ctx}");
            assert_others_math(&res, &ctx);
            // Top-N by size, descending: the largest is 600 bytes.
            assert_eq!(res.nodes[0].bytes, 600, "{ctx}");
            assert_eq!(res.nodes.last().unwrap().bytes, 600 - expect as u64 + 1);
            for w in res.nodes.windows(2) {
                assert!(w[0].bytes > w[1].bytes, "{ctx}: order");
            }
        }
    }
    // Exactly 500 groups with limit 500 → no Others bucket at all.
    let mut m = m;
    for row in 500..600 {
        m.tombstone(row).unwrap();
    }
    let res = m
        .query_level(&Query {
            limit: 500,
            ..q(&[Axis::Domain])
        })
        .unwrap();
    assert_eq!(res.nodes.len(), 500);
    assert_eq!(res.others, None);
    assert_others_math(&res, "500 groups");
}

#[test]
fn ascending_limit_selects_the_smallest() {
    let m = six_hundred();
    for axis in [Axis::Domain, Axis::Message] {
        let res = m
            .query_level(&Query {
                limit: 3,
                descending: false,
                ..q(&level_on(axis))
            })
            .unwrap();
        let sizes: Vec<u64> = res.nodes.iter().map(|n| n.bytes).collect();
        assert_eq!(sizes, vec![1, 2, 3], "{axis}");
        assert_others_math(&res, "asc");
    }
}

// ---------------------------------------------------------- Others bucket ---

#[test]
fn others_math_holds_for_every_non_label_axis_on_demo() {
    let m = demo(30_000);
    let mut checked = 0;
    for axis in [
        Axis::Domain,
        Axis::Sender,
        Axis::Subdomain,
        Axis::Year,
        Axis::Message,
    ] {
        for surface in [Surface::Size, Surface::Count] {
            for sort in [
                SortKey::Surface,
                SortKey::Count,
                SortKey::Bytes,
                SortKey::LastDate,
                SortKey::Label,
            ] {
                for limit in [1, 7, 50, 500] {
                    for (b, rd) in [
                        (BoxFilter::All, ReadFilter::All),
                        (BoxFilter::Received, ReadFilter::Unread),
                        (BoxFilter::Sent, ReadFilter::Read),
                    ] {
                        let query = Query {
                            surface,
                            sort,
                            limit,
                            box_filter: b,
                            read: rd,
                            ..q(&level_on(axis))
                        };
                        let res = m.query_level(&query).unwrap();
                        assert_others_math(&res, &format!("{query:?}"));
                        assert!(!res.multi_membership);
                        assert_eq!(
                            m.select_rows(&query, None).unwrap().len() as u32,
                            res.totals.count
                        );
                        checked += 1;
                    }
                }
            }
        }
    }
    assert_eq!(checked, 5 * 2 * 5 * 4 * 3);
    // Label: Σ nodes + others ≥ distinct totals, and the flag says so.
    let res = m
        .query_level(&Query {
            limit: 3,
            ..q(&[Axis::Label])
        })
        .unwrap();
    assert!(res.multi_membership);
    let sum: u64 = res.nodes.iter().map(|n| u64::from(n.count)).sum::<u64>()
        + u64::from(res.others.unwrap_or_default().count);
    assert!(
        sum > u64::from(res.totals.count),
        "demo has multi-label rows"
    );
}

// ------------------------------------------------------ Size vs Count ---

#[test]
fn size_and_count_surfaces_rank_and_share_differently() {
    let parties = [
        OwnedParty::new("big@big.com", "", "big.com", "big.com"),
        OwnedParty::new("s@small.com", "", "small.com", "small.com"),
    ];
    let mut rows = vec![r(Some(0), 1_000_000, y(2020), Flags::SEEN)];
    rows.extend((0..10).map(|_| r(Some(1), 100, y(2021), 0)));
    let m = build(&parties, &rows);
    let big = m.resolve_key(Axis::Domain, "big.com").unwrap();
    let small = m.resolve_key(Axis::Domain, "small.com").unwrap();

    let size = m.query_level(&q(&[Axis::Domain])).unwrap();
    assert_eq!(size.nodes[0].key, big);
    let count = m
        .query_level(&Query {
            surface: Surface::Count,
            ..q(&[Axis::Domain])
        })
        .unwrap();
    assert_eq!(count.nodes[0].key, small);
    // Node numbers do not depend on the surface, only the order does.
    assert_eq!(count.totals, size.totals);

    let share = |surface, key| {
        m.node_detail(
            &Query {
                surface,
                ..q(&[Axis::Domain])
            },
            step(Axis::Domain, key),
        )
        .unwrap()
        .share_of_level
    };
    let eps = 1e-12;
    assert!((share(Surface::Size, big) - 1_000_000.0 / 1_001_000.0).abs() < eps);
    assert!((share(Surface::Count, big) - 1.0 / 11.0).abs() < eps);
    assert!((share(Surface::Count, small) - 10.0 / 11.0).abs() < eps);
    // `--sort count` with Size surface still orders by count.
    let by_count = m
        .query_level(&Query {
            sort: SortKey::Count,
            ..q(&[Axis::Domain])
        })
        .unwrap();
    assert_eq!(by_count.nodes[0].key, small);
}

// ------------------------------------------------------- Box × Read ---

#[test]
fn every_box_read_combination_counts_the_right_rows() {
    let p = [OwnedParty::new("p@p.com", "", "p.com", "p.com")];
    // (flags, how many rows): received unread/read, sent unread/read, plus excluded.
    let kinds: [(u16, u32); 7] = [
        (0, 1),
        (Flags::SEEN, 2),
        (Flags::SENT, 4),
        (Flags::SENT | Flags::SEEN, 8),
        (Flags::SPAM, 16),
        (Flags::TRASH | Flags::SEEN, 32),
        (Flags::SENT | Flags::SPAM, 64),
    ];
    let mut rows = Vec::new();
    for (f, n) in kinds {
        for _ in 0..n {
            rows.push(r(Some(0), 10, y(2022), f));
        }
    }
    let mut m = build(&p, &rows);
    m.tombstone(0).unwrap(); // the single received-unread row
    m.append(&[MessageInput {
        src: 0,
        uid: 9_999,
        size: 10,
        day: y(2022),
        flags: Flags(0),
        party: Some(p[0].input()),
        ..MessageInput::default()
    }]);
    for b in [BoxFilter::All, BoxFilter::Received, BoxFilter::Sent] {
        for rd in [ReadFilter::All, ReadFilter::Unread, ReadFilter::Read] {
            let want_sent = match b {
                BoxFilter::All => [false, true].as_slice(),
                BoxFilter::Received => &[false],
                BoxFilter::Sent => &[true],
            };
            let want_seen = match rd {
                ReadFilter::All => [false, true].as_slice(),
                ReadFilter::Unread => &[false],
                ReadFilter::Read => &[true],
            };
            let mut expect = 0u32;
            let mut expect_unread = 0u32;
            for (f, n) in kinds {
                let fl = Flags(f);
                if fl.is_excluded() {
                    continue;
                }
                // Row 0 is tombstoned, but an equivalent row was appended.
                if want_sent.contains(&fl.is_sent()) && want_seen.contains(&!fl.is_unread()) {
                    expect += n;
                    if fl.is_unread() {
                        expect_unread += n;
                    }
                }
            }
            for axis in [Axis::Domain, Axis::Year, Axis::Label, Axis::Message] {
                let res = m
                    .query_level(&Query {
                        box_filter: b,
                        read: rd,
                        ..q(&level_on(axis))
                    })
                    .unwrap();
                assert_eq!(res.totals.count, expect, "{b:?} {rd:?} {axis}");
                assert_eq!(res.totals.unread, expect_unread, "{b:?} {rd:?} {axis}");
                assert_eq!(res.totals.bytes, u64::from(expect) * 10);
            }
        }
    }
}

// ------------------------------------------------ sent-mail party rule ---

#[test]
fn sent_mail_is_grouped_under_its_first_to_party() {
    // The caller passes the first `To` mailbox as the party of sent mail (§1.6);
    // a message both sent and received (to self) is SENT.
    let parties = [
        OwnedParty::new("boss@corp.com", "Boss", "corp.com", "corp.com"),
        OwnedParty::new("first.to@friend.net", "", "friend.net", "friend.net"),
        OwnedParty::new("me@gmail.com", "", "gmail.com", "gmail.com"),
    ];
    let rows = vec![
        r(Some(0), 100, y(2024), Flags::SEEN),
        r(Some(1), 200, y(2024), Flags::SENT | Flags::SEEN),
        r(Some(1), 300, y(2025), Flags::SENT | Flags::SEEN),
        r(None, 50, y(2025), Flags::SENT | Flags::SEEN), // sent, no To / group only
        r(Some(2), 70, y(2025), Flags::SENT | Flags::SEEN), // to self
    ];
    let m = build(&parties, &rows);
    let sent = m
        .query_level(&Query {
            box_filter: BoxFilter::Sent,
            ..q(&[Axis::Sender])
        })
        .unwrap();
    let labels: Vec<(&str, u32)> = sent
        .nodes
        .iter()
        .map(|n| (n.label.as_str(), n.count))
        .collect();
    assert_eq!(
        labels,
        vec![("first.to@friend.net", 2), ("me@gmail.com", 1), ("", 1)]
    );
    let received = m
        .query_level(&Query {
            box_filter: BoxFilter::Received,
            ..q(&[Axis::Sender])
        })
        .unwrap();
    assert_eq!(received.totals.count, 1);
    assert_eq!(received.nodes[0].label, "boss@corp.com");
    // Sent-mail party without To → unknown domain (key 0, placeholder color).
    let dom = m
        .query_level(&Query {
            box_filter: BoxFilter::Sent,
            ..q(&[Axis::Domain])
        })
        .unwrap();
    let unknown = dom.nodes.iter().find(|n| n.key == 0).expect("key 0 node");
    assert_eq!(unknown.label, "");
    assert_eq!(unknown.color, UNKNOWN_COLOR);
}

#[test]
fn demo_sent_mail_party_is_a_personal_contact() {
    let m = demo(50_000);
    let res = m
        .query_level(&Query {
            box_filter: BoxFilter::Sent,
            limit: 500,
            ..q(&[Axis::Domain])
        })
        .unwrap();
    assert!(res.totals.count > 0);
    let personal = [
        "gmail.com",
        "outlook.com",
        "hotmail.com",
        "yahoo.fr",
        "icloud.com",
        "orange.fr",
        "free.fr",
    ];
    for n in &res.nodes {
        assert!(personal.contains(&n.label.as_str()), "sent to {}", n.label);
        assert_eq!(n.unread, 0, "sent mail is always SEEN");
    }
}

// ----------------------------------------------- tombstones and compact ---

#[test]
fn tombstoned_rows_vanish_from_query_detail_and_select_rows() {
    let mut m = demo(5_000);
    let leaf = Query {
        generation: Some(0),
        limit: 500,
        ..q(&[Axis::Message])
    };
    let before = m.query_level(&leaf).unwrap();
    let top = before.nodes[0].key;
    let top_bytes = before.nodes[0].bytes;
    let dom = m.columns().domain()[top as usize];
    let dom_before = m
        .node_detail(&q(&[Axis::Domain]), step(Axis::Domain, dom))
        .unwrap();

    m.tombstone(top).unwrap();
    m.tombstone(top).unwrap(); // idempotent
    assert_eq!(m.tombstones(), 1);
    assert_eq!(
        m.find_row(m.columns().src()[top as usize], top + 1),
        Some(top)
    );

    let after = m.query_level(&leaf).unwrap();
    assert!(after.nodes.iter().all(|n| n.key != top));
    assert_eq!(after.totals.count, before.totals.count - 1);
    assert_eq!(after.totals.bytes, before.totals.bytes - top_bytes);
    assert_eq!(
        m.node_detail(&leaf, step(Axis::Message, top)),
        Err(QueryError::UnknownKey {
            axis: Axis::Message,
            key: top
        })
    );
    assert_eq!(
        m.select_rows(&leaf, Some(step(Axis::Message, top))),
        Err(QueryError::UnknownKey {
            axis: Axis::Message,
            key: top
        })
    );
    assert_eq!(m.resolve_key(Axis::Message, &top.to_string()), None);
    assert!(!m.select_rows(&leaf, None).unwrap().contains(&top));
    let dom_after = m
        .node_detail(&q(&[Axis::Domain]), step(Axis::Domain, dom))
        .unwrap();
    assert_eq!(dom_after.node.count, dom_before.node.count - 1);
    assert_eq!(dom_after.node.bytes, dom_before.node.bytes - top_bytes);
    assert_eq!(m.stats().live_rows, 4_999);

    // Tombstone everything → every level is empty but valid.
    for row in 0..m.len() {
        m.tombstone(row).unwrap();
    }
    for axis in Axis::ALL {
        let res = m.query_level(&q(&level_on(axis))).unwrap();
        assert_eq!(res.totals, Totals::default(), "{axis}");
        assert!(res.nodes.is_empty());
    }
    assert_eq!(
        m.tombstone(m.len()),
        Err(ModelError::RowOutOfRange {
            row: 5_000,
            rows: 5_000
        })
    );
    let map = m.compact();
    assert!(map.iter().all(|&x| x == u32::MAX));
    assert!(m.is_empty());
    assert_eq!(m.attachment_table().len(), 0);
    assert_eq!(m.generation(), 1);
}

#[test]
fn compact_remaps_rows_and_old_message_keys_are_stale() {
    let mut m = demo(3_000);
    let keep = 2_999u32;
    let uid_src = (
        m.columns().src()[keep as usize],
        m.columns().uid()[keep as usize],
    );
    for row in (0..3_000).step_by(2) {
        m.tombstone(row).unwrap();
    }
    m.build_uid_index();
    let map = m.compact();
    assert_eq!(m.len(), 1_500);
    let new = map[keep as usize];
    assert_eq!(new, 1_499);
    assert_eq!(m.find_row(uid_src.0, uid_src.1), Some(new));
    let old = Query {
        generation: Some(0),
        ..q(&[Axis::Message])
    };
    assert_eq!(
        m.node_detail(&old, step(Axis::Message, new)),
        Err(QueryError::StaleGeneration {
            expected: 0,
            current: 1
        })
    );
    // Old key that is now out of range, with the right generation: UnknownKey.
    let cur = Query {
        generation: Some(1),
        ..q(&[Axis::Message])
    };
    assert_eq!(
        m.node_detail(&cur, step(Axis::Message, keep)),
        Err(QueryError::UnknownKey {
            axis: Axis::Message,
            key: keep
        })
    );
    let d = m.node_detail(&cur, step(Axis::Message, new)).unwrap();
    assert_eq!(d.node.count, 1);
    // Second compact with nothing to remove is the identity, generation 2.
    let id = m.compact();
    assert_eq!(id, (0..1_500).collect::<Vec<u32>>());
    assert_eq!(m.generation(), 2);
}

// -------------------------------------------------- Label membership ---

#[test]
fn label_multi_membership_and_the_no_label_group() {
    let p = [OwnedParty::new("x@x.com", "", "x.com", "x.com")];
    let mut rows = Vec::new();
    let mk = |labels: &[&str], size| {
        let mut row = r(Some(0), size, y(2023), Flags::SEEN);
        row.labels = labels.iter().map(|s| s.to_string()).collect();
        row
    };
    rows.push(mk(&["A", "B", "C"], 1));
    rows.push(mk(&["A", "A", "\\Inbox", "Inbox", "\\INBOX"], 10)); // dups collapse
    rows.push(mk(&["a"], 100)); // labels are case-sensitive
    rows.push(mk(&["\\Important", "\\Sent", ""], 1_000)); // system only → no label
    rows.push(mk(&[], 10_000));
    let m = build(&p, &rows);
    let res = m
        .query_level(&Query {
            limit: 500,
            sort: SortKey::Label,
            descending: false,
            ..q(&[Axis::Label])
        })
        .unwrap();
    assert!(res.multi_membership);
    let got: Vec<(&str, u32, u64)> = res
        .nodes
        .iter()
        .map(|n| (n.label.as_str(), n.count, n.bytes))
        .collect();
    assert_eq!(
        got,
        vec![
            ("", 2, 11_000),
            ("A", 2, 11),
            ("B", 1, 1),
            ("C", 1, 1),
            ("Inbox", 1, 10),
            ("a", 1, 100),
        ]
    );
    assert_eq!(res.totals.count, 5, "distinct rows");
    assert_eq!(res.totals.bytes, 11_111);
    assert_eq!(res.nodes[0].color, UNKNOWN_COLOR);
    // Shares use distinct totals and never exceed 1.
    let a = m.resolve_key(Axis::Label, "A").unwrap();
    let d = m
        .node_detail(&q(&[Axis::Label]), step(Axis::Label, a))
        .unwrap();
    assert!((d.share_of_level - 11.0 / 11_111.0).abs() < 1e-12);
    // Drilling into "no label" (key 0) selects only unlabeled rows.
    let none = Query {
        path: vec![step(Axis::Label, 0)],
        generation: Some(0),
        ..q(&[Axis::Label, Axis::Message])
    };
    let rows0 = m.select_rows(&none, None).unwrap();
    assert_eq!(rows0, vec![3, 4]);
    // Drilling into "A" counts each row once even if "A" was given twice.
    let in_a = Query {
        path: vec![step(Axis::Label, a)],
        ..none.clone()
    };
    assert_eq!(m.select_rows(&in_a, None).unwrap(), vec![0, 1]);
    // resolve_key: exact first, then ASCII case-insensitive.
    assert_eq!(
        m.resolve_key(Axis::Label, "a"),
        m.dict().labels().lookup("a")
    );
    assert_eq!(
        m.resolve_key(Axis::Label, "c"),
        m.dict().labels().lookup("C")
    );
    assert_eq!(
        m.resolve_key(Axis::Label, "inbox"),
        m.dict().labels().lookup("Inbox")
    );
    // Label search: rows count once in totals even when several labels match.
    let s = m
        .query_level(&Query {
            search: Some("a".into()),
            ..q(&[Axis::Label])
        })
        .unwrap();
    // "A" and "a" match (case-insensitive): rows 0, 1, 2.
    assert_eq!(s.totals.count, 3);
    assert_eq!(s.nodes.len(), 2);
}

// ------------------------------------------------------ hostile search ---

#[test]
fn search_treats_every_character_literally() {
    let parties = [
        OwnedParty::new(
            "élodie@bücher.de",
            "Élodie Martin",
            "news.bücher.de",
            "bücher.de",
        ),
        OwnedParty::new(
            "john.doe@example.com",
            "John (JJ) Doe",
            "example.com",
            "example.com",
        ),
        OwnedParty::new("a+b@x-y.io", "", "x-y.io", "x-y.io"),
        OwnedParty::new("strasse@straße.de", "Straße", "straße.de", "straße.de"),
        OwnedParty::new("emoji@mail.com", "📧 Bot", "mail.com", "mail.com"),
    ];
    let rows: Vec<R> = (0..parties.len())
        .map(|i| r(Some(i), 100 + i as u32, y(2020), 0))
        .collect();
    let m = build(&parties, &rows);
    let hits = |axis: Axis, needle: &str| -> Vec<String> {
        let res = m
            .query_level(&Query {
                search: Some(needle.into()),
                sort: SortKey::Label,
                descending: false,
                ..q(&level_on(axis))
            })
            .unwrap_or_else(|e| panic!("{axis} {needle:?}: {e}"));
        assert_eq!(
            m.select_rows(
                &Query {
                    search: Some(needle.into()),
                    ..q(&level_on(axis))
                },
                None
            )
            .unwrap()
            .len() as u32,
            res.totals.count
        );
        res.nodes.into_iter().map(|n| n.label).collect()
    };
    // Regex-like characters are literal.
    for needle in [
        ".*", "^", "$", "[", "]", "(.)", "\\", "\\d", "?", "|", "{1}", "%", "_",
    ] {
        assert!(hits(Axis::Domain, needle).is_empty(), "domain {needle:?}");
    }
    assert_eq!(hits(Axis::Sender, "+"), vec!["a+b@x-y.io"]);
    assert_eq!(hits(Axis::Sender, "(jj)"), vec!["john.doe@example.com"]);
    assert_eq!(hits(Axis::Domain, "-"), vec!["x-y.io"]);
    assert_eq!(hits(Axis::Domain, ".").len(), 5);
    // Unicode, case-insensitive both ways.
    assert_eq!(hits(Axis::Domain, "BÜCHER"), vec!["bücher.de"]);
    assert_eq!(hits(Axis::Sender, "ÉLODIE"), vec!["élodie@bücher.de"]);
    assert_eq!(hits(Axis::Subdomain, "NEWS.BÜ"), vec!["news.bücher.de"]);
    assert_eq!(hits(Axis::Domain, "STRAẞE"), vec!["straße.de"]);
    assert_eq!(hits(Axis::Sender, "📧"), vec!["emoji@mail.com"]);
    assert_eq!(hits(Axis::Message, "élodie").len(), 1);
    // Non-ASCII needle never matches an ASCII-only label.
    assert!(hits(Axis::Domain, "é").is_empty());
    // Empty search = no filter; whitespace is a literal character.
    assert_eq!(hits(Axis::Domain, "").len(), 5);
    // (display names "Élodie Martin", "John (JJ) Doe", "📧 Bot" contain a space)
    assert_eq!(
        hits(Axis::Sender, " "),
        vec![
            "emoji@mail.com".to_string(),
            "john.doe@example.com".to_string(),
            "élodie@bücher.de".to_string(),
        ]
    );
    // Needle longer than any label; a NUL byte; a very long needle.
    assert!(hits(Axis::Domain, "x-y.io-and-more").is_empty());
    assert!(hits(Axis::Domain, "\0").is_empty());
    assert!(hits(Axis::Sender, &"a".repeat(100_000)).is_empty());
    // Year search is on the decimal text.
    assert_eq!(hits(Axis::Year, "20"), vec!["2020"]);
    assert!(hits(Axis::Year, "19").is_empty());
}

// ---------------------------------------------- extreme sizes and dates ---

#[test]
fn sizes_near_u32_max_do_not_overflow() {
    let p = [
        OwnedParty::new("h@huge.com", "", "huge.com", "huge.com"),
        OwnedParty::new("t@tiny.com", "", "tiny.com", "tiny.com"),
    ];
    let mut rows: Vec<R> = (0..10).map(|_| r(Some(0), u32::MAX, y(2020), 0)).collect();
    rows.push(r(Some(1), u32::MAX - 1, y(2021), Flags::SEEN));
    rows.push(r(Some(1), 0, y(2021), Flags::SEEN));
    let mut m = build(&p, &rows);
    let mut a = AttachSummary::default();
    a.add(AttachKind::Pdf, u32::MAX);
    a.add(AttachKind::Pdf, u32::MAX); // saturates, never wraps
    m.set_attachments(0, a).unwrap();
    let expect_total = 10 * u64::from(u32::MAX) + u64::from(u32::MAX - 1);
    for axis in [
        Axis::Domain,
        Axis::Year,
        Axis::Label,
        Axis::Message,
        Axis::Sender,
    ] {
        let res = m.query_level(&q(&level_on(axis))).unwrap();
        assert_eq!(res.totals.bytes, expect_total, "{axis}");
        if axis != Axis::Label {
            assert_others_math(&res, &format!("{axis}"));
        }
    }
    let res = m.query_level(&q(&[Axis::Domain])).unwrap();
    assert_eq!(res.nodes[0].bytes, 10 * u64::from(u32::MAX));
    let huge = m.resolve_key(Axis::Domain, "huge.com").unwrap();
    let d = m
        .node_detail(&q(&[Axis::Domain]), step(Axis::Domain, huge))
        .unwrap();
    assert_eq!(d.per_year[0].bytes, 10 * u64::from(u32::MAX));
    assert_eq!(d.attachments.pdf.count, 2);
    assert_eq!(
        d.attachments.pdf.bytes,
        u64::from(u32::MAX),
        "saturated u32"
    );
    assert_eq!(m.stats().bytes, expect_total);
    // A 0-byte message is a node with bytes 0, not dropped.
    let leaf = m
        .query_level(&Query {
            descending: false,
            limit: 1,
            ..q(&[Axis::Message])
        })
        .unwrap();
    assert_eq!(leaf.nodes[0].bytes, 0);
    assert_eq!(leaf.nodes[0].count, 1);
    // JSON stays exact below 2^53 (fragile point 11).
    #[cfg(feature = "serde")]
    {
        let v: serde_json::Value = serde_json::to_value(&res).unwrap();
        assert_eq!(v["totals"]["bytes"].as_u64(), Some(expect_total));
    }
}

#[test]
fn dates_before_1970_and_far_future_are_clamped() {
    assert_eq!(day_from_unix_secs(-86_400 * 365 * 50), 0);
    assert_eq!(day_from_unix_secs(i64::MIN), 0);
    assert_eq!(day_from_unix_secs(i64::MAX), MAX_DAY);
    assert_eq!(format_ymd(MAX_DAY), "2149-06-06");
    let p = [OwnedParty::new("t@time.com", "", "time.com", "time.com")];
    let rows = vec![
        r(Some(0), 1, day_from_unix_secs(-1), 0), // 1969-12-31 → day 0
        r(Some(0), 2, 0, 0),
        r(Some(0), 4, MAX_DAY, 0),
        r(Some(0), 8, MAX_DAY + 1, 0), // clamped by append
        r(Some(0), 16, u32::MAX, 0),   // clamped by append
    ];
    let mut m = build(&p, &rows);
    assert!(m.columns().day().iter().all(|&d| d <= MAX_DAY));
    let years = m
        .query_level(&Query {
            sort: SortKey::Label,
            descending: false,
            ..q(&[Axis::Year])
        })
        .unwrap();
    let got: Vec<(u32, u32, u64)> = years
        .nodes
        .iter()
        .map(|n| (n.key, n.count, n.bytes))
        .collect();
    assert_eq!(got, vec![(1970, 2, 3), (2149, 3, 28)]);
    assert_eq!(years.nodes[1].label, "2149");
    assert_eq!(years.nodes[1].last_day, MAX_DAY);
    // Message sublabel is the clamped date.
    let leaf = m
        .query_level(&Query {
            generation: Some(0),
            ..q(&[Axis::Message])
        })
        .unwrap();
    let last = leaf.nodes.iter().find(|n| n.key == 4).unwrap();
    assert_eq!(last.sublabel.as_deref(), Some("2149-06-06"));
    // Detail spans 1970..=2149 contiguously (180 buckets, zeros included).
    let d = m
        .node_detail(&q(&[Axis::Domain]), step(Axis::Domain, 1))
        .unwrap();
    assert_eq!((d.first_year, d.last_year), (1970, 2149));
    assert_eq!(d.per_year.len(), 180);
    assert_eq!(d.per_year.iter().map(|b| b.count).sum::<u32>(), 5);
    assert!(d.per_year.windows(2).all(|w| w[1].year == w[0].year + 1));
    // push_raw clamps too.
    let row = m
        .push_raw(RawRow {
            src: 1,
            uid: 1,
            day: u32::MAX,
            party: 1,
            ..RawRow::default()
        })
        .unwrap();
    assert_eq!(m.columns().day()[row as usize], MAX_DAY);
    // Year path on the boundary years.
    for (year, n) in [(1970u32, 2u32), (2149, 4)] {
        let res = m
            .query_level(&Query {
                path: vec![step(Axis::Year, year)],
                ..q(&[Axis::Year, Axis::Domain])
            })
            .unwrap();
        assert_eq!(res.totals.count, n, "year {year}");
    }
}

// --------------------------------------------- misc. hostile mutations ---

#[test]
fn mutation_api_rejects_bad_ids_without_side_effects() {
    let mut m = small();
    let before = m.clone();
    let n = m.len();
    assert!(m.set_flags(n, Flags::SEEN, 0).is_err());
    assert!(m.set_label_set(u32::MAX, &["X"]).is_err());
    assert!(m.set_attachments(n, AttachSummary::default()).is_err());
    assert!(m.tombstone(u32::MAX).is_err());
    assert_eq!(
        m.push_raw(RawRow {
            party: 9_999,
            ..RawRow::default()
        }),
        Err(ModelError::UnknownId {
            kind: IdKind::Address,
            id: 9_999,
            len: m.dict().addresses().len()
        })
    );
    assert!(
        m.push_raw(RawRow {
            label_set: 9_999,
            ..RawRow::default()
        })
        .is_err()
    );
    assert_eq!(m, before, "failed mutations must not change the model");
    assert_eq!(m.attachments(u32::MAX), None);
}

#[test]
fn very_long_and_unicode_strings_round_trip_through_queries() {
    let long_label = "L".repeat(10_000);
    let long_name = "N".repeat(5_000);
    let parties = [OwnedParty::new(
        "ünïcødé@почта.рф",
        &long_name,
        "mx.почта.рф",
        "почта.рф",
    )];
    let mut row = r(Some(0), 42, y(2020), 0);
    row.labels = vec![long_label.clone(), "Work/Projects".into(), "日本語".into()];
    let m = build(&parties, &[row]);
    let res = m.query_level(&q(&[Axis::Sender])).unwrap();
    assert_eq!(res.nodes[0].label, "ünïcødé@почта.рф");
    assert_eq!(res.nodes[0].sublabel.as_deref(), Some(long_name.as_str()));
    let labels = m
        .query_level(&Query {
            sort: SortKey::Label,
            descending: false,
            ..q(&[Axis::Label])
        })
        .unwrap();
    let got: Vec<&str> = labels.nodes.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(got, vec![long_label.as_str(), "Work/Projects", "日本語"]);
    assert_eq!(
        m.resolve_key(Axis::Domain, "ПОЧТА.РФ"),
        Some(1),
        "unicode lowercasing"
    );
    assert_eq!(
        m.resolve_key(Axis::Label, &long_label),
        m.dict().labels().lookup(&long_label)
    );
    let sub = m.query_level(&q(&[Axis::Subdomain])).unwrap();
    assert_eq!(sub.nodes[0].sublabel.as_deref(), Some("почта.рф"));
    assert_eq!(sub.nodes[0].color, domain_color("почта.рф"));
}

// ------------------------------------------------ parallel == sequential ---

#[cfg(feature = "parallel")]
#[test]
fn parallel_equals_single_thread_on_200k_demo() {
    let m = demo(200_000);
    let top_domain = m.query_level(&Query::default()).unwrap().nodes[0].key;
    let top_sender = m.query_level(&q(&[Axis::Sender])).unwrap().nodes[0].key;
    let mut queries = Vec::new();
    for axis in [
        Axis::Domain,
        Axis::Sender,
        Axis::Subdomain,
        Axis::Year,
        Axis::Label,
        Axis::Message,
    ] {
        for surface in [Surface::Size, Surface::Count] {
            for sort in [SortKey::Surface, SortKey::LastDate, SortKey::Label] {
                queries.push(Query {
                    surface,
                    sort,
                    limit: 37,
                    descending: sort != SortKey::Label,
                    generation: Some(0),
                    ..q(&level_on(axis))
                });
            }
        }
        queries.push(Query {
            search: Some("e".into()),
            read: ReadFilter::Unread,
            box_filter: BoxFilter::Received,
            ..q(&level_on(axis))
        });
    }
    queries.push(Query {
        path: vec![
            step(Axis::Domain, top_domain),
            step(Axis::Sender, top_sender),
        ],
        generation: Some(0),
        ..Query::default()
    });
    let run = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            let levels: Vec<LevelResult> = queries
                .iter()
                .map(|query| strip(m.query_level(query).unwrap()))
                .collect();
            let rows: Vec<Vec<u32>> = queries
                .iter()
                .map(|query| m.select_rows(query, None).unwrap())
                .collect();
            let detail = m
                .node_detail(&Query::default(), step(Axis::Domain, top_domain))
                .unwrap();
            (levels, rows, detail)
        })
    };
    let seq = run(1);
    for threads in [2, 3, 8, 16] {
        let par = run(threads);
        for (i, (a, b)) in seq.0.iter().zip(par.0.iter()).enumerate() {
            assert_eq!(a, b, "threads {threads}: {:?}", queries[i]);
        }
        assert_eq!(seq.1, par.1, "select_rows, threads {threads}");
        assert_eq!(seq.2, par.2, "node_detail, threads {threads}");
    }
}

/// Without `parallel` the same queries must give the same answers as a naive
/// reference (the wasm path).
#[test]
fn level_totals_match_a_naive_scan() {
    let m = demo(40_000);
    let c = m.columns();
    for (b, rd) in [
        (BoxFilter::All, ReadFilter::All),
        (BoxFilter::Sent, ReadFilter::All),
        (BoxFilter::Received, ReadFilter::Unread),
    ] {
        let res = m
            .query_level(&Query {
                box_filter: b,
                read: rd,
                ..q(&[Axis::Domain])
            })
            .unwrap();
        let (mut n, mut bytes) = (0u32, 0u64);
        for i in 0..c.flags().len() {
            let f = Flags(c.flags()[i]);
            let ok = !f.is_excluded()
                && match b {
                    BoxFilter::All => true,
                    BoxFilter::Sent => f.is_sent(),
                    BoxFilter::Received => !f.is_sent(),
                }
                && match rd {
                    ReadFilter::All => true,
                    ReadFilter::Unread => f.is_unread(),
                    ReadFilter::Read => !f.is_unread(),
                };
            if ok {
                n += 1;
                bytes += u64::from(c.size()[i]);
            }
        }
        assert_eq!(
            (res.totals.count, res.totals.bytes),
            (n, bytes),
            "{b:?} {rd:?}"
        );
    }
}
