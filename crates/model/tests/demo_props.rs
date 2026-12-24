//! Demo generator properties (spec §6): count, determinism, unread 14–16 %,
//! sent 9–11 %, years 2011–2026 present and growing, ≥ 80,000 distinct
//! senders, top sender ≤ 5 % of rows, structural invariants.

use std::sync::OnceLock;

use whosmailing_model::dates::{MAX_DAY, year_of_day};
use whosmailing_model::demo::{DEFAULT_SEED, DEFAULT_TODAY};
use whosmailing_model::*;

/// The default 1M-row demo, generated once for the whole file.
fn demo() -> &'static Model {
    static M: OnceLock<Model> = OnceLock::new();
    M.get_or_init(|| generate(&DemoConfig::default()))
}

fn share(m: &Model, pred: impl Fn(Flags) -> bool) -> f64 {
    let c = m.columns();
    c.flags().iter().filter(|&&f| pred(Flags(f))).count() as f64 / f64::from(c.len())
}

#[test]
fn default_config() {
    let c = DemoConfig::default();
    assert_eq!(c.seed, DEFAULT_SEED);
    assert_eq!(c.seed, 0x4D41_494C_5343_414E);
    assert_eq!(c.count, 1_000_000);
    assert_eq!(c.today, DEFAULT_TODAY);
    assert_eq!(dates::format_ymd(c.today), "2026-11-30");
    assert_eq!(c.account, "demo@gmail.com");
}

#[test]
fn count_and_structure() {
    let m = demo();
    let c = m.columns();
    assert_eq!(c.len(), 1_000_000);
    assert_eq!(m.generation(), 0);
    let today = DemoConfig::default().today;
    for i in 0..c.len() as usize {
        assert_eq!(c.uid()[i], i as u32 + 1);
        assert_eq!(c.src()[i], 0);
        let base = 0x1600_0000_0000_0000u64 + (i as u64) * 4096;
        assert!((base..base + 4096).contains(&c.gm_msgid()[i]));
        assert!((600..=45_000_000).contains(&c.size()[i]));
        assert!(c.day()[i] <= today && c.day()[i] <= MAX_DAY);
        if i > 0 {
            assert!(c.day()[i] >= c.day()[i - 1], "days non-decreasing");
        }
        let f = Flags(c.flags()[i]);
        assert!(f.contains(Flags::ATTACH_SCANNED));
        assert!(!f.is_excluded());
        if f.is_sent() {
            assert!(!f.is_unread(), "sent mail is always read");
        }
        assert_eq!(
            f.contains(Flags::HAS_ATTACHMENT),
            m.attachments(i as u32).is_some()
        );
        if let Some(s) = m.attachments(i as u32) {
            assert!(!s.is_empty());
            assert!(s.total_bytes() <= u64::from(c.size()[i]));
        }
        let party = c.sender()[i];
        assert_ne!(party, 0);
        assert_eq!(c.domain()[i], m.dict().addr_domain(party));
        assert_eq!(c.host()[i], m.dict().addr_host(party));
    }
}

#[test]
fn unread_and_sent_shares() {
    let m = demo();
    let unread = share(m, |f| f.is_unread());
    let sent = share(m, |f| f.is_sent());
    let attach = share(m, |f| f.contains(Flags::HAS_ATTACHMENT));
    assert!((0.14..=0.16).contains(&unread), "unread {unread}");
    assert!((0.09..=0.11).contains(&sent), "sent {sent}");
    assert!((0.15..=0.25).contains(&attach), "attachments {attach}");
    let flagged = share(m, |f| f.contains(Flags::FLAGGED));
    let important = share(m, |f| f.contains(Flags::IMPORTANT));
    assert!((0.015..=0.025).contains(&flagged));
    assert!((0.05..=0.07).contains(&important));
}

#[test]
fn years_present_and_growing() {
    let m = demo();
    let mut per_year = [0u32; 16];
    for &d in m.columns().day() {
        let y = year_of_day(d);
        assert!((2011..=2026).contains(&y), "year {y}");
        per_year[usize::from(y - 2011)] += 1;
    }
    for w in per_year.windows(2) {
        assert!(w[0] > 0 && w[1] > w[0], "{per_year:?}");
    }
    let r = m
        .query_level(&Query {
            group_by: vec![Axis::Year],
            ..Query::default()
        })
        .unwrap();
    assert_eq!(r.group_count, 16);
}

#[test]
fn sender_distribution() {
    let m = demo();
    let mut hits = vec![0u32; m.dict().addresses().len() as usize];
    for &s in m.columns().sender() {
        hits[s as usize] += 1;
    }
    let distinct = hits.iter().filter(|&&h| h > 0).count();
    let top = *hits.iter().max().unwrap();
    assert!(distinct >= 80_000, "distinct senders {distinct}");
    assert!(f64::from(top) <= 0.05 * 1_000_000.0, "top sender {top}");
    let stats = m.stats();
    assert!(stats.domains > 4_000 && stats.hosts > stats.domains);
    assert_eq!(stats.sources, 1);
    // Brands are present with their real hosts.
    for host in [
        "notifications.apple.com",
        "email.bbc.co.uk",
        "am.atlassian.com",
    ] {
        assert!(m.dict().hosts().lookup(host).is_some(), "{host}");
    }
    assert_eq!(
        m.dict().domains().get(
            m.dict()
                .host_domain(m.dict().hosts().lookup("email.bbc.co.uk").unwrap())
        ),
        "bbc.co.uk"
    );
}

#[test]
fn labels_and_attachments() {
    let m = demo();
    let r = m
        .query_level(&Query {
            group_by: vec![Axis::Label],
            limit: 500,
            ..Query::default()
        })
        .unwrap();
    let names: Vec<&str> = r.nodes.iter().map(|n| n.label.as_str()).collect();
    for l in ["Inbox", "Receipts", "Work/Projects", "Archive", ""] {
        assert!(names.contains(&l), "{l}");
    }
    assert_eq!(r.group_count, 14);
    let top = r.nodes.iter().find(|n| n.label == "Inbox").unwrap();
    assert!(top.count > 200_000);

    let d = m
        .node_detail(
            &Query {
                group_by: vec![Axis::Domain],
                ..Query::default()
            },
            PathStep {
                axis: Axis::Domain,
                key: m.resolve_key(Axis::Domain, "apple.com").unwrap(),
            },
        )
        .unwrap();
    let a = d.attachments;
    assert_eq!(a.scanned, d.node.count);
    assert!(a.with_attachments > 0);
    assert!(a.pdf.count > a.images.count && a.images.count > a.archives.count);
}

#[test]
fn deterministic_per_seed() {
    let cfg = DemoConfig {
        count: 100_000,
        seed: 12_345,
        ..DemoConfig::default()
    };
    let a = generate(&cfg);
    let b = generate(&cfg);
    assert_eq!(a, b);
    let c = generate(&DemoConfig {
        seed: 54_321,
        ..cfg.clone()
    });
    assert_ne!(a.columns(), c.columns());
    // Same seed, different count: identical catalog.
    let small = generate(&DemoConfig {
        count: 1_000,
        ..cfg
    });
    assert_eq!(small.dict(), a.dict());
}
