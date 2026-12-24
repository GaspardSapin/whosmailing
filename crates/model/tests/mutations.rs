//! Mutation API: flags, labels, attachments, tombstones, compaction and
//! generations, `select_rows`, `push_raw` (store reload), UID index.

mod common;

use common::*;
use whosmailing_model::*;

#[test]
fn set_flags_and_labels() {
    let mut m = fixture();
    m.set_flags(0, Flags::SEEN, 0).unwrap();
    let unread = m
        .query_level(&Query {
            read: ReadFilter::Unread,
            ..q(&[Axis::Domain])
        })
        .unwrap();
    assert_eq!(unread.totals.count, 16);
    m.set_flags(0, 0, Flags::SEEN).unwrap();
    m.set_flags(1, Flags::SPAM, 0).unwrap();
    assert_eq!(m.query_level(&q(&[Axis::Domain])).unwrap().totals.count, 46);
    assert_eq!(
        m.set_flags(50, Flags::SEEN, 0),
        Err(ModelError::RowOutOfRange { row: 50, rows: 50 })
    );

    m.set_label_set(45, &["\\Inbox", "Travel"]).unwrap();
    let r = m
        .query_level(&Query {
            search: Some("travel".into()),
            ..q(&[Axis::Label])
        })
        .unwrap();
    assert_eq!(summary(&r), vec![row("Travel", 1, 100, 1)]);
    assert!(m.set_label_set(99, &[]).is_err());
}

#[test]
fn attachments_api() {
    let mut m = fixture();
    assert_eq!(m.attachments(0).unwrap().count[AttachKind::Pdf.index()], 1);
    assert!(m.attachments(2).is_none());
    let f = m.columns().flags_of(2).unwrap();
    assert!(f.contains(Flags::ATTACH_SCANNED) && !f.contains(Flags::HAS_ATTACHMENT));
    m.set_attachments(0, AttachSummary::default()).unwrap();
    assert!(m.attachments(0).is_none());
    assert!(
        !m.columns()
            .flags_of(0)
            .unwrap()
            .contains(Flags::HAS_ATTACHMENT)
    );
    assert!(m.set_attachments(50, AttachSummary::default()).is_err());
    assert!(m.attachments(50).is_none());
}

#[test]
fn tombstone_compact_and_generation() {
    let mut m = fixture();
    let apple = key(&m, Axis::Domain, "apple.com");
    let leaf = Query {
        path: vec![PathStep {
            axis: Axis::Domain,
            key: key(&m, Axis::Domain, "github.com"),
        }],
        generation: Some(0),
        ..q(&[Axis::Domain, Axis::Message])
    };
    m.node_detail(
        &leaf,
        PathStep {
            axis: Axis::Message,
            key: 30,
        },
    )
    .unwrap();

    for r in 0..10 {
        m.tombstone(r).unwrap();
    }
    assert_eq!(m.tombstones(), 10);
    assert_eq!(m.stats().live_rows, 40);
    let r = m.query_level(&q(&[Axis::Domain])).unwrap();
    assert_eq!(r.totals.count, 37);
    // A tombstoned row is no longer a valid Message key.
    let alice_leaf = Query {
        path: vec![PathStep {
            axis: Axis::Domain,
            key: apple,
        }],
        ..leaf.clone()
    };
    assert_eq!(
        m.node_detail(
            &alice_leaf,
            PathStep {
                axis: Axis::Message,
                key: 3
            }
        ),
        Err(QueryError::UnknownKey {
            axis: Axis::Message,
            key: 3
        })
    );

    let before = m.query_level(&q(&[Axis::Sender])).unwrap();
    let map = m.compact();
    assert_eq!(m.generation(), 1);
    assert_eq!(m.len(), 40);
    assert_eq!(map.len(), 50);
    assert!(map[..10].iter().all(|&x| x == u32::MAX));
    assert_eq!(map[10], 0);
    assert_eq!(map[49], 39);
    let mut after = m.query_level(&q(&[Axis::Sender])).unwrap();
    assert_eq!(after.generation, 1);
    after.generation = before.generation;
    after.elapsed_us = before.elapsed_us;
    assert_eq!(after, before);
    // Attachment of old row 30 moved to row 20; old rows 0/1 are gone.
    assert_eq!(
        m.attachments(20).unwrap().count[AttachKind::Archive.index()],
        1
    );
    assert_eq!(m.attachment_table().len(), 1);
    // Old generation is rejected for Message keys.
    assert_eq!(
        m.node_detail(
            &leaf,
            PathStep {
                axis: Axis::Message,
                key: 20
            }
        ),
        Err(QueryError::StaleGeneration {
            expected: 0,
            current: 1
        })
    );
    let fresh = Query {
        generation: Some(1),
        ..leaf
    };
    assert_eq!(
        m.node_detail(
            &fresh,
            PathStep {
                axis: Axis::Message,
                key: 20
            }
        )
        .unwrap()
        .node
        .bytes,
        3_000
    );
    // Non-message queries are not generation-bound.
    let any_gen = Query {
        generation: Some(42),
        ..q(&[Axis::Domain])
    };
    assert!(m.query_level(&any_gen).is_ok());
}

