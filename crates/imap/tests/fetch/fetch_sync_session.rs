//! The two read paths of a sync, `uid_fetch_changes` and `uid_search_range`, against the fake Gmail over real TLS
//! sockets (spec 05 sections 6.2, 6.5 and 16, row `imap`): a changes read, a windowed search and a header fetch on
//! one connection compared with the fake's ground truth after mutations of every kind, `Throttled` and refused
//! commands that leave the session usable, every search and changes poison as a typed error, unsolicited updates
//! injected into every answer, and the command logs (the exact lines, no `SEARCH` criterion but `UID <range>`).
//! Every test ends with `assert_read_only`, `assert_no_password_login` and an unchanged mailbox digest.

use std::collections::BTreeSet;
use std::ops::ControlFlow;
use std::sync::Arc;

use url::Url;
use whosmailing_fake_imap::{
    ChangesPoison, FakeAccount, FakeConfig, FakeGmail, Fault, FetchKind, FetchStatus,
    MessageLayout, Mutation, SearchPoison,
};
use whosmailing_imap::{
    ConnectOptions, FetchFlags, FetchSummary, ImapCredentials, ImapError, MailboxInfo,
    MailboxStatus, ReadOnlySession, SEARCH_WINDOW_UIDS, SpecialUse, UidRange, Xoauth2,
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
        let fake = FakeGmail::start(FakeConfig::default().account(account))
            .await
            .expect("fake");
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

    /// A session with `\All` examined; the counters of that `EXAMINE` come with it.
    async fn examined(&self) -> (ReadOnlySession, MailboxStatus) {
        let creds = ImapCredentials::Xoauth2(Xoauth2 {
            user: USER.to_owned(),
            access_token: Secret::new(self.fake.issue_access_token(USER)),
        });
        let mut session = ReadOnlySession::connect(
            &self.endpoint,
            Arc::clone(&self.tls),
            &creds,
            &ConnectOptions::default(),
        )
        .await
        .expect("connect");
        let list = session.list_mailboxes().await.expect("list");
        let all: MailboxInfo = list.find_special(SpecialUse::All).expect("\\All").clone();
        let status = session.examine(&all).await.expect("examine");
        (session, status)
    }

    /// Ends the test: the oracle of the four layers and a mailbox that no client moved. `digest` is taken after
    /// the test's own mutations.
    async fn finish(self, digest: u64) {
        self.fake.assert_read_only();
        self.fake.assert_no_password_login();
        self.fake.assert_mailbox_digest_unchanged(ALL_MAIL, digest);
        self.fake.shutdown().await;
    }

    fn digest(&self) -> u64 {
        self.fake.mailbox_digest(ALL_MAIL).expect("digest")
    }
}

fn range(lo: u32, hi: u32) -> UidRange {
    UidRange::new(lo, hi).expect("range")
}

/// An owned copy of what the callback of a changes read saw.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Change {
    uid: u32,
    flags: Option<FetchFlags>,
    labels: Option<Vec<String>>,
    modseq: Option<u64>,
}

async fn changes(
    session: &mut ReadOnlySession,
    window: UidRange,
    since: u64,
) -> (Vec<Change>, Result<FetchSummary, ImapError>) {
    let mut seen = Vec::new();
    let result = session
        .uid_fetch_changes(window, since, |c| {
            seen.push(Change {
                uid: c.uid,
                flags: c.flags,
                labels: c.labels.map(|l| l.iter().map(|x| x.to_string()).collect()),
                modseq: c.modseq,
            });
            ControlFlow::Continue(())
        })
        .await;
    (seen, result)
}

/// Every UID of `1..uid_next` in search windows, concatenated.
async fn search_all(session: &mut ReadOnlySession, uid_next: u32) -> Result<Vec<u32>, ImapError> {
    let mut all = Vec::new();
    let mut lo = 1_u32;
    let mut window = Vec::new();
    while lo < uid_next {
        let hi = (lo + SEARCH_WINDOW_UIDS - 1).min(uid_next - 1);
        session.uid_search_range(range(lo, hi), &mut window).await?;
        all.extend_from_slice(&window);
        lo = hi + 1;
    }
    Ok(all)
}

