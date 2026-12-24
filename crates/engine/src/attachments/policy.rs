//! The attachment policy (spec 06 D6, D7, D9 and section 8.4): which leaf parts of a message structure count as
//! attachments, how many decoded bytes they are worth, and the summary of one message.
//!
//! Pure: no I/O, no clock, no allocation. The parser (`whosmailing-imap`, `fetch/structure.rs`) is syntax only and
//! reports every leaf with its facts; the rule lives here because it changes more often than the grammar
//! (`--rescan` applies a changed rule). A media type and an extension are read and dropped: nothing from the peer
//! is kept (invariant I28).

use whosmailing_imap::{Disposition, LeafPart, NO_OWNER, TransferEncoding};
use whosmailing_model::{AttachKind, AttachSummary};

/// Media types that are never attachments, whatever their disposition: signatures and delivery reports (D7).
const EXCLUDED_MEDIA: [&str; 7] = [
    "application/pgp-signature",
    "application/pkcs7-signature",
    "application/x-pkcs7-signature",
    "message/delivery-status",
    "message/disposition-notification",
    "message/feedback-report",
    "text/rfc822-headers",
];
/// Text types that need an explicit `attachment` disposition, or a file name with `inline`, to count (rule 5).
const BODY_TEXT_MEDIA: [&str; 2] = ["text/plain", "text/html"];
/// How many enclosing `message/rfc822` wrappers the owner chain is followed through. The parser nests at most
/// `MAX_STRUCTURE_DEPTH` (16) levels, so a longer chain can only be a cycle or a forged slice.
const MAX_OWNER_STEPS: usize = 16;

/// Base64 decoded size: 57 bytes per 78 characters (76 characters plus CRLF), spec D9.
const BASE64_NUMERATOR: u64 = 57;
/// See [`BASE64_NUMERATOR`].
const BASE64_DENOMINATOR: u64 = 78;
/// Uuencode decoded size: 45 bytes per 62 characters (a length byte, 60 characters, a newline), spec D9.
const UUENCODE_NUMERATOR: u64 = 45;
/// See [`UUENCODE_NUMERATOR`].
const UUENCODE_DENOMINATOR: u64 = 62;

/// `true` when `media` is one of `table` (ASCII case ignored).
fn is_one_of(table: &[&str], media: &str) -> bool {
    table.iter().any(|m| m.eq_ignore_ascii_case(media))
}

/// Rules 1 and 3 to 6 of the attachment test on one leaf, without looking at its enclosing messages.
fn counts_on_its_own(leaf: &LeafPart) -> bool {
    let media = leaf.media.as_str();
    // 1. Signatures and reports never count.
    if is_one_of(&EXCLUDED_MEDIA, media) {
        return false;
    }
    // 3. An explicit attachment.
    if leaf.disposition == Disposition::Attachment {
        return true;
    }
    // 4. An embedded resource (a logo or a tracking pixel referenced by Content-ID).
    if leaf.has_content_id && leaf.in_related {
        return false;
    }
    // 5. A named part: inline with a name, or with no disposition and not the message text itself.
    if leaf.has_filename {
        return match leaf.disposition {
            Disposition::Inline => true,
            Disposition::None => !is_one_of(&BODY_TEXT_MEDIA, media),
            Disposition::Attachment | Disposition::Other => false,
        };
    }
    // 6. Anything else is body, decoration or noise.
    false
}

