//! UID sets of the Trash move's commands (spec 07 section 5.1): the canonical form the client's guard accepts, and the
//! writer of the sets of a `COPYUID`.
//!
//! The canonical form is ascending, disjoint and not adjacent (`1:2`, never `1,2`), has no `*`, writes a range only
//! when it covers two or more UIDs (`5`, never `5:5`), uses numbers without sign or leading zero, covers at most 500
//! UIDs and is at most 8,192 bytes. The fake answers a set that is only *parseable* (`fetch::parse_set`) too, as a
//! real server would, but it records whether the set was canonical, and the oracle fails a client that sent one
//! that was not.

use super::fetch::canonical_number;

/// Most UIDs of one canonical set.
pub(crate) const MAX_SET_UIDS: u64 = 500;
/// Longest canonical set text, in bytes.
pub(crate) const MAX_SET_BYTES: usize = 8192;

/// One number of a canonical set: 1 to `u32::MAX`, no leading zero.
fn number(text: &str) -> Option<u32> {
    u32::try_from(canonical_number(text)?).ok()
}

/// The ranges of a canonical set, `None` when the text is not canonical (see the module text).
pub(crate) fn canonical(text: &str) -> Option<Vec<(u32, u32)>> {
    if text.is_empty() || text.len() > MAX_SET_BYTES {
        return None;
    }
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    let mut total = 0u64;
    let mut previous_hi: Option<u32> = None;
    for piece in text.split(',') {
        let (lo, hi) = match piece.split_once(':') {
            Some((a, b)) => {
                let (lo, hi) = (number(a)?, number(b)?);
                if lo >= hi {
                    return None;
                }
                (lo, hi)
            }
            None => {
                let n = number(piece)?;
                (n, n)
            }
        };
        if previous_hi.is_some_and(|p| lo <= p.saturating_add(1)) {
            return None;
        }
        total += u64::from(hi - lo) + 1;
        if total > MAX_SET_UIDS {
            return None;
        }
        previous_hi = Some(hi);
        ranges.push((lo, hi));
    }
    Some(ranges)
}

/// How many UIDs the ranges cover (saturating).
pub(crate) fn covered(ranges: &[(u32, u32)]) -> u64 {
    ranges
        .iter()
        .map(|(lo, hi)| u64::from(hi.saturating_sub(*lo)) + 1)
        .fold(0u64, u64::saturating_add)
}

/// Every UID of the ranges, ascending. The caller has checked `covered` against `MAX_SET_UIDS`.
pub(crate) fn expand(ranges: &[(u32, u32)]) -> Vec<u32> {
    ranges.iter().flat_map(|(lo, hi)| *lo..=*hi).collect()
}

/// The canonical text of ascending UIDs without repeats (`5,9:12`), empty for no UID.
pub(crate) fn format(uids: &[u32]) -> String {
    let mut out = String::new();
    let mut iter = uids.iter().copied().peekable();
    while let Some(first) = iter.next() {
        let mut last = first;
        while iter
            .next_if(|next| *next == last.saturating_add(1) && *next != last)
            .is_some()
        {
            last = last.saturating_add(1);
        }
        if !out.is_empty() {
            out.push(',');
        }
        if last == first {
            out.push_str(&first.to_string());
        } else {
            out.push_str(&format!("{first}:{last}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_sets_are_accepted_and_everything_else_is_not() {
        assert_eq!(canonical("5"), Some(vec![(5, 5)]));
        assert_eq!(canonical("5,9:12"), Some(vec![(5, 5), (9, 12)]));
        assert_eq!(canonical("1:500"), Some(vec![(1, 500)]));
        for bad in [
            "",
            "0",
            "01",
            "1,2",
            "5:5",
            "9:5",
            "1:*",
            "*",
            "2,1",
            "1,1",
            "1:3,3:5",
            "1:3,2",
            "1:3,4",
            "+1",
            "1,",
            ",1",
            "1:2:3",
            "a",
            "4294967296",
            "1:501",
            " 1",
        ] {
            assert_eq!(canonical(bad), None, "{bad:?}");
        }
        let long = (1..=400u32)
            .map(|n| (n * 2 + 1).to_string())
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(canonical(&long).map(|r| r.len()), Some(400));
        let over_text = format!("{},{}", "1".repeat(8200), 3);
        assert_eq!(canonical(&over_text), None);
        let over_count = (1..=501u32)
            .map(|n| (n * 2).to_string())
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(canonical(&over_count), None, "501 UIDs");
    }

    #[test]
    fn format_is_the_inverse_of_canonical_and_expand() {
        for uids in [
            vec![],
            vec![7],
            vec![1, 2, 3],
            vec![5, 9, 10, 11, 12, 40],
            vec![u32::MAX - 1, u32::MAX],
        ] {
            let text = format(&uids);
            if uids.is_empty() {
                assert_eq!(text, "");
                continue;
            }
            let ranges = canonical(&text).expect("a canonical text");
            assert_eq!(expand(&ranges), uids, "{text}");
            assert_eq!(covered(&ranges), uids.len() as u64);
        }
        assert_eq!(format(&[5, 9, 10, 11, 12]), "5,9:12");
    }
}
