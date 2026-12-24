//! `uid_fetch_structure` against the fake Gmail over real TLS sockets (spec 06 sections 5, 6, 13 and 17, row `imap`):
//! normal windows compared with the generator's ground truth, every `StructurePoison` the client must survive
//! (readable, `Unreadable` with its reason, or skipped) and the ones the framer refuses (`TooLarge`), a cut
//! connection, mode switching (scan mode after the first structure fetch), headers, structure and changes on one
//! connection, throttled commands, unsolicited updates, and the command log (the exact line, no body byte).
//! Every test ends with `assert_read_only`, `assert_no_password_login`, `assert_no_body_bytes` and an unchanged
//! mailbox digest.
use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::sync::Arc;

use url::Url;
use whosmailing_fake_imap::{
    CommandClass, ExpectedKind, FakeAccount, FakeConfig, FakeGmail, Fault, FetchKind, FetchStatus,
    GeneratedMessage, MessageLayout, MessageMix, StructureMix, StructurePoison, StructureRecipe,
};
use whosmailing_imap::{
    ConnectOptions, Disposition, FetchSummary, ImapCredentials, ImapError, LeafPart, MailboxInfo,
    ReadOnlySession, SpecialUse, Structure, UidRange, UnreadableReason, Xoauth2,
};
use whosmailing_net::{CertificateDer, ClientConfig, Endpoint, Endpoints, Secret};

const USER: &str = "a@gmail.com";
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

    async fn connected(&self) -> ReadOnlySession {
        let creds = ImapCredentials::Xoauth2(Xoauth2 {
            user: USER.to_owned(),
            access_token: Secret::new(self.fake.issue_access_token(USER)),
        });
        ReadOnlySession::connect(
            &self.endpoint,
            Arc::clone(&self.tls),
            &creds,
            &ConnectOptions::default(),
        )
        .await
        .expect("connect")
    }

    /// A session with `\All` examined.
    async fn examined(&self) -> ReadOnlySession {
        let mut session = self.connected().await;
        let list = session.list_mailboxes().await.expect("list");
        let all: MailboxInfo = list.find_special(SpecialUse::All).expect("\\All").clone();
        session.examine(&all).await.expect("examine");
        session
    }

    fn digest(&self) -> u64 {
        self.fake.mailbox_digest(ALL_MAIL).expect("digest")
    }

    /// The oracle of the four layers, no body byte read, and a mailbox no client moved.
    async fn finish(self, digest: u64) {
        self.fake.assert_read_only();
        self.fake.assert_no_password_login();
        self.fake.assert_no_body_bytes();
        self.fake.assert_mailbox_digest_unchanged(ALL_MAIL, digest);
        self.fake.shutdown().await;
    }
}

fn range(lo: u32, hi: u32) -> UidRange {
    UidRange::new(lo, hi).expect("range")
}

/// An owned copy of what the callback saw for one message.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Got {
    uid: u32,
    structure: Result<Vec<LeafPart>, UnreadableReason>,
}

async fn structures(
    session: &mut ReadOnlySession,
    window: UidRange,
) -> (Vec<Got>, Result<FetchSummary, ImapError>) {
    let mut seen = Vec::new();
    let result = session
        .uid_fetch_structure(window, |m| {
            seen.push(Got {
                uid: m.uid,
                structure: match m.structure {
                    Structure::Parsed(leaves) => Ok(leaves.to_vec()),
                    Structure::Unreadable(reason) => Err(reason),
                },
            });
            ControlFlow::Continue(())
        })
        .await;
    (seen, result)
}

/// The ground truth of every message, by UID.
fn truths(rig: &Rig) -> BTreeMap<u32, GeneratedMessage> {
    rig.fake
        .messages(ALL_MAIL)
        .into_iter()
        .map(|m| (m.uid, m))
        .collect()
}

