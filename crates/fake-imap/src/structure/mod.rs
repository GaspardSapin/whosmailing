//! The `BODYSTRUCTURE` of the generated messages and their ground truth (spec 06 sections 5 and 13).
//!
//! Each message gets one structure drawn from a recipe, seeded by the digest of the message (deterministic in the
//! seed, the mailbox key, the mix and the UID, independent of every other draw of the generator: adding the
//! structure changed no header). The generator is its own oracle: a recipe knows by construction what a correct
//! reader reports, in a vocabulary of its own (`ExpectedKind`), never by calling a classifier.
//!
//! - `wire.rs`: the tree of parts and the writer of the wire text.
//! - `recipes.rs`: the realistic recipes and their ground truth.
//! - `poison.rs`: the hostile values, also used by `Fault::PoisonStructure`.

mod poison;
mod recipes;
mod wire;

use crate::mailstore::SplitMix;
pub(crate) use poison::value as poisoned_value;
use recipes::Ctx;
use wire::{Case, Encoding, Node};

/// The shares of the recipes of a layout, in percent of the messages (values above 100 act as 100; the three
/// recipe families are taken in this order, so their sum is capped at 100, and the rest is text-only mail).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StructureMix {
    /// Messages drawn from the attachment recipes (mixed with one to three attachments, names in every form,
    /// transfer encodings, hundreds of attachments). Default 20.
    pub attach_percent: u8,
    /// Messages with inline images in a `multipart/related` (and a few with an attachment on top). Default 10.
    pub related_percent: u8,
    /// Messages holding a `message/rfc822` (forwarded inline or attached). Default 3.
    pub message_percent: u8,
    /// Messages whose structure is hostile (`StructureRecipe::is_hostile`). Ignored by `GenMode::Fast`. Default 1.
    pub hostile_percent: u8,
}

impl Default for StructureMix {
    fn default() -> StructureMix {
        StructureMix {
            attach_percent: 20,
            related_percent: 10,
            message_percent: 3,
            hostile_percent: 1,
        }
    }
}

impl StructureMix {
    /// The mix with every share at most 100.
    #[must_use]
    pub fn normalized(mut self) -> StructureMix {
        self.attach_percent = self.attach_percent.min(100);
        self.related_percent = self.related_percent.min(100);
        self.message_percent = self.message_percent.min(100);
        self.hostile_percent = self.hostile_percent.min(100);
        self
    }
}

/// What a correct reader reports for a counted part. The fake's own vocabulary: it does not depend on any
/// WhosMailing crate, and maps one to one onto `whosmailing_model::AttachKind` in the engine tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExpectedKind {
    /// A PDF (by media type, or by the extension of a generic `application/octet-stream`).
    Pdf,
    /// An image (by media type).
    Image,
    /// An archive (by media type, or by extension).
    Archive,
    /// Anything else: Office documents, `message/rfc822`, unknown extensions.
    Other,
}

/// One part a correct reader counts as an attachment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExpectedPart {
    /// The kind.
    pub kind: ExpectedKind,
    /// The estimated decoded size by the formula of spec 06 D9, spelled in this crate (`decoded_bytes`): base64
    /// `octets * 57 / 78`, uuencode `octets * 45 / 62`, any other encoding `octets`. A part of a hostile octet
    /// count carries the formula applied to `u32::MAX`. The clamp to `RFC822.SIZE` is the reader's, not applied
    /// here.
    pub decoded_bytes: u32,
}

