//! A small tree of body parts and its writer: the wire text of a `BODYSTRUCTURE` value (RFC 3501 section 9,
//! `body`), in the shape Gmail answers (extension data included).
//!
//! Strings are quoted (with `\"` and `\\` escapes) or literals (`{n}` CRLF bytes), `NIL` is an atom. Token
//! strings (media types, parameter names, disposition kinds, encodings) go through a `Case`, so a share of the
//! messages carries lower-case and title-case tokens as some servers write them.

/// The boundary of every multipart: 28 characters, as Gmail writes them.
pub(crate) const BOUNDARY: &str = "0000000000009d3a1c06189f2b4e";

/// How the token strings of one message are cased.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Case {
    /// `"TEXT" "PLAIN"` (Gmail).
    Upper,
    /// `"text" "plain"`.
    Lower,
    /// `"Text" "Plain"`.
    Title,
}

impl Case {
    /// A token as the style writes it. Input: the token in upper case.
    fn apply(self, token: &str) -> String {
        match self {
            Case::Upper => token.to_owned(),
            Case::Lower => token.to_ascii_lowercase(),
            Case::Title => {
                let mut out = String::with_capacity(token.len());
                for (i, c) in token.chars().enumerate() {
                    out.push(if i == 0 {
                        c.to_ascii_uppercase()
                    } else {
                        c.to_ascii_lowercase()
                    });
                }
                out
            }
        }
    }
}

/// A string value: quoted, as a literal, or `NIL`.
#[derive(Clone, Debug)]
pub(crate) enum Value {
    /// `"text"`, with `"` and `\` escaped. The bytes must not hold CR, LF or NUL.
    Quoted(Vec<u8>),
    /// `{n}` CRLF and the bytes.
    Literal(Vec<u8>),
}

impl Value {
    /// A quoted ASCII or UTF-8 text.
    pub(crate) fn quoted(text: &str) -> Value {
        Value::Quoted(text.as_bytes().to_vec())
    }

    /// A literal text.
    pub(crate) fn literal(bytes: &[u8]) -> Value {
        Value::Literal(bytes.to_vec())
    }
}

/// One `name value` pair of a parameter list. Names are written as they are (they carry `*` for RFC 2231).
#[derive(Clone, Debug)]
pub(crate) struct Param {
    pub(crate) name: String,
    pub(crate) value: Value,
}

impl Param {
    /// A pair with a quoted value.
    pub(crate) fn quoted(name: &str, value: &str) -> Param {
        Param {
            name: name.to_owned(),
            value: Value::quoted(value),
        }
    }
}

/// `("ATTACHMENT" ("FILENAME" "a.pdf"))`.
#[derive(Clone, Debug)]
pub(crate) struct Disposition {
    pub(crate) kind: &'static str,
    pub(crate) params: Vec<Param>,
}

/// The transfer encodings the recipes write, with their wire tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Encoding {
    SevenBit,
    EightBit,
    Binary,
    QuotedPrintable,
    Base64,
    Uuencode,
    /// A token no reader knows.
    Unknown,
}

impl Encoding {
    /// The wire token, upper case.
    pub(crate) fn token(self) -> &'static str {
        match self {
            Encoding::SevenBit => "7BIT",
            Encoding::EightBit => "8BIT",
            Encoding::Binary => "BINARY",
            Encoding::QuotedPrintable => "QUOTED-PRINTABLE",
            Encoding::Base64 => "BASE64",
            Encoding::Uuencode => "UUENCODE",
            Encoding::Unknown => "X-UNKNOWN-ENCODING",
        }
    }
}

/// A leaf part (a `body-type-basic`, `body-type-text` or `body-type-msg`).
#[derive(Clone, Debug)]
pub(crate) struct Leaf {
    pub(crate) media: &'static str,
    pub(crate) sub: &'static str,
    pub(crate) params: Vec<Param>,
    pub(crate) id: Option<String>,
    pub(crate) encoding: Encoding,
    pub(crate) octets: u32,
    /// Lines of a text part.
    pub(crate) lines: Option<u32>,
    pub(crate) disposition: Option<Disposition>,
    /// The envelope and the body of a `message/rfc822` part.
    pub(crate) message: Option<Box<Embedded>>,
}

/// What a `message/rfc822` part holds.
#[derive(Clone, Debug)]
pub(crate) struct Embedded {
    /// The subject of the envelope (quoted).
    pub(crate) subject: String,
    pub(crate) body: Node,
    pub(crate) lines: u32,
}

