//! `whosmailing-headers`: robust parsing of the few RFC 5322 header fields WhosMailing
//! needs (`From`, `To`, `Date`), normalization of addresses and hosts, and
//! registrable-domain extraction from the Public Suffix List.
//!
//! Pure and wasm-compatible. See `docs/specs/01-core-model.md` §4.
//!
//! Every public function accepts arbitrary bytes and never panics: invalid
//! UTF-8, unknown charsets, truncated encoded words and very large values all
//! degrade to "fewer results" instead of errors.
//!
//! ```
//! use whosmailing_headers::{first_address, registrable_domain, split_header_block};
//!
//! let block = b"From: =?UTF-8?B?w4lsb2RpZQ==?= <Elodie@News.Example.CO.UK>\r\nDate: x\r\n\r\n";
//! let fields = split_header_block(block);
//! let from = first_address(fields.from.unwrap_or_default()).unwrap();
//! assert_eq!(from.name, "Élodie");
//! assert_eq!(from.addr(), "elodie@news.example.co.uk");
//! assert_eq!(from.registrable(), "example.co.uk");
//! assert_eq!(registrable_domain("notifications.apple.com"), "apple.com");
//! ```
//!
//! Cargo features:
//! - `serde` (off by default): `Serialize`/`Deserialize` on [`Address`].

mod address;
mod block;
mod cf_table;
mod date;
mod domain;
mod salvage;
pub mod sanitize;
mod spoof;

use std::borrow::Cow;

pub use address::{MAX_ADDRESSES, first_address, parse_address_list};
pub use block::split_header_block;
pub use date::parse_date;
pub use domain::{IPV6_LITERAL_HOST, canonical_host, display_host, registrable_domain};
pub use sanitize::is_invisible_or_control;
pub use spoof::{is_suspicious_host, name_impersonates_address};

/// Longest header value (in bytes) the parsers look at. A longer value is
/// truncated, at a UTF-8 character boundary, before `mail-parser` sees it
/// ([`parse_address_list`], [`first_address`]) and in the values returned by
/// [`split_header_block`], so one hostile multi-megabyte `To:` field cannot
/// make the cost of a message grow without bound.
pub const MAX_HEADER_BYTES: usize = 64 * 1024;

/// The first [`MAX_HEADER_BYTES`] bytes of `value`, cut so that it never ends
/// inside a UTF-8 multi-byte sequence (a cut that would leave a partial
/// sequence moves back to the start of that sequence; at most 3 bytes). Input
/// that is not UTF-8 is cut at the same offset, minus at most 3 bytes.
pub(crate) fn cap_header(value: &[u8]) -> &[u8] {
    if value.len() <= MAX_HEADER_BYTES {
        return value;
    }
    let mut end = MAX_HEADER_BYTES;
    // `value[end]` is the first dropped byte: a continuation byte (10xxxxxx)
    // means the cut would split a sequence.
    for _ in 0..3 {
        if value.get(end).is_some_and(|b| b & 0xC0 == 0x80) {
            end -= 1;
        } else {
            break;
        }
    }
    value.get(..end).unwrap_or(value)
}

/// A normalized mailbox address.
///
/// `local` and `domain` are lowercased; `domain` is the full host (subdomains
/// included, trailing dot removed, IPv4 literals such as `[192.168.0.1]` kept
/// verbatim; every bare IPv6 literal `[IPv6:...]` becomes the fixed host
/// [`IPV6_LITERAL_HOST`], `[ipv6]`, also for a literal that only exists after decoding; the host
/// `[ipv6]` written by the sender is kept as is). The 320-byte address cap counts the address as
/// returned, so with `[ipv6]` as host, never the literal that was written. `name` is the decoded
/// display name, or `""` when absent or equal to the address (`local@[ipv6]` or the sentinel
/// text a literal in the name became). No field contains a control character (C0, DEL, C1), a bidi
/// control or an invisible character (see [`is_invisible_or_control`]):
/// addresses whose local part or host would are not returned (this includes
/// variation selectors and non-ASCII spaces), and names are cleaned.
/// Mixed-script and look-alike hosts are kept but can be flagged: [`Address::is_suspicious`].
/// `domain` is the canonical ASCII (Punycode) host of [`canonical_host`], so Unicode and `xn--`
/// spellings of one domain share a key; use [`Address::display_domain`] to show it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Address {
    /// Display name: RFC 2047 decoded, bidi controls and invisible characters
    /// removed, whitespace (Unicode spaces included) collapsed, at most 256 chars.
    pub name: String,
    /// Local part (before the last `@`), lowercased.
    pub local: String,
    /// Full host (after the last `@`), lowercased, no trailing dot.
    pub domain: String,
}

impl Address {
    /// `"local@domain"`, or `"local"` when `domain` is empty.
    pub fn addr(&self) -> String {
        if self.domain.is_empty() {
            return self.local.clone();
        }
        let mut out = String::with_capacity(self.local.len() + 1 + self.domain.len());
        out.push_str(&self.local);
        out.push('@');
        out.push_str(&self.domain);
        out
    }

    /// Registrable domain of [`Address::domain`] (see [`registrable_domain`]).
    pub fn registrable(&self) -> &str {
        registrable_domain(&self.domain)
    }

    /// [`Address::domain`] in Unicode form for display (`xn--bcher-kva.de`
    /// shows as `bücher.de`); see [`display_host`]. Check
    /// [`Address::is_suspicious`] first and show `domain` as is when it is `true`.
    pub fn display_domain(&self) -> Cow<'_, str> {
        display_host(&self.domain)
    }

    /// [`Address::registrable`] in Unicode form for display; see
    /// [`Address::display_domain`].
    pub fn display_registrable(&self) -> Cow<'_, str> {
        display_host(self.registrable())
    }

    /// `true` when the host mixes scripts or is written in look-alike letters
    /// (see [`is_suspicious_host`]). Computed on demand: it is not stored, so
    /// `Address` keeps its three fields.
    pub fn is_suspicious(&self) -> bool {
        is_suspicious_host(&self.domain)
    }

    /// `true` when the display name contains an address other than the real
    /// one (see [`name_impersonates_address`]). The name is kept as is.
    pub fn name_impersonates_address(&self) -> bool {
        name_impersonates_address(&self.name, &self.local, &self.domain)
    }
}

/// The values of the `From`, `To` and `Date` fields of a header block, as
/// returned by [`split_header_block`]. Each value is a subslice of the block:
/// the bytes after the colon, folded continuation lines included, with leading
/// and trailing whitespace (and the final line break) trimmed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeaderFields<'a> {
    /// Value of the first `From` field, if any.
    pub from: Option<&'a [u8]>,
    /// Value of the first `To` field, if any.
    pub to: Option<&'a [u8]>,
    /// Value of the first `Date` field, if any.
    pub date: Option<&'a [u8]>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addr_joins_local_and_domain() {
        let a = Address {
            name: String::new(),
            local: "john".into(),
            domain: "mail.example.com".into(),
        };
        assert_eq!(a.addr(), "john@mail.example.com");
        assert_eq!(a.registrable(), "example.com");
    }

    #[test]
    fn addr_without_domain_is_local() {
        let a = Address {
            name: String::new(),
            local: "postmaster".into(),
            domain: String::new(),
        };
        assert_eq!(a.addr(), "postmaster");
        assert_eq!(a.registrable(), "");
    }
}
