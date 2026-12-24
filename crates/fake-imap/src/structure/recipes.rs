//! The realistic recipes: what a mailbox holds (text, alternatives, attachments of every name form, inline
//! images, signatures, forwarded and attached messages) and the ground truth of each, decided by construction.
//!
//! Each builder pushes the `ExpectedPart` of every part a correct reader must count, at the moment it creates the
//! part, from the rules of spec 06 D7 and D8 written down here in the fake's own words: an attachment is a part
//! whose disposition is `attachment`, or that has a file name and (disposition `inline`, or no disposition and a
//! media type other than text); an embedded image (Content-ID inside `multipart/related`), a signature and the
//! inner parts of an attached message count for nothing; the kind comes from the media type, and from the
//! extension of the name only when the media type is `application/octet-stream`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use super::wire::{Disposition, Embedded, Encoding, Leaf, Multi, Node, Param, Value};
use super::{ExpectedKind, ExpectedPart, decoded_bytes};
use crate::mailstore::SplitMix;

/// Fraction of the attachments written with 64 and 72 character base64 lines (the rest has 76).
const SHORT_LINES: [u32; 2] = [72, 64];
/// The usual base64 line length.
const BASE64_LINE: u32 = 76;
/// The most an attachment of the many-attachments recipe weighs, in octets.
const TINY_OCTETS: u32 = 400;

/// The attachments the recipes choose among.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Spec {
    Pdf,
    Jpeg,
    Zip,
    Docx,
    /// `application/octet-stream` named `.pdf`: the extension decides.
    OctetPdf,
    /// `application/octet-stream` named `.zip`.
    OctetZip,
    /// `image/png` named `.pdf`: the media type wins.
    PngNamedPdf,
}

impl Spec {
    fn media(self) -> (&'static str, &'static str) {
        match self {
            Spec::Pdf => ("APPLICATION", "PDF"),
            Spec::Jpeg => ("IMAGE", "JPEG"),
            Spec::Zip => ("APPLICATION", "ZIP"),
            Spec::Docx => (
                "APPLICATION",
                "VND.OPENXMLFORMATS-OFFICEDOCUMENT.WORDPROCESSINGML.DOCUMENT",
            ),
            Spec::OctetPdf | Spec::OctetZip => ("APPLICATION", "OCTET-STREAM"),
            Spec::PngNamedPdf => ("IMAGE", "PNG"),
        }
    }

    fn ext(self) -> &'static str {
        match self {
            Spec::Pdf | Spec::OctetPdf | Spec::PngNamedPdf => "pdf",
            Spec::Jpeg => "jpg",
            Spec::Zip | Spec::OctetZip => "zip",
            Spec::Docx => "docx",
        }
    }

    fn stem(self) -> &'static str {
        match self {
            Spec::Pdf => "Facture_electricite_mars_2026",
            Spec::Jpeg => "IMG_20260314_142533",
            Spec::Zip => "documents_projet_2026",
            Spec::Docx => "Rapport_annuel_activite_2026",
            Spec::OctetPdf | Spec::PngNamedPdf => "Scan_document_signe",
            Spec::OctetZip => "export_donnees_2026",
        }
    }

    /// What a correct reader reports for the part.
    fn kind(self) -> ExpectedKind {
        match self {
            Spec::Pdf | Spec::OctetPdf => ExpectedKind::Pdf,
            Spec::Jpeg | Spec::PngNamedPdf => ExpectedKind::Image,
            Spec::Zip | Spec::OctetZip => ExpectedKind::Archive,
            Spec::Docx => ExpectedKind::Other,
        }
    }
}

/// How the file name of an attachment is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NameForm {
    /// `NAME` in the content type and `FILENAME` in the disposition (what Gmail writes).
    Both,
    /// Only `FILENAME` in the disposition.
    DispositionOnly,
    /// Only `NAME` in the content type, no disposition at all.
    ContentTypeOnly,
    /// `FILENAME*` = `utf-8''caf%C3%A9...`.
    Rfc2231,
    /// `FILENAME*0*` and `FILENAME*1`.
    Rfc2231Continuation,
    /// `=?UTF-8?B?...?=`.
    Rfc2047B,
    /// `=?UTF-8?Q?...?=`.
    Rfc2047Q,
    /// The name as a literal.
    Literal,
    /// A quoted name with `\"` and `\\`.
    QuotedEscapes,
    /// Raw UTF-8 letters, as a literal.
    NonAscii,
}

