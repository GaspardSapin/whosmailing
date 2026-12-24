//! One fetched message to one model row (spec `docs/specs/04-scan.md` section 6.4, "Row building"): flags, the
//! party, the UTC day and the labels. Pure and per message; it runs in the worker task, in parallel with the
//! other workers, so the writer only appends.

use whosmailing_headers::{
    Address, first_address, is_invisible_or_control, parse_date, split_header_block,
};
use whosmailing_imap::{FetchFlags, FetchedMessage, InternalDate};
use whosmailing_model::dates::{SECS_PER_DAY, day_from_unix_secs, days_from_civil};
use whosmailing_model::{Flags, MessageInput, PartyInput};

/// Gmail's system label of a message in the inbox; the one system label the model keeps.
const INBOX_LABEL: &str = "\\Inbox";
/// Gmail's system label of a sent message.
const SENT_LABEL: &str = "\\Sent";
/// Gmail's system label of a message Gmail considers important.
const IMPORTANT_LABEL: &str = "\\Important";
/// Prefix of every Gmail system label.
const SYSTEM_LABEL_PREFIX: char = '\\';
/// Seconds in a minute, an hour (for the `INTERNALDATE` conversion).
const SECS_PER_MINUTE: i64 = 60;
const SECS_PER_HOUR: i64 = 3_600;

/// The sender (or, for sent mail, the first recipient) of a message, owned: the strings the model interns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScanParty {
    /// `local@host`, lowercase.
    pub addr: String,
    /// The display name (empty when absent).
    pub name: String,
    /// The canonical ASCII host (`Address.domain`).
    pub host: String,
    /// The registrable domain of `host`.
    pub domain: String,
}

impl ScanParty {
    fn from_address(a: &Address) -> ScanParty {
        ScanParty {
            addr: a.addr(),
            name: a.name.clone(),
            host: a.domain.clone(),
            domain: a.registrable().to_owned(),
        }
    }
}

/// One message ready for `Model::append` (spec 04 section 6.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScanRow {
    /// The UID in the scanned mailbox.
    pub uid: u32,
    /// `X-GM-MSGID`, 0 when the server did not send one.
    pub gm_msgid: u64,
    /// `RFC822.SIZE`.
    pub size: u32,
    /// The UTC day number (`INTERNALDATE`, else the `Date` header, else 0), clamped to the model's range.
    pub day: u32,
    /// `Flags` bits: `SEEN`, `ANSWERED`, `FLAGGED`, `DRAFT`, `IMPORTANT`, `SENT`, `DATE_FROM_HEADER`.
    pub flags: u16,
    /// User labels and `\Inbox`, decoded; every other system label is removed.
    pub labels: Vec<String>,
    /// The party; `None` when the field is missing or unparsable (the model's party 0, "unknown").
    pub party: Option<ScanParty>,
    /// Labels dropped here (empty, or holding an invisible or control character): counted by the writer.
    pub dropped_labels: u32,
}

impl ScanRow {
    /// The labels as `&str`s, the shape `MessageInput::labels` wants.
    #[cfg(test)]
    pub(crate) fn label_refs(&self) -> Vec<&str> {
        self.labels.iter().map(String::as_str).collect()
    }

    /// The model input of this row for mailbox `src`; `labels` must be [`ScanRow::label_refs`] of this row.
    pub(crate) fn input<'a>(&'a self, src: u16, labels: &'a [&'a str]) -> MessageInput<'a> {
        MessageInput {
            src,
            uid: self.uid,
            gm_msgid: self.gm_msgid,
            size: self.size,
            day: self.day,
            flags: Flags(self.flags),
            labels,
            party: self.party.as_ref().map(|p| PartyInput {
                addr: &p.addr,
                name: &p.name,
                host: &p.host,
                domain: &p.domain,
            }),
        }
    }

    /// `true` when the row is sent mail (the party is the first recipient).
    #[cfg(test)]
    pub(crate) fn is_sent(&self) -> bool {
        Flags(self.flags).is_sent()
    }
}

