//! Incremental persistence (several batches, new names, updates) equals a
//! one-shot save; deletes and tombstones survive a reload.

mod common;

use whosmailing_model::{
    AttachKind, AttachSummary, DemoConfig, Flags, MessageInput, Model, PartyInput, generate,
};
use whosmailing_store::Store;

const PARTIES: [(&str, &str, &str, &str); 5] = [
    (
        "alice@mail.example.com",
        "",
        "mail.example.com",
        "example.com",
    ),
    ("bob@example.com", "Bob", "example.com", "example.com"),
    (
        "news@news.shop.co.uk",
        "Shop News",
        "news.shop.co.uk",
        "shop.co.uk",
    ),
    ("carol@gmail.com", "Carol", "gmail.com", "gmail.com"),
    ("", "", "", ""),
];

/// Appends `n` messages with UIDs `first_uid..`, cycling through `parties` and
/// label combinations.
fn append(
    model: &mut Model,
    first_uid: u32,
    n: u32,
    parties: &[(&str, &str, &str, &str)],
    labels: &[&[&str]],
) {
    let msgs: Vec<MessageInput<'_>> = (0..n)
        .map(|i| {
            let (addr, name, host, domain) = parties[(i as usize) % parties.len()];
            MessageInput {
                src: 0,
                uid: first_uid + i,
                gm_msgid: 0x1600_0000_0000_0000 + u64::from(first_uid + i) * 7,
                size: 1_000 + i * 13,
                day: 19_000 + i % 700,
                flags: Flags(if i % 3 == 0 { Flags::SEEN } else { 0 }),
                labels: labels[(i as usize) % labels.len()],
                party: (!addr.is_empty()).then_some(PartyInput {
                    addr,
                    name,
                    host,
                    domain,
                }),
            }
        })
        .collect();
    model.append(&msgs);
}

fn build_batches() -> (Model, u32) {
    let mut model = Model::new();
    append(
        &mut model,
        1,
        300,
        &PARTIES,
        &[&[], &["\\Inbox"], &["Work", "\\Sent"]],
    );
    let first = model.len();
    // Batch 2: alice now has a display name (dirty log), new hosts and labels.
    let more = [
        (
            "alice@mail.example.com",
            "Alice",
            "mail.example.com",
            "example.com",
        ),
        ("dave@eu.corp.de", "Dave", "eu.corp.de", "corp.de"),
        ("erin@corp.de", "", "corp.de", "corp.de"),
    ];
    append(
        &mut model,
        301,
        200,
        &more,
        &[&["Travel"], &["Work", "Finance", "\\Inbox"]],
    );
    assert_eq!(model.dict().addr_name_dirty().len(), 1);
    (model, first)
}

#[test]
fn incremental_equals_one_shot() {
    let (mut model, first) = build_batches();

    // Incremental: batch 1 persisted before batch 2 existed is simulated by a
    // model truncated to batch 1 (same ids, as the pools are append-only).
    let mut batch1 = Model::new();
    append(
        &mut batch1,
        1,
        300,
        &PARTIES,
        &[&[], &["\\Inbox"], &["Work", "\\Sent"]],
    );
    let (_d1, p1) = common::temp_db("incremental.db");
    let mut inc = Store::open(&p1).unwrap();
    inc.persist_rows(&batch1, 0..first).unwrap();
    drop(inc);
    let mut inc = Store::open(&p1).unwrap();
    // The full model extends batch 1; only the new tail and the new name are written.
    let stats = inc.persist_rows(&model, first..model.len()).unwrap();
    assert_eq!(stats.rows, 200);

    let mut one = Store::open_in_memory().unwrap();
    one.save_model(&model).unwrap();

    let a = inc.load_model().unwrap();
    let b = one.load_model().unwrap();
    common::assert_same_data(&a, &b);
    common::assert_same_data(&model, &a);
    let alice = model
        .dict()
        .addresses()
        .lookup("alice@mail.example.com")
        .unwrap();
    assert_eq!(a.dict().names().get(a.dict().addr_name(alice)), "Alice");
    common::assert_same_levels(&model, &a);

    // Same thing with the dirty log drained: Model::eq then holds too.
    model.dict_mut().take_addr_name_dirty();
    assert_eq!(model, a);
}

#[test]
fn updates_are_persisted() {
    let mut model = generate(&DemoConfig {
        count: 5_000,
        seed: 5,
        ..DemoConfig::default()
    });
    let mut store = Store::open_in_memory().unwrap();
    store.save_model(&model).unwrap();

    // Flags, labels (new label → new pool entry and set), attachments added/removed.
    model.set_flags(10, Flags::FLAGGED, Flags::SEEN).unwrap();
    model
        .set_label_set(11, &["Brand new label", "\\Inbox"])
        .unwrap();
    let mut s = AttachSummary::default();
    s.add(AttachKind::Archive, 12_345);
    model.set_attachments(12, s).unwrap();
    let with_attach = (0..model.len())
        .find(|&r| model.attachments(r).is_some() && r != 12)
        .unwrap();
    model
        .set_attachments(with_attach, AttachSummary::default())
        .unwrap();
    store
        .persist_updates(&model, &[10, 11, 12, with_attach])
        .unwrap();

    let loaded = store.load_model().unwrap();
    common::assert_same_data(&model, &loaded);
    assert!(loaded.attachments(with_attach).is_none());
    assert_eq!(loaded.attachments(12), Some(&s));

    // Empty update list still persists new dictionary entries.
    let mut model = loaded;
    model.dict_mut().intern_label("Only in dictionary");
    store.persist_updates(&model, &[]).unwrap();
    assert_eq!(
        store.load_model().unwrap().dict().labels(),
        model.dict().labels()
    );
}

#[test]
fn delete_and_tombstones_survive_reload() {
    let mut model = generate(&DemoConfig {
        count: 3_000,
        seed: 9,
        ..DemoConfig::default()
    });
    let (_dir, path) = common::temp_db("delete.db");
    let mut store = Store::open(&path).unwrap();
    store.save_model(&model).unwrap();

    // Delete 100 messages server-side, including some with attachments.
    let doomed: Vec<u32> = (0..model.len()).step_by(30).collect();
    assert!(doomed.iter().any(|&r| model.attachments(r).is_some()));
    let keys: Vec<(u16, u32)> = doomed
        .iter()
        .map(|&r| {
            (
                model.columns().src()[r as usize],
                model.columns().uid()[r as usize],
            )
        })
        .collect();
    assert_eq!(store.delete_messages(&keys).unwrap(), 100);
    assert_eq!(store.delete_messages(&keys).unwrap(), 0, "idempotent");
    for &r in &doomed {
        model.tombstone(r).unwrap();
    }
    // A tombstoned row is never written back by later persists.
    store.save_model(&model).unwrap();
    assert_eq!(store.message_count().unwrap(), 2_900);
    model.compact();

    drop(store);
    let loaded = Store::open(&path).unwrap().load_model().unwrap();
    common::assert_same_data(&model, &loaded);
    common::assert_same_levels(&model, &loaded);
}
