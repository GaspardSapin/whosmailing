//! `node_detail` on the 50-row fixture: share of level, per-year histogram,
//! top senders, attachment split, Message nodes, errors.

mod common;

use common::*;
use whosmailing_model::*;

fn step(axis: Axis, key: u32) -> PathStep {
    PathStep { axis, key }
}

#[test]
fn domain_detail() {
    let m = fixture();
    let apple = key(&m, Axis::Domain, "apple.com");
    let d = m
        .node_detail(
            &q(&[Axis::Domain, Axis::Sender, Axis::Message]),
            step(Axis::Domain, apple),
        )
        .unwrap();
    assert_eq!(d.node.label, "apple.com");
    assert_eq!(
        (d.node.count, d.node.bytes, d.node.unread),
        (30, 25_000, 15)
    );
    assert!(d.node.drillable);
    assert!((d.share_of_level - 25_000.0 / 65_200.0).abs() < 1e-12);
    assert_eq!((d.first_year, d.last_year), (2019, 2020));
    assert_eq!(
        d.per_year,
        vec![
            YearBucket {
                year: 2019,
                count: 20,
                bytes: 20_000
            },
            YearBucket {
                year: 2020,
                count: 10,
                bytes: 5_000
            },
        ]
    );
    let top: Vec<_> = d
        .top_senders
        .iter()
        .map(|n| (n.label.as_str(), n.count, n.bytes))
        .collect();
    assert_eq!(
        top,
        [
            ("alice@mail.apple.com", 20, 20_000),
            ("news@apple.com", 10, 5_000)
        ]
    );
    assert!(
        d.top_senders
            .iter()
            .all(|n| n.axis == Axis::Sender && !n.drillable)
    );
    assert_eq!(
        d.attachments,
        AttachmentSplit {
            scanned: 3,
            with_attachments: 2,
            pdf: AttachStat {
                count: 1,
                bytes: 300
            },
            images: AttachStat {
                count: 2,
                bytes: 400
            },
            archives: AttachStat::default(),
            other: AttachStat::default(),
        }
    );

    // The detail node equals the node shown in the level.
    let level = m.query_level(&q(&[Axis::Domain, Axis::Sender])).unwrap();
    let shown = level.nodes.iter().find(|n| n.key == apple).unwrap();
    assert_eq!(&d.node, shown);
}

#[test]
fn count_surface_share_and_archives() {
    let m = fixture();
    let github = key(&m, Axis::Domain, "github.com");
    let d = m
        .node_detail(
            &Query {
                surface: Surface::Count,
                ..q(&[Axis::Domain])
            },
            step(Axis::Domain, github),
        )
        .unwrap();
    assert!((d.share_of_level - 10.0 / 47.0).abs() < 1e-12);
    assert!(!d.node.drillable);
    assert_eq!(
        d.attachments.archives,
        AttachStat {
            count: 1,
            bytes: 1_000
        }
    );
    assert_eq!(d.attachments.scanned, 1);
}

#[test]
fn year_and_label_details() {
    let m = fixture();
    let d = m
        .node_detail(&q(&[Axis::Year, Axis::Domain]), step(Axis::Year, 2021))
        .unwrap();
    assert_eq!(d.node.label, "2021");
    assert_eq!(
        d.per_year,
        vec![YearBucket {
            year: 2021,
            count: 15,
            bytes: 40_000
        }]
    );
    let top: Vec<_> = d.top_senders.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(top, ["bob@github.com", "carol@gmail.com"]);

    let receipts = key(&m, Axis::Label, "Receipts");
    let d = m
        .node_detail(&q(&[Axis::Label]), step(Axis::Label, receipts))
        .unwrap();
    assert_eq!((d.node.count, d.node.bytes), (14, 22_000));
    // Shares use distinct-row totals even on the multi-membership axis.
    assert!((d.share_of_level - 22_000.0 / 65_200.0).abs() < 1e-12);
    assert_eq!((d.first_year, d.last_year), (2019, 2021));
    assert_eq!(d.per_year.len(), 3);
    assert_eq!(d.per_year[1].count, 0); // 2020: zero bucket kept

    let d = m
        .node_detail(&q(&[Axis::Label]), step(Axis::Label, 0))
        .unwrap();
    assert_eq!(d.node.count, 17);
    assert_eq!(d.node.label, "");
}

