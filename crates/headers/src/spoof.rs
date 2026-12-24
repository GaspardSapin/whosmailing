//! Spoofing heuristics for hosts and display names (SECURITY.md G3).
//!
//! Both checks only flag: nothing here rejects an address or edits a name. The
//! caller (model, UI) decides how to show the flag.

use crate::domain::{canonical_host, has_ace_label};
use std::borrow::Cow;
use unicode_normalization::UnicodeNormalization;
use unicode_security::mixed_script::AugmentedScriptSet;
use unicode_security::{RestrictionLevel, RestrictionLevelDetection, skeleton};

/// Strictest restriction level a label may have before it is flagged.
///
/// UTS 39 offers Moderately Restrictive (Highly Restrictive plus Latin mixed
/// with one other Recommended script, Cyrillic and Greek excepted) and Highly
/// Restrictive (one script, or Latin with Han+Hiragana+Katakana, Han+Bopomofo
/// or Han+Hangul). Highly Restrictive is chosen: a host label that mixes Latin
/// with Arabic, Thai, Armenian... has no common legitimate use, and the cost of
/// a false positive is one badge in the UI, while Moderately Restrictive would
/// let `appleالعربية`-style labels through. The Latin+Cyrillic and Latin+Greek
/// homoglyph mixes, the case that matters most, fail at both levels.
const MAX_LEVEL: RestrictionLevel = RestrictionLevel::HighlyRestrictive;

/// `true` when `host` may be a look-alike of another host and a UI should warn.
///
/// Accepts the Unicode or the Punycode spelling (`xn--` labels are decoded
/// first). Each label is judged on its own, like browsers do, and flagged when:
///
/// - it is not Highly Restrictive in the UTS 39 sense: it mixes scripts
///   (Cyrillic `а` inside a Latin word, Latin + Greek, ...) or holds a
///   character outside the General Security Profile (emoji, symbols), or
/// - it holds a character of a non-Latin script (Cyrillic, Greek, ...) and its
///   UTS 39 skeleton is entirely ASCII, which catches a whole label written
///   with look-alike letters of one other script (an all-Cyrillic
///   `раураl`-style spelling of a Latin word). A Latin label is never flagged
///   by this rule: `cœur.fr`, `æble.dk` or `straße.de` can have an ASCII
///   skeleton (`œ` maps to `oe`) but cannot be a whole-script look-alike, or
/// - it holds a Latin non-ASCII character that stands in for one ASCII letter:
///   its skeleton is a single ASCII character (`ı`, `ɩ`, `ƒ`, `þ`, `ɣ`, `ʋ`:
///   `gıthub.com`) or it is `ʒ` or `ɍ`. Two-letter skeletons (`œ`, `æ`) and
///   non-ASCII ones (`ß`, `é`) are not flagged, or
/// - the host is not valid IDNA at all (a malformed `xn--` label): fail closed.
///
/// The single-letter rule skips the national letters of a few ccTLDs (`ı` under
/// `tr` and `az`, `þ` and `ð` under `is`, judged by the last label), see
/// `NATIVE_LETTERS`; generic TLDs stay conservative.
///
/// ASCII-only hosts, IP literals and the empty host are never flagged: ASCII
/// look-alikes such as `paypa1.com` or `rn` for `m` are not detected.
///
/// ```
/// use whosmailing_headers::is_suspicious_host;
/// assert!(is_suspicious_host("\u{0430}pple.com")); // Cyrillic a + Latin pple
/// assert!(is_suspicious_host("xn--pple-43d.com")); // same host, Punycode
/// assert!(!is_suspicious_host("apple.com"));
/// assert!(!is_suspicious_host("b\u{00fc}cher.de"));
/// ```
pub fn is_suspicious_host(host: &str) -> bool {
    let host = host.trim().trim_end_matches('.');
    if host.starts_with('[') || (host.is_ascii() && !has_ace_label(host)) {
        return false;
    }
    let (unicode, result) = idna::domain_to_unicode(host);
    if result.is_err() {
        return true;
    }
    let exempt = native_letters(unicode.rsplit('.').next().unwrap_or_default());
    unicode
        .split('.')
        .any(|label| label_is_suspicious(label, exempt))
}