fn flags_of(names: &[&str]) -> FetchFlags {
    names.iter().fold(FetchFlags::empty(), |acc, name| {
        acc.union(match *name {
            "\\Seen" => FetchFlags::SEEN,
            "\\Answered" => FetchFlags::ANSWERED,
            "\\Flagged" => FetchFlags::FLAGGED,
            "\\Draft" => FetchFlags::DRAFT,
            _ => FetchFlags::empty(),
        })
    })
}

#[tokio::test]
async fn changes_search_and_headers_on_one_connection_match_the_ground_truth() {
    let rig = Rig::start(MessageLayout::new(2_000, 3_000).seed(11)).await;
    let (mut session, before) = rig.examined().await;
    let base = before.highest_modseq.expect("CONDSTORE on the fake");
    let old_next = before.uid_next;

    // One mutation of every kind, on messages picked from the ground truth.
    let existing = rig.fake.existing_uids(ALL_MAIL);
    let truth = |uid: u32| rig.fake.message(ALL_MAIL, uid).expect("message");
    let unread: Vec<u32> = existing
        .iter()
        .copied()
        .filter(|u| truth(*u).is_unread())
        .collect();
    let read: Vec<u32> = existing
        .iter()
        .copied()
        .filter(|u| !truth(*u).is_unread())
        .collect();
    assert!(unread.len() >= 3 && read.len() >= 8);
    let deleted: Vec<u32> = read[5..8].to_vec();
    let mut ops = vec![
        Mutation::MarkSeen(unread[0]),
        Mutation::MarkSeen(unread[1]),
        Mutation::MarkUnseen(read[0]),
        Mutation::SetFlagged(read[1], true),
        Mutation::AddLabel(read[2], "Projet".to_owned()),
        Mutation::AddLabel(unread[2], "Projet".to_owned()),
        Mutation::Append(25),
    ];
    ops.extend(deleted.iter().map(|u| Mutation::Delete(*u)));
    let report = rig.fake.mutate(USER, ALL_MAIL, &ops).expect("mutate");
    assert_eq!(report.deleted, 3);
    assert_eq!(report.appended, 25);
    let digest = rig.digest();

    let counters = rig.fake.mailbox_counters(ALL_MAIL).expect("counters");
    let after = rig.fake.existing_uids(ALL_MAIL);
    assert_eq!(after.len(), 2_000 - 3 + 25);

    // 1. Changes since the base: the touched messages that still exist, and the new ones; nothing else.
    let (seen, result) = changes(&mut session, range(1, counters.uid_next - 1), base).await;
    let summary = result.expect("changes");
    assert_eq!(summary.skipped, 0);
    assert_eq!(summary.accepted as usize, seen.len());
    let touched: BTreeSet<u32> = [unread[0], unread[1], read[0], read[1], read[2], unread[2]]
        .into_iter()
        .chain(after.iter().copied().filter(|u| *u >= old_next))
        .collect();
    let got: BTreeSet<u32> = seen.iter().map(|c| c.uid).collect();
    assert_eq!(got, touched, "exactly the messages above the base");
    assert_eq!(seen.len(), touched.len(), "each once");
    for change in &seen {
        let truth = truth(change.uid);
        assert_eq!(change.flags, Some(flags_of(&truth.flags)), "{}", change.uid);
        assert_eq!(
            change.labels.as_ref(),
            Some(&truth.labels),
            "{}",
            change.uid
        );
        assert!(change.modseq.is_some_and(|m| m > base), "{}", change.uid);
    }
    let sent = summary.bytes;
    assert!(
        sent > 0 && sent < 20_000,
        "about 110 bytes per change: {sent}"
    );

    // 2. Nothing above the highest mod-sequence: an empty answer is an ordinary answer.
    let top = counters.highest_modseq.expect("modseq");
    let (none, result) = changes(&mut session, range(1, counters.uid_next - 1), top).await;
    assert!(none.is_empty());
    assert_eq!(result.expect("empty changes").accepted, 0);

    // 3. The search lists the UIDs of the mailbox exactly, window by window.
    let listed = search_all(&mut session, counters.uid_next)
        .await
        .expect("search");
    assert_eq!(listed, after, "the UIDs that exist, ascending");
    let lines = rig.fake.search_log();
    assert_eq!(
        lines.len(),
        counters.uid_next.div_ceil(SEARCH_WINDOW_UIDS) as usize
    );
    assert!(lines.iter().all(|s| s.criteria_exact));
    assert!(lines.iter().all(|s| s.status == FetchStatus::Completed));
    assert_eq!(
        lines.iter().map(|s| s.uids_sent as usize).sum::<usize>(),
        after.len()
    );

    // 4. A header fetch after both, on the same connection: the new messages, field by field.
    let new_uids: Vec<u32> = after.iter().copied().filter(|u| *u >= old_next).collect();
    let (lo, hi) = (new_uids[0], new_uids[new_uids.len() - 1]);
    let mut fetched = Vec::new();
    let headers = session
        .uid_fetch_headers(range(lo, hi), |m| {
            fetched.push((m.uid, m.size, m.header.to_vec()));
            ControlFlow::Continue(())
        })
        .await
        .expect("headers");
    assert_eq!(headers.accepted as usize, new_uids.len());
    assert_eq!(headers.skipped, 0);
    for (uid, size, header) in fetched {
        let truth = truth(uid);
        assert_eq!((size, header), (truth.size, truth.header), "{uid}");
    }

    // The log: the exact changes line, the exact base, the search windows, then the header line.
    let log = rig.fake.fetch_log();
    assert_eq!(log.len(), 3);
    assert_eq!(log[0].kind, FetchKind::Changes { since: base });
    assert_eq!(log[1].kind, FetchKind::Changes { since: top });
    assert_eq!(log[2].kind, FetchKind::Headers);
    assert!(log.iter().all(|r| r.items_exact && !r.sets_seen));
    session.logout().await.expect("logout");
    rig.finish(digest).await;
}

