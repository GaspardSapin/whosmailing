//! Stable pastel colors derived from text (spec 02 §6, which replaces spec 01 §3).
//!
//! `fnv1a64` over the lowercase UTF-8 bytes, a SplitMix64 finalizer, then `% 11` picks
//! one of the 11 fixed [`PALETTE`] entries. Every entry is light enough for the dark
//! tile ink [`TILE_INK`] to read on it (WCAG 4.5:1, checked by the tests).

/// A 24-bit color `0xRRGGBB`. Serializes as the string `"#rrggbb"`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct Color(pub u32);

/// The fixed palette, in index order (blue, teal, indigo, green, pink, salmon, lime,
/// orange, purple, sky, yellow). Sampled from the mock-up of the interface.
pub const PALETTE: [Color; 11] = [
    Color(0x7AA5F1), // 0 blue
    Color(0x75D0C0), // 1 teal
    Color(0x888FF0), // 2 indigo
    Color(0x76CF9E), // 3 green
    Color(0xDE7CB2), // 4 pink
    Color(0xE07B75), // 5 salmon
    Color(0xB3E25A), // 6 lime
    Color(0xE69750), // 7 orange
    Color(0xA491F3), // 8 purple
    Color(0x75D0E9), // 9 sky
    Color(0xECC04C), // 10 yellow
];

/// Number of palette entries (the modulus of [`palette_index`]).
const PALETTE_LEN: u64 = PALETTE.len() as u64;

/// Color of the "Others" bucket.
pub const OTHERS_COLOR: Color = Color(0xA8ADB7);

/// Color of id-0 placeholders (unknown address, domain, host, or "no label").
pub const UNKNOWN_COLOR: Color = Color(0x9298A3);

/// Ink of the text drawn on every tile, `others` and `unknown` included.
pub const TILE_INK: Color = Color(0x101420);

/// Alpha of [`TILE_INK`] for the second line of a tile label.
pub const TILE_INK_SECONDARY_ALPHA: f64 = 0.85;

impl Color {
    /// Builds a color from its red, green and blue channels.
    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self(((r as u32) << 16) | ((g as u32) << 8) | b as u32)
    }

    /// Returns the `(r, g, b)` channels.
    pub const fn rgb(self) -> (u8, u8, u8) {
        ((self.0 >> 16) as u8, (self.0 >> 8) as u8, self.0 as u8)
    }

    /// Formats as lowercase `#rrggbb`.
    pub fn to_hex(self) -> String {
        format!("#{:06x}", self.0 & 0x00FF_FFFF)
    }

    /// Parses `#rrggbb` (or `rrggbb`, any case).
    ///
    /// Output: `None` unless the input is exactly six hex digits after an optional `#`.
    pub fn from_hex(s: &str) -> Option<Self> {
        let h = s.strip_prefix('#').unwrap_or(s);
        if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        u32::from_str_radix(h, 16).ok().map(Color)
    }
}