/// A multipart.
#[derive(Clone, Debug)]
pub(crate) struct Multi {
    pub(crate) parts: Vec<Node>,
    pub(crate) sub: &'static str,
    pub(crate) params: Vec<Param>,
}

/// A node of the structure.
#[derive(Clone, Debug)]
pub(crate) enum Node {
    Leaf(Leaf),
    Multi(Multi),
}

impl Leaf {
    /// A text leaf, `("TEXT" sub ("CHARSET" "UTF-8") NIL NIL "7BIT" octets lines NIL NIL NIL NIL)`.
    pub(crate) fn text(sub: &'static str, octets: u32) -> Leaf {
        Leaf {
            media: "TEXT",
            sub,
            params: vec![Param::quoted("CHARSET", "UTF-8")],
            id: None,
            encoding: Encoding::SevenBit,
            octets,
            lines: Some(octets / 60 + 1),
            disposition: None,
            message: None,
        }
    }

    /// A non-text leaf with no parameter, no disposition and no id.
    pub(crate) fn basic(
        media: &'static str,
        sub: &'static str,
        encoding: Encoding,
        octets: u32,
    ) -> Leaf {
        Leaf {
            media,
            sub,
            params: Vec::new(),
            id: None,
            encoding,
            octets,
            lines: None,
            disposition: None,
            message: None,
        }
    }
}

impl Node {
    /// A multipart node.
    pub(crate) fn multi(sub: &'static str, parts: Vec<Node>) -> Node {
        Node::Multi(Multi {
            parts,
            sub,
            params: vec![Param::quoted("BOUNDARY", BOUNDARY)],
        })
    }
}

/// Appends a quoted string, escaping `"` and `\`.
pub(crate) fn push_quoted(out: &mut Vec<u8>, bytes: &[u8]) {
    out.push(b'"');
    for &b in bytes {
        if b == b'"' || b == b'\\' {
            out.push(b'\\');
        }
        out.push(b);
    }
    out.push(b'"');
}

/// Appends a literal: `{n}` CRLF and the bytes.
pub(crate) fn push_literal(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(format!("{{{}}}\r\n", bytes.len()).as_bytes());
    out.extend_from_slice(bytes);
}

fn push_value(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Quoted(bytes) => push_quoted(out, bytes),
        Value::Literal(bytes) => push_literal(out, bytes),
    }
}

fn push_token(out: &mut Vec<u8>, case: Case, token: &str) {
    push_quoted(out, case.apply(token).as_bytes());
}

fn push_params(out: &mut Vec<u8>, case: Case, params: &[Param]) {
    if params.is_empty() {
        out.extend_from_slice(b"NIL");
        return;
    }
    out.push(b'(');
    for (i, param) in params.iter().enumerate() {
        if i > 0 {
            out.push(b' ');
        }
        push_token(out, case, &param.name);
        out.push(b' ');
        push_value(out, &param.value);
    }
    out.push(b')');
}

fn push_disposition(out: &mut Vec<u8>, case: Case, disposition: Option<&Disposition>) {
    match disposition {
        None => out.extend_from_slice(b"NIL"),
        Some(d) => {
            out.push(b'(');
            push_token(out, case, d.kind);
            out.push(b' ');
            push_params(out, case, &d.params);
            out.push(b')');
        }
    }
}

/// `(date subject from sender reply-to to cc bcc in-reply-to message-id)` with example.com addresses.
fn push_envelope(out: &mut Vec<u8>, subject: &str) {
    const ADDRESS: &str = "((\"Alice\" NIL \"alice\" \"example.com\"))";
    out.extend_from_slice(b"(\"Mon, 07 Feb 1994 21:52:25 -0800\" ");
    push_quoted(out, subject.as_bytes());
    for list in [
        ADDRESS,
        ADDRESS,
        ADDRESS,
        "((\"Bob\" NIL \"bob\" \"example.org\"))",
    ] {
        out.push(b' ');
        out.extend_from_slice(list.as_bytes());
    }
    out.extend_from_slice(b" NIL NIL NIL \"<m1@example.com>\")");
}

/// Writes the value of a node.
pub(crate) fn render(out: &mut Vec<u8>, case: Case, node: &Node) {
    match node {
        Node::Multi(multi) => {
            out.push(b'(');
            for part in &multi.parts {
                render(out, case, part);
            }
            out.push(b' ');
            push_token(out, case, multi.sub);
            out.push(b' ');
            push_params(out, case, &multi.params);
            out.extend_from_slice(b" NIL NIL NIL)");
        }
        Node::Leaf(leaf) => render_leaf(out, case, leaf),
    }
}

