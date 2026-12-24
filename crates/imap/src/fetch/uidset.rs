//! `UidSet`: the canonical, bounded UID set of the verification fetch and of `UID MOVE` (spec
//! `docs/specs/07-trash.md` section 6.2, invariant I35).
//!
//! The grammar is `element ("," element)*` with `element = n | lo ":" hi`, `lo < hi`; every number is decimal, at
//! least 1, without a leading zero and fits `u32`; the elements are strictly ascending and no two are adjacent
//! (`5,6` is written `5:6`); there is no `*`; at most [`MAX_SET_UIDS`] UIDs counted by width and [`MAX_SET_BYTES`]
//! bytes of text. The only constructors are [`UidSet::from_sorted`] (which merges only integers that are all in the
//! list it was given, so a range never covers a UID the caller did not hold) and [`UidSet::parse`] (the canonical
//! text and nothing else), so a set that exists is canonical.

/// Most UIDs one set may cover, counted by width (spec 07 D7, I35).
pub const MAX_SET_UIDS: u32 = 500;
/// Most bytes of the text of one set (spec 07 I35).
pub const MAX_SET_BYTES: usize = 8_192;

/// Why a UID set was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum UidSetError {
    /// No UID was given.
    #[error("empty UID set")]
    Empty,
    /// More than [`MAX_SET_UIDS`] UIDs.
    #[error("UID set too large")]
    TooMany,
    /// The UIDs are not strictly ascending.
    #[error("UIDs not strictly ascending")]
    NotAscending,
    /// A UID is zero.
    #[error("UID zero")]
    Zero,
    /// The text is not made of decimal numbers, `:` and `,` (a `*`, a sign, a space, a leading zero, a number
    /// above `u32::MAX`, an empty element).
    #[error("malformed UID set")]
    Malformed,
    /// The text is valid but not the canonical spelling (`1,2` for `1:2`, `5:5` for `5`).
    #[error("UID set is not canonical")]
    NotCanonical,
    /// The text is longer than [`MAX_SET_BYTES`].
    #[error("UID set text too long")]
    TooLong,
}

/// A canonical UID set: strictly ascending elements `n` or `lo:hi` (`lo < hi`), no two adjacent, no `*`, at most
/// [`MAX_SET_UIDS`] UIDs and [`MAX_SET_BYTES`] bytes of text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UidSet {
    /// Inclusive `(lo, hi)` elements in canonical order.
    elements: Vec<(u32, u32)>,
}

impl UidSet {
    /// Builds the canonical set of strictly ascending, deduplicated UIDs (each at least 1); only integers that are
    /// all present are merged into a range.
    ///
    /// Input: the UIDs. Output: the set. Errors: `Empty`, `TooMany` (more than 500), `NotAscending` (a UID is not
    /// above the one before it), `Zero`.
    pub fn from_sorted(uids: &[u32]) -> Result<UidSet, UidSetError> {
        if uids.is_empty() {
            return Err(UidSetError::Empty);
        }
        if uids.len() > MAX_SET_UIDS as usize {
            return Err(UidSetError::TooMany);
        }
        let mut elements: Vec<(u32, u32)> = Vec::new();
        let mut previous: Option<u32> = None;
        for &uid in uids {
            if uid == 0 {
                return Err(UidSetError::Zero);
            }
            match previous {
                Some(before) if uid <= before => return Err(UidSetError::NotAscending),
                Some(before) if before.checked_add(1) == Some(uid) => {
                    if let Some(last) = elements.last_mut() {
                        last.1 = uid;
                    }
                }
                _ => elements.push((uid, uid)),
            }
            previous = Some(uid);
        }
        Ok(UidSet { elements })
    }

    /// The number of UIDs covered, counted by width.
    pub fn len(&self) -> u32 {
        self.elements.iter().fold(0u32, |n, &(lo, hi)| {
            n.saturating_add(hi.saturating_sub(lo).saturating_add(1))
        })
    }