impl core::fmt::Display for Color {
    /// Writes `#rrggbb`.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "#{:06x}", self.0 & 0x00FF_FFFF)
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for Color {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for Color {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = <std::borrow::Cow<'de, str> as serde::Deserialize>::deserialize(d)?;
        Color::from_hex(&s).ok_or_else(|| serde::de::Error::custom("expected a \"#rrggbb\" color"))
    }
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// FNV-1a 64 of the lowercase UTF-8 encoding of `text`, without allocating.
fn fnv1a64_lowercase(text: &str) -> u64 {
    let mut h = FNV_OFFSET;
    let mut buf = [0u8; 4];
    for c in text.chars() {
        for lc in c.to_lowercase() {
            for &b in lc.encode_utf8(&mut buf).as_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(FNV_PRIME);
            }
        }
    }
    h
}

/// SplitMix64 finalizer (spec §3 step 2).
const fn splitmix_finalize(mut h: u64) -> u64 {
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 31;
    h
}

/// Palette slot of a text: `splitmix_finalize(fnv1a64_lowercase(text)) % 11`.
///
/// Input: any text (lowercased internally, case-insensitive). Output: an index in `0..11`.
pub fn palette_index(text: &str) -> usize {
    (splitmix_finalize(fnv1a64_lowercase(text)) % PALETTE_LEN) as usize
}

/// Color of a text label: deterministic, case-insensitive, one of the [`PALETTE`] entries.
///
/// Used for `Year` and `Label` nodes (and by [`domain_color`]).
pub fn text_color(label: &str) -> Color {
    PALETTE[palette_index(label)]
}

/// Color of a registrable domain (same domain = same color everywhere).
///
/// Input: the registrable domain (e.g. `apple.com`). Output: same as [`text_color`].
/// Callers map id 0 (unknown) to [`UNKNOWN_COLOR`] instead of calling this.
pub fn domain_color(registrable: &str) -> Color {
    text_color(registrable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_vectors() {
        // (text, palette index, hex): spec 02 §6.
        let cases = [
            ("apple.com", 4, "#de7cb2"),
            ("github.com", 0, "#7aa5f1"),
            ("amazon.com", 9, "#75d0e9"),
            ("bbc.co.uk", 8, "#a491f3"),
            ("google.com", 7, "#e69750"),
            ("linkedin.com", 1, "#75d0c0"),
            ("microsoft.com", 3, "#76cf9e"),
            ("notifications.apple.com", 6, "#b3e25a"),
        ];
        for (text, index, hex) in cases {
            assert_eq!(palette_index(text), index, "{text}");
            assert_eq!(domain_color(text).to_hex(), hex, "{text}");
            assert_eq!(text_color(text).to_hex(), hex, "{text}");
        }
        // Index-only vectors: Punycode host, year and label nodes.
        for (text, index) in [
            ("xn--bcher-kva.de", 6),
            ("2019", 0),
            ("Inbox", 1),
            ("Receipts", 4),
        ] {
            assert_eq!(palette_index(text), index, "{text}");
            assert_eq!(text_color(text), PALETTE[index], "{text}");
        }
    }

    #[test]
    fn palette_values_and_special_colors() {
        let hexes: Vec<String> = PALETTE.iter().map(|c| c.to_hex()).collect();
        assert_eq!(
            hexes,
            [
                "#7aa5f1", "#75d0c0", "#888ff0", "#76cf9e", "#de7cb2", "#e07b75", "#b3e25a",
                "#e69750", "#a491f3", "#75d0e9", "#ecc04c",
            ]
        );
        assert_eq!(OTHERS_COLOR.to_hex(), "#a8adb7");
        assert_eq!(UNKNOWN_COLOR.to_hex(), "#9298a3");
        assert_eq!(TILE_INK.to_hex(), "#101420");
        assert_eq!(TILE_INK_SECONDARY_ALPHA, 0.85);
        // Empty text is a valid input (never panics) and stays inside the palette.
        assert!(PALETTE.contains(&text_color("")));
    }

    #[test]
    fn case_insensitive_and_hex_round_trip() {
        assert_eq!(domain_color("Apple.COM"), domain_color("apple.com"));
        assert_eq!(text_color("ÉCOLE"), text_color("école"));
        let c = Color(0x7aa5f1);
        assert_eq!(Color::from_hex(&c.to_hex()), Some(c));
        assert_eq!(Color::from_hex("7AA5F1"), Some(c));
        assert_eq!(Color::from_hex("#7aa5f"), None);
        assert_eq!(Color::from_hex("#7aa5fg"), None);
        assert_eq!(c.to_string(), "#7aa5f1");
        assert_eq!(Color::from_rgb(1, 2, 3).rgb(), (1, 2, 3));
    }

    #[test]
    fn distribution_is_even() {
        let mut hits = [0u32; 11];
        for i in 0..100_000 {
            hits[palette_index(&format!("d{i}.com"))] += 1;
        }
        for (i, &n) in hits.iter().enumerate() {
            assert!((8_900..=9_250).contains(&n), "index {i} got {n} hits");
        }
    }

    /// WCAG relative luminance of an sRGB color given as `0..=255` channels (`f64`).
    fn luminance(ch: [f64; 3]) -> f64 {
        let lin = |v: f64| {
            let v = v / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(ch[0]) + 0.7152 * lin(ch[1]) + 0.0722 * lin(ch[2])
    }

    fn channels(c: Color) -> [f64; 3] {
        let (r, g, b) = c.rgb();
        [f64::from(r), f64::from(g), f64::from(b)]
    }

    /// WCAG contrast ratio between two opaque luminances.
    fn ratio(a: f64, b: f64) -> f64 {
        let (hi, lo) = if a > b { (a, b) } else { (b, a) };
        (hi + 0.05) / (lo + 0.05)
    }

    /// Contrast of `ink` drawn at `alpha` over the opaque `background`. The blend is rounded
    /// to 8 bits per channel, as a canvas paints it (this is how the §6 table was computed).
    fn contrast_ratio(ink: Color, alpha: f64, background: Color) -> f64 {
        let (i, bg) = (channels(ink), channels(background));
        let blended = [0, 1, 2].map(|k| (i[k] * alpha + bg[k] * (1.0 - alpha)).round());
        ratio(luminance(blended), luminance(bg))
    }

    #[test]
    fn label_contrast_reaches_wcag_aa_on_all_13_backgrounds() {
        let backgrounds: Vec<Color> = PALETTE
            .iter()
            .copied()
            .chain([OTHERS_COLOR, UNKNOWN_COLOR])
            .collect();
        assert_eq!(backgrounds.len(), 13);
        for bg in backgrounds {
            let primary = contrast_ratio(TILE_INK, 1.0, bg);
            let secondary = contrast_ratio(TILE_INK, TILE_INK_SECONDARY_ALPHA, bg);
            assert!(primary >= 4.5, "{bg}: primary {primary:.2}");
            assert!(secondary >= 4.5, "{bg}: secondary {secondary:.2}");
        }
    }

    #[test]
    fn contrast_matches_the_spec_table() {
        // A sample of the §6 table (two decimals), to keep the helper honest.
        let rows = [
            (PALETTE[0], 7.42, 5.79),
            (PALETTE[6], 12.20, 8.74),
            (PALETTE[2], 6.33, 5.11),
            (OTHERS_COLOR, 8.16, 6.27),
            (UNKNOWN_COLOR, 6.34, 5.07),
        ];
        for (bg, primary, secondary) in rows {
            let p = contrast_ratio(TILE_INK, 1.0, bg);
            let s = contrast_ratio(TILE_INK, TILE_INK_SECONDARY_ALPHA, bg);
            assert!((p - primary).abs() < 0.015, "{bg}: {p:.3} vs {primary}");
            assert!((s - secondary).abs() < 0.015, "{bg}: {s:.3} vs {secondary}");
        }
    }
}
