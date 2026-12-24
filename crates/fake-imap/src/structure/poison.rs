//! Hostile `BODYSTRUCTURE` values: the shapes of `StructurePoison` and of the hostile recipes of the generator.
//!
//! Every function returns the wire text that follows `BODYSTRUCTURE ` in a response. The sizes that matter are
//! chosen against the caps of the client (spec 06 sections 6.3 and 6.4): 256 KiB per line, 1 MiB per literal,
//! 1.25 MiB per response, 128 KiB of structure outside literals, 1,024 nodes, depth 16, 20 digits per number,
//! 16 KiB of envelope. A recipe that must reach the parser (not the framer) stays under the line cap.

use super::wire::{self, Case, Disposition, Embedded, Encoding, Leaf, Node, Param, Value};
use crate::config::StructurePoison;

/// Largest nesting a poison asks for.
pub(crate) const MAX_DEPTH: u32 = 100_000;
/// Most leaves a poison asks for.
pub(crate) const MAX_PARTS: u32 = 200_000;
/// Largest file-name literal a poison asks for.
pub(crate) const MAX_LITERAL_BYTES: u32 = 8 * 1024 * 1024;
/// Most unknown items a poison adds.
pub(crate) const MAX_EXTRA_ITEMS: u32 = 10_000;
/// Length of the line of `StructurePoison::OversizeLine`.
pub(crate) const OVERSIZE_LINE_BYTES: usize = 300 * 1024;
/// Literals of `StructurePoison::OversizeResponse` and the size of each.
pub(crate) const OVERSIZE_LITERALS: usize = 7;
pub(crate) const OVERSIZE_LITERAL_BYTES: usize = 200 * 1024;
/// Announced and sent bytes of `StructurePoison::TruncatedLiteral`.
pub(crate) const TRUNCATED_ANNOUNCED: usize = 50_000;
pub(crate) const TRUNCATED_SENT: usize = 100;
/// The recipes' own sizes: nesting of the depth bomb, leaves of the part bomb, characters of the media type,
/// bytes of the file-name literal, quoted bytes of the envelope, items of the extension flood.
pub(crate) const BOMB_DEPTH: u32 = 10_000;
pub(crate) const BOMB_LEAVES: u32 = 3_000;
pub(crate) const MEDIA_TYPE_CHARS: usize = 10_000;
pub(crate) const NAME_LITERAL_BYTES: u32 = 1024 * 1024;
/// The octets of the PDF of `name_literal`.
pub(crate) const NAME_LITERAL_PDF_OCTETS: u32 = 4_000;
pub(crate) const ENVELOPE_BYTES: usize = 64 * 1024;
pub(crate) const EXTENSION_ITEMS: usize = 10_000;
/// The octet count of the saturating recipe (20 digits) and of the one digit too many (21).
pub(crate) const SATURATING_OCTETS: &str = "99999999999999999999";
pub(crate) const TOO_MANY_DIGITS: &str = "999999999999999999999";
/// A response that is not IMAP: unbalanced, a control byte, a literal marker that is not one.
const GARBAGE: &[u8] = b"((((\x01 {zz}";
/// A minimal valid leaf (30 bytes).
const MIN_LEAF: &[u8] = b"(\"A\" \"B\" NIL NIL NIL \"7BIT\" 1)";
/// The closing of one nesting level.
const NEST_CLOSE: &[u8] = b" \"MIXED\")";

