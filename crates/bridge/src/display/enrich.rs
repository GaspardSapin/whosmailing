//! Display enrichment of a node (spec 02-ui.md section 3.2): host kind, suspicious host, name
//! impersonation, Unicode display form, sanitizing.
//!
//! Nothing is merged or rewritten: a look-alike keeps its own key and its ASCII label
//! (SECURITY.md G3). The host analysis runs on the stored label (a Unicode host is converted to its
//! ASCII form first), long texts are clipped before any analysis, and the output text is clipped
//! and sanitized.

use std::borrow::Cow;

use whosmailing_headers::{
    IPV6_LITERAL_HOST, canonical_host, display_host, is_suspicious_host, name_impersonates_address,
};

use crate::dto::{Axis, HostKind};
use crate::text::{MAX_LABEL_CHARS, sanitize_clip, take_chars};

/// The display fields computed for one node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Enriched {
    pub label: String,
    pub display_label: String,
    pub sublabel: Option<String>,
    pub host_kind: HostKind,
    pub suspicious: bool,
    pub impersonates: bool,
}

/// Host and local part of a label: the label itself for `domain` and `subdomain`, the text after
/// the last `@` for `sender` and `message`, none for `year` and `label` or an empty label.
fn split_host(axis: Axis, label: &str) -> Option<(&str, &str)> {
    if label.is_empty() {
        return None;
    }
    match axis {
        Axis::Domain | Axis::Subdomain => Some(("", label)),
        Axis::Sender | Axis::Message => label.rsplit_once('@').or(Some((label, ""))),
        Axis::Year | Axis::Label => None,
    }
    .filter(|(_, host)| !host.is_empty())
}

/// `true` when some dot-separated label of `host` starts with `xn--` (ASCII case-insensitive).
fn has_ace_label(host: &str) -> bool {
    host.split('.')
        .any(|l| l.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("xn--")))
}

/// Longest display name the enrichment looks at, in `char`s. Names parsed from headers hold at most
/// 256, but a database can hold names of up to 1 MiB: the work (NFKC, IDNA per token) must not grow
/// with them. The clip comes before everything else and the visible output (at most 256 chars) is
/// the same.
pub(crate) const MAX_NAME_CHARS: usize = 1_024;

/// Longest host or local part analysed, in bytes (a DNS name has at most 253). A longer host is not a
/// host: it is reported as suspicious without any IDNA work, and a longer local part skips the
/// impersonation check.
pub(crate) const MAX_HOST_BYTES: usize = 1_024;

