//! Accounts, mailboxes and the deterministic message generator of the fake.
//!
//! Mailbox sets follow what Gmail returns for `LIST "" "*"` (spec 03 section 11.2): the localized `[Gmail]`
//! folder, SPECIAL-USE attributes in every locale, nested user labels. Step 3 only reads counters; the message
//! generator (`generate_message`, `generate_with`) feeds the `UID FETCH` of step 4 (spec 04 section 12).

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use sha2::{Digest, Sha256};

use crate::config::{BASE_UID_VALIDITY, FakeMailbox, Locale, Profile};
use crate::layout::MessageMix;
use crate::structure::{self, ExpectedPart, StructureRecipe};
use base64::engine::general_purpose::STANDARD;

/// The hierarchy delimiter of Gmail.
pub(crate) const DELIMITER: char = '/';
/// Most characters of a `LIST` pattern the fake matches.
pub(crate) const MAX_PATTERN_CHARS: usize = 1024;
/// Base of the flat user labels of `Profile::Many`.
const LABEL_PREFIX: &str = "Label ";

/// The Gmail mailbox set of a locale and profile.
///
/// Input: the locale of the `[Gmail]` names and the profile. Output: the mailboxes in the order Gmail lists
/// them (INBOX, `[Gmail]`, its children, then user labels). Counters are small and consistent
/// (`UIDNEXT = n + 1`).
pub fn gmail_mailboxes(locale: Locale, profile: Profile) -> Vec<FakeMailbox> {
    let (all, drafts, important, sent, spam, starred, trash) = match locale {
        Locale::En => (
            "All Mail",
            "Drafts",
            "Important",
            "Sent Mail",
            "Spam",
            "Starred",
            "Trash",
        ),
        Locale::Fr => (
            "Tous les messages",
            "Brouillons",
            "Important",
            "Messages envoy\u{e9}s",
            "Spam",
            "Favoris",
            "Corbeille",
        ),
    };
    let gmail = |leaf: &str| format!("[Gmail]/{leaf}");
    let mut boxes = vec![
        FakeMailbox::new("INBOX").with_messages(12),
        FakeMailbox::new("[Gmail]").with_attributes(&["\\HasChildren", "\\Noselect"]),
    ];
    if profile != Profile::HiddenAll {
        boxes.push(
            FakeMailbox::new(gmail(all))
                .with_attributes(&["\\All", "\\HasNoChildren"])
                .with_messages(40),
        );
    }
    boxes.extend([
        FakeMailbox::new(gmail(drafts))
            .with_attributes(&["\\Drafts", "\\HasNoChildren"])
            .with_messages(1),
        FakeMailbox::new(gmail(important))
            .with_attributes(&["\\HasNoChildren", "\\Important"])
            .with_messages(6),
        FakeMailbox::new(gmail(sent))
            .with_attributes(&["\\HasNoChildren", "\\Sent"])
            .with_messages(9),
        FakeMailbox::new(gmail(spam))
            .with_attributes(&["\\HasNoChildren", "\\Junk"])
            .with_messages(2),
        FakeMailbox::new(gmail(starred))
            .with_attributes(&["\\Flagged", "\\HasNoChildren"])
            .with_messages(3),
    ]);
    if profile != Profile::HiddenTrash {
        boxes.push(
            FakeMailbox::new(gmail(trash))
                .with_attributes(&["\\HasNoChildren", "\\Trash"])
                .with_messages(4),
        );
    }
    match profile {
        Profile::Standard | Profile::HiddenAll | Profile::HiddenTrash => {}
        Profile::Nested => boxes.extend(nested_labels()),
        Profile::Many(count) => {
            boxes.extend(
                (0..count).map(|i| {
                    FakeMailbox::new(format!("{LABEL_PREFIX}{i:05}")).with_messages(i % 7)
                }),
            );
        }
    }
    for (i, mailbox) in boxes.iter_mut().enumerate() {
        let offset = u32::try_from(i).unwrap_or(u32::MAX);
        mailbox.uid_validity = BASE_UID_VALIDITY.saturating_add(offset);
    }
    boxes
}

/// User labels with nesting, accents, `&`, CJK and an astral character (surrogate pair in UTF-16).
fn nested_labels() -> Vec<FakeMailbox> {
    let has_children = ["\\HasChildren"];
    vec![
        FakeMailbox::new("Work")
            .with_attributes(&has_children)
            .with_messages(5),
        FakeMailbox::new("Work/Clients")
            .with_attributes(&has_children)
            .with_messages(3),
        FakeMailbox::new("Work/Clients/Acme").with_messages(2),
        FakeMailbox::new("Factures")
            .with_attributes(&has_children)
            .with_messages(1),
        FakeMailbox::new("Factures/\u{c9}lectricit\u{e9} & Gaz").with_messages(4),
        FakeMailbox::new("Voyages")
            .with_attributes(&has_children)
            .with_messages(1),
        FakeMailbox::new("Voyages/\u{65e5}\u{672c}").with_messages(2),
        FakeMailbox::new("Humour/\u{1f600}").with_messages(1),
    ]
}

