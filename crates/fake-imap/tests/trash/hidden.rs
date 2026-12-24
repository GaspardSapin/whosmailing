//! A Gmail account whose Trash or All Mail is hidden from IMAP ("Show in IMAP" unchecked): `LIST` does not list it,
//! the write commands find no destination or no source, and nothing moves.

use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, FakeGmail, Locale, MessageLayout, Profile, TrashMoveMode,
};

use crate::common::{ALL_MAIL, ME, Raw, last};
use crate::support::{TRASH, canon};

async fn start(account: FakeAccount) -> FakeGmail {
    FakeGmail::start(
        FakeConfig::default()
            .trash_move(TrashMoveMode::On)
            .account(account),
    )
    .await
    .expect("fake starts")
}

async fn listed_attributes(raw: &mut Raw) -> Vec<String> {
    let reply = raw.cmd("L1", "LIST \"\" \"*\"").await;
    assert!(last(&reply).starts_with("L1 OK"), "{reply:?}");
    reply
        .into_iter()
        .filter(|l| l.starts_with("* LIST ("))
        .collect()
}

#[tokio::test]
async fn a_hidden_trash_is_not_listed_and_a_move_finds_no_destination() {
    let layout = MessageLayout::new(40, 80).seed(3);
    let fake = start(FakeAccount::new(ME).with_scan_layout(layout).hide_trash()).await;
    let uids = fake.existing_uids(ALL_MAIL);
    let before = fake.snapshot(ME).expect("snapshot");
    let mut raw = Raw::logged_in(&fake, ME).await;
    let listed = listed_attributes(&mut raw).await;
    assert!(listed.iter().all(|l| !l.contains("\\Trash")), "{listed:?}");
    assert!(listed.iter().any(|l| l.contains("\\All")), "{listed:?}");
    let reply = raw.cmd("S1", &format!("SELECT \"{ALL_MAIL}\"")).await;
    assert!(last(&reply).starts_with("S1 OK [READ-WRITE]"), "{reply:?}");
    let reply = raw
        .cmd("M1", &format!("UID MOVE {} \"{TRASH}\"", canon(&uids[..1])))
        .await;
    assert!(last(&reply).starts_with("M1 NO"), "{reply:?}");
    assert_eq!(fake.existing_uids(ALL_MAIL), uids, "nothing moved");
    fake.assert_conservation(&before, &[]);
    fake.shutdown().await;
}

#[tokio::test]
async fn the_hidden_trash_profile_is_the_same_account() {
    let fake = start(FakeAccount::with_profile(
        ME,
        Locale::En,
        Profile::HiddenTrash,
    ))
    .await;
    let mut raw = Raw::logged_in(&fake, ME).await;
    let listed = listed_attributes(&mut raw).await;
    assert!(listed.iter().all(|l| !l.contains("\\Trash")), "{listed:?}");
    assert_eq!(listed.len(), 8, "{listed:?}");
    fake.shutdown().await;
}

#[tokio::test]
async fn a_hidden_all_mail_is_not_listed_and_cannot_be_selected() {
    let fake = start(FakeAccount::with_profile(
        ME,
        Locale::En,
        Profile::HiddenAll,
    ))
    .await;
    let mut raw = Raw::logged_in(&fake, ME).await;
    let listed = listed_attributes(&mut raw).await;
    assert!(listed.iter().all(|l| !l.contains("\\All")), "{listed:?}");
    assert!(listed.iter().any(|l| l.contains("\\Trash")), "{listed:?}");
    let reply = raw.cmd("S1", &format!("SELECT \"{ALL_MAIL}\"")).await;
    assert!(last(&reply).starts_with("S1 NO"), "{reply:?}");
    let reply = raw.cmd("M1", &format!("UID MOVE 1 \"{TRASH}\"")).await;
    assert!(
        last(&reply).starts_with("M1 BAD") || last(&reply).starts_with("M1 NO"),
        "{reply:?}"
    );
    fake.shutdown().await;
}