/// Per-TLD exemption table for the single-letter look-alike rule only: letters
/// that are ordinary members of the national alphabet of the country whose
/// ccTLD it is, so they are not counted under that TLD. Keyed by the last
/// label of the host (`com.tr` is judged as `tr`). Generic TLDs have no entry
/// and stay conservative: `gıthub.com` and `þ`-spoofs under `.com` are flagged.
///
/// - `tr`, `az`: dotless `ı` (Turkish, Azerbaijani).
/// - `is`: thorn `þ`/`Þ` and eth `ð`/`Ð` (Icelandic).
///
/// Only that one rule is affected: mixed scripts, whole-script Cyrillic or
/// Greek look-alikes and every other letter stay flagged under every TLD.
const NATIVE_LETTERS: [(&str, &[char]); 3] = [
    ("tr", &['\u{0131}']),
    ("az", &['\u{0131}']),
    ("is", &['\u{00FE}', '\u{00DE}', '\u{00F0}', '\u{00D0}']),
];

/// Letters exempted by `NATIVE_LETTERS` for the TLD `tld` (empty for the rest).
fn native_letters(tld: &str) -> &'static [char] {
    NATIVE_LETTERS
        .iter()
        .find(|(name, _)| tld.eq_ignore_ascii_case(name))
        .map_or(&[], |&(_, letters)| letters)
}

/// Judges one decoded, lowercased label; `exempt` are the letters the host's
/// TLD makes ordinary (see `NATIVE_LETTERS`).
fn label_is_suspicious(label: &str, exempt: &[char]) -> bool {
    if label.is_ascii() {
        return false;
    }
    !label.check_restriction_level(MAX_LEVEL)
        || (has_non_latin_script_char(label) && skeleton(label).all(|c| c.is_ascii()))
        || has_single_letter_lookalike(label, exempt)
}

/// Latin letters that look like an ASCII character but whose UTS 39 skeleton is
/// not a single ASCII character, so the skeleton rule misses them: `ʒ` (ezh,
/// looks like `3`; skeleton `ȝ`) and `ɍ` (r with stroke; skeleton `r` plus a
/// combining stroke). `ø`, `ł` and `đ` have the same skeleton shape as `ɍ` but
/// are everyday letters (Danish, Polish, Croatian), so a list is used here
/// rather than a rule that would flag them.
const EXTRA_LOOKALIKES: [char; 2] = ['\u{0292}', '\u{024D}'];

/// `true` when `label` holds a Latin-script (or Common) non-ASCII character
/// that stands in for one ASCII character: its UTS 39 skeleton is exactly one
/// ASCII character (`ı` -> `i`, `ɩ` -> `i`, `ƒ` -> `f`, `þ` -> `p`...), or it
/// is listed in `EXTRA_LOOKALIKES`. Such a character can spell `gıthub.com`.
///
/// Characters whose skeleton is two characters (`œ` -> `oe`, `æ` -> `ae`) or is
/// not ASCII (`ß`, `é`) never match, which keeps `cœur.fr`, `æble.dk`,
/// `straße.de` and `bücher.de` unflagged (QA BUG-4). Characters of another
/// script (Cyrillic `р` -> `p`, Katakana `ノ` -> `/`) do not count here: a
/// label written in its own script, such as `пример.рф`, is not a look-alike
/// by itself; the whole-script rule above judges those.
fn has_single_letter_lookalike(label: &str, exempt: &[char]) -> bool {
    let latin = AugmentedScriptSet::for_char('a');
    let mut buf = [0; 4];
    label.chars().any(|c| {
        if c.is_ascii() || exempt.contains(&c) {
            return false;
        }
        let mut shared = latin;
        shared.intersect_with(AugmentedScriptSet::for_char(c));
        if shared.is_empty() {
            return false;
        }
        let mut s = skeleton(c.encode_utf8(&mut buf));
        EXTRA_LOOKALIKES.contains(&c)
            || matches!((s.next(), s.next()), (Some(a), None) if a.is_ascii())
    })
}

/// `true` when `label` holds a character whose script set (UTS 39 augmented
/// script set) does not include Latin. Common and Inherited characters (digits,
/// hyphen, combining marks) belong to every set and never count.
fn has_non_latin_script_char(label: &str) -> bool {
    let latin = AugmentedScriptSet::for_char('a');
    label.chars().any(|c| {
        if c.is_ascii() {
            return false;
        }
        let mut shared = latin;
        shared.intersect_with(AugmentedScriptSet::for_char(c));
        shared.is_empty()
    })
}