/// The recipe a structure was drawn from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StructureRecipe {
    /// One `text/plain`.
    PlainText,
    /// `multipart/alternative` of plain and html.
    Alternative,
    /// `multipart/signed` with a signature part; a few also hold one attachment.
    Signed,
    /// `multipart/mixed`: a body and one to three attachments.
    Mixed,
    /// `multipart/related` with inline images (expected: none), a few with an attachment, a few with an inline
    /// image outside any related part (expected: one image).
    Related,
    /// An inline forwarded `message/rfc822` holding a PDF (expected: one PDF).
    InlineForward,
    /// An attached `message/rfc822` holding a PDF and a zip (expected: one `Other`).
    AttachedMessage,
    /// One `application/octet-stream` attachment named in one of ten forms (disposition only, content type
    /// only, RFC 2231 with and without continuation, RFC 2047 B and Q, literal, escaped, non-ASCII).
    Names,
    /// One zip attachment in a random transfer encoding.
    EncodingZoo,
    /// A photo album: four to twelve JPEG attachments.
    Album,
    /// 255 to 300 tiny attachments.
    ManyAttachments,
    /// A single part with nothing optional: a nameless PDF (expected: none) or a bare text part.
    NilEverywhere,
    /// 10,000 nested multiparts. Unreadable.
    DepthBomb,
    /// 3,000 leaves in one multipart. Unreadable.
    PartBomb,
    /// A PDF whose file name is a 1 MiB literal. **Readable**: the name is ignored, one PDF is expected.
    NameLiteral,
    /// A media type of 10,000 characters. Unreadable.
    MediaTypeBomb,
    /// An octet count of 21 digits. Unreadable.
    HugeNumber,
    /// An octet count of 20 digits (`99999999999999999999`). **Readable**: it saturates at `u32::MAX`, one PDF is
    /// expected, of `decoded_bytes(u32::MAX, base64)`.
    SaturatedOctets,
    /// The last closing parenthesis is missing. Unreadable.
    Unbalanced,
    /// `BODYSTRUCTURE NIL`. Unreadable.
    Nil,
    /// A `message/rfc822` whose envelope holds 64 KiB of text. Unreadable.
    EnvelopeBomb,
    /// Control bytes where a parameter list belongs. Unreadable.
    ControlBytes,
    /// 10,000 unknown extension strings (140 KB). Unreadable.
    ExtensionFlood,
    /// The view of a message built without its structure (`GeneratedMessage` of the header path). Never
    /// returned by a public API.
    Unavailable,
}

impl StructureRecipe {
    /// Whether the recipe is one of the hostile ones (drawn with `StructureMix::hostile_percent`).
    pub fn is_hostile(self) -> bool {
        matches!(
            self,
            StructureRecipe::DepthBomb
                | StructureRecipe::PartBomb
                | StructureRecipe::NameLiteral
                | StructureRecipe::MediaTypeBomb
                | StructureRecipe::HugeNumber
                | StructureRecipe::SaturatedOctets
                | StructureRecipe::Unbalanced
                | StructureRecipe::Nil
                | StructureRecipe::EnvelopeBomb
                | StructureRecipe::ControlBytes
                | StructureRecipe::ExtensionFlood
        )
    }
}

/// The estimated decoded size of `octets` encoded octets (spec 06 D9, spelled here for the ground truth).
pub(crate) fn decoded_bytes(octets: u32, encoding: Encoding) -> u32 {
    let octets = u64::from(octets);
    let decoded = match encoding {
        Encoding::Base64 => octets * 57 / 78,
        Encoding::Uuencode => octets * 45 / 62,
        _ => octets,
    };
    u32::try_from(decoded).unwrap_or(u32::MAX)
}

/// What the generator keeps of a structure.
#[derive(Debug)]
pub(crate) struct Built {
    pub(crate) structure: Vec<u8>,
    pub(crate) expected_parts: Vec<ExpectedPart>,
    pub(crate) expected_unreadable: bool,
    pub(crate) recipe: StructureRecipe,
    pub(crate) true_bytes: u64,
}

/// Octets kept free for the headers and the envelope of a message when a structure is sized.
const SLACK_OCTETS: u32 = 200;
/// Least budget a structure is sized for (a message with a huge header has almost no room left).
const MIN_BUDGET: u32 = 256;

