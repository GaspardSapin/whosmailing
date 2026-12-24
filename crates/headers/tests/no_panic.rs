//! No-panic properties of `docs/specs/01-core-model.md` §4: arbitrary bytes (≤ 4 KiB) into every
//! public function never panic, plus near-valid generated field values (encoded words with bad
//! charsets / bad base64 / truncation, unbalanced quotes and brackets, folding) and deterministic
//! pathological inputs (deep nesting, huge inputs) that could overflow the stack or go quadratic.
//!
//! Beyond "no panic", generated outputs are checked against the §4 normalization invariants that
//! hold for ANY input:
//! - local part and host contain no ASCII uppercase (IP literals `[...]` excepted),
//! - `addr()` ≤ 320 bytes,
//! - name ≤ 256 chars, trimmed, no CR/LF/TAB, no double space,
//! - `registrable()` / `registrable_domain` return a subslice of the host,
//! - `first_address` == first list entry with a non-empty local part (when the list has one),
//! - split values are subslices of the block, results are deterministic.

use std::time::{Duration, Instant};

use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;
use whosmailing_headers::{
    Address, MAX_ADDRESSES, MAX_HEADER_BYTES, first_address, parse_address_list, parse_date,
    registrable_domain, split_header_block,
};

/// `PROPTEST_CASES` (env) overrides the per-block default case count.
fn config(cases: u32) -> ProptestConfig {
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(cases);
    ProptestConfig {
        cases,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
            "tests/proptest-regressions/no_panic.txt",
        ))),
        ..ProptestConfig::default()
    }
}

fn is_subslice(outer: &[u8], inner: &[u8]) -> bool {
    if inner.is_empty() {
        return true;
    }
    let o = outer.as_ptr_range();
    let i = inner.as_ptr_range();
    o.start <= i.start && i.end <= o.end
}

fn check_address(a: &Address) -> Result<(), TestCaseError> {
    prop_assert!(
        !a.local.bytes().any(|b| b.is_ascii_uppercase()),
        "local part not lowercased: {a:?}"
    );
    if !a.domain.starts_with('[') {
        prop_assert!(
            !a.domain.bytes().any(|b| b.is_ascii_uppercase()),
            "host not lowercased: {a:?}"
        );
    }
    prop_assert!(
        a.addr().len() <= 320,
        "address > 320 bytes not rejected: {}",
        a.addr().len()
    );
    prop_assert!(
        a.name.chars().count() <= 256,
        "name > 256 chars: {}",
        a.name.chars().count()
    );
    prop_assert_eq!(
        a.name.trim_matches(' '),
        a.name.as_str(),
        "name not trimmed: {:?}",
        a
    );
    prop_assert!(
        !a.name.contains(['\r', '\n', '\t']) && !a.name.contains("  "),
        "name whitespace not collapsed: {a:?}"
    );
    let reg = a.registrable();
    prop_assert!(
        is_subslice(a.domain.as_bytes(), reg.as_bytes()),
        "registrable() {reg:?} not a subslice of {:?}",
        a.domain
    );
    Ok(())
}

fn check_value(value: &[u8]) -> Result<(), TestCaseError> {
    let list = parse_address_list(value);
    for a in &list {
        check_address(a)?;
    }
    let first = first_address(value);
    if let Some(f) = &first {
        check_address(f)?;
        prop_assert!(
            !f.local.is_empty(),
            "first_address returned an empty local part: {f:?}"
        );
    }
    if let Some(expected) = list.iter().find(|a| !a.local.is_empty()) {
        prop_assert_eq!(
            first.as_ref(),
            Some(expected),
            "first_address disagrees with list"
        );
    }
    prop_assert_eq!(
        &parse_address_list(value),
        &list,
        "parse_address_list not deterministic"
    );
    let _ = parse_date(value);
    let lossy = String::from_utf8_lossy(value);
    let reg = registrable_domain(&lossy);
    prop_assert!(
        is_subslice(lossy.as_bytes(), reg.as_bytes()),
        "registrable_domain not a subslice"
    );
    Ok(())
}