fn render_leaf(out: &mut Vec<u8>, case: Case, leaf: &Leaf) {
    out.push(b'(');
    push_token(out, case, leaf.media);
    out.push(b' ');
    push_token(out, case, leaf.sub);
    out.push(b' ');
    push_params(out, case, &leaf.params);
    out.push(b' ');
    match &leaf.id {
        Some(id) => push_quoted(out, id.as_bytes()),
        None => out.extend_from_slice(b"NIL"),
    }
    // The description is always NIL.
    out.extend_from_slice(b" NIL ");
    push_token(out, case, leaf.encoding.token());
    out.extend_from_slice(format!(" {}", leaf.octets).as_bytes());
    if let Some(message) = &leaf.message {
        out.push(b' ');
        push_envelope(out, &message.subject);
        out.push(b' ');
        render(out, case, &message.body);
        out.extend_from_slice(format!(" {}", message.lines).as_bytes());
    } else if let Some(lines) = leaf.lines {
        out.extend_from_slice(format!(" {lines}").as_bytes());
    }
    // md5, disposition, language, location.
    out.extend_from_slice(b" NIL ");
    push_disposition(out, case, leaf.disposition.as_ref());
    out.extend_from_slice(b" NIL NIL)");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(node: &Node, case: Case) -> String {
        let mut out = Vec::new();
        render(&mut out, case, node);
        String::from_utf8_lossy(&out).into_owned()
    }

    #[test]
    fn a_text_leaf_has_the_shape_gmail_answers() {
        let leaf = Leaf::text("PLAIN", 120);
        assert_eq!(
            text(&Node::Leaf(leaf), Case::Upper),
            "(\"TEXT\" \"PLAIN\" (\"CHARSET\" \"UTF-8\") NIL NIL \"7BIT\" 120 3 NIL NIL NIL NIL)"
        );
    }

    #[test]
    fn an_attachment_has_name_disposition_and_filename() {
        let mut leaf = Leaf::basic("APPLICATION", "PDF", Encoding::Base64, 91_234);
        leaf.params = vec![Param::quoted("NAME", "facture.pdf")];
        leaf.disposition = Some(Disposition {
            kind: "ATTACHMENT",
            params: vec![Param::quoted("FILENAME", "facture.pdf")],
        });
        assert_eq!(
            text(&Node::Leaf(leaf), Case::Upper),
            "(\"APPLICATION\" \"PDF\" (\"NAME\" \"facture.pdf\") NIL NIL \"BASE64\" 91234 NIL (\"ATTACHMENT\" (\"FILENAME\" \"facture.pdf\")) NIL NIL)"
        );
    }

    #[test]
    fn a_multipart_ends_with_its_subtype_and_extension_data() {
        let node = Node::multi(
            "MIXED",
            vec![Node::Leaf(Leaf::basic("A", "B", Encoding::SevenBit, 1))],
        );
        assert_eq!(
            text(&node, Case::Lower),
            "((\"a\" \"b\" NIL NIL NIL \"7bit\" 1 NIL NIL NIL NIL) \"mixed\" (\"boundary\" \"0000000000009d3a1c06189f2b4e\") NIL NIL NIL)"
        );
        assert!(text(&node, Case::Title).contains("\"Mixed\""));
    }

    #[test]
    fn strings_escape_quotes_and_literals_count_bytes() {
        let mut out = Vec::new();
        push_quoted(&mut out, b"a\"b\\c");
        assert_eq!(out, b"\"a\\\"b\\\\c\"");
        let mut out = Vec::new();
        push_literal(&mut out, "caf\u{e9}".as_bytes());
        assert_eq!(out, "{5}\r\ncaf\u{e9}".as_bytes());
    }

    #[test]
    fn a_message_part_holds_an_envelope_a_body_and_a_line_count() {
        let mut leaf = Leaf::basic("MESSAGE", "RFC822", Encoding::SevenBit, 500);
        leaf.message = Some(Box::new(Embedded {
            subject: "Fwd: hi".to_owned(),
            body: Node::Leaf(Leaf::text("PLAIN", 10)),
            lines: 12,
        }));
        let rendered = text(&Node::Leaf(leaf), Case::Upper);
        assert!(
            rendered.starts_with("(\"MESSAGE\" \"RFC822\" NIL NIL NIL \"7BIT\" 500 (\"Mon, 07")
        );
        assert!(rendered.contains("\"Fwd: hi\""));
        assert!(rendered.ends_with(" 12 NIL NIL NIL NIL)"));
    }
}
