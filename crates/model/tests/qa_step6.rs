//! QA step 6, `whosmailing-model` (`make qa-step6`): the kind tables of `docs/specs/06-attachments.md` section 7,
//! re-typed from the spec (not from `attach.rs`) and used as a naive reference oracle, differential and proptest
//! against `AttachKind::classify_part` / `classify`, plus `Model::reset_attachments` and the saturation of
//! `AttachSummary`. The crate also builds without default features (`make test-nodefault`).

use proptest::prelude::*;
use whosmailing_model::{AttachKind, AttachSummary, DemoConfig, Flags, generate};

use AttachKind::{Archive, Image, Other, Pdf};

const PDF_MEDIA: &[&str] = &[
    "application/pdf",
    "application/x-pdf",
    "application/acrobat",
    "applications/vnd.pdf",
    "text/pdf",
    "text/x-pdf",
];
const ARCHIVE_MEDIA: &[&str] = &[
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
];
const GENERIC: &[&str] = &[
    "application/octet-stream",
    "binary/octet-stream",
    "application/x-download",
    "application/download",
    "application/force-download",
    "application/unknown",
    "application/x-unknown",
    "",
];
const IMAGE_EXT: &[&str] = &[
    "png", "jpg", "jpeg", "jpe", "gif", "webp", "heic", "heif", "bmp", "tif", "tiff", "svg",
    "avif", "ico",
];
const ARCHIVE_EXT: &[&str] = &[
    "zip", "7z", "rar", "gz", "tgz", "tar", "bz2", "tbz2", "xz", "txz", "zst",
];
const OTHER_MEDIA: &[&str] = &[
    "message/rfc822",
    "application/msword",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "application/vnd.oasis.opendocument.text",
    "application/vnd.ms-excel",
    "text/plain",
    "text/html",
    "text/calendar",
    "audio/mpeg",
    "video/mp4",
    "application/json",
    "application/x-7z",
    "application/zip2",
    "application/pdfx",
    "application/x-pdf2",
    "image",
    "images/png",
    "application",
];

/// The reference, a direct reading of the section 7 table: media type first, exact on the lower-case type with
/// the parameters stripped; the extension only for a generic (or empty) media type.
fn reference(media: &str, ext: &str) -> AttachKind {
    let base = media
        .split(';')
        .next()
        .unwrap_or("")
        .trim_matches(|c| c == ' ' || c == '\t')
        .to_ascii_lowercase();
    if PDF_MEDIA.contains(&base.as_str()) {
        return Pdf;
    }
    if base.starts_with("image/") {
        return Image;
    }
    if ARCHIVE_MEDIA.contains(&base.as_str()) {
        return Archive;
    }
    if GENERIC.contains(&base.as_str()) {
        let ext = ext.to_ascii_lowercase();
        if ext == "pdf" {
            return Pdf;
        }
        if IMAGE_EXT.contains(&ext.as_str()) {
            return Image;
        }
        if ARCHIVE_EXT.contains(&ext.as_str()) {
            return Archive;
        }
    }
    Other
}

#[test]
fn every_row_of_the_section_7_tables_by_media_type_for_any_extension() {
    // The extension never matters for a specific media type.
    for ext in ["", "pdf", "png", "zip", "docx", "weird"] {
        for m in PDF_MEDIA {
            assert_eq!(AttachKind::classify_part(m, ext), Pdf, "{m} {ext}");
        }
        for m in ARCHIVE_MEDIA {
            assert_eq!(AttachKind::classify_part(m, ext), Archive, "{m} {ext}");
        }
        for m in OTHER_MEDIA {
            assert_eq!(AttachKind::classify_part(m, ext), Other, "{m} {ext}");
        }
        for m in [
            "image/png",
            "image/jpeg",
            "image/gif",
            "image/svg+xml",
            "image/vnd.microsoft.icon",
            "image/vnd.adobe.photoshop",
            "image/x-anything",
            "image/heic",
            "IMAGE/WEBP",
        ] {
            assert_eq!(AttachKind::classify_part(m, ext), Image, "{m} {ext}");
        }
    }
}

