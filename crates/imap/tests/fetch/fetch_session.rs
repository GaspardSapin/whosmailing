//! `ReadOnlySession::uid_fetch_headers` against the fake Gmail over real TLS sockets (spec 04 section 16, row
//! `imap`): the same `async-imap` client up to `EXAMINE`, the same guard, the `FetchReader` after it. Every test
//! ends with `assert_read_only` and `assert_no_password_login`. The unsolicited line split across the `EXAMINE`
//! answer needs a scripted peer and is a unit test of `session.rs`.

use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::Duration;

use url::Url;
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, FakeGmail, Fault, FetchStatus, MessageLayout, PoisonKind,
};
use whosmailing_imap::{
    ConnectOptions, FetchFlags, ImapCredentials, ImapError, InternalDate, MailboxInfo,
    ReadOnlySession, SpecialUse, Timeouts, UidRange, Xoauth2,
};
use whosmailing_net::{CertificateDer, ClientConfig, Endpoint, Endpoints, Secret};

const USER: &str = "a@gmail.com";
/// The decoded name of the scanned mailbox of an English account.
const ALL_MAIL: &str = "[Gmail]/All Mail";

struct Rig {
    fake: FakeGmail,
    endpoint: Endpoint,
    tls: Arc<ClientConfig>,
}

impl Rig {
    async fn start(layout: MessageLayout) -> Rig {
        let account = FakeAccount::new(USER).with_scan_layout(layout);
        Rig::with_config(FakeConfig::default().account(account)).await
    }

    async fn with_config(config: FakeConfig) -> Rig {
        let fake = FakeGmail::start(config).await.expect("fake");
        let info = fake.connection_info();
        let endpoints = Endpoints::fake(
            Endpoint {
                host: info.imap_host.clone(),
                port: info.imap_port,
            },
            Url::parse(&info.oauth_base_url).expect("base URL"),
            CertificateDer::from(info.ca_der().expect("CA certificate")),
        );
        Rig {
            endpoint: endpoints.imap().clone(),
            tls: endpoints.tls(),
            fake,
        }
    }

    async fn connect(&self, opts: &ConnectOptions) -> Result<ReadOnlySession, ImapError> {
        let creds = ImapCredentials::Xoauth2(Xoauth2 {
            user: USER.to_owned(),
            access_token: Secret::new(self.fake.issue_access_token(USER)),
        });
        ReadOnlySession::connect(&self.endpoint, Arc::clone(&self.tls), &creds, opts).await
    }

    /// A session with `\All` examined, ready for `uid_fetch_headers`.
    async fn examined(&self, opts: &ConnectOptions) -> ReadOnlySession {
        let mut session = self.connect(opts).await.expect("connect");
        let list = session.list_mailboxes().await.expect("list");
        let all: MailboxInfo = list.find_special(SpecialUse::All).expect("\\All").clone();
        session.examine(&all).await.expect("examine");
        session
    }

    async fn finish(self) {
        self.fake.assert_read_only();
        self.fake.assert_no_password_login();
        self.fake.shutdown().await;
    }
}

fn range(lo: u32, hi: u32) -> UidRange {
    UidRange::new(lo, hi).expect("range")
}

fn opts_with_command(timeout: Duration) -> ConnectOptions {
    ConnectOptions {
        timeouts: Timeouts {
            command: timeout,
            ..Timeouts::default()
        },
        ..ConnectOptions::default()
    }
}

/// An owned copy of what the callback saw.
#[derive(Debug)]
struct Seen {
    uid: u32,
    size: u32,
    internal_date: Option<InternalDate>,
    flags: FetchFlags,
    gm_msgid: Option<u64>,
    gm_thrid: Option<u64>,
    labels: Vec<String>,
    header: Vec<u8>,
}

async fn fetch_all(
    session: &mut ReadOnlySession,
    lo: u32,
    hi: u32,
    seen: &mut Vec<Seen>,
) -> Result<whosmailing_imap::FetchSummary, ImapError> {
    session
        .uid_fetch_headers(range(lo, hi), |m| {
            seen.push(Seen {
                uid: m.uid,
                size: m.size,
                internal_date: m.internal_date,
                flags: m.flags,
                gm_msgid: m.gm_msgid,
                gm_thrid: m.gm_thrid,
                labels: m.labels.iter().map(|l| l.to_string()).collect(),
                header: m.header.to_vec(),
            });
            ControlFlow::Continue(())
        })
        .await
}

