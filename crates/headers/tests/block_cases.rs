//! Header-block splitting (`split_header_block`) and `Date` parsing (`parse_date`) cases of
//! `docs/specs/01-core-model.md` §4, plus adversarial blocks.
//!
//! Contract: `split_header_block` splits a `BODY.PEEK[HEADER.FIELDS (FROM TO DATE)]` block; names are
//! case-insensitive, the first occurrence wins, values include folded continuation lines, never
//! panics. Values are compared after trimming ASCII whitespace (the spec does not say whether the
//! leading space / trailing CRLF are part of the value) and checked end-to-end through the parsers.

use whosmailing_headers::{
    HeaderFields, first_address, parse_address_list, parse_date, split_header_block,
};

const TS: i64 = 1_234_567_890; // Fri, 13 Feb 2009 23:31:30 UTC

fn text(v: Option<&[u8]>) -> Option<String> {
    v.map(|b| String::from_utf8_lossy(b).trim().to_string())
}

fn dump(f: &HeaderFields<'_>) -> String {
    format!(
        "from={:?} to={:?} date={:?}",
        text(f.from),
        text(f.to),
        text(f.date)
    )
}

#[track_caller]
fn assert_field(name: &str, got: Option<&[u8]>, expected: Option<&str>, f: &HeaderFields<'_>) {
    assert_eq!(text(got).as_deref(), expected, "field {name}: {}", dump(f));
}

#[track_caller]
fn assert_subslice(block: &[u8], v: Option<&[u8]>) {
    if let Some(v) = v {
        if v.is_empty() {
            return;
        }
        let b = block.as_ptr_range();
        let s = v.as_ptr_range();
        assert!(
            b.start <= s.start && s.end <= b.end,
            "value is not a subslice of the block"
        );
    }
}

#[track_caller]
fn split(block: &[u8]) -> HeaderFields<'_> {
    let f = split_header_block(block);
    assert_subslice(block, f.from);
    assert_subslice(block, f.to);
    assert_subslice(block, f.date);
    f
}

