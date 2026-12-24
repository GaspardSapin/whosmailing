//! QA-5 adversarial suite of the round-4 header hardening (`bdb38af`): input caps (F4),
//! LDH-only canonical hosts (N3), IP-literal validation (BUG-2), NFKC spoof folding (N2) and
//! empty-label rejection.
//!
//! Written against the documented policy (`crates/headers/README.md`), black box, public API
//! only, deterministic, no proptest. Complements `sanitize_cases.rs` (`f4_*`), `idna_cases.rs`
//! (`n01`..`n06`) and `qa_idna.rs` (`b01`..`b07`) with the cases they do not reach.
//!
//! | Section | What it attacks |
//! |---|---|
//! | `c0x` | `MAX_HEADER_BYTES` cut exactly at 64 KiB on multi-byte boundaries, invalid UTF-8, folds, encoded words |
//! | `a0x` | `MAX_ADDRESSES` at 1023 / 1024 / 1025 / 2048, order, groups, rejected entries |
//! | `h0x` | hosts: `_` and `-` at every label edge, ASCII and IDNA path, forbidden punctuation, empty labels |
//! | `i0x` | IP literals: case, verbatim output, every malformed `[IPv6:...]` / `[IPv4]` shape |
//! | `n0x` | NFKC folding of `@` and `.` look-alikes in display names, and what must NOT be flagged |
//!
//! Timing: nothing here asserts a wall-clock bound.

use whosmailing_headers::{
    Address, IPV6_LITERAL_HOST, MAX_ADDRESSES, MAX_HEADER_BYTES, canonical_host, display_host,
    first_address, is_suspicious_host, name_impersonates_address, parse_address_list,
    registrable_domain, split_header_block,
};

// ------------------------------------------------------------------ helpers ---

/// The address `u@<host>` parsed through the public address parser.
fn addr(host: &str) -> Option<Address> {
    first_address(format!("u@{host}").as_bytes())
}

/// Largest char boundary of `s` that is at or below `limit` (what a UTF-8-safe cut keeps).
fn boundary_at_or_below(s: &str, limit: usize) -> usize {
    let mut end = limit.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    end
}

/// `To:` block holding `value` followed by an empty line.
fn to_block(value: &[u8]) -> Vec<u8> {
    let mut block = b"To: ".to_vec();
    block.extend_from_slice(value);
    block.extend_from_slice(b"\r\n\r\n");
    block
}

// ====================================================================== c0x ===

/// `c01`: a `To:` value of `lead` ASCII bytes then 2-, 3- and 4-byte characters is cut at EXACTLY
/// the last character boundary at or below 64 KiB, for every phase of the character against the
/// cap. The existing `f4_*` test only checks "at most the cap and valid UTF-8", which a cut that
/// throws away a whole kilobyte would also pass.
#[test]
fn c01_block_value_is_cut_at_exactly_the_last_char_boundary() {
    for ch in ["\u{00E9}", "\u{20AC}", "\u{1F600}", "\u{0430}", "\u{FF20}"] {
        for lead in 0..=5 {
            let mut value = "a".repeat(lead);
            while value.len() < MAX_HEADER_BYTES + 12 {
                value.push_str(ch);
            }
            let want = boundary_at_or_below(&value, MAX_HEADER_BYTES);
            let block = to_block(value.as_bytes());
            let to = split_header_block(&block).to.expect("To present");
            assert_eq!(to.len(), want, "char {ch:?} lead {lead}");
            assert_eq!(
                to,
                &value.as_bytes()[..want],
                "char {ch:?} lead {lead}: a prefix"
            );
            assert!(
                MAX_HEADER_BYTES - to.len() <= 3,
                "char {ch:?} lead {lead}: lost {} bytes",
                MAX_HEADER_BYTES - to.len()
            );
        }
    }
}

/// `c02`: values of exactly `cap - 1`, `cap`, `cap + 1` bytes made of 2-byte characters (even and
/// odd phase). A value at the cap is untouched, a value one byte over is cut by the one byte (even
/// phase) or by two (odd phase: the character straddling the cap goes whole).
#[test]
fn c02_exact_cap_neighbourhood_with_two_byte_chars() {
    // Even phase: 32768 two-byte chars = exactly 65536 bytes.
    let even = "\u{00E9}".repeat(MAX_HEADER_BYTES / 2);
    assert_eq!(even.len(), MAX_HEADER_BYTES);
    let block = to_block(even.as_bytes());
    assert_eq!(
        split_header_block(&block).to.map(<[u8]>::len),
        Some(MAX_HEADER_BYTES)
    );
    // One ASCII byte over: the cut falls on a boundary, nothing but the extra byte is lost.
    let over = format!("{even}z");
    let block = to_block(over.as_bytes());
    assert_eq!(split_header_block(&block).to, Some(even.as_bytes()));
    // Odd phase: an ASCII byte first, so the last char straddles the cap.
    let odd = format!("z{}", "\u{00E9}".repeat(MAX_HEADER_BYTES / 2));
    assert_eq!(odd.len(), MAX_HEADER_BYTES + 1);
    let block = to_block(odd.as_bytes());
    let to = split_header_block(&block).to.expect("To present");
    assert_eq!(
        to.len(),
        MAX_HEADER_BYTES - 1,
        "the straddling char goes whole"
    );
    assert!(std::str::from_utf8(to).is_ok());
}

