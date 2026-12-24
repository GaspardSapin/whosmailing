//! QA step 6, fake Gmail (module `qa_step6` of the `attach` binary, `make qa-step6`): attacks on the fake itself,
//! written from `docs/specs/06-attachments.md` section 13, because every engine and CLI verdict is only as good as
//! its ground truth: determinism, the wire value equal to the generated one for every UID after mutations,
//! `NoCondstore`, and the declared poisons that reach the wire as documented.

use std::collections::BTreeSet;

use whosmailing_fake_imap::{
    Fault, GeneratedMessage, MessageLayout, MessageMix, Mutation, StructureMix, StructurePoison,
    StructureRecipe,
};

use crate::common::{ALL_MAIL, ME, examined};
use crate::support::{fake_with, fetch_structures, layout, truth};

fn mix(structure: StructureMix) -> MessageMix {
    MessageMix {
        hostile_percent: 0,
        structure,
        ..MessageMix::default()
    }
}

fn all_hostile() -> MessageLayout {
    MessageLayout::new(600, 900).seed(41).mix(mix(StructureMix {
        attach_percent: 0,
        related_percent: 0,
        message_percent: 0,
        hostile_percent: 100,
    }))
}

fn signature(m: &GeneratedMessage) -> (Vec<u8>, Vec<(String, u32)>, bool, u32) {
    (
        m.structure.clone(),
        m.expected_parts
            .iter()
            .map(|p| (format!("{:?}", p.kind), p.decoded_bytes))
            .collect(),
        m.expected_unreadable,
        m.size,
    )
}

#[tokio::test]
async fn two_fakes_with_the_same_layout_agree_and_another_seed_differs() {
    let a = fake_with(layout(400, 700)).await;
    let b = fake_with(layout(400, 700)).await;
    let c = fake_with(layout(400, 700).seed(8)).await;
    let (ta, tb, tc) = (truth(&a), truth(&b), truth(&c));
    assert_eq!(ta.len(), 400);
    for (x, y) in ta.iter().zip(&tb) {
        assert_eq!(x.uid, y.uid);
        assert_eq!(signature(x), signature(y), "uid {}", x.uid);
    }
    let differing = ta
        .iter()
        .zip(&tc)
        .filter(|(x, y)| x.uid != y.uid || x.structure != y.structure)
        .count();
    assert!(
        differing > 100,
        "the seed must change the mailbox ({differing})"
    );
    for f in [a, b, c] {
        f.shutdown().await;
    }
}

#[tokio::test]
async fn the_hostile_only_mix_is_hostile_and_every_hostile_recipe_says_what_it_is() {
    let fake = fake_with(all_hostile()).await;
    let all = truth(&fake);
    assert_eq!(all.len(), 600);
    let mut seen = BTreeSet::new();
    for m in &all {
        assert!(
            m.structure_recipe.is_hostile(),
            "uid {}: {:?} is not hostile",
            m.uid,
            m.structure_recipe
        );
        seen.insert(format!("{:?}", m.structure_recipe));
        let readable = matches!(
            m.structure_recipe,
            StructureRecipe::NameLiteral | StructureRecipe::SaturatedOctets
        );
        assert_eq!(m.expected_unreadable, !readable, "{:?}", m.structure_recipe);
        if m.expected_unreadable {
            assert!(m.expected_parts.is_empty(), "{:?}", m.structure_recipe);
        } else {
            assert_eq!(m.expected_parts.len(), 1, "{:?}", m.structure_recipe);
        }
    }
    assert!(
        seen.len() >= 8,
        "the hostile mix covers many recipes: {seen:?}"
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn after_an_append_and_a_delete_the_wire_serves_the_new_truth_and_never_the_deleted_uid() {
    let fake = fake_with(layout(200, 400)).await;
    let before = fake.mailbox_digest(ALL_MAIL).unwrap();
    let uids = fake.existing_uids(ALL_MAIL);
    let gone = [uids[0], uids[100], uids[199]];
    let mut ops: Vec<Mutation> = gone.iter().map(|&u| Mutation::Delete(u)).collect();
    ops.push(Mutation::Append(40));
    fake.mutate(ME, ALL_MAIL, &ops).unwrap();
    assert_ne!(fake.mailbox_digest(ALL_MAIL).unwrap(), before);
    let now = fake.existing_uids(ALL_MAIL);
    assert_eq!(now.len(), 200 - 3 + 40);
    let mut raw = examined(&fake, false).await;
    let top = now.last().copied().unwrap();
    let (found, tagged) = fetch_structures(&mut raw, "S1", &format!("1:{top}")).await;
    assert!(tagged.starts_with("S1 OK"), "{tagged}");
    let served: Vec<u32> = found.iter().filter_map(|r| r.uid()).collect();
    assert_eq!(served, now, "ascending, every live UID, no deleted one");
    for r in &found {
        let m = fake.message(ALL_MAIL, r.uid().unwrap()).unwrap();
        assert_eq!(r.value().unwrap(), m.structure, "uid {}", m.uid);
    }
    let appended: Vec<_> = now.iter().filter(|u| **u > 400).collect();
    assert_eq!(appended.len(), 40);
    fake.assert_read_only();
    fake.assert_no_body_bytes();
    fake.shutdown().await;
}

#[tokio::test]
async fn without_condstore_no_modseq_is_ever_sent_even_after_enable() {
    let fake = fake_with(layout(60, 100)).await;
    fake.set_faults(vec![Fault::NoCondstore]);
    let mut raw = examined(&fake, true).await;
    let (found, tagged) = fetch_structures(&mut raw, "S1", "1:99").await;
    assert!(tagged.starts_with("S1 OK") && found.len() == 60, "{tagged}");
    assert!(
        found.iter().all(|r| !r.has_modseq()),
        "MODSEQ without CONDSTORE"
    );
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn a_poison_for_one_uid_leaves_every_other_response_equal_to_the_truth() {
    let fake = fake_with(layout(120, 200)).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let victim = uids[60];
    for kind in [
        StructurePoison::Nil,
        StructurePoison::Unbalanced,
        StructurePoison::HugeNumber,
        StructurePoison::DeepNest { depth: 500 },
        StructurePoison::ExtraItems { n: 3 },
        StructurePoison::RepeatedItem,
    ] {
        fake.set_faults(vec![Fault::PoisonStructureUid { uid: victim, kind }]);
        let mut raw = examined(&fake, false).await;
        let (found, tagged) = fetch_structures(&mut raw, "S1", "1:199").await;
        assert!(tagged.starts_with("S1 OK"), "{kind:?}: {tagged}");
        let mut changed = 0;
        for r in &found {
            let Some(uid) = r.uid() else { continue };
            let m = fake.message(ALL_MAIL, uid).unwrap();
            if uid == victim {
                changed += usize::from(r.value().as_deref() != Some(&m.structure[..]));
            } else {
                assert_eq!(
                    r.value().unwrap(),
                    m.structure,
                    "{kind:?}: uid {uid} was touched"
                );
            }
        }
        assert!(changed <= 1, "{kind:?}");
    }
    fake.set_faults(Vec::new());
    fake.assert_read_only();
    fake.shutdown().await;
}
