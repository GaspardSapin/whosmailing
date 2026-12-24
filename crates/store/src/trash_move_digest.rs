//! The digest of a trash plan (spec 07 section 7.3, v2) and the confirm code derived from it.
//!
//! Pure functions, no I/O. The digest is `SHA-256` over the domain tag `mailscan-purgatory-v2\0`, then every field of
//! the rule record (all integers big endian, strings as a `u16` byte length and the UTF-8 bytes), then for each
//! item that is not `Cancelled`, ascending by `(mailbox, uid)`: the UID (`u32`) and the `X-GM-MSGID` (`u64`). The
//! confirm code is the first 12 lower-case hex characters of the digest.
//!
//! The digest binds a confirmation to the record **and** the list (S7-7): it changes when any bit of any field
//! changes, and when an item is flipped, reordered, added or removed. It does not depend on item states other than
//! `Cancelled`, so verification (`Gone`, `Protected`) and moves (`Moved`) leave it unchanged and a resumed batch
//! still matches its code. It is an integrity check, not an authentication: a writer of the database can recompute it.

use sha2::{Digest, Sha256};

use crate::TrashMoveItem;

/// Domain-separation tag hashed first (spec 07 section 7.3).
const DIGEST_TAG: &[u8] = b"mailscan-purgatory-v2\0";
/// Length of the confirm code, in lower-case hex characters.
pub const CONFIRM_CODE_LEN: usize = 12;
/// Length of the digest as lower-case hex.
pub const DIGEST_HEX_LEN: usize = 64;
/// Digest size in bytes.
const DIGEST_BYTES: usize = 32;

/// One sample row of the record, as the digest sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DigestSample {
    /// Size in bytes.
    pub size: u64,
    /// Day (days since 1970).
    pub day: u32,
    /// The party's host is a look-alike.
    pub suspicious: bool,
    /// The party's display text.
    pub party: String,
}

/// The fields of the rule record the digest covers (spec 07 section 7.3), without the digest itself. The store does
/// not parse `rule_json` (it has no JSON dependency): the engine builds this from the record it read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DigestRecord {
    /// `accounts.id`.
    pub account_id: u32,
    /// `mailboxes.id` of All Mail.
    pub mailbox: u16,
    /// `UIDVALIDITY` at plan time.
    pub uidvalidity: u32,
    /// Items frozen.
    pub count: u32,
    /// Their total size in bytes.
    pub bytes: u64,
    /// First message day.
    pub first_day: u32,
    /// Last message day.
    pub last_day: u32,
    /// Last sync or scan at plan time; `None` hashes as 0.
    pub last_sync_at: Option<i64>,
    /// The axis of the selected node, as a fixed code.
    pub axis: u8,
    /// Starred mail is protected.
    pub protect_starred: bool,
    /// Drafts are protected.
    pub protect_drafts: bool,
    /// Starred messages left out.
    pub starred: u32,
    /// Drafts left out.
    pub drafts: u32,
    /// Sent messages left out.
    pub sent: u32,
    /// The node's display text.
    pub label: String,
    /// The sample rows, at most 255 are hashed.
    pub sample: Vec<DigestSample>,
}

/// Incremental form of [`digest_batch`], so that a stored batch can be hashed while it is streamed from the
/// database without being collected first.
pub(crate) struct DigestBuilder(Sha256);

fn put_str(h: &mut Sha256, text: &str) {
    h.update(u16::try_from(text.len()).unwrap_or(u16::MAX).to_be_bytes());
    h.update(text.as_bytes());
}

impl DigestBuilder {
    /// Starts a digest with the record's fields.
    pub(crate) fn new(r: &DigestRecord) -> Self {
        let mut h = Sha256::new();
        h.update(DIGEST_TAG);
        h.update(r.account_id.to_be_bytes());
        h.update(r.mailbox.to_be_bytes());
        h.update(r.uidvalidity.to_be_bytes());
        h.update(r.count.to_be_bytes());
        h.update(r.bytes.to_be_bytes());
        h.update(r.first_day.to_be_bytes());
        h.update(r.last_day.to_be_bytes());
        h.update(r.last_sync_at.unwrap_or(0).to_be_bytes());
        h.update([
            r.axis,
            u8::from(r.protect_starred),
            u8::from(r.protect_drafts),
        ]);
        h.update(r.starred.to_be_bytes());
        h.update(r.drafts.to_be_bytes());
        h.update(r.sent.to_be_bytes());
        put_str(&mut h, &r.label);
        let rows = &r.sample[..r.sample.len().min(usize::from(u8::MAX))];
        h.update([u8::try_from(rows.len()).unwrap_or(u8::MAX)]);
        for row in rows {
            h.update(row.size.to_be_bytes());
            h.update(row.day.to_be_bytes());
            h.update([u8::from(row.suspicious)]);
            put_str(&mut h, &row.party);
        }
        DigestBuilder(h)
    }