impl NameForm {
    /// The forms, in the order the generator draws them.
    const ALL: [NameForm; 10] = [
        NameForm::Both,
        NameForm::DispositionOnly,
        NameForm::ContentTypeOnly,
        NameForm::Rfc2231,
        NameForm::Rfc2231Continuation,
        NameForm::Rfc2047B,
        NameForm::Rfc2047Q,
        NameForm::Literal,
        NameForm::QuotedEscapes,
        NameForm::NonAscii,
    ];

    /// The file name of attachment `n`.
    fn name(self, spec: Spec, n: u32) -> String {
        let stem = match self {
            NameForm::Rfc2231 | NameForm::Rfc2231Continuation | NameForm::Rfc2047B => {
                "caf\u{e9} menu".to_owned()
            }
            NameForm::Rfc2047Q => "re\u{e7}u \u{e9}t\u{e9}".to_owned(),
            NameForm::NonAscii => "\u{65e5}\u{672c}\u{8a9e}-\u{e9}t\u{e9}".to_owned(),
            NameForm::QuotedEscapes => "rapport \"final\" \\v2".to_owned(),
            _ => spec.stem().to_owned(),
        };
        format!("{stem}-{n}.{}", spec.ext())
    }

    /// The content-type parameters and the disposition that carry `name`.
    fn params(self, name: &str) -> (Vec<Param>, Option<Disposition>) {
        let attachment = |params: Vec<Param>| {
            Some(Disposition {
                kind: "ATTACHMENT",
                params,
            })
        };
        match self {
            NameForm::Both | NameForm::QuotedEscapes => (
                vec![Param::quoted("NAME", name)],
                attachment(vec![Param::quoted("FILENAME", name)]),
            ),
            NameForm::DispositionOnly => (
                Vec::new(),
                attachment(vec![Param::quoted("FILENAME", name)]),
            ),
            NameForm::ContentTypeOnly => (vec![Param::quoted("NAME", name)], None),
            NameForm::Rfc2231 => {
                let value = format!("utf-8''{}", percent_encode(name.as_bytes()));
                (
                    vec![Param::quoted("NAME*", &value)],
                    attachment(vec![Param::quoted("FILENAME*", &value)]),
                )
            }
            NameForm::Rfc2231Continuation => {
                let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
                (
                    Vec::new(),
                    attachment(vec![
                        Param::quoted(
                            "FILENAME*0*",
                            &format!("utf-8''{}", percent_encode(stem.as_bytes())),
                        ),
                        Param::quoted("FILENAME*1", &format!(".{ext}")),
                    ]),
                )
            }
            NameForm::Rfc2047B => {
                let word = format!("=?UTF-8?B?{}?=", STANDARD.encode(name.as_bytes()));
                (
                    vec![Param::quoted("NAME", &word)],
                    attachment(vec![Param::quoted("FILENAME", &word)]),
                )
            }
            NameForm::Rfc2047Q => {
                let word = format!("=?UTF-8?Q?{}?=", q_encode(name.as_bytes()));
                (
                    vec![Param::quoted("NAME", &word)],
                    attachment(vec![Param::quoted("FILENAME", &word)]),
                )
            }
            NameForm::Literal | NameForm::NonAscii => {
                let literal = |key: &str| Param {
                    name: key.to_owned(),
                    value: Value::literal(name.as_bytes()),
                };
                (vec![literal("NAME")], attachment(vec![literal("FILENAME")]))
            }
        }
    }
}

/// RFC 2231 percent-encoding: letters, digits, `.`, `-`, `_` stay, every other byte is `%XX`.
fn percent_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 3);
    for &b in bytes {
        if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// RFC 2047 `Q` encoding: a space is `_`, letters, digits, `.` and `-` stay, every other byte is `=XX`.
fn q_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 3);
    for &b in bytes {
        if b == b' ' {
            out.push('_');
        } else if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("={b:02X}"));
        }
    }
    out
}

/// Octets of `decoded` bytes in base64 with lines of `line` characters, each ended by CRLF.
pub(super) fn base64_octets(decoded: u32, line: u32) -> u32 {
    let encoded = u64::from(decoded).div_ceil(3) * 4;
    let lines = encoded.div_ceil(u64::from(line.max(4)));
    u32::try_from(encoded + 2 * lines).unwrap_or(u32::MAX)
}

/// `value * num / den`, saturating.
fn scaled(value: u32, num: u32, den: u32) -> u32 {
    u32::try_from(u64::from(value) * u64::from(num) / u64::from(den.max(1))).unwrap_or(u32::MAX)
}