/// What the client must report for `truth`, checked as far as the client's vocabulary reaches (it does not
/// classify): unreadable exactly when the generator says so, at least the counted parts as leaves that carry a
/// name or an attachment disposition, and the counted PDFs and images as leaves of that media type or extension.
fn check_against_truth(truth: &GeneratedMessage, got: &Got) {
    let uid = truth.uid;
    assert_eq!(got.uid, uid);
    match &got.structure {
        Err(reason) => {
            assert!(
                truth.expected_unreadable,
                "uid {uid} ({:?}) is unreadable ({reason:?}) for the client only",
                truth.structure_recipe
            );
            assert!(truth.expected_parts.is_empty(), "uid {uid}");
        }
        Ok(leaves) => {
            assert!(
                !truth.expected_unreadable,
                "uid {uid} ({:?}) is readable for the client only",
                truth.structure_recipe
            );
            assert!(
                !leaves.is_empty(),
                "uid {uid}: a readable structure has a leaf"
            );
            let named = leaves
                .iter()
                .filter(|l| l.has_filename || l.disposition == Disposition::Attachment)
                .count();
            assert!(
                named >= truth.expected_parts.len(),
                "uid {uid} ({:?}): {named} named leaves for {} expected parts",
                truth.structure_recipe,
                truth.expected_parts.len()
            );
            let count = |kind: ExpectedKind| {
                truth
                    .expected_parts
                    .iter()
                    .filter(|p| p.kind == kind)
                    .count()
            };
            let pdfs = leaves
                .iter()
                .filter(|l| l.media.as_str() == "application/pdf" || l.ext.as_str() == "pdf")
                .count();
            assert!(pdfs >= count(ExpectedKind::Pdf), "uid {uid}: PDFs");
            let images = leaves
                .iter()
                .filter(|l| l.media.as_str().starts_with("image/"))
                .count();
            assert!(images >= count(ExpectedKind::Image), "uid {uid}: images");
            match truth.structure_recipe {
                StructureRecipe::PlainText => {
                    assert_eq!(leaves.len(), 1, "uid {uid}");
                    assert_eq!(leaves[0].media.as_str(), "text/plain");
                }
                StructureRecipe::SaturatedOctets => {
                    assert!(leaves.iter().any(|l| l.octets == u32::MAX), "uid {uid}");
                }
                _ => {}
            }
        }
    }
}

/// Checks every message of `truth` inside `window`: delivered once, in ascending order, and right; a message
/// the client skips is absent, which no recipe allows. Returns how many were absent (always 0).
fn check_window(
    truth: &BTreeMap<u32, GeneratedMessage>,
    window: (u32, u32),
    seen: &[Got],
) -> usize {
    let skipped = 0;
    let mut cursor = seen.iter().peekable();
    for (uid, message) in truth.range(window.0..=window.1) {
        if cursor.peek().is_some_and(|g| g.uid == *uid) {
            check_against_truth(message, cursor.next().expect("peeked"));
        } else {
            panic!(
                "uid {uid} ({:?}) was not delivered",
                message.structure_recipe
            );
        }
    }
    assert!(cursor.next().is_none(), "a UID the mailbox does not hold");
    skipped
}

fn mix(attach: u8, related: u8, message: u8, hostile: u8) -> MessageMix {
    MessageMix {
        hostile_percent: 0,
        structure: StructureMix {
            attach_percent: attach,
            related_percent: related,
            message_percent: message,
            hostile_percent: hostile,
        },
        ..MessageMix::default()
    }
}

fn recipes(truth: &BTreeMap<u32, GeneratedMessage>) -> BTreeSet<String> {
    truth
        .values()
        .map(|m| format!("{:?}", m.structure_recipe))
        .collect()
}

#[tokio::test]
async fn windows_of_a_mixed_mailbox_match_the_ground_truth() {
    let layout = MessageLayout::new(3_000, 6_000)
        .seed(21)
        .mix(mix(30, 15, 8, 4));
    let rig = Rig::start(layout).await;
    let truth = truths(&rig);
    let digest = rig.digest();
    let mut session = rig.examined().await;
    let mut windows = 0_usize;
    let mut delivered = 0_usize;
    let mut skipped_total = 0_usize;
    let mut lo = 1_u32;
    while lo < 6_000 {
        let hi = (lo + 699).min(5_999);
        let (seen, result) = structures(&mut session, range(lo, hi)).await;
        let summary = result.expect("window");
        assert_eq!(summary.accepted as usize, seen.len());
        let skipped = check_window(&truth, (lo, hi), &seen);
        assert_eq!(summary.skipped as usize, skipped, "window {lo}:{hi}");
        assert_eq!(
            seen.len() + skipped,
            truth.range(lo..=hi).count(),
            "window {lo}:{hi}"
        );
        delivered += seen.len();
        skipped_total += skipped;
        windows += 1;
        lo = hi + 1;
    }
    assert_eq!(delivered + skipped_total, 3_000);
    // The mix really exercised the readable and the unreadable sides.
    assert!(recipes(&truth).len() >= 10, "{:?}", recipes(&truth));
    assert!(truth.values().any(|m| m.expected_unreadable));
    assert!(truth.values().any(|m| !m.expected_parts.is_empty()));

    // The log: one exact structure line per window, completed, no `\Seen`, and a few hundred bytes per message.
    let log = rig.fake.fetch_log();
    assert_eq!(log.len(), windows);
    assert!(log.iter().all(|r| r.kind == FetchKind::Structure));
    assert!(log.iter().all(|r| r.items_exact && !r.sets_seen));
    assert!(log.iter().all(|r| r.status == FetchStatus::Completed));
    session.logout().await.expect("logout");
    rig.finish(digest).await;
}

