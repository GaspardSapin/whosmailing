//! Registrable-domain cases of `docs/specs/01-core-model.md` §4, plus adversarial hosts.
//!
//! Contract under test: `registrable_domain(host)` = `psl::domain_str` (ICANN + private sections),
//! falling back to the host itself (single label, IP literal, unknown), and the result is always a
//! SUBSLICE of `host`.

use std::time::{Duration, Instant};

use whosmailing_headers::{Address, registrable_domain};

#[track_caller]
fn assert_subslice(host: &str, got: &str) {
    if got.is_empty() {
        return;
    }
    let h = host.as_bytes().as_ptr_range();
    let g = got.as_bytes().as_ptr_range();
    assert!(
        h.start <= g.start && g.end <= h.end,
        "registrable_domain({host:?}) = {got:?} is not a subslice of the input"
    );
}

#[track_caller]
fn check(host: &str, expected: &str) {
    let got = registrable_domain(host);
    assert_eq!(got, expected, "registrable_domain({host:?})");
    assert_subslice(host, got);
}

// ---------------------------------------------------------------------------------------------
// Spec §4 list
// ---------------------------------------------------------------------------------------------

#[test]
fn spec_notifications_apple_com() {
    check("notifications.apple.com", "apple.com");
}

#[test]
fn spec_bbc_co_uk() {
    check("bbc.co.uk", "bbc.co.uk");
}

#[test]
fn spec_news_bbc_co_uk() {
    check("news.bbc.co.uk", "bbc.co.uk");
}

#[test]
fn spec_email_amazon_com() {
    check("email.amazon.com", "amazon.com");
}

#[test]
fn spec_impots_gouv_fr() {
    check("impots.gouv.fr", "impots.gouv.fr");
}

#[test]
fn spec_amazon_co_jp() {
    check("amazon.co.jp", "amazon.co.jp");
}

#[test]
fn spec_user_github_io_private_suffix() {
    check("user.github.io", "user.github.io");
}

#[test]
fn spec_localhost() {
    check("localhost", "localhost");
}

#[test]
fn spec_com() {
    check("com", "com");
}

#[test]
fn spec_empty() {
    check("", "");
}

// ---------------------------------------------------------------------------------------------
// Subdomains and multi-label public suffixes
// ---------------------------------------------------------------------------------------------

#[test]
fn deep_subdomain() {
    check("a.b.c.d.notifications.apple.com", "apple.com");
}

#[test]
fn www_impots_gouv_fr() {
    check("www.impots.gouv.fr", "impots.gouv.fr");
}

#[test]
fn deep_bbc_co_uk() {
    check("a.b.news.bbc.co.uk", "bbc.co.uk");
}

#[test]
fn bare_public_suffix_co_uk_falls_back_to_host() {
    check("co.uk", "co.uk");
}

#[test]
fn bare_public_suffix_gouv_fr_falls_back_to_host() {
    check("gouv.fr", "gouv.fr");
}

#[test]
fn single_label_tld_uk() {
    check("uk", "uk");
}

#[test]
fn mail_amazon_co_jp() {
    check("mail.amazon.co.jp", "amazon.co.jp");
}

// ---------------------------------------------------------------------------------------------
// PSL private section and wildcard / exception rules
// ---------------------------------------------------------------------------------------------

#[test]
fn private_deeper_github_io() {
    check("a.b.github.io", "b.github.io");
}

#[test]
fn private_suffix_itself_github_io() {
    check("github.io", "github.io");
}

#[test]
fn private_blogspot() {
    check("foo.blogspot.com", "foo.blogspot.com");
}

#[test]
fn wildcard_rule_ck() {
    // PSL: `*.ck` → `bar.ck` is a public suffix, so `foo.bar.ck` is registrable.
    check("foo.bar.ck", "foo.bar.ck");
}

#[test]
fn wildcard_exception_www_ck() {
    // PSL: `!www.ck` → `www.ck` is registrable.
    check("www.ck", "www.ck");
    check("mail.www.ck", "www.ck");
}

// ---------------------------------------------------------------------------------------------
// IDN / punycode (no IDNA conversion: kept as received)
// ---------------------------------------------------------------------------------------------

#[test]
fn punycode_host_kept() {
    check("xn--bcher-kva.de", "xn--bcher-kva.de");
    check("news.xn--bcher-kva.de", "xn--bcher-kva.de");
}

#[test]
fn unicode_host_kept() {
    check("b\u{fc}cher.de", "b\u{fc}cher.de");
    check("www.b\u{fc}cher.de", "b\u{fc}cher.de");
}

#[test]
fn punycode_tld_rf() {
    check("www.example.xn--p1ai", "example.xn--p1ai");
}

