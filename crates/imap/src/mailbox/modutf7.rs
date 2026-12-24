//! Modified UTF-7 (RFC 3501 section 5.1.3), the encoding of mailbox names on the wire. The decoder is used by the
//! crate; the encoder is test support.
//!
//! `&` starts a shifted run of UTF-16BE code units written in base64 with `,` instead of `/` and no padding, and
//! `-` ends it; `&-` is a literal `&`; printable ASCII (0x20 to 0x7E) stands for itself. The decoder is strict and
//! total: any input that is not valid modified UTF-7 gives `None`, never a panic, and it never allocates more than
//! twice the input length. The encoder is the canonical form (one shifted run per stretch of non-ASCII characters),
//! so `decode(encode(s)) == Some(s)` for every string without a control character.

/// The base64 alphabet of modified UTF-7: `A-Z a-z 0-9 + ,`.
#[cfg(test)]
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+,";
/// First printable ASCII byte.
const PRINTABLE_FIRST: u8 = 0x20;
/// Last printable ASCII byte.
const PRINTABLE_LAST: u8 = 0x7E;
/// Bits carried by one base64 character.
const BITS_PER_CHAR: u32 = 6;
/// Bits in one UTF-16 code unit.
const UNIT_BITS: u32 = 16;

/// The value (0 to 63) of a modified base64 character.
fn value_of(c: u8) -> Option<u32> {
    match c {
        b'A'..=b'Z' => Some(u32::from(c - b'A')),
        b'a'..=b'z' => Some(u32::from(c - b'a') + 26),
        b'0'..=b'9' => Some(u32::from(c - b'0') + 52),
        b'+' => Some(62),
        b',' => Some(63),
        _ => None,
    }
}

/// Decodes a wire mailbox name into UTF-8.
///
/// Input: the wire text. Output: the decoded name, or `None` when the text is not valid modified UTF-7: a byte
/// outside printable ASCII, a `&` run that is empty (other than `&-`), unterminated, has a character outside the
/// alphabet, an odd number of bytes, an unpaired surrogate, or non-zero padding bits.
pub(crate) fn decode(wire: &str) -> Option<String> {
    let bytes = wire.as_bytes();
    let mut out = String::with_capacity(wire.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if !(PRINTABLE_FIRST..=PRINTABLE_LAST).contains(&b) {
            return None;
        }
        if b != b'&' {
            out.push(char::from(b));
            i += 1;
            continue;
        }
        let rest = bytes.get(i + 1..)?;
        let end = rest.iter().position(|&c| c == b'-')?;
        let run = rest.get(..end)?;
        if run.is_empty() {
            out.push('&');
        } else {
            decode_run(run, &mut out)?;
        }
        i += end + 2;
    }
    Some(out)
}

/// Decodes the base64 characters of one shifted run into `out`.
fn decode_run(run: &[u8], out: &mut String) -> Option<()> {
    let mut units: Vec<u16> = Vec::with_capacity(run.len() * 3 / 8 + 1);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for &c in run {
        acc = (acc << BITS_PER_CHAR) | value_of(c)?;
        bits += BITS_PER_CHAR;
        if bits >= UNIT_BITS {
            bits -= UNIT_BITS;
            units.push(u16::try_from((acc >> bits) & 0xFFFF).ok()?);
            acc &= (1 << bits) - 1;
        }
    }
    // Leftover bits are padding: fewer than a character's worth and all zero.
    if bits >= BITS_PER_CHAR || acc != 0 {
        return None;
    }
    for decoded in char::decode_utf16(units) {
        out.push(decoded.ok()?);
    }
    Some(())
}

/// Encodes a UTF-8 name as canonical modified UTF-7. Test support: the session never builds a name, it only
/// sends names it received.
#[cfg(test)]
///
/// Input: any string. Output: ASCII text where printable ASCII is kept (`&` becomes `&-`) and every other stretch
/// is one shifted run. Characters below 0x20 and DEL are shifted too, so the output is always printable ASCII.
pub(crate) fn encode(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut pending: Vec<u16> = Vec::new();
    for c in name.chars() {
        let printable =
            u8::try_from(c).is_ok_and(|b| (PRINTABLE_FIRST..=PRINTABLE_LAST).contains(&b));
        if printable {
            flush_run(&mut pending, &mut out);
            if c == '&' {
                out.push_str("&-");
            } else {
                out.push(c);
            }
        } else {
            let mut buf = [0_u16; 2];
            pending.extend_from_slice(c.encode_utf16(&mut buf));
        }
    }
    flush_run(&mut pending, &mut out);
    out
}