/// The name of a mailbox on the wire: `wire_name` when set, else the modified UTF-7 form of `name`.
pub(crate) fn wire_name(mailbox: &FakeMailbox) -> String {
    match &mailbox.wire_name {
        Some(raw) => raw.clone(),
        None => modified_utf7_encode(&mailbox.name),
    }
}

/// Encodes a name in modified UTF-7 (RFC 3501 section 5.1.3): printable ASCII stays, `&` becomes `&-`,
/// every other run becomes `&` + base64 of its UTF-16BE bytes (`/` written `,`, no padding) + `-`.
pub(crate) fn modified_utf7_encode(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut run: Vec<u16> = Vec::new();
    let flush = |run: &mut Vec<u16>, out: &mut String| {
        if run.is_empty() {
            return;
        }
        let bytes: Vec<u8> = run.iter().flat_map(|u| u.to_be_bytes()).collect();
        out.push('&');
        out.push_str(&STANDARD_NO_PAD.encode(bytes).replace('/', ","));
        out.push('-');
        run.clear();
    };
    for c in name.chars() {
        if (' '..='~').contains(&c) {
            flush(&mut run, &mut out);
            if c == '&' {
                out.push_str("&-");
            } else {
                out.push(c);
            }
        } else {
            let mut units = [0u16; 2];
            run.extend_from_slice(c.encode_utf16(&mut units));
        }
    }
    flush(&mut run, &mut out);
    out
}

/// Whether a mailbox name matches an IMAP `LIST` pattern: `*` matches anything, `%` anything but the
/// delimiter. Both are compared on the wire form. Linear in the product of the lengths, never recursive.
pub(crate) fn list_pattern_matches(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().take(MAX_PATTERN_CHARS).collect();
    let name: Vec<char> = name.chars().collect();
    // reachable[j]: the first `i` pattern characters can produce the first `j` name characters.
    let mut reachable = vec![false; name.len() + 1];
    if let Some(first) = reachable.first_mut() {
        *first = true;
    }
    for &p in &pattern {
        let mut next = vec![false; name.len() + 1];
        let mut carry = false;
        for j in 0..=name.len() {
            let here = reachable.get(j).copied().unwrap_or(false);
            let previous = j
                .checked_sub(1)
                .and_then(|k| reachable.get(k).copied())
                .unwrap_or(false);
            let value = match p {
                '*' => {
                    carry = carry || here;
                    carry
                }
                '%' => {
                    // `%` consumes any run without the delimiter: carry resets after a delimiter.
                    let ate_delimiter = j
                        .checked_sub(1)
                        .and_then(|k| name.get(k))
                        .is_some_and(|c| *c == DELIMITER);
                    carry = (carry && !ate_delimiter) || here;
                    carry
                }
                literal => {
                    previous
                        && j.checked_sub(1)
                            .and_then(|k| name.get(k))
                            .is_some_and(|c| *c == literal)
                }
            };
            if let Some(slot) = next.get_mut(j) {
                *slot = value;
            }
        }
        reachable = next;
    }
    reachable.last().copied().unwrap_or(false)
}

/// How a hostile message is broken (`MessageMix::hostile_percent`). The breakage hits the header that names the
/// party (`From`, or `To` for a sent message), except `HugeTo` and `NoDate`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum HostileKind {
    /// The display name is an RFC 2047 encoded word (base64 or Q); the address is plain.
    Rfc2047,
    /// The `To` header is about 64 KiB: the first address, then bulk recipients, folded.
    HugeTo,
    /// The display name holds bytes that are not UTF-8.
    BadUtf8,
    /// The host is a `[IPv6:...]` literal; `expected_party` holds the `[ipv6]` sentinel host of the headers crate.
    Ipv6Host,
    /// The display name holds bidirectional control characters (U+202E, U+202C).
    Bidi,
    /// The header that names the party is missing: `expected_party` is `None`.
    NoParty,
    /// The `Date` header is missing.
    NoDate,
}

impl HostileKind {
    /// Every kind, in the order the generator picks them.
    pub const ALL: [HostileKind; 7] = [
        HostileKind::Rfc2047,
        HostileKind::HugeTo,
        HostileKind::BadUtf8,
        HostileKind::Ipv6Host,
        HostileKind::Bidi,
        HostileKind::NoParty,
        HostileKind::NoDate,
    ];
}