#[test]
fn unicode_tld_rf() {
    check(
        "www.\u{43f}\u{440}\u{438}\u{43c}\u{435}\u{440}.\u{440}\u{444}",
        "\u{43f}\u{440}\u{438}\u{43c}\u{435}\u{440}.\u{440}\u{444}",
    );
}

// ---------------------------------------------------------------------------------------------
// IP literals
// ---------------------------------------------------------------------------------------------

#[test]
fn ipv4_literal_bracketed() {
    check("[192.168.0.1]", "[192.168.0.1]");
}

#[test]
fn ipv6_literal_bracketed() {
    check("[ipv6:2001:db8::1]", "[ipv6:2001:db8::1]");
}

/// Beyond spec: a bare dotted IPv4 has no public suffix; `0.1` would be a nonsense "domain".
#[test]
fn bare_ipv4_falls_back_to_host() {
    check("192.168.0.1", "192.168.0.1");
}

// ---------------------------------------------------------------------------------------------
// Trailing dots, uppercase, degenerate input
// ---------------------------------------------------------------------------------------------

/// Hosts from `Address` arrive without trailing dot; a raw FQDN still yields the right domain
/// (with or without its trailing dot, both are subslices).
#[test]
fn trailing_dot_fqdn() {
    let host = "news.bbc.co.uk.";
    let got = registrable_domain(host);
    assert_subslice(host, got);
    assert_eq!(
        got.trim_end_matches('.'),
        "bbc.co.uk",
        "registrable_domain({host:?}) = {got:?}"
    );
}

/// Hosts from `Address` arrive lowercased; a raw uppercase host must still be matched against the
/// PSL (case-insensitive DNS) — returning `CO.UK` would collapse every UK sender together.
#[test]
fn uppercase_host() {
    let host = "NEWS.BBC.CO.UK";
    let got = registrable_domain(host);
    assert_subslice(host, got);
    assert!(
        got.eq_ignore_ascii_case("bbc.co.uk"),
        "registrable_domain({host:?}) = {got:?}"
    );
}

#[test]
fn unknown_tld_is_suffix_of_host() {
    let host = "mail.example.zzzunknowntld";
    let got = registrable_domain(host);
    assert_subslice(host, got);
    assert!(
        got == "example.zzzunknowntld" || got == host,
        "registrable_domain({host:?}) = {got:?}"
    );
}

#[test]
fn degenerate_hosts_no_panic_and_subslice() {
    let hosts = [
        ".",
        "..",
        "...",
        ".com",
        "com.",
        "example..com",
        "..example.com",
        "-.com",
        " ",
        "\t",
        "a b.com",
        "@",
        "[",
        "]",
        "[]",
        "[1.2.3.4",
        "1.2.3.4]",
        "example.com:25",
        "*.com",
        "!www.ck",
        "xn--",
        "xn--.com",
        "\u{0}",
        "a\u{0}.com",
        "\u{fffd}.com",
        ".co.uk",
        "co.uk.",
        "\u{200b}.com",
        "ex\u{301}ample.com",
    ];
    for host in hosts {
        let got = registrable_domain(host);
        assert_subslice(host, got);
    }
}

#[test]
fn huge_host_fast_and_subslice() {
    let host = "a.".repeat(512 * 1024) + "example.com";
    let t = Instant::now();
    let got = registrable_domain(&host);
    let el = t.elapsed();
    assert_eq!(got, "example.com");
    assert_subslice(&host, got);
    assert!(el < Duration::from_secs(2), "1 MiB host took {el:?}");
}

#[test]
fn huge_single_label_host() {
    let host = "a".repeat(1 << 20);
    check(&host, &host);
}

// ---------------------------------------------------------------------------------------------
// Address::registrable delegates to registrable_domain(&self.domain)
// ---------------------------------------------------------------------------------------------

#[test]
fn address_registrable_method() {
    let cases = [
        ("notifications.apple.com", "apple.com"),
        ("news.bbc.co.uk", "bbc.co.uk"),
        ("user.github.io", "user.github.io"),
        ("localhost", "localhost"),
        ("[192.168.0.1]", "[192.168.0.1]"),
        ("", ""),
    ];
    for (domain, expected) in cases {
        let a = Address {
            name: String::new(),
            local: "x".into(),
            domain: domain.into(),
        };
        assert_eq!(
            a.registrable(),
            expected,
            "Address{{domain: {domain:?}}}.registrable()"
        );
        assert_subslice(&a.domain, a.registrable());
        assert_eq!(
            a.addr(),
            if domain.is_empty() {
                "x".to_string()
            } else {
                format!("x@{domain}")
            }
        );
    }
}