/// Does leaf `i` of `parts` count as an attachment (spec 06 section 8.4)?
///
/// Inputs: the leaves of one message in document order and the index of the leaf to judge. Output: `true` when
/// it counts; `false` for an index out of range. The rules, in order: (1) a signature or report media type never
/// counts; (2) a part inside a `message/rfc822` that itself counts is not counted again (its bytes are inside
/// the outer part); (3) `Content-Disposition: attachment` counts; (4) a Content-ID part inside
/// `multipart/related` is an embedded resource, not an attachment; (5) a part with a file name counts when its
/// disposition is `inline`, or when it has none and is not `text/plain` or `text/html`; (6) otherwise no.
/// An attached `message/rfc822` counts once (as `Other`); an inline forward without a file name does not, and its
/// own attachments are then visited. Never fails, never panics: a forged `owner` chain (a cycle, a forward
/// reference) is followed for at most 16 steps.
pub(crate) fn is_attachment(parts: &[LeafPart], i: usize) -> bool {
    let Some(leaf) = parts.get(i) else {
        return false;
    };
    if !counts_on_its_own(leaf) {
        return false;
    }
    // 2. Not inside an attached message. Judging each ancestor on its own rules is the same as the recursive
    // definition: an ancestor that is itself inside an attached message has that outer message as an ancestor.
    let mut owner = leaf.owner;
    for _ in 0..MAX_OWNER_STEPS {
        if owner == NO_OWNER {
            break;
        }
        let Some(wrapper) = parts.get(usize::from(owner)) else {
            break;
        };
        if counts_on_its_own(wrapper) {
            return false;
        }
        owner = wrapper.owner;
    }
    true
}

/// The decoded size estimated from the encoded octets of a part (spec 06 D9).
///
/// Inputs: `body-fld-octets` and the transfer encoding. Output: base64 `octets x 57 / 78`, uuencode
/// `octets x 45 / 62`, every other encoding (7bit, 8bit, binary, quoted-printable, unknown) `octets`. Integer
/// arithmetic in `u64`, rounding down; never above `octets`, so it cannot overflow.
pub(crate) fn decoded_bytes(octets: u32, enc: TransferEncoding) -> u32 {
    let scaled = |numerator: u64, denominator: u64| {
        let n = u64::from(octets) * numerator / denominator;
        u32::try_from(n).unwrap_or(octets)
    };
    match enc {
        TransferEncoding::Base64 => scaled(BASE64_NUMERATOR, BASE64_DENOMINATOR),
        TransferEncoding::Uuencode => scaled(UUENCODE_NUMERATOR, UUENCODE_DENOMINATOR),
        TransferEncoding::SevenBit
        | TransferEncoding::EightBit
        | TransferEncoding::Binary
        | TransferEncoding::QuotedPrintable
        | TransferEncoding::Unknown => octets,
    }
}

/// Scales the attachment bytes of a row down so that they never exceed the row's own size (invariant I30).
///
/// Inputs: the summary and the message's `RFC822.SIZE`. Output: the summary unchanged when its total is within
/// `row_size`; otherwise every kind's bytes multiplied by `row_size / total` (`u64` arithmetic, rounding down, so
/// the new total is at most `row_size`). Counts never change. A hostile octet count cannot make a 3 KB message
/// hold 4 GB of PDFs.
pub(crate) fn clamp_to_size(mut s: AttachSummary, row_size: u32) -> AttachSummary {
    let total = s.total_bytes();
    let limit = u64::from(row_size);
    if total <= limit {
        return s;
    }
    for bytes in &mut s.bytes {
        // `bytes <= total` and `limit < total`, so the quotient is below `bytes`: it fits `u32`.
        let scaled = u128::from(*bytes) * u128::from(limit) / u128::from(total);
        *bytes = u32::try_from(scaled).unwrap_or(0);
    }
    s
}

