//! The structure reader on byte fixtures (spec 06 sections 6.3, 6.4 and 17, row `imap`): goldens shaped like
//! the structures Gmail returns, read through `whosmailing_imap::fetch_harness` (no socket) in every chunking, and
//! proptests over generated trees and arbitrary bytes.

use proptest::prelude::*;
use whosmailing_imap::fetch_harness::{
    OwnedStructure, OwnedStructured, Scenario, StructureTranscript, run_structure,
};
use whosmailing_imap::{
    Disposition, ImapError, LeafPart, MAX_STRUCTURE_PARTS, NO_OWNER, TransferEncoding, UidRange,
    UnreadableReason,
};

const TAG: &str = "A0009";

fn range() -> UidRange {
    UidRange::new(1, 100_000).unwrap()
}

/// `* n FETCH (UID u BODYSTRUCTURE <value><tail>)`.
fn response(uid: u32, value: &str, tail: &str) -> String {
    format!("* 12 FETCH (UID {uid} BODYSTRUCTURE {value}{tail})\r\n")
}

fn transcript(responses: &[String]) -> Vec<u8> {
    let mut out = String::from("* 5 EXISTS\r\n");
    for r in responses {
        out.push_str(r);
    }
    out.push_str(&format!("{TAG} OK Success\r\n"));
    out.into_bytes()
}

fn run_with(data: Vec<u8>, chunk: usize) -> StructureTranscript {
    let mut scenario = Scenario::new(data);
    scenario.chunk_sizes = vec![chunk];
    run_structure(TAG, range(), &scenario)
}

/// Every chunking must give the same messages and the same counts; returns the 4 KiB result.
fn read(data: Vec<u8>) -> Vec<OwnedStructured> {
    let whole = run_with(data.clone(), 1 << 20);
    for chunk in [1, 2, 3, 5, 7, 16, 64, 4096] {
        let t = run_with(data.clone(), chunk);
        assert_eq!(t.messages, whole.messages, "chunk {chunk}");
        assert_eq!(
            format!("{:?}", t.result),
            format!("{:?}", whole.result),
            "chunk {chunk}"
        );
    }
    whole.result.as_ref().expect("the transcript is complete");
    whole.messages
}

fn parts(m: &OwnedStructured) -> &[LeafPart] {
    match &m.structure {
        OwnedStructure::Parsed(p) => p,
        other => panic!("not parsed: {other:?}"),
    }
}

fn summary(p: &[LeafPart]) -> Vec<String> {
    p.iter()
        .map(|l| {
            format!(
                "{}|{:?}|{}|{}{}{}|{:?}|{}|{}",
                l.media.as_str(),
                l.disposition,
                l.ext.as_str(),
                u8::from(l.has_filename),
                u8::from(l.has_content_id),
                u8::from(l.in_related),
                l.encoding,
                l.octets,
                if l.owner == NO_OWNER {
                    "-".to_owned()
                } else {
                    l.owner.to_string()
                }
            )
        })
        .collect()
}

const PLAIN: &str =
    "(\"TEXT\" \"PLAIN\" (\"CHARSET\" \"UTF-8\") NIL NIL \"7BIT\" 120 4 NIL NIL NIL NIL)";
const HTML: &str = "(\"TEXT\" \"HTML\" (\"CHARSET\" \"UTF-8\") NIL NIL \"QUOTED-PRINTABLE\" 640 12 NIL NIL NIL NIL)";
const PDF: &str = "(\"APPLICATION\" \"PDF\" (\"NAME\" \"facture.pdf\") NIL NIL \"BASE64\" 91234 NIL (\"ATTACHMENT\" (\"FILENAME\" \"facture.pdf\")) NIL NIL)";
const LOGO: &str = "(\"IMAGE\" \"PNG\" (\"NAME\" \"logo.png\") \"<logo@x>\" NIL \"BASE64\" 4000 NIL (\"INLINE\" (\"FILENAME\" \"logo.png\")) NIL NIL)";

#[test]
fn a_plain_text_message() {
    let m = read(transcript(&[response(7, PLAIN, "")]));
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].uid, 7);
    assert_eq!(
        summary(parts(&m[0])),
        ["text/plain|None||000|SevenBit|120|-"]
    );
}