fn check_block(block: &[u8]) -> Result<(), TestCaseError> {
    let f = split_header_block(block);
    for v in [f.from, f.to, f.date].into_iter().flatten() {
        prop_assert!(
            is_subslice(block, v),
            "split value not a subslice of the block"
        );
        check_value(v)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Near-valid generators
// ---------------------------------------------------------------------------------------------

fn token() -> impl Strategy<Value = Vec<u8>> {
    let fixed: Vec<&'static [u8]> = vec![
        b"=?",
        b"?=",
        b"?B?",
        b"?Q?",
        b"?b?",
        b"?q?",
        b"UTF-8",
        b"utf-8",
        b"ISO-8859-1",
        b"X-UNKNOWN",
        b"windows-1252",
        b"ISO-2022-JP",
        b"UTF-8*fr",
        b"=?UTF-8?B?w4lsb2RpZQ==?=",
        b"=?UTF-8?B?@@@?=",
        b"=?UTF-8?B?w4l",
        b"=?UTF-8?Q?caf=C3",
        b"=?X?Q?=FF?=",
        b"=C3=A9",
        b"=",
        b"==",
        b"_",
        b"\"",
        b"\\\"",
        b"\\",
        b"'",
        b"<",
        b">",
        b"<>",
        b"@",
        b"@@",
        b",",
        b";",
        b":",
        b"(",
        b")",
        b"[",
        b"]",
        b".",
        b"..",
        b" ",
        b"\t",
        b"\r\n ",
        b"\r\n\t",
        b"\n ",
        b"\r\n",
        b"\n",
        b"\r",
        b"a",
        b"John",
        b"Doe",
        b"john@example.com",
        b"A@X.COM",
        b"x.com",
        b"bbc.co.uk",
        b"github.io",
        b"xn--bcher-kva.de",
        "B\u{fc}cher.de".as_bytes(),
        "\u{c9}lodie".as_bytes(),
        b"\xe9",
        b"\xff",
        b"\0",
        b"[192.168.0.1]",
        b"[IPv6:::1]",
        b"undisclosed-recipients:;",
        b"team:",
        b"MAILER-DAEMON",
    ];
    prop_oneof![
        8 => proptest::sample::select(fixed).prop_map(<[u8]>::to_vec),
        1 => proptest::collection::vec(any::<u8>(), 1..8),
        1 => "[a-zA-Z0-9+/=._-]{1,12}".prop_map(String::into_bytes),
    ]
}

fn near_valid_value() -> impl Strategy<Value = Vec<u8>> {
    proptest::collection::vec(token(), 0..48).prop_map(|parts| parts.concat())
}

fn header_name() -> impl Strategy<Value = Vec<u8>> {
    let names: Vec<&'static [u8]> = vec![
        b"From",
        b"FROM",
        b"from",
        b"To",
        b"tO",
        b"Date",
        b"DATE",
        b"Reply-To",
        b"From-X",
        b"X-To",
        b"Subject",
        b"",
        b" From",
        b"From ",
        b"\tTo",
    ];
    proptest::sample::select(names).prop_map(<[u8]>::to_vec)
}

fn near_valid_block() -> impl Strategy<Value = Vec<u8>> {
    let line = (
        header_name(),
        prop_oneof![Just(&b":"[..]), Just(&b": "[..]), Just(&b""[..])],
        near_valid_value(),
        prop_oneof![
            Just(&b"\r\n"[..]),
            Just(&b"\n"[..]),
            Just(&b"\r"[..]),
            Just(&b""[..])
        ],
    )
        .prop_map(|(n, sep, v, eol)| [n.as_slice(), sep, v.as_slice(), eol].concat());
    proptest::collection::vec(line, 0..8).prop_map(|lines| lines.concat())
}

// ---------------------------------------------------------------------------------------------
// Properties
// ---------------------------------------------------------------------------------------------

proptest! {
    #![proptest_config(config(2048))]

    #[test]
    fn arbitrary_bytes_into_every_function(bytes in proptest::collection::vec(any::<u8>(), 0..=4096)) {
        check_value(&bytes)?;
        check_block(&bytes)?;
    }

    #[test]
    fn arbitrary_string_into_registrable_domain(host in any::<String>()) {
        let got = registrable_domain(&host);
        prop_assert!(is_subslice(host.as_bytes(), got.as_bytes()));
        prop_assert_eq!(registrable_domain(&host), got);
    }

    #[test]
    fn hostlike_string_into_registrable_domain(host in "[a-zA-Z0-9.\\-\\[\\]:\u{fc}\u{440}]{0,64}") {
        let got = registrable_domain(&host);
        prop_assert!(is_subslice(host.as_bytes(), got.as_bytes()));
    }

    #[test]
    fn arbitrary_address_struct_methods(
        name in any::<String>(), local in any::<String>(), domain in any::<String>()
    ) {
        let a = Address { name, local, domain };
        let addr = a.addr();
        if a.domain.is_empty() {
            prop_assert_eq!(addr, a.local.clone());
        } else {
            prop_assert_eq!(addr, format!("{}@{}", a.local, a.domain));
        }
        prop_assert!(is_subslice(a.domain.as_bytes(), a.registrable().as_bytes()));
    }
}

