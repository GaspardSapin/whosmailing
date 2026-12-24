//! `TrashMoveSession` and `ReadOnlySession::uid_fetch_ids` against the fake Gmail over real TLS sockets (spec 07
//! section 16, rows `imap` and `fake-imap`): the connection sequence (`MOVE` capability, `LIST`, scope, `SELECT`
//! once, `UID MOVE` slices), the bounded answers, every move fault of the fake (`NO`, `BAD`, throttled, dropped
//! before and after, partial, extra `EXPUNGE`, bad `COPYUID`, a huge answer, silence), the `UIDVALIDITY` binding,
//! the hostile ids answers, and the observation of a move on a read-only connection (spec 07 D8). Every trash
//! test ends with the fake's oracle: `assert_trash_moves_only`, `assert_conservation`, `assert_no_other_write` and
//! `assert_no_password_login`; the read-only ones end with `assert_read_only`.

use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::Duration;

use url::Url;
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, FakeGmail, Fault, IdsPoison, MessageLayout, Snapshot, TrashAllowed,
    TrashMoveMode, gmail_mailboxes,
};
use whosmailing_fake_imap::{Locale, Profile};
use whosmailing_imap::{
    ConnectOptions, IdRecord, ImapCredentials, ImapError, MoveAuthorization, ReadOnlySession,
    SpecialUse, Timeouts, TrashMoveSession, UidSet, Xoauth2,
};
use whosmailing_net::{CertificateDer, ClientConfig, Endpoint, Endpoints, Secret};

const USER: &str = "a@gmail.com";
const ALL_MAIL: &str = "[Gmail]/All Mail";

struct Rig {
    fake: FakeGmail,
    endpoint: Endpoint,
    tls: Arc<ClientConfig>,
    before: Snapshot,
}

impl Rig {
    async fn start(mode: TrashMoveMode, exists: u32, uid_next: u32) -> Rig {
        let account =
            FakeAccount::new(USER).with_scan_layout(MessageLayout::new(exists, uid_next).seed(5));
        Rig::with_account(mode, account).await
    }

    async fn with_account(mode: TrashMoveMode, account: FakeAccount) -> Rig {
        let fake = FakeGmail::start(FakeConfig::default().trash_move(mode).account(account))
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
        let before = fake.snapshot(USER).expect("snapshot");
        Rig {
            endpoint: endpoints.imap().clone(),
            tls: endpoints.tls(),
            fake,
            before,
        }
    }

    fn creds(&self) -> ImapCredentials {
        ImapCredentials::Xoauth2(Xoauth2 {
            user: USER.to_owned(),
            access_token: Secret::new(self.fake.issue_access_token(USER)),
        })
    }

    async fn trash(&self, opts: &ConnectOptions) -> Result<TrashMoveSession, ImapError> {
        TrashMoveSession::connect(&self.endpoint, Arc::clone(&self.tls), &self.creds(), opts).await
    }

    /// A trash move session that is armed and has selected All Mail.
    async fn selected(&self, opts: &ConnectOptions) -> TrashMoveSession {
        let mut session = self.trash(opts).await.expect("connect");
        session.arm().await.expect("arm");
        session.select_all().await.expect("select");
        session
    }

    async fn read_only(&self) -> ReadOnlySession {
        let mut session = ReadOnlySession::connect(
            &self.endpoint,
            Arc::clone(&self.tls),
            &self.creds(),
            &ConnectOptions::default(),
        )
        .await
        .expect("connect");
        let list = session.list_mailboxes().await.expect("list");
        let all = list.find_special(SpecialUse::All).expect("\\All").clone();
        session.examine(&all).await.expect("examine");
        session
    }

    /// What a read-only connection sees of `uids` now, by UID.
    async fn observe(&self, uids: &[u32]) -> Vec<IdRecord> {
        let mut session = self.read_only().await;
        let mut seen = Vec::new();
        for chunk in uids.chunks(500) {
            let set = UidSet::from_sorted(chunk).expect("set");
            session
                .uid_fetch_ids(&set, |r| {
                    seen.push(r);
                    ControlFlow::Continue(())
                })
                .await
                .expect("observe");
        }
        session.logout().await.expect("logout");
        seen
    }

    fn uids(&self, n: usize) -> Vec<u32> {
        self.fake
            .existing_uids(ALL_MAIL)
            .into_iter()
            .take(n)
            .collect()
    }

