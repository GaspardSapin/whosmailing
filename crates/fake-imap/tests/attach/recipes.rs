//! Milestone M1 (spec 06 section 20): the recipes produce the structure and the ground truth they claim. A tiny
//! independent reader (`reader.rs`) parses the wire text of 100,000 generated messages and must find exactly the
//! parts the generator wrote next to it; hostile recipes must be unreadable for the reason their name says.

use std::collections::BTreeMap;

use whosmailing_fake_imap::{
    ExpectedKind, GeneratedMessage, MessageMix, StructureMix, StructureRecipe, generate_with,
};

use crate::reader::{self, Unreadable};

const KEY: &str = "[Gmail]/All Mail";
const SEED: u64 = 21;

fn messages(mix: &MessageMix, count: u32) -> impl Iterator<Item = GeneratedMessage> + '_ {
    (1..=count).map(move |uid| generate_with(SEED, KEY, mix, uid))
}

fn sum(m: &GeneratedMessage) -> u64 {
    m.expected_parts
        .iter()
        .map(|p| u64::from(p.decoded_bytes))
        .sum()
}

#[test]
fn the_reader_agrees_with_the_ground_truth_of_100000_messages() {
    let mix = MessageMix::default();
    let mut recipes: BTreeMap<String, u32> = BTreeMap::new();
    let mut kinds: BTreeMap<String, u32> = BTreeMap::new();
    let mut unreadable = 0u32;
    let mut with_parts = 0u32;
    let mut most_parts = 0usize;
    for m in messages(&mix, 100_000) {
        *recipes
            .entry(format!("{:?}", m.structure_recipe))
            .or_default() += 1;
        match reader::read(&m.structure) {
            Ok(parts) => {
                assert!(
                    !m.expected_unreadable,
                    "uid {} {:?}: readable, expected unreadable",
                    m.uid, m.structure_recipe
                );
                assert_eq!(
                    parts,
                    m.expected_parts,
                    "uid {} {:?}: {}",
                    m.uid,
                    m.structure_recipe,
                    String::from_utf8_lossy(m.structure.get(..600).unwrap_or(&m.structure))
                );
            }
            Err(why) => {
                unreadable += 1;
                assert!(
                    m.expected_unreadable && m.structure_recipe.is_hostile(),
                    "uid {} {:?}: unreadable ({why:?}), expected readable",
                    m.uid,
                    m.structure_recipe
                );
                assert!(m.expected_parts.is_empty());
            }
        }
        for p in &m.expected_parts {
            *kinds.entry(format!("{:?}", p.kind)).or_default() += 1;
        }
        with_parts += u32::from(!m.expected_parts.is_empty());
        most_parts = most_parts.max(m.expected_parts.len());
        assert!(
            m.structure.len() < 1024 * 1024 + 64 * 1024,
            "a structure fits the client's response cap"
        );
    }
    println!(
        "recipes: {recipes:?}\nkinds: {kinds:?}\nunreadable {unreadable}, with parts {with_parts}, most parts {most_parts}"
    );
    for kind in ["Pdf", "Image", "Archive", "Other"] {
        assert!(kinds.contains_key(kind), "{kind} never expected: {kinds:?}");
    }
    assert!((600..1500).contains(&unreadable), "about 1 %: {unreadable}");
    assert!(
        most_parts >= 255,
        "the saturation recipe shows up: {most_parts}"
    );
    // About a fifth carry an attachment, plus the message recipes and a few related ones.
    assert!((18_000..30_000).contains(&with_parts), "{with_parts}");
    for recipe in [
        "PlainText",
        "Alternative",
        "Signed",
        "Mixed",
        "Related",
        "InlineForward",
        "AttachedMessage",
        "Names",
        "EncodingZoo",
        "ManyAttachments",
        "NilEverywhere",
        "DepthBomb",
        "PartBomb",
        "NameLiteral",
        "MediaTypeBomb",
        "HugeNumber",
        "SaturatedOctets",
        "Unbalanced",
        "Nil",
        "EnvelopeBomb",
        "ControlBytes",
        "ExtensionFlood",
    ] {
        assert!(recipes.contains_key(recipe), "{recipe} never drawn");
    }
}