/// Unix seconds (UTC) of an `INTERNALDATE`.
fn utc_secs(d: InternalDate) -> i64 {
    let (y, m, day) = (i64::from(d.year), i64::from(d.month), i64::from(d.day));
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    days * 86_400 + i64::from(d.hour) * 3600 + i64::from(d.minute) * 60 + i64::from(d.second)
        - i64::from(d.zone_minutes) * 60
}

fn flags_of(names: &[&str]) -> FetchFlags {
    names.iter().fold(FetchFlags::empty(), |acc, name| {
        acc.union(match *name {
            "\\Seen" => FetchFlags::SEEN,
            "\\Answered" => FetchFlags::ANSWERED,
            "\\Flagged" => FetchFlags::FLAGGED,
            "\\Draft" => FetchFlags::DRAFT,
            "\\Deleted" => FetchFlags::DELETED,
            _ => FetchFlags::empty(),
        })
    })
}

#[tokio::test]
async fn twenty_thousand_messages_in_four_chunks_match_the_ground_truth_field_by_field() {
    // Sparse UIDs as a real account: 20,000 messages among 29,999 UIDs.
    let rig = Rig::start(MessageLayout::new(20_000, 30_000).seed(7)).await;
    let mut session = rig.examined(&ConnectOptions::default()).await;
    let before = session.bytes_received();

    let mut seen = Vec::new();
    let mut summaries = Vec::new();
    let windows = [
        (1, 7_500),
        (7_501, 15_000),
        (15_001, 22_500),
        (22_501, 29_999),
    ];
    for (lo, hi) in windows {
        summaries.push(
            fetch_all(&mut session, lo, hi, &mut seen)
                .await
                .expect("chunk"),
        );
    }

    let existing = rig.fake.existing_uids(ALL_MAIL);
    assert_eq!(existing.len(), 20_000);
    let got: Vec<u32> = seen.iter().map(|m| m.uid).collect();
    assert_eq!(got, existing, "every existing UID once, ascending");
    assert_eq!(summaries.iter().map(|s| s.accepted).sum::<u32>(), 20_000);
    assert_eq!(summaries.iter().map(|s| s.skipped).sum::<u32>(), 0);
    assert_eq!(summaries.iter().map(|s| s.dropped_labels).sum::<u32>(), 0);
    let bytes: u64 = summaries.iter().map(|s| s.bytes).sum();
    assert!(
        bytes > 0 && bytes <= session.bytes_received() - before,
        "{bytes}"
    );

    for m in &seen {
        let truth = rig.fake.message(ALL_MAIL, m.uid).expect("ground truth");
        assert_eq!(m.size, truth.size, "size of {}", m.uid);
        assert_eq!(m.flags, flags_of(&truth.flags), "flags of {}", m.uid);
        assert_eq!(m.labels, truth.labels, "labels of {}", m.uid);
        assert_eq!(m.gm_msgid, Some(truth.gm_msgid), "msgid of {}", m.uid);
        assert_eq!(m.gm_thrid, Some(truth.gm_thrid), "thrid of {}", m.uid);
        let date = m
            .internal_date
            .unwrap_or_else(|| panic!("date of {}", m.uid));
        assert_eq!(
            utc_secs(date),
            truth.internal_date as i64,
            "date of {}",
            m.uid
        );
        assert_eq!(i64::from(date.zone_minutes), i64::from(truth.zone_minutes));
        assert_eq!(m.header, truth.header, "header of {}", m.uid);
    }

    let log = rig.fake.fetch_log();
    assert_eq!(log.len(), 4);
    assert!(log.iter().all(|r| r.items_exact && !r.sets_seen));
    assert!(log.iter().all(|r| r.status == FetchStatus::Completed));
    rig.fake.assert_ranges_disjoint();
    session.logout().await.expect("logout in scan mode");
    rig.finish().await;
}

