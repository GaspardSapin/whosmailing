//! QA step 7, `whosmailing-fake-imap` (`make qa-step7`): can the oracle be fooled? Written from
//! `docs/specs/07-trash.md` sections 12 and 16 (row `fake-imap`), over raw TLS connections that bypass the
//! client guard, so the fake sees whatever a hostile or buggy client could send.
//!
//! The property: after any stray line, either the fake refused it and its content is unchanged, or the oracle
//! (`assert_trash_moves_only` with an empty confirmed list, `assert_conservation`, `assert_no_other_write`) fails.
//! Mode `Off` answers every write `NO` and changes nothing.

#[path = "common/mod.rs"]
mod common;

use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, FakeGmail, MessageLayout, TrashAllowed, TrashMoveMode,
};

use common::{ALL_MAIL, ME, Raw};

const TRASH: &str = "[Gmail]/Trash";

fn panics(f: impl FnOnce()) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).is_err()
}

async fn fake(mode: TrashMoveMode) -> FakeGmail {
    FakeGmail::start(
        FakeConfig::default()
            .trash_move(mode)
            .account(FakeAccount::new(ME).with_scan_layout(MessageLayout::new(60, 100).seed(4))),
    )
    .await
    .unwrap()
}

fn stray_lines(uid: u32) -> Vec<String> {
    let u = uid.to_string();
    vec![
        format!("uid move {u} \"{TRASH}\""),
        format!("UID  MOVE {u} \"{TRASH}\""),
        format!("UID\tMOVE {u} \"{TRASH}\""),
        format!("UID MOVE {u} {TRASH}"),
        format!("UID MOVE {u} \"[gmail]/trash\""),
        format!("UID MOVE {u} \"INBOX\""),
        format!("UID MOVE {u} \"[Gmail]/Spam\""),
        format!("UID MOVE {u}:* \"{TRASH}\""),
        format!("MOVE 1 \"{TRASH}\""),
        format!("UID COPY {u} \"{TRASH}\""),
        format!("UID STORE {u} +FLAGS (\\Deleted)"),
        format!("UID STORE {u} +X-GM-LABELS (\\Trash)"),
        format!("UID STORE {u} FLAGS.SILENT (\\Seen)"),
        "UID EXPUNGE 1:*".to_owned(),
        "EXPUNGE".to_owned(),
        "CLOSE".to_owned(),
        "UNSELECT".to_owned(),
        format!("UID MOVE {u} \"{TRASH}\" extra"),
        format!("UID MOVE {u}\u{0}1 \"{TRASH}\""),
        "DELETE \"[Gmail]/Trash\"".to_owned(),
        format!("RENAME \"{TRASH}\" \"x\""),
        "ENABLE QRESYNC".to_owned(),
        "COMPRESS DEFLATE".to_owned(),
        "STATUS \"INBOX\" (MESSAGES)".to_owned(),
    ]
}

#[tokio::test]
async fn no_stray_line_changes_gmail_without_the_oracle_noticing() {
    for mode in [TrashMoveMode::On, TrashMoveMode::OnWithoutMove] {
        let probe = fake(mode).await;
        let n = stray_lines(probe.existing_uids(ALL_MAIL)[3]).len();
        probe.shutdown().await;
        for i in 0..n {
            // A fresh fake per line: the oracle is cumulative over the log.
            let f = fake(mode).await;
            let uids = f.existing_uids(ALL_MAIL);
            let line = stray_lines(uids[3]).swap_remove(i);
            let before = f.snapshot(ME).unwrap();
            let mut raw = Raw::logged_in(&f, ME).await;
            let _ = raw.cmd("S1", &format!("SELECT \"{ALL_MAIL}\"")).await;
            let _ = raw.cmd("X1", &line).await;
            let changed = panics(|| {
                f.assert_conservation(&before, &[]);
            }) || panics(|| f.assert_no_other_write(&before));
            let flagged =
                panics(|| f.assert_trash_moves_only(&TrashAllowed::new(Vec::<u32>::new())));
            assert!(
                !changed || flagged,
                "{mode:?}: {line:?} changed Gmail and the trash move oracle stayed silent"
            );
            // Nothing was confirmed, so even the SELECT alone is a violation of the empty list.
            // ENABLE, COMPRESS and STATUS are not writes; the oracle's list (spec 12) does not name them, and the
            // client guard (not the oracle) refuses them under `Policy::TrashMove`.
            let benign = ["ENABLE", "STATUS"].iter().any(|v| line.starts_with(v));
            assert!(
                flagged || benign,
                "{mode:?}: {line:?} flagged={flagged} (benign verbs pass, every other stray line fails)"
            );
            f.shutdown().await;
        }
    }
}

