//! Milestone M2, the faults (spec 06 section 13): `PoisonStructure` and `PoisonStructureUid` break the responses in
//! the ways a hostile server could, and the step-4 faults apply to the structure command as to the others.

use std::time::{Duration, Instant};

use whosmailing_fake_imap::{FakeGmail, Fault, FetchKind, FetchStatus, StructurePoison};

use crate::common::{ALL_MAIL, Raw, examined, last, uid_fetch};
use crate::support::{self, Response, fake_with, fetch_structures, find, layout};

/// A fake with 40 messages (UIDs 1..=40, a full set), the given fault, and an examined connection.
async fn poisoned(fault: Fault) -> (FakeGmail, Raw) {
    let fake = fake_with(layout(40, 41)).await;
    fake.set_faults(vec![fault]);
    let raw = examined(&fake, false).await;
    (fake, raw)
}

fn count(haystack: &[u8], needle: &[u8]) -> usize {
    haystack
        .windows(needle.len())
        .filter(|w| *w == needle)
        .count()
}

/// Fetches UIDs 1 to 3 under `kind` and returns the responses.
async fn under(kind: StructurePoison) -> Vec<Response> {
    let (fake, mut raw) = poisoned(Fault::PoisonStructure(kind)).await;
    let (responses, tagged) = fetch_structures(&mut raw, "P1", "1:3").await;
    assert!(tagged.starts_with("P1 OK"), "{kind:?}: {tagged}");
    fake.assert_read_only();
    fake.shutdown().await;
    responses
}

#[tokio::test]
async fn garbage_is_not_imap_and_ends_at_the_line() {
    let responses = under(StructurePoison::Garbage).await;
    assert_eq!(responses.len(), 3);
    for r in &responses {
        assert!(
            r.text().contains("BODYSTRUCTURE ((((\u{1} {zz}"),
            "{}",
            r.text()
        );
        assert!(!r.text().trim_end().ends_with(')'));
    }
}

#[tokio::test]
async fn an_oversize_line_passes_256_kib_without_a_literal() {
    let responses = under(StructurePoison::OversizeLine).await;
    assert_eq!(responses.len(), 3);
    for r in &responses {
        assert!(r.bytes.len() > 256 * 1024, "{}", r.bytes.len());
        assert_eq!(count(&r.bytes, b"{"), 0, "no literal");
        assert_eq!(count(&r.bytes, b"\r\n"), 0, "one line");
    }
}

#[tokio::test]
async fn an_oversize_response_chains_literals_under_the_literal_cap() {
    let responses = under(StructurePoison::OversizeResponse).await;
    assert_eq!(responses.len(), 3);
    for r in &responses {
        assert!(r.bytes.len() > 1280 * 1024, "{}", r.bytes.len());
        assert_eq!(count(&r.bytes, b"{204800}\r\n"), 7);
    }
}

#[tokio::test]
async fn a_deep_nest_a_part_bomb_and_a_huge_literal_have_the_size_they_ask_for() {
    let deep = under(StructurePoison::DeepNest { depth: 10_000 }).await;
    assert!(deep.iter().all(|r| count(&r.bytes, b"((((((((") > 1_000));
    assert!(deep.iter().all(|r| {
        r.value()
            .is_some_and(|v| v.iter().filter(|b| **b == b'(').count() == 10_001)
    }));
    let parts = under(StructurePoison::ManyParts { n: 4_000 }).await;
    assert!(
        parts
            .iter()
            .all(|r| count(&r.bytes, b"\"7BIT\" 1)") == 4_000)
    );
    let literal = under(StructurePoison::HugeLiteral { bytes: 100_000 }).await;
    assert!(
        literal
            .iter()
            .all(|r| count(&r.bytes, b"{100000}\r\n") == 1)
    );
    // Past the cap of the fake itself, the size is clamped, not honored.
    let clamped = under(StructurePoison::HugeLiteral { bytes: u32::MAX }).await;
    assert!(
        clamped
            .iter()
            .all(|r| count(&r.bytes, b"{8388608}\r\n") == 1)
    );
}

#[tokio::test]
async fn a_huge_number_has_21_digits_and_an_unbalanced_value_misses_one_parenthesis() {
    for r in under(StructurePoison::HugeNumber).await {
        assert!(find(&r.bytes, b" 999999999999999999999 ").is_some());
    }
    for r in under(StructurePoison::Unbalanced).await {
        let value = r.value().expect("a value");
        let open = value.iter().filter(|b| **b == b'(').count();
        let close = value.iter().filter(|b| **b == b')').count();
        assert_eq!(open, close + 1, "{}", String::from_utf8_lossy(&value));
    }
}

