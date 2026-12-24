//! `UidSet` through the public API (spec 07 section 16, row `imap`, invariant I35): the canonical form of every
//! list, the merge of present integers only, the cardinality and text caps, every refused spelling of the grammar,
//! and proptests: decode(encode(x)) = x, a set never covers a UID outside the list, every single-byte mutation of a
//! set text is refused or is another canonical set, 501 UIDs refused.

use proptest::prelude::*;
use whosmailing_imap::{MAX_SET_BYTES, MAX_SET_UIDS, UidSet, UidSetError};

fn set(uids: &[u32]) -> UidSet {
    UidSet::from_sorted(uids).expect("a valid list")
}

#[test]
fn the_caps_are_the_spec_values() {
    assert_eq!(MAX_SET_UIDS, 500);
    assert_eq!(MAX_SET_BYTES, 8_192);
}

#[test]
fn canonical_text_table() {
    for (uids, text) in [
        (vec![1], "1"),
        (vec![1, 2], "1:2"),
        (vec![1, 3], "1,3"),
        (vec![1, 2, 3, 7, 9, 10], "1:3,7,9:10"),
        (vec![5, 9, 10, 11, 12, 40], "5,9:12,40"),
        (vec![u32::MAX], "4294967295"),
        (vec![u32::MAX - 1, u32::MAX], "4294967294:4294967295"),
    ] {
        let built = set(&uids);
        assert_eq!(built.to_text(), text);
        assert_eq!(UidSet::parse(text).as_ref(), Ok(&built));
        assert_eq!(built.len() as usize, uids.len());
        assert!(!built.is_empty());
        assert_eq!(built.iter().collect::<Vec<_>>(), uids);
    }
}

#[test]
fn a_range_never_covers_an_absent_uid() {
    let built = set(&[10, 12, 13, 15]);
    assert_eq!(built.to_text(), "10,12:13,15");
    for absent in [9, 11, 14, 16] {
        assert!(!built.contains(absent), "{absent}");
    }
}

#[test]
fn construction_errors() {
    assert_eq!(UidSet::from_sorted(&[]), Err(UidSetError::Empty));
    assert_eq!(UidSet::from_sorted(&[0]), Err(UidSetError::Zero));
    assert_eq!(UidSet::from_sorted(&[0, 1]), Err(UidSetError::Zero));
    assert_eq!(UidSet::from_sorted(&[2, 1]), Err(UidSetError::NotAscending));
    assert_eq!(UidSet::from_sorted(&[2, 2]), Err(UidSetError::NotAscending));
    let over: Vec<u32> = (1..=501).collect();
    assert_eq!(UidSet::from_sorted(&over), Err(UidSetError::TooMany));
    assert_eq!(UidSet::from_sorted(&over[..500]).map(|s| s.len()), Ok(500));
    // The cap is checked before the order: a long descending list is "too many", not a walk over it.
    let descending: Vec<u32> = (1..=501).rev().collect();
    assert_eq!(UidSet::from_sorted(&descending), Err(UidSetError::TooMany));
}

#[test]
fn every_refused_spelling() {
    let table: &[(&str, UidSetError)] = &[
        ("", UidSetError::Empty),
        ("*", UidSetError::Malformed),
        ("1:*", UidSetError::Malformed),
        ("*:5", UidSetError::Malformed),
        ("0", UidSetError::Zero),
        ("0:3", UidSetError::Zero),
        ("00", UidSetError::Malformed),
        ("01", UidSetError::Malformed),
        ("1:01", UidSetError::Malformed),
        ("+1", UidSetError::Malformed),
        ("-1", UidSetError::Malformed),
        ("1.0", UidSetError::Malformed),
        ("1e3", UidSetError::Malformed),
        ("0x10", UidSetError::Malformed),
        ("4294967296", UidSetError::Malformed),
        ("99999999999999999999", UidSetError::Malformed),
        (" 1", UidSetError::Malformed),
        ("1 ", UidSetError::Malformed),
        ("1, 3", UidSetError::Malformed),
        ("1,", UidSetError::Malformed),
        (",1", UidSetError::Malformed),
        ("1,,3", UidSetError::Malformed),
        ("1:", UidSetError::Malformed),
        (":1", UidSetError::Malformed),
        ("1::2", UidSetError::Malformed),
        ("1:2:3", UidSetError::Malformed),
        ("1\r\n", UidSetError::Malformed),
        ("1\0", UidSetError::Malformed),
        ("1\u{0663}", UidSetError::Malformed),
        ("3,1", UidSetError::NotAscending),
        ("3:1", UidSetError::NotAscending),
        ("1,1", UidSetError::NotAscending),
        ("1:5,5", UidSetError::NotAscending),
        ("1:5,3:9", UidSetError::NotAscending),
        ("1,2", UidSetError::NotCanonical),
        ("1:2,3", UidSetError::NotCanonical),
        ("1:2,3:4", UidSetError::NotCanonical),
        ("5:5", UidSetError::NotCanonical),
        ("1:501", UidSetError::TooMany),
        ("1:4294967295", UidSetError::TooMany),
    ];
    for (text, expected) in table {
        assert_eq!(UidSet::parse(text), Err(*expected), "{text:?}");
    }
}