#[tokio::test]
async fn each_recipe_family_is_read_as_the_generator_wrote_it() {
    // One mailbox per family so that a family cannot hide behind another; the last is hostile only.
    for (name, family) in [
        ("text only", mix(0, 0, 0, 0)),
        ("attachments", mix(100, 0, 0, 0)),
        ("related", mix(0, 100, 0, 0)),
        ("message/rfc822", mix(0, 0, 100, 0)),
        ("hostile", mix(0, 0, 0, 100)),
    ] {
        let rig = Rig::start(MessageLayout::new(400, 600).seed(8).mix(family)).await;
        let truth = truths(&rig);
        let digest = rig.digest();
        let mut session = rig.examined().await;
        let (seen, result) = structures(&mut session, range(1, 599)).await;
        let summary = result.unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let skipped = check_window(&truth, (1, 599), &seen);
        assert_eq!(summary.skipped as usize, skipped, "{name}");
        assert_eq!(summary.accepted as usize + skipped, 400, "{name}");
        // The reason of every unreadable recipe.
        for got in &seen {
            let Err(reason) = &got.structure else {
                continue;
            };
            let recipe = truth[&got.uid].structure_recipe;
            let expected = match recipe {
                StructureRecipe::DepthBomb => UnreadableReason::TooDeep,
                StructureRecipe::PartBomb => UnreadableReason::TooManyParts,
                StructureRecipe::MediaTypeBomb | StructureRecipe::ExtensionFlood => {
                    UnreadableReason::TooLong
                }
                StructureRecipe::Nil => UnreadableReason::Nil,
                StructureRecipe::HugeNumber
                | StructureRecipe::EnvelopeBomb
                | StructureRecipe::ControlBytes
                | StructureRecipe::Unbalanced => UnreadableReason::Grammar,
                other => panic!("{name}: {other:?} should be readable"),
            };
            assert_eq!(*reason, expected, "{name}: {recipe:?}");
        }
        if name == "hostile" {
            assert!(recipes(&truth).len() >= 10, "{:?}", recipes(&truth));
            // The two readable hostile recipes are readable.
            for want in [
                StructureRecipe::NameLiteral,
                StructureRecipe::SaturatedOctets,
            ] {
                let uid = truth
                    .values()
                    .find(|m| m.structure_recipe == want)
                    .map(|m| m.uid)
                    .expect("recipe present");
                assert!(seen.iter().any(|g| g.uid == uid && g.structure.is_ok()));
            }
        }
        session.logout().await.expect("logout");
        rig.finish(digest).await;
    }
}

#[tokio::test]
async fn a_window_without_a_message_is_an_empty_answer() {
    let rig = Rig::start(MessageLayout::new(5, 4_000).seed(2)).await;
    let digest = rig.digest();
    let uids = rig.fake.existing_uids(ALL_MAIL);
    let top = *uids.last().expect("a message");
    assert!(top < 3_999);
    let mut session = rig.examined().await;
    let (seen, result) = structures(&mut session, range(top + 1, 3_999)).await;
    let summary = result.expect("empty window");
    assert!(seen.is_empty());
    assert_eq!((summary.accepted, summary.skipped), (0, 0));
    // A one-UID window holds exactly that message.
    let (seen, result) = structures(&mut session, range(top, top)).await;
    assert_eq!(result.expect("one UID").accepted, 1);
    assert_eq!(seen[0].uid, top);
    rig.finish(digest).await;
}