/// Draws and builds the structure of one message.
///
/// Input: the message's own stream, the mix, the `RFC822.SIZE` and the header length (the structure is sized to
/// fit in the rest), the UID (it numbers the file names). The draws are made in a fixed order whatever the
/// branches do.
pub(crate) fn build(
    rng: &mut SplitMix,
    mix: &StructureMix,
    size: u32,
    header_len: u32,
    uid: u32,
) -> Built {
    let hostile_roll = rng.below(100);
    let family_roll = rng.below(100);
    let fine_roll = rng.below(1000);
    let case_roll = rng.below(100);
    let hostile_pick = rng.below(11);
    let case = match case_roll {
        0..=5 => Case::Lower,
        6..=11 => Case::Title,
        _ => Case::Upper,
    };
    let budget = size
        .saturating_sub(header_len)
        .saturating_sub(SLACK_OCTETS)
        .max(MIN_BUDGET);
    let mut ctx = Ctx {
        rng,
        budget,
        uid,
        parts: Vec::new(),
        true_bytes: 0,
    };
    let mix = mix.normalized();
    let message_end = u64::from(mix.message_percent);
    let related_end = message_end + u64::from(mix.related_percent);
    let attach_end = related_end + u64::from(mix.attach_percent);

    let (recipe, shape) = if hostile_roll < u64::from(mix.hostile_percent) {
        hostile(&mut ctx, hostile_pick)
    } else if family_roll < message_end {
        let attached = fine_roll.is_multiple_of(2);
        let recipe = if attached {
            StructureRecipe::AttachedMessage
        } else {
            StructureRecipe::InlineForward
        };
        (recipe, Shape::Tree(ctx.message(attached)))
    } else if family_roll < related_end {
        (StructureRecipe::Related, Shape::Tree(ctx.related()))
    } else if family_roll < attach_end {
        match fine_roll {
            0 => (
                StructureRecipe::ManyAttachments,
                Shape::Tree(ctx.many_attachments()),
            ),
            1..=150 => (StructureRecipe::Names, Shape::Tree(ctx.names())),
            151..=290 => (
                StructureRecipe::EncodingZoo,
                Shape::Tree(ctx.encoding_zoo()),
            ),
            291..=390 => (StructureRecipe::Album, Shape::Tree(ctx.album())),
            _ => (StructureRecipe::Mixed, Shape::Tree(ctx.mixed())),
        }
    } else {
        match fine_roll {
            0..=29 => (
                StructureRecipe::Signed,
                Shape::Tree(ctx.signed(mix.attach_percent > 0)),
            ),
            30..=44 => (
                StructureRecipe::NilEverywhere,
                Shape::Tree(ctx.nil_everywhere()),
            ),
            45..=399 => {
                let octets = ctx.budget.min(1_500) / 3 + 40;
                (
                    StructureRecipe::PlainText,
                    Shape::Tree(Node::Leaf(ctx.text_leaf("PLAIN", octets))),
                )
            }
            _ => (StructureRecipe::Alternative, Shape::Tree(ctx.alternative())),
        }
    };
    let mut structure = Vec::new();
    match shape {
        Shape::Tree(node) => wire::render(&mut structure, case, &node),
        Shape::Raw(bytes) => structure = bytes,
    }
    Built {
        structure,
        expected_unreadable: recipe.is_hostile()
            && !matches!(
                recipe,
                StructureRecipe::NameLiteral | StructureRecipe::SaturatedOctets
            ),
        expected_parts: ctx.parts,
        recipe,
        true_bytes: ctx.true_bytes,
    }
}

/// The value of a structure: a tree to write (in the message's case) or the bytes of a hostile value.
enum Shape {
    Tree(Node),
    Raw(Vec<u8>),
}