#[test]
fn every_hostile_recipe_is_unreadable_for_the_reason_it_names() {
    let mix = MessageMix {
        structure: StructureMix {
            hostile_percent: 100,
            ..StructureMix::default()
        },
        ..MessageMix::default()
    };
    let mut seen = BTreeMap::<String, u32>::new();
    for m in messages(&mix, 3_300) {
        let recipe = m.structure_recipe;
        assert!(recipe.is_hostile(), "{recipe:?}");
        *seen.entry(format!("{recipe:?}")).or_default() += 1;
        let got = reader::read(&m.structure);
        let want = match recipe {
            StructureRecipe::DepthBomb => Some(Unreadable::TooDeep),
            StructureRecipe::PartBomb => Some(Unreadable::TooManyParts),
            StructureRecipe::MediaTypeBomb | StructureRecipe::ExtensionFlood => {
                Some(Unreadable::TooLong)
            }
            StructureRecipe::HugeNumber
            | StructureRecipe::Unbalanced
            | StructureRecipe::Nil
            | StructureRecipe::EnvelopeBomb
            | StructureRecipe::ControlBytes => Some(Unreadable::Grammar),
            StructureRecipe::NameLiteral | StructureRecipe::SaturatedOctets => None,
            other => panic!("{other:?} is not a hostile recipe"),
        };
        match want {
            Some(reason) => {
                assert_eq!(got, Err(reason), "{recipe:?}");
                assert!(m.expected_unreadable && m.expected_parts.is_empty());
            }
            None => {
                // Readable on purpose: one PDF, whatever the name or the octet count.
                assert_eq!(got.as_ref().ok(), Some(&m.expected_parts), "{recipe:?}");
                assert!(!m.expected_unreadable);
                assert_eq!(m.expected_parts.len(), 1);
                assert_eq!(m.expected_parts[0].kind, ExpectedKind::Pdf);
            }
        }
    }
    assert_eq!(seen.len(), 11, "{seen:?}");
}

#[test]
fn the_saturating_recipe_expects_the_formula_of_u32_max_and_the_name_literal_is_one_mebibyte() {
    let mix = MessageMix {
        structure: StructureMix {
            hostile_percent: 100,
            ..StructureMix::default()
        },
        ..MessageMix::default()
    };
    let mut checked = (false, false);
    for m in messages(&mix, 600) {
        match m.structure_recipe {
            StructureRecipe::SaturatedOctets => {
                assert_eq!(m.expected_parts[0].decoded_bytes, 3_138_629_946);
                assert!(
                    m.structure
                        .windows(20)
                        .any(|w| w == b"99999999999999999999")
                );
                checked.0 = true;
            }
            StructureRecipe::NameLiteral => {
                let marker = b"{1048576}\r\n";
                assert!(m.structure.windows(marker.len()).any(|w| w == marker));
                assert!(m.structure.len() > 1024 * 1024);
                assert_eq!(m.expected_parts[0].decoded_bytes, 4_000 * 57 / 78);
                checked.1 = true;
            }
            _ => {}
        }
    }
    assert_eq!(checked, (true, true));
}

#[test]
fn the_decoded_size_formula_is_within_one_percent_of_the_real_size() {
    let mix = MessageMix {
        hostile_percent: 0,
        structure: StructureMix {
            hostile_percent: 0,
            ..StructureMix::default()
        },
        ..MessageMix::default()
    };
    let mut checked = 0u32;
    let mut worst = 0.0f64;
    for m in messages(&mix, 30_000) {
        let real = m.true_attachment_bytes;
        // A part is too small to say anything about (padding and the last line weigh more).
        if real < 20_000 || m.expected_parts.is_empty() {
            continue;
        }
        let estimate = sum(&m);
        let error = (estimate as f64 - real as f64).abs() / real as f64;
        worst = worst.max(error);
        // 76-character lines are exact within 1 %, 72 and 64 add about half a percent; the wrapper of an attached
        // message counts its own octets, which hold the inner parts.
        let attached = m.structure_recipe == StructureRecipe::AttachedMessage;
        if !attached {
            assert!(
                error < 0.012,
                "uid {} {:?}: {error}",
                m.uid,
                m.structure_recipe
            );
        }
        checked += 1;
    }
    assert!(checked > 1_000, "{checked}");
    println!("worst error of the size formula: {worst:.4}");
}

#[test]
fn the_parts_fit_inside_the_message() {
    let mix = MessageMix::default();
    for m in messages(&mix, 30_000) {
        if m.expected_unreadable || m.structure_recipe == StructureRecipe::SaturatedOctets {
            continue;
        }
        assert!(
            sum(&m) <= u64::from(m.size),
            "uid {} {:?}: {} bytes of attachments in a message of {}",
            m.uid,
            m.structure_recipe,
            sum(&m),
            m.size
        );
    }
}