/// `c03`: input that is not UTF-8 is cut at the same offset, minus at most 3 bytes, and only when
/// the first dropped byte looks like a continuation byte. 0xFF is never one; a run of 0x80 always is.
#[test]
fn c03_invalid_utf8_is_cut_at_the_documented_offset() {
    let block = to_block(&vec![0xFF; MAX_HEADER_BYTES + 100]);
    assert_eq!(
        split_header_block(&block).to.map(<[u8]>::len),
        Some(MAX_HEADER_BYTES),
        "0xFF is not a continuation byte: exact cut"
    );
    let block = to_block(&vec![0x80; MAX_HEADER_BYTES + 100]);
    let len = split_header_block(&block)
        .to
        .map(<[u8]>::len)
        .expect("To present");
    assert_eq!(
        len,
        MAX_HEADER_BYTES - 3,
        "a run of continuation bytes moves back by 3"
    );
    // A stray lead byte at the very end of the kept part and garbage after it never panics.
    for fill in [0xC3_u8, 0xE2, 0xF0, 0xBF, 0x00, 0x7F] {
        let block = to_block(&vec![fill; MAX_HEADER_BYTES * 2]);
        let len = split_header_block(&block).to.map(<[u8]>::len);
        assert!(
            len.is_some_and(|l| (MAX_HEADER_BYTES - 3..=MAX_HEADER_BYTES).contains(&l)),
            "fill {fill:#x}: {len:?}"
        );
        let _ = parse_address_list(&vec![fill; MAX_HEADER_BYTES * 2]);
        let _ = first_address(&vec![fill; MAX_HEADER_BYTES * 2]);
    }
}

/// `c04`: an address that ends exactly at the cap is returned; the same address followed by a
/// multi-byte character straddling the cap (k bytes inside, w - k outside) gives the identical
/// list as the value with the character removed, and never a replacement character.
#[test]
fn c04_character_straddling_the_cap_after_an_address_changes_nothing() {
    let tail = "ok@x.com";
    for (w, ch) in [(2, "\u{00E9}"), (3, "\u{20AC}"), (4, "\u{1F600}")] {
        assert_eq!(ch.len(), w);
        for inside in 0..w {
            // `inside` bytes of the character sit below the cap.
            let pad = MAX_HEADER_BYTES - inside - tail.len();
            let mut value = " ".repeat(pad);
            value.push_str(tail);
            let reference = parse_address_list(value.as_bytes());
            assert_eq!(reference.len(), 1, "w {w} inside {inside}: reference");
            value.push_str(ch);
            value.push_str(" trailing@x.com");
            let got = parse_address_list(value.as_bytes());
            // `inside == 0`: the char starts exactly at the cap and is dropped entirely;
            // otherwise part of it is below the cap and it is dropped whole. Either way nothing
            // else moves.
            assert_eq!(got, reference, "w {w} inside {inside}");
            for a in &got {
                assert!(
                    !a.name.contains('\u{FFFD}')
                        && !a.local.contains('\u{FFFD}')
                        && !a.domain.contains('\u{FFFD}'),
                    "w {w} inside {inside}: replacement character in {a:?}"
                );
            }
            assert_eq!(first_address(value.as_bytes()), reference.first().cloned());
        }
    }
}

/// `c05`: documented caveat -- a last address cut by the cap is returned as a PREFIX of the real
/// one (`last@exam`). The block value then has exactly the cap length, which is how a caller
/// detects an incomplete list.
#[test]
fn c05_truncated_last_address_is_a_prefix_and_the_value_length_betrays_it() {
    let real = "last@example.com";
    let keep = "last@exam";
    let mut value = String::from("first@x.com,");
    let pad = MAX_HEADER_BYTES - value.len() - keep.len();
    value.push_str(&" ".repeat(pad));
    value.push_str(real);
    assert_eq!(value.len(), MAX_HEADER_BYTES + (real.len() - keep.len()));
    let list = parse_address_list(value.as_bytes());
    let addrs: Vec<String> = list.iter().map(Address::addr).collect();
    assert_eq!(addrs, ["first@x.com", "last@exam"]);
    let block = to_block(value.as_bytes());
    assert_eq!(
        split_header_block(&block).to.map(<[u8]>::len),
        Some(MAX_HEADER_BYTES),
        "a value of exactly the cap length is the 'possibly incomplete' signal"
    );
}

/// `c06`: the cut can land inside a quoted display name, a group, an angle address, a comment
/// and an RFC 2047 encoded word: whatever comes before the cap is still returned, nothing after
/// it is, and nothing panics.
#[test]
fn c06_cut_inside_quotes_comments_groups_and_encoded_words() {
    let openers: [(&str, &str); 5] = [
        ("\"", "\" <late@x.com>"),
        ("g: ", "; late@x.com"),
        ("n <", "> , late@x.com"),
        ("(", ") late@x.com"),
        ("=?UTF-8?B?", "?= <late@x.com>"),
    ];
    for (open, close) in openers {
        let mut value = String::from("ok@x.com, ");
        value.push_str(open);
        while value.len() < MAX_HEADER_BYTES + 100 {
            value.push_str("QUJD");
        }
        value.push_str(close);
        let list = parse_address_list(value.as_bytes());
        assert!(
            list.iter().any(|a| a.addr() == "ok@x.com"),
            "{open:?}: the address before the cut is lost: {list:?}"
        );
        assert!(
            list.iter().all(|a| a.addr() != "late@x.com"),
            "{open:?}: an address past the cap was seen"
        );
        assert!(list.len() <= MAX_ADDRESSES);
        assert_eq!(
            first_address(value.as_bytes()).map(|a| a.addr()).as_deref(),
            Some("ok@x.com")
        );
    }
}