/// A generated message: the data `UID FETCH` serves. Deterministic in the seed, the mailbox key, the mix and
/// the UID. Doubles as the ground truth of a scan test: what the database must hold after a scan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedMessage {
    /// The UID.
    pub uid: u32,
    /// Flags: `\Seen` unless unread, plus `\Answered`, `\Flagged`, `\Draft`.
    pub flags: Vec<&'static str>,
    /// Gmail labels (`X-GM-LABELS`), decoded: system labels with their backslash (`\Inbox`, `\Sent`,
    /// `\Important`, `\Starred`, `\Draft`) first, then user labels. The wire form is modified UTF-7.
    pub labels: Vec<String>,
    /// `X-GM-MSGID` (unique per UID).
    pub gm_msgid: u64,
    /// `X-GM-THRID` (four consecutive UIDs share a thread).
    pub gm_thrid: u64,
    /// `RFC822.SIZE`.
    pub size: u32,
    /// `INTERNALDATE` as Unix seconds (UTC, 2020 to 2025).
    pub internal_date: u64,
    /// The zone `INTERNALDATE` is written in, minutes east of UTC.
    pub zone_minutes: i16,
    /// The header block (`From`, `To`, `Date`, CRLF-terminated lines and a final blank line), bytes: a hostile
    /// message may hold bytes that are not UTF-8.
    pub header: Vec<u8>,
    /// The lowercase address the scan must store as the party of this message (the first `To` address of a
    /// sent message, else the first `From` address), as the headers crate reports it: an `[IPv6:...]` host is
    /// the sentinel host `[ipv6]`. `None` when the header is missing.
    pub expected_party: Option<String>,
    /// The registrable domain of `expected_party`, assuming the Public Suffix List treats `.test` by its default
    /// rule (the last two labels); `[ipv6]` for an IPv6 host. `None` when `expected_party` is.
    pub expected_registrable: Option<String>,
    /// How the message was broken, `None` for a regular one.
    pub hostile: Option<HostileKind>,
    /// The wire text of the `BODYSTRUCTURE` value, literals included (spec 06 section 13): what follows
    /// `BODYSTRUCTURE ` in the response. A hostile recipe may hold more than one value or items of its own.
    pub structure: Vec<u8>,
    /// Every part a correct reader counts as an attachment, in the order of the structure. Empty for a hostile
    /// recipe, except the readable ones (`StructureRecipe::NameLiteral`, `SaturatedOctets`).
    pub expected_parts: Vec<ExpectedPart>,
    /// Whether a correct reader must report the structure unreadable (a bound of spec 06 section 6.4 is
    /// exceeded or the grammar is broken): the row is then scanned and empty.
    pub expected_unreadable: bool,
    /// The recipe the structure was drawn from.
    pub structure_recipe: StructureRecipe,
    /// The decoded bytes the attachments really hold, before the error of the size formula (base64 lines of 76
    /// characters: under 1 % from `sum(expected_parts.decoded_bytes)`; 72 and 64: about 0.5 % more).
    pub true_attachment_bytes: u64,
}

impl GeneratedMessage {
    /// The same message without its structure: what the header path reads (no allocation for a structure it
    /// does not serve). `structure_recipe` is `StructureRecipe::Unavailable`.
    pub(crate) fn headers_only(&self) -> GeneratedMessage {
        GeneratedMessage {
            uid: self.uid,
            flags: self.flags.clone(),
            labels: self.labels.clone(),
            gm_msgid: self.gm_msgid,
            gm_thrid: self.gm_thrid,
            size: self.size,
            internal_date: self.internal_date,
            zone_minutes: self.zone_minutes,
            header: self.header.clone(),
            expected_party: self.expected_party.clone(),
            expected_registrable: self.expected_registrable.clone(),
            hostile: self.hostile,
            structure: Vec::new(),
            expected_parts: Vec::new(),
            expected_unreadable: false,
            structure_recipe: StructureRecipe::Unavailable,
            true_attachment_bytes: 0,
        }
    }

    /// Whether the message carries the `\Sent` label.
    pub fn is_sent(&self) -> bool {
        self.labels.iter().any(|l| l == "\\Sent")
    }

    /// Whether the message lacks the `\Seen` flag.
    pub fn is_unread(&self) -> bool {
        !self.flags.contains(&"\\Seen")
    }

    /// The UTC day of `INTERNALDATE`, in days since 1970-01-01.
    pub fn utc_day(&self) -> u64 {
        self.internal_date / SECS_PER_DAY
    }
}

const SECS_PER_DAY: u64 = 86_400;
/// Seconds from 2020-01-01 to 2026-01-01 (the span of generated dates).
const DATE_SPAN_SECS: u64 = 6 * 365 * SECS_PER_DAY;
/// Unix time of 2020-01-01T00:00:00Z.
const DATE_BASE: u64 = 1_577_836_800;
/// Smallest and span of generated sizes, in bytes.
const SIZE_MIN: u32 = 800;
const SIZE_SPAN: u32 = 2_000_000;
/// Zones `INTERNALDATE` is written in, minutes east of UTC.
const ZONES: [i16; 6] = [0, 60, 120, -300, 330, -480];
/// Largest lag of the `Date` header behind `INTERNALDATE`, in seconds.
const DATE_LAG_SECS: u64 = 7_200;
/// Size of the `To` value of `HostileKind::HugeTo`.
pub(crate) const HUGE_TO_BYTES: usize = 64 * 1024;
/// The address the fake mailbox belongs to (the `To` of received mail, the `From` of sent mail).
const OWNER: &str = "a@gmail.com";
/// User labels, decoded: accents, `&`, CJK, an astral character, nesting, a space.
const USER_LABELS: [&str; 12] = [
    "Work",
    "Factures",
    "Voyages/Japon",
    "\u{c9}lectricit\u{e9} & Gaz",
    "\u{65e5}\u{672c}\u{8a9e}",
    "Famille",
    "Newsletters",
    "Bons plans",
    "Humour/\u{1f600}",
    "Re\u{e7}us",
    "Projets/2026",
    "Banque",
];
/// The mailbox key the scan layout generates with.
pub(crate) const SCAN_KEY: &str = "[Gmail]/All Mail";