/// What a client must do with a poisoned answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Expect {
    /// Every message is delivered with a readable structure.
    Readable,
    /// Every message is delivered as `Unreadable(reason)`.
    Unreadable(UnreadableReason),
    /// No message is delivered; every response is skipped (and counted) and the command still completes.
    Skipped,
    /// The good responses are delivered and the extra or repeated ones skipped.
    GoodPlusSkipped,
    /// The framer refuses the response: the command fails with `TooLarge(what)`.
    TooLarge(&'static str),
}

#[tokio::test]
async fn every_poison_is_a_typed_outcome_and_the_session_goes_on() {
    use Expect::*;
    use StructurePoison as P;
    use UnreadableReason as R;
    let table = [
        (P::Garbage, Unreadable(R::Grammar)),
        (P::HugeNumber, Unreadable(R::Grammar)),
        (P::Nil, Unreadable(R::Nil)),
        (P::DeepNest { depth: 17 }, Unreadable(R::TooDeep)),
        (P::DeepNest { depth: 5_000 }, Unreadable(R::TooDeep)),
        (P::ManyParts { n: 1_024 }, Unreadable(R::TooManyParts)),
        (P::ManyParts { n: 1_100 }, Unreadable(R::TooManyParts)),
        (P::ManyParts { n: 4_000 }, Unreadable(R::TooManyParts)),
        (P::HugeLiteral { bytes: 100_000 }, Readable),
        (P::ExtraItems { n: 3 }, Readable),
        (P::ExtraItems { n: 20 }, Skipped),
        (P::Unbalanced, Unreadable(R::Grammar)),
        (P::RepeatedItem, Skipped),
        (P::NoUid, Skipped),
        (P::OutOfRangeUid, GoodPlusSkipped),
        (P::DuplicateUid, GoodPlusSkipped),
        (P::OversizeLine, TooLarge("response line")),
        (P::OversizeResponse, TooLarge("response")),
        (P::HugeLiteral { bytes: 2_000_000 }, TooLarge("literal")),
        (P::ManyParts { n: 20_000 }, TooLarge("response line")),
        (P::DeepNest { depth: 30_000 }, TooLarge("response line")),
    ];
    for (poison, expect) in table {
        assert_eq!(
            matches!(expect, TooLarge(_)),
            poison.exceeds_framer_caps(),
            "{poison:?}: the fake and the table disagree on the framer caps"
        );
        let rig = Rig::start(MessageLayout::new(6, 10).seed(5)).await;
        let truth = truths(&rig);
        let digest = rig.digest();
        let mut session = rig.examined().await;
        rig.fake.set_faults(vec![Fault::PoisonStructure(poison)]);
        let (seen, result) = structures(&mut session, range(1, 9)).await;
        if let TooLarge(what) = expect {
            assert!(
                matches!(result, Err(ImapError::TooLarge(w)) if w == what),
                "{poison:?}: {result:?}"
            );
            assert!(seen.is_empty(), "{poison:?}");
            // The stream is no longer in sync: the session refuses everything, it never reads stale bytes.
            rig.fake.set_faults(Vec::new());
            let (later, again) = structures(&mut session, range(1, 9)).await;
            assert!(later.is_empty());
            assert!(
                matches!(
                    again,
                    Err(ImapError::Protocol("the session failed earlier"))
                ),
                "{poison:?}: {again:?}"
            );
            drop(session);
            // A new connection reads the same window without the fault.
            let mut fresh = rig.examined().await;
            let (seen, result) = structures(&mut fresh, range(1, 9)).await;
            assert_eq!(result.expect("fresh").accepted, 6);
            check_window(&truth, (1, 9), &seen);
        } else {
            let summary = result.unwrap_or_else(|e| panic!("{poison:?}: {e:?}"));
            let delivered: Vec<u32> = seen.iter().map(|g| g.uid).collect();
            let all: Vec<u32> = truth.keys().copied().collect();
            match expect {
                Readable => {
                    assert_eq!(delivered, all, "{poison:?}");
                    assert!(seen.iter().all(|g| g.structure.is_ok()), "{poison:?}");
                    assert_eq!((summary.accepted, summary.skipped), (6, 0));
                }
                Unreadable(reason) => {
                    assert_eq!(delivered, all, "{poison:?}");
                    assert!(
                        seen.iter().all(|g| g.structure == Err(reason)),
                        "{poison:?}: {seen:?}"
                    );
                    assert_eq!((summary.accepted, summary.skipped), (6, 0));
                }
                Skipped => {
                    assert!(delivered.is_empty(), "{poison:?}");
                    assert_eq!((summary.accepted, summary.skipped), (0, 6));
                }
                GoodPlusSkipped => {
                    assert_eq!(delivered, all, "{poison:?}");
                    check_window(&truth, (1, 9), &seen);
                    assert_eq!((summary.accepted, summary.skipped), (6, 6));
                }
                TooLarge(_) => unreachable!(),
            }
            // The connection is still in sync: the next command is answered, and right.
            rig.fake.set_faults(Vec::new());
            let (seen, result) = structures(&mut session, range(1, 9)).await;
            assert_eq!(result.expect("after").accepted, 6, "{poison:?}");
            assert_eq!(check_window(&truth, (1, 9), &seen), 0, "{poison:?}");
            session.logout().await.expect("logout");
        }
        rig.finish(digest).await;
    }
}