    /// Adds one item; the caller feeds them ascending by `(mailbox, uid)`.
    pub(crate) fn push(&mut self, uid: u32, gm_msgid: u64) {
        self.0.update(uid.to_be_bytes());
        self.0.update(gm_msgid.to_be_bytes());
    }

    /// The digest.
    pub(crate) fn finish(self) -> [u8; DIGEST_BYTES] {
        self.0.finalize().into()
    }
}

/// The digest of a plan (spec 07 section 7.3, v2).
///
/// Inputs: the record's fields and the items, which must be ascending by `(mailbox, uid)` and must not include
/// cancelled ones. Only `uid` and `gm_msgid` of each item are hashed. Output: the 32-byte digest.
pub fn digest_batch(record: &DigestRecord, items: &[TrashMoveItem]) -> [u8; DIGEST_BYTES] {
    let mut b = DigestBuilder::new(record);
    for it in items {
        b.push(it.uid, it.gm_msgid);
    }
    b.finish()
}

/// The 12-character confirm code of a digest: its first 12 lower-case hex characters.
pub fn confirm_code(digest: &[u8; DIGEST_BYTES]) -> String {
    let mut s = digest_to_hex(digest);
    s.truncate(CONFIRM_CODE_LEN);
    s
}

/// The digest as 64 lower-case hex characters (the `digest` field of `rule_json`).
pub fn digest_to_hex(digest: &[u8; DIGEST_BYTES]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(DIGEST_HEX_LEN);
    for &b in digest {
        s.push(char::from(HEX[usize::from(b >> 4)]));
        s.push(char::from(HEX[usize::from(b & 0x0f)]));
    }
    s
}

/// Parses 64 lower-case hex characters back into a digest. Output: `None` for any other text (wrong length,
/// upper case, a non-hex character), so a forged `rule_json` digest is refused rather than coerced.
pub fn digest_from_hex(text: &str) -> Option<[u8; DIGEST_BYTES]> {
    let bytes = text.as_bytes();
    if bytes.len() != DIGEST_HEX_LEN {
        return None;
    }
    let mut out = [0u8; DIGEST_BYTES];
    let (pairs, _) = bytes.as_chunks::<2>();
    for (slot, [hi, lo]) in out.iter_mut().zip(pairs) {
        *slot = (hex_value(*hi)? << 4) | hex_value(*lo)?;
    }
    Some(out)
}

/// Whether `text` is a well-formed confirm code: exactly 12 lower-case hex characters.
pub fn is_confirm_code(text: &str) -> bool {
    text.len() == CONFIRM_CODE_LEN && text.bytes().all(|b| hex_value(b).is_some())
}