/// splitmix64: a tiny deterministic stream.
#[derive(Clone, Debug)]
pub(crate) struct SplitMix(pub(crate) u64);

impl SplitMix {
    /// The next 64 bits.
    pub(crate) fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A value in `0..n` (`n` of 0 is treated as 1).
    pub(crate) fn below(&mut self, n: u64) -> u64 {
        let wide = u128::from(self.next_u64()) * u128::from(n.max(1));
        u64::try_from(wide >> 64).unwrap_or(0)
    }
}

/// Generates message `uid` of a mailbox with the default mix. Input: the seed, the mailbox name, the UID.
/// Output: the message.
pub fn generate_message(seed: u64, mailbox: &str, uid: u32) -> GeneratedMessage {
    generate_with(seed, mailbox, &MessageMix::default(), uid)
}

/// Generates message `uid` with an explicit mix (the Rich mode of the scan layout).
pub fn generate_with(seed: u64, key: &str, mix: &MessageMix, uid: u32) -> GeneratedMessage {
    generate_inner(seed, key, mix, uid, true)
}

/// Generates message `uid` without its structure (the header path never serves it, and a hostile structure can
/// weigh a megabyte). Everything else equals `generate_with`.
pub(crate) fn generate_headers(
    seed: u64,
    key: &str,
    mix: &MessageMix,
    uid: u32,
) -> GeneratedMessage {
    generate_inner(seed, key, mix, uid, false)
}

/// Mixed into the stream of the structure so that it shares no draw with the headers.
const STRUCTURE_SALT: u64 = 0x5eed_b0d7_57c7_0001;