#[tokio::test]
async fn an_empty_range_and_a_range_past_the_end_are_ordinary_empty_answers() {
    let rig = Rig::start(MessageLayout::new(100, 200).seed(1)).await;
    let mut session = rig.examined(&ConnectOptions::default()).await;
    let mut seen = Vec::new();
    let summary = fetch_all(&mut session, 500, 600, &mut seen).await.unwrap();
    assert_eq!((summary.accepted, summary.skipped), (0, 0));
    assert!(seen.is_empty());
    let summary = fetch_all(&mut session, 1, 199, &mut seen).await.unwrap();
    assert_eq!(summary.accepted, 100);
    rig.finish().await;
}

#[tokio::test]
async fn the_callback_can_stop_the_command_and_the_session_is_then_broken() {
    let rig = Rig::start(MessageLayout::new(500, 600).seed(2)).await;
    let mut session = rig.examined(&ConnectOptions::default()).await;
    let mut uids = Vec::new();
    let summary = session
        .uid_fetch_headers(range(1, 599), |m| {
            uids.push(m.uid);
            if uids.len() == 5 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })
        .await
        .expect("a stop is not an error");
    assert_eq!(uids.len(), 5);
    assert_eq!(summary.accepted, 5);
    let again = session
        .uid_fetch_headers(range(1, 10), |_| ControlFlow::Continue(()))
        .await;
    assert!(matches!(again, Err(ImapError::Protocol(_))), "{again:?}");
    drop(session);
    rig.finish().await;
}

#[tokio::test]
async fn throttled_is_a_typed_error_and_the_same_connection_goes_on() {
    let rig = Rig::start(MessageLayout::new(300, 400).seed(3)).await;
    rig.fake.set_faults(vec![Fault::Throttled {
        after_fetches: 1,
        count: 2,
    }]);
    let mut session = rig.examined(&ConnectOptions::default()).await;
    let mut seen = Vec::new();
    assert!(fetch_all(&mut session, 1, 399, &mut seen).await.is_ok());
    for _ in 0..2 {
        let throttled = fetch_all(&mut session, 1, 399, &mut seen).await;
        assert!(
            matches!(throttled, Err(ImapError::Throttled)),
            "{throttled:?}"
        );
        assert_eq!(throttled.unwrap_err().code(), "networkUnavailable");
    }
    seen.clear();
    let summary = fetch_all(&mut session, 1, 399, &mut seen).await.unwrap();
    assert_eq!(summary.accepted, 300);
    let statuses: Vec<FetchStatus> = rig.fake.fetch_log().iter().map(|r| r.status).collect();
    assert_eq!(
        statuses,
        [
            FetchStatus::Completed,
            FetchStatus::Throttled,
            FetchStatus::Throttled,
            FetchStatus::Completed
        ]
    );
    rig.finish().await;
}

#[tokio::test]
async fn a_connection_dropped_in_the_middle_of_a_literal_is_a_network_error_and_a_new_one_works() {
    let rig = Rig::start(MessageLayout::new(400, 500).seed(4)).await;
    rig.fake.set_faults(vec![Fault::DropMidFetch {
        after_messages: 10,
        times: 1,
    }]);
    let mut session = rig.examined(&ConnectOptions::default()).await;
    let mut seen = Vec::new();
    let result = fetch_all(&mut session, 1, 499, &mut seen).await;
    assert!(matches!(result, Err(ImapError::Network(_))), "{result:?}");
    assert_eq!(
        seen.len(),
        10,
        "what was delivered before the cut stays delivered"
    );
    let after = fetch_all(&mut session, 1, 499, &mut seen).await;
    assert!(
        matches!(after, Err(ImapError::Protocol(_))),
        "a broken session refuses: {after:?}"
    );
    drop(session);

    // A fresh connection, as the engine does, fetches everything.
    let mut session = rig.examined(&ConnectOptions::default()).await;
    seen.clear();
    let summary = fetch_all(&mut session, 1, 499, &mut seen).await.unwrap();
    assert_eq!(summary.accepted, 400);
    assert_eq!(
        rig.fake.fetch_log().last().unwrap().status,
        FetchStatus::Completed
    );
    rig.finish().await;
}

