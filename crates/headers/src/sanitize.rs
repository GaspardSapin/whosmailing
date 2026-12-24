//! Character classes for untrusted header text: what must never reach callers
//! (terminal escape injection, bidi reordering, invisible characters).
//!
//! IDNA mapping lives in `domain.rs`, mixed-script and confusable detection in
//! `spoof.rs`; this module only classifies single characters.

use crate::cf_table::CF_RANGES;
use core::cmp::Ordering;

/// Bidirectional controls (`Cf`): LRM, RLM, ALM, the embedding/override block
/// U+202A..=U+202E and the isolates U+2066..=U+2069.
#[inline]
pub(crate) fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

/// Zero-width and invisible format characters: ZWSP, ZWNJ, ZWJ (U+200B..=U+200D),
/// word joiner, BOM / ZWNBSP and the soft hyphen.
#[inline]
pub(crate) fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}' | '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FEFF}'
    )
}

/// Bidi controls and invisible characters: dropped from display names,
/// rejected in addresses. This is the original, narrow set; see
/// [`is_invisible_or_control`] for the full policy.
#[inline]
pub(crate) fn is_spoofing_format(c: char) -> bool {
    is_bidi_control(c) || is_invisible(c)
}

/// Default-ignorable and format characters beyond [`is_spoofing_format`] that
/// render as nothing (or hide text) and are not whitespace: combining grapheme
/// joiner, Hangul fillers, Khmer inherent vowels, Mongolian variation selectors
/// and vowel separator, invisible math operators (U+2061..=U+2065), deprecated
/// format characters (U+206A..=U+206F), halfwidth and fullwidth fillers,
/// interlinear annotations, shorthand and musical format controls, tag
/// characters, **every other General_Category=Cf character** (see
/// [`is_format`]) and the reserved default-ignorable ranges.
///
/// U+2028 / U+2029 are not listed: they are whitespace (see
/// [`is_invisible_or_control`]).
#[inline]
fn is_extra_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{034F}'
            | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{2061}'..='\u{2065}'
            | '\u{206A}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FFA0}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E007F}'
    ) || is_format(c)
        || is_reserved_default_ignorable(c)
}

/// `true` for every code point of General_Category=Cf (format), Unicode 16:
/// the Arabic prepended concatenation marks (U+0600..=U+0605, U+06DD, U+070F,
/// U+0890/U+0891, U+08E2), Kaithi number signs, Egyptian hieroglyph format
/// controls, shorthand and musical format controls, tag characters and the
/// bidi, zero-width and invisible characters listed above. Binary search over
/// the generated [`CF_RANGES`] table (`tools/gen_cf_table.py`); the Cf set is
/// identical in Unicode 17 and 18.
#[inline]
pub(crate) fn is_format(c: char) -> bool {
    // U+00AD, the soft hyphen, is the first Cf code point.
    if c < '\u{00AD}' {
        return false;
    }
    CF_RANGES
        .binary_search_by(|&(first, last)| {
            if last < c {
                Ordering::Less
            } else if first > c {
                Ordering::Greater
            } else {
                Ordering::Equal
            }
        })
        .is_ok()
}

/// Unassigned code points that Unicode permanently reserves as
/// Default_Ignorable_Code_Point, so they would be invisible whatever they get
/// assigned to: U+FFF0..=U+FFF8 and U+E0080..=U+E0FFF. The variation
/// selectors U+E0100..=U+E01EF inside that range are left out here: they are
/// context-dependent (see [`is_variation_selector`]).
#[inline]
fn is_reserved_default_ignorable(c: char) -> bool {
    matches!(
        c,
        '\u{FFF0}'..='\u{FFF8}' | '\u{E0080}'..='\u{E00FF}' | '\u{E01F0}'..='\u{E0FFF}'
    )
}

/// Characters removed from display names: everything invisible that is not
/// whitespace or a control (those collapse to a space in names).
#[inline]
pub(crate) fn is_name_invisible(c: char) -> bool {
    is_spoofing_format(c) || is_extra_invisible(c)
}