#[test]
fn text_and_html_alternative_with_no_extension_data() {
    // The non-extensible tail `NIL NIL NIL` of a multipart is optional: Gmail sends it, other servers do not.
    let alt = format!("({PLAIN}{HTML} \"ALTERNATIVE\" (\"BOUNDARY\" \"x\") NIL NIL NIL)");
    let bare = format!("({PLAIN}{HTML} \"ALTERNATIVE\")");
    let m = read(transcript(&[response(1, &alt, ""), response(2, &bare, "")]));
    for message in &m {
        assert_eq!(
            summary(parts(message)),
            [
                "text/plain|None||000|SevenBit|120|-",
                "text/html|None||000|QuotedPrintable|640|-"
            ]
        );
    }
}

#[test]
fn mixed_with_a_pdf_after_the_alternative_and_modseq_after_the_structure() {
    let alt = format!("({PLAIN}{HTML} \"ALTERNATIVE\" (\"BOUNDARY\" \"x\") NIL NIL NIL)");
    let mixed = format!("({alt}{PDF} \"MIXED\" (\"BOUNDARY\" \"y\") NIL NIL NIL)");
    let m = read(transcript(&[response(345, &mixed, " MODSEQ (1464065)")]));
    let p = parts(&m[0]);
    assert_eq!(p.len(), 3);
    assert_eq!(
        summary(p)[2],
        "application/pdf|Attachment|pdf|100|Base64|91234|-"
    );
}

#[test]
fn related_with_inline_images_and_a_content_id() {
    let alt = format!("({PLAIN}{HTML} \"ALTERNATIVE\" NIL NIL NIL)");
    let related =
        format!("({alt}{LOGO}{LOGO} \"RELATED\" (\"TYPE\" \"multipart/alternative\") NIL NIL NIL)");
    let m = read(transcript(&[response(1, &related, "")]));
    assert_eq!(
        summary(parts(&m[0])),
        [
            "text/plain|None||000|SevenBit|120|-",
            "text/html|None||000|QuotedPrintable|640|-",
            "image/png|Inline|png|111|Base64|4000|-",
            "image/png|Inline|png|111|Base64|4000|-",
        ]
    );
}

#[test]
fn a_signed_message_keeps_the_signature_as_a_leaf() {
    let signature = "(\"APPLICATION\" \"PGP-SIGNATURE\" (\"NAME\" \"signature.asc\") NIL \"Digital signature\" \"7BIT\" 833 NIL (\"ATTACHMENT\" (\"FILENAME\" \"signature.asc\")) NIL NIL)";
    let signed = format!(
        "({PLAIN}{signature} \"SIGNED\" (\"PROTOCOL\" \"application/pgp-signature\" \"MICALG\" \"pgp-sha256\") NIL NIL NIL)"
    );
    let m = read(transcript(&[response(1, &signed, "")]));
    let p = summary(parts(&m[0]));
    assert_eq!(p.len(), 2);
    assert_eq!(
        p[1],
        "application/pgp-signature|Attachment|asc|100|SevenBit|833|-"
    );
}

const ENVELOPE: &str = "(\"Wed, 17 Jul 2024 02:44:25 -0700\" \"Fwd: facture\" ((\"A B\" NIL \"a\" \"example.org\")) ((\"A B\" NIL \"a\" \"example.org\")) ((\"A B\" NIL \"a\" \"example.org\")) ((NIL NIL \"c\" \"gmail.com\")) NIL NIL NIL \"<id@example.org>\")";