/// Value of one lower-case hex digit.
fn hex_value(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(uid: u32, gm: u64) -> TrashMoveItem {
        TrashMoveItem {
            mailbox: 3,
            uid,
            gm_msgid: gm,
            size: 10,
        }
    }

    fn base() -> Vec<TrashMoveItem> {
        vec![item(1, 100), item(5, 500), item(9, u64::MAX)]
    }

    fn record() -> DigestRecord {
        DigestRecord {
            account_id: 1,
            mailbox: 3,
            uidvalidity: 42,
            count: 3,
            bytes: 1_000,
            first_day: 100,
            last_day: 200,
            last_sync_at: Some(1_700_000_000),
            axis: 2,
            protect_starred: true,
            protect_drafts: true,
            starred: 4,
            drafts: 5,
            sent: 6,
            label: "example.com".to_owned(),
            sample: vec![DigestSample {
                size: 50,
                day: 150,
                suspicious: false,
                party: "news@example.com".to_owned(),
            }],
        }
    }

    #[test]
    fn digest_is_deterministic_and_known() {
        let r = record();
        let a = digest_batch(&r, &base());
        assert_eq!(a, digest_batch(&r, &base()));
        // Pinned layout of section 7.3: a change must be deliberate.
        let mut h = Sha256::new();
        h.update(b"mailscan-purgatory-v2\0");
        h.update([0, 0, 0, 1, 0, 3, 0, 0, 0, 42, 0, 0, 0, 3]);
        h.update(1_000u64.to_be_bytes());
        h.update(100u32.to_be_bytes());
        h.update(200u32.to_be_bytes());
        h.update(1_700_000_000i64.to_be_bytes());
        h.update([2, 1, 1]);
        for n in [4u32, 5, 6] {
            h.update(n.to_be_bytes());
        }
        h.update(11u16.to_be_bytes());
        h.update(b"example.com");
        h.update([1]);
        h.update(50u64.to_be_bytes());
        h.update(150u32.to_be_bytes());
        h.update([0]);
        h.update(16u16.to_be_bytes());
        h.update(b"news@example.com");
        for (uid, gm) in [(1u32, 100u64), (5, 500), (9, u64::MAX)] {
            h.update(uid.to_be_bytes());
            h.update(gm.to_be_bytes());
        }
        let expected: [u8; 32] = h.finalize().into();
        assert_eq!(a, expected);
    }

    #[test]
    fn the_confirm_code_of_a_stored_draft_never_changes() {
        // Computed by the code that wrote the Drafts already in users' databases: a different value would refuse
        // their confirm code. Never update these constants.
        let d = digest_batch(&record(), &base());
        assert_eq!(
            digest_to_hex(&d),
            "c9879067db6d0b4f474b268709c0299a08fe4a67f7881411b1b40801ab7b27b1"
        );
        assert_eq!(confirm_code(&d), "c9879067db6d");
    }

    #[test]
    fn digest_reacts_to_every_record_field_and_to_the_list() {
        let a = digest_batch(&record(), &base());
        let mut variants: Vec<(&str, [u8; 32])> = Vec::new();
        let mut flip = |name: &'static str, f: &dyn Fn(&mut DigestRecord)| {
            let mut r = record();
            f(&mut r);
            variants.push((name, digest_batch(&r, &base())));
        };
        flip("account", &|r| r.account_id += 1);
        flip("mailbox", &|r| r.mailbox += 1);
        flip("uidvalidity", &|r| r.uidvalidity += 1);
        flip("count", &|r| r.count += 1);
        flip("bytes", &|r| r.bytes += 1);
        flip("first_day", &|r| r.first_day += 1);
        flip("last_day", &|r| r.last_day += 1);
        flip("last_sync_at", &|r| r.last_sync_at = None);
        flip("last_sync_at value", &|r| r.last_sync_at = Some(1));
        flip("axis", &|r| r.axis += 1);
        flip("protect_starred", &|r| r.protect_starred = false);
        flip("protect_drafts", &|r| r.protect_drafts = false);
        flip("starred", &|r| r.starred += 1);
        flip("drafts", &|r| r.drafts += 1);
        flip("sent", &|r| r.sent += 1);
        flip("label", &|r| r.label.push('x'));
        flip("sample removed", &|r| r.sample.clear());
        flip("sample size", &|r| r.sample[0].size += 1);
        flip("sample day", &|r| r.sample[0].day += 1);
        flip("sample suspicious", &|r| r.sample[0].suspicious = true);
        flip("sample party", &|r| r.sample[0].party.push('x'));
        let mut flipped = base();
        flipped[1].gm_msgid ^= 1;
        let mut uid_changed = base();
        uid_changed[1].uid = 6;
        let mut reordered = base();
        reordered.swap(0, 1);
        let mut added = base();
        added.push(item(10, 1));
        let removed = base()[..2].to_vec();
        for (name, list) in [
            ("flipped", flipped),
            ("uid", uid_changed),
            ("reordered", reordered),
            ("added", added),
            ("removed", removed),
        ] {
            variants.push((name, digest_batch(&record(), &list)));
        }
        for (name, v) in &variants {
            assert_ne!(*v, a, "{name} kept the digest");
        }
    }

    #[test]
    fn a_label_and_a_party_cannot_trade_bytes() {
        // The length prefixes keep ("ab", "c") apart from ("a", "bc").
        let mut one = record();
        one.label = "ab".to_owned();
        one.sample[0].party = "c".to_owned();
        let mut two = record();
        two.label = "a".to_owned();
        two.sample[0].party = "bc".to_owned();
        assert_ne!(digest_batch(&one, &base()), digest_batch(&two, &base()));
    }

    #[test]
    fn size_and_mailbox_field_of_items_are_not_hashed() {
        let a = digest_batch(&record(), &base());
        let mut other = base();
        for it in &mut other {
            it.size = 999;
            it.mailbox = 3;
        }
        assert_eq!(a, digest_batch(&record(), &other));
    }

    #[test]
    fn hex_round_trip_and_code() {
        let d = digest_batch(&record(), &base());
        let hex = digest_to_hex(&d);
        assert_eq!(hex.len(), DIGEST_HEX_LEN);
        assert!(
            hex.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        assert_eq!(digest_from_hex(&hex), Some(d));
        let code = confirm_code(&d);
        assert_eq!(code, hex[..CONFIRM_CODE_LEN]);
        assert!(is_confirm_code(&code));
    }

    #[test]
    fn malformed_hex_and_codes_are_refused() {
        let hex = digest_to_hex(&digest_batch(&record(), &base()));
        assert_eq!(digest_from_hex(&hex.to_uppercase()), None);
        assert_eq!(digest_from_hex(&hex[..63]), None);
        assert_eq!(digest_from_hex(&format!("{hex}0")), None);
        assert_eq!(digest_from_hex(&format!("{}g", &hex[..63])), None);
        assert_eq!(digest_from_hex(""), None);
        for bad in [
            "",
            "abc",
            "0123456789AB",
            "0123456789abc",
            "0123456789a",
            "0123456789ag",
            "0123456789 a",
        ] {
            assert!(!is_confirm_code(bad), "{bad:?}");
        }
        assert!(is_confirm_code("0123456789ab"));
    }

    #[test]
    fn empty_list_has_a_digest() {
        let d = digest_batch(&record(), &[]);
        assert_ne!(d, digest_batch(&record(), &base()));
    }
}
