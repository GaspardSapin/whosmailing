//! Shared 50-row fixture with hand-computed answers (see the table below).
//!
//! | rows   | group | party                 | size | year | flags            | labels               |
//! |--------|-------|-----------------------|------|------|------------------|----------------------|
//! | 0..20  | A     | alice@mail.apple.com  | 1000 | 2019 | SEEN except 0..5 | Inbox+Receipts (<10) |
//! | 20..30 | B     | news@apple.com        |  500 | 2020 | unread           | Newsletters          |
//! | 30..40 | C     | bob@github.com        | 3000 | 2021 | SEEN             | Work (+Receipts <34) |
//! | 40..45 | D     | carol@gmail.com (sent)| 2000 | 2021 | SEEN+SENT        | none                 |
//! | 45..47 | E     | unknown (id 0)        |  100 | 2019 | unread           | none                 |
//! | 47..49 | F     | bob@github.com        | 9999 | 2021 | SPAM (excluded)  | none                 |
//! | 49     | G     | alice@mail.apple.com  | 7777 | 2019 | TRASH (excluded) | none                 |
//!
//! Attachments: row 0 = 1 PDF (300 B), row 1 = 2 images (400 B), row 30 = 1
//! archive (1000 B), row 2 = scanned without attachment.
#![allow(dead_code)]

use whosmailing_model::dates::first_day_of_year;
use whosmailing_model::*;

pub const Y2019: u32 = first_day_of_year(2019) as u32;
pub const Y2020: u32 = first_day_of_year(2020) as u32;
pub const Y2021: u32 = first_day_of_year(2021) as u32;

pub const ALICE: PartyInput<'static> = PartyInput {
    addr: "alice@mail.apple.com",
    name: "Alice Apple",
    host: "mail.apple.com",
    domain: "apple.com",
};
pub const NEWS: PartyInput<'static> = PartyInput {
    addr: "news@apple.com",
    name: "",
    host: "apple.com",
    domain: "apple.com",
};
pub const BOB: PartyInput<'static> = PartyInput {
    addr: "bob@github.com",
    name: "Bob",
    host: "github.com",
    domain: "github.com",
};
pub const CAROL: PartyInput<'static> = PartyInput {
    addr: "carol@gmail.com",
    name: "Carol",
    host: "gmail.com",
    domain: "gmail.com",
};

const INBOX_RECEIPTS: &[&str] = &["\\Inbox", "Receipts"];
const NEWSLETTERS: &[&str] = &["Newsletters"];
const WORK_RECEIPTS: &[&str] = &["Work", "Receipts"];
const WORK: &[&str] = &["Work"];
const NONE: &[&str] = &[];

fn msg(
    i: u32,
    party: Option<PartyInput<'static>>,
    size: u32,
    day: u32,
    flags: u16,
    labels: &'static [&'static str],
) -> MessageInput<'static> {
    MessageInput {
        src: (i % 2) as u16,
        uid: 1000 + i,
        gm_msgid: 0x1000 + u64::from(i),
        size,
        day,
        flags: Flags(flags),
        labels,
        party,
    }
}

/// Builds the 50-row fixture.
pub fn fixture() -> Model {
    let mut v = Vec::new();
    for i in 0..20 {
        let flags = if i < 5 { 0 } else { Flags::SEEN };
        let labels = if i < 10 { INBOX_RECEIPTS } else { NONE };
        v.push(msg(i, Some(ALICE), 1000, Y2019 + i, flags, labels));
    }
    for i in 20..30 {
        v.push(msg(i, Some(NEWS), 500, Y2020 + i, 0, NEWSLETTERS));
    }
    for i in 30..40 {
        let labels = if i < 34 { WORK_RECEIPTS } else { WORK };
        v.push(msg(i, Some(BOB), 3000, Y2021 + i, Flags::SEEN, labels));
    }
    for i in 40..45 {
        v.push(msg(
            i,
            Some(CAROL),
            2000,
            Y2021 + i,
            Flags::SEEN | Flags::SENT,
            NONE,
        ));
    }
    for i in 45..47 {
        v.push(msg(i, None, 100, Y2019 + i, 0, NONE));
    }
    for i in 47..49 {
        v.push(msg(i, Some(BOB), 9999, Y2021 + i, Flags::SPAM, NONE));
    }
    v.push(msg(49, Some(ALICE), 7777, Y2019 + 49, Flags::TRASH, NONE));

    let mut m = Model::new();
    assert_eq!(m.append(&v), 0..50);
    let mut pdf = AttachSummary::default();
    pdf.add(AttachKind::Pdf, 300);
    let mut img = AttachSummary::default();
    img.add(AttachKind::Image, 150);
    img.add(AttachKind::Image, 250);
    let mut arc = AttachSummary::default();
    arc.add(AttachKind::Archive, 1000);
    m.set_attachments(0, pdf).unwrap();
    m.set_attachments(1, img).unwrap();
    m.set_attachments(30, arc).unwrap();
    m.set_attachments(2, AttachSummary::default()).unwrap();
    m
}

/// Key of `label` on `axis`, panicking if absent (test helper).
pub fn key(m: &Model, axis: Axis, label: &str) -> u32 {
    m.resolve_key(axis, label)
        .unwrap_or_else(|| panic!("no key for {axis}={label}"))
}

/// A query grouping by `group_by` with every other field at its default.
pub fn q(group_by: &[Axis]) -> Query {
    Query {
        group_by: group_by.to_vec(),
        ..Query::default()
    }
}

/// `(label, count, bytes, unread)` of every node.
pub fn summary(r: &LevelResult) -> Vec<(String, u32, u64, u32)> {
    r.nodes
        .iter()
        .map(|n| (n.label.clone(), n.count, n.bytes, n.unread))
        .collect()
}

/// Owned `(label, count, bytes, unread)` tuple helper.
pub fn row(label: &str, count: u32, bytes: u64, unread: u32) -> (String, u32, u64, u32) {
    (label.to_owned(), count, bytes, unread)
}