#[test]
fn forwarded_and_attached_messages_name_their_wrapper() {
    let inner = format!("({PLAIN}{PDF} \"MIXED\" NIL NIL NIL)");
    // Inline forward: no disposition, so the policy enters it.
    let inline = format!(
        "(\"MESSAGE\" \"RFC822\" NIL NIL NIL \"7BIT\" 70000 {ENVELOPE} {inner} 1200 NIL NIL NIL NIL)"
    );
    // Attached: disposition attachment with a name.
    let attached = format!(
        "(\"MESSAGE\" \"RFC822\" (\"NAME\" \"Fwd.eml\") NIL NIL \"7BIT\" 70000 {ENVELOPE} {inner} 1200 NIL (\"ATTACHMENT\" (\"FILENAME\" \"Fwd.eml\")) NIL NIL)"
    );
    let outer = format!("({PLAIN}{inline}{attached} \"MIXED\" NIL NIL NIL)");
    let m = read(transcript(&[response(3, &outer, "")]));
    assert_eq!(
        summary(parts(&m[0])),
        [
            "text/plain|None||000|SevenBit|120|-",
            "message/rfc822|None||000|SevenBit|70000|-",
            "text/plain|None||000|SevenBit|120|1",
            "application/pdf|Attachment|pdf|100|Base64|91234|1",
            "message/rfc822|Attachment|eml|100|SevenBit|70000|-",
            "text/plain|None||000|SevenBit|120|4",
            "application/pdf|Attachment|pdf|100|Base64|91234|4",
        ]
    );
}

#[test]
fn file_names_in_every_encoding_give_the_extension() {
    let leaf = |ctype_params: &str, dsp: &str| {
        format!(
            "(\"APPLICATION\" \"OCTET-STREAM\" {ctype_params} NIL NIL \"BASE64\" 100 NIL {dsp} NIL NIL)"
        )
    };
    let cases = [
        // (content type params, disposition, ext, has_filename)
        ("(\"NAME\" \"a.PDF\")", "NIL", "pdf", true),
        (
            "NIL",
            "(\"ATTACHMENT\" (\"FILENAME\" \"a.zip\"))",
            "zip",
            true,
        ),
        // The disposition wins over the content type.
        (
            "(\"NAME\" \"a.doc\")",
            "(\"ATTACHMENT\" (\"FILENAME\" \"b.pdf\"))",
            "pdf",
            true,
        ),
        // RFC 2231, with a continuation.
        (
            "NIL",
            "(\"ATTACHMENT\" (\"FILENAME*0*\" \"utf-8''fact\" \"FILENAME*1*\" \"ure%20%C3%A9.p\" \"FILENAME*2\" \"df\"))",
            "pdf",
            true,
        ),
        (
            "NIL",
            "(\"ATTACHMENT\" (\"FILENAME*\" \"UTF-8''%E2%82%AC.png\"))",
            "png",
            true,
        ),
        // RFC 2047, B and Q.
        (
            "NIL",
            "(\"ATTACHMENT\" (\"FILENAME\" \"=?UTF-8?B?ZmFjdHVyZS5wZGY=?=\"))",
            "pdf",
            true,
        ),
        (
            "(\"NAME\" \"=?UTF-8?Q?fact=C3=A9=2Ezip?=\")",
            "NIL",
            "zip",
            true,
        ),
        // A literal name.
        (
            "NIL",
            "(\"ATTACHMENT\" (\"FILENAME\" {9}\r\nscan.JPEG))",
            "jpeg",
            true,
        ),
        // Escapes in a quoted name.
        ("(\"NAME\" \"a\\\"b.gif\")", "NIL", "gif", true),
        // Non-ASCII bytes in the name, unknown extension, no dot, empty and NIL names.
        ("(\"NAME\" \"caf\u{e9}.txt\")", "NIL", "txt", true),
        ("(\"NAME\" \"noext\")", "NIL", "", true),
        ("(\"NAME\" \"\")", "NIL", "", false),
        ("(\"NAME\" NIL)", "NIL", "", false),
        ("NIL", "(\"ATTACHMENT\" NIL)", "", false),
        ("NIL", "(\"ATTACHMENT\")", "", false),
    ];
    let responses: Vec<String> = cases
        .iter()
        .enumerate()
        .map(|(i, (ctype, dsp, _, _))| response(i as u32 + 1, &leaf(ctype, dsp), ""))
        .collect();
    let m = read(transcript(&responses));
    assert_eq!(m.len(), cases.len());
    for (message, (ctype, dsp, ext, has)) in m.iter().zip(cases) {
        let p = parts(message);
        assert_eq!(p.len(), 1, "{ctype} {dsp}");
        assert_eq!(p[0].ext.as_str(), ext, "{ctype} {dsp}");
        assert_eq!(p[0].has_filename, has, "{ctype} {dsp}");
    }
}