    /// The oracle of a trash move test: only the confirmed move, conservation, no other write.
    async fn finish(self, confirmed: &[u32]) {
        let moved: Vec<u32> = {
            let mut all: Vec<u32> = self
                .fake
                .move_records()
                .iter()
                .flat_map(|r| r.moved.clone())
                .collect();
            all.sort_unstable();
            all
        };
        self.fake
            .assert_trash_moves_only(&TrashAllowed::new(confirmed.to_vec()));
        self.fake.assert_conservation(&self.before, &moved);
        self.fake.assert_no_other_write(&self.before);
        self.fake.assert_no_password_login();
        self.fake.shutdown().await;
    }
}

fn auth(rig: &Rig, uids: &[u32]) -> MoveAuthorization {
    let validity = rig
        .fake
        .mailbox_counters(ALL_MAIL)
        .expect("counters")
        .uid_validity;
    MoveAuthorization::new(validity, uids.to_vec()).expect("authorization")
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

// ---- the sequence ----

#[tokio::test]
async fn arm_select_move_logout_moves_exactly_the_slice() {
    let rig = Rig::start(TrashMoveMode::On, 400, 600).await;
    let uids = rig.uids(5);
    let authorization = auth(&rig, &uids);
    let mut session = rig.trash(&ConnectOptions::default()).await.unwrap();
    assert!(session.capabilities().contains("MOVE"));
    let targets = session.arm().await.unwrap();
    assert_eq!(
        (targets.all_role, targets.trash_role),
        (SpecialUse::All, SpecialUse::Trash)
    );
    let selected = session.select_all().await.unwrap();
    assert!(selected.read_write);
    assert_eq!(selected.exists, 400);
    assert_eq!(selected.uidvalidity, authorization.uidvalidity());
    let outcome = session
        .uid_move_to_trash(&authorization, 0..5)
        .await
        .unwrap();
    assert_eq!(outcome.expunged, 5);
    let copy = outcome.copyuid.expect("COPYUID");
    assert_eq!(copy.sources.iter().collect::<Vec<_>>(), uids);
    assert_eq!(copy.destinations.len(), 5);
    assert!(session.bytes_received() > 0);
    session.logout().await.unwrap();

    // The outcome is read by observation, on a read-only connection (D8).
    assert!(
        rig.observe(&uids).await.is_empty(),
        "the five left All Mail"
    );
    assert_eq!(rig.fake.trash_messages(USER).len(), 5);
    assert_eq!(rig.fake.select_records().len(), 1);
    assert_eq!(rig.fake.move_records().len(), 1);
    rig.finish(&uids).await;
}

#[tokio::test]
async fn slices_of_a_large_authorization_move_in_order() {
    let rig = Rig::start(TrashMoveMode::On, 3_000, 4_500).await;
    let uids = rig.uids(1_300);
    let authorization = auth(&rig, &uids);
    let mut session = rig.selected(&ConnectOptions::default()).await;
    let mut expunged = 0;
    for range in [0..500, 500..1_000, 1_000..1_300] {
        expunged += session
            .uid_move_to_trash(&authorization, range)
            .await
            .unwrap()
            .expunged;
    }
    assert_eq!(expunged, 1_300);
    session.logout().await.unwrap();
    assert_eq!(rig.fake.move_records().len(), 3);
    assert!(rig.fake.move_records().iter().all(|r| r.set_canonical));
    rig.finish(&uids).await;
}

#[tokio::test]
async fn a_replayed_slice_moves_nothing() {
    let rig = Rig::start(TrashMoveMode::On, 100, 150).await;
    let uids = rig.uids(4);
    let authorization = auth(&rig, &uids);
    let mut session = rig.selected(&ConnectOptions::default()).await;
    assert_eq!(
        session
            .uid_move_to_trash(&authorization, 0..4)
            .await
            .unwrap()
            .expunged,
        4
    );
    let again = session
        .uid_move_to_trash(&authorization, 0..4)
        .await
        .unwrap();
    assert_eq!((again.expunged, again.copyuid), (0, None));
    session.logout().await.unwrap();
    rig.finish(&uids).await;
}

#[tokio::test]
async fn without_the_move_capability_nothing_is_written() {
    let rig = Rig::start(TrashMoveMode::OnWithoutMove, 100, 150).await;
    let mut session = rig.trash(&ConnectOptions::default()).await.unwrap();
    assert!(!session.capabilities().contains("MOVE"));
    assert!(matches!(
        session.arm().await,
        Err(ImapError::MissingCapability("MOVE"))
    ));
    // Not armed: the session refuses to select, and nothing reached the server.
    assert!(matches!(
        session.select_all().await,
        Err(ImapError::Protocol(_))
    ));
    session.logout().await.unwrap();
    assert!(rig.fake.select_records().is_empty());
    assert!(rig.fake.move_records().is_empty());
    rig.finish(&[]).await;
}

#[tokio::test]
async fn with_the_write_mode_off_the_select_is_refused_and_nothing_moves() {
    let rig = Rig::start(TrashMoveMode::Off, 100, 150).await;
    let mut session = rig.trash(&ConnectOptions::default()).await.unwrap();
    session.arm().await.unwrap();
    assert!(matches!(session.select_all().await, Err(ImapError::No)));
    assert!(rig.fake.move_records().is_empty());
    assert!(rig.fake.select_records().iter().all(|r| !r.accepted));
    rig.fake.assert_no_password_login();
    rig.fake.shutdown().await;
}

#[tokio::test]
async fn the_order_of_the_calls_is_enforced_before_anything_is_sent() {
    let rig = Rig::start(TrashMoveMode::On, 100, 150).await;
    let uids = rig.uids(3);
    let authorization = auth(&rig, &uids);
    let mut session = rig.trash(&ConnectOptions::default()).await.unwrap();
    // Before `arm`: no select, no move.
    assert!(matches!(
        session.select_all().await,
        Err(ImapError::Protocol(_))
    ));
    assert!(matches!(
        session.uid_move_to_trash(&authorization, 0..3).await,
        Err(ImapError::Protocol(_))
    ));
    session.arm().await.unwrap();
    // Armed, not selected: no move. Twice armed: refused.
    assert!(matches!(
        session.uid_move_to_trash(&authorization, 0..3).await,
        Err(ImapError::Protocol(_))
    ));
    assert!(matches!(session.arm().await, Err(ImapError::Protocol(_))));
    session.select_all().await.unwrap();
    assert!(matches!(
        session.select_all().await,
        Err(ImapError::Protocol(_))
    ));
    // A bad range sends nothing.
    for range in [0..0, 0..4, 3..3, 2..9] {
        assert!(
            matches!(
                session
                    .uid_move_to_trash(&authorization, range.clone())
                    .await,
                Err(ImapError::Protocol(_))
            ),
            "{range:?}"
        );
    }
    session.logout().await.unwrap();
    assert_eq!(rig.fake.select_records().len(), 1);
    assert!(rig.fake.move_records().is_empty());
    rig.finish(&[]).await;
}

#[tokio::test]
async fn a_missing_or_doubled_role_stops_the_arming() {
    for (drop_trash, double_trash, expect_missing) in [(true, false, true), (false, true, false)] {
        let mut boxes = gmail_mailboxes(Locale::En, Profile::Standard);
        if drop_trash {
            boxes.retain(|m| !m.attributes.iter().any(|a| a == "\\Trash"));
        }
        if double_trash {
            let mut twin = boxes
                .iter()
                .find(|m| m.attributes.iter().any(|a| a == "\\Trash"))
                .cloned()
                .expect("trash");
            twin.name = "Corbeille bis".to_owned();
            boxes.push(twin);
        }
        let account = FakeAccount::new(USER)
            .with_mailboxes(boxes)
            .with_scan_layout(MessageLayout::new(50, 80).seed(5));
        let rig = Rig::with_account(TrashMoveMode::On, account).await;
        let mut session = rig.trash(&ConnectOptions::default()).await.unwrap();
        let result = session.arm().await;
        if expect_missing {
            assert!(
                matches!(result, Err(ImapError::MissingMailbox(SpecialUse::Trash))),
                "{result:?}"
            );
        } else {
            assert!(
                matches!(result, Err(ImapError::AmbiguousMailbox(SpecialUse::Trash))),
                "{result:?}"
            );
        }
        session.logout().await.unwrap();
        assert!(rig.fake.select_records().is_empty());
        rig.finish(&[]).await;
    }
}

// ---- UIDVALIDITY ----

#[tokio::test]
async fn an_authorization_for_another_uidvalidity_sends_nothing() {
    let rig = Rig::start(TrashMoveMode::On, 100, 150).await;
    let uids = rig.uids(3);
    let validity = auth(&rig, &uids).uidvalidity();
    let stale = MoveAuthorization::new(validity + 1, uids.clone()).unwrap();
    let mut session = rig.selected(&ConnectOptions::default()).await;
    assert!(matches!(
        session.uid_move_to_trash(&stale, 0..3).await,
        Err(ImapError::UidValidityChanged)
    ));
    session.logout().await.unwrap();
    assert!(rig.fake.move_records().is_empty());
    rig.finish(&[]).await;
}

#[tokio::test]
async fn a_uidvalidity_change_between_plan_and_select_is_caught() {
    let account = FakeAccount::new(USER).with_scan_layout(MessageLayout::new(100, 150).seed(5));
    let rig = Rig::with_account(TrashMoveMode::On, account).await;
    let uids = rig.uids(3);
    let planned = auth(&rig, &uids);
    rig.fake.set_faults(vec![Fault::SelectUidValidityChange(
        planned.uidvalidity() + 77,
    )]);
    let mut session = rig.trash(&ConnectOptions::default()).await.unwrap();
    session.arm().await.unwrap();
    let selected = session.select_all().await.unwrap();
    assert_eq!(selected.uidvalidity, planned.uidvalidity() + 77);
    assert!(matches!(
        session.uid_move_to_trash(&planned, 0..3).await,
        Err(ImapError::UidValidityChanged)
    ));
    session.logout().await.unwrap();
    assert!(rig.fake.move_records().is_empty());
    rig.finish(&[]).await;
}

// ---- faults of the move ----

async fn one_move_with(
    fault: Fault,
    opts: &ConnectOptions,
) -> (Rig, Vec<u32>, Result<usize, ImapError>) {
    let rig = Rig::start(TrashMoveMode::On, 200, 300).await;
    let uids = rig.uids(5);
    let authorization = auth(&rig, &uids);
    let mut session = rig.selected(opts).await;
    rig.fake.set_faults(vec![fault]);
    let result = session
        .uid_move_to_trash(&authorization, 0..5)
        .await
        .map(|o| o.expunged as usize);
    drop(session);
    (rig, uids, result)
}

#[tokio::test]
async fn a_tagged_no_or_bad_is_a_refusal_and_nothing_moves() {
    for fault in [Fault::MoveNo("CANNOT".to_owned()), Fault::MoveBad] {
        let (rig, uids, result) = one_move_with(fault.clone(), &ConnectOptions::default()).await;
        assert!(
            matches!(result, Err(ImapError::MoveRefused)),
            "{fault:?}: {result:?}"
        );
        assert!(rig.observe(&uids).await.len() == 5, "nothing moved");
        rig.finish(&uids).await;
    }
}

#[tokio::test]
async fn throttling_leaves_the_connection_usable() {
    let rig = Rig::start(TrashMoveMode::On, 200, 300).await;
    let uids = rig.uids(6);
    let authorization = auth(&rig, &uids);
    let mut session = rig.selected(&ConnectOptions::default()).await;
    rig.fake.set_faults(vec![Fault::MoveThrottled(1)]);
    assert!(matches!(
        session.uid_move_to_trash(&authorization, 0..3).await,
        Err(ImapError::Throttled)
    ));
    // Same connection, same slice: now it goes through.
    let outcome = session
        .uid_move_to_trash(&authorization, 0..3)
        .await
        .unwrap();
    assert_eq!(outcome.expunged, 3);
    session.logout().await.unwrap();
    assert_eq!(rig.observe(&uids).await.len(), 3);
    rig.finish(&uids).await;
}

#[tokio::test]
async fn a_connection_dropped_before_the_move_leaves_everything_in_place() {
    let (rig, uids, result) =
        one_move_with(Fault::MoveDropBefore(1), &ConnectOptions::default()).await;
    assert!(matches!(result, Err(ImapError::Network(_))), "{result:?}");
    assert_eq!(rig.observe(&uids).await.len(), 5);
    rig.finish(&uids).await;
}

#[tokio::test]
async fn a_connection_dropped_after_the_move_is_settled_by_observation() {
    let (rig, uids, result) =
        one_move_with(Fault::MoveDropAfter(1), &ConnectOptions::default()).await;
    assert!(matches!(result, Err(ImapError::Network(_))), "{result:?}");
    // The answer was lost, the move was applied: only a read tells.
    assert!(rig.observe(&uids).await.is_empty());
    assert_eq!(rig.fake.trash_messages(USER).len(), 5);
    rig.finish(&uids).await;
}

#[tokio::test]
async fn a_partial_move_that_claims_success_is_seen_as_it_is() {
    let (rig, uids, result) =
        one_move_with(Fault::MovePartial(2), &ConnectOptions::default()).await;
    // The answer says what the server says; the truth is the observation.
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(rig.observe(&uids).await.len(), 3);
    rig.finish(&uids).await;
}

#[tokio::test]
async fn an_extra_expunge_is_a_disagreement() {
    let (rig, uids, result) =
        one_move_with(Fault::MoveExtraExpunge, &ConnectOptions::default()).await;
    assert!(
        matches!(
            result,
            Err(ImapError::Protocol("more EXPUNGE lines than UIDs moved"))
        ),
        "{result:?}"
    );
    rig.finish(&uids).await;
}

#[tokio::test]
async fn a_hostile_copyuid_is_ignored() {
    let rig = Rig::start(TrashMoveMode::On, 200, 300).await;
    let uids = rig.uids(5);
    let authorization = auth(&rig, &uids);
    let mut session = rig.selected(&ConnectOptions::default()).await;
    rig.fake.set_faults(vec![Fault::MoveBadCopyUid]);
    let outcome = session
        .uid_move_to_trash(&authorization, 0..5)
        .await
        .unwrap();
    assert_eq!((outcome.expunged, outcome.copyuid), (5, None));
    session.logout().await.unwrap();
    rig.finish(&uids).await;
}

#[tokio::test]
async fn a_huge_answer_is_too_large_and_bounded() {
    let (rig, uids, result) =
        one_move_with(Fault::MoveHugeResponse, &ConnectOptions::default()).await;
    assert!(
        matches!(result, Err(ImapError::TooLarge("MOVE answer"))),
        "{result:?}"
    );
    // The move was applied before the answer was refused: the observation is the truth.
    assert!(rig.observe(&uids).await.is_empty());
    rig.finish(&uids).await;
}

#[tokio::test]
async fn a_silent_server_is_a_timeout_and_nothing_moved() {
    let opts = opts_with_command(Duration::from_millis(300));
    let (rig, uids, result) = one_move_with(Fault::MoveSlow(3_000), &opts).await;
    assert!(
        matches!(result, Err(ImapError::Timeout { op: "command" })),
        "{result:?}"
    );
    assert_eq!(rig.observe(&uids).await.len(), 5);
    rig.finish(&uids).await;
}

// ---- the ids read ----

#[tokio::test]
async fn the_ids_read_matches_the_generator() {
    let rig = Rig::start(TrashMoveMode::On, 600, 900).await;
    let uids = rig.uids(500);
    let seen = rig.observe(&uids).await;
    assert_eq!(seen.len(), 500);
    for record in &seen {
        let truth = rig.fake.message(ALL_MAIL, record.uid).expect("message");
        assert_eq!(record.gm_msgid, truth.gm_msgid, "{}", record.uid);
        assert_eq!(
            record.flagged,
            truth
                .flags
                .iter()
                .any(|f| f.eq_ignore_ascii_case("\\Flagged")),
            "{}",
            record.uid
        );
    }
    // A UID that is not in the mailbox is simply absent.
    let all = rig.fake.existing_uids(ALL_MAIL);
    let gap = (1..all.last().copied().unwrap_or(1))
        .find(|u| !all.contains(u))
        .expect("a sparse mailbox has a gap");
    assert!(rig.observe(&[gap]).await.is_empty());
    rig.fake.assert_read_only();
    rig.fake.assert_no_password_login();
    rig.fake.shutdown().await;
}

#[tokio::test]
async fn an_external_delete_and_an_external_star_are_visible_to_the_next_read() {
    let rig = Rig::start(TrashMoveMode::On, 300, 450).await;
    let uids = rig.uids(5);
    rig.fake.set_faults(vec![
        Fault::ExternalDelete(uids[1]),
        Fault::ExternalStar(uids[3]),
    ]);
    let seen = rig.observe(&uids).await;
    assert_eq!(seen.len(), 4, "the deleted UID is gone");
    assert!(seen.iter().all(|r| r.uid != uids[1]));
    assert!(
        seen.iter()
            .find(|r| r.uid == uids[3])
            .expect("starred")
            .flagged
    );
    rig.fake.assert_read_only();
    rig.fake.shutdown().await;
}

#[tokio::test]
async fn every_ids_poison_is_a_skip_or_a_typed_error_and_never_a_wrong_record() {
    for poison in [
        IdsPoison::WrongMsgId,
        IdsPoison::HugeMsgId,
        IdsPoison::NoMsgId,
        IdsPoison::NoFlags,
        IdsPoison::RepeatedItem,
        IdsPoison::DuplicateUid,
        IdsPoison::OutOfRangeUid,
        IdsPoison::ManyFlags,
        IdsPoison::LongFlag,
        IdsPoison::ExtraItems,
        IdsPoison::Unsolicited,
        IdsPoison::Garbage,
    ] {
        let rig = Rig::start(TrashMoveMode::On, 100, 150).await;
        let uids = rig.uids(8);
        rig.fake.set_faults(vec![Fault::IdsPoison(poison)]);
        let mut session = rig.read_only().await;
        let set = UidSet::from_sorted(&uids).unwrap();
        let mut seen: Vec<IdRecord> = Vec::new();
        let result = session
            .uid_fetch_ids(&set, |r| {
                seen.push(r);
                ControlFlow::Continue(())
            })
            .await;
        // Whatever arrives is a member of the set, once; a response that lacks or repeats an item is never one.
        let mut unique: Vec<u32> = seen.iter().map(|r| r.uid).collect();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), seen.len(), "{poison:?}: a UID twice");
        assert!(seen.iter().all(|r| uids.contains(&r.uid)), "{poison:?}");
        match poison {
            IdsPoison::NoMsgId
            | IdsPoison::NoFlags
            | IdsPoison::RepeatedItem
            | IdsPoison::HugeMsgId
            | IdsPoison::ManyFlags
            | IdsPoison::LongFlag => {
                assert!(seen.is_empty(), "{poison:?}: {seen:?}");
                assert!(result.is_ok(), "{poison:?}: {result:?}");
            }
            IdsPoison::Garbage => assert!(result.is_err() || seen.is_empty(), "{poison:?}"),
            IdsPoison::WrongMsgId => {
                // A wrong id is a value the engine compares (VerifyMismatch); the reader hands it over as sent.
                assert_eq!(seen.len(), 8);
                for r in &seen {
                    let truth = rig.fake.message(ALL_MAIL, r.uid).unwrap();
                    assert_eq!(r.gm_msgid, truth.gm_msgid + 1);
                }
            }
            _ => assert!(result.is_ok(), "{poison:?}: {result:?}"),
        }
        drop(session);
        rig.fake.assert_no_password_login();
        rig.fake.shutdown().await;
    }
}

