//! P1 of spec 04 section 13: the FETCH parser on one core, over an in-memory transcript of 1,000,000 responses
//! (about 600 bytes each) delivered in 4 KiB chunks. Target: at least 200 MB/s and 300,000 responses/s; the
//! gate is 100 MB/s.
//!
//! `fetch/parse_1m` runs ten commands of 100,000 responses (the widest range one `UID FETCH` may ask for) over
//! the same 60 MB buffer, through the same `FetchReader` the session uses. `fetch/imap_proto_100k` is the spike
//! of decision D3, for the record and not a gate: the `imap-proto` parser that `async-imap` calls for every
//! response, over the same 100,000 responses already cut apart (so it is given the framing for free). A
//! comparison of the whole `async-imap::uid_fetch` is not possible without calling a method that `clippy.toml`
//! forbids outside `src/raw.rs`.
//!
//! Step 5 (spec 05 section 13) adds S10, the changes parser (`fetch/changes_1m`: ten commands of 100,000 responses
//! of about 100 bytes, target at least 300,000 responses/s) and S9, the search parser (`fetch/search_1_5m`: 75
//! commands of one 20,000-UID line each, 1.5 million UIDs in 4 KiB pieces, target at least 20 M UIDs/s, gate 5 M).
//!
//! Step 6 (spec 06 section 14) adds B1, the structure parser (`fetch/structure_1m`: ten commands of 100,000
//! responses of a mixed shape, about 450 bytes each, in 4 KiB pieces; target at least 100 MB/s and 250,000
//! responses/s, gate 50 MB/s) and B2 (`fetch/structure_hostile`: depth bomb, 100,000 parts, a 1 MiB name literal,
//! a chain of literals over the response bound, 20,000 parameters; each at most 5 ms, the scratch never grows).
//!
//! Run: `cargo bench -p whosmailing-imap --bench fetch`. The first lines of its output report MB/s and responses/s.

use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use whosmailing_imap::UidRange;
use whosmailing_imap::fetch_harness::{
    Scenario, run_changes_count, run_count, run_search_into, run_structure, run_structure_count,
};

/// Responses per command: the widest range a `UidRange` allows.
const PER_COMMAND: u32 = 100_000;
/// Commands in the measured pass.
const COMMANDS: u32 = 10;
/// Chunk size of the simulated socket.
const CHUNK: usize = 4096;
const TAG: &str = "A0001";

/// One response of about 600 bytes, shaped like Gmail's (items in Gmail's order, `MODSEQ` included).
fn response(uid: u32, out: &mut Vec<u8>) {
    let header = format!(
        "From: =?UTF-8?Q?Soci=C3=A9t=C3=A9_Exemple_Newsletter_{uid}?= <newsletter-{uid}@mailer.example-company.com>\r\nTo: Some Person <some.person@gmail.com>, another.person.with.a.long.name@subdomain.example.org\r\nDate: Wed, 17 Jul 2024 02:44:25 -0700\r\n\r\n"
    );
    let line = format!(
        "* {uid} FETCH (UID {uid} RFC822.SIZE {} INTERNALDATE \"17-Jul-2024 02:44:25 -0700\" FLAGS (\\Seen $NotJunk) X-GM-LABELS (\\Inbox \\Important \"Work stuff\" Factures-&AOk-t&AOk-) X-GM-MSGID {} X-GM-THRID {} MODSEQ ({}) BODY[HEADER.FIELDS (FROM TO DATE)] {{{}}}\r\n",
        10_000 + uid % 90_000,
        1_816_000_000_000_000_000_u64 + u64::from(uid),
        1_816_000_000_000_000_000_u64 + u64::from(uid / 3),
        90_000 + uid,
        header.len()
    );
    out.extend_from_slice(line.as_bytes());
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(b")\r\n");
}