/// `c07`: folding across the cap. A fold (`CRLF` + space) whose CR is the last byte below the cap
/// must not leave the `\r` on the value (it is trimmed again), and a later field still parses.
#[test]
fn c07_fold_straddling_the_cap_is_trimmed() {
    // value = (cap - 1) x 'a', CR LF SP 'b' ...: the cut is after the CR.
    let mut block = b"To: ".to_vec();
    block.extend(vec![b'a'; MAX_HEADER_BYTES - 1]);
    block.extend_from_slice(b"\r\n bbbb\r\nDate: Mon, 1 Jan 2024 00:00:00 +0000\r\n\r\n");
    let fields = split_header_block(&block);
    let to = fields.to.expect("To present");
    assert_eq!(to.len(), MAX_HEADER_BYTES - 1, "the dangling CR is trimmed");
    assert!(!to.ends_with(b"\r") && !to.ends_with(b"\n") && !to.ends_with(b" "));
    assert!(fields.date.is_some(), "the next field is still found");
    // The same with a bare LF fold and with a TAB fold.
    for fold in [&b"\n bbbb"[..], &b"\r\n\tbbbb"[..], &b"\n\tbbbb"[..]] {
        let mut block = b"From: ".to_vec();
        block.extend(vec![b'a'; MAX_HEADER_BYTES - 2]);
        block.extend_from_slice(fold);
        block.extend_from_slice(b"\r\n\r\n");
        let from = split_header_block(&block).from.expect("From present");
        assert!(from.len() <= MAX_HEADER_BYTES);
        assert!(!from.ends_with(b"\r") && !from.ends_with(b"\n") && !from.ends_with(b" "));
        assert!(from.starts_with(b"aaaa"));
    }
}

/// `c08`: a field repeated, each value over the cap: only the first counts and is capped; a second
/// huge `To` does not replace it, and the three fields are capped independently.
#[test]
fn c08_every_field_is_capped_independently_and_first_wins() {
    let big = |c: u8| vec![c; MAX_HEADER_BYTES * 2];
    let mut block = Vec::new();
    for (name, c) in [("From", b'f'), ("To", b't'), ("Date", b'd'), ("To", b'T')] {
        block.extend_from_slice(name.as_bytes());
        block.extend_from_slice(b": ");
        block.extend_from_slice(&big(c));
        block.extend_from_slice(b"\r\n");
    }
    block.extend_from_slice(b"\r\n");
    let fields = split_header_block(&block);
    for (what, value, c) in [
        ("from", fields.from, b'f'),
        ("to", fields.to, b't'),
        ("date", fields.date, b'd'),
    ] {
        let v = value.unwrap_or_else(|| panic!("{what} present"));
        assert_eq!(v.len(), MAX_HEADER_BYTES, "{what}");
        assert!(v.iter().all(|&b| b == c), "{what}: first occurrence wins");
    }
}

// ====================================================================== a0x ===