#[test]
fn select_rows() {
    let m = fixture();
    let apple = key(&m, Axis::Domain, "apple.com");
    let rows = m
        .select_rows(
            &q(&[Axis::Domain]),
            Some(PathStep {
                axis: Axis::Domain,
                key: apple,
            }),
        )
        .unwrap();
    assert_eq!(rows, (0..30).collect::<Vec<u32>>());
    // Search applies to the level, not to an explicit node.
    let with_search = Query {
        search: Some("zzz".into()),
        ..q(&[Axis::Domain])
    };
    assert!(m.select_rows(&with_search, None).unwrap().is_empty());
    assert_eq!(
        m.select_rows(
            &with_search,
            Some(PathStep {
                axis: Axis::Domain,
                key: apple
            })
        )
        .unwrap()
        .len(),
        30
    );
    let all = m.select_rows(&q(&[Axis::Domain]), None).unwrap();
    assert_eq!(all.len(), 47);
    assert!(all.windows(2).all(|w| w[0] < w[1]));
    let msg = Query {
        generation: Some(0),
        ..q(&[Axis::Message])
    };
    assert_eq!(
        m.select_rows(
            &msg,
            Some(PathStep {
                axis: Axis::Message,
                key: 7
            })
        )
        .unwrap(),
        vec![7]
    );
    // Excluded rows are never selected, even explicitly.
    assert!(
        m.select_rows(
            &msg,
            Some(PathStep {
                axis: Axis::Message,
                key: 48
            })
        )
        .unwrap()
        .is_empty()
    );
    assert!(m.select_rows(&q(&[]), None).is_err());
}

#[test]
fn append_normalizes_rows() {
    let mut m = Model::with_capacity(2);
    let range = m.append(&[
        MessageInput {
            day: 1_000_000,
            flags: Flags(Flags::TOMBSTONE | Flags::SEEN),
            party: Some(ALICE),
            labels: &["", "\\Sent", "Work"],
            ..MessageInput::default()
        },
        MessageInput {
            party: Some(PartyInput {
                name: "Other Name",
                ..ALICE
            }),
            ..MessageInput::default()
        },
    ]);
    assert_eq!(range, 0..2);
    let c = m.columns();
    assert_eq!(c.day()[0], dates::MAX_DAY);
    assert_eq!(c.flags()[0], Flags::SEEN);
    assert_eq!(c.sender()[0], c.sender()[1]);
    let d = m.dict();
    assert_eq!(d.names().get(d.addr_name(c.sender()[0])), "Alice Apple");
    assert_eq!(d.domains().get(c.domain()[0]), "apple.com");
    assert_eq!(d.hosts().get(c.host()[0]), "mail.apple.com");
    let set = d.label_sets().get(c.labels()[0]);
    assert_eq!(set.len(), 1);
    assert_eq!(d.labels().get(set[0]), "Work");
    assert_eq!(c.labels()[1], 0);
    assert_eq!(m.append(&[]), 2..2);
}