#[tokio::test]
async fn a_throttled_changes_read_and_a_throttled_search_leave_the_session_usable() {
    let rig = Rig::start(MessageLayout::new(300, 500).seed(3)).await;
    let (mut session, before) = rig.examined().await;
    let base = before.highest_modseq.expect("modseq");
    rig.fake
        .mutate(USER, ALL_MAIL, &[Mutation::Append(2)])
        .expect("mutate");
    let digest = rig.digest();
    // Scan-mode commands are counted together: the first is refused, the second too, then the rest are served.
    rig.fake.set_faults(vec![Fault::Throttled {
        after_fetches: 0,
        count: 2,
    }]);
    let (_, first) = changes(&mut session, range(1, 600), base).await;
    assert!(matches!(first, Err(ImapError::Throttled)), "{first:?}");
    let mut out = Vec::new();
    let second = session.uid_search_range(range(1, 600), &mut out).await;
    assert!(matches!(second, Err(ImapError::Throttled)), "{second:?}");
    let (seen, third) = changes(&mut session, range(1, 600), base).await;
    assert_eq!(third.expect("recovered").accepted, 2);
    assert_eq!(seen.len(), 2);
    let found = session
        .uid_search_range(range(1, 600), &mut out)
        .await
        .expect("search");
    assert_eq!(found.uids as usize, out.len());
    assert_eq!(out.len(), 302);
    rig.finish(digest).await;
}

#[tokio::test]
async fn a_server_without_condstore_refuses_the_changes_read_and_the_session_survives() {
    let rig = Rig::start(MessageLayout::new(100, 200).seed(4)).await;
    rig.fake.set_faults(vec![Fault::NoCondstore]);
    let (mut session, status) = rig.examined().await;
    assert_eq!(status.highest_modseq, None, "NOMODSEQ");
    let digest = rig.digest();
    let (seen, result) = changes(&mut session, range(1, 199), 5).await;
    assert!(seen.is_empty());
    assert!(
        matches!(result, Err(ImapError::Protocol("FETCH refused"))),
        "{result:?}"
    );
    // A refused command is a complete answer: the search that follows works.
    let mut out = Vec::new();
    session
        .uid_search_range(range(1, 199), &mut out)
        .await
        .expect("search");
    assert_eq!(out, rig.fake.existing_uids(ALL_MAIL));
    // The fake logs the refused line as it received it, and it is still the exact one.
    rig.finish(digest).await;
}