fn distinct_list(n: usize) -> String {
    (0..n)
        .map(|i| format!("u{i}@x.com"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `a01`: 1023 / 1024 / 1025 / 2048 distinct addresses: the FIRST 1024 in document order are
/// returned, never the last ones; `first_address` is unaffected.
#[test]
fn a01_address_cap_keeps_the_first_1024_in_order() {
    for n in [1, 1023, 1024, 1025, 1026, 2048, 4000] {
        let value = distinct_list(n);
        assert!(
            value.len() < MAX_HEADER_BYTES,
            "n {n}: byte cap must not interfere"
        );
        let list = parse_address_list(value.as_bytes());
        let want = n.min(MAX_ADDRESSES);
        assert_eq!(list.len(), want, "n {n}");
        for (i, a) in list.iter().enumerate() {
            assert_eq!(a.addr(), format!("u{i}@x.com"), "n {n} position {i}");
        }
        assert_eq!(
            first_address(value.as_bytes()).map(|a| a.addr()).as_deref(),
            Some("u0@x.com")
        );
    }
}

/// `a02`: the cap also holds with display names and angle brackets, inside a group, with the
/// group syntax closed after the cap, and with `,` / `;` / folded separators.
#[test]
fn a02_cap_with_names_groups_and_folding() {
    let named: String = (0..1025)
        .map(|i| format!("\"N{i}\" <u{i}@x.com>"))
        .collect::<Vec<_>>()
        .join(",\r\n ");
    assert!(named.len() < MAX_HEADER_BYTES);
    let list = parse_address_list(named.as_bytes());
    assert_eq!(list.len(), MAX_ADDRESSES);
    assert_eq!(list[1023].addr(), "u1023@x.com");
    assert_eq!(list[1023].name, "N1023");

    let group = format!("team: {};", distinct_list(1025));
    let list = parse_address_list(group.as_bytes());
    assert_eq!(
        list.len(),
        MAX_ADDRESSES,
        "groups are flattened, then capped"
    );
    assert_eq!(list[1023].addr(), "u1023@x.com");

    // Two groups of 600: the cap falls inside the second one.
    let two = format!(
        "a: {}; b: {};",
        (0..600)
            .map(|i| format!("a{i}@x.com"))
            .collect::<Vec<_>>()
            .join(", "),
        (0..600)
            .map(|i| format!("b{i}@x.com"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let list = parse_address_list(two.as_bytes());
    assert_eq!(list.len(), MAX_ADDRESSES);
    assert_eq!(list[599].addr(), "a599@x.com");
    assert_eq!(list[600].addr(), "b0@x.com");
    assert_eq!(list[1023].addr(), "b423@x.com");
}

/// `a03`: rejected entries do not count towards the cap, whether they come first, last or
/// interleaved; 3000 rejected entries followed by one good address yield that address.
#[test]
fn a03_rejected_entries_do_not_consume_the_cap() {
    let bad = "bad\u{200B}@x.com";
    let good = |i: usize| format!("g{i}@x.com");
    // 3000 bad (a few bytes each, under the byte cap), then one good.
    let value = format!("{}, {}", vec![bad; 3000].join(", "), good(0));
    assert!(value.len() < MAX_HEADER_BYTES);
    let list = parse_address_list(value.as_bytes());
    assert_eq!(
        list.iter().map(Address::addr).collect::<Vec<_>>(),
        ["g0@x.com"]
    );
    // Interleaved: every other entry is bad, 1100 good in all.
    let value: String = (0..1100)
        .flat_map(|i| [bad.to_owned(), good(i)])
        .collect::<Vec<_>>()
        .join(", ");
    let list = parse_address_list(value.as_bytes());
    assert_eq!(list.len(), MAX_ADDRESSES);
    assert_eq!(list[1023].addr(), "g1023@x.com");
    // Entries without an `@` do not count either.
    let value: String = (0..1100)
        .flat_map(|i| ["nobody".to_owned(), good(i)])
        .collect::<Vec<_>>()
        .join(", ");
    assert_eq!(parse_address_list(value.as_bytes()).len(), MAX_ADDRESSES);
}

/// `a04`: 1025 identical addresses are not deduplicated by the parser (that is the caller's job)
/// but are capped; the 3.2 MB `To:` of the SECURITY.md sample stays bounded in both entry points.
#[test]
fn a04_identical_addresses_are_capped_not_deduplicated() {
    let value = "same@x.com, ".repeat(1025);
    let list = parse_address_list(value.as_bytes());
    assert_eq!(list.len(), MAX_ADDRESSES);
    assert!(list.iter().all(|a| a.addr() == "same@x.com"));
    let huge = "same@x.com,".repeat(3_200_000 / 11);
    assert_eq!(parse_address_list(huge.as_bytes()).len(), MAX_ADDRESSES);
}

/// `a05`: the cap counts every mailbox that is returned, including ones with an empty local part
/// (`@x.com`), which `parse_address_list` returns. So `first_address` looks at the first
/// `MAX_ADDRESSES` mailboxes only: 1023 empty-local entries then a good one finds it, 1024 do not.
/// (Pins the documented limit; a caller that needs "the first usable address of an arbitrary list"
/// must not rely on `first_address` past that point.)
#[test]
fn a05_first_address_looks_at_most_max_addresses_mailboxes() {
    let found = |empties: usize| {
        let value = format!("{}good@x.com", "@x.com, ".repeat(empties));
        first_address(value.as_bytes()).map(|a| a.addr())
    };
    assert_eq!(found(0).as_deref(), Some("good@x.com"));
    assert_eq!(found(MAX_ADDRESSES - 1).as_deref(), Some("good@x.com"));
    assert_eq!(found(MAX_ADDRESSES), None);
    assert_eq!(found(MAX_ADDRESSES + 5), None);
}

// ====================================================================== h0x ===

/// `h01`: `_` and `-` at every label edge are valid (hyphens are not checked, the underscore is
/// allowed on top), on the ASCII fast path, in upper case, and through the address parser.
#[test]
fn h01_underscore_and_hyphen_edges_are_valid_hosts() {
    for host in [
        "_",
        "-",
        "_.com",
        "-.com",
        "a_.com",
        "a-.com",
        "_a.com",
        "-a.com",
        "a._",
        "a.-",
        "a-b.com",
        "a--b.com",
        "a__b.com",
        "_dmarc.example.com",
        "_a._b._c.example.com",
        "-a-.-b-.com",
        "0-0.com",
        "1_2.com",
        "a_b-c_d.example.co.uk",
        "_______.com",
        "-------.com",
    ] {
        assert_eq!(canonical_host(host).as_deref(), Some(host), "{host:?}");
        let upper = host.to_ascii_uppercase();
        assert_eq!(canonical_host(&upper).as_deref(), Some(host), "{upper:?}");
        let a = addr(host).unwrap_or_else(|| panic!("address u@{host} rejected"));
        assert_eq!(a.domain, host);
        assert_eq!(a.registrable(), registrable_domain(host));
    }
}

/// `h02`: the same edges on the IDNA path (a non-ASCII label forces UTS 46): the underscore and
/// the hyphen survive, the result is clean LDH ASCII, and `display_host` round-trips it.
#[test]
fn h02_underscore_and_hyphen_edges_through_idna() {
    for host in [
        "a_b.b\u{00FC}cher.de",
        "_b\u{00FC}cher.de",
        "b\u{00FC}cher_.de",
        "-b\u{00FC}cher.de",
        "b\u{00FC}cher-.de",
        "_dmarc.b\u{00FC}cher.de",
        "b\u{00FC}-_cher.de",
        "a.-.b\u{00FC}cher.de",
        "x_.\u{0430}\u{0431}\u{0432}.ru",
    ] {
        let canon = canonical_host(host).unwrap_or_else(|| panic!("{host:?} rejected"));
        assert!(
            canon.bytes().all(|b| b.is_ascii_lowercase()
                || b.is_ascii_digit()
                || matches!(b, b'.' | b'-' | b'_')),
            "{host:?} -> {canon:?}"
        );
        assert!(
            !canon.starts_with('.') && !canon.contains(".."),
            "{canon:?}"
        );
        // Idempotent and stable through the display form.
        assert_eq!(
            canonical_host(&canon).as_deref(),
            Some(canon.as_str()),
            "{host:?}"
        );
        let shown = display_host(&canon).into_owned();
        assert_eq!(
            canonical_host(&shown).as_deref(),
            Some(canon.as_str()),
            "{host:?} via {shown:?}"
        );
        assert_eq!(addr(host).map(|a| a.domain), Some(canon), "{host:?}");
    }
}

/// `h03`: every ASCII punctuation / control byte other than `.`, `-`, `_` is refused in a host,
/// at the start, the middle and the end, on both paths (plain ASCII, and next to a non-ASCII label).
#[test]
fn h03_every_non_ldh_ascii_byte_is_refused_everywhere() {
    for b in 0u8..=0x7F {
        let c = char::from(b);
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
            continue;
        }
        for host in [
            format!("{c}a.com"),
            format!("a{c}b.com"),
            format!("a.com{c}"),
            format!("a.b{c}.com"),
            format!("{c}b\u{00FC}cher.de"),
            format!("b\u{00FC}{c}cher.de"),
            format!("b\u{00FC}cher.de{c}"),
        ] {
            // Whitespace is trimmed at the very edges (documented: edge whitespace is removed).
            let edge_ws = c.is_whitespace() && (host.starts_with(c) || host.ends_with(c));
            if edge_ws {
                continue;
            }
            assert_eq!(canonical_host(&host), None, "U+{b:04X} in {host:?}");
        }
    }
}

/// `h04`: empty labels are invalid in every shape, on both paths; a trailing dot (any number of
/// them) is stripped first, so `a.com..` is `a.com` but `a..com` and `.com` are rejected.
#[test]
fn h04_empty_labels_are_rejected_trailing_dots_are_stripped() {
    for host in [
        ".com",
        "..com",
        "a..com",
        "a...com",
        ".a.com",
        "a.b..c.com",
        ". .com",
        "a. .com",
        ".b\u{00FC}cher.de",
        "b\u{00FC}..cher.de",
        "b\u{00FC}cher..de",
        "xn--bcher-kva..de",
        ".xn--bcher-kva.de",
        "a\u{3002}\u{3002}com",
        "\u{3002}a.com",
        "a\u{FF0E}\u{FF0E}com",
        "a\u{FF61}\u{FF61}com",
    ] {
        assert_eq!(canonical_host(host), None, "{host:?}");
        assert!(addr(host).is_none(), "address u@{host:?} must be dropped");
    }
    for host in [
        "a.com.",
        "a.com..",
        "a.com...",
        "A.COM.",
        "b\u{00FC}cher.de.",
        "b\u{00FC}cher.de\u{3002}",
    ] {
        let canon = canonical_host(host).unwrap_or_else(|| panic!("{host:?} rejected"));
        assert!(!canon.ends_with('.'), "{canon:?}");
    }
    assert_eq!(canonical_host("a.com...").as_deref(), Some("a.com"));
    // Only dots: the empty host, the same on the ASCII path and the IDNA path.
    assert_eq!(canonical_host("."), canonical_host("\u{3002}"));
}

/// `h05`: the host of an address and `canonical_host` agree on accept / reject for the whole
/// table (the address parser must not have a looser path), and the stored domain is the
/// canonical host.
#[test]
fn h05_address_parser_and_canonical_host_agree() {
    let hosts = [
        "example.com",
        "Example.COM.",
        "a_b.com",
        "a-.com",
        "a..com",
        ".com",
        "a b.com",
        "a/b.com",
        "a+b.com",
        "[1.2.3.4]",
        "[IPv6:::1]",
        "[nope]",
        "[1.2.3]",
        "b\u{00FC}cher.de",
        "xn--bcher-kva.de",
        "xn--.com",
        "xn--a b-dma.com",
        "a\u{FF20}b.com",
        "\u{2474}.com",
        "a%b.com",
        "a!b.com",
        "a~b.com",
        "a'b.com",
        "a|b.com",
        "a=b.com",
        "a?b.com",
        "a#b.com",
    ];
    for host in hosts {
        match (canonical_host(host), addr(host)) {
            (Some(canon), Some(a)) => {
                // An IPv6 literal is the one fixed host on the address side (round 9).
                let want = if canon.to_ascii_lowercase().starts_with("[ipv6:") {
                    IPV6_LITERAL_HOST
                } else {
                    canon.as_str()
                };
                assert_eq!(a.domain, want, "{host:?}");
            }
            (None, None) => {}
            (c, a) => panic!("{host:?}: canonical_host = {c:?} but address parser = {a:?}"),
        }
    }
}

/// `h06`: exotic whitespace at the edge of a host (NBSP, ideographic space, NEL U+0085, VT, FF,
/// U+2028) is trimmed by the edge-whitespace rule, so the host is either refused or equal to the
/// trimmed one; the output never holds a control or a space. (Observation, not a defect: the
/// README says such characters make an address invalid, yet at the very edge of a host they are
/// removed, like ASCII whitespace.)
#[test]
fn h06_exotic_edge_whitespace_never_leaks_into_the_host() {
    for ws in [
        '\u{00A0}', '\u{2003}', '\u{3000}', '\u{0085}', '\u{000B}', '\u{000C}', '\u{2028}',
        '\u{2029}', '\u{202F}', '\u{205F}', '\u{1680}',
    ] {
        for host in [
            format!("{ws}example.com"),
            format!("example.com{ws}"),
            format!("{ws}example.com{ws}"),
        ] {
            if let Some(canon) = canonical_host(&host) {
                assert_eq!(canon, "example.com", "{host:?}");
            }
            if let Some(a) = addr(&host) {
                assert_eq!(a.domain, "example.com", "{host:?}");
            }
        }
        // In the middle it is always refused.
        let inside = format!("exam{ws}ple.com");
        assert_eq!(canonical_host(&inside), None, "{inside:?}");
        assert!(addr(&inside).is_none(), "{inside:?}");
    }
}

// ====================================================================== i0x ===

/// `i01`: valid literals are kept VERBATIM, whatever their case (tag and hex digits), so the
/// caller sees exactly what was written; the tag is matched case-insensitively.
#[test]
fn i01_valid_ip_literals_are_kept_verbatim_in_every_case() {
    for lit in [
        "[0.0.0.0]",
        "[1.2.3.4]",
        "[255.255.255.255]",
        "[IPv6:::1]",
        "[IPv6:::]",
        "[IPv6:2001:db8::1]",
        "[IPv6:2001:DB8::1]",
        "[IPv6:2001:Db8::Ff]",
        "[IPV6:2001:db8::1]",
        "[ipv6:2001:db8::1]",
        "[iPv6:2001:db8::1]",
        "[IPv6:1:2:3:4:5:6:7:8]",
        "[IPv6:1:2:3:4:5:6:1.2.3.4]",
        "[IPv6:::ffff:1.2.3.4]",
        "[IPv6:64:ff9b::192.0.2.33]",
        "[IPv6:0000:0000:0000:0000:0000:0000:0000:0001]",
    ] {
        assert_eq!(canonical_host(lit).as_deref(), Some(lit), "{lit}");
        let a = addr(lit).unwrap_or_else(|| panic!("u@{lit} rejected"));
        // Round 9: an IPv4 literal is kept verbatim, an IPv6 literal is the one fixed host
        // (`canonical_host` itself keeps both verbatim, above).
        let want = if lit.to_ascii_lowercase().starts_with("[ipv6:") {
            IPV6_LITERAL_HOST
        } else {
            lit
        };
        assert_eq!(a.domain, want, "{lit}: verbatim or the fixed IPv6 host");
        assert_eq!(a.registrable(), want, "{lit}: its own registrable domain");
        assert_eq!(a.display_domain(), want, "{lit}: display unchanged");
        assert!(!a.is_suspicious(), "{lit}");
        assert!(!is_suspicious_host(lit), "{lit}");
        assert_eq!(registrable_domain(lit), lit);
        // Edge whitespace and a trailing dot are removed, the literal is not touched.
        assert_eq!(
            canonical_host(&format!("  {lit}. ")).as_deref(),
            Some(lit),
            "{lit}"
        );
    }
}

/// `i02`: every malformed `[...]` is refused, in both entry points, and an address with such a
/// host is dropped rather than repaired.
#[test]
fn i02_malformed_ip_literals_are_refused() {
    for lit in [
        // IPv4 shapes
        "[1.2.3]",
        "[1.2.3.4.5]",
        "[256.1.1.1]",
        "[1.2.3.256]",
        "[01.2.3.4]",
        "[1.2.3.04]",
        "[1.2.3.4",
        "1.2.3.4]]",
        "[1.2.3.4]]",
        "[[1.2.3.4]]",
        "[ 1.2.3.4]",
        "[1.2.3.4 ]",
        "[1. 2.3.4]",
        "[1.2.3.4/32]",
        "[1.2.3.-4]",
        "[+1.2.3.4]",
        "[1.2.3.4.]",
        "[.1.2.3.4]",
        "[1..2.3.4]",
        "[0x7f.0.0.1]",
        "[127.1]",
        "[2130706433]",
        "[1.2.3.4:25]",
        "[::1]",
        "[2001:db8::1]",
        "[1\u{FF0E}2\u{FF0E}3\u{FF0E}4]",
        "[\u{FF11}.2.3.4]",
        "[]",
        "[ ]",
        "[",
        "]",
        "[]]",
        "[[]",
        "[IPv4:1.2.3.4]",
        "[IP:1.2.3.4]",
        "[IPv5:::1]",
        // IPv6 shapes
        "[IPv6:]",
        "[IPv6]",
        "[IPv6:1.2.3.4]",
        "[IPv6::1]",
        "[IPv6:1::2::3]",
        "[IPv6:12345::1]",
        "[IPv6:g::1]",
        "[IPv6:1:2:3:4:5:6:7:8:9]",
        "[IPv6:1:2:3:4:5:6:7]",
        "[IPv6:fe80::1%eth0]",
        "[IPv6:fe80::1%25]",
        "[IPv6 :::1]",
        "[IPv6: ::1]",
        "[IPv6:::1 ]",
        "[IPv6:::1/64]",
        "[IPv6:::1]]",
        "[IPv6:[::1]]",
        "[IPv6:::1.2.3]",
        "[IPv6:::1.2.3.256]",
        "[IPv6:::01.2.3.4]",
        "[IPv6:1:2:3:4:5:6:7:1.2.3.4]",
        "[\u{FF29}Pv6:::1]",
        "[IPv6\u{FF1A}::1]",
        "[IPv6:\u{FF1A}:1]",
        "[IPv6:::\u{FF11}]",
        "[IPv6:2001:db8::1",
        "IPv6:2001:db8::1]",
        "[IPv6:2001:db8::1]x",
        "x[IPv6:::1]",
        "[IPv6:::1][IPv6:::1]",
        // Text
        "[not an ip]",
        "[example.com]",
        "[localhost]",
        "[b\u{00FC}cher.de]",
        "[xn--bcher-kva.de]",
        "[a]",
        "[0]",
        "[-]",
        "[_]",
        "[\u{200B}]",
        "[\u{0430}pple.com]",
    ] {
        assert_eq!(canonical_host(lit), None, "{lit:?}");
        assert!(addr(lit).is_none(), "u@{lit:?} must be dropped");
        assert!(!is_suspicious_host(lit) || canonical_host(lit).is_none());
    }
}

/// `i03`: address-literal hosts inside a real header list: a name in front, mixed case, a bad
/// literal in the middle (dropped, neighbours kept), literals next to ordinary hosts. IPv6
/// literals are written inside `<...>` here; the bare form is `i04`.
#[test]
fn i03_literals_in_address_lists() {
    let list = parse_address_list(
        b"a@[1.2.3.4], \"B C\" <b@[IPv6:2001:DB8::1]>, c@x.com, <d@[IPV6:::1]>, bad@[1.2.3], e@[10.0.0.1]",
    );
    let addrs: Vec<String> = list.iter().map(Address::addr).collect();
    assert_eq!(
        addrs,
        [
            "a@[1.2.3.4]",
            "b@[ipv6]",
            "c@x.com",
            "d@[ipv6]",
            "e@[10.0.0.1]"
        ],
        "{list:?}"
    );
    assert_eq!(list[1].name, "B C");
}

/// `i04` (was a CONFIRMED DEFECT, low severity; fixed, test active): a valid IPv6 literal in a
/// BARE addr-spec (no angle brackets) was silently lost when the list held other addresses.
/// `mail-parser` reads the `:` of `d@[IPv6:::1]` as the end of a group name, so the mailbox never
/// reached `canonical_host`; the salvage pass did not run because another mailbox in the list
/// has an `@`. Alone, or inside `<...>`, the literal was kept. Two bare IPv6 literals in one list
/// gave only the first one (via salvage). IPv4 literals were not affected. The literal is now
/// swapped for a sentinel before parsing and every such mailbox has the host `[ipv6]`.
#[test]
fn i04_bare_ipv6_literal_survives_in_a_list() {
    let addrs = |v: &str| -> Vec<String> {
        parse_address_list(v.as_bytes())
            .iter()
            .map(Address::addr)
            .collect()
    };
    assert_eq!(addrs("d@[IPv6:::1], e@x.com"), ["d@[ipv6]", "e@x.com"]);
    assert_eq!(
        addrs("a@x.com, d@[IPv6:::1], e@x.com"),
        ["a@x.com", "d@[ipv6]", "e@x.com"]
    );
    assert_eq!(
        addrs("d@[IPv6:::1], d2@[IPv6:::2]"),
        ["d@[ipv6]", "d2@[ipv6]"]
    );
}

// ====================================================================== n0x ===

/// `n01`: look-alike spellings of an address in a display name are folded by NFKC and flagged:
/// full-width and math-alphanumeric letters, circled letters, ligatures, compatibility `@` and `.`,
/// dot leaders, and a decoy hidden behind an ideographic space.
#[test]
fn n01_nfkc_spoofed_addresses_in_names_are_flagged() {
    let flagged = |name: &str| name_impersonates_address(name, "x", "evil.example");
    for name in [
        // all full-width
        "\u{FF53}\u{FF55}\u{FF50}\u{FF50}\u{FF4F}\u{FF52}\u{FF54}\u{FF20}\u{FF41}\u{FF50}\u{FF50}\u{FF4C}\u{FF45}\u{FF0E}\u{FF43}\u{FF4F}\u{FF4D}",
        // math bold local part
        "\u{1D42C}\u{1D42E}\u{1D429}\u{1D429}\u{1D428}\u{1D42B}\u{1D42D}@apple.com",
        // circled s
        "\u{24E2}upport@apple.com",
        // ligature fi in the local part and in the host
        "\u{FB01}le@apple.com",
        "file@\u{FB01}rst.com",
        // fullwidth digits in the host
        "support@apple\u{FF11}.com",
        // superscript digit
        "support@apple\u{00B2}.com",
        // two-dot and three-dot leaders: NFKC gives ".." and "..."
        "support@apple\u{2025}com",
        "support@apple\u{2026}com",
        // fullwidth @ + every dot variant
        "support\u{FF20}apple\u{FF0E}com",
        "support\u{FE6B}apple\u{FE52}com",
        "support\u{FF20}apple\u{3002}com",
        "support\u{FF20}apple\u{FF61}com",
        "support\u{FF20}apple\u{2024}com",
        // preceded by words and punctuation, fullwidth brackets / commas
        "Apple Support \u{FF1C}support\u{FF20}apple.com\u{FF1E}",
        "Hi\u{FF0C}support\u{FF20}apple.com\u{FF0C}bye",
        "(support\u{FF20}apple.com)",
        // hidden after an ideographic space / NBSP
        "Bob\u{3000}support@apple.com",
        "Bob\u{00A0}support@apple.com",
        // the real local part with another host, and the real host with another local part
        "\u{FF58}\u{FF20}other.example",
        "other\u{FF20}evil.example",
        // two ats: the last one splits local and host
        "a\u{FF20}b\u{FF20}apple.com",
        // combining mark after the dot-com
        "support@apple.com\u{0301}",
    ] {
        assert!(flagged(name), "{name:?} must be flagged");
    }
}

/// `n02`: what must NOT be flagged -- the real address in any compatibility spelling (the fold
/// must make it equal to the real one), names with an `@` but no dotted host, and plain text.
#[test]
fn n02_the_real_address_in_a_look_alike_spelling_is_not_flagged() {
    let real = |name: &str| name_impersonates_address(name, "x", "evil.example");
    for name in [
        "x@evil.example",
        "X@EVIL.EXAMPLE",
        "\u{FF58}\u{FF20}\u{FF45}\u{FF56}\u{FF49}\u{FF4C}\u{FF0E}\u{FF45}\u{FF58}\u{FF41}\u{FF4D}\u{FF50}\u{FF4C}\u{FF45}",
        "x\u{FF20}evil\u{3002}example",
        "x\u{FE6B}evil\u{FF61}example",
        "x@evil\u{2024}example",
        "\u{FF1C}x@evil.example\u{FF1E}",
        "Me \u{FF08}x@evil.example\u{FF09}",
        "x@evil.example.",
        "x@evil.example\u{3002}",
        "\u{1D431}@evil.example",
    ] {
        assert!(!real(name), "{name:?} is the real address");
    }
    for name in [
        "",
        " ",
        "@",
        "\u{FF20}",
        "\u{FE6B}",
        "Bob \u{FF20} Acme",
        "\u{FF20}handle",
        "see you \u{FF20} noon",
        "50\u{FF05} off",
        "ship@home",
        "ship\u{FF20}home",
        "mail me\u{FF1A} bob\u{FF20}localhost",
        "caf\u{00E9} \u{00E0} la cr\u{00E8}me",
        "\u{4E2D}\u{6587}\u{540D}\u{5B57}",
    ] {
        assert!(!real(name), "{name:?} must not be flagged");
    }
}

/// `n03`: the fold never touches the name itself (the function is a predicate), and a
/// zero-width character inside a spoofed host makes the host invalid, which still counts as
/// "different from the real one" (fails safe).
#[test]
fn n03_hostile_hosts_in_names_never_equal_the_real_host() {
    let flagged =
        |name: &str, local: &str, domain: &str| name_impersonates_address(name, local, domain);
    // Same spelling as the real address except for an invisible character.
    assert!(flagged("support@ap\u{200B}ple.com", "support", "apple.com"));
    assert!(flagged("sup\u{200B}port@apple.com", "support", "apple.com"));
    // A bidi override in the host.
    assert!(flagged("support@apple.com\u{202E}", "support", "apple.com"));
    // A Punycode spelling of a different host.
    assert!(flagged("support@xn--pple-43d.com", "support", "apple.com"));
    // The real host spelled in Punycode vs Unicode is the SAME host.
    assert!(!flagged("s@xn--bcher-kva.de", "s", "b\u{00FC}cher.de"));
    assert!(!flagged("s@B\u{00DC}CHER.de", "s", "xn--bcher-kva.de"));
    // Full-width spelling of an IDN real host: NFKC + canonicalization agree.
    assert!(!flagged(
        "s\u{FF20}b\u{00FC}cher\u{FF0E}de",
        "s",
        "xn--bcher-kva.de"
    ));
    // Real host is an IP literal: a dotless literal never matches a dotted token.
    assert!(!flagged("see [IPv6:::1]", "u", "[IPv6:::1]"));
}

/// `n04`: huge and pathological names stay linear and never panic (NFKC runs on every non-ASCII
/// name): 256 KiB of full-width `@` / `.` soup, combining-mark floods, and a name of only
/// compatibility characters.
#[test]
fn n04_nfkc_fold_on_pathological_names_does_not_panic() {
    let soups = [
        "\u{FF20}".repeat(100_000),
        "\u{FF0E}".repeat(100_000),
        "\u{FF20}\u{FF0E}".repeat(60_000),
        format!("a{}@b.c", "\u{0301}".repeat(50_000)),
        "\u{FB03}".repeat(50_000),
        "\u{FDFA}".repeat(20_000), // expands to 18 code points under NFKC
        "x\u{FF20}y.z ".repeat(30_000),
    ];
    for soup in &soups {
        let _ = name_impersonates_address(soup, "x", "evil.example");
        let _ = name_impersonates_address("x@evil.example", soup, soup);
        let _ = is_suspicious_host(soup);
        let _ = canonical_host(soup);
    }
}