#[test]
fn the_name_forms_all_appear_on_the_wire() {
    let mix = MessageMix::default();
    let mut forms = [false; 8];
    let needles: [&[u8]; 8] = [
        b"FILENAME*\" \"utf-8''",
        b"\"FILENAME*0*\"",
        b"=?UTF-8?B?",
        b"=?UTF-8?Q?",
        b"{",
        b"\\\"final\\\"",
        b"\"text\" \"plain\"",
        b"\"Text\" \"Plain\"",
    ];
    for m in messages(&mix, 60_000) {
        for (seen, needle) in forms.iter_mut().zip(needles) {
            *seen |= m.structure.windows(needle.len()).any(|w| w == needle);
        }
    }
    assert!(forms.iter().all(|f| *f), "{forms:?}");
}

#[test]
fn octet_stream_names_decide_the_kind_in_every_form() {
    let mix = MessageMix {
        structure: StructureMix {
            attach_percent: 100,
            related_percent: 0,
            message_percent: 0,
            hostile_percent: 0,
        },
        hostile_percent: 0,
        ..MessageMix::default()
    };
    let mut names = 0u32;
    for m in messages(&mix, 20_000) {
        if m.structure_recipe != StructureRecipe::Names {
            continue;
        }
        names += 1;
        assert_eq!(m.expected_parts.len(), 1, "{:?}", m.structure_recipe);
        let kind = m.expected_parts[0].kind;
        assert!(matches!(kind, ExpectedKind::Pdf | ExpectedKind::Archive));
        let read = reader::read(&m.structure).expect("readable");
        assert_eq!(read, m.expected_parts);
    }
    assert!(names > 1_000, "{names}");
}

#[test]
fn the_structure_changes_no_header_field_and_is_deterministic() {
    let with = MessageMix::default();
    let without = MessageMix {
        structure: StructureMix {
            attach_percent: 0,
            related_percent: 0,
            message_percent: 0,
            hostile_percent: 0,
        },
        ..MessageMix::default()
    };
    let mut changed_by_seed = 0u32;
    for uid in 1..=2_000 {
        let a = generate_with(SEED, KEY, &with, uid);
        let b = generate_with(SEED, KEY, &without, uid);
        assert_eq!(
            (
                &a.flags,
                &a.labels,
                a.size,
                &a.header,
                a.internal_date,
                a.gm_msgid
            ),
            (
                &b.flags,
                &b.labels,
                b.size,
                &b.header,
                b.internal_date,
                b.gm_msgid
            )
        );
        assert_eq!(a, generate_with(SEED, KEY, &with, uid));
        // A plain text part is the same for two seeds when the message is big: only count the others.
        changed_by_seed +=
            u32::from(generate_with(SEED + 1, KEY, &with, uid).structure != a.structure);
    }
    assert!(
        changed_by_seed > 600,
        "the seed changes the structures: {changed_by_seed}"
    );
}

#[test]
fn a_zero_mix_has_no_attachment_and_nothing_hostile() {
    let mix = MessageMix {
        structure: StructureMix {
            attach_percent: 0,
            related_percent: 0,
            message_percent: 0,
            hostile_percent: 0,
        },
        ..MessageMix::default()
    };
    for m in messages(&mix, 5_000) {
        assert!(
            m.expected_parts.is_empty() && !m.expected_unreadable,
            "{:?}",
            m.structure_recipe
        );
        assert_eq!(reader::read(&m.structure).expect("readable"), vec![]);
    }
}

#[test]
fn the_saturation_recipe_has_more_than_255_parts_and_stays_readable() {
    let mix = MessageMix {
        structure: StructureMix {
            attach_percent: 100,
            related_percent: 0,
            message_percent: 0,
            hostile_percent: 0,
        },
        hostile_percent: 0,
        ..MessageMix::default()
    };
    let many = messages(&mix, 8_000)
        .find(|m| m.structure_recipe == StructureRecipe::ManyAttachments)
        .expect("a saturation message in 8,000");
    assert!((255..=300).contains(&many.expected_parts.len()));
    assert!(
        many.expected_parts
            .iter()
            .all(|p| p.kind == ExpectedKind::Archive)
    );
    assert_eq!(
        reader::read(&many.structure).expect("readable"),
        many.expected_parts
    );
    assert!(many.structure.len() < 128 * 1024);
}