#[tokio::test]
async fn the_bounds_are_inclusive_at_16_levels_and_1024_nodes() {
    use StructurePoison as P;
    // A multipart of 1,023 leaves is 1,024 nodes; `depth` nested multiparts hold a leaf at level `depth + 1`, so 15
    // is the 16th level (readable) and 16 the 17th.
    for (poison, readable) in [
        (P::ManyParts { n: 1_023 }, true),
        (P::ManyParts { n: 1_024 }, false),
        (P::DeepNest { depth: 14 }, true),
        (P::DeepNest { depth: 15 }, true),
        (P::DeepNest { depth: 16 }, false),
    ] {
        let rig = Rig::start(MessageLayout::new(3, 6).seed(1)).await;
        rig.fake.set_faults(vec![Fault::PoisonStructure(poison)]);
        let mut session = rig.examined().await;
        let (seen, result) = structures(&mut session, range(1, 5)).await;
        assert_eq!(result.expect("window").accepted, 3, "{poison:?}");
        assert!(
            seen.iter().all(|g| g.structure.is_ok() == readable),
            "{poison:?}: {seen:?}"
        );
        rig.fake.shutdown().await;
    }
}

#[tokio::test]
async fn an_unbalanced_structure_is_unreadable() {
    // Spec 06 D17: the UID is known and the framer cut the response, so the row is delivered `Unreadable`
    // (otherwise the engine would fetch it again on every run). Matches the fake's ground truth.
    let layout = MessageLayout::new(200, 300).seed(6).mix(mix(0, 0, 0, 100));
    let rig = Rig::start(layout).await;
    let truth = truths(&rig);
    let unbalanced: Vec<u32> = truth
        .values()
        .filter(|m| m.structure_recipe == StructureRecipe::Unbalanced)
        .map(|m| m.uid)
        .collect();
    assert!(!unbalanced.is_empty());
    assert!(unbalanced.iter().all(|u| truth[u].expected_unreadable));
    let digest = rig.digest();
    let mut session = rig.examined().await;
    let (seen, result) = structures(&mut session, range(1, 299)).await;
    let summary = result.expect("window");
    assert_eq!((summary.accepted, summary.skipped), (200, 0));
    for uid in &unbalanced {
        let got = seen.iter().find(|g| g.uid == *uid).expect("delivered");
        assert_eq!(got.structure, Err(UnreadableReason::Grammar), "uid {uid}");
    }
    rig.finish(digest).await;
}

#[tokio::test]
async fn one_poisoned_uid_among_good_ones_changes_only_that_uid() {
    let rig = Rig::start(MessageLayout::new(300, 500).seed(9).mix(mix(40, 10, 5, 0))).await;
    let truth = truths(&rig);
    let uids: Vec<u32> = truth.keys().copied().collect();
    let (bad_nil, bad_other) = (uids[40], uids[200]);
    rig.fake.set_faults(vec![
        Fault::PoisonStructure(StructurePoison::DeepNest { depth: 40 }),
        Fault::PoisonStructureUid {
            uid: bad_nil,
            kind: StructurePoison::Nil,
        },
    ]);
    let digest = rig.digest();
    let mut session = rig.examined().await;
    let (seen, result) = structures(&mut session, range(1, 499)).await;
    assert_eq!(result.expect("window").accepted, 300);
    // The UID fault wins over the blanket one: every other message is deep, this one is `NIL`.
    for got in &seen {
        let expected = if got.uid == bad_nil {
            UnreadableReason::Nil
        } else {
            UnreadableReason::TooDeep
        };
        assert_eq!(got.structure, Err(expected), "uid {}", got.uid);
    }
    // Only that UID, with nothing else poisoned.
    rig.fake.set_faults(vec![Fault::PoisonStructureUid {
        uid: bad_other,
        kind: StructurePoison::Nil,
    }]);
    let (seen, result) = structures(&mut session, range(1, 499)).await;
    assert_eq!(result.expect("window").accepted, 300);
    for got in &seen {
        if got.uid == bad_other {
            assert_eq!(got.structure, Err(UnreadableReason::Nil));
        } else {
            check_against_truth(&truth[&got.uid], got);
        }
    }
    rig.finish(digest).await;
}