#[tokio::test]
async fn the_ids_read_follows_the_scan_mode_rules() {
    let rig = Rig::start(TrashMoveMode::On, 100, 150).await;
    let uids = rig.uids(3);
    let set = UidSet::from_sorted(&uids).unwrap();
    let mut session = rig.read_only().await;
    let summary = session
        .uid_fetch_ids(&set, |_| ControlFlow::Break(()))
        .await
        .unwrap();
    assert_eq!(summary.accepted, 1);
    // A `Break` leaves the connection broken, like the other reads.
    assert!(
        session
            .uid_fetch_ids(&set, |_| ControlFlow::Continue(()))
            .await
            .is_err()
    );
    // LIST and EXAMINE are refused after the first fetch of a session.
    let mut other = rig.read_only().await;
    other
        .uid_fetch_ids(&set, |_| ControlFlow::Continue(()))
        .await
        .unwrap();
    assert!(matches!(
        other.list_mailboxes().await,
        Err(ImapError::Protocol("session in scan mode"))
    ));
    rig.fake.assert_read_only();
    rig.fake.assert_no_password_login();
    rig.fake.shutdown().await;
}

#[tokio::test]
async fn a_throttled_ids_read_is_typed_and_the_connection_goes_on() {
    let rig = Rig::start(TrashMoveMode::On, 100, 150).await;
    let uids = rig.uids(3);
    let set = UidSet::from_sorted(&uids).unwrap();
    let mut session = rig.read_only().await;
    rig.fake.set_faults(vec![Fault::Throttled {
        after_fetches: 0,
        count: 1,
    }]);
    assert!(matches!(
        session
            .uid_fetch_ids(&set, |_| ControlFlow::Continue(()))
            .await,
        Err(ImapError::Throttled)
    ));
    let summary = session
        .uid_fetch_ids(&set, |_| ControlFlow::Continue(()))
        .await
        .unwrap();
    assert_eq!(summary.accepted, 3);
    rig.fake.assert_read_only();
    rig.fake.shutdown().await;
}
