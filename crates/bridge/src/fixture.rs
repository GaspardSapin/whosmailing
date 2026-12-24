//! `contract_model()`: the deterministic data of the contract tests (spec 02-ui.md section 3.3).
//!
//! About 2,000 messages from an **integer-only** xorshift generator (no `f64`, no libm), so the
//! result is bit-identical on every target; parties are parsed through
//! `whosmailing_headers::first_address`, which exercises the canonicalization (IDN, IPv6 literal,
//! display names). It is not the demo: the demo uses `exp`/`powf`, bit-exact only per target.
//!
//! It contains: years 2011-2026, sent mail, unread mail, several label sets, attachments of the
//! four kinds, scanned and unscanned rows, an id-0 party, a sender without a name, a clean IDN
//! (`bücher.de`), a Cyrillic look-alike (`аpple.com`), an IDN-TLD host (`ısbank.com.tr`), a display
//! name holding another address, an `[ipv6]` host, an IPv4 literal host, a label with U+202E and
//! U+200B in its name and a 400-char label. Two mailboxes (`src` 0 and 1).

use whosmailing_headers::first_address;
use whosmailing_model::attach::{AttachKind, AttachSummary};
use whosmailing_model::dates::days_from_civil;
use whosmailing_model::{Flags, MessageInput, Model, PartyInput};

/// Number of messages in the contract model.
pub const CONTRACT_MESSAGES: usize = 2_000;

/// Hostile label: right-to-left override and zero-width space.
pub const HOSTILE_LABEL: &str = "Pay\u{202E}\u{200B}Pal";

/// The `From` headers of the parties, in popularity order (earlier = more messages). The special
/// cases are at the end; the first rounds of messages visit every party so none is missing.
const PARTIES: &[&str] = &[
    "Apple <store@apple.com>",
    "GitHub <noreply@github.com>",
    "Amazon <order-update@amazon.com>",
    "Apple News <news@news.apple.com>",
    "Alice Martin <alice@gmail.com>",
    "LinkedIn <jobs-listings@linkedin.com>",
    "Amazon UK <auto-confirm@amazon.co.uk>",
    "GitHub Notifications <notifications@github.com>",
    "BBC <newsletter@email.bbc.co.uk>",
    "Bob Durand <bob.durand@gmail.com>",
    "Spotify <no-reply@spotify.com>",
    "Netflix <info@mailer.netflix.com>",
    "Google <no-reply@accounts.google.com>",
    "Apple Support <support@apple.com>",
    "Carla <carla@outlook.com>",
    "<noreply@service.example.org>",
    "LinkedIn <messages-noreply@linkedin.com>",
    "B\u{fc}cher Verlag <info@b\u{fc}cher.de>",
    "Apple Support <support@\u{430}pple.com>",
    "\u{130}\u{15f} Bankas\u{131} <iletisim@\u{131}sbank.com.tr>",
    "\"support@apple.com\" <promo@evil.example>",
    "Dev <d@[IPv6:2001:db8::1]>",
    "Rack <r@[IPv6:2001:db8::2]>",
    "Probe <p@[192.0.2.1]>",
];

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
}

/// Builds the contract model (generation 0, deterministic).
pub fn contract_model() -> Model {
    let parties: Vec<_> = PARTIES
        .iter()
        .map(|h| first_address(h.as_bytes()).unwrap_or_else(|| panic!("fixture party {h:?}")))
        .collect();
    let addrs: Vec<String> = parties.iter().map(|a| a.addr()).collect();
    let long_label = "L".repeat(400);

    let mut model = Model::with_capacity(CONTRACT_MESSAGES);
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let n = parties.len() as u64;
    for i in 0..CONTRACT_MESSAGES {
        let r = rng.next();
        // Party: the first rounds visit everybody, then a skew toward the head of the list;
        // about 3 % of the messages have no party (id 0).
        let party = if i < 3 * parties.len() {
            Some(i % parties.len())
        } else if r % 100 < 3 {
            None
        } else {
            Some(((r >> 8) % n).min((r >> 24) % n) as usize)
        };
        let year = 2011
            + if i < 64 {
                (i % 16) as i64
            } else {
                ((r >> 40) % 16) as i64
            };
        let day = (days_from_civil(year, 1, 1) + ((r >> 48) % 365) as i64) as u32;
        let big = (r >> 16).is_multiple_of(97);
        let size = 2_000 + ((r >> 4) % 900_000) as u32 + if big { 20_000_000 } else { 0 };
        let mut flags = 0u16;
        if (r >> 20) % 10 < 7 {
            flags |= Flags::SEEN;
        }
        if (r >> 24).is_multiple_of(10) {
            flags |= Flags::SENT;
        }
        let attach_pick = (r >> 28) % 10;
        let mut summary = AttachSummary::default();
        match attach_pick {
            0..=3 => {
                let kind = AttachKind::ALL[attach_pick as usize];
                summary.add(kind, 10_000 + ((r >> 7) % 500_000) as u32);
                if attach_pick == 0 && (r >> 11).is_multiple_of(3) {
                    summary.add(AttachKind::Image, 4_096);
                }
                flags |= Flags::HAS_ATTACHMENT | Flags::ATTACH_SCANNED;
            }
            4 | 5 => flags |= Flags::ATTACH_SCANNED, // scanned, no attachment
            _ => {}                                  // not scanned
        }
        let labels: &[&str] = if i.is_multiple_of(97) {
            &[HOSTILE_LABEL]
        } else if i.is_multiple_of(131) {
            &[long_label.as_str()]
        } else {
            match (r >> 32) % 8 {
                0..=2 => &["\\Inbox"],
                3 => &["\\Inbox", "Receipts"],
                4 => &["Travel"],
                _ => &[],
            }
        };
        let src = u16::from((r >> 36).is_multiple_of(7));
        let input = MessageInput {
            src,
            uid: i as u32 + 1,
            gm_msgid: 0,
            size,
            day,
            flags: Flags(flags),
            labels,
            party: party.map(|p| PartyInput {
                addr: &addrs[p],
                name: &parties[p].name,
                host: &parties[p].domain,
                domain: parties[p].registrable(),
            }),
        };
        let rows = model.append(&[input]);
        if !summary.is_empty() {
            model
                .set_attachments(rows.start, summary)
                .expect("fixture row exists");
        }
    }
    model
}

