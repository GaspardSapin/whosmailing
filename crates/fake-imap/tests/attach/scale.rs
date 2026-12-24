//! Milestone M3 (spec 06 sections 13 and 14): the `Fast` pool at 1,000,000 messages and the bytes per message of the
//! default mix (gate B10: between 350 and 550 bytes, a guard against a drifting fake).

use std::time::Instant;

use whosmailing_fake_imap::{
    FAST_POOL_SIZE, FakeGmail, GenMode, MessageLayout, MessageMix, StructureMix, StructureRecipe,
};

use crate::common::{ALL_MAIL, examined};
use crate::support::{fake_with, fetch_structures};

const BAND: std::ops::RangeInclusive<f64> = 350.0..=550.0;

/// Bytes per message the fake wrote for the structure fetches of `fake`, over `messages` messages.
fn per_message(fake: &FakeGmail, messages: u64) -> f64 {
    fake.structure_bytes() as f64 / messages as f64
}

/// The default shares without the hostile header and structure (a bench runs `Fast`, which has none; in `Rich`
/// mode 1 % of hostile structures weigh 1.3 KB per message on average, which is their purpose).
fn clean() -> MessageMix {
    MessageMix {
        hostile_percent: 0,
        structure: StructureMix {
            hostile_percent: 0,
            ..StructureMix::default()
        },
        ..MessageMix::default()
    }
}

#[tokio::test]
async fn a_rich_mailbox_of_the_default_mix_costs_350_to_550_bytes_per_message() {
    let layout = MessageLayout::new(20_000, 20_001).seed(3).mix(clean());
    let fake = fake_with(layout).await;
    let mut raw = examined(&fake, false).await;
    let mut seen = 0u64;
    for (i, lo) in (1..=20_000u32).step_by(2_000).enumerate() {
        let (responses, tagged) =
            fetch_structures(&mut raw, &format!("B{i}"), &format!("{lo}:{}", lo + 1_999)).await;
        assert!(tagged.contains(" OK"), "{tagged}");
        seen += responses.len() as u64;
    }
    assert_eq!(seen, 20_000);
    let mean = per_message(&fake, seen);
    println!("Rich, default mix, no CONDSTORE: {mean:.1} B per message");
    assert!(BAND.contains(&mean), "{mean}");
    fake.assert_read_only();
    fake.assert_no_body_bytes();
    fake.shutdown().await;
}

#[tokio::test]
async fn the_whole_fast_pool_costs_350_to_550_bytes_per_message_with_or_without_modseq() {
    let layout = MessageLayout::new(FAST_POOL_SIZE, FAST_POOL_SIZE + 1)
        .seed(3)
        .gen_mode(GenMode::Fast);
    let fake = fake_with(layout).await;
    let mut plain = examined(&fake, false).await;
    let (responses, tagged) = fetch_structures(&mut plain, "F1", "1:8192").await;
    assert!(tagged.contains(" OK"));
    assert_eq!(responses.len(), 8192);
    let without = per_message(&fake, 8192);
    let mut with_modseq = examined(&fake, true).await;
    let before = fake.structure_bytes();
    let (responses, _) = fetch_structures(&mut with_modseq, "F2", "1:8192").await;
    assert_eq!(responses.len(), 8192);
    let with = (fake.structure_bytes() - before) as f64 / 8192.0;
    println!(
        "Fast pool, all {FAST_POOL_SIZE} slots: {without:.1} B per message, {with:.1} B with MODSEQ"
    );
    assert!(
        BAND.contains(&without) && BAND.contains(&with),
        "{without} {with}"
    );
    assert!(with > without + 8.0, "MODSEQ (n) costs a dozen bytes");
    fake.shutdown().await;
}

#[test]
fn the_pool_mix_holds_every_realistic_recipe_and_no_hostile_one() {
    let mailbox = MessageLayout::new(FAST_POOL_SIZE, FAST_POOL_SIZE + 1)
        .seed(3)
        .gen_mode(GenMode::Fast)
        .build();
    let mut recipes = std::collections::BTreeSet::new();
    let mut with_parts = 0u32;
    for uid in 1..=FAST_POOL_SIZE {
        let m = mailbox.message(uid).expect("a message");
        assert!(
            !m.structure_recipe.is_hostile() && !m.expected_unreadable,
            "uid {uid}"
        );
        assert_ne!(m.structure_recipe, StructureRecipe::Unavailable);
        recipes.insert(format!("{:?}", m.structure_recipe));
        with_parts += u32::from(!m.expected_parts.is_empty());
    }
    for recipe in [
        "PlainText",
        "Alternative",
        "Mixed",
        "Related",
        "Names",
        "Signed",
        "AttachedMessage",
    ] {
        assert!(recipes.contains(recipe), "{recipe}: {recipes:?}");
    }
    let share = f64::from(with_parts) * 100.0 / f64::from(FAST_POOL_SIZE);
    assert!(
        (18.0..32.0).contains(&share),
        "{share} % of the pool carries an attachment"
    );
}

#[tokio::test]
async fn a_fast_mailbox_of_a_million_messages_builds_fast_and_serves_ground_truth() {
    let started = Instant::now();
    let layout = MessageLayout::new(1_000_000, 1_500_001)
        .seed(5)
        .gen_mode(GenMode::Fast);
    let fake = fake_with(layout).await;
    let built = started.elapsed();
    println!("1,000,000 Fast messages, fake started in {built:?}");
    assert!(built.as_secs() < 30, "{built:?}");
    let scan = fake.scan_mailbox(ALL_MAIL).expect("the scan mailbox");
    let heap = scan.heap_bytes();
    println!("heap of the layout and pool: {} MB", heap / 1_000_000);
    assert!(heap < 64 * 1024 * 1024, "{heap}");
    let mut raw = examined(&fake, false).await;
    let mut seen = 0u64;
    for (i, (lo, hi)) in [
        (1u32, 15_000u32),
        (700_000, 715_000),
        (1_485_000, 1_500_000),
    ]
    .into_iter()
    .enumerate()
    {
        let (responses, tagged) =
            fetch_structures(&mut raw, &format!("M{i}"), &format!("{lo}:{hi}")).await;
        assert!(tagged.contains(" OK"), "{tagged}");
        assert!(responses.len() > 8_000, "{}", responses.len());
        assert!(responses.windows(2).all(|w| w[0].uid() < w[1].uid()));
        for r in responses.iter().step_by(997) {
            let truth = fake
                .message(ALL_MAIL, r.uid().expect("uid"))
                .expect("message");
            assert_eq!(r.value().as_deref(), Some(truth.structure.as_slice()));
            assert!(!truth.expected_unreadable);
        }
        seen += responses.len() as u64;
    }
    let mean = per_message(&fake, seen);
    println!("1M Fast, {seen} messages fetched: {mean:.1} B per message");
    assert!(BAND.contains(&mean), "{mean}");
    fake.assert_read_only();
    fake.assert_no_body_bytes();
    fake.shutdown().await;
}