#[test]
fn late_display_name_is_logged() {
    let mut m = Model::new();
    m.append(&[MessageInput {
        party: Some(NEWS),
        ..MessageInput::default()
    }]);
    m.append(&[MessageInput {
        party: Some(PartyInput {
            name: "Apple News",
            ..NEWS
        }),
        ..MessageInput::default()
    }]);
    let a = m.columns().sender()[0];
    assert_eq!(m.dict().addr_name_dirty(), &[a]);
    assert_eq!(m.dict_mut().take_addr_name_dirty(), vec![a]);
}

/// Simulates a store reload: dictionaries pushed in id order, then rows via
/// `push_raw`, then attachments. Every query must give the same answer.
#[test]
fn push_raw_round_trip() {
    let src = fixture();
    let mut dst = Model::with_capacity(src.len() as usize);
    let sd = src.dict();
    {
        let d = dst.dict_mut();
        for (id, s) in sd.names().iter() {
            assert_eq!(d.push_name(s), id);
        }
        for (id, s) in sd.domains().iter() {
            assert_eq!(d.push_domain(s), id);
        }
        for (id, s) in sd.labels().iter() {
            assert_eq!(d.push_label(s), id);
        }
        for (id, s) in sd.hosts().iter() {
            assert_eq!(d.push_host(s, sd.host_domain(id)).unwrap(), id);
        }
        for (id, s) in sd.addresses().iter() {
            let got = d
                .push_address(s, sd.addr_name(id), sd.addr_host(id), sd.addr_domain(id))
                .unwrap();
            assert_eq!(got, id);
        }
        for (id, members) in sd.label_sets().iter() {
            assert_eq!(d.push_label_set(members).unwrap(), id);
        }
    }
    let c = src.columns();
    for i in 0..c.len() as usize {
        dst.push_raw(RawRow {
            src: c.src()[i],
            uid: c.uid()[i],
            gm_msgid: c.gm_msgid()[i],
            size: c.size()[i],
            day: c.day()[i],
            flags: Flags(c.flags()[i]),
            label_set: c.labels()[i],
            party: c.sender()[i],
        })
        .unwrap();
    }
    for (row, s) in src.attachment_table().iter() {
        dst.set_attachments(row, *s).unwrap();
    }
    assert_eq!(dst, src);
    for axis in [
        Axis::Domain,
        Axis::Sender,
        Axis::Subdomain,
        Axis::Year,
        Axis::Label,
        Axis::Message,
    ] {
        let query = q(&[axis]);
        let mut a = src.query_level(&query).unwrap();
        let mut b = dst.query_level(&query).unwrap();
        a.elapsed_us = 0;
        b.elapsed_us = 0;
        assert_eq!(a, b, "{axis}");
    }

    let bad_party = RawRow {
        party: 999,
        ..RawRow::default()
    };
    assert_eq!(
        dst.push_raw(bad_party),
        Err(ModelError::UnknownId {
            kind: IdKind::Address,
            id: 999,
            len: 5
        })
    );
    let bad_set = RawRow {
        label_set: 999,
        ..RawRow::default()
    };
    assert!(matches!(
        dst.push_raw(bad_set),
        Err(ModelError::UnknownId {
            kind: IdKind::LabelSet,
            ..
        })
    ));
    assert_eq!(
        ModelError::RowOutOfRange { row: 3, rows: 2 }.to_string(),
        "row 3 out of range (model has 2 rows)"
    );
}