#[cfg(test)]
mod tests {
    use super::*;
    use whosmailing_model::{Axis, Query};

    fn domains(m: &Model) -> Vec<String> {
        let q = Query {
            group_by: vec![Axis::Domain, Axis::Message],
            limit: 500,
            ..Query::default()
        };
        m.query_level(&q)
            .unwrap()
            .nodes
            .into_iter()
            .map(|n| n.label)
            .collect()
    }

    #[test]
    fn identical_on_two_runs() {
        let a = contract_model();
        let b = contract_model();
        assert_eq!(a.len(), CONTRACT_MESSAGES as u32);
        assert_eq!(a.stats(), b.stats());
        let q = Query {
            group_by: vec![Axis::Sender, Axis::Message],
            limit: 500,
            ..Query::default()
        };
        assert_eq!(
            a.query_level(&q).unwrap().nodes,
            b.query_level(&q).unwrap().nodes
        );
    }

    #[test]
    fn has_every_required_case() {
        let m = contract_model();
        let d = domains(&m);
        for want in [
            "apple.com",
            "xn--bcher-kva.de",
            "[ipv6]",
            "evil.example",
            "[192.0.2.1]",
            "example.org",
        ] {
            assert!(d.iter().any(|x| x == want), "missing domain {want}: {d:?}");
        }
        let cyr = whosmailing_headers::canonical_host("\u{430}pple.com").unwrap();
        assert!(d.contains(&cyr), "cyrillic look-alike missing");
        let tr = whosmailing_headers::canonical_host("\u{131}sbank.com.tr").unwrap();
        assert!(d.contains(&tr), "idn tld missing");

        let years = Query {
            group_by: vec![Axis::Year, Axis::Message],
            limit: 500,
            ..Query::default()
        };
        let ys: Vec<u32> = m
            .query_level(&years)
            .unwrap()
            .nodes
            .iter()
            .map(|n| n.key)
            .collect();
        for y in 2011..=2026 {
            assert!(ys.contains(&y), "year {y}");
        }
        let st = m.stats();
        assert!(st.unread > 0 && st.unread < st.live_rows);
        assert_eq!(st.sources, 2);
        assert!(st.label_sets >= 4);

        let labels = Query {
            group_by: vec![Axis::Label, Axis::Message],
            limit: 500,
            ..Query::default()
        };
        let ls: Vec<String> = m
            .query_level(&labels)
            .unwrap()
            .nodes
            .into_iter()
            .map(|n| n.label)
            .collect();
        assert!(ls.iter().any(|l| l == HOSTILE_LABEL));
        assert!(ls.iter().any(|l| l.chars().count() == 400));
        assert!(
            m.query_level(&Query {
                group_by: vec![Axis::Domain, Axis::Message],
                limit: 500,
                ..Query::default()
            })
            .unwrap()
            .nodes
            .len()
                > 10
        );

        let any_detail = m
            .node_detail(
                &Query {
                    group_by: vec![Axis::Domain, Axis::Message],
                    ..Query::default()
                },
                whosmailing_model::PathStep {
                    axis: Axis::Domain,
                    key: 1,
                },
            )
            .unwrap();
        let _ = any_detail;
    }

    #[test]
    fn four_attachment_kinds_present() {
        let m = contract_model();
        let q = Query {
            group_by: vec![Axis::Domain, Axis::Message],
            limit: 500,
            ..Query::default()
        };
        let top = m.query_level(&q).unwrap().nodes[0].key;
        let _ = top;
        let mut pdf = 0;
        let mut img = 0;
        let mut arc = 0;
        let mut oth = 0;
        for (_, s) in m.attachment_table().iter() {
            pdf += s.count[AttachKind::Pdf.index()] as u32;
            img += s.count[AttachKind::Image.index()] as u32;
            arc += s.count[AttachKind::Archive.index()] as u32;
            oth += s.count[AttachKind::Other.index()] as u32;
        }
        assert!(
            pdf > 0 && img > 0 && arc > 0 && oth > 0,
            "{pdf} {img} {arc} {oth}"
        );
    }

    #[test]
    fn id_zero_party_present() {
        let m = contract_model();
        let q = Query {
            group_by: vec![Axis::Sender, Axis::Message],
            limit: 500,
            ..Query::default()
        };
        let l = m.query_level(&q).unwrap();
        assert!(l.nodes.iter().any(|n| n.key == 0 && n.label.is_empty()));
    }
}