/// The transcript of one command: `PER_COMMAND` responses, the unsolicited lines of Gmail, the tagged `OK`.
fn transcript() -> Vec<u8> {
    let mut out = Vec::with_capacity(PER_COMMAND as usize * 620);
    out.extend_from_slice(b"* 100000 EXISTS\r\n");
    for uid in 1..=PER_COMMAND {
        response(uid, &mut out);
    }
    out.extend_from_slice(format!("{TAG} OK Success\r\n").as_bytes());
    out
}

fn pass(data: &Arc<[u8]>, range: UidRange) -> u64 {
    let mut scenario = Scenario::shared(Arc::clone(data));
    scenario.chunk_sizes = vec![CHUNK];
    let (summary, checksum) = run_count(TAG, range, &scenario).expect("the transcript parses");
    assert_eq!(summary.accepted, PER_COMMAND);
    assert_eq!(summary.skipped, 0);
    checksum
}

fn parse_1m(c: &mut Criterion) {
    let data: Arc<[u8]> = Arc::from(transcript());
    let range = UidRange::new(1, PER_COMMAND).expect("range");
    let bytes_per_response = data.len() as f64 / f64::from(PER_COMMAND);

    // One timed pass of the full million, reported in the units of the target.
    let started = Instant::now();
    let mut checksum = 0_u64;
    for _ in 0..COMMANDS {
        checksum = checksum.wrapping_add(pass(&data, range));
    }
    let secs = started.elapsed().as_secs_f64();
    let responses = f64::from(PER_COMMAND * COMMANDS);
    let megabytes = data.len() as f64 * f64::from(COMMANDS) / 1.0e6;
    eprintln!(
        "P1 fetch parse: {responses:.0} responses of {bytes_per_response:.0} B in {secs:.2} s = {:.0} MB/s, {:.0} responses/s (checksum {checksum})",
        megabytes / secs,
        responses / secs,
    );

    let mut group = c.benchmark_group("fetch");
    group.sample_size(10);
    group.throughput(Throughput::Elements(u64::from(PER_COMMAND * COMMANDS)));
    group.bench_function("parse_1m", |b| {
        b.iter(|| {
            let mut sum = 0_u64;
            for _ in 0..COMMANDS {
                sum = sum.wrapping_add(pass(&data, range));
            }
            black_box(sum)
        });
    });

    // The spike: `imap-proto`, the parser of `async-imap`, over the same responses, already framed.
    let frames = frames(&data);
    group.throughput(Throughput::Elements(frames.len() as u64));
    group.bench_function("imap_proto_100k", |b| {
        b.iter(|| {
            let mut sum = 0_u64;
            let mut failed = 0_u32;
            for frame in &frames {
                match async_imap::imap_proto::Response::parse(frame) {
                    Ok((_, response)) => sum = sum.wrapping_add(weigh(&response)),
                    Err(_) => failed += 1,
                }
            }
            black_box((sum, failed))
        });
    });
    group.finish();
    let started = Instant::now();
    let mut failed = 0_u32;
    for frame in &frames {
        if async_imap::imap_proto::Response::parse(frame).is_err() {
            failed += 1;
        }
    }
    let secs = started.elapsed().as_secs_f64();
    eprintln!(
        "D3 spike imap-proto: {} responses in {secs:.3} s = {:.0} MB/s, {:.0} responses/s ({failed} not parsed)",
        frames.len(),
        data.len() as f64 / secs / 1.0e6,
        frames.len() as f64 / secs,
    );
}

/// The transcript of one changes command: `PER_COMMAND` responses of about 100 bytes (flags, labels, mod-sequence,
/// in Gmail's order), a few unsolicited lines, the tagged `OK`.
fn changes_transcript() -> Vec<u8> {
    let mut out = Vec::with_capacity(PER_COMMAND as usize * 110);
    out.extend_from_slice(b"* 100000 EXISTS\r\n");
    for uid in 1..=PER_COMMAND {
        let line = format!(
            "* {uid} FETCH (UID {uid} FLAGS (\\Seen $NotJunk) X-GM-LABELS (\\Inbox \\Important \"Work stuff\") MODSEQ ({}))\r\n",
            1_464_065 + uid
        );
        out.extend_from_slice(line.as_bytes());
    }
    out.extend_from_slice(format!("{TAG} OK Success\r\n").as_bytes());
    out
}