#[test]
fn nil_everywhere_and_extension_data_of_any_shape() {
    let nils = "(\"APPLICATION\" \"X-THING\" NIL NIL NIL NIL 0 NIL NIL NIL NIL)";
    let long_ext = "(\"APPLICATION\" \"PDF\" NIL NIL NIL \"BASE64\" 10 \"d41d8cd98f00b204e9800998ecf8427e\" (\"ATTACHMENT\" (\"FILENAME\" \"a.pdf\" \"SIZE\" \"10\") \"extra\" 1 (2 3)) (\"FR\" \"EN\") \"https://x\" (\"a\" (\"b\")) 5)";
    let m = read(transcript(&[
        response(1, nils, ""),
        response(2, long_ext, ""),
    ]));
    let p = parts(&m[0]);
    assert_eq!(p[0].encoding, TransferEncoding::Unknown);
    assert_eq!(p[0].disposition, Disposition::None);
    assert_eq!(p[0].octets, 0);
    let q = parts(&m[1]);
    assert_eq!(q[0].disposition, Disposition::Attachment);
    assert_eq!(q[0].ext.as_str(), "pdf");
}

#[test]
fn items_in_any_order_and_a_tolerated_flags() {
    let bodies = [
        format!("* 1 FETCH (BODYSTRUCTURE {PLAIN} UID 5)\r\n"),
        format!("* 1 FETCH (MODSEQ (9) UID 5 BODYSTRUCTURE {PLAIN})\r\n"),
        format!("* 1 FETCH (FLAGS (\\Seen $x) UID 5 BODYSTRUCTURE {PLAIN} MODSEQ (9))\r\n"),
        format!("* 1 FETCH (UID 5 X-GM-LABELS (a b) BODYSTRUCTURE {PLAIN})\r\n"),
    ];
    for body in bodies {
        let m = read(transcript(std::slice::from_ref(&body)));
        assert_eq!(m.len(), 1, "{body}");
        assert_eq!(m[0].uid, 5);
        assert_eq!(parts(&m[0]).len(), 1);
    }
}

#[test]
fn binary_encodings_and_case_are_normalized() {
    let leaf = |enc: &str| format!("(\"image\" \"Jpeg\" NIL NIL NIL \"{enc}\" 9 NIL NIL NIL NIL)");
    let encodings = [
        ("7bit", TransferEncoding::SevenBit),
        ("8BIT", TransferEncoding::EightBit),
        ("Binary", TransferEncoding::Binary),
        ("base64", TransferEncoding::Base64),
        ("Quoted-Printable", TransferEncoding::QuotedPrintable),
        ("x-uuencode", TransferEncoding::Uuencode),
        ("UUENCODE", TransferEncoding::Uuencode),
        ("x-weird", TransferEncoding::Unknown),
        ("", TransferEncoding::Unknown),
    ];
    let responses: Vec<String> = encodings
        .iter()
        .enumerate()
        .map(|(i, (e, _))| response(i as u32 + 1, &leaf(e), ""))
        .collect();
    let m = read(transcript(&responses));
    for (message, (name, expected)) in m.iter().zip(encodings) {
        let p = parts(message);
        assert_eq!(p[0].encoding, expected, "{name}");
        assert_eq!(p[0].media.as_str(), "image/jpeg");
    }
}

#[test]
fn octets_saturate_and_counts_are_exact() {
    let leaf = |octets: &str| {
        format!("(\"APPLICATION\" \"ZIP\" NIL NIL NIL \"BASE64\" {octets} NIL NIL NIL NIL)")
    };
    let m = read(transcript(&[
        response(1, &leaf("4294967295"), ""),
        response(2, &leaf("4294967296"), ""),
        response(3, &leaf("18446744073709551615"), ""),
        response(4, &leaf("0"), ""),
    ]));
    let octets: Vec<u32> = m.iter().map(|x| parts(x)[0].octets).collect();
    assert_eq!(octets, [u32::MAX, u32::MAX, u32::MAX, 0]);
}