#[test]
fn every_row_of_the_section_7_tables_by_extension_for_every_generic_media_type() {
    for generic in GENERIC {
        assert_eq!(
            AttachKind::classify_part(generic, "pdf"),
            Pdf,
            "{generic:?}"
        );
        for e in IMAGE_EXT {
            assert_eq!(
                AttachKind::classify_part(generic, e),
                Image,
                "{generic:?} {e}"
            );
        }
        for e in ARCHIVE_EXT {
            assert_eq!(
                AttachKind::classify_part(generic, e),
                Archive,
                "{generic:?} {e}"
            );
        }
        for e in [
            "", "docx", "txt", "exe", "pdfx", "xpdf", "p", "doc", "eml", "ics", "mp3", "rtf",
        ] {
            assert_eq!(
                AttachKind::classify_part(generic, e),
                Other,
                "{generic:?} {e}"
            );
        }
    }
}

#[test]
fn the_examples_written_in_the_spec() {
    assert_eq!(
        AttachKind::classify("application/octet-stream", "scan.PDF"),
        Pdf
    );
    assert_eq!(AttachKind::classify("IMAGE/PNG; name=x", ""), Image);
    assert_eq!(AttachKind::classify_part("image/png", "pdf"), Image);
    assert_eq!(
        AttachKind::classify_part("application/zip", "docx"),
        Archive
    );
    assert_eq!(
        AttachKind::classify_part(
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "docx"
        ),
        Other
    );
    assert_eq!(AttachKind::classify("message/rfc822", "Fwd.eml"), Other);
    assert_eq!(
        AttachKind::classify("text/plain", "notes.pdf"),
        Other,
        "text/plain is specific"
    );
}

#[test]
fn the_classify_wrapper_takes_the_extension_after_the_last_dot_only() {
    for (name, want) in [
        ("a.b.pdf", Pdf),
        ("archive.tar.gz", Archive),
        ("photo.JPG", Image),
        (".pdf", Pdf),
        ("noext", Other),
        ("trailing.", Other),
        ("pdf", Other),
        ("a.pdf.exe", Other),
        ("dir.d/file", Other),
        ("a.PdF", Pdf),
        ("é.zip", Archive),
        ("a.zip\u{0}", Other),
        ("a. zip", Other),
        ("a.zip ", Other),
    ] {
        assert_eq!(
            AttachKind::classify("application/octet-stream", name),
            want,
            "{name:?}"
        );
        assert_eq!(
            AttachKind::classify("", name),
            want,
            "{name:?} with an empty media type"
        );
    }
}

#[test]
fn look_alikes_and_unicode_never_match_a_table_entry() {
    // Kelvin sign, dotless i, long s, full-width letters, Cyrillic letters: none is an ASCII letter.
    for media in [
        "application/pd\u{0066}\u{200b}",
        "application/\u{0440}df",
        "\u{FF41}pplication/pdf",
        "image\u{FF0F}png",
        "application/z\u{0131}p",
        "application/\u{017F}ip",
        "application/pdf\u{0}",
        "application/pdf\u{a0}x",
    ] {
        assert_eq!(AttachKind::classify_part(media, "zip"), Other, "{media:?}");
    }
    for ext in [
        "p\u{0434}f",
        "\u{FF50}df",
        "pdf\u{200b}",
        "\u{212A}",
        "z\u{0131}p",
        "\u{017F}vg",
        "png\u{0}",
        "p\u{0301}df",
    ] {
        assert_eq!(
            AttachKind::classify_part("application/octet-stream", ext),
            Other,
            "{ext:?}"
        );
    }
    // A very long input is fine (and cheap).
    let long = "a".repeat(1 << 20);
    assert_eq!(AttachKind::classify_part(&long, &long), Other);
    assert_eq!(
        AttachKind::classify_part(&format!("image/{long}"), ""),
        Image
    );
    assert_eq!(
        AttachKind::classify_part(&format!("application/pdf;{long}"), ""),
        Pdf
    );
}

