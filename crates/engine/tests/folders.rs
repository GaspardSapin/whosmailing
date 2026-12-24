//! `folders` and `examine` through the engine: account designation, target resolution, sanitized views, the
//! hostile names and counters of a bad server.

mod common;

use common::*;
use whosmailing_bridge::SpecialUse;
use whosmailing_engine::{AccountRef, EngineError, MailboxTarget};
use whosmailing_fake_imap::{FakeAccount, FakeConfig, FakeMailbox, Locale, Profile};
use whosmailing_imap::{ImapError, SpecialUse as ImapUse};

fn french() -> FakeConfig {
    FakeConfig::default()
        .locale(Locale::Fr)
        .account(FakeAccount::with_profile(
            EMAIL,
            Locale::Fr,
            Profile::Standard,
        ))
}

#[tokio::test]
async fn folders_by_id_and_by_address_give_the_same_view() {
    let env = env(french()).await;
    env.login(EMAIL).await;
    let by_id = env.engine.folders(AccountRef::Id(1)).await.unwrap();
    let by_email = env
        .engine
        .folders(AccountRef::Email("A@GMAIL.com".into()))
        .await
        .unwrap();
    assert_eq!(by_id, by_email);
    let all = by_id
        .folders
        .iter()
        .find(|f| f.special_use == Some(SpecialUse::All))
        .unwrap();
    assert_eq!(all.name, "[Gmail]/Tous les messages");
    assert_eq!(all.wire_name, "[Gmail]/Tous les messages");
    assert!(all.selectable && !all.is_inbox);
    let sent = by_id
        .folders
        .iter()
        .find(|f| f.special_use == Some(SpecialUse::Sent))
        .unwrap();
    assert_eq!(sent.name, "[Gmail]/Messages envoy\u{e9}s");
    assert_eq!(sent.wire_name, "[Gmail]/Messages envoy&AOk-s");
    assert!(by_id.folders.iter().any(|f| f.is_inbox));
    assert!(by_id.folders.iter().any(|f| !f.selectable));
    assert!(by_id.missing_special_use.is_empty());
    env.finish().await;
}

#[tokio::test]
async fn unknown_accounts_and_bad_addresses_are_typed_errors() {
    let env = env(standard()).await;
    // No database yet.
    let result = env.engine.folders(AccountRef::Id(1)).await;
    assert!(
        matches!(result, Err(EngineError::AccountNotFound)),
        "{result:?}"
    );
    env.login(EMAIL).await;
    assert_eq!(
        code(&env.engine.folders(AccountRef::Id(99)).await),
        "accountNotFound"
    );
    assert_eq!(
        code(
            &env.engine
                .folders(AccountRef::Email("other@gmail.com".into()))
                .await
        ),
        "accountNotFound"
    );
    assert_eq!(
        code(
            &env.engine
                .folders(AccountRef::Email("not an address".into()))
                .await
        ),
        "invalidEmail"
    );
    env.finish().await;
}

#[tokio::test]
async fn a_hidden_all_mail_is_reported_in_the_view() {
    let config = FakeConfig::default().account(FakeAccount::with_profile(
        EMAIL,
        Locale::En,
        Profile::HiddenAll,
    ));
    let env = env(config).await;
    env.login(EMAIL).await;
    let folders = env.engine.folders(AccountRef::Id(1)).await.unwrap();
    assert_eq!(folders.missing_special_use, [SpecialUse::All]);
    env.finish().await;
}

#[tokio::test]
async fn hostile_names_are_dropped_or_clipped_in_the_view() {
    let long = "L".repeat(400);
    let mailboxes = vec![
        FakeMailbox::new("INBOX"),
        FakeMailbox::new("Pay\u{200B}Pal"), // an invisible character: dropped
        FakeMailbox::new("Fine/Name"),
        FakeMailbox::new(long.as_str()), // clipped to 256 characters
        FakeMailbox::new("bad").with_wire_name("&AOk"), // undecodable: dropped
    ];
    let config = FakeConfig::default().account(FakeAccount::new(EMAIL).with_mailboxes(mailboxes));
    let env = env(config).await;
    env.login(EMAIL).await;
    let folders = env.engine.folders(AccountRef::Id(1)).await.unwrap();
    assert_eq!(folders.dropped, 2, "{folders:?}");
    let names: Vec<&str> = folders.folders.iter().map(|f| f.name.as_str()).collect();
    assert!(names.contains(&"Fine/Name"));
    let clipped = folders
        .folders
        .iter()
        .find(|f| f.name.starts_with("LLL"))
        .unwrap();
    assert_eq!(clipped.name.chars().count(), 256);
    assert!(clipped.name.ends_with('\u{2026}'));
    assert!(clipped.wire_name.chars().count() <= 256);
    env.finish().await;
}