/// The UTC day of an `INTERNALDATE`: the local time minus its zone offset, floored to a day and clamped.
fn day_of_internal_date(d: &InternalDate) -> u32 {
    let days = days_from_civil(i64::from(d.year), u32::from(d.month), u32::from(d.day));
    let secs = days
        .saturating_mul(SECS_PER_DAY)
        .saturating_add(i64::from(d.hour) * SECS_PER_HOUR)
        .saturating_add(i64::from(d.minute) * SECS_PER_MINUTE)
        .saturating_add(i64::from(d.second))
        .saturating_sub(i64::from(d.zone_minutes) * SECS_PER_MINUTE);
    day_from_unix_secs(secs)
}

/// The model flag bits of the system flags of a message.
fn flag_bits(f: FetchFlags) -> u16 {
    let mut bits = 0;
    for (fetch, flag) in [
        (FetchFlags::SEEN, Flags::SEEN),
        (FetchFlags::ANSWERED, Flags::ANSWERED),
        (FetchFlags::FLAGGED, Flags::FLAGGED),
        (FetchFlags::DRAFT, Flags::DRAFT),
    ] {
        if f.contains(fetch) {
            bits |= flag;
        }
    }
    bits
}

/// What the flags and labels of a message say, the one derivation shared by the scan (`build_row`) and by the
/// sync (`sync/update.rs`), so that a row built by one and a row updated by the other cannot disagree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Derived {
    /// `SEEN ANSWERED FLAGGED DRAFT` from FLAGS, `IMPORTANT` and `SENT` from the labels.
    pub flags: u16,
    /// User labels and `\Inbox`, decoded; every other system label is removed.
    pub labels: Vec<String>,
    /// Labels dropped (empty, or holding an invisible or control character).
    pub dropped_labels: u32,
}

/// Derives the model flag bits and the kept labels of a message from its IMAP flags and its `X-GM-LABELS`.
///
/// Input: the system flags and the decoded labels (any string-like slice). Output: [`Derived`]. System labels
/// are matched ASCII case-insensitively: `\Sent` gives `SENT`, `\Important` gives `IMPORTANT`, `\Inbox` is
/// kept as a label, every other label starting with `\` is dropped silently (not counted). A label that is empty
/// or holds an invisible or control character is dropped and counted. Never panics.
pub(crate) fn derive_flags<S: AsRef<str>>(fetch: FetchFlags, labels: &[S]) -> Derived {
    let mut flags = flag_bits(fetch);
    let mut kept: Vec<String> = Vec::with_capacity(labels.len());
    let mut dropped_labels = 0u32;
    for label in labels {
        let label: &str = label.as_ref();
        if label.starts_with(SYSTEM_LABEL_PREFIX) {
            if label.eq_ignore_ascii_case(SENT_LABEL) {
                flags |= Flags::SENT;
            } else if label.eq_ignore_ascii_case(IMPORTANT_LABEL) {
                flags |= Flags::IMPORTANT;
            } else if label.eq_ignore_ascii_case(INBOX_LABEL) {
                kept.push(INBOX_LABEL.to_owned());
            }
            continue;
        }
        if label.is_empty() || label.chars().any(is_invisible_or_control) {
            dropped_labels = dropped_labels.saturating_add(1);
            continue;
        }
        kept.push(label.to_owned());
    }
    // The vector was sized for every label; most system labels were dropped (S5-3).
    kept.shrink_to_fit();
    Derived {
        flags,
        labels: kept,
        dropped_labels,
    }
}