#[test]
fn the_cardinality_cap_counts_width_not_elements() {
    assert!(UidSet::parse("1:500").is_ok());
    assert!(UidSet::parse("1:250,252:502").is_err());
    assert!(UidSet::parse("1:250,252:501").is_ok());
    let singles: String = (0..500)
        .map(|n| (n * 2 + 1).to_string())
        .collect::<Vec<_>>()
        .join(",");
    assert!(singles.len() <= MAX_SET_BYTES);
    assert_eq!(UidSet::parse(&singles).map(|s| s.len()), Ok(500));
    let plus_one = format!("{singles},1001");
    assert_eq!(UidSet::parse(&plus_one), Err(UidSetError::TooMany));
}

#[test]
fn the_text_cap_is_exact_and_checked_first() {
    let at_cap = "1,".repeat(MAX_SET_BYTES / 2);
    assert_eq!(at_cap.len(), MAX_SET_BYTES);
    // Over the cap by one byte: refused as too long, whatever the content.
    assert_eq!(
        UidSet::parse(&format!("{at_cap}1")),
        Err(UidSetError::TooLong)
    );
    // At the cap it is parsed (and refused for its content).
    assert_eq!(UidSet::parse(&at_cap), Err(UidSetError::NotAscending));
    assert_eq!(
        UidSet::parse(&"7".repeat(100_000)),
        Err(UidSetError::TooLong)
    );
}

fn sorted_uids() -> impl Strategy<Value = Vec<u32>> {
    prop::collection::btree_set(
        prop_oneof![1_u32..60, 1_u32..100_000, (u32::MAX - 700)..=u32::MAX],
        1..=500,
    )
    .prop_map(|s| s.into_iter().collect())
}

proptest! {
    #[test]
    fn decode_of_encode_is_the_list_and_covers_nothing_else(uids in sorted_uids()) {
        let built = UidSet::from_sorted(&uids).unwrap();
        let text = built.to_text();
        prop_assert!(text.len() <= MAX_SET_BYTES);
        let parsed = UidSet::parse(&text).unwrap();
        prop_assert_eq!(&parsed, &built);
        prop_assert_eq!(parsed.iter().collect::<Vec<_>>(), uids.clone());
        // Rank and membership agree with the list for every member and for the gaps around it.
        for (rank, &uid) in uids.iter().enumerate() {
            prop_assert!(parsed.contains(uid));
            prop_assert_eq!(parsed.position(uid), Some(rank));
            for near in [uid.wrapping_sub(1), uid.wrapping_add(1)] {
                prop_assert_eq!(parsed.contains(near), uids.binary_search(&near).is_ok());
            }
        }
    }

    #[test]
    fn a_list_over_the_cap_is_refused(extra in 1_usize..50, start in 1_u32..1_000_000) {
        let uids: Vec<u32> = (0..(MAX_SET_UIDS as usize + extra))
            .map(|n| start + n as u32 * 2)
            .collect();
        prop_assert_eq!(UidSet::from_sorted(&uids), Err(UidSetError::TooMany));
    }

    #[test]
    fn a_single_byte_mutation_is_refused_or_is_another_canonical_set(
        uids in sorted_uids(),
        at in any::<prop::sample::Index>(),
        byte in prop::sample::select(b"0123456789:,*+- \r\n\0x".to_vec()),
    ) {
        let mut bytes = UidSet::from_sorted(&uids).unwrap().to_text().into_bytes();
        let i = at.index(bytes.len());
        bytes[i] = byte;
        if let Ok(text) = String::from_utf8(bytes)
            && let Ok(other) = UidSet::parse(&text)
        {
            prop_assert_eq!(other.to_text(), text);
            prop_assert!(other.len() <= MAX_SET_UIDS);
        }
    }

    #[test]
    fn arbitrary_text_never_panics(text in ".{0,200}") {
        if let Ok(parsed) = UidSet::parse(&text) {
            prop_assert_eq!(parsed.to_text(), text);
        }
    }
}