fn generate_inner(
    seed: u64,
    key: &str,
    mix: &MessageMix,
    uid: u32,
    with_structure: bool,
) -> GeneratedMessage {
    let mut hasher = Sha256::new();
    hasher.update(seed.to_le_bytes());
    hasher.update(key.as_bytes());
    hasher.update(uid.to_le_bytes());
    let digest: [u8; 32] = hasher.finalize().into();
    let word = |i: usize| -> u64 {
        let mut bytes = [0u8; 8];
        for (slot, byte) in bytes.iter_mut().zip(digest.iter().skip(i * 8)) {
            *slot = *byte;
        }
        u64::from_le_bytes(bytes)
    };
    let mut rng = SplitMix(word(0) ^ word(1).rotate_left(17) ^ word(2).rotate_left(31) ^ word(3));
    let mut structure_rng = SplitMix(
        word(0).rotate_right(9)
            ^ word(1)
            ^ word(2).rotate_left(23)
            ^ word(3).rotate_right(41)
            ^ STRUCTURE_SALT,
    );
    // Every draw happens in a fixed order, whatever the branches below do.
    let mut roll = |n: u64| rng.below(n);
    let sent = roll(100) < u64::from(mix.sent_percent);
    let unread_roll = roll(100);
    let date = DATE_BASE + roll(DATE_SPAN_SECS);
    let size_roll = roll(u64::from(SIZE_SPAN));
    let zone = ZONES
        .get(usize::try_from(roll(ZONES.len() as u64)).unwrap_or(0))
        .copied()
        .unwrap_or(0);
    let inbox = roll(4) != 0;
    let important = roll(6) == 0;
    let flagged = roll(20) == 0;
    let answered = roll(20) == 0;
    let draft_roll = roll(100);
    let (sender_a, sender_b) = (roll(2000), roll(2000));
    let (host_a, host_b) = (roll(64), roll(64));
    let subdomain = roll(4) == 0;
    let recipient = roll(500);
    let label_count = roll(u64::from(mix.max_labels) + 1);
    let label_start = roll(USER_LABELS.len() as u64);
    let lag = roll(DATE_LAG_SECS);
    let hostile_roll = roll(100);
    let hostile_pick = roll(HostileKind::ALL.len() as u64);
    let id_noise = roll(1 << 20);
    let hostile = (hostile_roll < u64::from(mix.hostile_percent))
        .then(|| {
            HostileKind::ALL
                .get(usize::try_from(hostile_pick).unwrap_or(0))
                .copied()
        })
        .flatten();

    let draft = !sent && draft_roll == 0;
    let unread = !sent && !draft && unread_roll < u64::from(mix.unread_percent);
    let mut flags: Vec<&'static str> = Vec::new();
    if !unread {
        flags.push("\\Seen");
    }
    if answered && !sent {
        flags.push("\\Answered");
    }
    if flagged {
        flags.push("\\Flagged");
    }
    if draft {
        flags.push("\\Draft");
    }
    let mut labels: Vec<String> = Vec::new();
    if sent {
        labels.push("\\Sent".to_owned());
    } else if inbox && !draft {
        labels.push("\\Inbox".to_owned());
    }
    if important {
        labels.push("\\Important".to_owned());
    }
    if flagged {
        labels.push("\\Starred".to_owned());
    }
    if draft {
        labels.push("\\Draft".to_owned());
    }
    for k in 0..usize::try_from(label_count).unwrap_or(0) {
        let index = (usize::try_from(label_start).unwrap_or(0) + k) % USER_LABELS.len();
        if let Some(name) = USER_LABELS.get(index) {
            labels.push((*name).to_owned());
        }
    }

    // The party header: `From` of a received message, `To` of a sent one.
    let n = sender_a.min(sender_b);
    let h = host_a.min(host_b);
    let registrable = format!("dom{h}.test");
    let domain = if subdomain {
        format!("news.{registrable}")
    } else {
        registrable.clone()
    };
    let (local, name) = if sent {
        (format!("rcpt{recipient}"), format!("Recipient {recipient}"))
    } else {
        (format!("sender{n}"), format!("Sender {n}"))
    };
    let address = format!("{local}@{domain}");
    let plain = format!("{name} <{address}>").into_bytes();
    let (party_value, expected_party, expected_registrable): (
        Option<Vec<u8>>,
        Option<String>,
        Option<String>,
    ) = match hostile {
        Some(HostileKind::Rfc2047) => {
            let word_text = if uid.is_multiple_of(2) {
                format!(
                    "=?UTF-8?B?{}?=",
                    STANDARD.encode(format!("S\u{e9}nder \u{dc}ber {n}"))
                )
            } else {
                format!("=?UTF-8?Q?S=C3=A9nder_{n}?=")
            };
            (
                Some(format!("{word_text} <{address}>").into_bytes()),
                Some(address),
                Some(registrable),
            )
        }
        Some(HostileKind::BadUtf8) => {
            let mut value = b"\"Bad \xff\xfe name\" <".to_vec();
            value.extend_from_slice(address.as_bytes());
            value.push(b'>');
            (Some(value), Some(address), Some(registrable))
        }
        Some(HostileKind::Ipv6Host) => {
            let value = format!("{name} <user{n}@[IPv6:2001:db8::{n:x}]>").into_bytes();
            (
                Some(value),
                Some(format!("user{n}@[ipv6]")),
                Some("[ipv6]".to_owned()),
            )
        }
        Some(HostileKind::Bidi) => (
            Some(format!("\"\u{202e}{name}\u{202c} \u{2067}x\u{2069}\" <{address}>").into_bytes()),
            Some(address),
            Some(registrable),
        ),
        Some(HostileKind::NoParty) => (None, None, None),
        Some(HostileKind::HugeTo) | Some(HostileKind::NoDate) | None => {
            (Some(plain), Some(address), Some(registrable))
        }
    };
    let (mut from_value, mut to_value) = if sent {
        (Some(format!("Me <{OWNER}>").into_bytes()), party_value)
    } else {
        (party_value, Some(OWNER.as_bytes().to_vec()))
    };
    if hostile == Some(HostileKind::HugeTo) {
        let value = to_value.get_or_insert_with(Vec::new);
        let mut i = 0u32;
        while value.len() < HUGE_TO_BYTES {
            value.extend_from_slice(format!(",\r\n\tbulk{i}@bulk.test").as_bytes());
            i += 1;
        }
        value.truncate(HUGE_TO_BYTES);
    }
    let date_value = (hostile != Some(HostileKind::NoDate))
        .then(|| rfc5322_date(date.saturating_sub(lag), zone).into_bytes());
    let mut header = Vec::new();
    let mut put = |name: &str, value: Option<Vec<u8>>| {
        if let Some(value) = value {
            header.extend_from_slice(name.as_bytes());
            header.extend_from_slice(b": ");
            header.extend_from_slice(&value);
            header.extend_from_slice(b"\r\n");
        }
    };
    match uid % 3 {
        0 => {
            put("From", from_value.take());
            put("To", to_value.take());
            put("Date", date_value);
        }
        1 => {
            put("Date", date_value);
            put("From", from_value.take());
            put("To", to_value.take());
        }
        _ => {
            put("To", to_value.take());
            put("From", from_value.take());
            put("Date", date_value);
        }
    }
    header.extend_from_slice(b"\r\n");
    let header_len = u32::try_from(header.len()).unwrap_or(u32::MAX);
    let size =
        (SIZE_MIN + u32::try_from(size_roll).unwrap_or(0)).max(header_len.saturating_add(200));
    let gm_msgid = (1u64 << 60) | (u64::from(uid) << 20) | id_noise;
    let gm_thrid = (1u64 << 60) | (u64::from(uid >> 2) << 20);
    let built = with_structure
        .then(|| structure::build(&mut structure_rng, &mix.structure, size, header_len, uid));
    let (structure, expected_parts, expected_unreadable, structure_recipe, true_attachment_bytes) =
        match built {
            Some(b) => (
                b.structure,
                b.expected_parts,
                b.expected_unreadable,
                b.recipe,
                b.true_bytes,
            ),
            None => (
                Vec::new(),
                Vec::new(),
                false,
                StructureRecipe::Unavailable,
                0,
            ),
        };
    GeneratedMessage {
        uid,
        flags,
        labels,
        gm_msgid,
        gm_thrid,
        size,
        internal_date: date,
        zone_minutes: zone,
        header,
        expected_party,
        expected_registrable,
        hostile,
        structure,
        expected_parts,
        expected_unreadable,
        structure_recipe,
        true_attachment_bytes,
    }
}

