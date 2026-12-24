//! Header parsing benchmarks (`headers/*`, spec 01 §8), and the hostile IPv6-literal cases of SECURITY.md
//! R5-1-scan (`headers_hostile/*`, spec 04 §13).
//!
//! Target: a typical `From` value (`headers/from_simple`) in ≤ ~2 µs. The hostile cases have no target: they
//! run at 1, 4, 16 and 64 KiB so that a super-linear pass shows as a time per byte that grows with the size.

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use std::hint::black_box;
use std::time::Duration;
use whosmailing_headers::{
    first_address, parse_address_list, parse_date, registrable_domain, split_header_block,
};

const FROM_SIMPLE: &[u8] = b"\"Apple\" <No_Reply@Notifications.Apple.com>";

const FROM_ENCODED: &[u8] =
    b"=?UTF-8?B?w4lsb2RpZQ==?= =?ISO-8859-1?Q?_Andr=E9?= <Elodie.Andre@News.Example.CO.UK>";

const TO_LIST_10: &[u8] = b"\"Doe, John\" <john.doe@example.com>, ann@example.org,\r\n \
    =?UTF-8?Q?Fran=C3=A7ois?= <f@x.fr>, Bob <bob@mail.example.net>,\r\n\t\
    team: c1@corp.co.uk, c2@corp.co.uk;, 'Single' <s@q.io>, d@[192.168.0.1],\r\n \
    \"=?UTF-8?B?w4lsb2RpZQ==?=\" <e@x.fr>, last@Example.COM.";

const BLOCK: &[u8] = b"From: \"Amazon.fr\" <commande-update@amazon.fr>\r\n\
    To: =?UTF-8?Q?Jean_Pierre?= <jean.pierre@gmail.com>,\r\n \
    \"Doe, John\" <john@example.com>\r\n\
    Date: Sat, 20 Nov 2021 14:22:01 -0800\r\n\
    \r\n";

fn benches(c: &mut Criterion) {
    // Guard the fixtures so the numbers measure what their names say.
    assert_eq!(parse_address_list(TO_LIST_10).len(), 10);
    assert!(first_address(FROM_ENCODED).is_some_and(|a| a.name == "Élodie André"));
    assert!(
        split_header_block(BLOCK)
            .date
            .and_then(parse_date)
            .is_some()
    );

    c.bench_function("headers/from_simple", |b| {
        b.iter(|| {
            let address = first_address(black_box(FROM_SIMPLE));
            black_box(address.as_ref().map(|a| a.registrable().len()))
        });
    });
    c.bench_function("headers/from_encoded_words", |b| {
        b.iter(|| {
            let address = first_address(black_box(FROM_ENCODED));
            black_box(address.as_ref().map(|a| a.registrable().len()))
        });
    });
    c.bench_function("headers/to_list_10", |b| {
        b.iter(|| black_box(parse_address_list(black_box(TO_LIST_10))));
    });
    c.bench_function("headers/split_block", |b| {
        b.iter(|| black_box(split_header_block(black_box(BLOCK))));
    });
    // Not in the §8 list: the whole per-message path (split + From + Date + PSL).
    c.bench_function("headers/block_end_to_end", |b| {
        b.iter(|| {
            let fields = split_header_block(black_box(BLOCK));
            let from = fields.from.and_then(first_address);
            let date = fields.date.and_then(parse_date);
            black_box((
                from.as_ref().map(|a| registrable_domain(&a.domain).len()),
                date,
            ))
        });
    });
}

/// Sizes of the hostile values: 1, 4, 16 and 64 KiB (`MAX_HEADER_BYTES`, the cap of every address field).
const HOSTILE_SIZES: [usize; 4] = [
    1024,
    4 * 1024,
    16 * 1024,
    whosmailing_headers::MAX_HEADER_BYTES,
];

/// `unit` repeated as many whole times as fit in `size` bytes.
fn repeat_to(unit: &[u8], size: usize) -> Vec<u8> {
    unit.repeat(size / unit.len())
}

/// SECURITY.md R5-1-scan: values that stress the IPv6-literal rewrite (`next_ipv6_literal`,
/// `rewrite_ipv6_literals`) and `mail-parser` behind it, through the public entry points the scan uses.
/// - `ipv6_empty`: `[IPv6:]` × n (the shortest literal: every one is rewritten, the value grows the most);
/// - `ipv6_quote_paren`: `@[IPv6:"](` × n (a tag whose body stops at once, then a quote and a comment opener);
/// - `bracket_starts`: `[A.B.` × n, 13,000 unclosed literal starts at 64 KiB;
/// - `ipv6_valid_list`: `a@[IPv6:::1], ` × n (valid literals, each rewritten to the sentinel and kept).
fn hostile(c: &mut Criterion) {
    let cases: [(&str, &[u8]); 4] = [
        ("ipv6_empty", b"[IPv6:]"),
        ("ipv6_quote_paren", b"@[IPv6:\"]("),
        ("bracket_starts", b"[A.B."),
        ("ipv6_valid_list", b"a@[IPv6:::1], "),
    ];
    assert_eq!(
        repeat_to(b"[A.B.", whosmailing_headers::MAX_HEADER_BYTES).len() / 5,
        13_107,
        "the 64 KiB bracket run holds the 13,000 starts of R5-1-scan"
    );
    let mut group = c.benchmark_group("headers_hostile");
    group
        .sample_size(20)
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(2));
    for (name, unit) in cases {
        for size in HOSTILE_SIZES {
            let value = repeat_to(unit, size);
            group.throughput(Throughput::Bytes(value.len() as u64));
            group.bench_with_input(
                BenchmarkId::new(format!("{name}/first_address"), size),
                &value,
                |b, v| b.iter(|| black_box(first_address(black_box(v)))),
            );
            group.bench_with_input(
                BenchmarkId::new(format!("{name}/parse_address_list"), size),
                &value,
                |b, v| b.iter(|| black_box(parse_address_list(black_box(v)).len())),
            );
        }
    }
    group.finish();
}

criterion_group!(group, benches, hostile);
criterion_main!(group);