/// One of the hostile recipes. `pick` is in `0..11`.
fn hostile(ctx: &mut Ctx<'_>, pick: u64) -> (StructureRecipe, Shape) {
    let readable_pdf = |ctx: &mut Ctx<'_>, octets: u32| {
        ctx.parts.push(ExpectedPart {
            kind: ExpectedKind::Pdf,
            decoded_bytes: decoded_bytes(octets, Encoding::Base64),
        });
    };
    match pick {
        0 => (
            StructureRecipe::DepthBomb,
            Shape::Raw(poison::deep_nest(poison::BOMB_DEPTH)),
        ),
        1 => (
            StructureRecipe::PartBomb,
            Shape::Raw(poison::many_parts(poison::BOMB_LEAVES)),
        ),
        2 => {
            readable_pdf(ctx, poison::NAME_LITERAL_PDF_OCTETS);
            (
                StructureRecipe::NameLiteral,
                Shape::Raw(poison::name_literal(poison::NAME_LITERAL_BYTES)),
            )
        }
        3 => (
            StructureRecipe::MediaTypeBomb,
            Shape::Raw(poison::media_type_bomb()),
        ),
        4 => (
            StructureRecipe::HugeNumber,
            Shape::Raw(poison::octets_text(poison::TOO_MANY_DIGITS)),
        ),
        5 => {
            readable_pdf(ctx, u32::MAX);
            (
                StructureRecipe::SaturatedOctets,
                Shape::Raw(poison::octets_text(poison::SATURATING_OCTETS)),
            )
        }
        6 => {
            let mut valid = Vec::new();
            wire::render(&mut valid, Case::Upper, &ctx.mixed());
            ctx.parts.clear();
            ctx.true_bytes = 0;
            (
                StructureRecipe::Unbalanced,
                Shape::Raw(poison::unbalanced(&valid)),
            )
        }
        7 => (StructureRecipe::Nil, Shape::Raw(b"NIL".to_vec())),
        8 => (
            StructureRecipe::EnvelopeBomb,
            Shape::Raw(poison::envelope_bomb()),
        ),
        9 => (
            StructureRecipe::ControlBytes,
            Shape::Raw(poison::control_bytes()),
        ),
        _ => (
            StructureRecipe::ExtensionFlood,
            Shape::Raw(poison::extension_flood()),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn built(uid: u32, mix: &StructureMix) -> Built {
        let mut rng = SplitMix(u64::from(uid).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 5);
        build(&mut rng, mix, 500_000, 150, uid)
    }

    #[test]
    fn the_formula_is_the_one_of_the_spec() {
        assert_eq!(decoded_bytes(78, Encoding::Base64), 57);
        assert_eq!(decoded_bytes(62, Encoding::Uuencode), 45);
        for plain in [
            Encoding::SevenBit,
            Encoding::EightBit,
            Encoding::Binary,
            Encoding::QuotedPrintable,
            Encoding::Unknown,
        ] {
            assert_eq!(decoded_bytes(1234, plain), 1234);
        }
        assert_eq!(decoded_bytes(u32::MAX, Encoding::Base64), 3_138_629_946);
    }

    #[test]
    fn a_build_is_deterministic_and_every_recipe_shows_up() {
        let mix = StructureMix {
            hostile_percent: 5,
            ..StructureMix::default()
        };
        let mut seen = std::collections::BTreeMap::<String, u32>::new();
        for uid in 1..=40_000 {
            let a = built(uid, &mix);
            let b = built(uid, &mix);
            assert_eq!(a.structure, b.structure);
            assert_eq!(a.expected_parts, b.expected_parts);
            *seen.entry(format!("{:?}", a.recipe)).or_default() += 1;
        }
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
            "Album",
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
            assert!(seen.contains_key(recipe), "{recipe} never drawn: {seen:?}");
        }
        assert!(!seen.contains_key("Unavailable"));
    }

    #[test]
    fn shares_follow_the_mix() {
        let mix = StructureMix::default();
        let (mut attach, mut related, mut message, mut hostile) = (0u32, 0u32, 0u32, 0u32);
        let total = 20_000u32;
        for uid in 1..=total {
            match built(uid, &mix).recipe {
                StructureRecipe::Mixed
                | StructureRecipe::Names
                | StructureRecipe::EncodingZoo
                | StructureRecipe::Album
                | StructureRecipe::ManyAttachments => attach += 1,
                StructureRecipe::Related => related += 1,
                StructureRecipe::InlineForward | StructureRecipe::AttachedMessage => message += 1,
                r if r.is_hostile() => hostile += 1,
                _ => {}
            }
        }
        let pct = |n: u32| f64::from(n) * 100.0 / f64::from(total);
        assert!(
            (18.0..22.0).contains(&pct(attach)),
            "attach {}",
            pct(attach)
        );
        assert!(
            (8.5..11.5).contains(&pct(related)),
            "related {}",
            pct(related)
        );
        assert!(
            (2.4..3.6).contains(&pct(message)),
            "message {}",
            pct(message)
        );
        assert!(
            (0.6..1.5).contains(&pct(hostile)),
            "hostile {}",
            pct(hostile)
        );
    }

    #[test]
    fn a_zero_mix_gives_only_text() {
        let mix = StructureMix {
            attach_percent: 0,
            related_percent: 0,
            message_percent: 0,
            hostile_percent: 0,
        };
        for uid in 1..=3_000 {
            let b = built(uid, &mix);
            assert!(
                b.expected_parts.is_empty() && !b.expected_unreadable,
                "{:?}",
                b.recipe
            );
        }
    }

    #[test]
    fn every_share_at_100_is_clamped() {
        let mix = StructureMix {
            attach_percent: 250,
            related_percent: 250,
            message_percent: 250,
            hostile_percent: 0,
        };
        let n = mix.normalized();
        assert_eq!(
            (n.attach_percent, n.related_percent, n.message_percent),
            (100, 100, 100)
        );
        // The first family takes everything: only message recipes appear.
        for uid in 1..=500 {
            assert!(matches!(
                built(uid, &mix).recipe,
                StructureRecipe::InlineForward | StructureRecipe::AttachedMessage
            ));
        }
    }
}