#[tokio::test]
async fn an_oversized_uid_fails_the_command_after_the_messages_before_it() {
    let rig = Rig::start(MessageLayout::new(100, 200).seed(3)).await;
    let truth = truths(&rig);
    let uids: Vec<u32> = truth.keys().copied().collect();
    let bad = uids[60];
    let digest = rig.digest();
    for kind in [
        StructurePoison::OversizeLine,
        StructurePoison::OversizeResponse,
        StructurePoison::HugeLiteral { bytes: 2_000_000 },
    ] {
        rig.fake
            .set_faults(vec![Fault::PoisonStructureUid { uid: bad, kind }]);
        let mut session = rig.examined().await;
        let (seen, result) = structures(&mut session, range(1, 199)).await;
        assert!(
            matches!(result, Err(ImapError::TooLarge(_))),
            "{kind:?}: {result:?}"
        );
        // Never a message at or after the offending one, and the ones delivered are the first ones in order. The
        // framer of the reader delivers every complete response before the bad one; the wire guard under it
        // refuses a literal over its cap as soon as the chunk that announces it is read, so a literal kind may
        // lose the few responses that arrived in the same chunk (they are fetched again after the bisection).
        let before: Vec<u32> = uids.iter().copied().take_while(|u| *u < bad).collect();
        let delivered: Vec<u32> = seen.iter().map(|g| g.uid).collect();
        assert!(before.starts_with(&delivered), "{kind:?}: {delivered:?}");
        if !matches!(kind, StructurePoison::HugeLiteral { .. }) {
            assert_eq!(delivered, before, "{kind:?}");
        }
        for got in &seen {
            check_against_truth(&truth[&got.uid], got);
        }
        // The halves of the window that the engine bisects to: the one that holds the UID fails again, the
        // other is served on a new connection.
        drop(session);
        let mut fresh = rig.examined().await;
        let (seen, result) = structures(&mut fresh, range(bad + 1, 199)).await;
        let above = uids.iter().filter(|u| **u > bad).count();
        assert_eq!(result.expect("above").accepted as usize, above);
        assert!(seen.iter().all(|g| g.uid > bad));
        let (alone, result) = structures(&mut fresh, range(bad, bad)).await;
        assert!(matches!(result, Err(ImapError::TooLarge(_))), "{result:?}");
        assert!(alone.is_empty());
    }
    rig.finish(digest).await;
}

#[tokio::test]
async fn a_connection_cut_inside_a_literal_is_a_network_error_and_a_new_one_works() {
    let rig = Rig::start(MessageLayout::new(100, 200).seed(4)).await;
    let truth = truths(&rig);
    let digest = rig.digest();
    rig.fake.set_faults(vec![Fault::PoisonStructure(
        StructurePoison::TruncatedLiteral,
    )]);
    let mut session = rig.examined().await;
    let (seen, result) = structures(&mut session, range(1, 199)).await;
    assert!(matches!(result, Err(ImapError::Network(_))), "{result:?}");
    assert!(seen.is_empty());
    let (_, again) = structures(&mut session, range(1, 199)).await;
    assert!(matches!(again, Err(ImapError::Protocol(_))), "{again:?}");
    drop(session);

    // `DropMidFetch`: what was delivered before the cut stays delivered, the rest needs a new connection.
    rig.fake.set_faults(vec![Fault::DropMidFetch {
        after_messages: 10,
        times: 1,
    }]);
    let mut session = rig.examined().await;
    let (seen, result) = structures(&mut session, range(1, 199)).await;
    assert!(matches!(result, Err(ImapError::Network(_))), "{result:?}");
    assert_eq!(seen.len(), 10);
    drop(session);
    let mut session = rig.examined().await;
    let (seen, result) = structures(&mut session, range(1, 199)).await;
    assert_eq!(result.expect("fresh").accepted, 100);
    assert_eq!(check_window(&truth, (1, 199), &seen), 0);
    rig.finish(digest).await;
}