/// The state of one message while its structure is built.
pub(super) struct Ctx<'a> {
    pub(super) rng: &'a mut SplitMix,
    /// Octets the whole structure may hold (the message size less its headers and some slack).
    pub(super) budget: u32,
    /// Distinguishes the file names of different messages.
    pub(super) uid: u32,
    pub(super) parts: Vec<ExpectedPart>,
    /// Decoded bytes the attachments really hold (before the formula's error).
    pub(super) true_bytes: u64,
}

impl Ctx<'_> {
    /// A text part of `sub` with `octets`: 7bit, quoted-printable or base64, as mail comes.
    pub(super) fn text_leaf(&mut self, sub: &'static str, octets: u32) -> Leaf {
        let mut leaf = Leaf::text(sub, octets);
        leaf.encoding = match self.rng.below(100) {
            0..=39 => Encoding::SevenBit,
            40..=84 => Encoding::QuotedPrintable,
            _ => Encoding::Base64,
        };
        leaf
    }

    fn text_octets(&mut self) -> u32 {
        let wanted = u32::try_from(60 + self.rng.below(3000)).unwrap_or(60);
        wanted.min(self.budget / 20).max(10)
    }

    /// The share of the budget one of `n` attachments may use.
    fn share(&self, n: u32) -> u32 {
        scaled(self.budget, 7, 8) / n.max(1)
    }

    fn line_length(&mut self) -> u32 {
        match self.rng.below(10) {
            0 | 1 => SHORT_LINES.first().copied().unwrap_or(BASE64_LINE),
            2 => SHORT_LINES.get(1).copied().unwrap_or(BASE64_LINE),
            _ => BASE64_LINE,
        }
    }

    fn pick_spec(&mut self) -> Spec {
        match self.rng.below(7) {
            0 => Spec::Pdf,
            1 => Spec::Jpeg,
            2 => Spec::Zip,
            3 => Spec::Docx,
            4 => Spec::OctetPdf,
            5 => Spec::OctetZip,
            _ => Spec::PngNamedPdf,
        }
    }

    fn pick_form(&mut self) -> NameForm {
        let index = usize::try_from(self.rng.below(NameForm::ALL.len() as u64)).unwrap_or(0);
        NameForm::ALL.get(index).copied().unwrap_or(NameForm::Both)
    }

    fn pick_encoding(&mut self) -> Encoding {
        match self.rng.below(7) {
            0 => Encoding::Base64,
            1 => Encoding::QuotedPrintable,
            2 => Encoding::SevenBit,
            3 => Encoding::EightBit,
            4 => Encoding::Binary,
            5 => Encoding::Uuencode,
            _ => Encoding::Unknown,
        }
    }

    /// An attachment part that must be counted, and its ground truth.
    pub(super) fn attachment(
        &mut self,
        spec: Spec,
        form: NameForm,
        share: u32,
        encoding: Encoding,
    ) -> Node {
        let wanted = scaled(share, 7, 10).max(1);
        let octets = match encoding {
            Encoding::Base64 => {
                let line = self.line_length();
                base64_octets(wanted, line)
            }
            Encoding::Uuencode => scaled(wanted, 62, 45).saturating_add(1),
            _ => wanted,
        };
        self.parts.push(ExpectedPart {
            kind: spec.kind(),
            decoded_bytes: decoded_bytes(octets, encoding),
        });
        self.true_bytes += u64::from(wanted);
        let name = form.name(spec, self.uid % 1000);
        let (params, disposition) = form.params(&name);
        let (media, sub) = spec.media();
        let mut leaf = Leaf::basic(media, sub, encoding, octets);
        leaf.params = params;
        leaf.disposition = disposition;
        if self.rng.below(2) == 0 {
            // Gmail gives most of the attachments it composed a Content-ID.
            leaf.id = Some(format!("<f_{:08x}>", self.rng.below(u64::from(u32::MAX))));
        }
        Node::Leaf(leaf)
    }

    /// A usual attachment: base64, `NAME` and `FILENAME`.
    fn usual(&mut self, share: u32) -> Node {
        let spec = self.pick_spec();
        self.attachment(spec, NameForm::Both, share, Encoding::Base64)
    }

    /// `text/plain` alone or `multipart/alternative` of plain and html.
    pub(super) fn body(&mut self) -> Node {
        if self.rng.below(100) < 35 {
            let octets = self.text_octets();
            Node::Leaf(self.text_leaf("PLAIN", octets))
        } else {
            self.alternative()
        }
    }

    pub(super) fn alternative(&mut self) -> Node {
        let plain = self.text_octets();
        let html = plain.saturating_mul(2);
        let (first, second) = (self.text_leaf("PLAIN", plain), self.text_leaf("HTML", html));
        Node::multi("ALTERNATIVE", vec![Node::Leaf(first), Node::Leaf(second)])
    }

    /// `multipart/mixed` of a body and one to three usual attachments.
    pub(super) fn mixed(&mut self) -> Node {
        let count = 1 + u32::try_from(self.rng.below(3)).unwrap_or(0);
        let share = self.share(count);
        let mut parts = vec![self.body()];
        for _ in 0..count {
            parts.push(self.usual(share));
        }
        Node::multi("MIXED", parts)
    }

    /// An attachment named in one of the ten forms, always `application/octet-stream`, so that the extension
    /// decides the kind.
    pub(super) fn names(&mut self) -> Node {
        let spec = if self.rng.below(2) == 0 {
            Spec::OctetPdf
        } else {
            Spec::OctetZip
        };
        let form = self.pick_form();
        let share = self.share(1);
        let attachment = self.attachment(spec, form, share, Encoding::Base64);
        Node::multi("MIXED", vec![self.body(), attachment])
    }

    /// A zip attachment in every transfer encoding the reader must know.
    pub(super) fn encoding_zoo(&mut self) -> Node {
        let encoding = self.pick_encoding();
        let share = self.share(1);
        let attachment = self.attachment(Spec::Zip, NameForm::Both, share, encoding);
        Node::multi("MIXED", vec![self.body(), attachment])
    }

    /// A photo album: a body and four to twelve JPEG attachments.
    pub(super) fn album(&mut self) -> Node {
        let count = 4 + u32::try_from(self.rng.below(9)).unwrap_or(0);
        let share = self.share(count);
        let mut parts = vec![self.body()];
        for _ in 0..count {
            parts.push(self.attachment(Spec::Jpeg, NameForm::Both, share, Encoding::Base64));
        }
        Node::multi("MIXED", parts)
    }

    /// Between 255 and 300 tiny attachments: every count of a reader saturates.
    pub(super) fn many_attachments(&mut self) -> Node {
        let count = 255 + u32::try_from(self.rng.below(46)).unwrap_or(0);
        let share = (self.share(count)).min(TINY_OCTETS);
        let mut parts = vec![Node::Leaf(Leaf::text("PLAIN", 40))];
        for _ in 0..count {
            parts.push(self.attachment(Spec::Zip, NameForm::Both, share, Encoding::Base64));
        }
        Node::multi("MIXED", parts)
    }

    /// An inline image of `multipart/related`: a Content-ID, disposition `inline`. Output: the part and the
    /// decoded bytes it holds.
    fn inline_image(&mut self, n: u32) -> (Leaf, u32) {
        let decoded = scaled(self.share(4), 1, 2).max(1);
        let octets = base64_octets(decoded, BASE64_LINE);
        let (sub, ext) = match self.rng.below(3) {
            0 => ("PNG", "png"),
            1 => ("JPEG", "jpg"),
            _ => ("GIF", "gif"),
        };
        let name = format!("image{n}.{ext}");
        let mut leaf = Leaf::basic("IMAGE", sub, Encoding::Base64, octets);
        leaf.params = vec![Param::quoted("NAME", &name)];
        leaf.id = Some(format!("<img{n}.{}@example.com>", self.uid));
        leaf.disposition = Some(Disposition {
            kind: "INLINE",
            params: vec![Param::quoted("FILENAME", &name)],
        });
        (leaf, decoded)
    }

    /// `multipart/related` of a body and inline images (expected: nothing); sometimes inside a `multipart/mixed`
    /// with a real attachment (expected: that one); sometimes an inline image with a Content-ID *outside* a
    /// related part (expected: it counts, it has a file name).
    pub(super) fn related(&mut self) -> Node {
        let images = 1 + u32::try_from(self.rng.below(8)).unwrap_or(0);
        match self.rng.below(100) {
            0..=59 => self.related_node(images),
            60..=84 => {
                let share = self.share(2);
                let related = self.related_node(images);
                let attachment = self.usual(share);
                Node::multi("MIXED", vec![related, attachment])
            }
            _ => {
                let (image, decoded) = self.inline_image(1);
                self.parts.push(ExpectedPart {
                    kind: ExpectedKind::Image,
                    decoded_bytes: decoded_bytes(image.octets, Encoding::Base64),
                });
                self.true_bytes += u64::from(decoded);
                let alternative = self.alternative();
                Node::multi("MIXED", vec![alternative, Node::Leaf(image)])
            }
        }
    }

    fn related_node(&mut self, images: u32) -> Node {
        let mut parts = vec![self.alternative()];
        for n in 1..=images {
            parts.push(Node::Leaf(self.inline_image(n).0));
        }
        Node::multi("RELATED", parts)
    }

    /// `multipart/signed` of a body and a signature part (expected: nothing), or, when `with_attachment`, now
    /// and then of a mixed message with a real attachment (expected: that one).
    pub(super) fn signed(&mut self, with_attachment: bool) -> Node {
        let (sub, name) = if self.rng.below(2) == 0 {
            ("PKCS7-SIGNATURE", "smime.p7s")
        } else {
            ("PGP-SIGNATURE", "signature.asc")
        };
        let mut signature = Leaf::basic("APPLICATION", sub, Encoding::Base64, 1_500);
        signature.params = vec![Param::quoted("NAME", name)];
        signature.disposition = Some(Disposition {
            kind: "ATTACHMENT",
            params: vec![Param::quoted("FILENAME", name)],
        });
        let signed = if self.rng.below(100) < 30 && with_attachment {
            self.mixed()
        } else {
            let octets = self.text_octets();
            Node::Leaf(self.text_leaf("PLAIN", octets))
        };
        Node::Multi(Multi {
            parts: vec![signed, Node::Leaf(signature)],
            sub: "SIGNED",
            params: vec![
                Param::quoted("PROTOCOL", "application/pkcs7-signature"),
                Param::quoted("MICALG", "sha-256"),
                Param::quoted("BOUNDARY", "----=_Part_2"),
            ],
        })
    }

    /// A forwarded message shown inline (no file name, no disposition) that holds a PDF: the inner attachment
    /// counts (expected: one PDF); or an attached message (`.eml`, disposition `attachment`) that holds a PDF
    /// and a zip: only the wrapper counts, once, as `Other` (expected: one `Other` of the wrapper's octets).
    pub(super) fn message(&mut self, attached: bool) -> Node {
        let message_octets = self.share(1);
        let mut inner_ctx = Ctx {
            rng: &mut *self.rng,
            budget: scaled(message_octets, 4, 5),
            uid: self.uid,
            parts: Vec::new(),
            true_bytes: 0,
        };
        let inner_share = inner_ctx.share(if attached { 2 } else { 1 });
        let mut inner_parts = vec![Node::Leaf(Leaf::text("PLAIN", 50))];
        if attached {
            inner_parts.push(inner_ctx.attachment(
                Spec::Pdf,
                NameForm::Both,
                inner_share,
                Encoding::Base64,
            ));
            inner_parts.push(inner_ctx.attachment(
                Spec::Zip,
                NameForm::Both,
                inner_share,
                Encoding::Base64,
            ));
        } else {
            inner_parts.push(inner_ctx.attachment(
                Spec::Pdf,
                NameForm::Both,
                inner_share,
                Encoding::Base64,
            ));
        }
        let inner_found = std::mem::take(&mut inner_ctx.parts);
        let inner_true = inner_ctx.true_bytes;
        let mut leaf = Leaf::basic("MESSAGE", "RFC822", Encoding::SevenBit, message_octets);
        leaf.message = Some(Box::new(Embedded {
            subject: "Fwd: example".to_owned(),
            body: Node::multi("MIXED", inner_parts),
            lines: message_octets / 60 + 1,
        }));
        if attached {
            leaf.params = vec![Param::quoted("NAME", "fwd.eml")];
            leaf.disposition = Some(Disposition {
                kind: "ATTACHMENT",
                params: vec![Param::quoted("FILENAME", "fwd.eml")],
            });
            self.parts.push(ExpectedPart {
                kind: ExpectedKind::Other,
                decoded_bytes: decoded_bytes(message_octets, Encoding::SevenBit),
            });
            self.true_bytes += u64::from(message_octets);
        } else {
            self.parts.extend(inner_found);
            self.true_bytes += inner_true;
        }
        Node::multi("MIXED", vec![self.body(), Node::Leaf(leaf)])
    }

    /// A single part with nothing optional: a PDF with no name and no disposition (expected: nothing, a
    /// non-text part needs a file name or the `attachment` disposition), or a bare text part.
    pub(super) fn nil_everywhere(&mut self) -> Node {
        if self.rng.below(2) == 0 {
            let octets = self.share(1).min(50_000);
            Node::Leaf(Leaf::basic("APPLICATION", "PDF", Encoding::Base64, octets))
        } else {
            let mut leaf = Leaf::text("PLAIN", 200);
            leaf.params = Vec::new();
            Node::Leaf(leaf)
        }
    }
}
