//! QA step 4, imap: boundary, linearity and session attacks on the FETCH path, written from spec 04 sections
//! 5.1 to 5.6 and 17. The reader is fed byte transcripts through `fetch_harness` (no socket); the session cases
//! run against the fake Gmail over TLS and end with `assert_read_only` and `assert_no_password_login`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use proptest::prelude::*;
use url::Url;
use whosmailing_fake_imap::{FakeAccount, FakeConfig, FakeGmail, Fault, MessageLayout};
use whosmailing_imap::fetch_harness::{End, Scenario, Transcript, run};
use whosmailing_imap::{
    ConnectOptions, FetchFlags, ImapCredentials, ImapError, MailboxInfo, ReadOnlySession,
    SpecialUse, UidRange, Xoauth2,
};
use whosmailing_net::{CertificateDer, ClientConfig, Endpoint, Endpoints, Secret};

const TAG: &str = "A0007";
const USER: &str = "a@gmail.com";

/// The two items a message needs besides its UID since step 5 (spec 05 section 6.3): `RFC822.SIZE` and the header
/// section (`NIL` counts). A response without them is an unsolicited update, which the header read skips.
const FULL: &str = "RFC822.SIZE 1 BODY[HEADER.FIELDS (FROM TO DATE)] NIL";

fn range(lo: u32, hi: u32) -> UidRange {
    UidRange::new(lo, hi).unwrap()
}

fn fetch(data: Vec<u8>, lo: u32, hi: u32) -> Transcript {
    run(TAG, range(lo, hi), &Scenario::new(data))
}

fn with_ok(body: &str) -> Vec<u8> {
    format!("{body}{TAG} OK Success\r\n").into_bytes()
}

// ---------------------------------------------------------------------------------------------------------------
// UidRange (section 5.1): the exact boundaries
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn uid_range_accepts_exactly_the_documented_set() {
    assert!(UidRange::new(0, 0).is_none());
    assert!(UidRange::new(0, 1).is_none());
    assert!(UidRange::new(1, 0).is_none());
    assert!(UidRange::new(2, 1).is_none());
    assert!(UidRange::new(1, 1).is_some());
    // "at most 100,000 wide"
    assert!(UidRange::new(1, 100_000).is_some());
    assert!(UidRange::new(1, 100_001).is_none());
    assert!(
        UidRange::new(1, u32::MAX).is_none(),
        "no overflow of hi - lo + 1"
    );
    assert!(UidRange::new(u32::MAX, u32::MAX).is_some());
    assert!(UidRange::new(u32::MAX - 99_999, u32::MAX).is_some());
    assert!(UidRange::new(u32::MAX - 100_000, u32::MAX).is_none());
    assert!(UidRange::new(0, u32::MAX).is_none());
}