#[test]
fn uid_index_lookup() {
    let mut m = fixture();
    // Without index: linear scan.
    assert_eq!(m.find_row(1, 1001), Some(1));
    assert_eq!(m.find_row(0, 1001), None);
    m.build_uid_index();
    assert!(m.has_uid_index());
    for r in 0..50u32 {
        assert_eq!(m.find_row((r % 2) as u16, 1000 + r), Some(r));
    }
    // Appended rows (tail), including an out-of-order key.
    m.append(&[MessageInput {
        src: 0,
        uid: 5,
        ..MessageInput::default()
    }]);
    assert_eq!(m.find_row(0, 5), Some(50));
    // Tail beyond 65,536 rows triggers a rebuild; lookups stay correct.
    let many: Vec<MessageInput<'_>> = (0..70_000u32)
        .map(|i| MessageInput {
            src: 3,
            uid: 200_000 - i,
            ..MessageInput::default()
        })
        .collect();
    m.append(&many);
    assert_eq!(m.find_row(3, 200_000), Some(51));
    assert_eq!(m.find_row(3, 130_001), Some(51 + 69_999));
    assert_eq!(m.find_row(3, 1), None);
    // Re-appended UID after a tombstone: the live row wins.
    m.tombstone(51).unwrap();
    m.append(&[MessageInput {
        src: 3,
        uid: 200_000,
        ..MessageInput::default()
    }]);
    assert_eq!(m.find_row(3, 200_000), Some(m.len() - 1));
    m.compact();
    assert_eq!(m.find_row(3, 200_000), Some(m.len() - 1));
    assert_eq!(m.find_row(1, 1049), Some(49));
    m.drop_uid_index();
    assert!(!m.has_uid_index());
    assert_eq!(m.find_row(1, 1049), Some(49));
}

#[test]
fn uid_index_identity_when_sorted() {
    let mut m = Model::new();
    let rows: Vec<MessageInput<'_>> = (0..1000u32)
        .map(|i| MessageInput {
            src: (i / 500) as u16,
            uid: i % 500 + 1,
            ..MessageInput::default()
        })
        .collect();
    m.append(&rows);
    let before = m.heap_bytes();
    m.build_uid_index();
    assert_eq!(m.heap_bytes(), before, "identity index allocates nothing");
    assert_eq!(m.find_row(1, 1), Some(500));
    m.append(&[MessageInput {
        src: 1,
        uid: 501,
        ..MessageInput::default()
    }]);
    assert_eq!(m.find_row(1, 501), Some(1000));
}

/// G6/G19: the fallible reload API (`try_*`) mirrors the infallible one and
/// reports errors instead of panicking or aborting.
#[test]
fn fallible_reload_api() {
    assert_eq!(
        Model::try_with_capacity(usize::MAX).err(),
        Some(ModelError::OutOfMemory)
    );
    let mut m = Model::try_with_capacity(8).unwrap();
    assert!(m.is_empty());
    assert_eq!(m.try_reserve(usize::MAX), Err(ModelError::OutOfMemory));
    m.try_reserve(1_000).unwrap();
    m.try_reserve_exact(10).unwrap();

    let a = m.dict_mut().try_push_domain("x.com").unwrap();
    assert_eq!(a, 1);
    let party = m.dict_mut().try_push_address("a@x.com", 0, 0, a).unwrap();
    let row = m
        .push_raw(RawRow {
            uid: 1,
            party,
            flags: Flags(Flags::HAS_ATTACHMENT),
            ..RawRow::default()
        })
        .unwrap();
    let mut s = AttachSummary::default();
    s.add(AttachKind::Pdf, 10);
    m.try_set_attachments(row, s).unwrap();
    assert_eq!(m.attachments(row), Some(&s));
    assert!(matches!(
        m.try_set_attachments(9, s),
        Err(ModelError::RowOutOfRange { .. })
    ));
    assert!(m.attachments(9).is_none());
    // An empty summary removes the entry, like `set_attachments`.
    m.try_set_attachments(row, AttachSummary::default())
        .unwrap();
    assert!(m.attachments(row).is_none());
}
