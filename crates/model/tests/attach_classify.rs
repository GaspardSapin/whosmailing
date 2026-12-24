//! `AttachKind::classify_part` (spec 06 section 7): the kind tables row by row, MIME first, the generic-media
//! fallback to the extension, case and parameter handling, totality; the `classify` wrapper; and
//! `Model::reset_attachments`.

mod common;

use common::*;
use proptest::prelude::*;
use whosmailing_model::attach::GENERIC_MEDIA;
use whosmailing_model::*;

use AttachKind::{Archive, Image, Other, Pdf};

#[test]
fn pdf_media_types() {
    for media in [
        "application/pdf",
        "application/x-pdf",
        "application/acrobat",
        "applications/vnd.pdf",
        "text/pdf",
        "text/x-pdf",
    ] {
        assert_eq!(AttachKind::classify_part(media, ""), Pdf, "{media}");
    }
}

#[test]
fn every_image_media_type_is_an_image() {
    for media in [
        "image/png",
        "image/jpeg",
        "image/gif",
        "image/svg+xml",
        "image/vnd.microsoft.icon",
        "image/vnd.adobe.photoshop",
        "image/x-unknown-thing",
        "image/",
    ] {
        assert_eq!(AttachKind::classify_part(media, ""), Image, "{media}");
    }
}

#[test]
fn archive_media_types() {
    for media in [
        "application/zip",
        "application/x-zip",
        "application/x-zip-compressed",
        "application/x-7z-compressed",
        "application/x-rar-compressed",
        "application/vnd.rar",
        "application/gzip",
        "application/x-gzip",
        "application/x-gtar",
        "application/x-tar",
        "application/x-tar-gz",
        "application/x-bzip",
        "application/x-bzip2",
        "application/x-xz",
        "application/x-compressed",
        "application/zstd",
    ] {
        assert_eq!(AttachKind::classify_part(media, ""), Archive, "{media}");
    }
}

#[test]
fn other_media_types() {
    for media in [
        "message/rfc822",
        "text/plain",
        "text/html",
        "text/calendar",
        "application/msword",
        "application/vnd.ms-excel",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "application/vnd.oasis.opendocument.text",
        "application/json",
        "audio/mpeg",
        "video/mp4",
        "multipart/mixed",
        "imagefoo/png",
        "images/png",
    ] {
        assert_eq!(AttachKind::classify_part(media, ""), Other, "{media}");
    }
}

#[test]
fn a_specific_media_type_ignores_the_extension() {
    // An `image/png` named `scan.pdf` is an image (spec 06 D8).
    assert_eq!(AttachKind::classify_part("image/png", "pdf"), Image);
    assert_eq!(AttachKind::classify_part("application/pdf", "zip"), Pdf);
    assert_eq!(
        AttachKind::classify_part("application/zip", "docx"),
        Archive
    );
    assert_eq!(AttachKind::classify_part("application/zip", "pdf"), Archive);
    // A known-but-ordinary media type does not fall back to the extension either.
    assert_eq!(AttachKind::classify_part("text/plain", "pdf"), Other);
    assert_eq!(AttachKind::classify_part("message/rfc822", "zip"), Other);
    assert_eq!(
        AttachKind::classify_part(
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "zip"
        ),
        Other
    );
}

#[test]
fn generic_media_types_fall_back_to_the_extension() {
    assert_eq!(GENERIC_MEDIA.len(), 7);
    for media in GENERIC_MEDIA.iter().copied().chain([""]) {
        assert_eq!(AttachKind::classify_part(media, "pdf"), Pdf, "{media:?}");
        assert_eq!(AttachKind::classify_part(media, "png"), Image, "{media:?}");
        assert_eq!(
            AttachKind::classify_part(media, "zip"),
            Archive,
            "{media:?}"
        );
        assert_eq!(AttachKind::classify_part(media, "docx"), Other, "{media:?}");
        assert_eq!(AttachKind::classify_part(media, ""), Other, "{media:?}");
        assert_eq!(AttachKind::classify_part(media, "xyz"), Other, "{media:?}");
    }
}

#[test]
fn image_extensions() {
    for ext in [
        "png", "jpg", "jpeg", "jpe", "gif", "webp", "heic", "heif", "bmp", "tif", "tiff", "svg",
        "avif", "ico",
    ] {
        assert_eq!(
            AttachKind::classify_part("application/octet-stream", ext),
            Image,
            "{ext}"
        );
    }
}