#[tokio::test]
async fn a_silent_fetch_is_a_timeout_not_a_hang() {
    let rig = Rig::start(MessageLayout::new(50, 100).seed(5)).await;
    let mut session = rig
        .examined(&opts_with_command(Duration::from_millis(500)))
        .await;
    rig.fake.set_faults(vec![Fault::FetchDelay(3_000)]);
    let mut seen = Vec::new();
    let started = std::time::Instant::now();
    let result = fetch_all(&mut session, 1, 99, &mut seen).await;
    assert!(
        matches!(result, Err(ImapError::Timeout { op: "command" })),
        "{result:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(2));
    drop(session);
    rig.finish().await;
}

#[tokio::test]
async fn too_many_connections_is_a_server_bye_at_connect() {
    let rig = Rig::start(MessageLayout::new(10, 20).seed(6)).await;
    rig.fake.set_faults(vec![Fault::ByeTooMany { over: 1 }]);
    let first = rig
        .connect(&ConnectOptions::default())
        .await
        .expect("first connection");
    let second = rig.connect(&ConnectOptions::default()).await;
    assert!(
        matches!(second, Err(ImapError::ServerBye)),
        "{:?}",
        second.err()
    );
    drop(first);
    rig.finish().await;
}

/// Runs the fetch of every UID of a 200-message mailbox with `kind` poisoning the message at index 50.
async fn poisoned(
    kind: PoisonKind,
) -> (
    Result<whosmailing_imap::FetchSummary, ImapError>,
    Vec<u32>,
    u32,
) {
    let rig = Rig::start(MessageLayout::new(200, 300).seed(9)).await;
    let uids = rig.fake.existing_uids(ALL_MAIL);
    let poison = uids[50];
    rig.fake
        .set_faults(vec![Fault::PoisonUid { uid: poison, kind }]);
    let mut session = rig.examined(&ConnectOptions::default()).await;
    let mut seen = Vec::new();
    let result = fetch_all(&mut session, 1, 299, &mut seen).await;
    let got: Vec<u32> = seen.iter().map(|m| m.uid).collect();
    assert!(
        got.windows(2).all(|w| w[0] < w[1]),
        "strictly increasing: {kind:?}"
    );
    drop(session);
    rig.finish().await;
    (result, got, poison)
}

#[tokio::test]
async fn a_poisoned_message_is_skipped_and_every_other_one_arrives() {
    for kind in [
        PoisonKind::BadNumber,
        PoisonKind::DuplicateUid,
        PoisonKind::OutOfRangeUid,
    ] {
        let (result, got, poison) = poisoned(kind).await;
        let summary = result.unwrap_or_else(|e| panic!("{kind:?}: {e:?}"));
        match kind {
            PoisonKind::BadNumber => {
                assert!(!got.contains(&poison), "{kind:?}");
                assert_eq!((summary.accepted, summary.skipped), (199, 1), "{kind:?}");
            }
            _ => {
                assert!(got.contains(&poison), "{kind:?}");
                assert_eq!(summary.accepted, 200, "{kind:?}");
                assert_eq!(summary.skipped, 1, "{kind:?}");
            }
        }
    }
}

#[tokio::test]
async fn a_tolerable_unknown_item_does_not_cost_the_message() {
    let (result, got, poison) = poisoned(PoisonKind::UnknownItem).await;
    let summary = result.unwrap();
    assert!(got.contains(&poison));
    assert_eq!((summary.accepted, summary.skipped), (200, 0));
}

#[tokio::test]
async fn a_literal_of_two_gibibytes_is_refused_before_its_bytes_and_the_session_breaks() {
    let (result, got, poison) = poisoned(PoisonKind::OversizeLiteral).await;
    assert!(
        matches!(result, Err(ImapError::TooLarge("literal"))),
        "{result:?}"
    );
    assert!(!got.contains(&poison));
    // The guard under the reader fails the whole read that holds the announcement, so the messages that
    // arrived in that read are lost with it: the chunk is discarded on any error anyway.
    assert!(got.len() <= 50, "{}", got.len());
}

#[tokio::test]
async fn a_garbage_response_never_panics_and_never_delivers_the_poisoned_message() {
    let (result, got, poison) = poisoned(PoisonKind::Garbage).await;
    assert!(!got.contains(&poison));
    // Either the garbage was skipped (the rest arrived) or the command failed with a typed error.
    match result {
        Ok(summary) => assert!(summary.accepted <= 199, "{summary:?}"),
        Err(error) => {
            let _ = error.code();
        }
    }
}