/// Computes the display fields of the node `(axis, label, sublabel)`.
///
/// A host stored in Unicode (a database written before hosts were canonical, or a crafted one) is
/// shown in its ASCII form (`canonical_host`), so a look-alike never reads as the real name; when
/// the conversion fails the sanitized stored text is shown and the node is flagged (fail closed:
/// a stored host that is not a valid IDN host is never presented as an ordinary one).
///
/// On the subdomain axis the sublabel is the registrable domain, a host too: it gets the same
/// treatment (ASCII form, and a flag when it cannot be converted).
pub(crate) fn enrich(axis: Axis, label: &str, sublabel: Option<&str>) -> Enriched {
    let mut host_kind = HostKind::None;
    let mut suspicious = false;
    let mut impersonates = false;
    let mut shown: Cow<'_, str> = Cow::Borrowed(label); // the ASCII (canonical) label
    let mut display: Cow<'_, str> = Cow::Borrowed(label);
    // The sublabel of a subdomain node is a host, anywhere else a display name or a date.
    let mut sub_unsafe = false;
    let mut name = sublabel.map(|s| Cow::Borrowed(take_chars(s, MAX_NAME_CHARS)));
    if axis == Axis::Subdomain
        && let Some(sl) = sublabel
        && !sl.is_ascii()
    {
        match canonical_host(sl).filter(|_| sl.len() <= MAX_HOST_BYTES) {
            Some(ascii) => name = Some(Cow::Owned(ascii)),
            None => sub_unsafe = true,
        }
    }

    if let Some((local, host)) = split_host(axis, label) {
        host_kind = if host == IPV6_LITERAL_HOST {
            HostKind::Ipv6
        } else if host.starts_with('[') {
            HostKind::Ipv4
        } else {
            HostKind::Dns
        };
        let mut canon: Cow<'_, str> = Cow::Borrowed(host);
        if host_kind == HostKind::Dns {
            if host.len() > MAX_HOST_BYTES {
                suspicious = true;
            } else {
                if !host.is_ascii() {
                    match canonical_host(host) {
                        Some(ascii) => canon = Cow::Owned(ascii),
                        None => suspicious = true, // not a valid IDN host: fail closed
                    }
                }
                suspicious |= is_suspicious_host(&canon);
            }
            suspicious |= sub_unsafe;
            if let Cow::Owned(ascii) = &canon {
                shown = match axis {
                    Axis::Sender | Axis::Message => Cow::Owned(format!("{local}@{ascii}")),
                    _ => Cow::Owned(ascii.clone()),
                };
            }
            display = shown.clone();
            if !suspicious && has_ace_label(&canon) {
                let unicode = display_host(&canon);
                display = match axis {
                    Axis::Sender | Axis::Message => Cow::Owned(format!("{local}@{unicode}")),
                    _ => Cow::Owned(unicode.into_owned()),
                };
            }
        }
        if axis == Axis::Sender && local.len() <= MAX_HOST_BYTES && canon.len() <= MAX_HOST_BYTES {
            impersonates = name
                .as_deref()
                .is_some_and(|n| name_impersonates_address(n, local, &canon));
        }
    }

    Enriched {
        label: sanitize_clip(&shown, MAX_LABEL_CHARS),
        display_label: sanitize_clip(&display, MAX_LABEL_CHARS),
        sublabel: name.map(|s| sanitize_clip(&s, MAX_LABEL_CHARS)),
        host_kind,
        suspicious,
        impersonates,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dom(label: &str) -> Enriched {
        enrich(Axis::Domain, label, None)
    }

    #[test]
    fn plain_domain() {
        let e = dom("apple.com");
        assert_eq!(e.host_kind, HostKind::Dns);
        assert!(!e.suspicious && !e.impersonates);
        assert_eq!(e.display_label, "apple.com");
    }

    #[test]
    fn clean_idn_shows_unicode_and_keeps_punycode_label() {
        let e = dom("xn--bcher-kva.de");
        assert!(!e.suspicious);
        assert_eq!(e.label, "xn--bcher-kva.de");
        assert_eq!(e.display_label, "b\u{fc}cher.de");
    }

    #[test]
    fn idn_tld_clean() {
        // dotless i is native under .tr
        let ascii = whosmailing_headers::canonical_host("\u{131}sbank.com.tr").unwrap();
        let e = dom(&ascii);
        assert!(!e.suspicious, "{ascii}");
        assert_eq!(e.display_label, "\u{131}sbank.com.tr");
        assert_eq!(e.label, ascii);
    }

    #[test]
    fn cyrillic_look_alike_is_suspicious_and_shown_in_ascii() {
        let ascii = whosmailing_headers::canonical_host("\u{430}pple.com").unwrap();
        let e = dom(&ascii);
        assert!(e.suspicious);
        assert_eq!(e.display_label, e.label);
        assert!(e.label.starts_with("xn--"));
        assert_eq!(e.host_kind, HostKind::Dns);
    }

    #[test]
    fn sender_display_label_unicode_host() {
        let e = enrich(Axis::Sender, "info@xn--bcher-kva.de", Some("Buecher"));
        assert_eq!(e.display_label, "info@b\u{fc}cher.de");
        assert_eq!(e.label, "info@xn--bcher-kva.de");
        assert_eq!(e.sublabel.as_deref(), Some("Buecher"));
    }

    #[test]
    fn impersonation_only_on_sender_axis() {
        let s = enrich(
            Axis::Sender,
            "promo@evil.example",
            Some("support@apple.com"),
        );
        assert!(s.impersonates);
        let d = enrich(Axis::Subdomain, "evil.example", Some("support@apple.com"));
        assert!(!d.impersonates);
        let ok = enrich(Axis::Sender, "support@apple.com", Some("Support@Apple.com"));
        assert!(!ok.impersonates);
    }

    #[test]
    fn ip_literals() {
        let v6 = enrich(Axis::Sender, "d@[ipv6]", None);
        assert_eq!(v6.host_kind, HostKind::Ipv6);
        assert!(!v6.suspicious);
        let v4 = enrich(Axis::Domain, "[192.0.2.1]", None);
        assert_eq!(v4.host_kind, HostKind::Ipv4);
        let v6d = enrich(Axis::Domain, "[ipv6]", None);
        assert_eq!(v6d.host_kind, HostKind::Ipv6);
    }

    #[test]
    fn no_host_for_year_label_and_empty() {
        for (axis, label) in [
            (Axis::Year, "2019"),
            (Axis::Label, "Inbox"),
            (Axis::Domain, ""),
            (Axis::Sender, ""),
            (Axis::Subdomain, ""),
        ] {
            let e = enrich(axis, label, None);
            assert_eq!(e.host_kind, HostKind::None, "{axis:?} {label:?}");
            assert!(!e.suspicious && !e.impersonates);
            assert_eq!(e.label, label);
        }
    }

    #[test]
    fn hostile_label_is_replaced_and_clipped() {
        let e = enrich(Axis::Label, "Pay\u{202E}\u{200B}Pal", None);
        assert_eq!(e.label, "Pay\u{FFFD}\u{FFFD}Pal");
        assert_eq!(e.display_label, e.label);
        let long = enrich(Axis::Label, &"x".repeat(400), None);
        assert_eq!(long.label.chars().count(), MAX_LABEL_CHARS);
        assert!(long.label.ends_with('\u{2026}'));
    }

    #[test]
    fn sender_without_at_has_no_host() {
        let e = enrich(Axis::Sender, "localonly", None);
        assert_eq!(e.host_kind, HostKind::None);
    }

    #[test]
    fn stored_unicode_look_alike_is_shown_in_ascii() {
        // A database written before hosts were canonical: the Cyrillic host is stored as Unicode.
        let stored = "\u{430}pple.com";
        let ascii = whosmailing_headers::canonical_host(stored).unwrap();
        let d = dom(stored);
        assert!(d.suspicious);
        assert_eq!(d.label, ascii);
        assert_eq!(d.display_label, ascii);
        let s = enrich(Axis::Sender, "support@\u{430}pple.com", Some("Apple"));
        assert!(s.suspicious);
        assert_eq!(s.label, format!("support@{ascii}"));
        assert_eq!(s.display_label, s.label);
        assert!(s.label.is_ascii());
        let sub = enrich(Axis::Subdomain, "mail.\u{430}pple.com", None);
        assert!(sub.suspicious && sub.label.is_ascii() && sub.label.starts_with("mail.xn--"));
    }

    #[test]
    fn stored_unicode_clean_host_gets_its_ascii_label_and_unicode_display() {
        let d = dom("b\u{fc}cher.de");
        assert!(!d.suspicious);
        assert_eq!(d.label, "xn--bcher-kva.de");
        assert_eq!(d.display_label, "b\u{fc}cher.de");
        let s = enrich(Axis::Sender, "info@b\u{fc}cher.de", None);
        assert_eq!(s.label, "info@xn--bcher-kva.de");
        assert_eq!(s.display_label, "info@b\u{fc}cher.de");
    }

    #[test]
    fn unconvertible_unicode_host_keeps_the_sanitized_raw_text_and_is_flagged() {
        // An invisible character in a host makes `canonical_host` refuse it.
        let raw = "pay\u{200B}pal\u{430}.com";
        assert!(whosmailing_headers::canonical_host(raw).is_none());
        let d = dom(raw);
        assert!(d.suspicious, "an invalid host fails closed");
        assert_eq!(d.label, "pay\u{FFFD}pal\u{430}.com");
        assert_eq!(d.display_label, d.label);
    }

    #[test]
    fn oversized_host_is_flagged_without_idna_work() {
        let host = format!("{}.com", "\u{e9}".repeat(100_000));
        let started = std::time::Instant::now();
        let d = dom(&host);
        assert!(d.suspicious);
        assert_eq!(d.label.chars().count(), MAX_LABEL_CHARS);
        assert!(started.elapsed().as_millis() < 500);
    }

    /// Wall time of `enrich` on a sender with this display name (best of five).
    fn time_with_name(name: &str) -> std::time::Duration {
        (0..5)
            .map(|_| {
                let started = std::time::Instant::now();
                let e = enrich(Axis::Sender, "promo@evil.example", Some(name));
                std::hint::black_box(&e);
                started.elapsed()
            })
            .min()
            .unwrap()
    }

    #[test]
    fn a_one_mib_name_costs_about_the_same_as_a_one_kib_name() {
        // Non-ASCII tokens with an `@` are the expensive case of `name_impersonates_address`.
        let unit = "\u{e9}t\u{e9}@\u{e0}.example ";
        let small = unit.repeat(1_024 / unit.len());
        let big = unit.repeat(1_048_576 / unit.len() + 1);
        assert!(big.len() >= 1_048_576);
        let ratio =
            time_with_name(&big).as_secs_f64() / time_with_name(&small).as_secs_f64().max(1e-7);
        assert!(ratio < 8.0, "a 1 MiB name costs {ratio:.1}x a 1 KiB name");
    }

    #[test]
    fn clipping_the_name_keeps_the_visible_output() {
        let name = format!("Support {}", "\u{e9}".repeat(5_000));
        let e = enrich(Axis::Sender, "a@b.example", Some(&name));
        let s = e.sublabel.unwrap();
        assert_eq!(s.chars().count(), MAX_LABEL_CHARS);
        assert!(s.ends_with('\u{2026}'));
        assert!(s.starts_with("Support \u{e9}"));
        // An address inside the first 1,024 chars is still seen.
        let e = enrich(
            Axis::Sender,
            "x@evil.example",
            Some(&format!("{} support@apple.com", "a".repeat(900))),
        );
        assert!(e.impersonates);
    }

    #[test]
    fn unconvertible_non_ascii_hosts_fail_closed() {
        for host in [
            "a\u{200B}b.com",
            "a\u{202E}b.com",
            "\u{200D}.com",
            "b\u{fc}cher.de/x",
            "b\u{fc}cher..de",
            "ex \u{e9}ample.com",
        ] {
            assert!(
                whosmailing_headers::canonical_host(host).is_none(),
                "{host:?} must be refused by canonical_host for this test"
            );
            let d = dom(host);
            assert!(d.suspicious, "{host:?}");
            assert_eq!(d.display_label, d.label, "{host:?}");
            assert!(
                !d.label
                    .chars()
                    .any(whosmailing_headers::is_invisible_or_control)
            );
            let s = enrich(Axis::Sender, &format!("x@{host}"), None);
            assert!(s.suspicious, "sender {host:?}");
        }
        // A valid host stays unflagged, and a plain ASCII host with odd text is not touched here.
        assert!(!dom("b\u{fc}cher.de").suspicious);
        assert!(!dom("fuller.example").suspicious);
    }

    #[test]
    fn subdomain_sublabel_is_canonical_ascii() {
        // host `mail.аpple.com` (Cyrillic а), registrable domain `аpple.com`, both stored in Unicode
        let e = enrich(
            Axis::Subdomain,
            "mail.\u{430}pple.com",
            Some("\u{430}pple.com"),
        );
        assert!(e.suspicious);
        assert_eq!(e.label, "mail.xn--pple-43d.com");
        assert_eq!(e.sublabel.as_deref(), Some("xn--pple-43d.com"));
        assert!(e.sublabel.unwrap().is_ascii());
        // a clean stored IDN: the registrable domain is its canonical ASCII form too
        let c = enrich(
            Axis::Subdomain,
            "mail.b\u{fc}cher.de",
            Some("b\u{fc}cher.de"),
        );
        assert!(!c.suspicious);
        assert_eq!(c.sublabel.as_deref(), Some("xn--bcher-kva.de"));
        // an ASCII sublabel is left alone
        let a = enrich(Axis::Subdomain, "news.apple.com", Some("apple.com"));
        assert_eq!(a.sublabel.as_deref(), Some("apple.com"));
    }

    #[test]
    fn unconvertible_subdomain_sublabel_flags_the_node_and_is_sanitized() {
        let e = enrich(
            Axis::Subdomain,
            "mail.example.com",
            Some("a\u{200B}\u{e9}.com"),
        );
        assert!(
            e.suspicious,
            "a sublabel that cannot be canonicalized fails closed"
        );
        assert_eq!(e.display_label, e.label);
        assert_eq!(e.sublabel.as_deref(), Some("a\u{FFFD}\u{e9}.com"));
    }

    #[test]
    fn other_axes_keep_their_sublabel() {
        // A sender's sublabel is a display name, not a host: non-ASCII names stay as they are.
        let e = enrich(Axis::Sender, "a@b.example", Some("\u{c9}lodie"));
        assert_eq!(e.sublabel.as_deref(), Some("\u{c9}lodie"));
        assert!(!e.suspicious);
    }
}