/// Writes the pending UTF-16 units as one `&...-` run and empties the buffer.
#[cfg(test)]
fn flush_run(pending: &mut Vec<u16>, out: &mut String) {
    if pending.is_empty() {
        return;
    }
    out.push('&');
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for unit in pending.drain(..) {
        acc = (acc << UNIT_BITS) | u32::from(unit);
        bits += UNIT_BITS;
        while bits >= BITS_PER_CHAR {
            bits -= BITS_PER_CHAR;
            push_char(out, (acc >> bits) & 0x3F);
            acc &= (1 << bits) - 1;
        }
    }
    if bits > 0 {
        push_char(out, (acc << (BITS_PER_CHAR - bits)) & 0x3F);
    }
    out.push('-');
}

/// Appends the base64 character of `value` (0 to 63).
#[cfg(test)]
fn push_char(out: &mut String, value: u32) {
    let c = usize::try_from(value)
        .ok()
        .and_then(|i| ALPHABET.get(i))
        .copied()
        .map_or('A', char::from);
    out.push(c);
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn rfc_examples_decode() {
        assert_eq!(
            decode("~peter/mail/&U,BTFw-/&ZeVnLIqe-").unwrap(),
            "~peter/mail/台北/日本語"
        );
        assert_eq!(decode("&Jjo-!").unwrap(), "\u{263A}!");
        assert_eq!(decode("Messages envoy&AOk-s").unwrap(), "Messages envoyés");
        assert_eq!(decode("[Gmail]/Corbeille").unwrap(), "[Gmail]/Corbeille");
        assert_eq!(decode("A &- B").unwrap(), "A & B");
    }

    #[test]
    fn supplementary_planes_use_surrogate_pairs() {
        let name = "x\u{1F4EC}y";
        let wire = encode(name);
        assert!(wire.is_ascii());
        assert_eq!(decode(&wire).unwrap(), name);
    }

    #[test]
    fn encode_is_canonical_for_the_known_cases() {
        assert_eq!(encode("Messages envoyés"), "Messages envoy&AOk-s");
        assert_eq!(encode("A & B"), "A &- B");
        assert_eq!(encode("台北"), "&U,BTFw-");
        assert_eq!(encode(""), "");
    }

    #[test]
    fn invalid_input_is_rejected() {
        for bad in [
            "&",         // unterminated
            "&AOk",      // unterminated run
            "&A-",       // not a whole unit (6 bits, non-zero)
            "&AO-",      // 12 bits: not a whole unit
            "&AOl-",     // trailing padding bits are not zero
            "&2D0-",     // lone high surrogate (D83D)
            "&3D0-",     // lone low surrogate (DC3D)
            "&A!k-",     // character outside the alphabet
            "caf\u{e9}", // raw non-ASCII
            "tab\there", // control character
            "nul\0x",
            "a\u{7f}b",
        ] {
            assert_eq!(decode(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn decoding_never_panics_on_odd_shapes() {
        for s in ["&&&&", "&-&-&-", "-", "&-&", "&AAAA-&", "&\u{e9}-", "&AA-"] {
            let _ = decode(s);
        }
    }

    proptest! {
        #[test]
        fn encode_then_decode_round_trips(s in "\\PC{0,40}") {
            let wire = encode(&s);
            prop_assert!(wire.bytes().all(|b| (PRINTABLE_FIRST..=PRINTABLE_LAST).contains(&b)));
            prop_assert_eq!(decode(&wire), Some(s));
        }

        #[test]
        fn control_characters_round_trip_too(s in "[\\x00-\\x1f\\x7f a-z&]{0,20}") {
            prop_assert_eq!(decode(&encode(&s)), Some(s));
        }

        #[test]
        fn decode_never_panics_and_output_re_encodes(s in "\\PC{0,60}") {
            if let Some(name) = decode(&s) {
                // Whatever decodes is a real string whose canonical form decodes back to it.
                prop_assert_eq!(decode(&encode(&name)), Some(name));
            }
        }

        #[test]
        fn decode_never_panics_on_ascii_noise(s in "[&\\-A-Za-z0-9+,/ ]{0,60}") {
            let _ = decode(&s);
        }
    }
}