/// The attachment summary of one message: the kind, count and estimated decoded bytes of every counted leaf,
/// clamped to the row's size.
///
/// Inputs: the leaves of the message and its `RFC822.SIZE`. Output: the summary; empty when nothing counts
/// (`AttachSummary::is_empty`). Counts saturate at 255 per kind and sizes at `u32::MAX`, as in the model.
pub(crate) fn summarize(parts: &[LeafPart], row_size: u32) -> AttachSummary {
    let mut summary = AttachSummary::default();
    for (i, leaf) in parts.iter().enumerate() {
        if is_attachment(parts, i) {
            let kind = AttachKind::classify_part(leaf.media.as_str(), leaf.ext.as_str());
            summary.add(kind, decoded_bytes(leaf.octets, leaf.encoding));
        }
    }
    clamp_to_size(summary, row_size)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use whosmailing_imap::InlineStr;

    use super::*;

    /// A leaf builder: `media` and the facts the policy reads; everything else neutral.
    fn leaf(media: &str) -> LeafPart {
        LeafPart {
            media: InlineStr::from_ascii(media).expect("test media fits"),
            disposition: Disposition::None,
            ext: InlineStr::new(),
            has_filename: false,
            has_content_id: false,
            in_related: false,
            encoding: TransferEncoding::SevenBit,
            octets: 0,
            owner: NO_OWNER,
        }
    }

    fn with(mut l: LeafPart, f: impl FnOnce(&mut LeafPart)) -> LeafPart {
        f(&mut l);
        l
    }

    fn named(media: &str, disposition: Disposition, ext: &str) -> LeafPart {
        with(leaf(media), |l| {
            l.disposition = disposition;
            l.has_filename = true;
            l.ext = InlineStr::from_ascii(ext).expect("test ext fits");
        })
    }

    fn counts(l: LeafPart) -> bool {
        is_attachment(&[l], 0)
    }

    // ---- the named cases of D7 (rule order of section 8.4) ----

    #[test]
    fn explicit_attachment_counts() {
        let l = with(leaf("application/pdf"), |l| {
            l.disposition = Disposition::Attachment
        });
        assert!(counts(l), "attachment without a file name");
        assert!(counts(named(
            "application/pdf",
            Disposition::Attachment,
            "pdf"
        )));
        assert!(counts(with(leaf("text/plain"), |l| {
            l.disposition = Disposition::Attachment
        })));
        assert!(counts(with(leaf("image/png"), |l| {
            l.disposition = Disposition::Attachment;
            l.has_content_id = true;
            l.in_related = false;
        })));
    }

    #[test]
    fn excluded_media_never_counts_even_as_attachment() {
        for media in EXCLUDED_MEDIA {
            for disposition in [
                Disposition::Attachment,
                Disposition::Inline,
                Disposition::None,
            ] {
                assert!(
                    !counts(named(media, disposition, "sig")),
                    "{media} {disposition:?}"
                );
                assert!(
                    !counts(with(leaf(media), |l| l.disposition = disposition)),
                    "{media} {disposition:?}"
                );
            }
        }
        // Case does not matter for the list.
        assert!(!counts(with(leaf("application/pgp-signature"), |l| {
            l.disposition = Disposition::Attachment
        })));
    }

    #[test]
    fn embedded_resource_in_related_is_not_an_attachment() {
        let logo = with(named("image/png", Disposition::Inline, "png"), |l| {
            l.has_content_id = true;
            l.in_related = true;
        });
        assert!(
            !counts(logo),
            "named inline image with a Content-ID in related"
        );
        let pixel = with(leaf("image/gif"), |l| {
            l.has_content_id = true;
            l.in_related = true;
        });
        assert!(!counts(pixel));
        let no_disposition = with(named("image/jpeg", Disposition::None, "jpg"), |l| {
            l.has_content_id = true;
            l.in_related = true;
        });
        assert!(!counts(no_disposition));
    }

    #[test]
    fn content_id_outside_related_keeps_the_rules() {
        // A Content-ID alone (not in related) does not turn a named part off.
        let l = with(named("image/png", Disposition::Inline, "png"), |l| {
            l.has_content_id = true
        });
        assert!(counts(l));
        // In related without a Content-ID: a named part still counts.
        let l = with(named("application/pdf", Disposition::None, "pdf"), |l| {
            l.in_related = true
        });
        assert!(counts(l));
    }

    #[test]
    fn explicit_attachment_in_related_with_content_id_still_counts() {
        let l = with(
            named("application/pdf", Disposition::Attachment, "pdf"),
            |l| {
                l.has_content_id = true;
                l.in_related = true;
            },
        );
        assert!(counts(l), "rule 3 comes before rule 4");
    }

    #[test]
    fn named_inline_part_counts() {
        assert!(counts(named("image/png", Disposition::Inline, "png")));
        assert!(counts(named("text/plain", Disposition::Inline, "txt")));
        assert!(counts(named("text/html", Disposition::Inline, "html")));
    }

    #[test]
    fn unnamed_inline_part_does_not_count() {
        assert!(!counts(
            with(leaf("image/png"), |l| l.disposition = Disposition::Inline)
        ));
        assert!(!counts(with(leaf("application/pdf"), |l| l.disposition =
            Disposition::Inline)));
    }

    #[test]
    fn no_disposition_named_part_counts_unless_it_is_the_body() {
        assert!(counts(named("application/pdf", Disposition::None, "pdf")));
        assert!(counts(named(
            "application/octet-stream",
            Disposition::None,
            "bin"
        )));
        assert!(counts(named("text/calendar", Disposition::None, "ics")));
        assert!(counts(named("text/csv", Disposition::None, "csv")));
        assert!(counts(named("message/rfc822", Disposition::None, "eml")));
        assert!(!counts(named("text/plain", Disposition::None, "txt")));
        assert!(!counts(named("text/html", Disposition::None, "html")));
        assert!(!counts(named("TEXT/HTML", Disposition::None, "html")));
    }

    #[test]
    fn unnamed_part_without_disposition_does_not_count() {
        assert!(!counts(leaf("text/plain")));
        assert!(!counts(leaf("text/html")));
        assert!(!counts(leaf("application/pdf")));
        assert!(!counts(leaf("image/png")));
        assert!(!counts(leaf("message/rfc822")));
        assert!(!counts(leaf("application/octet-stream")));
    }

    #[test]
    fn another_disposition_with_a_name_does_not_count() {
        assert!(!counts(named("application/pdf", Disposition::Other, "pdf")));
        assert!(!counts(with(leaf("application/pdf"), |l| l.disposition =
            Disposition::Other)));
    }

    #[test]
    fn out_of_range_index_is_false() {
        let parts = [leaf("text/plain")];
        assert!(!is_attachment(&parts, 1));
        assert!(!is_attachment(&parts, usize::MAX));
        assert!(!is_attachment(&[], 0));
    }

    // ---- message/rfc822 ----

    /// `[0]` the wrapper, `[1..]` its inner leaves (owner 0).
    fn inside(wrapper: LeafPart, mut inner: Vec<LeafPart>) -> Vec<LeafPart> {
        for l in &mut inner {
            l.owner = 0;
        }
        let mut v = vec![wrapper];
        v.extend(inner);
        v
    }

    #[test]
    fn an_attached_message_counts_once_and_hides_its_parts() {
        let attached = named("message/rfc822", Disposition::Attachment, "eml");
        let parts = inside(
            attached,
            vec![
                leaf("text/plain"),
                named("application/pdf", Disposition::Attachment, "pdf"),
                named("image/png", Disposition::Inline, "png"),
            ],
        );
        assert!(is_attachment(&parts, 0));
        assert!(!is_attachment(&parts, 1));
        assert!(
            !is_attachment(&parts, 2),
            "inner PDF is inside the outer octets"
        );
        assert!(!is_attachment(&parts, 3));
    }

    #[test]
    fn an_attached_message_with_only_a_name_counts_too() {
        let parts = inside(
            named("message/rfc822", Disposition::None, "eml"),
            vec![named("application/pdf", Disposition::Attachment, "pdf")],
        );
        assert!(is_attachment(&parts, 0));
        assert!(!is_attachment(&parts, 1));
    }

    #[test]
    fn an_inline_forward_without_a_name_is_entered() {
        let parts = inside(
            with(leaf("message/rfc822"), |l| {
                l.disposition = Disposition::Inline
            }),
            vec![
                leaf("text/plain"),
                named("application/pdf", Disposition::Attachment, "pdf"),
            ],
        );
        assert!(
            !is_attachment(&parts, 0),
            "the wrapper is not an attachment"
        );
        assert!(!is_attachment(&parts, 1));
        assert!(is_attachment(&parts, 2), "its attachment counts");
    }

    #[test]
    fn nesting_two_levels_deep_is_judged_through_the_whole_chain() {
        // 0: attached message; 1: forward inside it (no name); 2: PDF inside the forward.
        let mut v = vec![
            named("message/rfc822", Disposition::Attachment, "eml"),
            with(leaf("message/rfc822"), |l| {
                l.disposition = Disposition::Inline;
                l.owner = 0;
            }),
            with(
                named("application/pdf", Disposition::Attachment, "pdf"),
                |l| l.owner = 1,
            ),
        ];
        assert!(is_attachment(&v, 0));
        assert!(!is_attachment(&v, 1));
        assert!(!is_attachment(&v, 2), "an ancestor two levels up counts");
        // The outer wrapper is a plain forward: the inner attached message counts, its parts do not.
        v[0] = with(leaf("message/rfc822"), |l| {
            l.disposition = Disposition::Inline
        });
        v[1] = with(
            named("message/rfc822", Disposition::Attachment, "eml"),
            |l| l.owner = 0,
        );
        assert!(!is_attachment(&v, 0));
        assert!(is_attachment(&v, 1));
        assert!(!is_attachment(&v, 2));
    }

    #[test]
    fn a_forged_owner_chain_cannot_hang_or_panic() {
        // Self reference, a cycle, a forward reference, an index out of range.
        let counted =
            |owner| named("application/pdf", Disposition::Attachment, "pdf").tap_owner(owner);
        let parts = [counted(0)];
        let _ = is_attachment(&parts, 0);
        let parts = [
            leaf("message/rfc822").tap_owner(1),
            leaf("message/rfc822").tap_owner(0),
            counted(0),
        ];
        for i in 0..parts.len() {
            let _ = is_attachment(&parts, i);
        }
        let parts = [counted(9)];
        assert!(is_attachment(&parts, 0), "an unknown owner is ignored");
        let parts = [counted(1), leaf("text/plain")];
        assert!(
            is_attachment(&parts, 0),
            "a forward reference to a non-attachment is harmless"
        );
    }

    trait TapOwner {
        fn tap_owner(self, owner: u16) -> Self;
    }
    impl TapOwner for LeafPart {
        fn tap_owner(mut self, owner: u16) -> Self {
            self.owner = owner;
            self
        }
    }

    // ---- decoded_bytes ----

    #[test]
    fn decoded_bytes_follow_the_encoding() {
        assert_eq!(decoded_bytes(7_800, TransferEncoding::Base64), 5_700);
        assert_eq!(decoded_bytes(78, TransferEncoding::Base64), 57);
        assert_eq!(
            decoded_bytes(77, TransferEncoding::Base64),
            56,
            "rounds down"
        );
        assert_eq!(decoded_bytes(0, TransferEncoding::Base64), 0);
        assert_eq!(decoded_bytes(6_200, TransferEncoding::Uuencode), 4_500);
        for enc in [
            TransferEncoding::SevenBit,
            TransferEncoding::EightBit,
            TransferEncoding::Binary,
            TransferEncoding::QuotedPrintable,
            TransferEncoding::Unknown,
        ] {
            assert_eq!(decoded_bytes(12_345, enc), 12_345, "{enc:?}");
        }
    }

    #[test]
    fn decoded_bytes_of_base64_is_within_a_percent_of_a_real_file() {
        // A 1 MiB file in base64 with 76-character lines: 4/3 expansion plus a CRLF per line.
        let raw: u64 = 1_048_576;
        let chars = raw.div_ceil(3) * 4;
        let encoded = chars + chars.div_ceil(76) * 2;
        let estimate = u64::from(decoded_bytes(
            u32::try_from(encoded).unwrap(),
            TransferEncoding::Base64,
        ));
        assert!(estimate.abs_diff(raw) < raw / 100, "{estimate} vs {raw}");
    }

    #[test]
    fn decoded_bytes_never_overflows() {
        assert!(decoded_bytes(u32::MAX, TransferEncoding::Uuencode) < u32::MAX);
        assert_eq!(decoded_bytes(u32::MAX, TransferEncoding::Binary), u32::MAX);
        assert!(decoded_bytes(u32::MAX, TransferEncoding::Base64) < u32::MAX);
    }

    // ---- clamp_to_size ----

    fn summary(parts: &[(AttachKind, u32)]) -> AttachSummary {
        let mut s = AttachSummary::default();
        for &(k, b) in parts {
            s.add(k, b);
        }
        s
    }

    #[test]
    fn clamp_keeps_a_summary_that_fits() {
        let s = summary(&[(AttachKind::Pdf, 600), (AttachKind::Image, 400)]);
        assert_eq!(clamp_to_size(s, 1_000), s, "exactly at the limit");
        assert_eq!(clamp_to_size(s, 5_000), s);
        let empty = AttachSummary::default();
        assert_eq!(clamp_to_size(empty, 0), empty);
    }

    #[test]
    fn clamp_scales_proportionally_and_keeps_counts() {
        let s = summary(&[
            (AttachKind::Pdf, 3_000),
            (AttachKind::Image, 1_000),
            (AttachKind::Image, 1_000),
        ]);
        let c = clamp_to_size(s, 2_500);
        assert_eq!(c.count, s.count);
        assert_eq!(c.bytes[AttachKind::Pdf.index()], 1_500);
        assert_eq!(c.bytes[AttachKind::Image.index()], 1_000);
        assert!(c.total_bytes() <= 2_500);
    }

    #[test]
    fn clamp_to_a_zero_size_empties_the_bytes_only() {
        let s = summary(&[(AttachKind::Archive, 9)]);
        let c = clamp_to_size(s, 0);
        assert_eq!(c.count, s.count);
        assert_eq!(c.total_bytes(), 0);
    }

    #[test]
    fn a_hostile_octet_count_is_clamped_to_the_message() {
        let mut l = named("application/pdf", Disposition::Attachment, "pdf");
        l.encoding = TransferEncoding::Binary;
        l.octets = u32::MAX;
        let s = summarize(&[l], 3_000);
        assert_eq!(s.count[AttachKind::Pdf.index()], 1);
        assert_eq!(s.total_bytes(), 3_000, "a lone part takes the whole size");
    }

    proptest! {
        #[test]
        fn clamp_never_exceeds_the_size(
            bytes in proptest::array::uniform4(any::<u32>()),
            counts in proptest::array::uniform4(any::<u8>()),
            size in any::<u32>(),
        ) {
            let s = AttachSummary { count: counts, bytes };
            let c = clamp_to_size(s, size);
            if s.total_bytes() > u64::from(size) {
                prop_assert!(c.total_bytes() <= u64::from(size));
            }
            prop_assert_eq!(c.count, s.count);
            for (new, old) in c.bytes.iter().zip(s.bytes.iter()) {
                prop_assert!(new <= old);
            }
            if s.total_bytes() <= u64::from(size) {
                prop_assert_eq!(c, s);
            }
        }

        #[test]
        fn clamp_is_idempotent(
            bytes in proptest::array::uniform4(any::<u32>()),
            size in any::<u32>(),
        ) {
            let s = AttachSummary { count: [1; 4], bytes };
            let once = clamp_to_size(s, size);
            prop_assert_eq!(clamp_to_size(once, size), once);
        }

        #[test]
        fn decoded_never_above_octets(octets in any::<u32>(), pick in 0u8..7) {
            let enc = [
                TransferEncoding::SevenBit, TransferEncoding::EightBit, TransferEncoding::Binary,
                TransferEncoding::Base64, TransferEncoding::QuotedPrintable, TransferEncoding::Uuencode,
                TransferEncoding::Unknown,
            ][usize::from(pick)];
            prop_assert!(decoded_bytes(octets, enc) <= octets);
        }

        /// Whatever the parts (a forged owner chain included), `summarize` is total and clamped.
        #[test]
        fn summarize_is_total_and_clamped(
            specs in proptest::collection::vec(
                (0u8..6, 0u8..4, any::<bool>(), any::<bool>(), any::<bool>(), 0u8..7, any::<u32>(), any::<u16>()),
                0..40,
            ),
            size in any::<u32>(),
        ) {
            let medias = ["text/plain", "application/pdf", "image/png", "message/rfc822", "application/zip", "message/delivery-status"];
            let encs = [
                TransferEncoding::SevenBit, TransferEncoding::EightBit, TransferEncoding::Binary,
                TransferEncoding::Base64, TransferEncoding::QuotedPrintable, TransferEncoding::Uuencode,
                TransferEncoding::Unknown,
            ];
            let parts: Vec<LeafPart> = specs
                .iter()
                .map(|&(m, d, filename, cid, related, e, octets, owner)| {
                    let mut l = leaf(medias[usize::from(m)]);
                    l.disposition = [Disposition::None, Disposition::Inline, Disposition::Attachment, Disposition::Other][usize::from(d)];
                    l.has_filename = filename;
                    l.has_content_id = cid;
                    l.in_related = related;
                    l.encoding = encs[usize::from(e)];
                    l.octets = octets;
                    l.owner = owner % 48;
                    l
                })
                .collect();
            let s = summarize(&parts, size);
            prop_assert!(s.total_bytes() <= u64::from(size));
            let counted = (0..parts.len()).filter(|&i| is_attachment(&parts, i)).count();
            prop_assert!(s.total_count() as usize <= counted);
            prop_assert_eq!(s.is_empty(), counted == 0);
        }
    }

    // ---- summarize ----

    #[test]
    fn a_plain_text_message_has_no_attachment() {
        let parts = [leaf("text/plain")];
        assert!(summarize(&parts, 1_000).is_empty());
        assert!(summarize(&[], 1_000).is_empty());
    }

    #[test]
    fn summarize_adds_kind_count_and_decoded_bytes() {
        let mut pdf = named("application/pdf", Disposition::Attachment, "pdf");
        pdf.encoding = TransferEncoding::Base64;
        pdf.octets = 7_800;
        let mut img = named("image/jpeg", Disposition::Inline, "jpg");
        img.encoding = TransferEncoding::Base64;
        img.octets = 780;
        let mut zip = named("application/octet-stream", Disposition::Attachment, "zip");
        zip.octets = 1_000;
        let mut doc = named("application/vnd.ms-word", Disposition::Attachment, "doc");
        doc.octets = 50;
        let body = with(leaf("text/plain"), |l| l.octets = 100);
        let logo = with(named("image/png", Disposition::Inline, "png"), |l| {
            l.has_content_id = true;
            l.in_related = true;
            l.octets = 9_999;
        });
        let s = summarize(&[body, pdf, img, logo, zip, doc], 1_000_000);
        assert_eq!(s.count, [1, 1, 1, 1]);
        assert_eq!(s.bytes, [5_700, 570, 1_000, 50]);
    }

    #[test]
    fn the_generic_media_type_is_decided_by_the_extension() {
        let mut l = named("application/octet-stream", Disposition::Attachment, "PDF");
        l.ext = InlineStr::from_ascii("pdf").unwrap();
        l.octets = 10;
        let s = summarize(&[l], 100);
        assert_eq!(s.count[AttachKind::Pdf.index()], 1);
        let mut png_named_pdf = named("image/png", Disposition::Attachment, "pdf");
        png_named_pdf.octets = 10;
        let s = summarize(&[png_named_pdf], 100);
        assert_eq!(s.count[AttachKind::Image.index()], 1, "MIME first");
    }

    #[test]
    fn counts_saturate_at_255_per_kind() {
        let mut one = named("application/pdf", Disposition::Attachment, "pdf");
        one.octets = 1;
        let parts = vec![one; 300];
        let s = summarize(&parts, u32::MAX);
        assert_eq!(s.count[AttachKind::Pdf.index()], 255);
        assert_eq!(s.bytes[AttachKind::Pdf.index()], 300);
    }
}