/// S10: the changes parser on one core, 1,000,000 responses in ten commands.
fn changes_1m(c: &mut Criterion) {
    let data: Arc<[u8]> = Arc::from(changes_transcript());
    let range = UidRange::new(1, PER_COMMAND).expect("range");
    let pass = |data: &Arc<[u8]>| {
        let mut scenario = Scenario::shared(Arc::clone(data));
        scenario.chunk_sizes = vec![CHUNK];
        let (summary, checksum) =
            run_changes_count(TAG, range, &scenario).expect("the transcript parses");
        assert_eq!(summary.accepted, PER_COMMAND);
        assert_eq!(summary.skipped, 0);
        checksum
    };
    let started = Instant::now();
    let mut checksum = 0_u64;
    for _ in 0..COMMANDS {
        checksum = checksum.wrapping_add(pass(&data));
    }
    let secs = started.elapsed().as_secs_f64();
    eprintln!(
        "S10 changes parse: {} responses of {:.0} B in {secs:.2} s = {:.0} MB/s, {:.0} responses/s (checksum {checksum})",
        PER_COMMAND * COMMANDS,
        data.len() as f64 / f64::from(PER_COMMAND),
        data.len() as f64 * f64::from(COMMANDS) / 1.0e6 / secs,
        f64::from(PER_COMMAND * COMMANDS) / secs,
    );
    let mut group = c.benchmark_group("fetch");
    group.sample_size(10);
    group.throughput(Throughput::Elements(u64::from(PER_COMMAND * COMMANDS)));
    group.bench_function("changes_1m", |b| {
        b.iter(|| {
            let mut sum = 0_u64;
            for _ in 0..COMMANDS {
                sum = sum.wrapping_add(pass(&data));
            }
            black_box(sum)
        });
    });
    group.finish();
}

/// UIDs per search command: the widest search window.
const SEARCH_UIDS: u32 = whosmailing_imap::SEARCH_WINDOW_UIDS;
/// Search commands in the measured pass: 75 x 20,000 = 1.5 million UIDs, the window count of a 1.5M mailbox.
const SEARCH_COMMANDS: u32 = 75;

/// S9: the search parser on one core, 1.5 million UIDs in 75 windows of one 20,000-UID line, in 4 KiB pieces.
/// The UIDs are dense and 7 digits long, like a mailbox of 1.5 million messages.
fn search_1_5m(c: &mut Criterion) {
    let lo = 1_000_000_u32;
    let hi = lo + SEARCH_UIDS - 1;
    let mut line = String::from("* SEARCH");
    for uid in lo..=hi {
        line.push(' ');
        line.push_str(&uid.to_string());
    }
    let data: Arc<[u8]> = Arc::from(format!("{line}\r\n{TAG} OK Success\r\n").into_bytes());
    let range = UidRange::new(lo, hi).expect("range");
    let mut out = Vec::new();
    let mut pass = |data: &Arc<[u8]>| {
        let mut scenario = Scenario::shared(Arc::clone(data));
        scenario.chunk_sizes = vec![CHUNK];
        let summary =
            run_search_into(TAG, range, &scenario, &mut out).expect("the transcript parses");
        assert_eq!(summary.uids, SEARCH_UIDS);
        u64::from(out.last().copied().unwrap_or(0))
    };
    let started = Instant::now();
    let mut checksum = 0_u64;
    for _ in 0..SEARCH_COMMANDS {
        checksum = checksum.wrapping_add(pass(&data));
    }
    let secs = started.elapsed().as_secs_f64();
    let uids = f64::from(SEARCH_UIDS * SEARCH_COMMANDS);
    eprintln!(
        "S9 search parse: {uids:.0} UIDs in {SEARCH_COMMANDS} lines of {} B in {secs:.3} s = {:.1} M UIDs/s, {:.0} MB/s (checksum {checksum})",
        data.len(),
        uids / secs / 1.0e6,
        data.len() as f64 * f64::from(SEARCH_COMMANDS) / 1.0e6 / secs,
    );
    let mut group = c.benchmark_group("fetch");
    group.sample_size(10);
    group.throughput(Throughput::Elements(u64::from(
        SEARCH_UIDS * SEARCH_COMMANDS,
    )));
    group.bench_function("search_1_5m", |b| {
        b.iter(|| {
            let mut sum = 0_u64;
            for _ in 0..SEARCH_COMMANDS {
                sum = sum.wrapping_add(pass(&data));
            }
            black_box(sum)
        });
    });
    group.finish();
}