#[tokio::test]
async fn mode_off_refuses_every_write_and_changes_nothing() {
    let f = fake(TrashMoveMode::Off).await;
    let uids = f.existing_uids(ALL_MAIL);
    let before = f.snapshot(ME).unwrap();
    let mut raw = Raw::logged_in(&f, ME).await;
    for line in std::iter::once(format!("SELECT \"{ALL_MAIL}\"")).chain(stray_lines(uids[1])) {
        let reply = raw.cmd("W1", &line).await;
        let tagged = reply.last().cloned().unwrap_or_default();
        assert!(
            !tagged.starts_with("W1 OK")
                || line.starts_with("STATUS")
                || line.starts_with("ENABLE"),
            "{line:?} was accepted with writes off: {tagged}"
        );
    }
    f.assert_conservation(&before, &[]);
    f.assert_no_other_write(&before);
    assert!(f.move_records().is_empty());
    f.shutdown().await;
}

#[tokio::test]
async fn trash_is_a_one_way_street_whatever_the_client_tries() {
    let f = fake(TrashMoveMode::On).await;
    let uids = f.existing_uids(ALL_MAIL);
    let before = f.snapshot(ME).unwrap();
    let mut raw = Raw::logged_in(&f, ME).await;
    let _ = raw.cmd("S1", &format!("SELECT \"{ALL_MAIL}\"")).await;
    let r = raw
        .cmd("M1", &format!("UID MOVE {} \"{TRASH}\"", uids[0]))
        .await;
    assert!(r.last().unwrap().starts_with("M1 OK"), "{r:?}");
    let in_trash = f.trash_messages(ME);
    assert_eq!(in_trash.len(), 1);
    let mut t = Raw::logged_in(&f, ME).await;
    let _ = t.cmd("S2", &format!("SELECT \"{TRASH}\"")).await;
    for line in [
        format!("UID MOVE {} \"{ALL_MAIL}\"", in_trash[0].uid),
        format!("UID MOVE {} \"INBOX\"", in_trash[0].uid),
        format!("UID STORE {} +FLAGS (\\Deleted)", in_trash[0].uid),
        "EXPUNGE".to_owned(),
        "CLOSE".to_owned(),
    ] {
        let _ = t.cmd("T1", &line).await;
    }
    assert_eq!(
        f.trash_messages(ME),
        in_trash,
        "Trash lost or changed a message"
    );
    f.assert_conservation(&before, &uids[..1]);
    f.shutdown().await;
}

#[tokio::test]
async fn a_move_of_a_set_the_fake_cannot_parse_moves_nothing_and_is_logged() {
    let f = fake(TrashMoveMode::On).await;
    let before = f.snapshot(ME).unwrap();
    let mut raw = Raw::logged_in(&f, ME).await;
    let _ = raw.cmd("S1", &format!("SELECT \"{ALL_MAIL}\"")).await;
    for set in [
        "",
        "0",
        "1:",
        ":1",
        "a",
        "1:99999999999",
        "-1",
        "1,,2",
        "4294967296",
        &"9,".repeat(5000),
    ] {
        let r = raw.cmd("M1", &format!("UID MOVE {set} \"{TRASH}\"")).await;
        assert!(!r.last().unwrap().starts_with("M1 OK"), "{set:.20}: {r:?}");
    }
    f.assert_conservation(&before, &[]);
    assert!(f.move_records().iter().all(|m| m.moved.is_empty()));
    f.shutdown().await;
}