fn addrs(v: Option<&[u8]>) -> Vec<String> {
    v.map(|b| parse_address_list(b).iter().map(|a| a.addr()).collect())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------
// Spec §4 block cases
// ---------------------------------------------------------------------------------------------

#[test]
fn typical_imap_block_crlf() {
    let block = b"From: \"Alice\" <alice@x.com>\r\nTo: bob@y.com\r\nDate: Fri, 13 Feb 2009 23:31:30 +0000\r\n\r\n";
    let f = split(block);
    assert_field("from", f.from, Some("\"Alice\" <alice@x.com>"), &f);
    assert_field("to", f.to, Some("bob@y.com"), &f);
    assert_field("date", f.date, Some("Fri, 13 Feb 2009 23:31:30 +0000"), &f);
    assert_eq!(parse_date(f.date.unwrap()), Some(TS));
    assert_eq!(first_address(f.from.unwrap()).unwrap().name, "Alice");
}

#[test]
fn names_case_insensitive_upper() {
    let block = b"FROM: a@x.com\r\nTO: b@y.com\r\nDATE: Fri, 13 Feb 2009 23:31:30 +0000\r\n\r\n";
    let f = split(block);
    assert_field("from", f.from, Some("a@x.com"), &f);
    assert_field("to", f.to, Some("b@y.com"), &f);
    assert_field("date", f.date, Some("Fri, 13 Feb 2009 23:31:30 +0000"), &f);
}

#[test]
fn names_case_insensitive_lower_and_mixed() {
    let block = b"from: a@x.com\r\ntO: b@y.com\r\ndAtE: Fri, 13 Feb 2009 23:31:30 +0000\r\n";
    let f = split(block);
    assert_field("from", f.from, Some("a@x.com"), &f);
    assert_field("to", f.to, Some("b@y.com"), &f);
    assert_field("date", f.date, Some("Fri, 13 Feb 2009 23:31:30 +0000"), &f);
}

#[test]
fn from_twice_first_wins() {
    let block = b"From: first@x.com\r\nTo: b@y.com\r\nFrom: second@z.com\r\n\r\n";
    let f = split(block);
    assert_field("from", f.from, Some("first@x.com"), &f);
}

#[test]
fn missing_to() {
    let block = b"From: a@x.com\r\nDate: Fri, 13 Feb 2009 23:31:30 +0000\r\n\r\n";
    let f = split(block);
    assert_field("from", f.from, Some("a@x.com"), &f);
    assert_field("to", f.to, None, &f);
    assert!(f.date.is_some(), "{}", dump(&f));
}

#[test]
fn lf_only_line_endings() {
    let block = b"From: a@x.com\nTo: b@y.com\nDate: Fri, 13 Feb 2009 23:31:30 +0000\n\n";
    let f = split(block);
    assert_field("from", f.from, Some("a@x.com"), &f);
    assert_field("to", f.to, Some("b@y.com"), &f);
    assert_eq!(parse_date(f.date.expect("date")), Some(TS));
}

// ---------------------------------------------------------------------------------------------
// Folding
// ---------------------------------------------------------------------------------------------

#[test]
fn folded_from_crlf_space() {
    let block = b"From: John\r\n Doe <j@x.com>\r\nTo: b@y.com\r\n\r\n";
    let f = split(block);
    let a = first_address(f.from.expect("from")).expect("address");
    assert_eq!(a.addr(), "j@x.com");
    assert_eq!(a.name, "John Doe");
    assert_field("to", f.to, Some("b@y.com"), &f);
}

#[test]
fn folded_to_multiple_continuations_tab_and_space() {
    let block =
        b"To: a@x.com,\r\n\tb@y.com,\r\n c@z.com\r\nDate: Fri, 13 Feb 2009 23:31:30 +0000\r\n\r\n";
    let f = split(block);
    assert_eq!(
        addrs(f.to),
        ["a@x.com", "b@y.com", "c@z.com"],
        "{}",
        dump(&f)
    );
    let to = text(f.to).unwrap();
    assert!(
        !to.contains("Date"),
        "continuation must stop at the next field: {to:?}"
    );
}

#[test]
fn folded_lf_only() {
    let block = b"To: a@x.com,\n b@y.com\nFrom: c@z.com\n";
    let f = split(block);
    assert_eq!(addrs(f.to), ["a@x.com", "b@y.com"], "{}", dump(&f));
    assert_field("from", f.from, Some("c@z.com"), &f);
}

#[test]
fn folded_date() {
    let block = b"Date: Fri, 13 Feb 2009\r\n 23:31:30 +0000\r\n\r\n";
    let f = split(block);
    assert_eq!(parse_date(f.date.expect("date")), Some(TS), "{}", dump(&f));
}

#[test]
fn folded_last_field_without_final_newline() {
    let block = b"From: a@x.com,\r\n b@y.com";
    let f = split(block);
    assert_eq!(addrs(f.from), ["a@x.com", "b@y.com"], "{}", dump(&f));
}

#[test]
fn first_wins_when_first_is_folded() {
    let block = b"From: a@x.com,\r\n b@y.com\r\nFrom: evil@z.com\r\n";
    let f = split(block);
    assert_eq!(addrs(f.from), ["a@x.com", "b@y.com"], "{}", dump(&f));
}

#[test]
fn mixed_crlf_and_lf() {
    let block = b"From: a@x.com\nTo: b@y.com\r\nDate: Fri, 13 Feb 2009 23:31:30 +0000\n\r\n";
    let f = split(block);
    assert_field("from", f.from, Some("a@x.com"), &f);
    assert_field("to", f.to, Some("b@y.com"), &f);
    assert_eq!(parse_date(f.date.expect("date")), Some(TS));
}

// ---------------------------------------------------------------------------------------------
// Missing / duplicate / look-alike fields
// ---------------------------------------------------------------------------------------------

#[test]
fn empty_block() {
    let f = split(b"");
    assert!(
        f.from.is_none() && f.to.is_none() && f.date.is_none(),
        "{}",
        dump(&f)
    );
}

#[test]
fn only_blank_line() {
    for block in [&b"\r\n"[..], b"\n", b"\r\n\r\n"] {
        let f = split(block);
        assert!(
            f.from.is_none() && f.to.is_none() && f.date.is_none(),
            "{}",
            dump(&f)
        );
    }
}

#[test]
fn only_date() {
    let f = split(b"Date: Fri, 13 Feb 2009 23:31:30 +0000\r\n\r\n");
    assert!(f.from.is_none() && f.to.is_none(), "{}", dump(&f));
    assert_eq!(parse_date(f.date.unwrap()), Some(TS));
}

#[test]
fn duplicate_to_and_date_first_wins() {
    let block = b"To: first@x.com\r\nDate: Fri, 13 Feb 2009 23:31:30 +0000\r\nTo: second@y.com\r\nDate: Sat, 14 Feb 2009 23:31:30 +0000\r\n";
    let f = split(block);
    assert_field("to", f.to, Some("first@x.com"), &f);
    assert_eq!(parse_date(f.date.unwrap()), Some(TS));
}

#[test]
fn prefixed_lookalike_names_ignored() {
    let block = b"From-Extra: evil1@e.com\r\nX-From: evil2@e.com\r\nReply-To: evil3@e.com\r\nX-Original-To: evil4@e.com\r\nToxic: evil5@e.com\r\nResent-Date: Thu, 01 Jan 2015 00:00:00 +0000\r\nDelivery-Date: Thu, 01 Jan 2015 00:00:00 +0000\r\nFrom: good@g.com\r\nTo: good2@g.com\r\nDate: Fri, 13 Feb 2009 23:31:30 +0000\r\n\r\n";
    let f = split(block);
    assert_field("from", f.from, Some("good@g.com"), &f);
    assert_field("to", f.to, Some("good2@g.com"), &f);
    assert_eq!(parse_date(f.date.unwrap()), Some(TS), "{}", dump(&f));
}

#[test]
fn only_lookalikes_give_none() {
    let block =
        b"Reply-To: a@x.com\r\nFromage: b@y.com\r\nDated: Fri, 13 Feb 2009 23:31:30 +0000\r\n";
    let f = split(block);
    assert!(
        f.from.is_none() && f.to.is_none() && f.date.is_none(),
        "{}",
        dump(&f)
    );
}

#[test]
fn no_space_after_colon() {
    let f = split(b"From:a@x.com\r\nTo:b@y.com\r\n");
    assert_field("from", f.from, Some("a@x.com"), &f);
    assert_field("to", f.to, Some("b@y.com"), &f);
}

#[test]
fn empty_value_does_not_swallow_next_line() {
    let block = b"To:\r\nFrom: a@x.com\r\n\r\n";
    let f = split(block);
    assert!(
        addrs(f.to).is_empty(),
        "empty To must parse to []: {}",
        dump(&f)
    );
    assert_field("from", f.from, Some("a@x.com"), &f);
}

#[test]
fn value_containing_colons_kept_whole() {
    let block = b"Date: Fri, 13 Feb 2009 23:31:30 +0000\r\nFrom: \"Re: x\" <a@x.com>\r\n";
    let f = split(block);
    assert_field("date", f.date, Some("Fri, 13 Feb 2009 23:31:30 +0000"), &f);
    assert_field("from", f.from, Some("\"Re: x\" <a@x.com>"), &f);
}

#[test]
fn orphan_continuation_at_start() {
    let block = b" orphan continuation\r\nFrom: a@x.com\r\n";
    let f = split(block);
    assert_field("from", f.from, Some("a@x.com"), &f);
}

#[test]
fn line_without_colon_skipped() {
    let block = b"garbage line without colon\r\nFrom: a@x.com\r\n";
    let f = split(block);
    assert_field("from", f.from, Some("a@x.com"), &f);
}

#[test]
fn raw_8bit_and_utf8_values() {
    let block = "From: \u{c9}lodie <e@x.fr>\r\nTo: Andr\u{e9} <a@b.com>\r\n".as_bytes();
    let f = split(block);
    assert_eq!(addrs(f.from), ["e@x.fr"]);
    let latin1 = b"From: Andr\xE9 <a@b.com>\r\n";
    let f = split(latin1);
    assert_eq!(addrs(f.from), ["a@b.com"]);
}

#[test]
fn many_duplicate_from_lines() {
    let mut block = b"From: first@x.com\r\n".to_vec();
    for i in 0..100_000 {
        block.extend_from_slice(format!("From: n{i}@x.com\r\n").as_bytes());
    }
    let f = split(&block);
    assert_field("from", f.from, Some("first@x.com"), &f);
}

#[test]
fn degenerate_blocks_no_panic() {
    let blocks: &[&[u8]] = &[
        b":",
        b"::",
        b"From",
        b"From:",
        b"From:\r",
        b"From:\r\n",
        b"\r",
        b"\r\r\r",
        b"\n\n\n",
        b" \r\n \r\n",
        b"\t",
        b"From: a\rTo: b\r",
        b"From: a@x.com\r\n \r\nTo: b@y.com\r\n",
        b"\xff\xfe:\xff",
        b"From\xff: a@x.com",
        b"\0From: a@x.com",
    ];
    for &b in blocks {
        let f = split(b);
        let _ = (
            f.from.map(parse_address_list),
            f.to.map(first_address),
            f.date.map(parse_date),
        );
    }
}

// ---------------------------------------------------------------------------------------------
// parse_date
// ---------------------------------------------------------------------------------------------

#[test]
fn date_rfc5322_utc() {
    assert_eq!(parse_date(b"Fri, 13 Feb 2009 23:31:30 +0000"), Some(TS));
}

#[test]
fn date_without_weekday() {
    assert_eq!(parse_date(b"13 Feb 2009 23:31:30 +0000"), Some(TS));
}

#[test]
fn date_gmt_zone_name() {
    assert_eq!(parse_date(b"Fri, 13 Feb 2009 23:31:30 GMT"), Some(TS));
}

#[test]
fn date_positive_offset() {
    assert_eq!(parse_date(b"Sat, 14 Feb 2009 01:31:30 +0200"), Some(TS));
}

#[test]
fn date_negative_offset() {
    assert_eq!(parse_date(b"Fri, 13 Feb 2009 22:31:30 -0100"), Some(TS));
}

#[test]
fn date_trailing_comment() {
    assert_eq!(
        parse_date(b"Fri, 13 Feb 2009 23:31:30 +0000 (UTC)"),
        Some(TS)
    );
}

#[test]
fn date_surrounding_whitespace() {
    assert_eq!(
        parse_date(b"  Fri, 13 Feb 2009 23:31:30 +0000\r\n"),
        Some(TS)
    );
}

#[test]
fn date_epoch() {
    assert_eq!(parse_date(b"Thu, 1 Jan 1970 00:00:00 +0000"), Some(0));
}

#[test]
fn date_pre_epoch_negative() {
    assert_eq!(
        parse_date(b"Mon, 1 Jan 1940 00:00:00 +0000"),
        Some(-946_771_200)
    );
}

#[test]
fn date_after_2038() {
    assert_eq!(
        parse_date(b"Tue, 19 Jan 2038 03:14:08 +0000"),
        Some(2_147_483_648)
    );
}

/// RFC 5322 §4.3 obsolete 2-digit year: 00–49 → 20xx.
#[test]
fn date_two_digit_year() {
    assert_eq!(parse_date(b"13 Feb 09 23:31:30 +0000"), Some(TS));
}

#[test]
fn date_unparsable_is_none() {
    for v in [
        &b""[..],
        b"   ",
        b"not a date",
        b"yesterday",
        b"\xff\xfe",
        b"Fri, 13 Feb",
    ] {
        assert_eq!(
            parse_date(v),
            None,
            "parse_date({:?})",
            String::from_utf8_lossy(v)
        );
    }
}

/// Out-of-range fields must not be turned into a bogus timestamp.
#[test]
fn date_out_of_range_is_none() {
    for v in [
        &b"Fri, 32 Feb 2009 23:31:30 +0000"[..],
        b"Fri, 13 Feb 2009 25:61:61 +0000",
        b"Fri, 13 Foo 2009 23:31:30 +0000",
    ] {
        assert_eq!(
            parse_date(v),
            None,
            "parse_date({:?})",
            String::from_utf8_lossy(v)
        );
    }
}
