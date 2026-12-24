//! B3 of spec 07 section 13: `UidSet` and the ids parser on one core.
//!
//! `trash/uidset_encode_100k` builds the 200 sets of 500 UIDs of a 100,000-message batch (`from_sorted`) and
//! writes their text (`to_text`); target at least 2 million UIDs/s. `trash/uidset_parse_100k` parses the same
//! texts back. `trash/ids_parse_100k` feeds 200 commands of 500 responses of about 70 bytes (`UID`,
//! `X-GM-MSGID`, `FLAGS`, in Gmail's order) in 4 KiB pieces through the same `FetchReader` the session uses;
//! target at least 100 MB/s.
//!
//! Run: `cargo bench -p whosmailing-imap --bench trash`.

use std::hint::black_box;
use std::sync::Arc;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use whosmailing_imap::UidSet;
use whosmailing_imap::fetch_harness::{Scenario, run_ids_count};

/// UIDs per set (the cap) and sets in a 100,000-message batch.
const PER_SET: usize = 500;
const SETS: usize = 200;
const TAG: &str = "A0001";

/// The UIDs of set `n`: sparse, with short runs, so both elements `n` and `lo:hi` occur.
fn uids(n: usize) -> Vec<u32> {
    let mut out = Vec::with_capacity(PER_SET);
    let mut uid = (n * PER_SET * 3) as u32 + 1;
    while out.len() < PER_SET {
        out.push(uid);
        uid += if out.len() % 5 == 0 { 3 } else { 1 };
    }
    out
}

fn ids_transcript(set: &[u32]) -> Vec<u8> {
    let mut out = String::new();
    for (i, uid) in set.iter().enumerate() {
        out.push_str(&format!(
            "* {} FETCH (UID {uid} X-GM-MSGID {} FLAGS (\\Seen $NotJunk) MODSEQ ({}))\r\n",
            i + 1,
            1_816_000_000_000_000_000_u64 + u64::from(*uid),
            90_000 + i
        ));
    }
    out.push_str(&format!("{TAG} OK Success\r\n"));
    out.into_bytes()
}

fn benches(c: &mut Criterion) {
    let lists: Vec<Vec<u32>> = (0..SETS).map(uids).collect();
    let sets: Vec<UidSet> = lists
        .iter()
        .map(|l| UidSet::from_sorted(l).expect("set"))
        .collect();
    let texts: Vec<String> = sets.iter().map(UidSet::to_text).collect();
    let total = (PER_SET * SETS) as u64;

    let mut group = c.benchmark_group("trash");
    group.throughput(Throughput::Elements(total));
    group.bench_function("uidset_encode_100k", |b| {
        b.iter(|| {
            let mut bytes = 0;
            for list in &lists {
                let set = UidSet::from_sorted(black_box(list)).expect("set");
                bytes += set.to_text().len();
            }
            black_box(bytes)
        });
    });
    group.bench_function("uidset_parse_100k", |b| {
        b.iter(|| {
            let mut covered = 0;
            for text in &texts {
                covered += UidSet::parse(black_box(text)).expect("set").len();
            }
            black_box(covered)
        });
    });

    let transcript = ids_transcript(&lists[0]);
    let data: Arc<[u8]> = Arc::from(transcript.clone());
    group.throughput(Throughput::Bytes(transcript.len() as u64 * SETS as u64));
    group.bench_function("ids_parse_100k", |b| {
        b.iter(|| {
            let mut checksum = 0_u64;
            for _ in 0..SETS {
                let mut scenario = Scenario::shared(Arc::clone(&data));
                scenario.chunk_sizes = vec![4096];
                let (summary, sum) =
                    run_ids_count(TAG, &sets[0], &scenario).expect("a clean answer");
                debug_assert_eq!(summary.accepted as usize, PER_SET);
                checksum = checksum.wrapping_add(sum);
            }
            black_box(checksum)
        });
    });
    group.finish();
}

criterion_group!(trash, benches);
criterion_main!(trash);