#[test]
fn archive_extensions() {
    for ext in [
        "zip", "7z", "rar", "gz", "tgz", "tar", "bz2", "tbz2", "xz", "txz", "zst",
    ] {
        assert_eq!(
            AttachKind::classify_part("application/octet-stream", ext),
            Archive,
            "{ext}"
        );
    }
}

#[test]
fn extensions_that_are_not_in_a_table_are_other() {
    for ext in [
        "doc", "docx", "xlsx", "txt", "eml", "ics", "mp3", "exe", "p7s", "dat", "jfif", "pdfx",
        "ppdf", "gzip", "zipx",
    ] {
        assert_eq!(
            AttachKind::classify_part("application/octet-stream", ext),
            Other,
            "{ext}"
        );
    }
}

#[test]
fn case_parameters_and_spaces_are_handled() {
    assert_eq!(AttachKind::classify_part("APPLICATION/PDF", ""), Pdf);
    assert_eq!(
        AttachKind::classify_part("Application/Pdf; name=\"a.png\"", ""),
        Pdf
    );
    assert_eq!(AttachKind::classify_part("  image/PNG ;x=1", "pdf"), Image);
    assert_eq!(AttachKind::classify_part("IMAGE/PNG; name=x", ""), Image);
    assert_eq!(
        AttachKind::classify_part("Application/Octet-Stream; name=a", "PDF"),
        Pdf
    );
    assert_eq!(
        AttachKind::classify_part("application/octet-stream", "Jpeg"),
        Image
    );
    assert_eq!(
        AttachKind::classify_part("application/octet-stream", "TGZ"),
        Archive
    );
    // Only parameters: the media type is empty, hence generic.
    assert_eq!(AttachKind::classify_part("; name=a.pdf", "pdf"), Pdf);
    assert_eq!(AttachKind::classify_part("   ", "png"), Image);
}

#[test]
fn non_ascii_input_is_handled_without_panicking() {
    for media in [
        "imagé/png",
        "ımage/png",
        "İmage/png",
        "ima\u{0}ge/png",
        "é",
        "日本/語",
    ] {
        assert_eq!(AttachKind::classify_part(media, "pdf"), Other, "{media:?}");
    }
    // Non-ASCII extensions are simply unknown; the Kelvin sign is not `k`.
    assert_eq!(
        AttachKind::classify_part("application/octet-stream", "pdf\u{212a}"),
        Other
    );
    assert_eq!(
        AttachKind::classify_part("application/octet-stream", "ｐｄｆ"),
        Other
    );
    // A multi-byte character at the image prefix boundary must not split it.
    assert_eq!(AttachKind::classify_part("imag\u{e9}/x", ""), Other);
    assert_eq!(AttachKind::classify_part("ima\u{e9}e/x", ""), Other);
}

#[test]
fn classify_wrapper_is_mime_first() {
    // The old tests, unchanged.
    assert_eq!(AttachKind::classify("application/pdf", ""), Pdf);
    assert_eq!(AttachKind::classify("IMAGE/PNG; name=x", ""), Image);
    assert_eq!(AttachKind::classify("application/zip", ""), Archive);
    assert_eq!(
        AttachKind::classify("application/octet-stream", "a.tar.gz"),
        Archive
    );
    assert_eq!(
        AttachKind::classify("application/octet-stream", "scan.PDF"),
        Pdf
    );
    assert_eq!(AttachKind::classify("text/plain", "x.txt"), Other);
    // The new behavior of D8.
    assert_eq!(AttachKind::classify("image/png", "scan.pdf"), Image);
    assert_eq!(AttachKind::classify("application/zip", "a.docx"), Archive);
    assert_eq!(AttachKind::classify("text/plain", "a.pdf"), Other);
    // The extension is the text after the last dot; no dot, no extension.
    assert_eq!(AttachKind::classify("", "pdf"), Other);
    assert_eq!(AttachKind::classify("", ".pdf"), Pdf);
    assert_eq!(AttachKind::classify("", "a.b.png"), Image);
    assert_eq!(AttachKind::classify("", "a."), Other);
}

#[test]
fn the_office_type_is_other() {
    assert_eq!(
        AttachKind::classify_part(
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "docx"
        ),
        Other
    );
}