    /// Whether the set covers no UID (never true for a set built by [`UidSet::from_sorted`] or
    /// [`UidSet::parse`]).
    pub fn is_empty(&self) -> bool {
        self.elements.is_empty()
    }

    /// Whether `uid` is covered. A binary search over the elements.
    pub fn contains(&self, uid: u32) -> bool {
        self.position(uid).is_some()
    }

    /// The zero-based rank of `uid` among the covered UIDs in ascending order, `None` when it is not covered.
    pub fn position(&self, uid: u32) -> Option<usize> {
        let at = self.elements.partition_point(|&(_, hi)| hi < uid);
        let &(lo, hi) = self.elements.get(at)?;
        if uid < lo || uid > hi {
            return None;
        }
        let before: usize = self
            .elements
            .iter()
            .take(at)
            .map(|&(a, b)| (b - a) as usize + 1)
            .sum();
        Some(before + (uid - lo) as usize)
    }

    /// The covered UIDs in ascending order.
    pub fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.elements.iter().flat_map(|&(lo, hi)| lo..=hi)
    }

    /// The canonical text, such as `5,9:12,40`.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for (i, &(lo, hi)) in self.elements.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            if lo == hi {
                out.push_str(&lo.to_string());
            } else {
                out.push_str(&format!("{lo}:{hi}"));
            }
        }
        out
    }

    /// Parses the canonical text and nothing else (`1,2` where `1:2` is canonical is refused).
    ///
    /// Input: the text. Output: the set. Errors: `Empty`, `TooLong` (over 8,192 bytes), `Malformed` (a character
    /// outside digits, `:` and `,`, an empty element, a leading zero, a number above `u32::MAX`, a `*`), `Zero`,
    /// `NotAscending` (descending or overlapping elements, `hi < lo`), `NotCanonical` (adjacent elements, `n:n`),
    /// `TooMany` (more than 500 UIDs by width). Nothing is allocated before the text passed the length bound.
    pub fn parse(text: &str) -> Result<UidSet, UidSetError> {
        if text.is_empty() {
            return Err(UidSetError::Empty);
        }
        if text.len() > MAX_SET_BYTES {
            return Err(UidSetError::TooLong);
        }
        let mut elements: Vec<(u32, u32)> = Vec::new();
        let mut width: u64 = 0;
        for item in text.split(',') {
            let (lo, hi) = match item.split_once(':') {
                None => {
                    let n = parse_number(item)?;
                    (n, n)
                }
                Some((lo_text, hi_text)) => {
                    let lo = parse_number(lo_text)?;
                    let hi = parse_number(hi_text)?;
                    if lo > hi {
                        return Err(UidSetError::NotAscending);
                    }
                    if lo == hi {
                        return Err(UidSetError::NotCanonical);
                    }
                    (lo, hi)
                }
            };
            if let Some(&(_, before)) = elements.last() {
                if lo <= before {
                    return Err(UidSetError::NotAscending);
                }
                if u64::from(lo) == u64::from(before) + 1 {
                    return Err(UidSetError::NotCanonical);
                }
            }
            width += u64::from(hi) - u64::from(lo) + 1;
            if width > u64::from(MAX_SET_UIDS) {
                return Err(UidSetError::TooMany);
            }
            elements.push((lo, hi));
        }
        Ok(UidSet { elements })
    }
}

