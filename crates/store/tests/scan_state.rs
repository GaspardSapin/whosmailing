//! Accounts, mailboxes, scan chunks (resume), IMAP usage and quota.

mod common;

use whosmailing_model::{DemoConfig, generate};
use whosmailing_store::{MailboxState, Store, StoreError};

#[test]
fn accounts_and_mailboxes() {
    let mut s = Store::open_in_memory().unwrap();
    let a = s.ensure_account("me@gmail.com").unwrap();
    assert_eq!(s.ensure_account("me@gmail.com").unwrap(), a);
    let b = s.ensure_account("other@example.com").unwrap();
    assert_ne!(a, b);

    assert_eq!(s.ensure_mailbox(a, "[Gmail]/All Mail", 11).unwrap(), 0);
    assert_eq!(s.ensure_mailbox(a, "[Gmail]/Sent Mail", 12).unwrap(), 1);
    assert_eq!(s.ensure_mailbox(b, "[Gmail]/All Mail", 13).unwrap(), 2);
    // Existing mailbox: same id, stored uidvalidity unchanged.
    assert_eq!(s.ensure_mailbox(a, "[Gmail]/All Mail", 99).unwrap(), 0);
    assert_eq!(s.mailbox_state(0).unwrap().uidvalidity, 11);
    assert!(matches!(
        s.ensure_mailbox(4242, "INBOX", 1),
        Err(StoreError::NotFound(_))
    ));

    let st = MailboxState {
        uidvalidity: 11,
        uidnext: Some(5001),
        highest_modseq: Some(u64::MAX - 1),
        max_uid: 5000,
        exists_count: Some(4990),
        last_full_scan_at: Some(1_790_000_000),
        last_sync_at: None,
        special_use: Some("\\All".into()),
    };
    s.set_mailbox_state(0, &st).unwrap();
    assert_eq!(s.mailbox_state(0).unwrap(), st);
    assert!(matches!(s.mailbox_state(77), Err(StoreError::NotFound(_))));
    assert!(matches!(
        s.set_mailbox_state(77, &st),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn chunks_resume_and_reset() {
    let model = generate(&DemoConfig {
        count: 3_000,
        seed: 4,
        ..DemoConfig::default()
    });
    let (_dir, path) = common::temp_db("scan.db");
    {
        let mut s = Store::open(&path).unwrap();
        let acc = s.ensure_account("demo@gmail.com").unwrap();
        let mb = s.ensure_mailbox(acc, "[Gmail]/All Mail", 7).unwrap();
        let plan = [(1, 1000), (1001, 2000), (2001, 3000)];
        s.plan_chunks(mb, 7, &plan).unwrap();
        assert_eq!(s.pending_chunks(mb).unwrap(), plan.to_vec());

        s.persist_chunk(&model, 0..1000, mb, 1, 123).unwrap();
        // Unplanned chunk: error and nothing written (rows rolled back).
        assert!(matches!(
            s.persist_chunk(&model, 1000..2000, mb, 999, 1),
            Err(StoreError::InvalidInput(_))
        ));
        assert_eq!(s.message_count().unwrap(), 1000);
        assert!(s.plan_chunks(mb, 7, &[(5, 1)]).is_err());
    }
    // Restart: planning again keeps done chunks done.
    let mut s = Store::open(&path).unwrap();
    s.plan_chunks(0, 7, &[(1, 1000), (1001, 2000), (2001, 3000)])
        .unwrap();
    assert_eq!(
        s.pending_chunks(0).unwrap(),
        vec![(1001, 2000), (2001, 3000)]
    );
    // Another UIDVALIDITY is refused until the mailbox is reset.
    assert!(matches!(
        s.plan_chunks(0, 8, &[(1, 10)]),
        Err(StoreError::InvalidInput(_))
    ));

    s.reset_mailbox(0).unwrap();
    assert_eq!(s.message_count().unwrap(), 0);
    assert!(s.pending_chunks(0).unwrap().is_empty());
    let st = s.mailbox_state(0).unwrap();
    assert_eq!((st.max_uid, st.uidnext, st.highest_modseq), (0, None, None));
    s.set_mailbox_state(
        0,
        &MailboxState {
            uidvalidity: 8,
            ..st
        },
    )
    .unwrap();
    s.plan_chunks(0, 8, &[(1, 10)]).unwrap();
    assert!(matches!(s.reset_mailbox(9), Err(StoreError::NotFound(_))));
}

#[test]
fn imap_usage_and_quota() {
    let mut s = Store::open_in_memory().unwrap();
    let a = s.ensure_account("me@gmail.com").unwrap();
    assert_eq!(s.imap_bytes(a, 20_000).unwrap(), 0);
    s.add_imap_bytes(a, 20_000, 1_000).unwrap();
    s.add_imap_bytes(a, 20_000, 2_500).unwrap();
    s.add_imap_bytes(a, 20_001, 7).unwrap();
    assert_eq!(s.imap_bytes(a, 20_000).unwrap(), 3_500);
    assert_eq!(s.imap_bytes(a, 20_001).unwrap(), 7);
    assert!(s.add_imap_bytes(a, 1, u64::MAX).is_err());
    // Saturates instead of overflowing into a REAL.
    s.add_imap_bytes(a, 2, i64::MAX as u64).unwrap();
    s.add_imap_bytes(a, 2, 10).unwrap();
    assert_eq!(s.imap_bytes(a, 2).unwrap(), i64::MAX as u64);

    assert_eq!(s.quota(a).unwrap(), None);
    s.set_quota(a, 1_234, 15_000_000, 1_790_000_000).unwrap();
    assert_eq!(
        s.quota(a).unwrap(),
        Some((1_234, 15_000_000, 1_790_000_000))
    );
    assert!(matches!(
        s.set_quota(999, 1, 2, 3),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn default_path_shape() {
    // `directories::ProjectDirs::from("app", "WhosMailing", "WhosMailing")` lays the
    // application directory out differently per OS: Windows keeps the case of
    // organization and application (`WhosMailing\WhosMailing\data`), macOS builds a
    // bundle id (`app.WhosMailing.WhosMailing`), the other Unixes lowercase the
    // application name (`whosmailing`). Compare whole path components, not substrings.
    let expected: &[&str] = if cfg!(windows) {
        &["WhosMailing", "WhosMailing", "data", "whosmailing.db"]
    } else if cfg!(target_os = "macos") {
        &[
            "Application Support",
            "app.WhosMailing.WhosMailing",
            "whosmailing.db",
        ]
    } else {
        &["whosmailing", "whosmailing.db"]
    };
    // A home directory is always resolvable on Windows (known folders); elsewhere it
    // comes from `$HOME` (or the passwd entry), so only skip when `$HOME` is unset.
    let must_resolve = cfg!(windows) || std::env::var_os("HOME").is_some();

    match Store::default_path() {
        Some(p) => {
            assert!(p.is_absolute(), "default path must be absolute: {p:?}");
            let tail: Vec<_> = p
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            assert!(
                tail.len() > expected.len(),
                "default path {p:?} has no directory above the app folder"
            );
            let got = &tail[tail.len() - expected.len()..];
            assert_eq!(got, expected, "unexpected default path shape: {p:?}");
            // Exactly one path ends in the file name: it is a file path, not a directory.
            assert_eq!(p.file_name().unwrap(), "whosmailing.db");
        }
        None => assert!(
            !must_resolve,
            "default_path() returned None with a home dir"
        ),
    }
}