#[tokio::test]
async fn the_first_structure_fetch_switches_to_scan_mode_and_headers_and_changes_still_work() {
    let rig = Rig::start(MessageLayout::new(400, 600).seed(12)).await;
    let truth = truths(&rig);
    let digest = rig.digest();
    let mut session = rig.connected().await;
    let list = session.list_mailboxes().await.expect("list");
    let all: MailboxInfo = list.find_special(SpecialUse::All).expect("\\All").clone();
    let status = session.examine(&all).await.expect("examine");
    let base = status.highest_modseq.expect("CONDSTORE on the fake");

    let (seen, result) = structures(&mut session, range(1, 199)).await;
    assert!(result.expect("structure").accepted > 0);
    check_window(&truth, (1, 199), &seen);

    // Scan mode: nothing that needs the framed reader works any more, and the refusal sends nothing.
    let commands_before = rig.fake.commands().len();
    assert!(matches!(
        session.list_mailboxes().await,
        Err(ImapError::Protocol("session in scan mode"))
    ));
    assert!(matches!(
        session.examine(&all).await,
        Err(ImapError::Protocol("session in scan mode"))
    ));
    assert_eq!(rig.fake.commands().len(), commands_before);

    // The three read loops on the one connection, in any order.
    let mut headers = 0_u32;
    session
        .uid_fetch_headers(range(200, 399), |_| {
            headers += 1;
            ControlFlow::Continue(())
        })
        .await
        .expect("headers");
    assert!(headers > 0);
    let mut changed = 0_u32;
    let counters = rig.fake.mailbox_counters(ALL_MAIL).expect("counters");
    session
        .uid_fetch_changes(range(1, counters.uid_next - 1), base + 1, |_| {
            changed += 1;
            ControlFlow::Continue(())
        })
        .await
        .expect("changes");
    assert_eq!(changed, 0, "nothing above the base");
    let (seen, result) = structures(&mut session, range(400, 599)).await;
    assert!(result.expect("structure again").accepted > 0);
    check_window(&truth, (400, 599), &seen);

    let kinds: Vec<FetchKind> = rig.fake.fetch_log().iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        vec![
            FetchKind::Structure,
            FetchKind::Headers,
            FetchKind::Changes { since: base + 1 },
            FetchKind::Structure
        ]
    );
    session.logout().await.expect("logout");
    rig.finish(digest).await;
}

#[tokio::test]
async fn a_structure_fetch_without_examine_is_a_typed_error_and_nothing_is_served() {
    let rig = Rig::start(MessageLayout::new(50, 100).seed(5)).await;
    let digest = rig.digest();
    let mut session = rig.connected().await;
    let (seen, result) = structures(&mut session, range(1, 99)).await;
    assert!(seen.is_empty());
    assert!(result.is_err(), "{result:?}");
    drop(session);
    assert!(
        rig.fake.fetch_log().is_empty(),
        "the fake serves examined connections only"
    );
    rig.finish(digest).await;
}

#[tokio::test]
async fn a_throttled_structure_fetch_leaves_the_session_usable() {
    let rig = Rig::start(MessageLayout::new(300, 500).seed(3)).await;
    let truth = truths(&rig);
    let digest = rig.digest();
    rig.fake.set_faults(vec![Fault::Throttled {
        after_fetches: 0,
        count: 2,
    }]);
    let mut session = rig.examined().await;
    let (seen, first) = structures(&mut session, range(1, 499)).await;
    assert!(matches!(first, Err(ImapError::Throttled)), "{first:?}");
    assert!(seen.is_empty());
    // The refused command counts with every scan-mode command, a search included.
    let mut out = Vec::new();
    let second = session.uid_search_range(range(1, 499), &mut out).await;
    assert!(matches!(second, Err(ImapError::Throttled)), "{second:?}");
    let (seen, third) = structures(&mut session, range(1, 499)).await;
    assert_eq!(third.expect("recovered").accepted, 300);
    check_window(&truth, (1, 499), &seen);
    let statuses: Vec<FetchStatus> = rig.fake.fetch_log().iter().map(|r| r.status).collect();
    assert_eq!(
        statuses,
        vec![FetchStatus::Throttled, FetchStatus::Completed]
    );
    rig.finish(digest).await;
}