/// The value a poison puts after `BODYSTRUCTURE `, built from the message's own `valid` value where the poison
/// keeps it. `None` for the poisons that change the response rather than the value (`OutOfRangeUid`,
/// `DuplicateUid`, `NoUid`).
pub(crate) fn value(poison: StructurePoison, valid: &[u8]) -> Option<Vec<u8>> {
    Some(match poison {
        StructurePoison::Garbage => GARBAGE.to_vec(),
        StructurePoison::OversizeLine => oversize_line(),
        StructurePoison::OversizeResponse => oversize_response(),
        StructurePoison::DeepNest { depth } => deep_nest(depth.clamp(1, MAX_DEPTH)),
        StructurePoison::ManyParts { n } => many_parts(n.clamp(1, MAX_PARTS)),
        StructurePoison::HugeLiteral { bytes } => name_literal(bytes.min(MAX_LITERAL_BYTES)),
        StructurePoison::HugeNumber => octets_text(TOO_MANY_DIGITS),
        StructurePoison::Unbalanced => unbalanced(valid),
        StructurePoison::TruncatedLiteral => truncated_literal(),
        StructurePoison::Nil => b"NIL".to_vec(),
        StructurePoison::RepeatedItem => repeated(valid),
        StructurePoison::ExtraItems { n } => extra_items(valid, n.min(MAX_EXTRA_ITEMS)),
        StructurePoison::OutOfRangeUid | StructurePoison::DuplicateUid | StructurePoison::NoUid => {
            return None;
        }
    })
}

/// `depth` multiparts, each holding the next, a minimal leaf at the bottom.
pub(crate) fn deep_nest(depth: u32) -> Vec<u8> {
    let levels = usize::try_from(depth).unwrap_or(0);
    let mut out = Vec::with_capacity(levels * (1 + NEST_CLOSE.len()) + MIN_LEAF.len());
    out.extend(std::iter::repeat_n(b'(', levels));
    out.extend_from_slice(MIN_LEAF);
    for _ in 0..levels {
        out.extend_from_slice(NEST_CLOSE);
    }
    out
}

/// One multipart of `n` minimal leaves.
pub(crate) fn many_parts(n: u32) -> Vec<u8> {
    let count = usize::try_from(n).unwrap_or(0);
    let mut out = Vec::with_capacity(count * MIN_LEAF.len() + 16);
    out.push(b'(');
    for _ in 0..count {
        out.extend_from_slice(MIN_LEAF);
    }
    out.extend_from_slice(NEST_CLOSE);
    out
}

/// A multipart holding a text part and a PDF attachment whose file name is a literal of `bytes` bytes. Readable
/// while `bytes` fits the literal cap of the client: the name is ignored.
pub(crate) fn name_literal(bytes: u32) -> Vec<u8> {
    let mut pdf = Leaf::basic(
        "APPLICATION",
        "PDF",
        Encoding::Base64,
        NAME_LITERAL_PDF_OCTETS,
    );
    pdf.params = vec![Param::quoted("NAME", "doc.pdf")];
    pdf.disposition = Some(Disposition {
        kind: "ATTACHMENT",
        params: vec![Param {
            name: "FILENAME".to_owned(),
            value: Value::Literal(vec![b'x'; usize::try_from(bytes).unwrap_or(0)]),
        }],
    });
    render(&Node::multi(
        "MIXED",
        vec![Node::Leaf(Leaf::text("PLAIN", 100)), Node::Leaf(pdf)],
    ))
}

/// A multipart holding a text part and a PDF attachment of the given octet count text (digits as written).
pub(crate) fn octets_text(digits: &str) -> Vec<u8> {
    let text = render(&Node::Leaf(Leaf::text("PLAIN", 100)));
    let mut out = b"(".to_vec();
    out.extend_from_slice(&text);
    out.extend_from_slice(
        format!(
            "(\"APPLICATION\" \"PDF\" (\"NAME\" \"big.pdf\") NIL NIL \"BASE64\" {digits} NIL (\"ATTACHMENT\" (\"FILENAME\" \"big.pdf\")) NIL NIL) \"MIXED\" (\"BOUNDARY\" \"b\") NIL NIL NIL)"
        )
        .as_bytes(),
    );
    out
}

/// The value without its last closing parenthesis.
pub(crate) fn unbalanced(valid: &[u8]) -> Vec<u8> {
    let mut out = valid.to_vec();
    if out.last() == Some(&b')') {
        out.pop();
    }
    out
}

/// The value, then the `BODYSTRUCTURE` item again.
pub(crate) fn repeated(valid: &[u8]) -> Vec<u8> {
    let mut out = valid.to_vec();
    out.extend_from_slice(b" BODYSTRUCTURE ");
    out.extend_from_slice(valid);
    out
}