proptest! {
    #![proptest_config(config(4096))]

    #[test]
    fn near_valid_field_values(value in near_valid_value()) {
        check_value(&value)?;
    }

    #[test]
    fn near_valid_header_blocks(block in near_valid_block()) {
        check_block(&block)?;
    }

    #[test]
    fn near_valid_with_good_address_suffix_is_found(prefix in near_valid_value()) {
        // A well-formed trailing mailbox after arbitrary junk must never crash anything.
        let mut v = prefix;
        v.extend_from_slice(b", <tail@example.com>");
        check_value(&v)?;
    }
}

// ---------------------------------------------------------------------------------------------
// Deterministic pathological inputs (stack depth, quadratic behaviour, huge inputs)
// ---------------------------------------------------------------------------------------------

/// Generous bound: these run in debug builds; a quadratic algorithm on 1 MiB blows far past it.
const SLOW: Duration = Duration::from_secs(5);

fn run_all(label: &str, input: &[u8]) {
    let t = Instant::now();
    let list = parse_address_list(input);
    let first = first_address(input);
    let _ = parse_date(input);
    let _ = split_header_block(input);
    let lossy = String::from_utf8_lossy(input);
    let _ = registrable_domain(&lossy);
    let el = t.elapsed();
    for a in list.iter().chain(first.iter()) {
        assert!(
            a.addr().len() <= 320,
            "{label}: address > 320 bytes: {}",
            a.addr().len()
        );
        assert!(a.name.chars().count() <= 256, "{label}: name > 256 chars");
    }
    assert!(el < SLOW, "{label}: took {el:?}");
}

const MIB: usize = 1 << 20;

#[test]
fn deep_parentheses_comment() {
    run_all("100k '('", &b"(".repeat(100_000));
    let mut v = b"(".repeat(50_000);
    v.extend_from_slice(b"a@x.com");
    v.extend(b")".repeat(50_000));
    run_all("balanced 50k comment", &v);
}

#[test]
fn deep_quotes_and_angles() {
    run_all("100k '\"'", &b"\"".repeat(100_000));
    run_all("100k '<'", &b"<".repeat(100_000));
    run_all("100k '>'", &b">".repeat(100_000));
    run_all("100k '<@>'", &b"<@>".repeat(100_000));
    run_all("100k '\\'", &b"\\".repeat(100_000));
}

#[test]
fn deep_group_nesting() {
    run_all("100k ':'", &b"g:".repeat(100_000));
    run_all("100k ';'", &b";".repeat(100_000));
    run_all("100k 'g: a@x.com;'", &b"g: a@x.com;".repeat(50_000));
}

#[test]
fn many_encoded_words() {
    run_all("50k '=?'", &b"=?".repeat(50_000));
    run_all(
        "20k valid encoded words",
        &b"=?UTF-8?Q?ab?= ".repeat(20_000),
    );
    run_all("20k bad base64", &b"=?UTF-8?B?@@@?= ".repeat(20_000));
    run_all("20k unknown charset", &b"=?X-FOO?Q?=FF?= ".repeat(20_000));
    let mut v = b"=?UTF-8?B?".to_vec();
    v.extend(b"w4ls".repeat(MIB / 4));
    run_all("1 MiB unterminated base64 word", &v);
}

#[test]
fn huge_single_tokens() {
    let mut v = b"a".repeat(MIB);
    v.extend_from_slice(b"@x.com");
    run_all("1 MiB local part", &v);
    assert!(
        parse_address_list(&v).is_empty(),
        "1 MiB address must be rejected (> 320 bytes)"
    );
    assert!(
        first_address(&v).is_none(),
        "1 MiB address must be rejected (> 320 bytes)"
    );

    let mut v = b"\"".to_vec();
    v.extend(b"n".repeat(MIB));
    v.extend_from_slice(b"\" <a@x.com>");
    run_all("1 MiB quoted name", &v);
    // F4: the address sits past MAX_HEADER_BYTES, so it is never seen.
    assert!(first_address(&v).is_none(), "address past the header cap");

    // A long name that still fits in the cap is truncated to 256 chars.
    let mut v = b"\"".to_vec();
    v.extend(b"n".repeat(MAX_HEADER_BYTES / 2));
    v.extend_from_slice(b"\" <a@x.com>");
    let a = first_address(&v).expect("a@x.com after a 32 KiB name");
    assert_eq!(a.addr(), "a@x.com");
    assert_eq!(a.name.chars().count(), 256);
}