/// Characters that end a token when looking for an address inside a name.
fn is_token_separator(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(
            c,
            '<' | '>'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | ','
                | ';'
                | ':'
                | '"'
                | '\''
                | '|'
                | '/'
                | '\\'
        )
}

/// `true` when the display `name` itself contains an email address that is not
/// the real one (`local@domain`), the classic
/// `"support@apple.com" <x@evil.example>` trick.
///
/// A token counts as an address when it has a non-empty local part and a host
/// with at least one dot. The real address matches case-insensitively and
/// through host canonicalization (`Support@Bücher.DE` equals
/// `support@xn--bcher-kva.de`), so a name that repeats the real address is not
/// flagged; a name with no address in it never is. The name is not modified or
/// rejected: this is a flag for the UI. Compatibility spellings are folded
/// first (NFKC, plus U+3002 and U+FF61 as `.`): `support＠apple.com` (full-width
/// `@`), `support﹫apple.com` (small `@`) and `support@apple。com` count as
/// `support@apple.com`.
///
/// ```
/// use whosmailing_headers::name_impersonates_address;
/// assert!(name_impersonates_address("support@apple.com", "x", "evil.example"));
/// assert!(name_impersonates_address("Apple <billing@apple.com>", "x", "evil.example"));
/// assert!(!name_impersonates_address("Apple Support", "x", "evil.example"));
/// assert!(!name_impersonates_address("Support@Apple.com", "support", "apple.com"));
/// ```
pub fn name_impersonates_address(name: &str, local: &str, domain: &str) -> bool {
    let name = fold_name(name);
    let name = name.as_ref();
    if !name.contains('@') {
        return false;
    }
    let real_local = local.to_lowercase();
    let real_domain = host_key(domain);
    name.split(is_token_separator)
        .filter_map(|token| token.rsplit_once('@'))
        .any(|(token_local, token_domain)| {
            let token_domain = token_domain.trim_end_matches('.');
            looks_like_address(token_local, token_domain)
                && !(token_local.to_lowercase() == real_local
                    && host_key(token_domain) == real_domain)
        })
}

/// Folds the compatibility spellings of `@` and `.` so that a look-alike
/// address in a display name is seen as the ASCII address it imitates.
///
/// A pure-ASCII name is returned as is. Any other name is normalized with NFKC
/// (full-width U+FF20 and small U+FE6B `@` become `@`; full-width U+FF0E,
/// one-dot leader U+2024 and small U+FE52 full stops become `.`; full-width
/// brackets, commas and colons become their ASCII form, so they also end a
/// token), then U+3002 (ideographic full stop) and U+FF61 (half-width one)
/// are mapped to `.`, and U+FE6B and U+FF20 to `@` once more so the result
/// does not rest on the normalization tables alone. The fold is only used to
/// detect an address: the name itself is never changed.
fn fold_name(name: &str) -> Cow<'_, str> {
    if name.is_ascii() {
        return Cow::Borrowed(name);
    }
    Cow::Owned(
        name.nfkc()
            .map(|c| match c {
                '\u{3002}' | '\u{FF61}' => '.',
                '\u{FE6B}' | '\u{FF20}' => '@',
                other => other,
            })
            .collect(),
    )
}

/// An email-looking token: non-empty local part, host with a dot between two
/// non-empty parts.
fn looks_like_address(local: &str, domain: &str) -> bool {
    !local.is_empty()
        && domain
            .split_once('.')
            .is_some_and(|(first, rest)| !first.is_empty() && !rest.is_empty())
}