proptest! {
    /// Total: any input gives a kind, never a panic; the wrapper agrees with the core on the same extension.
    #[test]
    fn classify_part_is_total(media in ".{0,120}", ext in ".{0,24}") {
        let kind = AttachKind::classify_part(&media, &ext);
        prop_assert!(AttachKind::ALL.contains(&kind));
        let name = format!("x.{ext}");
        let ext_of_name = name.rsplit_once('.').map_or("", |(_, e)| e);
        prop_assert_eq!(AttachKind::classify(&media, &name), AttachKind::classify_part(&media, ext_of_name));
    }

    /// Upper and lower case give the same answer (ASCII case only).
    #[test]
    fn classify_part_ignores_ascii_case(media in "[ -~]{0,60}", ext in "[ -~]{0,10}") {
        prop_assert_eq!(
            AttachKind::classify_part(&media, &ext),
            AttachKind::classify_part(&media.to_ascii_uppercase(), &ext.to_ascii_uppercase())
        );
        prop_assert_eq!(
            AttachKind::classify_part(&media, &ext),
            AttachKind::classify_part(&media.to_ascii_lowercase(), &ext.to_ascii_lowercase())
        );
    }

    /// A media type with a non-generic known kind never depends on the extension, and parameters never matter.
    #[test]
    fn a_specific_media_ignores_extension_and_parameters(ext in "[a-z0-9]{0,8}", params in "[ -~]{0,30}") {
        for (media, kind) in [("application/pdf", Pdf), ("image/png", Image), ("application/zip", Archive), ("text/plain", Other)] {
            prop_assert_eq!(AttachKind::classify_part(media, &ext), kind);
            let with_params = format!("{media};{params}");
            prop_assert_eq!(AttachKind::classify_part(&with_params, &ext), kind);
        }
    }

    /// With a generic media type the answer is the extension's, whatever the media parameters.
    #[test]
    fn a_generic_media_defers_to_the_extension(ext in "[A-Za-z0-9]{0,8}", params in "[ -~]{0,30}") {
        let expect = AttachKind::classify_part("", &ext);
        for media in GENERIC_MEDIA {
            prop_assert_eq!(AttachKind::classify_part(media, &ext), expect);
            let with_params = format!("{media};{params}");
            prop_assert_eq!(AttachKind::classify_part(&with_params, &ext), expect);
        }
    }
}

#[test]
fn reset_attachments_clears_the_two_bits_and_the_table() {
    let mut m = fixture();
    // Give some rows other bits so that we can tell nothing else moves.
    m.set_flags(0, Flags::FLAGGED, 0).unwrap();
    m.tombstone(3).unwrap();
    m.set_attachments(3, {
        let mut s = AttachSummary::default();
        s.add(AttachKind::Pdf, 1);
        s
    })
    .unwrap();
    let before: Vec<u16> = (0..m.len())
        .map(|r| m.columns().flags()[r as usize])
        .collect();
    let other = !(Flags::HAS_ATTACHMENT | Flags::ATTACH_SCANNED);
    assert!(m.attachment_table().len() >= 3);

    m.reset_attachments();

    assert!(m.attachment_table().is_empty());
    for r in 0..m.len() {
        let now = m.columns().flags()[r as usize];
        assert_eq!(
            now & (Flags::HAS_ATTACHMENT | Flags::ATTACH_SCANNED),
            0,
            "row {r}"
        );
        assert_eq!(
            now,
            before[r as usize] & other,
            "row {r}: only the two bits go"
        );
        assert!(m.attachments(r).is_none());
    }
    // Idempotent.
    m.reset_attachments();
    assert!(m.attachment_table().is_empty());
}

#[test]
fn reset_attachments_makes_the_detail_report_nothing_scanned() {
    let mut m = fixture();
    let query = q(&[Axis::Domain, Axis::Sender, Axis::Message]);
    let apple = key(&m, Axis::Domain, "apple.com");
    let step = PathStep {
        axis: Axis::Domain,
        key: apple,
    };
    let before = m.node_detail(&query, step).unwrap();
    assert!(before.attachments.scanned > 0);

    m.reset_attachments();

    let after = m.node_detail(&query, step).unwrap();
    assert_eq!(after.attachments.scanned, 0);
    assert_eq!(after.attachments.with_attachments, 0);
    assert_eq!(after.node.count, before.node.count, "the rows stay");
    assert_eq!(after.node.bytes, before.node.bytes);
}

#[test]
fn a_row_can_be_scanned_again_after_a_reset() {
    let mut m = fixture();
    m.reset_attachments();
    let mut s = AttachSummary::default();
    s.add(AttachKind::Image, 5);
    m.try_set_attachments(4, s).unwrap();
    assert_eq!(m.attachments(4), Some(&s));
    let f = Flags(m.columns().flags()[4]);
    assert!(f.contains(Flags::HAS_ATTACHMENT | Flags::ATTACH_SCANNED));
    assert_eq!(m.attachment_table().len(), 1);
}
