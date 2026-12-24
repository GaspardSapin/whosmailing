//! Sanitizing of untrusted text (spec 02-ui.md section 3.2): every character for which
//! `whosmailing_headers::is_invisible_or_control` is true becomes U+FFFD, then the text is clipped.
//! That function is the one definition of "invisible" on the wire; there is no second list.
//!
//! Replace, not delete: tampering stays visible, and `Pay<ZWSP>Pal` is never merged with `PayPal`.

use whosmailing_headers::is_invisible_or_control;

/// Replacement for a control or invisible character.
pub const REPLACEMENT: char = '\u{FFFD}';
/// Ellipsis appended to a clipped text.
pub const ELLIPSIS: char = '\u{2026}';
/// Longest label, display label and sublabel, in `char`s (ellipsis included).
pub const MAX_LABEL_CHARS: usize = 256;
/// Longest error message, in `char`s (ellipsis included).
pub const MAX_MESSAGE_CHARS: usize = 512;

/// Replaces every control or invisible character by U+FFFD.
pub fn sanitize_text(s: &str) -> String {
    s.chars()
        .map(|c| {
            if is_invisible_or_control(c) {
                REPLACEMENT
            } else {
                c
            }
        })
        .collect()
}

/// Keeps at most `max_chars` `char`s, **ellipsis included**: a longer text keeps its first `max_chars - 1` chars and ends
/// with one `…`. Cuts on `char` boundaries only (never inside a UTF-8 sequence).
pub fn clip(s: &str, max_chars: usize) -> String {
    let mut it = s.char_indices();
    match it.nth(max_chars) {
        None => s.to_owned(), // at most `max_chars` chars
        Some(_) => {
            let keep = max_chars.saturating_sub(1);
            let end = s.char_indices().nth(keep).map_or(s.len(), |(i, _)| i);
            let mut out = String::with_capacity(end + ELLIPSIS.len_utf8());
            out.push_str(&s[..end]);
            if max_chars > 0 {
                out.push(ELLIPSIS);
            }
            out
        }
    }
}

/// Clips to `max_chars`, then sanitizes (the form used for labels and sublabels). Sanitizing maps one
/// `char` to one `char`, so the result equals "sanitize, then clip", but the cost is bounded by
/// `max_chars` whatever the length of the input (a crafted database can hold 1 MiB texts).
pub fn sanitize_clip(s: &str, max_chars: usize) -> String {
    sanitize_text(&clip(s, max_chars))
}

/// The first `max_chars` `char`s of `s`, without an ellipsis (a bound on the work done on a text,
/// not a display form). Costs `O(max_chars)`.
pub fn take_chars(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((end, _)) => &s[..end],
        None => s,
    }
}

/// Sanitizes an error message and clips it to [`MAX_MESSAGE_CHARS`].
pub fn sanitize_message(s: &str) -> String {
    sanitize_clip(s, MAX_MESSAGE_CHARS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_controls_and_invisibles() {
        let s = sanitize_text("Pay\u{200B}Pal\u{202E}x\u{0}\n");
        assert_eq!(s, "Pay\u{FFFD}Pal\u{FFFD}x\u{FFFD}\u{FFFD}");
        assert!(!s.chars().any(is_invisible_or_control));
    }

    #[test]
    fn plain_text_is_untouched() {
        assert_eq!(sanitize_text("Bücher é 日本 😀"), "Bücher é 日本 😀");
    }

    #[test]
    fn clip_then_sanitize_equals_sanitize_then_clip() {
        let s = format!("a\u{200B}b{}\u{202E}", "\u{e9}".repeat(300));
        for max in [0, 1, 2, 5, 256, 400] {
            assert_eq!(
                sanitize_clip(&s, max),
                clip(&sanitize_text(&s), max),
                "{max}"
            );
        }
    }

    #[test]
    fn take_chars_cuts_on_char_boundaries() {
        assert_eq!(take_chars("h\u{e9}llo", 2), "h\u{e9}");
        assert_eq!(take_chars("abc", 10), "abc");
        assert_eq!(take_chars("abc", 0), "");
    }

    #[test]
    fn clip_bounds() {
        let long = "é".repeat(400);
        let c = clip(&long, 256);
        assert_eq!(c.chars().count(), 256);
        assert!(c.ends_with(ELLIPSIS));
        assert_eq!(c.chars().filter(|&ch| ch == ELLIPSIS).count(), 1);
        let exact = "a".repeat(256);
        assert_eq!(clip(&exact, 256), exact);
        assert_eq!(clip("", 256), "");
        assert_eq!(clip("abc", 0), "");
        assert_eq!(clip("abc", 1), "…");
    }
}