fn random_case(s: &str, mask: u64) -> String {
    s.chars()
        .enumerate()
        .map(|(i, c)| {
            if mask >> (i % 64) & 1 == 1 {
                c.to_ascii_uppercase()
            } else {
                c
            }
        })
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2_000, failure_persistence: None, .. ProptestConfig::default() })]

    #[test]
    fn classify_part_equals_the_reference_for_table_media_and_extensions(
        media_i in 0usize..(PDF_MEDIA.len() + ARCHIVE_MEDIA.len() + GENERIC.len() + OTHER_MEDIA.len() + 4),
        ext_i in 0usize..(IMAGE_EXT.len() + ARCHIVE_EXT.len() + 8),
        mask in any::<u64>(),
        mask2 in any::<u64>(),
        params in prop::sample::select(vec!["", ";x=1", " ; name=\"a.png\"", ";", "\t;charset=utf-8", ";;;", "; name*=utf-8''a.pdf"]),
        lead in prop::sample::select(vec!["", " ", "\t", "  "]),
        random_ext in "\\PC{0,8}",
        use_random in any::<bool>(),
    ) {
        let medias: Vec<&str> = PDF_MEDIA.iter().chain(ARCHIVE_MEDIA).chain(GENERIC).chain(OTHER_MEDIA)
            .copied().chain(["image/png", "Image/X-Foo", "image/", "image/svg+xml"]).collect();
        let exts: Vec<&str> = IMAGE_EXT.iter().chain(ARCHIVE_EXT).copied()
            .chain(["pdf", "docx", "", "txt", "exe", "PDF", "zip2", "p"]).collect();
        let media = format!("{lead}{}{params}", random_case(medias[media_i], mask));
        let ext = if use_random { random_ext } else { random_case(exts[ext_i], mask2) };
        let got = AttachKind::classify_part(&media, &ext);
        prop_assert_eq!(got, reference(&media, &ext), "media {:?} ext {:?}", media, ext);
        // The wrapper agrees when the name is `x.<ext>` and the extension holds no dot.
        if !ext.contains('.') {
            prop_assert_eq!(AttachKind::classify(&media, &format!("x.{ext}")), got);
        }
    }

    #[test]
    fn classify_part_is_total_and_case_insensitive_on_arbitrary_text(
        media in "\\PC{0,40}",
        ext in "\\PC{0,12}",
    ) {
        let a = AttachKind::classify_part(&media, &ext);
        let b = AttachKind::classify_part(&media.to_ascii_uppercase(), &ext.to_ascii_uppercase());
        prop_assert_eq!(a, b);
        let c = AttachKind::classify_part(&media.to_ascii_lowercase(), &ext.to_ascii_lowercase());
        prop_assert_eq!(a, c);
        prop_assert_eq!(a, reference(&media, &ext));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// AttachSummary: saturation (I30 depends on it)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn counts_saturate_at_255_and_bytes_at_u32_max_and_nothing_wraps() {
    let mut s = AttachSummary::default();
    assert!(s.is_empty());
    for _ in 0..1_000 {
        s.add(Pdf, u32::MAX / 3);
    }
    assert_eq!(s.count[Pdf.index()], 255);
    assert_eq!(s.bytes[Pdf.index()], u32::MAX);
    assert_eq!(s.count[Other.index()], 0, "another kind is untouched");
    assert!(!s.is_empty());
    assert_eq!(s.total_bytes(), u64::from(u32::MAX));
    s.add(Image, 0);
    assert_eq!(s.count[Image.index()], 1, "a zero-byte part still counts");
    assert_eq!(AttachSummary::default().total_bytes(), 0);
}

// ---------------------------------------------------------------------------------------------------------------
// reset_attachments
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn reset_attachments_touches_exactly_the_two_bits_tombstones_included() {
    let mut m = generate(&DemoConfig {
        count: 1_500,
        seed: 3,
        ..DemoConfig::default()
    });
    let before: Vec<u16> = m.columns().flags().to_vec();
    assert!(before.iter().any(|f| f & Flags::HAS_ATTACHMENT != 0));
    // A tombstoned row with both bits.
    m.tombstone(5).unwrap();
    m.set_flags(5, Flags::HAS_ATTACHMENT | Flags::ATTACH_SCANNED, 0)
        .unwrap();
    let with_tombstone = m.columns().flags().to_vec();
    m.reset_attachments();
    let after = m.columns().flags();
    for (i, (b, a)) in with_tombstone.iter().zip(after).enumerate() {
        assert_eq!(
            *a,
            b & !(Flags::HAS_ATTACHMENT | Flags::ATTACH_SCANNED),
            "row {i}"
        );
    }
    assert!(after[5] & Flags::TOMBSTONE != 0, "the tombstone survives");
    assert!(m.attachment_table().is_empty());
    assert_eq!(m.len(), 1_500, "no row removed");
    // Idempotent.
    let once = m.columns().flags().to_vec();
    m.reset_attachments();
    assert_eq!(m.columns().flags(), &once[..]);
    // Empty model: fine.
    let mut empty = whosmailing_model::Model::new();
    empty.reset_attachments();
    assert_eq!(empty.len(), 0);
}
