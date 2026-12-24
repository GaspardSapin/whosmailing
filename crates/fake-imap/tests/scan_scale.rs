//! The fake at the size of the 1,000,000 message bench (spec 04 section 12, milestone M3): the layout builds
//! in well under a second and a few megabytes, and a window of it is served exactly.

mod common;

use std::time::Instant;

use common::{ALL_MAIL, examined, scan_fake, uid_fetch};
use whosmailing_fake_imap::{FAST_POOL_SIZE, GenMode, MessageLayout};

const MILLION: u32 = 1_000_000;
/// The UID space of the bench: a third of the UIDs are gone, as in a real account.
const MILLION_UID_NEXT: u32 = 1_500_001;
/// Layout build budget (spec 04 section 16).
const BUILD_BUDGET_SECS: f64 = 1.0;
/// Memory budget of the Fast layout (spec 04 section 16: 6 MB for headers; step 6 adds the structures of the
/// 8,192 pool entries, about 3.7 MB, so the budget is 12 MB).
const HEAP_BUDGET_BYTES: usize = 12 * 1024 * 1024;

#[test]
fn a_million_message_fast_layout_builds_in_under_a_second_and_twelve_megabytes() {
    let started = Instant::now();
    let mailbox = MessageLayout::new(MILLION, MILLION_UID_NEXT)
        .seed(1)
        .gen_mode(GenMode::Fast)
        .build();
    let took = started.elapsed().as_secs_f64();
    assert_eq!(mailbox.exists(), MILLION);
    assert_eq!(mailbox.uid_next(), MILLION_UID_NEXT);
    assert!(took < BUILD_BUDGET_SECS, "built in {took:.3} s");
    assert!(
        mailbox.heap_bytes() < HEAP_BUDGET_BYTES,
        "{} bytes",
        mailbox.heap_bytes()
    );
    // The pool is what makes Fast cheap: a message of any UID is a pool entry with its own ids.
    let uids = mailbox.uids();
    let first = uids.range(1, u32::MAX).next().expect("a first UID");
    assert_eq!(first.1, 1);
    let message = mailbox.message(first.0).expect("a message");
    assert_eq!(message.uid, first.0);
    assert!(message.hostile.is_none());
    let same_slot = first.0 + FAST_POOL_SIZE;
    assert_eq!(
        mailbox.message(same_slot).map(|m| m.header),
        uids.contains(same_slot).then_some(message.header)
    );
    println!(
        "fast layout of {MILLION} messages: {took:.3} s, {} bytes",
        mailbox.heap_bytes()
    );
}

#[test]
fn a_million_message_rich_layout_builds_its_uid_set_in_under_a_second() {
    let started = Instant::now();
    let mailbox = MessageLayout::new(MILLION, MILLION_UID_NEXT)
        .seed(2)
        .build();
    let took = started.elapsed().as_secs_f64();
    assert_eq!(mailbox.uids().len(), MILLION);
    assert!(took < BUILD_BUDGET_SECS, "built in {took:.3} s");
    assert!(mailbox.heap_bytes() < HEAP_BUDGET_BYTES);
    // Selection is uniform enough that a window of the UID space holds about its share.
    let window = mailbox.uids().range(700_000, 709_999).count();
    assert!((6_000..=7_400).contains(&window), "{window}");
    println!(
        "rich layout of {MILLION} messages: {took:.3} s, {} bytes",
        mailbox.heap_bytes()
    );
}

#[tokio::test]
async fn a_window_of_the_million_is_served_exactly() {
    let fake = scan_fake(
        MessageLayout::new(MILLION, MILLION_UID_NEXT)
            .seed(1)
            .gen_mode(GenMode::Fast),
    )
    .await;
    let mailbox = fake.scan_mailbox(ALL_MAIL).expect("the layout");
    let (lo, hi) = (700_000u32, 709_999u32);
    let expected: Vec<(u32, u32)> = mailbox.uids().range(lo, hi).collect();
    let mut raw = examined(&fake, true).await;
    let started = Instant::now();
    let (responses, tagged) = uid_fetch(&mut raw, "F1", &format!("{lo}:{hi}")).await;
    let took = started.elapsed();
    assert_eq!(tagged, "F1 OK Success");
    let got: Vec<(u32, u32)> = responses.iter().map(|r| (r.uid, r.seq)).collect();
    assert_eq!(got, expected);
    assert!(expected.len() > 6_000);
    // The sequence number of the window start is its rank among a million.
    assert!(expected[0].1 > 400_000, "{:?}", expected[0]);
    for r in responses.iter().step_by(997) {
        let truth = fake.message(ALL_MAIL, r.uid).expect("a message");
        assert_eq!(r.header, truth.header);
        assert_eq!(r.word("X-GM-MSGID").unwrap(), truth.gm_msgid.to_string());
    }
    fake.assert_read_only();
    fake.assert_ranges_disjoint();
    println!("{} messages of the million fetched in {took:?}", got.len());
    fake.shutdown().await;
}