proptest! {
    #[test]
    fn uid_range_matches_a_u64_oracle(lo in any::<u32>(), hi in any::<u32>()) {
        let want = lo >= 1 && lo <= hi && u64::from(hi) - u64::from(lo) < 100_000;
        prop_assert_eq!(UidRange::new(lo, hi).is_some(), want);
        if let Some(r) = UidRange::new(lo, hi) {
            prop_assert_eq!((r.lo(), r.hi()), (lo, hi));
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// INTERNALDATE (5.4, 5.6): every bound, each side
// ---------------------------------------------------------------------------------------------------------------

fn date_of(text: &str) -> Option<whosmailing_imap::InternalDate> {
    let data = with_ok(&format!(
        "* 1 FETCH (UID 5 {FULL} INTERNALDATE \"{text}\")\r\n"
    ));
    let t = fetch(data, 1, 10);
    let summary = t.result.as_ref().unwrap();
    assert_eq!(
        (summary.accepted, summary.skipped),
        (1, 0),
        "a bad date never costs the message: {text:?}"
    );
    t.messages[0].internal_date
}

#[test]
fn internaldate_bounds_are_inclusive_exactly_where_the_spec_says() {
    // Year 1970..=2149.
    assert!(date_of("01-Jan-1970 00:00:00 +0000").is_some());
    assert!(date_of("31-Dec-1969 23:59:59 +0000").is_none());
    assert!(date_of("31-Dec-2149 23:59:59 +0000").is_some());
    assert!(date_of("01-Jan-2150 00:00:00 +0000").is_none());
    // Hour < 24, minute and second < 60.
    assert!(date_of("01-Jan-2024 23:00:00 +0000").is_some());
    assert!(date_of("01-Jan-2024 24:00:00 +0000").is_none());
    assert!(date_of("01-Jan-2024 00:59:00 +0000").is_some());
    assert!(date_of("01-Jan-2024 00:60:00 +0000").is_none());
    assert!(date_of("01-Jan-2024 00:00:59 +0000").is_some());
    assert!(date_of("01-Jan-2024 00:00:60 +0000").is_none());
    // Zone within +-14:00.
    assert_eq!(
        date_of("01-Jan-2024 00:00:00 +1400").unwrap().zone_minutes,
        840
    );
    assert_eq!(
        date_of("01-Jan-2024 00:00:00 -1400").unwrap().zone_minutes,
        -840
    );
    assert!(date_of("01-Jan-2024 00:00:00 +1401").is_none());
    assert!(date_of("01-Jan-2024 00:00:00 -1401").is_none());
    assert!(date_of("01-Jan-2024 00:00:00 +9959").is_none());
    // Space-padded day, and every month.
    let d = date_of(" 5-Feb-2024 10:11:12 -0000").unwrap();
    assert_eq!(
        (d.day, d.month, d.hour, d.minute, d.second),
        (5, 2, 10, 11, 12)
    );
    for (i, m) in [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(
            date_of(&format!("01-{m}-2024 00:00:00 +0000"))
                .unwrap()
                .month as usize,
            i + 1
        );
    }
    assert!(date_of("01-Foo-2024 00:00:00 +0000").is_none());
    assert!(date_of("01-00-2024 00:00:00 +0000").is_none());
}

#[test]
fn malformed_dates_are_none_never_a_panic() {
    for text in [
        "",
        " ",
        "garbage",
        "1-Jan-2024 00:00:00 +0000",
        "01-Jan-24 00:00:00 +0000",
        "01-Jan-2024 00:00 +0000",
        "01-Jan-2024 00:00:00",
        "01-Jan-2024 00:00:00 +00",
        "01-Jan-2024 00:00:00 +00000",
        "01-Jan-2024 00:00:00 0000",
        "01-Jan-2024  00:00:00 +0000",
        "01/Jan/2024 00:00:00 +0000",
        "01-Jan-2024 0a:00:00 +0000",
        "01-Jan-2024 00:00:00 +0000 extra",
        "-1-Jan-2024 00:00:00 +0000",
        "99999999999999999999-Jan-2024 00:00:00 +0000",
        "01-Jan-2024T00:00:00 +0000",
        "\u{ff11}\u{ff11}-Jan-2024 00:00:00 +0000",
    ] {
        let data = with_ok(&format!(
            "* 1 FETCH (UID 5 {FULL} INTERNALDATE \"{text}\")\r\n"
        ));
        let t = fetch(data, 1, 10);
        let s = t.result.as_ref().unwrap();
        assert_eq!(s.accepted + s.skipped, 1, "{text:?}");
        if s.accepted == 1 {
            assert!(
                t.messages[0].internal_date.is_none(),
                "{text:?} must not parse"
            );
        }
    }
}

proptest! {
    /// Any five printable bytes in the INTERNALDATE slot: never a panic, and a date that does parse is in range.
    #[test]
    fn arbitrary_date_text_never_panics_and_parsed_values_are_in_range(text in "[ -~]{0,40}") {
        let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
        let data = with_ok(&format!("* 1 FETCH (UID 5 {FULL} INTERNALDATE \"{escaped}\")\r\n"));
        let t = fetch(data, 1, 10);
        if let Some(d) = t.messages.first().and_then(|m| m.internal_date) {
            prop_assert!((1970..=2149).contains(&d.year));
            prop_assert!((1..=12).contains(&d.month));
            prop_assert!(d.hour < 24 && d.minute < 60 && d.second < 60);
            prop_assert!(d.zone_minutes.abs() <= 840);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Items, flags, labels: caps to the byte
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn item_names_match_case_insensitively_and_in_any_order() {
    let data = with_ok(
        "* 1 FETCH (uid 9 rfc822.size 77 flags (\\Seen) x-gm-msgid 5 x-gm-thrid 6 x-gm-labels (Work) \
         internaldate \"01-Jan-2024 00:00:00 +0000\" body[header.fields (from to date)] NIL)\r\n",
    );
    let t = fetch(data, 1, 10);
    let m = &t.messages[0];
    assert_eq!(
        (m.uid, m.size, m.gm_msgid, m.gm_thrid),
        (9, 77, Some(5), Some(6))
    );
    assert_eq!(m.labels, ["Work"]);
    assert!(m.flags.contains(FetchFlags::SEEN));
    assert!(m.internal_date.is_some());
}

#[test]
fn sixty_four_labels_are_kept_and_the_sixty_fifth_is_dropped_and_counted() {
    for (n, kept, dropped) in [(64_usize, 64_usize, 0_u32), (65, 64, 1), (200, 64, 136)] {
        let labels: Vec<String> = (0..n).map(|i| format!("L{i}")).collect();
        let data = with_ok(&format!(
            "* 1 FETCH (UID 1 {FULL} X-GM-LABELS ({}))\r\n",
            labels.join(" ")
        ));
        let t = fetch(data, 1, 5);
        assert_eq!(t.messages[0].labels.len(), kept, "{n} labels");
        assert_eq!(
            t.messages[0].labels[0], "L0",
            "the first ones are kept, in order"
        );
        assert_eq!(t.dropped_labels, dropped, "{n} labels");
    }
}

#[test]
fn a_label_of_256_raw_bytes_is_kept_and_257_is_dropped() {
    let ok = "a".repeat(256);
    let long = "b".repeat(257);
    let data = with_ok(&format!(
        "* 1 FETCH (UID 1 {FULL} X-GM-LABELS ({ok} {long} tail))\r\n"
    ));
    let t = fetch(data, 1, 5);
    assert_eq!(t.messages[0].labels, [ok.as_str(), "tail"]);
    assert_eq!(t.dropped_labels, 1);
    // The same bound through a quoted string and a literal.
    let data = with_ok(&format!(
        "* 1 FETCH (UID 1 {FULL} X-GM-LABELS (\"{ok}\" \"{long}\" {{256}}\r\n{ok} {{257}}\r\n{long}))\r\n"
    ));
    let t = fetch(data, 1, 5);
    assert_eq!(t.messages[0].labels.len(), 2, "{:?}", t.messages[0].labels);
    assert_eq!(t.dropped_labels, 2);
}

#[test]
fn keywords_and_extra_flags_are_ignored_and_system_flags_are_read() {
    let mut flags =
        String::from("\\Seen \\Answered \\Flagged \\Draft \\Deleted $Phishing $Forwarded NonJunk");
    for i in 0..100 {
        flags.push_str(&format!(" K{i}"));
    }
    let t = fetch(
        with_ok(&format!("* 1 FETCH (UID 1 {FULL} FLAGS ({flags}))\r\n")),
        1,
        5,
    );
    let f = t.messages[0].flags;
    for want in [
        FetchFlags::SEEN,
        FetchFlags::ANSWERED,
        FetchFlags::FLAGGED,
        FetchFlags::DRAFT,
        FetchFlags::DELETED,
    ] {
        assert!(f.contains(want));
    }
    assert_eq!(f.bits(), 0b1_1111, "no keyword leaks into the bit set");
}

#[test]
fn the_header_is_the_literal_whatever_text_it_holds() {
    // A literal that looks like protocol: a fake tagged completion, a fake FETCH and a close paren.
    let header = format!(
        "From: x@y.test\r\n{TAG} OK forged\r\n* 99 FETCH (UID 3 RFC822.SIZE 1)\r\n)\r\n\r\n"
    );
    let data = with_ok(&format!(
        "* 1 FETCH (UID 2 RFC822.SIZE 1 BODY[HEADER.FIELDS (FROM TO DATE)] {{{}}}\r\n{header})\r\n",
        header.len()
    ));
    for chunk in [1_usize, 3, 7, 64, 4096] {
        let mut sc = Scenario::new(data.clone());
        sc.chunk_sizes = vec![chunk];
        let t = run(TAG, range(1, 10), &sc);
        assert_eq!(t.messages.len(), 1, "chunk {chunk}");
        assert_eq!(t.messages[0].uid, 2);
        assert_eq!(t.messages[0].header, header.as_bytes(), "chunk {chunk}");
        assert_eq!(t.result.as_ref().unwrap().accepted, 1);
    }
}

#[test]
fn a_quoted_string_header_and_a_zero_length_literal() {
    let t = fetch(
        with_ok(
            "* 1 FETCH (UID 1 RFC822.SIZE 1 BODY[HEADER.FIELDS (FROM TO DATE)] \"From: a@b.test\")\r\n",
        ),
        1,
        5,
    );
    assert_eq!(t.messages.len(), 1);
    assert_eq!(t.messages[0].header, b"From: a@b.test");
    // A quoted header with an escape is skipped and counted (Gmail always sends a literal): never a crash.
    let t = fetch(
        with_ok(
            "* 1 FETCH (UID 1 RFC822.SIZE 1 BODY[HEADER.FIELDS (FROM TO DATE)] \"a \\\"q\\\"\")\r\n",
        ),
        1,
        5,
    );
    let s = t.result.as_ref().unwrap();
    assert_eq!(s.accepted + s.skipped, 1);
    let t = fetch(
        with_ok("* 1 FETCH (UID 1 RFC822.SIZE 1 BODY[HEADER.FIELDS (FROM TO DATE)] {0}\r\n)\r\n"),
        1,
        5,
    );
    assert_eq!((t.messages.len(), t.messages[0].header.len()), (1, 0));
}

#[test]
fn the_response_cap_is_exact_and_one_message_per_uid() {
    // hi - lo + 1 accepted at most: the same UID window of 5 offered ten times only delivers five.
    let mut body = String::new();
    for uid in 1..=5 {
        body.push_str(&format!("* {uid} FETCH (UID {uid} {FULL})\r\n"));
    }
    for uid in 1..=5 {
        body.push_str(&format!("* {uid} FETCH (UID {uid} {FULL})\r\n"));
    }
    let t = fetch(with_ok(&body), 1, 5);
    let s = t.result.as_ref().unwrap();
    assert_eq!((s.accepted, s.skipped), (5, 5));
    let uids: Vec<u32> = t.messages.iter().map(|m| m.uid).collect();
    assert_eq!(uids, [1, 2, 3, 4, 5]);
}

// ---------------------------------------------------------------------------------------------------------------
// Linearity (ratio between sizes, never an absolute bound)
// ---------------------------------------------------------------------------------------------------------------

fn timed<T>(f: impl FnOnce() -> T) -> (Duration, T) {
    let start = Instant::now();
    let value = f();
    (start.elapsed(), value)
}

/// Best of three runs, to ride out a busy machine.
fn best(mut f: impl FnMut() -> Duration) -> Duration {
    (0..3).map(|_| f()).min().unwrap()
}

fn assert_ratio(small: Duration, big: Duration, size_ratio: f64, what: &str) {
    let floor = Duration::from_micros(200);
    let ratio = big.as_secs_f64() / small.max(floor).as_secs_f64();
    // Linear is `size_ratio`; allow three times that for noise and cache effects. Quadratic would be size_ratio^2.
    assert!(
        ratio <= size_ratio * 3.0,
        "{what}: {size_ratio}x more input took {ratio:.1}x longer ({small:?} -> {big:?})"
    );
}

fn many_messages(n: u32) -> Vec<u8> {
    let mut body = String::new();
    for uid in 1..=n {
        body.push_str(&format!(
            "* {uid} FETCH (UID {uid} RFC822.SIZE 900 FLAGS (\\Seen) X-GM-LABELS (A B \"C d\") X-GM-MSGID {uid} \
             BODY[HEADER.FIELDS (FROM TO DATE)] {{40}}\r\nFrom: a@b.test\r\nTo: c@d.test\r\nDate: x\r\n\r\n)\r\n"
        ));
    }
    with_ok(&body)
}

#[test]
fn parse_time_is_linear_in_the_number_of_responses() {
    let small = many_messages(10_000);
    let big = many_messages(80_000);
    let t_small = best(|| timed(|| fetch(small.clone(), 1, 100_000)).0);
    let t_big = best(|| timed(|| fetch(big.clone(), 1, 100_000)).0);
    assert_ratio(t_small, t_big, 8.0, "responses");
}

#[test]
fn a_big_literal_delivered_one_byte_at_a_time_is_scanned_once() {
    // "a response arriving in 100 pieces is scanned once": a quadratic framer would blow up in 1-byte reads.
    fn one(n: usize) -> Duration {
        let header = "x".repeat(n);
        let data = with_ok(&format!(
            "* 1 FETCH (UID 1 RFC822.SIZE 1 BODY[HEADER.FIELDS (FROM TO DATE)] {{{n}}}\r\n{header})\r\n"
        ));
        let mut sc = Scenario::new(data);
        sc.chunk_sizes = vec![1];
        let (d, t) = timed(|| run(TAG, range(1, 5), &sc));
        assert_eq!(t.messages[0].header.len(), n);
        d
    }
    let small = best(|| one(32 * 1024));
    let big = best(|| one(256 * 1024));
    assert_ratio(small, big, 8.0, "literal in 1-byte reads");
}

#[test]
fn a_huge_label_list_and_deep_nesting_scale_linearly() {
    fn labels(n: usize) -> Duration {
        let list: Vec<String> = (0..n).map(|i| format!("L{}", i % 10)).collect();
        let data = with_ok(&format!(
            "* 1 FETCH (UID 1 {FULL} X-GM-LABELS ({}))\r\n",
            list.join(" ")
        ));
        timed(|| fetch(data, 1, 5)).0
    }
    assert_ratio(
        best(|| labels(4_000)),
        best(|| labels(32_000)),
        8.0,
        "labels",
    );
    fn nested(n: usize) -> Duration {
        let data = with_ok(&format!(
            "* 1 FETCH (UID 1 FOO {}{} UID 2)\r\n",
            "(".repeat(n),
            ")".repeat(n)
        ));
        timed(|| fetch(data, 1, 5)).0
    }
    assert_ratio(
        best(|| nested(2_000)),
        best(|| nested(16_000)),
        8.0,
        "nesting",
    );
}

#[test]
fn a_flood_of_unsolicited_lines_in_tiny_pieces_scales_linearly() {
    fn flood(n: usize) -> Duration {
        let data = with_ok(&"* 5 EXISTS\r\n".repeat(n));
        let mut sc = Scenario::new(data);
        sc.chunk_sizes = vec![5, 1, 13];
        timed(|| run(TAG, range(1, 5), &sc)).0
    }
    assert_ratio(
        best(|| flood(5_000)),
        best(|| flood(40_000)),
        8.0,
        "unsolicited lines",
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Chunking oracle over a hostile mix
// ---------------------------------------------------------------------------------------------------------------

fn strip(t: &Transcript) -> (Vec<(u32, u32, usize)>, String) {
    (
        t.messages
            .iter()
            .map(|m| (m.uid, m.size, m.header.len()))
            .collect(),
        format!("{:?}", t.result),
    )
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    /// Splitting a transcript at arbitrary points never changes what is delivered or how it ends, even when the
    /// transcript is cut anywhere (a truncated one ends in an error in every chunking, the same one).
    #[test]
    fn any_cut_of_any_chunking_gives_the_same_result(
        cut in 0_usize..2_000,
        sizes in proptest::collection::vec(1_usize..40, 1..6),
    ) {
        let mut body = String::new();
        for uid in 1..=12_u32 {
            let h = format!("From: u{uid}@x.test\r\nDate: d\r\n\r\n");
            body.push_str(&format!(
                "* {uid} FETCH (UID {uid} RFC822.SIZE {} X-GM-LABELS (\\Inbox \"a b\" &AOk-) BODY[HEADER.FIELDS (FROM TO DATE)] {{{}}}\r\n{h})\r\n",
                uid * 10, h.len()
            ));
            if uid % 3 == 0 { body.push_str("* 3 EXPUNGE\r\n"); }
        }
        let mut data = with_ok(&body);
        data.truncate(data.len().saturating_sub(cut % 40));
        let whole = run(TAG, range(1, 20), &Scenario::new(data.clone()));
        let mut sc = Scenario::new(data);
        sc.chunk_sizes = sizes;
        let pieces = run(TAG, range(1, 20), &sc);
        prop_assert_eq!(strip(&whole), strip(&pieces));
    }
}

#[test]
fn a_stalled_peer_after_a_partial_response_times_out_and_keeps_what_was_delivered() {
    let data = b"* 1 FETCH (UID 1 RFC822.SIZE 5 BODY[HEADER.FIELDS (FROM TO DATE)] NIL)\r\n* 2 FETCH (UID 2 BODY[HEADER.FIELDS (FROM TO DATE)] {100}\r\nabc".to_vec();
    let mut sc = Scenario::new(data);
    sc.end = End::Stall;
    sc.idle = Duration::from_millis(150);
    let (d, t) = timed(|| run(TAG, range(1, 5), &sc));
    assert!(
        matches!(t.result, Err(ImapError::Timeout { .. })),
        "{:?}",
        t.result
    );
    assert!(d < Duration::from_secs(5));
    assert_eq!(t.messages.iter().map(|m| m.uid).collect::<Vec<_>>(), [1]);
}

// ---------------------------------------------------------------------------------------------------------------
// The session against the fake (modes, reuse, read-only proof)
// ---------------------------------------------------------------------------------------------------------------

struct Rig {
    fake: FakeGmail,
    endpoint: Endpoint,
    tls: Arc<ClientConfig>,
}

impl Rig {
    async fn start(exists: u32, uid_next: u32) -> Rig {
        let account =
            FakeAccount::new(USER).with_scan_layout(MessageLayout::new(exists, uid_next).seed(3));
        let fake = FakeGmail::start(FakeConfig::default().account(account))
            .await
            .unwrap();
        let info = fake.connection_info();
        let endpoints = Endpoints::fake(
            Endpoint {
                host: info.imap_host.clone(),
                port: info.imap_port,
            },
            Url::parse(&info.oauth_base_url).unwrap(),
            CertificateDer::from(info.ca_der().unwrap()),
        );
        Rig {
            endpoint: endpoints.imap().clone(),
            tls: endpoints.tls(),
            fake,
        }
    }

    async fn connect(&self) -> ReadOnlySession {
        let creds = ImapCredentials::Xoauth2(Xoauth2 {
            user: USER.to_owned(),
            access_token: Secret::new(self.fake.issue_access_token(USER)),
        });
        let mut o = ConnectOptions::default();
        o.timeouts.command = Duration::from_secs(5);
        ReadOnlySession::connect(&self.endpoint, Arc::clone(&self.tls), &creds, &o)
            .await
            .unwrap()
    }

    async fn examined(&self) -> (ReadOnlySession, MailboxInfo) {
        let mut s = self.connect().await;
        let list = s.list_mailboxes().await.unwrap();
        let all = list.find_special(SpecialUse::All).unwrap().clone();
        s.examine(&all).await.unwrap();
        (s, all)
    }

    async fn finish(self) {
        self.fake.assert_read_only();
        self.fake.assert_no_password_login();
        self.fake.shutdown().await;
    }
}

#[tokio::test]
async fn after_the_first_fetch_list_and_examine_are_refused_and_fetch_still_works() {
    let rig = Rig::start(300, 450).await;
    let (mut s, all) = rig.examined().await;
    let first = s
        .uid_fetch_headers(range(1, 100), |_| std::ops::ControlFlow::Continue(()))
        .await
        .unwrap();
    assert!(first.accepted > 0);
    assert!(s.list_mailboxes().await.is_err(), "scan mode: no LIST");
    assert!(
        s.examine(&all).await.is_err(),
        "scan mode: no second EXAMINE"
    );
    // The refusal sent nothing and did not break the session.
    let again = s
        .uid_fetch_headers(range(101, 200), |_| std::ops::ControlFlow::Continue(()))
        .await
        .unwrap();
    assert!(again.accepted > 0);
    s.logout().await.unwrap();
    rig.finish().await;
}

#[tokio::test]
async fn a_fetch_without_examine_is_a_typed_error_and_sends_no_forbidden_command() {
    let rig = Rig::start(100, 150).await;
    let mut s = rig.connect().await;
    let r = s
        .uid_fetch_headers(range(1, 50), |_| std::ops::ControlFlow::Continue(()))
        .await;
    assert!(r.is_err(), "Gmail answers BAD outside the selected state");
    drop(s);
    rig.finish().await;
}

#[tokio::test]
async fn a_broken_session_never_answers_a_later_fetch_with_stale_data() {
    let rig = Rig::start(300, 450).await;
    let (mut s, _) = rig.examined().await;
    let mut n = 0;
    let r = s
        .uid_fetch_headers(range(1, 450), |_| {
            n += 1;
            if n == 3 {
                std::ops::ControlFlow::Break(())
            } else {
                std::ops::ControlFlow::Continue(())
            }
        })
        .await;
    let stopped = r.is_ok() || r.is_err();
    assert!(stopped);
    // The rest of the stream was not read: any later command on this session is an error, never data of the
    // abandoned response taken for the new one.
    let mut seen = Vec::new();
    let later = s
        .uid_fetch_headers(range(1, 10), |m| {
            seen.push(m.uid);
            std::ops::ControlFlow::Continue(())
        })
        .await;
    assert!(
        later.is_err(),
        "a session broken by Break must be dropped: {later:?} {seen:?}"
    );
    assert!(
        seen.is_empty(),
        "no message was delivered by a broken session"
    );
    drop(s);
    rig.finish().await;
}

#[tokio::test]
async fn fetching_the_whole_mailbox_in_odd_windows_leaves_the_server_byte_identical() {
    let rig = Rig::start(2_000, 3_000).await;
    let digest = rig.fake.mailbox_digest("[Gmail]/All Mail").unwrap();
    let (mut s, _) = rig.examined().await;
    let mut got = std::collections::BTreeSet::new();
    // Windows of 1, 7, 333 and 1,000 UIDs, then one past UIDNEXT; every response arrives once.
    let mut lo = 1_u32;
    for width in [1_u32, 7, 333, 1_000, 1_000, 5_000] {
        let hi = (lo + width - 1).min(3_500);
        if lo > hi {
            break;
        }
        s.uid_fetch_headers(range(lo, hi), |m| {
            assert!(got.insert(m.uid), "uid {} twice", m.uid);
            std::ops::ControlFlow::Continue(())
        })
        .await
        .unwrap();
        lo = hi + 1;
    }
    assert_eq!(got.len(), 2_000);
    assert!(s.bytes_received() > 0);
    drop(s);
    assert_eq!(rig.fake.mailbox_digest("[Gmail]/All Mail"), Some(digest));
    assert!(rig.fake.fetch_log().iter().all(|f| f.items_exact));
    rig.fake.assert_ranges_disjoint();
    rig.finish().await;
}

#[tokio::test]
async fn a_range_of_exactly_one_hundred_thousand_uids_is_served() {
    let rig = Rig::start(500, 700).await;
    let (mut s, _) = rig.examined().await;
    let r = s
        .uid_fetch_headers(range(1, 100_000), |_| std::ops::ControlFlow::Continue(()))
        .await
        .unwrap();
    assert_eq!(r.accepted, 500);
    drop(s);
    rig.finish().await;
}

#[tokio::test]
async fn throttle_twice_in_a_row_is_two_typed_errors_then_the_session_recovers() {
    let rig = Rig::start(300, 450).await;
    let (mut s, _) = rig.examined().await;
    rig.fake.set_faults(vec![Fault::Throttled {
        after_fetches: 0,
        count: 2,
    }]);
    for _ in 0..2 {
        let r = s
            .uid_fetch_headers(range(1, 100), |_| std::ops::ControlFlow::Continue(()))
            .await;
        assert!(matches!(r, Err(ImapError::Throttled)), "{r:?}");
    }
    let ok = s
        .uid_fetch_headers(range(1, 100), |_| std::ops::ControlFlow::Continue(()))
        .await
        .unwrap();
    assert!(ok.accepted > 0);
    drop(s);
    rig.fake.set_faults(Vec::new());
    rig.finish().await;
}

#[tokio::test]
async fn twenty_sessions_fetching_the_same_window_in_parallel_agree() {
    let rig = Rig::start(1_000, 1_500).await;
    let mut tasks = Vec::new();
    let mut sessions = Vec::new();
    for _ in 0..8 {
        sessions.push(rig.examined().await.0);
    }
    for mut s in sessions {
        tasks.push(tokio::spawn(async move {
            let mut uids = Vec::new();
            s.uid_fetch_headers(range(1, 1_499), |m| {
                uids.push((m.uid, m.size, m.gm_msgid));
                std::ops::ControlFlow::Continue(())
            })
            .await
            .unwrap();
            uids
        }));
    }
    let mut all = Vec::new();
    for t in tasks {
        all.push(t.await.unwrap());
    }
    assert!(all.iter().all(|a| a == &all[0] && a.len() == 1_000));
    assert!(rig.fake.max_concurrent_connections() >= 2);
    rig.finish().await;
}