/// Comparison key of a host: the canonical form, or the lowercased text when
/// the host is not valid (so a hostile spelling never equals the real host).
fn host_key(host: &str) -> String {
    canonical_host(host).unwrap_or_else(|| host.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_script_labels_are_flagged() {
        for host in [
            "\u{0430}pple.com",      // Cyrillic a + Latin
            "apple.c\u{043E}m",      // Cyrillic o in the TLD
            "pay\u{0440}al.com",     // Cyrillic er
            "g\u{03BF}ogle.com",     // Greek omicron
            "xn--pple-43d.com",      // Punycode of the first
            "XN--PPLE-43D.COM.",     // uppercase, trailing dot
            "mail.\u{0430}pple.com", // subdomain position
            "ex\u{0430}mple.\u{0430}pple.com",
            "apple\u{0627}.com", // Latin + Arabic: Highly Restrictive says no
        ] {
            assert!(is_suspicious_host(host), "{host:?}");
        }
    }

    #[test]
    fn whole_script_lookalikes_and_odd_characters_are_flagged() {
        // All-Cyrillic spelling of "scope" / "paypal" with Latin look-alike letters.
        assert!(is_suspicious_host(
            "\u{0455}\u{0441}\u{043E}\u{0440}\u{0435}.com"
        ));
        assert!(is_suspicious_host(
            "\u{0440}\u{0430}\u{0443}\u{0440}\u{0430}\u{04CF}.com"
        ));
        // Emoji and symbols are outside the General Security Profile.
        assert!(is_suspicious_host("\u{1F600}.com"));
        // Malformed Punycode: fail closed.
        assert!(is_suspicious_host("xn--.com"));
        assert!(is_suspicious_host("xn--a-.com"));
    }

    #[test]
    fn legitimate_hosts_are_not_flagged() {
        for host in [
            "",
            ".",
            "apple.com",
            "News.Example.CO.UK",
            "localhost",
            "[IPv6:2001:db8::1]",
            "[192.168.0.1]",
            "10.0.0.1",
            "paypa1.com", // ASCII look-alikes are out of scope
            "b\u{00fc}cher.de",
            "xn--bcher-kva.de",
            "stra\u{00df}e.de",
            "caf\u{00e9}.fr",
            "espa\u{00f1}a.es",
            "m\u{00fc}nchen.de",
            "\u{4F8B}\u{3048}.\u{30C6}\u{30B9}\u{30C8}", // Han + Hiragana, Katakana TLD
            "\u{4E2D}\u{56FD}.cn",                       // Han label, ASCII TLD
            "\u{043F}\u{0440}\u{0438}\u{043C}\u{0435}\u{0440}.\u{0440}\u{0444}", // пример.рф
            "\u{03C0}\u{03B1}\u{03C1}\u{03AC}\u{03B4}\u{03B5}\u{03B9}\u{03B3}\u{03BC}\u{03B1}.gr",
            "\u{0645}\u{062B}\u{0627}\u{0644}.com",
        ] {
            assert!(!is_suspicious_host(host), "{host:?}");
        }
    }

    #[test]
    fn name_with_a_different_address_is_flagged() {
        let flagged = |name: &str| name_impersonates_address(name, "x", "evil.example");
        assert!(flagged("support@apple.com"));
        assert!(flagged("Apple Support <support@apple.com>"));
        assert!(flagged("\"support@apple.com\""));
        assert!(flagged("mailto:billing@paypal.com"));
        assert!(flagged("IT (helpdesk@corp.example), thanks"));
        assert!(flagged("x@other.example")); // same local part, other host
        assert!(flagged("y@evil.example")); // same host, other local part
        assert!(flagged("support@\u{0430}pple.com"));
        assert!(flagged("support@ap\u{200B}ple.com")); // invalid host never equals the real one
        // Compatibility forms of `@` and `.` (SECURITY.md N2).
        assert!(flagged("support\u{FF20}apple.com")); // full-width commercial at
        assert!(flagged("support\u{FE6B}apple.com")); // small commercial at
        assert!(flagged("support@apple\u{FF0E}com")); // full-width full stop
        assert!(flagged("support@apple\u{3002}com")); // ideographic full stop
        assert!(flagged("support@apple\u{FF61}com")); // half-width ideographic full stop
        assert!(flagged("support@apple\u{2024}com")); // one dot leader
        assert!(flagged("support@apple\u{FE52}com")); // small full stop
        assert!(flagged("Apple <billing\u{FF20}apple.com>"));
        assert!(flagged("\u{FF1C}support\u{FF20}apple.com\u{FF1E}")); // full-width < >
    }

    #[test]
    fn latin_ligature_and_accent_labels_are_not_flagged() {
        // UTS 39 maps œ to oe and æ to ae: the skeleton is ASCII, but a Latin label
        // is not a whole-script look-alike (QA BUG-4).
        for host in [
            "c\u{0153}ur.fr",
            "s\u{0153}ur.fr",
            "\u{0153}uvre.fr",
            "n\u{0153}ud.fr",
            "\u{00E6}ble.dk",
            "\u{00E6}rfugl.no",
            "stra\u{00DF}e.de",
            "caf\u{00E9}.fr",
            "b\u{00FC}cher.de",
        ] {
            assert!(!is_suspicious_host(host), "{host:?}");
            let ascii = canonical_host(host).expect("valid host");
            assert!(!is_suspicious_host(&ascii), "{ascii:?}");
        }
        // Latin single-letter look-alikes are flagged (SECURITY.md R4-1), in both spellings.
        for host in [
            "g\u{0131}thub.com",          // dotless i
            "l\u{0131}nked\u{0131}n.com", // two dotless i
            "paypa\u{0269}.com",          // iota-shaped l
            "\u{00FE}.com",               // thorn
            "\u{0192}.com",               // f with hook
            "\u{0263}.com",               // latin gamma
            "\u{028B}.com",               // v with hook
            "\u{0292}.com",               // ezh
            "\u{024D}.com",               // r with stroke
        ] {
            assert!(is_suspicious_host(host), "{host:?}");
            let ascii = canonical_host(host).expect("valid host");
            assert!(ascii.contains("xn--"), "{ascii:?}");
            assert!(is_suspicious_host(&ascii), "{ascii:?}");
        }
        // Cyrillic and Greek homoglyph labels are still flagged.
        for host in [
            "\u{0440}\u{0430}\u{0443}\u{0440}\u{0430}\u{04CF}.com", // all Cyrillic, paypal
            "\u{0430}\u{0440}\u{0440}\u{04CF}\u{0435}.com",         // all Cyrillic, apple
            "\u{03BF}\u{03C1}\u{03BF}.com",                         // all Greek, "opo"
        ] {
            assert!(is_suspicious_host(host), "{host:?}");
        }
    }

    #[test]
    fn native_letters_are_exempt_only_under_their_cctld() {
        for host in [
            "k\u{0131}rm\u{0131}z\u{0131}.com.tr",
            "\u{0131}\u{015F}\u{0131}k.tr",
            "s\u{0131}cak.az",
            "\u{00FE}ingvellir.is",
            "\u{00DE}\u{00F3}r.is",
            "m\u{00E1}nu\u{00F0}ir-\u{00FE}r\u{00ED}r.is",
        ] {
            assert!(!is_suspicious_host(host), "{host:?}");
            let ascii = canonical_host(host).expect("valid host");
            assert!(!is_suspicious_host(&ascii), "{ascii:?}");
        }
        for host in [
            "g\u{0131}thub.com",
            "g\u{0131}thub.is",      // dotless i is not Icelandic
            "\u{00FE}ingvellir.com", // thorn under a generic TLD
            "\u{00FE}ingvellir.tr",
            "paypa\u{0269}.tr",    // iota-shaped l is not exempt
            "\u{0430}pple.com.tr", // Cyrillic mixing, every TLD
            "\u{0430}pple.is",
            "g\u{0131}thub.com.tr.evil.com", // judged by the last label
        ] {
            assert!(is_suspicious_host(host), "{host:?}");
        }
    }

    #[test]
    fn name_that_is_not_an_impersonation_is_not_flagged() {
        let flagged = |name: &str| name_impersonates_address(name, "x", "evil.example");
        assert!(!flagged(""));
        assert!(!flagged("Apple Support"));
        assert!(!flagged("Bob @ Acme"));
        assert!(!flagged("@handle"));
        assert!(!flagged("see you @ noon"));
        assert!(!flagged("a@localhost")); // no dot in the host
        assert!(!flagged("x@evil.example"));
        assert!(!flagged("X@Evil.Example."));
        assert!(!flagged("<x@evil.example>"));
        // Canonicalization: Unicode and Punycode spellings of the real host agree.
        assert!(!name_impersonates_address(
            "s@B\u{00fc}cher.DE",
            "s",
            "xn--bcher-kva.de"
        ));
        assert!(!name_impersonates_address(
            "s@xn--bcher-kva.de",
            "S",
            "b\u{00fc}cher.de"
        ));
        assert!(name_impersonates_address(
            "s@bucher.de",
            "s",
            "xn--bcher-kva.de"
        ));
    }

    #[test]
    fn odd_inputs_do_not_panic() {
        for text in [
            "@",
            "@@",
            "a@",
            "@a",
            "a@b",
            "a@.b",
            "a@b.",
            ".@.",
            "\u{0}@\u{0}.\u{0}",
            "xn--@xn--.xn--",
            "\u{202E}@\u{FEFF}.\u{E0001}",
            "a@[::1]",
        ] {
            let _ = name_impersonates_address(text, "x", "y.example");
            let _ = name_impersonates_address("n@m.example", text, text);
            let _ = is_suspicious_host(text);
        }
    }
}