/// One decimal UID of the canonical text: digits only, at least 1, no leading zero, fits `u32`.
fn parse_number(text: &str) -> Result<u32, UidSetError> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return Err(UidSetError::Malformed);
    }
    if bytes.first() == Some(&b'0') {
        return Err(if bytes.len() == 1 {
            UidSetError::Zero
        } else {
            UidSetError::Malformed
        });
    }
    text.parse::<u32>().map_err(|_| UidSetError::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn set(uids: &[u32]) -> UidSet {
        UidSet::from_sorted(uids).unwrap()
    }

    #[test]
    fn canonical_text_of_known_lists() {
        for (uids, text) in [
            (&[5][..], "5"),
            (&[1, 2][..], "1:2"),
            (&[1, 2, 3][..], "1:3"),
            (&[5, 9, 10, 11, 12, 40][..], "5,9:12,40"),
            (&[1, 3, 5][..], "1,3,5"),
            (&[u32::MAX - 1, u32::MAX][..], "4294967294:4294967295"),
            (&[u32::MAX][..], "4294967295"),
        ] {
            let built = set(uids);
            assert_eq!(built.to_text(), text);
            assert_eq!(built.len() as usize, uids.len());
            assert_eq!(UidSet::parse(text).unwrap(), built, "{text}");
        }
    }

    #[test]
    fn a_range_is_made_only_of_present_integers() {
        // 1 and 3 are present, 2 is not: never `1:3`.
        assert_eq!(set(&[1, 3]).to_text(), "1,3");
        assert_eq!(set(&[1, 2, 4]).to_text(), "1:2,4");
    }

    #[test]
    fn from_sorted_errors() {
        assert_eq!(UidSet::from_sorted(&[]), Err(UidSetError::Empty));
        assert_eq!(UidSet::from_sorted(&[0]), Err(UidSetError::Zero));
        assert_eq!(UidSet::from_sorted(&[3, 0]), Err(UidSetError::Zero));
        assert_eq!(UidSet::from_sorted(&[3, 2]), Err(UidSetError::NotAscending));
        assert_eq!(UidSet::from_sorted(&[5, 5]), Err(UidSetError::NotAscending));
        assert_eq!(UidSet::from_sorted(&[5, 4]), Err(UidSetError::NotAscending));
        let many: Vec<u32> = (1..=501).collect();
        assert_eq!(UidSet::from_sorted(&many), Err(UidSetError::TooMany));
        // 500 is the cap, inclusive; a descending list over the cap is `TooMany` (the length is checked first).
        assert!(UidSet::from_sorted(&many[..500]).is_ok());
    }

    #[test]
    fn parse_accepts_only_the_canonical_text() {
        for text in ["5", "1:2", "5,9:12,40", "1,3,5", "4294967294:4294967295"] {
            assert_eq!(UidSet::parse(text).unwrap().to_text(), text);
        }
        let refused: [(&str, UidSetError); 24] = [
            ("", UidSetError::Empty),
            ("*", UidSetError::Malformed),
            ("1:*", UidSetError::Malformed),
            ("0", UidSetError::Zero),
            ("0:5", UidSetError::Zero),
            ("01", UidSetError::Malformed),
            ("1:05", UidSetError::Malformed),
            ("+1", UidSetError::Malformed),
            ("-1", UidSetError::Malformed),
            (" 1", UidSetError::Malformed),
            ("1 ", UidSetError::Malformed),
            ("1,", UidSetError::Malformed),
            (",1", UidSetError::Malformed),
            ("1,,3", UidSetError::Malformed),
            ("1:", UidSetError::Malformed),
            (":3", UidSetError::Malformed),
            ("1:2:3", UidSetError::Malformed),
            ("4294967296", UidSetError::Malformed),
            ("1,2", UidSetError::NotCanonical),
            ("1:2,3", UidSetError::NotCanonical),
            ("5:5", UidSetError::NotCanonical),
            ("5,3", UidSetError::NotAscending),
            ("5:3", UidSetError::NotAscending),
            ("1:5,3:8", UidSetError::NotAscending),
        ];
        for (text, expected) in refused {
            assert_eq!(UidSet::parse(text), Err(expected), "{text:?}");
        }
        assert_eq!(UidSet::parse("1,1"), Err(UidSetError::NotAscending));
        assert_eq!(UidSet::parse("1:1000"), Err(UidSetError::TooMany));
        assert_eq!(UidSet::parse("１"), Err(UidSetError::Malformed));
        assert_eq!(UidSet::parse("1\n"), Err(UidSetError::Malformed));
        assert_eq!(UidSet::parse("1\r\n2"), Err(UidSetError::Malformed));
    }

    #[test]
    fn the_cardinality_cap_is_by_width_and_inclusive() {
        assert!(UidSet::parse("1:500").is_ok());
        assert_eq!(UidSet::parse("1:501"), Err(UidSetError::TooMany));
        assert!(UidSet::parse("1:499,501").is_ok());
        assert_eq!(UidSet::parse("1:499,501,503"), Err(UidSetError::TooMany));
        // A hostile width must not overflow.
        assert_eq!(UidSet::parse("1:4294967295"), Err(UidSetError::TooMany));
    }

    #[test]
    fn the_text_cap_is_checked_before_any_parsing() {
        let long = "1,".repeat(MAX_SET_BYTES);
        assert_eq!(UidSet::parse(&long), Err(UidSetError::TooLong));
        let at_cap = "9".repeat(MAX_SET_BYTES);
        assert_eq!(UidSet::parse(&at_cap), Err(UidSetError::Malformed));
        assert_eq!(
            UidSet::parse(&"9".repeat(MAX_SET_BYTES + 1)),
            Err(UidSetError::TooLong)
        );
    }

    #[test]
    fn membership_and_rank() {
        let s = set(&[5, 9, 10, 11, 12, 40]);
        for (uid, rank) in [(5, 0), (9, 1), (10, 2), (12, 4), (40, 5)] {
            assert!(s.contains(uid));
            assert_eq!(s.position(uid), Some(rank), "{uid}");
        }
        for uid in [0, 1, 4, 6, 8, 13, 39, 41, u32::MAX] {
            assert!(!s.contains(uid), "{uid}");
            assert_eq!(s.position(uid), None);
        }
        assert_eq!(
            s.iter().collect::<Vec<_>>(),
            [5, 9, 10, 11, 12, 40],
            "iteration is ascending"
        );
    }

    fn sorted_uids() -> impl Strategy<Value = Vec<u32>> {
        // Dense and sparse draws, near the top of the space, so that ranges and singles both occur.
        prop::collection::btree_set(
            prop_oneof![1_u32..40, 1_u32..5000, (u32::MAX - 600)..=u32::MAX],
            1..=500,
        )
        .prop_map(|s| s.into_iter().collect())
    }

    proptest! {
        #[test]
        fn decode_of_encode_is_the_list_and_nothing_extra_is_covered(uids in sorted_uids()) {
            let built = UidSet::from_sorted(&uids).unwrap();
            let text = built.to_text();
            prop_assert!(text.len() <= MAX_SET_BYTES);
            let parsed = UidSet::parse(&text).unwrap();
            prop_assert_eq!(&parsed, &built);
            prop_assert_eq!(parsed.iter().collect::<Vec<_>>(), uids.clone());
            prop_assert_eq!(parsed.len() as usize, uids.len());
            // No covered UID outside the list (membership agrees with the list on a window around each UID).
            for &u in &uids {
                prop_assert!(parsed.contains(u));
                for near in [u.saturating_sub(1), u.saturating_add(1)] {
                    prop_assert_eq!(parsed.contains(near), uids.binary_search(&near).is_ok());
                }
            }
        }

        #[test]
        fn a_single_byte_mutation_is_refused_or_is_another_canonical_set(
            uids in sorted_uids(),
            at in any::<prop::sample::Index>(),
            byte in prop::sample::select(b"0123456789:,* -+\r\n".to_vec()),
        ) {
            let text = set(&uids).to_text();
            let mut bytes = text.into_bytes();
            let i = at.index(bytes.len());
            bytes[i] = byte;
            if let Ok(mutated) = String::from_utf8(bytes)
                && let Ok(other) = UidSet::parse(&mutated)
            {
                // Whatever is accepted is canonical: it prints back to the very same text.
                prop_assert_eq!(other.to_text(), mutated);
                prop_assert!(other.len() <= MAX_SET_UIDS);
            }
        }

        #[test]
        fn arbitrary_text_never_panics_and_accepted_text_is_canonical(text in "[0-9:,* \\-]{0,64}") {
            if let Ok(parsed) = UidSet::parse(&text) {
                prop_assert_eq!(parsed.to_text(), text);
            }
        }
    }
}