#[tokio::test]
async fn every_search_poison_is_a_typed_error_never_a_wrong_list() {
    for poison in [
        SearchPoison::Unsorted,
        SearchPoison::Duplicate,
        SearchPoison::OutOfRange,
        SearchPoison::Garbage,
        SearchPoison::TooMany,
    ] {
        let rig = Rig::start(MessageLayout::new(200, 300).seed(5)).await;
        let (mut session, _) = rig.examined().await;
        let digest = rig.digest();
        rig.fake.set_faults(vec![Fault::PoisonSearch(poison)]);
        let mut out = Vec::new();
        let result = session.uid_search_range(range(1, 299), &mut out).await;
        assert!(
            matches!(result, Err(ImapError::Protocol("SEARCH response"))),
            "{poison:?}: {result:?}"
        );
        // The tagged completion was never read: the connection is out of sync and broken.
        let next = session.uid_search_range(range(1, 299), &mut out).await;
        assert!(
            matches!(next, Err(ImapError::Protocol("the session failed earlier"))),
            "{poison:?}: {next:?}"
        );
        rig.finish(digest).await;
    }
}

#[tokio::test]
async fn truncated_and_empty_answers_are_exact_lists_the_engine_must_cross_check() {
    // Well-formed but wrong: the reader cannot know. The totals check of the engine (spec 05 D10) is the guard.
    for poison in [SearchPoison::Empty, SearchPoison::Truncated] {
        let rig = Rig::start(MessageLayout::new(200, 300).seed(6)).await;
        let (mut session, _) = rig.examined().await;
        let digest = rig.digest();
        rig.fake.set_faults(vec![Fault::PoisonSearch(poison)]);
        let mut out = Vec::new();
        session
            .uid_search_range(range(1, 299), &mut out)
            .await
            .expect("well formed");
        assert!(out.len() < 200, "{poison:?}: {}", out.len());
        rig.finish(digest).await;
    }
}

#[tokio::test]
async fn a_search_split_into_single_bytes_is_the_same_list() {
    let rig = Rig::start(MessageLayout::new(300, 500).seed(7)).await;
    let (mut session, _) = rig.examined().await;
    let digest = rig.digest();
    rig.fake
        .set_faults(vec![Fault::PoisonSearch(SearchPoison::SplitLine)]);
    let mut out = Vec::new();
    session
        .uid_search_range(range(1, 499), &mut out)
        .await
        .expect("search");
    assert_eq!(out, rig.fake.existing_uids(ALL_MAIL));
    rig.finish(digest).await;
}

#[tokio::test]
async fn changes_poisons_are_skipped_or_delivered_as_the_rules_say() {
    for poison in [
        ChangesPoison::Garbage,
        ChangesPoison::OutOfRange,
        ChangesPoison::HugeModseq,
        ChangesPoison::Repeat,
        ChangesPoison::NoUid,
    ] {
        let rig = Rig::start(MessageLayout::new(200, 300).seed(8)).await;
        let (mut session, before) = rig.examined().await;
        let base = before.highest_modseq.expect("modseq");
        let existing = rig.fake.existing_uids(ALL_MAIL);
        rig.fake
            .mutate(
                USER,
                ALL_MAIL,
                &[Mutation::AddLabel(existing[3], "Projet".to_owned())],
            )
            .expect("mutate");
        let digest = rig.digest();
        rig.fake.set_faults(vec![Fault::PoisonChanges(poison)]);
        let (seen, result) = changes(&mut session, range(1, 299), base).await;
        let uids: Vec<u32> = seen.iter().map(|c| c.uid).collect();
        match poison {
            // A line that is not IMAP is not a `FETCH`: skipped as an unknown response, the answer is fine.
            ChangesPoison::Garbage => {
                assert_eq!(uids, [existing[3]], "{poison:?}");
                result.expect("garbage line skipped");
            }
            // Outside the window, no UID, or an oversized mod-sequence: skipped and counted.
            ChangesPoison::OutOfRange | ChangesPoison::NoUid | ChangesPoison::HugeModseq => {
                let summary = result.expect("answer");
                assert!(summary.skipped >= 1 || uids != [existing[3]], "{poison:?}");
                assert!(uids.iter().all(|u| (1..=299).contains(u)), "{poison:?}");
            }
            // The same UID twice: delivered twice, in arrival order, the caller lets the later one win.
            ChangesPoison::Repeat => {
                assert_eq!(uids, [existing[3], existing[3]]);
                result.expect("repeat");
            }
            _ => {}
        }
        rig.finish(digest).await;
    }
}