/// Variation selectors: U+FE00..=U+FE0F and U+E0100..=U+E01EF. They are
/// invisible and let two hosts look identical, but they legitimately select
/// emoji and ideographic forms in display names, so they are only rejected in
/// local parts and hosts.
#[inline]
fn is_variation_selector(c: char) -> bool {
    matches!(c, '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}

/// `true` for a control character or an invisible, direction-changing or
/// line-breaking format character that must never reach a terminal or a UI
/// unescaped. This is the single shared definition of that class.
///
/// Other crates (the CLI, the future UI bridge) must use this function instead
/// of keeping their own character list (SECURITY.md G16).
///
/// Covered: every C0 control (`\n`, `\t` and ESC included), DEL, every C1
/// control, **every General_Category=Cf (format) code point** (bidi marks,
/// embeddings, overrides and isolates, zero-width characters with ZWNJ and ZWJ,
/// the soft hyphen, the BOM, invisible operators and the rest of
/// U+2060..=U+206F, interlinear annotations, Arabic prepended concatenation
/// marks such as U+0600..=U+0605, U+06DD, U+070F, U+0890/U+0891 and U+08E2,
/// Kaithi number signs U+110BD/U+110CD, Egyptian hieroglyph format controls
/// U+13430..=U+1343F, shorthand and musical format controls, tag characters),
/// the combining grapheme joiner, the Hangul, halfwidth Hangul and Khmer
/// fillers, Mongolian variation selectors (U+180B..=U+180F), U+2028 and
/// U+2029, and the reserved default-ignorable ranges U+FFF0..=U+FFF8 and
/// U+E0080..=U+E0FFF (variation selectors excepted).
///
/// Not covered, on purpose: the emoji and ideographic variation selectors
/// (U+FE00..=U+FE0F, U+E0100..=U+E01EF; the address checks reject them in
/// local parts and hosts, names keep them so emoji render) and non-ASCII
/// spaces such as U+00A0 (a visible gap; names normalize them to a regular
/// space, local parts and hosts reject them).
#[inline]
pub fn is_invisible_or_control(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_control();
    }
    c.is_control() || is_name_invisible(c) || matches!(c, '\u{2028}' | '\u{2029}')
}

/// `true` when `c` may not appear in a local part or host: the full
/// [`is_invisible_or_control`] class, variation selectors, and any non-ASCII
/// whitespace (U+00A0, U+2000..=U+200A, U+202F, U+205F, U+3000, ...).
#[inline]
fn is_unsafe_in_address(c: char) -> bool {
    is_invisible_or_control(c) || is_variation_selector(c) || (!c.is_ascii() && c.is_whitespace())
}

/// `true` when `text` holds a character that is not allowed in a local part
/// or host (see [`is_unsafe_in_address`]). ASCII text takes a byte-wise fast
/// path.
#[inline]
pub(crate) fn has_unsafe_char(text: &str) -> bool {
    if text.is_ascii() {
        text.bytes().any(|b| b < 0x20 || b == 0x7F)
    } else {
        text.chars().any(is_unsafe_in_address)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes() {
        for c in [
            '\u{061C}', '\u{200E}', '\u{200F}', '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}',
            '\u{202E}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
        ] {
            assert!(is_bidi_control(c), "{c:?}");
            assert!(is_spoofing_format(c), "{c:?}");
        }
        for c in [
            '\u{00AD}', '\u{200B}', '\u{200C}', '\u{200D}', '\u{2060}', '\u{FEFF}',
        ] {
            assert!(is_invisible(c), "{c:?}");
            assert!(is_spoofing_format(c), "{c:?}");
        }
        for c in [
            'a', ' ', 'é', 'Ж', '\u{2010}', '\u{200A}', '\u{2065}', '\u{202F}',
        ] {
            assert!(!is_spoofing_format(c), "{c:?}");
        }
    }

    #[test]
    fn unsafe_detection() {
        for text in [
            "a\u{1b}b",
            "a\u{7}",
            "\u{0}",
            "a\u{7f}",
            "a\u{85}",
            "a\u{9f}",
            "é\u{1b}",
            "x\u{202e}y",
            "x\u{200b}",
            "\u{feff}x",
            "a\tb",
        ] {
            assert!(has_unsafe_char(text), "{text:?}");
        }
        for text in [
            "",
            "abc.example.com",
            "bücher.de",
            "аpple.com",
            "[IPv6:::1]",
        ] {
            assert!(!has_unsafe_char(text), "{text:?}");
        }
    }

    #[test]
    fn wide_policy() {
        for c in [
            '\u{034F}',
            '\u{115F}',
            '\u{1160}',
            '\u{180E}',
            '\u{2028}',
            '\u{2029}',
            '\u{2061}',
            '\u{2064}',
            '\u{206A}',
            '\u{206F}',
            '\u{3164}',
            '\u{FFA0}',
            '\u{FFF9}',
            '\u{FFFB}',
            '\u{E0000}',
            '\u{E0041}',
            '\u{E007F}',
            '\u{1b}',
            '\u{85}',
        ] {
            assert!(is_invisible_or_control(c), "{c:?}");
            assert!(is_unsafe_in_address(c), "{c:?}");
        }
        // Context-dependent: not in the shared class, but rejected in addresses.
        for c in [
            '\u{FE00}',
            '\u{FE0F}',
            '\u{E0100}',
            '\u{00A0}',
            '\u{3000}',
            '\u{202F}',
        ] {
            assert!(!is_invisible_or_control(c), "{c:?}");
            assert!(is_unsafe_in_address(c), "{c:?}");
            assert!(has_unsafe_char(&format!("a{c}b")), "{c:?}");
        }
        for c in ['a', ' ', 'é', '\u{2764}', '\u{1F600}'] {
            assert!(!is_invisible_or_control(c), "{c:?}");
        }
        // Names keep variation selectors and collapse spaces instead of removing them.
        assert!(!is_name_invisible('\u{FE0F}'));
        assert!(!is_name_invisible('\u{2028}'));
        assert!(is_name_invisible('\u{E0041}'));
    }

    #[test]
    fn cf_table_is_sorted_and_disjoint() {
        let mut previous_last = None;
        for &(first, last) in CF_RANGES {
            assert!(first <= last, "{first:?}..{last:?}");
            if let Some(prev) = previous_last {
                // Strictly after the previous range, with a gap (adjacent ranges are merged).
                assert!(
                    u32::from(first) > u32::from(prev) + 1,
                    "{prev:?} / {first:?}"
                );
            }
            previous_last = Some(last);
        }
        assert_eq!(CF_RANGES.first().map(|r| r.0), Some('\u{00AD}'));
    }

    #[test]
    fn every_cf_code_point_is_in_the_class() {
        for &(first, last) in CF_RANGES {
            for code in u32::from(first)..=u32::from(last) {
                let c = char::from_u32(code).expect("Cf ranges hold no surrogates");
                assert!(is_format(c), "{c:?}");
                assert!(is_invisible_or_control(c), "{c:?}");
                assert!(is_name_invisible(c), "{c:?}");
                assert!(is_unsafe_in_address(c), "{c:?}");
            }
        }
    }

    #[test]
    fn named_cf_examples_and_range_edges() {
        for c in [
            '\u{0600}',
            '\u{0605}',
            '\u{06DD}',
            '\u{070F}',
            '\u{0890}',
            '\u{0891}',
            '\u{08E2}',
            '\u{110BD}',
            '\u{110CD}',
            '\u{13430}',
            '\u{1343F}',
            '\u{1BCA0}',
            '\u{1BCA3}',
            '\u{1D173}',
            '\u{1D17A}',
            '\u{E0001}',
            '\u{E0020}',
            '\u{E007F}',
        ] {
            assert!(is_format(c), "{c:?}");
            assert!(is_invisible_or_control(c), "{c:?}");
            assert!(has_unsafe_char(&format!("x{c}.com")), "{c:?}");
        }
        // Just outside the ranges (neighbours of Cf code points that are not Cf themselves).
        for c in [
            '\u{00AC}',
            '\u{0606}',
            '\u{06DC}',
            '\u{06DE}',
            '\u{0710}',
            '\u{088F}',
            '\u{0892}',
            '\u{08E1}',
            '\u{110BC}',
            '\u{110BE}',
            '\u{1342F}',
            '\u{13440}',
            '\u{1BC9F}',
            '\u{1BCA4}',
            '\u{1D172}',
            '\u{1D17B}',
            '\u{E0000}',
            '\u{E001F}',
        ] {
            assert!(!is_format(c), "{c:?}");
        }
        // Letters and digits of many scripts are never in the class.
        for c in ['a', 'Z', '0', 'é', 'Ж', '日', 'ا', '٣', '\u{1F600}'] {
            assert!(!is_format(c) && !is_invisible_or_control(c), "{c:?}");
        }
    }

    #[test]
    fn reserved_default_ignorables_but_not_variation_selectors() {
        for c in [
            '\u{FFF0}',
            '\u{FFF8}',
            '\u{E0080}',
            '\u{E00FF}',
            '\u{E01F0}',
            '\u{E0FFF}',
        ] {
            assert!(is_invisible_or_control(c), "{c:?}");
        }
        for c in [
            '\u{FFEF}',
            '\u{FFFC}',
            '\u{E0100}',
            '\u{E01EF}',
            '\u{E1000}',
        ] {
            assert!(!is_invisible_or_control(c), "{c:?}");
        }
    }

    #[test]
    fn ascii_fast_path_matches_the_general_rule() {
        for code in 0u8..=0x7F {
            let c = char::from(code);
            assert_eq!(
                is_invisible_or_control(c),
                code < 0x20 || code == 0x7F,
                "{c:?}"
            );
        }
    }
}