#[tokio::test]
async fn examine_by_name_by_role_and_by_inbox() {
    let mailboxes = vec![
        FakeMailbox::new("INBOX")
            .with_messages(3)
            .with_uid_validity(5)
            .with_uid_next(4),
        FakeMailbox::new("[Gmail]").with_attributes(&["\\Noselect", "\\HasChildren"]),
        FakeMailbox::new("[Gmail]/Tous les messages")
            .with_attributes(&["\\All", "\\HasNoChildren"])
            .with_messages(1234)
            .with_uid_validity(77)
            .with_uid_next(1300)
            .with_highest_modseq(Some(99_999)),
        FakeMailbox::new("[Gmail]/Corbeille")
            .with_attributes(&["\\Trash"])
            .with_messages(8),
    ];
    let config = FakeConfig::default().account(FakeAccount::new(EMAIL).with_mailboxes(mailboxes));
    let env = env(config).await;
    env.login(EMAIL).await;

    let by_role = env
        .engine
        .examine(AccountRef::Id(1), MailboxTarget::Special(ImapUse::All))
        .await
        .unwrap();
    assert_eq!(by_role.mailbox.name, "[Gmail]/Tous les messages");
    assert_eq!(by_role.mailbox.special_use, Some(SpecialUse::All));
    assert!(by_role.read_only);
    assert_eq!(
        (by_role.exists, by_role.uid_validity, by_role.uid_next),
        (1234, 77, 1300)
    );
    assert_eq!(by_role.highest_modseq, Some(99_999));
    assert_eq!(by_role.account.email, EMAIL);
    assert!(by_role.capabilities.iter().any(|c| c == "CONDSTORE"));

    let by_name = env
        .engine
        .examine(
            AccountRef::Email(EMAIL.into()),
            MailboxTarget::Name("[Gmail]/Corbeille".into()),
        )
        .await
        .unwrap();
    assert_eq!(by_name.exists, 8);

    let inbox = env
        .engine
        .examine(AccountRef::Id(1), MailboxTarget::Name("inbox".into()))
        .await
        .unwrap();
    assert!(inbox.mailbox.is_inbox);
    assert_eq!(inbox.exists, 3);

    // Only EXAMINE was ever sent, never SELECT: the fake's log proves it.
    assert_eq!(env.fake.commands_with_verb("EXAMINE").len(), 3);
    assert!(env.fake.commands_with_verb("SELECT").is_empty());
    env.finish().await;
}

#[tokio::test]
async fn an_unlisted_name_or_role_is_mailbox_not_found_and_is_never_sent_to_the_server() {
    let env = env(standard()).await;
    env.login(EMAIL).await;
    let before = env.fake.commands_with_verb("EXAMINE").len();
    for target in [
        MailboxTarget::Name("Nope".into()),
        MailboxTarget::Name("[Gmail]".into()), // listed but \Noselect
        MailboxTarget::Name("INBOX\" (CONDSTORE) \"x".into()), // an injection attempt is just an unlisted name
        MailboxTarget::Special(ImapUse::Archive),
    ] {
        let result = env.engine.examine(AccountRef::Id(1), target.clone()).await;
        assert!(
            matches!(result, Err(EngineError::Imap(ImapError::No))),
            "{target:?}: {result:?}"
        );
        assert_eq!(code(&result), "mailboxNotFound");
    }
    assert_eq!(env.fake.commands_with_verb("EXAMINE").len(), before);
    env.finish().await;
}

#[tokio::test]
async fn hostile_counters_are_a_protocol_error_in_the_engine_too() {
    let mailboxes = vec![FakeMailbox::new("INBOX").with_messages(99_000_000)];
    let config = FakeConfig::default().account(FakeAccount::new(EMAIL).with_mailboxes(mailboxes));
    let env = env(config).await;
    env.login(EMAIL).await;
    let result = env
        .engine
        .examine(AccountRef::Id(1), MailboxTarget::Name("INBOX".into()))
        .await;
    assert_eq!(code(&result), "imapProtocol");
    env.finish().await;
}
