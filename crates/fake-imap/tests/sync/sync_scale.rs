//! The mutation overlay at the size of the 1,000,000 message bench (spec 05 section 12, milestone M3): a plan
//! of 1 % read-state changes, 1 % labels, 1 % deletes and 10,000 appends applies in a fraction of a second on
//! a few megabytes, and the changes and the deletions are found by windows exactly.

use crate::common;

use std::collections::BTreeSet;
use std::time::Instant;

use common::{ALL_MAIL, ME, changes, examined, scan_fake_with, search_numbers, uid_search};
use whosmailing_fake_imap::{GenMode, MessageLayout, MutationPlan};

const MILLION: u32 = 1_000_000;
const MILLION_UID_NEXT: u32 = 1_500_001;
/// The `HIGHESTMODSEQ` of the unmutated million.
const BASE_HIGHEST: u64 = 10_000_001;
/// Budget of one plan (the bench starts the fake twice, so it is paid once per start).
const PLAN_BUDGET_SECS: f64 = 5.0;
/// Heap the overlay may add to the layout.
const OVERLAY_BUDGET_BYTES: usize = 8 * 1024 * 1024;
/// UIDs of one changes window.
const CHANGES_WINDOW: u32 = 100_000;
/// UIDs of one search window.
const SEARCH_WINDOW: u32 = 20_000;

fn plan() -> MutationPlan {
    MutationPlan {
        seed: 7,
        flag_bp: 100,
        label_bp: 100,
        delete_bp: 100,
        append: 10_000,
        new_uidvalidity: None,
    }
}

#[tokio::test]
async fn a_plan_over_a_million_messages_is_cheap_and_found_exactly_by_windows() {
    let layout = MessageLayout::new(MILLION, MILLION_UID_NEXT)
        .seed(1)
        .gen_mode(GenMode::Fast);
    let fake = scan_fake_with(layout, false).await;
    let scan = fake.scan_mailbox(ALL_MAIL).expect("layout");
    let before = scan.heap_bytes();
    let started = Instant::now();
    let report = fake.mutate_plan(ME, ALL_MAIL, &plan()).expect("applied");
    let took = started.elapsed().as_secs_f64();
    assert!(took < PLAN_BUDGET_SECS, "applied in {took:.3} s");
    let grew = scan.heap_bytes().saturating_sub(before);
    assert!(
        grew < OVERLAY_BUDGET_BYTES,
        "the overlay holds {grew} bytes"
    );
    assert_eq!(
        (
            report.flagged,
            report.relabeled,
            report.deleted,
            report.appended
        ),
        (10_000, 10_000, 10_000, 10_000)
    );
    // Deletes do not move the modseq: 10,000 + 10,000 + 10,000 appended.
    assert_eq!(report.highest_modseq, BASE_HIGHEST + 30_000);
    assert_eq!(scan.exists(), MILLION - 10_000 + 10_000);

    let changed = fake.mailbox_changes(ALL_MAIL).expect("changes");
    assert_eq!(changed.touched.len(), 20_000);
    assert_eq!(
        (changed.deleted.len(), changed.appended.len()),
        (10_000, 10_000)
    );
    let expected: BTreeSet<u32> = changed
        .touched
        .iter()
        .chain(changed.appended.iter())
        .copied()
        .collect();

    // The changes, window by window, are exactly the touched and appended, once.
    let mut raw = examined(&fake, true).await;
    let top = scan.uid_next();
    let started = Instant::now();
    let mut got = Vec::new();
    let mut lo = 1u32;
    while lo < top {
        let hi = (lo + CHANGES_WINDOW - 1).min(top - 1);
        let (window, tagged) = changes(&mut raw, "C1", &format!("{lo}:{hi}"), BASE_HIGHEST).await;
        assert_eq!(tagged, "C1 OK Success");
        got.extend(window.into_iter().map(|c| c.uid));
        lo = hi + 1;
    }
    let changes_took = started.elapsed();
    assert_eq!(got.len(), expected.len());
    assert_eq!(got.iter().copied().collect::<BTreeSet<u32>>(), expected);
    assert!(got.windows(2).all(|w| w[0] < w[1]));

    // The deletions, by search windows: the UIDs of the base that are gone are exactly the deleted ones.
    let started = Instant::now();
    let mut listed = Vec::new();
    let mut lo = 1u32;
    while lo < top {
        let hi = (lo + SEARCH_WINDOW - 1).min(top - 1);
        listed.extend(search_numbers(&uid_search(&mut raw, "S1", lo, hi).await));
        lo = hi + 1;
    }
    let search_took = started.elapsed();
    assert_eq!(listed, fake.existing_uids(ALL_MAIL));
    let listed: BTreeSet<u32> = listed.into_iter().collect();
    let base = MessageLayout::new(MILLION, MILLION_UID_NEXT)
        .seed(1)
        .build();
    let gone: Vec<u32> = base
        .uids()
        .to_vec()
        .into_iter()
        .filter(|u| !listed.contains(u))
        .collect();
    assert_eq!(gone, changed.deleted);

    fake.assert_read_only();
    println!(
        "plan applied in {took:.3} s, overlay +{grew} bytes, {} changes in {changes_took:?}, {} UIDs searched in {search_took:?}",
        got.len(),
        listed.len()
    );
    fake.shutdown().await;
}