#[test]
fn skipped_responses_do_not_disturb_the_next_ones() {
    let data = transcript(&[
        response(1, PLAIN, ""),
        // An unsolicited flags update: no structure.
        "* 3 FETCH (UID 2 FLAGS (\\Seen) MODSEQ (77))\r\n".to_owned(),
        // A header-style response: no structure.
        "* 3 FETCH (UID 3 RFC822.SIZE 10 FLAGS ())\r\n".to_owned(),
        // Out of range, repeated, descending.
        response(0, PLAIN, ""),
        response(1, PLAIN, ""),
        response(2_000_000, PLAIN, ""),
        response(5, PLAIN, ""),
        response(4, PLAIN, ""),
        response(6, PLAIN, ""),
    ]);
    let t = run_with(data, 4096);
    let uids: Vec<u32> = t.messages.iter().map(|m| m.uid).collect();
    assert_eq!(uids, [1, 5, 6]);
    let s = t.result.unwrap();
    assert_eq!((s.accepted, s.skipped), (3, 6));
}

#[test]
fn tagged_statuses_are_typed_errors() {
    for (line, expected) in [
        ("A0009 NO [THROTTLED] slow\r\n", "Throttled"),
        ("A0009 NO [AUTHENTICATIONFAILED] x\r\n", "AuthRejected"),
        ("A0009 NO [CANNOT] x\r\n", "Protocol(\"FETCH refused\")"),
        ("A0009 BAD x\r\n", "Protocol(\"FETCH refused\")"),
        ("* BYE bye\r\n", "ServerBye"),
    ] {
        let t = run_with(line.as_bytes().to_vec(), 4096);
        assert_eq!(format!("{:?}", t.result.unwrap_err()), expected, "{line}");
    }
}

#[test]
fn break_stops_without_reading_the_completion() {
    let data = transcript(&[response(1, PLAIN, ""), response(2, PLAIN, "")]);
    let mut scenario = Scenario::new(data);
    scenario.stop_after = Some(1);
    let t = run_structure(TAG, range(), &scenario);
    assert!(t.stopped_early);
    assert_eq!(t.messages.len(), 1);
}

#[test]
fn a_cut_response_is_a_closed_connection() {
    let mut data = transcript(&[response(1, PLAIN, ""), response(2, PLAIN, "")]);
    data.truncate(data.len() - 60);
    let t = run_with(data, 4096);
    assert_eq!(t.messages.len(), 1);
    assert!(
        matches!(t.result, Err(ImapError::Network(_))),
        "{:?}",
        t.result
    );
}

// ---- proptests ----

/// A generated tree and what a correct reader must report for it.
#[derive(Clone, Debug)]
enum Node {
    Leaf {
        media: &'static str,
        name: Option<String>,
    },
    Multi {
        subtype: &'static str,
        children: Vec<Node>,
    },
}

const MEDIA: &[&str] = &[
    "text/plain",
    "text/html",
    "image/png",
    "application/pdf",
    "application/zip",
];
const SUBTYPES: &[&str] = &["mixed", "alternative", "related", "signed", "report"];

fn node() -> impl Strategy<Value = Node> {
    let leaf = (
        proptest::sample::select(MEDIA),
        proptest::option::of("[a-z]{1,8}\\.[a-z]{1,4}"),
    )
        .prop_map(|(media, name)| Node::Leaf { media, name });
    leaf.prop_recursive(4, 40, 5, |inner| {
        (
            proptest::sample::select(SUBTYPES),
            proptest::collection::vec(inner, 1..5),
        )
            .prop_map(|(subtype, children)| Node::Multi { subtype, children })
    })
}

fn render(n: &Node, out: &mut String) {
    match n {
        Node::Leaf { media, name } => {
            let (t, s) = media.split_once('/').unwrap();
            let params = match name {
                Some(n) => format!("(\"NAME\" \"{n}\")"),
                None => "NIL".to_owned(),
            };
            out.push_str(&format!(
                "(\"{}\" \"{}\" {params} NIL NIL \"BASE64\" 100 NIL NIL NIL NIL)",
                t.to_uppercase(),
                s.to_uppercase()
            ));
        }
        Node::Multi { subtype, children } => {
            out.push('(');
            for c in children {
                render(c, out);
            }
            out.push_str(&format!(" \"{}\" NIL NIL NIL)", subtype.to_uppercase()));
        }
    }
}