/// The value, then `n` unknown items (`X-FAKE-i NIL`).
pub(crate) fn extra_items(valid: &[u8], n: u32) -> Vec<u8> {
    let mut out = valid.to_vec();
    for i in 0..n {
        out.extend_from_slice(format!(" X-FAKE-{i} NIL").as_bytes());
    }
    out
}

/// A text part whose parameter list is one line of 300 KiB: past the 256 KiB line cap, with no literal.
pub(crate) fn oversize_line() -> Vec<u8> {
    const PAIR: &[u8] = b"\"P\" \"v\" ";
    let mut out = b"(\"TEXT\" \"PLAIN\" (".to_vec();
    while out.len() < OVERSIZE_LINE_BYTES {
        out.extend_from_slice(PAIR);
    }
    out.extend_from_slice(b") NIL NIL \"7BIT\" 1 1 NIL NIL NIL NIL)");
    out
}

/// A part whose parameter list holds seven literals of 200 KiB: each under the literal cap, 1.4 MB together,
/// past the response cap.
pub(crate) fn oversize_response() -> Vec<u8> {
    let mut out = b"(\"APPLICATION\" \"PDF\" (".to_vec();
    for i in 0..OVERSIZE_LITERALS {
        if i > 0 {
            out.push(b' ');
        }
        out.extend_from_slice(format!("\"P{i}\" ").as_bytes());
        wire::push_literal(&mut out, &vec![b'x'; OVERSIZE_LITERAL_BYTES]);
    }
    out.extend_from_slice(b") NIL NIL \"BASE64\" 1 NIL NIL NIL NIL)");
    out
}

/// The start of a part with a literal of 50,000 bytes of which 100 follow (the connection then closes).
pub(crate) fn truncated_literal() -> Vec<u8> {
    let mut out = b"(\"APPLICATION\" \"PDF\" (\"NAME\" ".to_vec();
    out.extend_from_slice(format!("{{{TRUNCATED_ANNOUNCED}}}\r\n").as_bytes());
    out.extend(std::iter::repeat_n(b'x', TRUNCATED_SENT));
    out
}

/// A media type of 10,000 characters.
pub(crate) fn media_type_bomb() -> Vec<u8> {
    let mut out = b"(\"".to_vec();
    out.extend(std::iter::repeat_n(b'A', MEDIA_TYPE_CHARS));
    out.extend_from_slice(b"\" \"B\" NIL NIL NIL \"7BIT\" 1)");
    out
}

/// An attached `message/rfc822` whose envelope holds a 64 KiB quoted subject (over the 16 KiB the reader skips,
/// under the line cap).
pub(crate) fn envelope_bomb() -> Vec<u8> {
    let mut message = Leaf::basic("MESSAGE", "RFC822", Encoding::SevenBit, 70_000);
    message.params = vec![Param::quoted("NAME", "fwd.eml")];
    message.disposition = Some(Disposition {
        kind: "ATTACHMENT",
        params: vec![Param::quoted("FILENAME", "fwd.eml")],
    });
    message.message = Some(Box::new(Embedded {
        subject: "s".repeat(ENVELOPE_BYTES),
        body: Node::Leaf(Leaf::text("PLAIN", 10)),
        lines: 2,
    }));
    render(&Node::multi(
        "MIXED",
        vec![Node::Leaf(Leaf::text("PLAIN", 100)), Node::Leaf(message)],
    ))
}

/// A text part with control bytes where a parameter list belongs.
pub(crate) fn control_bytes() -> Vec<u8> {
    b"(\"TEXT\" \"PLAIN\" \x01\x02 NIL NIL \"7BIT\" 1 1 NIL NIL NIL NIL)".to_vec()
}

/// A text part followed by 10,000 unknown extension strings (140 KB outside literals: over the 128 KiB cap).
pub(crate) fn extension_flood() -> Vec<u8> {
    let mut out = b"(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1 NIL NIL NIL NIL".to_vec();
    for _ in 0..EXTENSION_ITEMS {
        out.extend_from_slice(b" \"extension-x\"");
    }
    out.push(b')');
    out
}