#[tokio::test]
async fn nil_repeated_and_extra_items_change_the_response_items() {
    for r in under(StructurePoison::Nil).await {
        assert_eq!(r.value().as_deref(), Some(&b"NIL"[..]));
    }
    for r in under(StructurePoison::RepeatedItem).await {
        assert_eq!(count(&r.bytes, b" BODYSTRUCTURE "), 2, "{}", r.text());
    }
    for r in under(StructurePoison::ExtraItems { n: 12 }).await {
        assert_eq!(count(&r.bytes, b" X-FAKE-"), 12);
    }
}

#[tokio::test]
async fn out_of_range_duplicate_and_missing_uids() {
    let stray = under(StructurePoison::OutOfRangeUid).await;
    assert_eq!(stray.len(), 6, "a stray response before each message");
    assert_eq!(stray[0].uid(), Some(4), "hi + 1");
    assert_eq!(stray[1].uid(), Some(1));
    let twice = under(StructurePoison::DuplicateUid).await;
    let uids: Vec<_> = twice.iter().map(|r| r.uid()).collect();
    assert_eq!(uids, [1, 1, 2, 2, 3, 3].map(Some));
    let none = under(StructurePoison::NoUid).await;
    assert_eq!(none.len(), 3);
    assert!(
        none.iter()
            .all(|r| r.uid().is_none() && r.value().is_some())
    );
}

#[tokio::test]
async fn a_truncated_literal_announces_more_than_it_sends_and_the_connection_closes() {
    let (fake, mut raw) = poisoned(Fault::PoisonStructure(StructurePoison::TruncatedLiteral)).await;
    raw.send(&format!("P1 {}", support::structure_line("1:3")))
        .await;
    let head = raw.line().await;
    assert!(head.ends_with("{50000}"), "{head}");
    let mut buf = vec![0u8; 4096];
    let mut total = 0;
    loop {
        let n = raw.read_some(&mut buf).await;
        if n == 0 {
            break;
        }
        total += n;
    }
    assert!(
        total <= 100,
        "{total} bytes after the marker, then the connection closed"
    );
    let log = fake.fetch_log();
    assert_eq!(log[0].status, FetchStatus::Interrupted);
    assert_eq!(log[0].kind, FetchKind::Structure);
    fake.shutdown().await;
}

#[tokio::test]
async fn one_uid_is_poisoned_and_wins_over_the_global_poison() {
    let fake = fake_with(layout(40, 41)).await;
    fake.set_faults(vec![
        Fault::PoisonStructure(StructurePoison::Nil),
        Fault::PoisonStructureUid {
            uid: 2,
            kind: StructurePoison::ExtraItems { n: 9 },
        },
    ]);
    let mut raw = examined(&fake, false).await;
    let (responses, tagged) = fetch_structures(&mut raw, "P1", "1:3").await;
    assert!(tagged.starts_with("P1 OK"));
    assert_eq!(responses[0].value().as_deref(), Some(&b"NIL"[..]));
    assert_eq!(count(&responses[1].bytes, b" X-FAKE-"), 9);
    assert_eq!(responses[2].value().as_deref(), Some(&b"NIL"[..]));
    fake.set_faults(vec![Fault::PoisonStructureUid {
        uid: 2,
        kind: StructurePoison::Nil,
    }]);
    let (responses, _) = fetch_structures(&mut raw, "P2", "1:3").await;
    let truth = fake.message(ALL_MAIL, 1).unwrap();
    assert_eq!(
        responses[0].value().as_deref(),
        Some(truth.structure.as_slice())
    );
    assert_eq!(responses[1].value().as_deref(), Some(&b"NIL"[..]));
    fake.shutdown().await;
}

#[tokio::test]
async fn the_framer_poisons_say_so() {
    assert!(StructurePoison::OversizeLine.exceeds_framer_caps());
    assert!(StructurePoison::OversizeResponse.exceeds_framer_caps());
    assert!(!StructurePoison::Nil.exceeds_framer_caps());
}