#[test]
fn sender_and_message_details() {
    let m = fixture();
    let alice = key(&m, Axis::Sender, "alice@mail.apple.com");
    let d = m
        .node_detail(
            &q(&[Axis::Sender, Axis::Message]),
            step(Axis::Sender, alice),
        )
        .unwrap();
    assert!(d.top_senders.is_empty());
    assert_eq!(d.node.sublabel.as_deref(), Some("Alice Apple"));

    let apple = key(&m, Axis::Domain, "apple.com");
    let level = Query {
        path: vec![step(Axis::Domain, apple), step(Axis::Sender, alice)],
        generation: Some(m.generation()),
        ..q(&[Axis::Domain, Axis::Sender, Axis::Message])
    };
    let d = m.node_detail(&level, step(Axis::Message, 19)).unwrap();
    assert_eq!(d.node.axis, Axis::Message);
    assert_eq!((d.node.count, d.node.bytes), (1, 1_000));
    assert!(!d.node.drillable);
    assert!((d.share_of_level - 0.05).abs() < 1e-12);
    assert_eq!(d.per_year.len(), 1);
    assert!(d.top_senders.is_empty());

    // Message keys need the generation.
    let no_gen = Query {
        generation: None,
        ..level.clone()
    };
    assert_eq!(
        m.node_detail(&no_gen, step(Axis::Message, 19)),
        Err(QueryError::MissingGeneration)
    );
    let stale = Query {
        generation: Some(7),
        ..level.clone()
    };
    assert_eq!(
        m.node_detail(&stale, step(Axis::Message, 19)),
        Err(QueryError::StaleGeneration {
            expected: 7,
            current: 0
        })
    );
    assert_eq!(
        m.node_detail(&level, step(Axis::Message, 50)),
        Err(QueryError::UnknownKey {
            axis: Axis::Message,
            key: 50
        })
    );
}

#[test]
fn detail_errors_and_empty_node() {
    let m = fixture();
    let apple = key(&m, Axis::Domain, "apple.com");
    assert_eq!(
        m.node_detail(&q(&[Axis::Domain, Axis::Sender]), step(Axis::Sender, 1)),
        Err(QueryError::PathAxisMismatch {
            depth: 0,
            expected: Axis::Domain,
            got: Axis::Sender
        })
    );
    assert_eq!(
        m.node_detail(&q(&[Axis::Domain]), step(Axis::Domain, 77)),
        Err(QueryError::UnknownKey {
            axis: Axis::Domain,
            key: 77
        })
    );
    assert_eq!(
        m.node_detail(
            &Query {
                path: vec![step(Axis::Domain, apple)],
                ..q(&[Axis::Domain])
            },
            step(Axis::Domain, apple)
        ),
        Err(QueryError::PathTooDeep)
    );

    // Valid key without matching rows: zero detail, no panic.
    let d = m
        .node_detail(
            &Query {
                box_filter: BoxFilter::Sent,
                ..q(&[Axis::Domain])
            },
            step(Axis::Domain, apple),
        )
        .unwrap();
    assert_eq!(d.node.count, 0);
    assert_eq!((d.first_year, d.last_year), (0, 0));
    assert!(d.per_year.is_empty());
    assert!(d.top_senders.is_empty());
    assert!((d.share_of_level - 0.0).abs() < f64::EPSILON);
}

#[test]
fn detail_with_search_shares_the_filtered_level() {
    let m = fixture();
    let apple = key(&m, Axis::Domain, "apple.com");
    let d = m
        .node_detail(
            &Query {
                search: Some("app".into()),
                ..q(&[Axis::Domain])
            },
            step(Axis::Domain, apple),
        )
        .unwrap();
    assert!((d.share_of_level - 1.0).abs() < 1e-12);
}