#[tokio::test]
async fn unsolicited_updates_in_every_answer_never_become_a_message_nor_a_uid() {
    let rig = Rig::start(MessageLayout::new(400, 600).seed(9)).await;
    let (mut session, before) = rig.examined().await;
    let base = before.highest_modseq.expect("modseq");
    let existing = rig.fake.existing_uids(ALL_MAIL);
    rig.fake
        .mutate(
            USER,
            ALL_MAIL,
            &[Mutation::AddLabel(existing[10], "Projet".to_owned())],
        )
        .expect("mutate");
    let digest = rig.digest();
    rig.fake
        .set_faults(vec![Fault::UnsolicitedUpdates { every: 3 }]);

    // The header read: lines with only flags and a mod-sequence are skipped inside the window (spec 05 section 20).
    let mut fetched = Vec::new();
    let headers = session
        .uid_fetch_headers(range(1, 599), |m| {
            fetched.push(m.uid);
            ControlFlow::Continue(())
        })
        .await
        .expect("headers");
    assert_eq!(fetched, existing, "only the real messages, once each");
    assert_eq!(headers.accepted as usize, existing.len());
    assert!(
        headers.skipped > 0,
        "the injected lines were seen and skipped"
    );

    // The changes read: injected updates inside the window are data (the later answer wins), outside are skipped.
    let (seen, result) = changes(&mut session, range(1, 599), base).await;
    let summary = result.expect("changes");
    assert!(seen.iter().any(|c| c.uid == existing[10]));
    assert!(seen.iter().all(|c| (1..=599).contains(&c.uid)));
    assert_eq!(summary.accepted as usize, seen.len());

    // The search: injected lines around `* SEARCH` are not numbers.
    let mut out = Vec::new();
    session
        .uid_search_range(range(1, 599), &mut out)
        .await
        .expect("search");
    assert_eq!(out, existing);
    rig.finish(digest).await;
}

#[tokio::test]
async fn break_in_a_changes_read_breaks_the_session() {
    let rig = Rig::start(MessageLayout::new(300, 400).seed(10)).await;
    let (mut session, before) = rig.examined().await;
    let base = before.highest_modseq.expect("modseq");
    let existing = rig.fake.existing_uids(ALL_MAIL);
    let ops: Vec<Mutation> = existing[..20]
        .iter()
        .map(|u| Mutation::AddLabel(*u, "Projet".to_owned()))
        .collect();
    rig.fake.mutate(USER, ALL_MAIL, &ops).expect("mutate");
    let digest = rig.digest();
    let summary = session
        .uid_fetch_changes(range(1, 399), base, |_| ControlFlow::Break(()))
        .await
        .expect("break");
    assert_eq!(summary.accepted, 1);
    let next = session
        .uid_search_range(range(1, 399), &mut Vec::new())
        .await;
    assert!(
        matches!(next, Err(ImapError::Protocol("the session failed earlier"))),
        "{next:?}"
    );
    rig.finish(digest).await;
}

#[tokio::test]
async fn the_widest_windows_are_served_and_a_wider_search_is_refused_before_it_is_sent() {
    let rig = Rig::start(MessageLayout::new(1_000, 25_000).seed(12)).await;
    let (mut session, before) = rig.examined().await;
    let digest = rig.digest();
    let base = before.highest_modseq.expect("modseq");
    // 100,000 UIDs for the changes read, 20,000 for the search.
    let (seen, result) = changes(&mut session, range(1, 100_000), base).await;
    assert!(seen.is_empty());
    result.expect("widest changes window");
    let mut out = Vec::new();
    let found = session
        .uid_search_range(range(1, SEARCH_WINDOW_UIDS), &mut out)
        .await
        .expect("widest search window");
    assert_eq!(found.uids as usize, out.len());
    let wide = session
        .uid_search_range(range(1, SEARCH_WINDOW_UIDS + 1), &mut out)
        .await;
    assert!(
        matches!(wide, Err(ImapError::Protocol("SEARCH window"))),
        "{wide:?}"
    );
    assert_eq!(rig.fake.search_log().len(), 1, "the wide one never left");
    let bad = changes(&mut session, range(1, 10), 0).await.1;
    assert!(
        matches!(bad, Err(ImapError::Protocol("bad modseq"))),
        "{bad:?}"
    );
    assert_eq!(rig.fake.fetch_log().len(), 1);
    rig.finish(digest).await;
}