#[tokio::test]
async fn throttling_counts_every_scan_mode_command_structure_ones_included() {
    let fake = fake_with(layout(40, 41)).await;
    fake.set_faults(vec![Fault::Throttled {
        after_fetches: 1,
        count: 1,
    }]);
    let mut raw = examined(&fake, true).await;
    let (_, tagged) = uid_fetch(&mut raw, "H1", "1:40").await;
    assert!(tagged.starts_with("H1 OK"), "the first scan-mode command");
    let (none, tagged) = fetch_structures(&mut raw, "S1", "1:40").await;
    assert!(tagged.starts_with("S1 NO [THROTTLED]"), "{tagged}");
    assert!(none.is_empty());
    let (all, tagged) = fetch_structures(&mut raw, "S2", "1:40").await;
    assert!(tagged.starts_with("S2 OK") && all.len() == 40);
    let log = fake.fetch_log();
    assert_eq!(
        log.iter().map(|r| (r.kind, r.status)).collect::<Vec<_>>(),
        vec![
            (FetchKind::Headers, FetchStatus::Completed),
            (FetchKind::Structure, FetchStatus::Throttled),
            (FetchKind::Structure, FetchStatus::Completed),
        ]
    );
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn a_drop_mid_fetch_cuts_inside_a_structure_response() {
    let fake = fake_with(layout(40, 41)).await;
    fake.set_faults(vec![Fault::DropMidFetch {
        after_messages: 3,
        times: 1,
    }]);
    let mut raw = examined(&fake, false).await;
    raw.send(&format!("D1 {}", support::structure_line("1:40")))
        .await;
    let mut started = 0;
    let mut cut = false;
    loop {
        let Some(line) = raw.try_line(Duration::from_secs(5)).await else {
            cut = true;
            break;
        };
        if line.starts_with("D1 ") {
            break;
        }
        started += u32::from(line.starts_with("* "));
    }
    assert!(cut, "the connection closed without a tagged line");
    assert_eq!(
        started, 4,
        "three complete responses, then half of the fourth"
    );
    assert_eq!(fake.fetch_log()[0].status, FetchStatus::Interrupted);
    // A new connection is served: the fault is spent.
    let mut again = examined(&fake, false).await;
    let (all, tagged) = fetch_structures(&mut again, "D2", "1:40").await;
    assert!(tagged.starts_with("D2 OK") && all.len() == 40);
    fake.shutdown().await;
}

#[tokio::test]
async fn unsolicited_updates_are_interleaved_and_carry_no_structure() {
    let fake = fake_with(layout(40, 41)).await;
    fake.set_faults(vec![Fault::UnsolicitedUpdates { every: 2 }]);
    let mut raw = examined(&fake, true).await;
    let (responses, tagged) = fetch_structures(&mut raw, "U1", "1:40").await;
    assert!(tagged.starts_with("U1 OK"));
    let with: Vec<_> = responses.iter().filter(|r| r.value().is_some()).collect();
    let without: Vec<_> = responses.iter().filter(|r| r.value().is_none()).collect();
    assert_eq!(with.len(), 40);
    assert_eq!(without.len(), 20);
    assert!(
        without
            .iter()
            .all(|r| r.text().contains("FLAGS (\\Seen) MODSEQ ("))
    );
    assert!(
        without.iter().any(|r| r.uid() == Some(41)),
        "one outside the window"
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn delay_and_slow_link_apply() {
    let fake = fake_with(layout(40, 41)).await;
    fake.set_faults(vec![Fault::FetchDelay(150)]);
    let mut raw = examined(&fake, false).await;
    let start = Instant::now();
    let (all, _) = fetch_structures(&mut raw, "T1", "1:40").await;
    assert_eq!(all.len(), 40);
    assert!(start.elapsed() >= Duration::from_millis(150));
    fake.set_faults(vec![Fault::SlowLink {
        bytes_per_sec: 30_000,
    }]);
    let start = Instant::now();
    let (all, _) = fetch_structures(&mut raw, "T2", "1:40").await;
    assert_eq!(all.len(), 40);
    let bytes: usize = all.iter().map(|r| r.bytes.len()).sum();
    let expected = Duration::from_secs_f64(bytes as f64 / 30_000.0 * 0.5);
    assert!(
        start.elapsed() >= expected,
        "{:?} for {bytes} bytes",
        start.elapsed()
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn every_poison_still_passes_the_read_only_oracle() {
    for kind in [
        StructurePoison::Garbage,
        StructurePoison::DeepNest { depth: 50 },
        StructurePoison::ManyParts { n: 50 },
        StructurePoison::HugeNumber,
        StructurePoison::Unbalanced,
        StructurePoison::Nil,
        StructurePoison::RepeatedItem,
        StructurePoison::ExtraItems { n: 3 },
        StructurePoison::OutOfRangeUid,
        StructurePoison::DuplicateUid,
        StructurePoison::NoUid,
    ] {
        let (fake, mut raw) = poisoned(Fault::PoisonStructure(kind)).await;
        let (_, tagged) = fetch_structures(&mut raw, "R1", "1:10").await;
        assert!(tagged.starts_with("R1 OK"), "{kind:?}");
        fake.assert_read_only();
        fake.assert_no_body_bytes();
        let log = fake.fetch_log();
        assert!(log[0].items_exact && log[0].kind == FetchKind::Structure);
        let reply = raw.cmd("R2", "NOOP").await;
        assert!(
            last(&reply).starts_with("R2 OK"),
            "the connection is still usable after {kind:?}"
        );
        fake.shutdown().await;
    }
}