/// `(media, in_related, has_name)` of each leaf in document order.
fn expected(n: &Node, parent_related: bool, out: &mut Vec<(String, bool, bool)>) {
    match n {
        Node::Leaf { media, name } => {
            out.push(((*media).to_owned(), parent_related, name.is_some()))
        }
        Node::Multi { subtype, children } => {
            for c in children {
                expected(c, *subtype == "related", out);
            }
        }
    }
}

proptest! {
    #[test]
    fn generated_trees_are_read_exactly_in_any_chunking(tree in node(), chunk in 1_usize..200) {
        // A root leaf is a one-part message; a root multipart is wrapped as is.
        let mut value = String::new();
        render(&tree, &mut value);
        let data = transcript(&[response(1, &value, " MODSEQ (3)")]);
        let t = run_with(data, chunk);
        prop_assert_eq!(t.messages.len(), 1);
        let mut want = Vec::new();
        expected(&tree, false, &mut want);
        let OwnedStructure::Parsed(p) = &t.messages[0].structure else {
            return Err(TestCaseError::fail(format!("unreadable: {:?}", t.messages[0].structure)));
        };
        let got: Vec<(String, bool, bool)> = p
            .iter()
            .map(|l| (l.media.as_str().to_owned(), l.in_related, l.has_filename))
            .collect();
        prop_assert_eq!(got, want);
        prop_assert!(p.len() <= MAX_STRUCTURE_PARTS);
    }

    #[test]
    fn arbitrary_bytes_never_panic_and_chunking_changes_nothing(
        body in proptest::collection::vec(any::<u8>(), 0..600),
        chunk in 1_usize..64,
        shape in 0_u8..3,
    ) {
        let mut data = b"* 5 EXISTS\r\n".to_vec();
        match shape {
            0 => {
                data.extend_from_slice(b"* 1 FETCH (UID 4 BODYSTRUCTURE ");
                data.extend_from_slice(&body);
                data.extend_from_slice(b")\r\n");
            }
            1 => {
                data.extend_from_slice(b"* 1 FETCH ");
                data.extend_from_slice(&body);
                data.extend_from_slice(b"\r\n");
            }
            _ => data.extend_from_slice(&body),
        }
        data.extend_from_slice(b"* 2 FETCH (UID 9 BODYSTRUCTURE (\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1))\r\nA0009 OK done\r\n");
        let whole = run_with(data.clone(), 1 << 20);
        let cut = run_with(data, chunk);
        prop_assert_eq!(&whole.messages, &cut.messages);
        prop_assert_eq!(format!("{:?}", whole.result), format!("{:?}", cut.result));
        prop_assert!(whole.scratch_capacity <= MAX_STRUCTURE_PARTS.next_power_of_two());
        for m in &whole.messages {
            if let OwnedStructure::Parsed(p) = &m.structure {
                prop_assert!(p.len() <= MAX_STRUCTURE_PARTS);
                for l in p {
                    prop_assert!(l.ext.len() <= 8 && l.media.len() <= 96);
                    prop_assert!(l.media.as_str().is_ascii());
                }
            }
        }
    }
}

#[test]
fn unreadable_reasons_are_stable_names() {
    // The engine counts these; a reordering of the enum must not go unnoticed.
    assert_eq!(format!("{:?}", UnreadableReason::TooDeep), "TooDeep");
    assert_eq!(format!("{:?}", UnreadableReason::Nil), "Nil");
}

#[test]
fn a_range_is_still_required() {
    // The structure loop rejects UIDs outside the requested window, not the harness.
    let data = transcript(&[response(50, PLAIN, "")]);
    let mut scenario = Scenario::new(data);
    scenario.chunk_sizes = vec![4096];
    let t = run_structure(TAG, UidRange::new(1, 10).unwrap(), &scenario);
    assert!(t.messages.is_empty());
    assert_eq!(t.result.unwrap().skipped, 1);
}