/// The text of a node in the default case.
fn render(node: &Node) -> Vec<u8> {
    let mut out = Vec::new();
    wire::render(&mut out, Case::Upper, node);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_part_bomb_and_the_depth_bomb_stay_under_the_line_cap() {
        let line_cap = 256 * 1024;
        assert!(many_parts(BOMB_LEAVES).len() < line_cap);
        assert!(many_parts(BOMB_LEAVES).len() > 1024 * MIN_LEAF.len());
        let deep = deep_nest(BOMB_DEPTH);
        assert!(deep.len() < line_cap);
        assert_eq!(deep.iter().filter(|b| **b == b'(').count(), 10_001);
        assert!(extension_flood().len() > 128 * 1024);
        assert!(extension_flood().len() < line_cap);
        assert!(envelope_bomb().len() > 64 * 1024 && envelope_bomb().len() < line_cap);
        assert!(media_type_bomb().len() < line_cap);
        assert_eq!(MIN_LEAF.len(), 30);
    }

    #[test]
    fn the_framer_poisons_pass_a_cap_and_the_parser_poisons_do_not() {
        assert!(oversize_line().len() > 256 * 1024);
        assert!(!oversize_line().contains(&b'{'), "no literal in the line");
        assert!(oversize_response().len() > 1280 * 1024);
        const { assert!(OVERSIZE_LITERAL_BYTES < 1024 * 1024) };
        for exceeds in [
            StructurePoison::OversizeLine,
            StructurePoison::OversizeResponse,
            StructurePoison::HugeLiteral { bytes: 2 << 20 },
            StructurePoison::ManyParts { n: 100_000 },
            StructurePoison::DeepNest { depth: 100_000 },
        ] {
            assert!(exceeds.exceeds_framer_caps(), "{exceeds:?}");
        }
        for within in [
            StructurePoison::Garbage,
            StructurePoison::HugeLiteral {
                bytes: NAME_LITERAL_BYTES,
            },
            StructurePoison::ManyParts { n: BOMB_LEAVES },
            StructurePoison::DeepNest { depth: BOMB_DEPTH },
            StructurePoison::HugeNumber,
            StructurePoison::Nil,
        ] {
            assert!(!within.exceeds_framer_caps(), "{within:?}");
        }
    }

    #[test]
    fn response_level_poisons_have_no_value_and_the_rest_do() {
        let valid = b"((\"A\" \"B\" NIL NIL NIL \"7BIT\" 1) \"MIXED\" NIL NIL NIL NIL)";
        for none in [
            StructurePoison::OutOfRangeUid,
            StructurePoison::DuplicateUid,
            StructurePoison::NoUid,
        ] {
            assert_eq!(value(none, valid), None, "{none:?}");
        }
        assert_eq!(value(StructurePoison::Nil, valid), Some(b"NIL".to_vec()));
        let broken = value(StructurePoison::Unbalanced, valid).expect("a value");
        assert_eq!(broken.len(), valid.len() - 1);
        let twice = value(StructurePoison::RepeatedItem, valid).expect("a value");
        assert_eq!(
            twice
                .windows(15)
                .filter(|w| *w == b" BODYSTRUCTURE ")
                .count(),
            1
        );
        let extra = value(StructurePoison::ExtraItems { n: 20 }, valid).expect("a value");
        assert!(extra.ends_with(b" X-FAKE-19 NIL"));
        // Sizes are clamped.
        let deep = value(StructurePoison::DeepNest { depth: u32::MAX }, valid).expect("a value");
        assert!(deep.len() < 2 * 1024 * 1024);
    }

    #[test]
    fn the_truncated_literal_announces_more_than_it_sends() {
        let text = truncated_literal();
        let marker = b"{50000}\r\n";
        let at = text
            .windows(marker.len())
            .position(|w| w == marker)
            .expect("the marker");
        assert_eq!(text.len() - at - marker.len(), TRUNCATED_SENT);
    }
}