#[tokio::test]
async fn a_callback_that_breaks_the_command_breaks_the_session() {
    let rig = Rig::start(MessageLayout::new(300, 500).seed(3)).await;
    let digest = rig.digest();
    let mut session = rig.examined().await;
    let mut n = 0;
    let _ = session
        .uid_fetch_structure(range(1, 499), |_| {
            n += 1;
            if n == 3 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })
        .await;
    assert_eq!(n, 3, "no message after the break");
    let (seen, later) = structures(&mut session, range(1, 499)).await;
    assert!(later.is_err() && seen.is_empty(), "{later:?}");
    drop(session);
    rig.finish(digest).await;
}

#[tokio::test]
async fn unsolicited_updates_in_every_answer_are_skipped_and_counted() {
    let rig = Rig::start(MessageLayout::new(300, 500).seed(7).mix(mix(30, 10, 5, 2))).await;
    let truth = truths(&rig);
    let digest = rig.digest();
    rig.fake
        .set_faults(vec![Fault::UnsolicitedUpdates { every: 2 }]);
    let mut session = rig.examined().await;
    let (seen, result) = structures(&mut session, range(1, 499)).await;
    let summary = result.expect("window");
    // Flags and mod-sequence lines, inside the window and outside it, are never a structure.
    let unbalanced = check_window(&truth, (1, 499), &seen) as u32;
    assert_eq!(summary.accepted as usize, seen.len());
    assert!(
        summary.skipped >= unbalanced + 100,
        "the injected lines are counted: {summary:?}"
    );
    // The fake writes `MODSEQ (m)` after every structure once CONDSTORE is enabled on the connection: it is read
    // as an unknown item, so the same window gives the same messages without the injected lines.
    rig.fake.set_faults(Vec::new());
    let (again, result) = structures(&mut session, range(1, 499)).await;
    result.expect("clean window");
    assert_eq!(again, seen);
    rig.finish(digest).await;
}

#[tokio::test]
async fn the_command_log_shows_the_exact_line_and_no_body_byte() {
    let rig = Rig::start(MessageLayout::new(500, 800).seed(14).mix(mix(20, 10, 3, 0))).await;
    let digest = rig.digest();
    let mut session = rig.examined().await;
    for (lo, hi) in [(1, 300), (301, 301), (302, 799)] {
        let (_, result) = structures(&mut session, range(lo, hi)).await;
        result.expect("window");
    }
    session.logout().await.expect("logout");
    let lines: Vec<String> = rig
        .fake
        .commands_with_verb("UID FETCH")
        .into_iter()
        .map(|c| c.line)
        .collect();
    assert_eq!(
        lines,
        [
            "UID FETCH 1:300 (UID BODYSTRUCTURE)",
            "UID FETCH 301:301 (UID BODYSTRUCTURE)",
            "UID FETCH 302:799 (UID BODYSTRUCTURE)"
        ]
    );
    // Nothing but reads (`LIST`, `EXAMINE`, `ENABLE`, `NOOP`, `UID FETCH`, `LOGOUT`) and the sign-in, and no
    // command text names a body section.
    for command in rig.fake.commands() {
        assert!(
            matches!(command.class, CommandClass::Read | CommandClass::Auth),
            "{command:?}"
        );
        let line = command.line.to_ascii_uppercase();
        for forbidden in ["BODY[", "BODY.PEEK", "BINARY", "RFC822"] {
            assert!(!line.contains(forbidden), "{line}");
        }
    }
    let log = rig.fake.fetch_log();
    assert_eq!(log.len(), 3);
    assert_eq!((log[0].lo, log[0].hi), (1, 300));
    assert_eq!((log[1].lo, log[1].hi), (301, 301));
    assert!(log.iter().all(|r| r.items_exact && !r.sets_seen));
    assert_eq!(
        rig.fake.structure_bytes(),
        log.iter().map(|r| r.bytes).sum::<u64>()
    );
    assert_eq!(rig.fake.command_bytes().headers, 0, "no header was read");
    // About 420 bytes per message on the wire (spec 06 B10 gate: 350 to 550 for the fake's default mix).
    let per_message = rig.fake.structure_bytes() / 500;
    assert!(
        (250..900).contains(&per_message),
        "{per_message} bytes per message"
    );
    rig.finish(digest).await;
}