/// Builds the row of one fetched message.
///
/// - `flags`: `\Seen`, `\Answered`, `\Flagged`, `\Draft` from FLAGS; `IMPORTANT` from the label `\Important`;
///   `SENT` from the label `\Sent` (ASCII case-insensitive, system labels only). `SPAM` and `TRASH` are never
///   set (they are not in All Mail). See [`derive_flags`].
/// - `party`: the first address of `To` for sent mail, of `From` otherwise; `None` when missing or unparsable.
/// - `day`: `INTERNALDATE`; else the `Date` header with `DATE_FROM_HEADER`; else day 0 with `DATE_FROM_HEADER`.
/// - `labels`: user labels and `\Inbox`; other system labels are removed; a label that is empty or holds an
///   invisible or control character is dropped and counted in `dropped_labels`.
///
/// Never panics, whatever the header bytes.
pub(crate) fn build_row(msg: &FetchedMessage<'_>) -> ScanRow {
    let Derived {
        mut flags,
        labels,
        dropped_labels,
    } = derive_flags(msg.flags, msg.labels);

    let fields = split_header_block(msg.header);
    let wanted = if flags & Flags::SENT != 0 {
        fields.to
    } else {
        fields.from
    };
    let party = wanted
        .and_then(first_address)
        .map(|a| ScanParty::from_address(&a));

    let day = if let Some(date) = &msg.internal_date {
        day_of_internal_date(date)
    } else {
        flags |= Flags::DATE_FROM_HEADER;
        fields
            .date
            .and_then(parse_date)
            .map_or(0, day_from_unix_secs)
    };

    ScanRow {
        uid: msg.uid,
        gm_msgid: msg.gm_msgid.unwrap_or(0),
        size: msg.size,
        day,
        flags,
        labels,
        party,
        dropped_labels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;
    use whosmailing_model::Model;
    use whosmailing_model::dates::{day_from_unix_secs, format_ymd};

    fn date(y: u16, mo: u8, d: u8, h: u8, mi: u8, s: u8, zone: i16) -> InternalDate {
        InternalDate {
            year: y,
            month: mo,
            day: d,
            hour: h,
            minute: mi,
            second: s,
            zone_minutes: zone,
        }
    }

    const HEADER: &[u8] = b"From: \"Alice A\" <Alice@News.Example.co.uk>\r\nTo: bob@example.org, carol@example.net\r\nDate: Sat, 20 Nov 2021 14:22:01 -0800\r\n\r\n";

    fn message<'a>(labels: &'a [Cow<'a, str>], header: &'a [u8]) -> FetchedMessage<'a> {
        FetchedMessage {
            uid: 42,
            size: 12_345,
            internal_date: Some(date(2021, 11, 20, 22, 22, 1, 0)),
            flags: FetchFlags::SEEN,
            gm_msgid: Some(1_234_567_890_123),
            gm_thrid: Some(7),
            labels,
            header,
        }
    }

    fn labels(names: &[&'static str]) -> Vec<Cow<'static, str>> {
        names.iter().map(|n| Cow::Borrowed(*n)).collect()
    }

    #[test]
    fn derive_flags_is_what_build_row_uses() {
        let l = labels(&[
            "\\Inbox",
            "Work",
            "\\Important",
            "\\SENT",
            "\\Starred",
            "",
            "a\u{200b}",
        ]);
        let d = derive_flags(FetchFlags::SEEN.union(FetchFlags::FLAGGED), &l);
        assert_eq!(
            d.flags,
            Flags::SEEN | Flags::FLAGGED | Flags::IMPORTANT | Flags::SENT
        );
        assert_eq!(d.labels, vec!["\\Inbox".to_owned(), "Work".to_owned()]);
        assert_eq!(d.dropped_labels, 2);
        let row = build_row(&message(&l, HEADER));
        assert_eq!(
            (row.labels.clone(), row.dropped_labels),
            (d.labels.clone(), d.dropped_labels)
        );
        // \Deleted has no model bit; no labels at all is fine.
        let none: &[&str] = &[];
        assert_eq!(derive_flags(FetchFlags::DELETED, none), Derived::default());
    }

    #[test]
    fn a_received_message_takes_its_party_from_from() {
        let l = labels(&["\\Inbox", "Work", "\\Important", "\\Starred"]);
        let row = build_row(&message(&l, HEADER));
        assert_eq!(
            (row.uid, row.size, row.gm_msgid),
            (42, 12_345, 1_234_567_890_123)
        );
        let p = row.party.as_ref().expect("party");
        assert_eq!(p.addr, "alice@news.example.co.uk");
        assert_eq!(p.name, "Alice A");
        assert_eq!(p.host, "news.example.co.uk");
        assert_eq!(p.domain, "example.co.uk");
        assert_eq!(row.flags, Flags::SEEN | Flags::IMPORTANT);
        assert_eq!(row.labels, vec!["\\Inbox".to_owned(), "Work".to_owned()]);
        assert_eq!(row.dropped_labels, 0);
        assert!(!row.is_sent());
    }

    #[test]
    fn a_sent_message_takes_its_party_from_the_first_to() {
        let l = labels(&["\\Sent"]);
        let row = build_row(&message(&l, HEADER));
        assert!(row.is_sent());
        assert_eq!(row.party.expect("party").addr, "bob@example.org");
        assert!(
            row.labels.is_empty(),
            "system labels other than \\Inbox are removed"
        );
        // Case of the system label does not matter.
        let l = labels(&["\\SENT"]);
        assert!(build_row(&message(&l, HEADER)).is_sent());
        // A user label that merely looks like it does not.
        let l = labels(&["Sent"]);
        let row = build_row(&message(&l, HEADER));
        assert!(!row.is_sent());
        assert_eq!(row.labels, vec!["Sent".to_owned()]);
    }

    #[test]
    fn a_sent_message_without_to_has_no_party() {
        let l = labels(&["\\Sent"]);
        let row = build_row(&message(&l, b"From: a@x.com\r\n\r\n"));
        assert_eq!(row.party, None);
    }

    #[test]
    fn imap_flags_map_to_model_flags_and_deleted_is_ignored() {
        let all = FetchFlags::SEEN
            .union(FetchFlags::ANSWERED)
            .union(FetchFlags::FLAGGED)
            .union(FetchFlags::DRAFT)
            .union(FetchFlags::DELETED);
        let mut m = message(&[], HEADER);
        m.flags = all;
        let row = build_row(&m);
        assert_eq!(
            row.flags,
            Flags::SEEN | Flags::ANSWERED | Flags::FLAGGED | Flags::DRAFT
        );
        m.flags = FetchFlags::empty();
        let row = build_row(&m);
        assert!(Flags(row.flags).is_unread());
        assert_eq!(row.flags & (Flags::SPAM | Flags::TRASH), 0);
    }

    #[test]
    fn internal_date_is_converted_to_a_utc_day_with_its_zone() {
        // 2021-11-20 23:30 at -02:00 is 2021-11-21 01:30 UTC.
        let mut m = message(&[], HEADER);
        m.internal_date = Some(date(2021, 11, 20, 23, 30, 0, -120));
        assert_eq!(format_ymd(build_row(&m).day), "2021-11-21");
        // 2021-11-20 00:30 at +01:00 is 2021-11-19 23:30 UTC.
        m.internal_date = Some(date(2021, 11, 20, 0, 30, 0, 60));
        assert_eq!(format_ymd(build_row(&m).day), "2021-11-19");
        // Epoch and the far end clamp instead of wrapping.
        m.internal_date = Some(date(1970, 1, 1, 0, 0, 0, 840));
        assert_eq!(build_row(&m).day, 0);
        m.internal_date = Some(date(2149, 12, 31, 23, 59, 59, -840));
        assert_eq!(build_row(&m).day, whosmailing_model::dates::MAX_DAY);
        assert_eq!(build_row(&m).flags & Flags::DATE_FROM_HEADER, 0);
    }

    #[test]
    fn a_missing_internal_date_falls_back_to_the_date_header() {
        let mut m = message(&[], HEADER);
        m.internal_date = None;
        let row = build_row(&m);
        assert_eq!(row.day, day_from_unix_secs(1_637_446_921));
        assert_ne!(row.flags & Flags::DATE_FROM_HEADER, 0);
    }

    #[test]
    fn no_date_at_all_is_day_zero_with_the_header_flag() {
        let mut m = message(&[], b"From: a@x.com\r\n\r\n");
        m.internal_date = None;
        let row = build_row(&m);
        assert_eq!(row.day, 0);
        assert_ne!(row.flags & Flags::DATE_FROM_HEADER, 0);
        m.header = b"Date: not a date\r\n\r\n";
        assert_eq!(build_row(&m).day, 0);
        m.header = b"Date: Mon, 01 Jan 1960 00:00:00 +0000\r\n\r\n";
        assert_eq!(build_row(&m).day, 0, "before 1970 clamps to 0");
    }

    #[test]
    fn missing_gm_msgid_is_zero_and_empty_header_is_an_unknown_party() {
        let mut m = message(&[], b"");
        m.gm_msgid = None;
        let row = build_row(&m);
        assert_eq!(row.gm_msgid, 0);
        assert_eq!(row.party, None);
    }

    #[test]
    fn hostile_labels_are_dropped_and_counted() {
        let l = labels(&[
            "",
            "a\u{200b}b",
            "tab\there",
            "bidi\u{202e}",
            "ok",
            "\\Inbox",
        ]);
        let row = build_row(&message(&l, HEADER));
        assert_eq!(row.labels, vec!["ok".to_owned(), "\\Inbox".to_owned()]);
        assert_eq!(row.dropped_labels, 4);
    }

    #[test]
    fn hostile_headers_never_panic() {
        let mut big = b"From: ".to_vec();
        big.extend(std::iter::repeat_n(b'<', 200_000));
        let cases: [&[u8]; 6] = [
            b"",
            b"\xff\xfe\x00\x01",
            b"From:\r\nTo:\r\nDate:\r\n",
            b"From: a@[IPv6:::1]\r\n",
            b"From: <@>, <a@>, <@b>\r\n",
            &big,
        ];
        for header in cases {
            for names in [&["\\Sent"][..], &[]] {
                let l = labels(names);
                let mut m = message(&l, header);
                m.internal_date = None;
                let _ = build_row(&m);
            }
        }
    }

    #[test]
    fn a_row_appends_to_a_model_like_a_hand_made_input() {
        let l = labels(&["\\Inbox", "Work"]);
        let row = build_row(&message(&l, HEADER));
        let refs = row.label_refs();
        let mut model = Model::new();
        let range = model.append(&[row.input(0, &refs)]);
        assert_eq!(range, 0..1);
        let c = model.columns();
        assert_eq!(c.uid(), &[42]);
        assert_eq!(c.size(), &[12_345]);
        assert_eq!(c.day(), &[row.day]);
        assert_eq!(c.flags(), &[row.flags]);
        assert_ne!(c.sender()[0], 0, "the party was interned");
    }

    /// P2 and P3 quick figures (spec 04 section 13): `build_row` per core and `Model::append` of 5,000-row
    /// chunks into a pre-reserved model. Run with
    /// `cargo test --release -p whosmailing-engine --lib row::tests::p2 -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing figures for docs/specs/04-scan.md P2 and P3, not assertions"]
    fn p2_p3_row_building_and_append_rates() {
        const MESSAGES: u32 = 100_000;
        const CHUNK: usize = 5_000;
        let labels = labels(&["\\Inbox", "Work", "\\Important"]);
        let headers: Vec<Vec<u8>> = (0..1_000u32)
            .map(|i| {
                format!(
                    "From: \"Sender {i}\" <user{i}@mail{}.example.com>\r\nTo: me@gmail.com\r\nDate: Sat, 20 Nov 2021 14:22:01 -0800\r\n\r\n",
                    i % 97
                )
                .into_bytes()
            })
            .collect();
        let start = std::time::Instant::now();
        let mut rows = Vec::with_capacity(MESSAGES as usize);
        for i in 0..MESSAGES {
            let header = &headers[(i % 1_000) as usize];
            let mut m = message(&labels, header);
            m.uid = i + 1;
            rows.push(build_row(&m));
        }
        let secs = start.elapsed().as_secs_f64();
        println!("P2: build_row {:.0} messages/s", f64::from(MESSAGES) / secs);

        let mut model = Model::new();
        model.try_reserve_exact(MESSAGES as usize).unwrap();
        let start = std::time::Instant::now();
        for chunk in rows.chunks(CHUNK) {
            let refs: Vec<Vec<&str>> = chunk.iter().map(ScanRow::label_refs).collect();
            let inputs: Vec<MessageInput<'_>> = chunk
                .iter()
                .zip(&refs)
                .map(|(r, l)| r.input(0, l))
                .collect();
            model.append(&inputs);
        }
        let secs = start.elapsed().as_secs_f64();
        println!("P3: Model::append {:.0} rows/s", f64::from(MESSAGES) / secs);
        assert_eq!(model.len(), MESSAGES);
    }
}