#[test]
fn huge_separator_runs() {
    run_all("1 MiB ','", &b",".repeat(MIB));
    run_all("1 MiB '@'", &b"@".repeat(MIB));
    run_all("1 MiB ' '", &b" ".repeat(MIB));
    run_all("1 MiB '\\xff'", &vec![0xffu8; MIB]);
    run_all("1 MiB NUL", &vec![0u8; MIB]);
    run_all("1 MiB CRLF-space folds", &b"\r\n ".repeat(MIB / 3));
}

/// Salvage scans for `<…@…>` then for a token with `@`: make sure a naive rescan-per-`<` is not
/// quadratic.
#[test]
fn salvage_worst_case() {
    let mut v = b"\"".to_vec();
    v.extend(b"<a ".repeat(MIB / 3));
    v.extend_from_slice(b"<z@x.com>");
    run_all("1 MiB unclosed '<' then address", &v);
}

#[test]
fn huge_block() {
    let mut b = Vec::new();
    for i in 0..50_000 {
        b.extend_from_slice(format!("X-H{i}: v\r\n").as_bytes());
    }
    b.extend_from_slice(b"From: a@x.com,\r\n");
    b.extend(b" b@y.com,\r\n".repeat(50_000));
    let t = Instant::now();
    let f = split_header_block(&b);
    let el = t.elapsed();
    assert!(el < SLOW, "huge block took {el:?}");
    let from = f.from.expect("From present after 50k other headers");
    assert!(is_subslice(&b, from));
    // F4: the value is cut at MAX_HEADER_BYTES and the list at MAX_ADDRESSES
    // (it held 50 001 mailboxes before the caps).
    assert!(
        from.len() <= MAX_HEADER_BYTES,
        "From is {} bytes",
        from.len()
    );
    let n = parse_address_list(from).len();
    assert_eq!(
        n, MAX_ADDRESSES,
        "folded From with 50 001 mailboxes, capped"
    );
}

/// Shrunk counterexample found by `arbitrary_bytes_into_every_function` (100k cases): an address
/// longer than the 320-byte cap is returned. Kept as a deterministic regression.
#[test]
fn regression_address_cap_from_proptest() {
    let input: &[u8] = &[
        10, 0, 60, 14, 0, 0, 128, 0, 0, 128, 0, 200, 190, 0, 0, 0, 128, 0, 0, 0, 128, 0, 128, 0,
        194, 128, 64, 0, 0, 128, 128, 128, 128, 128, 128, 128, 0, 0, 0, 0, 0, 128, 128, 0, 128,
        128, 128, 0, 0, 128, 0, 0, 128, 128, 0, 128, 0, 0, 128, 0, 128, 128, 0, 0, 0, 128, 0, 0,
        128, 0, 0, 128, 128, 128, 128, 0, 0, 128, 0, 0, 0, 0, 0, 0, 0, 128, 0, 128, 128, 128, 128,
        0, 128, 0, 0, 128, 0, 128, 0, 128, 128, 128, 0, 0, 128, 0, 128, 0, 128, 194, 128, 0, 0, 63,
        0, 128, 0, 128, 128, 0, 128, 0, 0, 128, 0, 0, 128, 0, 128, 128, 0, 128, 128, 128, 0, 128,
        128, 0, 128, 0, 128, 0, 0, 128, 128, 0, 0, 0, 128, 128, 0, 0, 128, 65, 0, 0, 128, 128, 0,
        0, 128, 194, 128, 128, 128, 0, 194, 128, 0, 128, 128, 128, 0, 128, 0, 62,
    ];
    let list = parse_address_list(input);
    let first = first_address(input);
    for a in list.iter().chain(first.iter()) {
        assert!(
            a.addr().len() <= 320,
            "address {} bytes > 320: {a:?}",
            a.addr().len()
        );
    }
}