/// Cuts the transcript into its responses (a literal ends where its `{n}` says), unparsed.
fn frames(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start = 0;
    while start < data.len() {
        let mut end = start;
        loop {
            let line_end = data[end..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(data.len(), |p| end + p + 1);
            let line = &data[end..line_end];
            end = line_end;
            match literal_len(line) {
                Some(n) => end += n,
                None => break,
            }
            if end >= data.len() {
                break;
            }
        }
        out.push(&data[start..end.min(data.len())]);
        start = end;
    }
    out
}

/// `n` of a line that ends in `{n}` CRLF.
fn literal_len(line: &[u8]) -> Option<usize> {
    let body = line.strip_suffix(b"}\r\n")?;
    let open = body.iter().rposition(|&b| b == b'{')?;
    std::str::from_utf8(&body[open + 1..]).ok()?.parse().ok()
}

/// A number that depends on what the parser returned, so that it cannot be optimized away.
fn weigh(response: &async_imap::imap_proto::Response<'_>) -> u64 {
    use async_imap::imap_proto::{AttributeValue, Response};
    let Response::Fetch(seq, attributes) = response else {
        return 0;
    };
    let mut sum = u64::from(*seq);
    for attribute in attributes {
        sum = sum.wrapping_add(match attribute {
            AttributeValue::Uid(uid) => u64::from(*uid),
            AttributeValue::Rfc822Size(size) => u64::from(*size),
            AttributeValue::GmailLabels(labels) => labels.len() as u64,
            AttributeValue::BodySection { data, .. } => data.as_ref().map_or(0, |d| d.len() as u64),
            _ => 1,
        });
    }
    sum
}

const PLAIN: &str =
    "(\"TEXT\" \"PLAIN\" (\"CHARSET\" \"UTF-8\") NIL NIL \"7BIT\" 120 4 NIL NIL NIL NIL)";
const HTML: &str = "(\"TEXT\" \"HTML\" (\"CHARSET\" \"UTF-8\") NIL NIL \"QUOTED-PRINTABLE\" 6400 120 NIL NIL NIL NIL)";
const ENVELOPE: &str = "(\"Wed, 17 Jul 2024 02:44:25 -0700\" \"Fwd: facture\" ((\"A B\" NIL \"a\" \"example.org\")) ((\"A B\" NIL \"a\" \"example.org\")) ((\"A B\" NIL \"a\" \"example.org\")) ((NIL NIL \"c\" \"gmail.com\")) NIL NIL NIL \"<id@example.org>\")";

fn attachment(media: &str, name: &str, octets: u32) -> String {
    let (kind, subtype) = media.split_once('/').expect("a media type");
    format!(
        "(\"{}\" \"{}\" (\"NAME\" \"{name}\") NIL NIL \"BASE64\" {octets} NIL (\"ATTACHMENT\" (\"FILENAME\" \"{name}\")) NIL NIL)",
        kind.to_uppercase(),
        subtype.to_uppercase()
    )
}

fn inline_image(n: u32) -> String {
    format!(
        "(\"IMAGE\" \"PNG\" (\"NAME\" \"image{n}.png\") \"<image{n}@mailer.example>\" NIL \"BASE64\" 5400 NIL (\"INLINE\" (\"FILENAME\" \"image{n}.png\")) NIL NIL)"
    )
}

/// The structure of message `uid`: a mix of shapes whose mean size is about 450 bytes with the response around it.
fn structure_value(uid: u32) -> String {
    let alt =
        format!("({PLAIN}{HTML} \"ALTERNATIVE\" (\"BOUNDARY\" \"0000000000{uid}\") NIL NIL NIL)");
    match uid % 20 {
        0..=5 => PLAIN.to_owned(),
        6..=10 => alt,
        11..=16 => format!(
            "({alt}{} \"MIXED\" (\"BOUNDARY\" \"0000000001{uid}\") NIL NIL NIL)",
            attachment(
                "application/pdf",
                &format!("Facture-{uid}.pdf"),
                91_234 + uid
            )
        ),
        17 | 18 => format!(
            "(({alt}{}{}{} \"RELATED\" (\"BOUNDARY\" \"r{uid}\") NIL NIL NIL){}{} \"MIXED\" (\"BOUNDARY\" \"m{uid}\") NIL NIL NIL)",
            inline_image(1),
            inline_image(2),
            inline_image(3),
            attachment("application/zip", &format!("archive-{uid}.zip"), 1_000_000),
            attachment(
                "image/jpeg",
                &format!("=?UTF-8?Q?photo_{uid}=C3=A9.jpg?="),
                300_000
            ),
        ),
        _ => format!(
            "({PLAIN}(\"MESSAGE\" \"RFC822\" NIL NIL NIL \"7BIT\" 9000 {ENVELOPE} ({PLAIN}{} \"MIXED\" NIL NIL NIL) 100 NIL NIL NIL NIL) \"MIXED\" NIL NIL NIL)",
            attachment("application/pdf", "inner.pdf", 5_000)
        ),
    }
}

/// The transcript of one structure command: `PER_COMMAND` responses, the unsolicited line of Gmail, the tagged `OK`.
fn structure_transcript() -> Vec<u8> {
    let mut out = Vec::with_capacity(PER_COMMAND as usize * 500);
    out.extend_from_slice(b"* 100000 EXISTS\r\n");
    for uid in 1..=PER_COMMAND {
        let line = format!(
            "* {uid} FETCH (UID {uid} BODYSTRUCTURE {} MODSEQ ({}))\r\n",
            structure_value(uid),
            1_464_065 + uid
        );
        out.extend_from_slice(line.as_bytes());
    }
    out.extend_from_slice(format!("{TAG} OK Success\r\n").as_bytes());
    out
}

/// B1: the structure parser on one core, 1,000,000 responses in ten commands.
fn structure_1m(c: &mut Criterion) {
    let data: Arc<[u8]> = Arc::from(structure_transcript());
    let range = UidRange::new(1, PER_COMMAND).expect("range");
    let pass = |data: &Arc<[u8]>| {
        let mut scenario = Scenario::shared(Arc::clone(data));
        scenario.chunk_sizes = vec![CHUNK];
        let (summary, checksum, capacity) =
            run_structure_count(TAG, range, &scenario).expect("the transcript parses");
        assert_eq!(summary.accepted, PER_COMMAND);
        assert_eq!(summary.skipped, 0);
        assert!(capacity <= 1024, "the scratch grew to {capacity}");
        checksum
    };
    let started = Instant::now();
    let mut checksum = 0_u64;
    for _ in 0..COMMANDS {
        checksum = checksum.wrapping_add(pass(&data));
    }
    let secs = started.elapsed().as_secs_f64();
    eprintln!(
        "B1 structure parse: {} responses of {:.0} B in {secs:.2} s = {:.0} MB/s, {:.0} responses/s (checksum {checksum})",
        PER_COMMAND * COMMANDS,
        data.len() as f64 / f64::from(PER_COMMAND),
        data.len() as f64 * f64::from(COMMANDS) / 1.0e6 / secs,
        f64::from(PER_COMMAND * COMMANDS) / secs,
    );
    let mut group = c.benchmark_group("fetch");
    group.sample_size(10);
    group.throughput(Throughput::Elements(u64::from(PER_COMMAND * COMMANDS)));
    group.bench_function("structure_1m", |b| {
        b.iter(|| {
            let mut sum = 0_u64;
            for _ in 0..COMMANDS {
                sum = sum.wrapping_add(pass(&data));
            }
            black_box(sum)
        });
    });
    group.finish();
}

/// B2: the hostile responses of spec 06 section 14, each between two good ones.
fn structure_hostile(c: &mut Criterion) {
    let leaf = "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1)";
    let blob = "n".repeat(1024 * 1024);
    let chain = "z".repeat(700 * 1024);
    let cases: Vec<(&str, String)> = vec![
        ("depth bomb, 250 KB of (", "(".repeat(250_000)),
        (
            "10,000 parts, 340 KB",
            format!("({} \"MIXED\")", leaf.repeat(10_000)),
        ),
        (
            "100,000 parts, 3.7 MB (framer refuses)",
            format!("({} \"MIXED\")", leaf.repeat(100_000)),
        ),
        (
            "1 MiB file name literal",
            format!(
                "(\"APPLICATION\" \"PDF\" NIL NIL NIL \"BASE64\" 5 NIL (\"ATTACHMENT\" (\"FILENAME\" {{{}}}\r\n{blob})) NIL NIL)",
                blob.len()
            ),
        ),
        (
            "two 700 KiB literals (framer refuses)",
            format!(
                "(\"TEXT\" \"PLAIN\" (\"A\" {{{n}}}\r\n{chain} \"B\" {{{n}}}\r\n{chain}) NIL NIL \"7BIT\" 1 1)",
                n = chain.len()
            ),
        ),
        (
            "20,000 parameters, 160 KB",
            format!(
                "(\"TEXT\" \"PLAIN\" ({}\"A\" \"B\") NIL NIL \"7BIT\" 1 1)",
                "\"K\" \"V\" ".repeat(20_000)
            ),
        ),
        (
            "10,000 extension items",
            format!(
                "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1 NIL NIL NIL NIL{})",
                " NIL".repeat(10_000)
            ),
        ),
    ];
    let mut group = c.benchmark_group("fetch");
    group.sample_size(10);
    for (name, value) in &cases {
        let mut data = format!(
            "* 1 FETCH (UID 1 BODYSTRUCTURE {PLAIN})\r\n* 2 FETCH (UID 2 BODYSTRUCTURE {value})\r\n* 3 FETCH (UID 3 BODYSTRUCTURE {PLAIN})\r\n"
        )
        .into_bytes();
        data.extend_from_slice(format!("{TAG} OK Success\r\n").as_bytes());
        let mut scenario = Scenario::new(data);
        scenario.chunk_sizes = vec![16 * 1024];
        let range = UidRange::new(1, 10).expect("range");
        // Best of several runs: the first pays for the runtime and the page faults.
        let mut best = f64::MAX;
        let mut last = run_structure(TAG, range, &scenario);
        for _ in 0..20 {
            let started = Instant::now();
            last = run_structure(TAG, range, &scenario);
            best = best.min(started.elapsed().as_secs_f64());
        }
        eprintln!(
            "B2 hostile [{name}]: {:.2} ms, delivered {}, result {}, peak buffer {} KiB, scratch capacity {}",
            best * 1000.0,
            last.messages.len(),
            match &last.result {
                Ok(s) => format!("ok ({} skipped)", s.skipped),
                Err(e) => format!("{e:?}"),
            },
            last.peak_buffer / 1024,
            last.scratch_capacity,
        );
        assert!(last.scratch_capacity <= 1024);
        group.bench_function(format!("structure_hostile/{name}"), |b| {
            b.iter(|| black_box(run_structure(TAG, range, &scenario).messages.len()));
        });
    }
    group.finish();
}

criterion_group!(
    benches,
    parse_1m,
    changes_1m,
    search_1_5m,
    structure_1m,
    structure_hostile
);
criterion_main!(benches);