/// The civil date `(year, month, day)` of a day count since 1970-01-01 (proleptic Gregorian).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// The wall-clock fields of `secs` (Unix, UTC) in a zone: year, month, day, weekday (0 = Sunday), hour,
/// minute, second.
fn local_fields(secs: u64, zone_minutes: i16) -> (i64, i64, i64, i64, i64, i64, i64) {
    let local = i64::try_from(secs).unwrap_or(0) + i64::from(zone_minutes) * 60;
    let days = local.div_euclid(86_400);
    let rest = local.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    (
        year,
        month,
        day,
        (days + 4).rem_euclid(7),
        rest / 3600,
        rest % 3600 / 60,
        rest % 60,
    )
}

/// `+0100`, `-0500`.
fn zone_text(zone_minutes: i16) -> String {
    let abs = zone_minutes.unsigned_abs();
    format!(
        "{}{:02}{:02}",
        if zone_minutes < 0 { '-' } else { '+' },
        abs / 60,
        abs % 60
    )
}

/// An RFC 5322 date: `Thu, 05 Dec 2026 10:00:00 +0100`.
pub(crate) fn rfc5322_date(secs: u64, zone_minutes: i16) -> String {
    let (year, month, day, weekday, h, m, s) = local_fields(secs, zone_minutes);
    format!(
        "{}, {day:02} {} {year} {h:02}:{m:02}:{s:02} {}",
        WEEKDAYS
            .get(usize::try_from(weekday).unwrap_or(0))
            .unwrap_or(&"Sun"),
        MONTHS
            .get(usize::try_from(month - 1).unwrap_or(0))
            .unwrap_or(&"Jan"),
        zone_text(zone_minutes)
    )
}

/// An IMAP `date-time`: `05-Dec-2026 10:00:00 +0100`; `space_pad` writes a day under 10 as ` 5`.
pub(crate) fn internal_date_text(secs: u64, zone_minutes: i16, space_pad: bool) -> String {
    let (year, month, day, _, h, m, s) = local_fields(secs, zone_minutes);
    let day_text = if space_pad && day < 10 {
        format!(" {day}")
    } else {
        format!("{day:02}")
    };
    format!(
        "{day_text}-{}-{year} {h:02}:{m:02}:{s:02} {}",
        MONTHS
            .get(usize::try_from(month - 1).unwrap_or(0))
            .unwrap_or(&"Jan"),
        zone_text(zone_minutes)
    )
}

