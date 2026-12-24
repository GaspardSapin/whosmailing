//! The capability list of the server.

use std::collections::BTreeSet;

use async_imap::imap_proto::Capability as WireCapability;

/// Most capability items kept.
const MAX_ITEMS: usize = 128;
/// Longest capability item kept, in bytes.
const MAX_ITEM_BYTES: usize = 64;

/// Capabilities advertised by the server: at most 128 items of at most 64 ASCII bytes, uppercased, sorted,
/// deduplicated (spec 03 section 6.5). Extra items are dropped, never an error.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    items: Vec<String>,
}

impl Capabilities {
    /// Normalizes raw capability atoms: an item that is empty, longer than 64 bytes, not printable ASCII without
    /// spaces, or beyond the 128th distinct one is dropped; the rest is uppercased, sorted and deduplicated.
    pub(crate) fn from_items<I, S>(raw: I) -> Capabilities
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut kept = BTreeSet::new();
        for item in raw {
            let item = item.as_ref();
            let valid = !item.is_empty()
                && item.len() <= MAX_ITEM_BYTES
                && item.bytes().all(|b| b.is_ascii_graphic());
            if !valid {
                continue;
            }
            let upper = item.to_ascii_uppercase();
            if kept.len() >= MAX_ITEMS && !kept.contains(&upper) {
                continue;
            }
            kept.insert(upper);
        }
        Capabilities {
            items: kept.into_iter().collect(),
        }
    }

    /// The normalized items (uppercase, sorted).
    pub fn as_slice(&self) -> &[String] {
        &self.items
    }

    /// Whether the server advertised `name` (compared uppercased).
    pub fn contains(&self, name: &str) -> bool {
        let wanted = name.to_ascii_uppercase();
        self.items.binary_search(&wanted).is_ok()
    }
}

/// The text of a protocol-level capability: `IMAP4rev1`, `AUTH=<mechanism>` or the atom.
pub(crate) fn wire_text(capability: &WireCapability<'_>) -> String {
    match capability {
        WireCapability::Imap4rev1 => "IMAP4rev1".to_owned(),
        WireCapability::Auth(mechanism) => format!("AUTH={mechanism}"),
        WireCapability::Atom(atom) => atom.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    #[test]
    fn items_are_uppercased_sorted_and_deduplicated() {
        let caps = Capabilities::from_items([
            "IMAP4rev1",
            "x-gm-ext-1",
            "AUTH=XOAUTH2",
            "imap4REV1",
            "CONDSTORE",
        ]);
        assert_eq!(
            caps.as_slice(),
            ["AUTH=XOAUTH2", "CONDSTORE", "IMAP4REV1", "X-GM-EXT-1"]
        );
        assert!(caps.contains("condstore"));
        assert!(caps.contains("Auth=xoauth2"));
        assert!(!caps.contains("MOVE"));
    }

    #[test]
    fn invalid_items_are_dropped_not_errors() {
        let long = "A".repeat(MAX_ITEM_BYTES + 1);
        let ok = "B".repeat(MAX_ITEM_BYTES);
        let caps = Capabilities::from_items([
            "",
            "has space",
            "caf\u{e9}",
            "ctl\u{1}",
            long.as_str(),
            ok.as_str(),
            "MOVE",
        ]);
        assert_eq!(caps.as_slice(), [ok.as_str(), "MOVE"]);
    }

    #[test]
    fn at_most_128_distinct_items_are_kept() {
        let many: Vec<String> = (0..500).map(|i| format!("X-CAP-{i:03}")).collect();
        let caps = Capabilities::from_items(&many);
        assert_eq!(caps.as_slice().len(), MAX_ITEMS);
        // The first 128 received are the ones kept.
        assert!(caps.contains("X-CAP-000"));
        assert!(caps.contains("X-CAP-127"));
        assert!(!caps.contains("X-CAP-128"));
    }

    #[test]
    fn wire_capabilities_render_like_the_protocol_text() {
        assert_eq!(wire_text(&WireCapability::Imap4rev1), "IMAP4rev1");
        assert_eq!(
            wire_text(&WireCapability::Auth(Cow::Borrowed("XOAUTH2"))),
            "AUTH=XOAUTH2"
        );
        assert_eq!(
            wire_text(&WireCapability::Atom(Cow::Borrowed("MOVE"))),
            "MOVE"
        );
    }
}