/// One label as `X-GM-LABELS` writes it: a system label as an atom, a user label in modified UTF-7, quoted
/// unless it is a plain atom.
pub(crate) fn label_wire(label: &str, out: &mut String) {
    if label.starts_with('\\') {
        out.push_str(label);
        return;
    }
    let encoded = modified_utf7_encode(label);
    let atom = !encoded.is_empty()
        && encoded
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'));
    if atom {
        out.push_str(&encoded);
    } else {
        out.push('"');
        for c in encoded.chars() {
            if c == '"' || c == '\\' {
                out.push('\\');
            }
            out.push(c);
        }
        out.push('"');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf7_matches_rfc_examples() {
        assert_eq!(modified_utf7_encode("INBOX"), "INBOX");
        assert_eq!(
            modified_utf7_encode("Messages envoy\u{e9}s"),
            "Messages envoy&AOk-s"
        );
        assert_eq!(modified_utf7_encode("Tom & Jerry"), "Tom &- Jerry");
        assert_eq!(
            modified_utf7_encode("\u{65e5}\u{672c}\u{8a9e}"),
            "&ZeVnLIqe-"
        );
        assert_eq!(modified_utf7_encode("\u{1f600}"), "&2D3eAA-");
        assert_eq!(modified_utf7_encode("a\nb"), "a&AAo-b");
        assert_eq!(modified_utf7_encode("\u{e9}\u{e8}"), "&AOkA6A-");
    }

    #[test]
    fn utf7_uses_comma_for_slash() {
        // U+FBFF is the bytes FB FF, base64 "+/8": the slash must come out as a comma.
        assert_eq!(modified_utf7_encode("\u{fbff}"), "&+,8-");
    }

    #[test]
    fn standard_profile_has_the_eight_special_use_mailboxes() {
        let boxes = gmail_mailboxes(Locale::En, Profile::Standard);
        let has = |attr: &str| {
            boxes
                .iter()
                .filter(|m| m.attributes.iter().any(|a| a == attr))
                .count()
        };
        for attr in [
            "\\All",
            "\\Drafts",
            "\\Important",
            "\\Sent",
            "\\Junk",
            "\\Flagged",
            "\\Trash",
        ] {
            assert_eq!(has(attr), 1, "{attr}");
        }
        let gmail = boxes.iter().find(|m| m.name == "[Gmail]");
        assert_eq!(
            gmail.map(|m| m.attributes.clone()),
            Some(vec!["\\HasChildren".to_owned(), "\\Noselect".to_owned()])
        );
    }

    #[test]
    fn french_profile_localizes_names_but_keeps_attributes() {
        let boxes = gmail_mailboxes(Locale::Fr, Profile::Standard);
        let names: Vec<&str> = boxes.iter().map(|m| m.name.as_str()).collect();
        assert!(names.contains(&"[Gmail]/Tous les messages"));
        assert!(names.contains(&"[Gmail]/Messages envoy\u{e9}s"));
        assert!(names.contains(&"[Gmail]/Corbeille"));
        let trash = boxes.iter().find(|m| m.name == "[Gmail]/Corbeille");
        assert!(trash.is_some_and(|m| m.attributes.iter().any(|a| a == "\\Trash")));
    }

    #[test]
    fn hidden_all_profile_has_no_all_mailbox() {
        let boxes = gmail_mailboxes(Locale::En, Profile::HiddenAll);
        assert!(
            boxes
                .iter()
                .all(|m| !m.attributes.iter().any(|a| a == "\\All"))
        );
    }

    #[test]
    fn many_profile_adds_that_many_labels_with_distinct_names() {
        let base = gmail_mailboxes(Locale::En, Profile::Standard).len();
        let boxes = gmail_mailboxes(Locale::En, Profile::Many(10_000));
        assert_eq!(boxes.len(), base + 10_000);
        let mut names: Vec<&str> = boxes.iter().map(|m| m.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), boxes.len());
    }

    #[test]
    fn pattern_matching_follows_imap_wildcards() {
        assert!(list_pattern_matches("*", "[Gmail]/Trash"));
        assert!(list_pattern_matches("*", ""));
        assert!(list_pattern_matches("%", "INBOX"));
        assert!(!list_pattern_matches("%", "[Gmail]/Trash"));
        assert!(list_pattern_matches("[Gmail]/%", "[Gmail]/Trash"));
        assert!(!list_pattern_matches("[Gmail]/%", "[Gmail]/A/B"));
        assert!(list_pattern_matches("[Gmail]/*", "[Gmail]/A/B"));
        assert!(list_pattern_matches("INBOX", "INBOX"));
        assert!(!list_pattern_matches("INBOX", "INBOX2"));
        assert!(list_pattern_matches("*Mail", "[Gmail]/All Mail"));
        assert!(!list_pattern_matches("", "INBOX"));
        assert!(list_pattern_matches("", ""));
    }

    #[test]
    fn pathological_patterns_stay_cheap() {
        let pattern = "*%".repeat(500);
        let name = "a/".repeat(500);
        let _ = list_pattern_matches(&pattern, &name);
    }

    #[test]
    fn generator_is_deterministic_and_seed_sensitive() {
        let a = generate_message(7, "INBOX", 3);
        assert_eq!(a, generate_message(7, "INBOX", 3));
        assert_ne!(a, generate_message(8, "INBOX", 3));
        assert_ne!(a.gm_msgid, generate_message(7, "INBOX", 4).gm_msgid);
        assert!(a.size >= SIZE_MIN);
        assert!(a.header.ends_with(b"\r\n\r\n"));
    }

    #[test]
    fn dates_are_formatted_for_rfc5322_and_imap() {
        assert_eq!(rfc5322_date(0, 0), "Thu, 01 Jan 1970 00:00:00 +0000");
        assert_eq!(
            rfc5322_date(1_577_836_800, 60),
            "Wed, 01 Jan 2020 01:00:00 +0100"
        );
        assert_eq!(
            rfc5322_date(1_582_934_400, -300),
            "Fri, 28 Feb 2020 19:00:00 -0500"
        );
        assert_eq!(
            internal_date_text(1_582_934_400, 330, false),
            "29-Feb-2020 05:30:00 +0530"
        );
        assert_eq!(
            internal_date_text(1_578_000_000, 0, true),
            " 2-Jan-2020 21:20:00 +0000"
        );
        assert_eq!(
            internal_date_text(1_578_000_000, 0, false),
            "02-Jan-2020 21:20:00 +0000"
        );
    }

    #[test]
    fn labels_are_written_as_atoms_or_quoted_modified_utf7() {
        let wire = |l: &str| {
            let mut out = String::new();
            label_wire(l, &mut out);
            out
        };
        assert_eq!(wire("\\Sent"), "\\Sent");
        assert_eq!(wire("Work"), "Work");
        assert_eq!(wire("Voyages/Japon"), "Voyages/Japon");
        assert_eq!(wire("Bons plans"), "\"Bons plans\"");
        assert_eq!(
            wire("\u{c9}lectricit\u{e9} & Gaz"),
            "\"&AMk-lectricit&AOk- &- Gaz\""
        );
        assert_eq!(wire("a\"b\\c"), "\"a\\\"b\\\\c\"");
    }

    fn many(mix: MessageMix, count: u32) -> Vec<GeneratedMessage> {
        (1..=count)
            .map(|uid| generate_with(11, SCAN_KEY, &mix, uid))
            .collect()
    }

    #[test]
    fn the_default_mix_gives_the_configured_shares() {
        let messages = many(MessageMix::default(), 6000);
        let share = |f: &dyn Fn(&GeneratedMessage) -> bool| {
            messages.iter().filter(|m| f(m)).count() * 100 / messages.len()
        };
        assert!((8..=12).contains(&share(&|m| m.is_sent())), "sent");
        let received = messages.iter().filter(|m| !m.is_sent()).count();
        let unread = messages.iter().filter(|m| m.is_unread()).count();
        // 10 % of the received messages, less the drafts that are always seen.
        assert!((7..=11).contains(&(unread * 100 / received)), "unread");
        assert!(
            messages
                .iter()
                .all(|m| m.is_sent() == m.labels.contains(&"\\Sent".to_owned()))
        );
        assert!(
            messages
                .iter()
                .all(|m| m.is_unread() != m.flags.contains(&"\\Seen"))
        );
        assert!(
            messages
                .iter()
                .filter(|m| m.labels.iter().any(|l| !l.starts_with('\\')))
                .count()
                > 3000
        );
        assert!(
            messages
                .iter()
                .all(|m| m.labels.iter().filter(|l| !l.starts_with('\\')).count() <= 3)
        );
        let mut ids: Vec<u64> = messages.iter().map(|m| m.gm_msgid).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), messages.len(), "X-GM-MSGID is unique per UID");
        assert!(
            messages
                .iter()
                .any(|m| m.flags.contains(&"\\Flagged")
                    && m.labels.contains(&"\\Starred".to_owned()))
        );
        assert!(
            messages
                .iter()
                .any(|m| m.flags.contains(&"\\Draft") && m.labels.contains(&"\\Draft".to_owned()))
        );
        assert!(
            messages
                .iter()
                .all(|m| (DATE_BASE..DATE_BASE + DATE_SPAN_SECS).contains(&m.internal_date))
        );
    }

    #[test]
    fn the_party_address_is_the_first_to_of_sent_mail_and_the_from_of_the_rest() {
        let mix = MessageMix {
            hostile_percent: 0,
            ..MessageMix::default()
        };
        for m in many(mix, 2000) {
            let text = String::from_utf8(m.header.clone()).expect("regular headers are UTF-8");
            let party = m.expected_party.clone().expect("a party");
            let field = if m.is_sent() { "To: " } else { "From: " };
            let line = text
                .lines()
                .find(|l| l.starts_with(field))
                .expect("the party header");
            assert!(line.contains(&format!("<{party}>")), "{line} vs {party}");
            assert!(
                party.ends_with(&format!(
                    ".{}",
                    m.expected_registrable.clone().expect("domain")
                )) || party.ends_with(&format!(
                    "@{}",
                    m.expected_registrable.clone().expect("domain")
                ))
            );
            assert_eq!(party, party.to_ascii_lowercase());
            assert!(text.contains("Date: ") && text.ends_with("\r\n\r\n"));
            assert_eq!(m.hostile, None);
        }
    }

    #[test]
    fn every_hostile_kind_shows_up_and_breaks_what_it_promises() {
        let mix = MessageMix {
            hostile_percent: 100,
            ..MessageMix::default()
        };
        let messages = many(mix, 1400);
        for kind in HostileKind::ALL {
            let of: Vec<&GeneratedMessage> = messages
                .iter()
                .filter(|m| m.hostile == Some(kind))
                .collect();
            assert!(of.len() > 50, "{kind:?} {}", of.len());
            for m in of {
                let text = String::from_utf8_lossy(&m.header).into_owned();
                match kind {
                    HostileKind::Rfc2047 => assert!(text.contains("=?UTF-8?")),
                    HostileKind::HugeTo => {
                        let to = text.find("To: ").expect("To");
                        assert!(m.header.len() - to >= HUGE_TO_BYTES, "{}", m.header.len());
                    }
                    HostileKind::BadUtf8 => assert!(std::str::from_utf8(&m.header).is_err()),
                    HostileKind::Ipv6Host => {
                        assert!(text.contains("[IPv6:2001:db8::"));
                        assert!(
                            m.expected_party
                                .as_deref()
                                .is_some_and(|p| p.ends_with("@[ipv6]"))
                        );
                        assert_eq!(m.expected_registrable.as_deref(), Some("[ipv6]"));
                    }
                    HostileKind::Bidi => assert!(text.contains('\u{202e}')),
                    HostileKind::NoParty => {
                        assert_eq!(m.expected_party, None);
                        let field = if m.is_sent() { "To: " } else { "From: " };
                        assert!(!text.contains(field), "{text}");
                    }
                    HostileKind::NoDate => assert!(!text.contains("Date: ")),
                }
                // Every hostile header block is still a header block.
                assert!(m.header.ends_with(b"\r\n\r\n") || m.header == b"\r\n");
                assert!(usize::try_from(m.size).unwrap() >= m.header.len());
            }
        }
    }

    #[test]
    fn the_hostile_share_follows_the_mix() {
        let mix = MessageMix {
            hostile_percent: 10,
            ..MessageMix::default()
        };
        let hostile = many(mix, 5000)
            .iter()
            .filter(|m| m.hostile.is_some())
            .count();
        assert!((350..=650).contains(&hostile), "{hostile}");
    }
}
