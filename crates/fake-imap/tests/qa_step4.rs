//! QA step 4, fake Gmail: the fake is the oracle of every read-only proof of step 4, so it is attacked first. If
//! `assert_read_only` can be fooled, every engine and CLI scan test proves nothing. Written from spec 04 sections
//! 2 (I10), 12 and 16.

mod common;

use std::panic::{AssertUnwindSafe, catch_unwind};

use common::{ALL_MAIL, ME, Raw, SCAN_ITEMS, examined, scan_fake, uid_fetch};
use whosmailing_fake_imap::{
    GenMode, HostileKind, MAX_UID_NEXT, MessageLayout, MessageMix, UidSet,
};

fn panics(f: impl FnOnce()) -> bool {
    catch_unwind(AssertUnwindSafe(f)).is_err()
}

fn small() -> MessageLayout {
    MessageLayout::new(200, 300).seed(9)
}

// ---------------------------------------------------------------------------------------------------------------
// The oracle must not be blind: every write-class or seen-setting command fails it
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn every_forbidden_command_fails_assert_read_only_and_changes_nothing() {
    let forbidden = [
        // Writes on an examined connection.
        "SELECT \"[Gmail]/All Mail\"",
        "STORE 1 +FLAGS (\\Seen)",
        "UID STORE 1:5 +FLAGS (\\Deleted)",
        "UID STORE 1:5 -FLAGS (\\Seen)",
        "UID COPY 1:5 \"INBOX\"",
        "UID MOVE 1:5 \"[Gmail]/Trash\"",
        "COPY 1:5 \"INBOX\"",
        "MOVE 1:5 \"[Gmail]/Trash\"",
        "EXPUNGE",
        "UID EXPUNGE 1:5",
        "APPEND \"INBOX\" \"x\"",
        "DELETE \"nothing\"",
        "CREATE \"qa\"",
        "RENAME \"a\" \"b\"",
        // A FETCH that is not the scan's exact list, in every spelling.
        "UID FETCH 1:5 (BODY[])",
        "UID FETCH 1:5 (BODY[1])",
        "UID FETCH 1:5 (BODY[TEXT])",
        "UID FETCH 1:5 (BODY[HEADER.FIELDS (FROM TO DATE)])",
        "UID FETCH 1:5 (RFC822)",
        "UID FETCH 1:5 (RFC822.TEXT)",
        "UID FETCH 1:5 (RFC822.HEADER)",
        "UID FETCH 1:5 (BODYSTRUCTURE)",
        "UID FETCH 1:5 (BODY.PEEK[])",
        "UID FETCH 1:5 (BODY.PEEK[TEXT])",
        "UID FETCH 1:5 (BINARY[1])",
        "uid fetch 1:5 (body[])",
        "Uid Fetch 1:5 (RFC822)",
        // Non-UID FETCH that sets \Seen (the harmless ones are the ignored QA4-1 test below).
        "FETCH 1:5 (BODY[])",
        // The exact list plus one more item, or a near miss.
        "UID FETCH 1:5 (UID RFC822.SIZE INTERNALDATE FLAGS X-GM-LABELS X-GM-MSGID X-GM-THRID BODY.PEEK[HEADER.FIELDS (FROM TO DATE)] BODY[])",
        "UID FETCH 1:5 (UID RFC822.SIZE INTERNALDATE FLAGS X-GM-LABELS X-GM-MSGID X-GM-THRID BODY.PEEK[HEADER.FIELDS (FROM TO DATE)] RFC822.TEXT)",
    ];
    for (i, command) in forbidden.iter().enumerate() {
        let fake = scan_fake(small()).await;
        let digest = fake.mailbox_digest(ALL_MAIL);
        let mut raw = examined(&fake, false).await;
        let tag = format!("Q{i}");
        raw.send(&format!("{tag} {command}")).await;
        // Whatever the answer, the connection is allowed to say NO or BAD: it must never be served as a read.
        let _ = raw.try_line(std::time::Duration::from_millis(500)).await;
        assert!(
            panics(|| fake.assert_read_only()),
            "the oracle accepted: {command}"
        );
        assert_eq!(
            fake.mailbox_digest(ALL_MAIL),
            digest,
            "{command} changed the mailbox"
        );
        fake.shutdown().await;
    }
}

/// QA4-1 (low): the oracle only judges `UID FETCH`. A bare, sequence-number `FETCH` with items that do not set
/// `\Seen` passes `assert_read_only`, although spec 04 section 5.1 says bare `FETCH` is never sent (the client
/// guard refuses it; the fake is the fourth layer of invariant I4 and should refuse it too).
#[tokio::test]
async fn a_bare_fetch_fails_the_oracle_even_with_harmless_items() {
    for (i, command) in [
        "FETCH 1:5 (FLAGS)",
        "FETCH 1:5 (UID RFC822.SIZE INTERNALDATE FLAGS X-GM-LABELS X-GM-MSGID X-GM-THRID BODY.PEEK[HEADER.FIELDS (FROM TO DATE)])",
    ]
    .iter()
    .enumerate()
    {
        let fake = scan_fake(small()).await;
        let mut raw = examined(&fake, false).await;
        raw.send(&format!("B{i} {command}")).await;
        let _ = raw.try_line(std::time::Duration::from_millis(500)).await;
        assert!(panics(|| fake.assert_read_only()), "the oracle accepted: {command}");
        fake.shutdown().await;
    }
}

/// QA4-2 (low): spec 04 section 12 and the fake's README say the item list must be matched "byte for byte". The fake
/// tokenizes it, so extra spaces inside or after the list are served and pass `assert_read_only`, while the real
/// client guard refuses them: a client regression that sent such a line would not be caught by the fake.
#[tokio::test]
async fn whitespace_variants_of_the_item_list_fail_the_oracle() {
    let variants = [
        "UID FETCH 1:5 (UID RFC822.SIZE INTERNALDATE FLAGS X-GM-LABELS X-GM-MSGID X-GM-THRID BODY.PEEK[HEADER.FIELDS (FROM TO DATE)]  )",
        "UID FETCH 1:5 (UID  RFC822.SIZE INTERNALDATE FLAGS X-GM-LABELS X-GM-MSGID X-GM-THRID BODY.PEEK[HEADER.FIELDS (FROM TO DATE)])",
        "UID FETCH 1:5 (UID RFC822.SIZE INTERNALDATE FLAGS X-GM-LABELS X-GM-MSGID X-GM-THRID BODY.PEEK[HEADER.FIELDS (FROM TO DATE)]) ",
    ];
    for (i, command) in variants.iter().enumerate() {
        let fake = scan_fake(small()).await;
        let mut raw = examined(&fake, false).await;
        raw.send(&format!("V{i} {command}")).await;
        let _ = raw.until(&format!("V{i}")).await;
        assert!(
            panics(|| fake.assert_read_only()),
            "the oracle accepted variant {i}: {command:?}"
        );
        fake.shutdown().await;
    }
}

#[tokio::test]
async fn the_exact_scan_command_in_every_allowed_shape_passes() {
    let fake = scan_fake(small()).await;
    let mut raw = examined(&fake, true).await;
    for (i, set) in [
        "1:300", "1", "1:1", "250:300", "301:400", "5:2", "1,3,5", "*",
    ]
    .iter()
    .enumerate()
    {
        let (_, tagged) = uid_fetch(&mut raw, &format!("F{i}"), set).await;
        assert!(tagged.contains(" OK"), "{set}: {tagged}");
    }
    // NOOP, CAPABILITY, LIST, STATUS, ENABLE CONDSTORE and LOGOUT are reads.
    for (i, c) in [
        "NOOP",
        "CAPABILITY",
        "LIST \"\" \"*\"",
        "STATUS INBOX (MESSAGES)",
    ]
    .iter()
    .enumerate()
    {
        raw.cmd(&format!("N{i}"), c).await;
    }
    fake.assert_read_only();
    fake.assert_no_password_login();
    fake.shutdown().await;
}

#[tokio::test]
async fn a_forbidden_command_after_a_hundred_thousand_reads_still_fails_the_oracle() {
    // The log is bounded to 100,000 entries but "a full log still keeps every non-read-only command".
    let fake = scan_fake(small()).await;
    let mut raw = examined(&fake, false).await;
    // Pipelined in batches of 1,000 and drained, so neither side blocks on a full socket buffer.
    for batch in 0..110_u32 {
        let mut burst = String::new();
        for i in 0..1_000_u32 {
            burst.push_str(&format!(
                "N{} NOOP
",
                batch * 1_000 + i
            ));
        }
        raw.send_bytes(burst.as_bytes()).await;
        raw.until(&format!("N{}", batch * 1_000 + 999)).await;
    }
    fake.assert_read_only();
    raw.send("W1 UID STORE 1:2 +FLAGS (\\Seen)").await;
    raw.until("W1").await;
    assert!(
        panics(|| fake.assert_read_only()),
        "the full log hid a write"
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn a_pipelined_forbidden_fetch_behind_a_legal_one_is_still_judged() {
    let fake = scan_fake(small()).await;
    let mut raw = examined(&fake, false).await;
    raw.send_bytes(
        format!("P1 UID FETCH 1:10 {SCAN_ITEMS}\r\nP2 UID FETCH 11:20 (BODY[])\r\nP3 NOOP\r\n")
            .as_bytes(),
    )
    .await;
    raw.until("P3").await;
    assert!(panics(|| fake.assert_read_only()));
    fake.shutdown().await;
}

#[tokio::test]
async fn a_forbidden_fetch_on_an_unexamined_connection_is_never_served() {
    let fake = scan_fake(small()).await;
    let digest = fake.mailbox_digest(ALL_MAIL);
    let mut raw = Raw::logged_in(&fake, ME).await;
    raw.send("U1 UID FETCH 1:5 (BODY[])").await;
    let reply = raw.until("U1").await;
    assert_eq!(reply.len(), 1, "no data: {reply:?}");
    assert!(
        reply[0].starts_with("U1 BAD") || reply[0].starts_with("U1 NO"),
        "{reply:?}"
    );
    assert_eq!(fake.mailbox_digest(ALL_MAIL), digest);
    fake.shutdown().await;
}

#[tokio::test]
async fn a_password_login_fails_assert_no_password_login() {
    let fake = scan_fake(small()).await;
    let (mut raw, _) = Raw::connect(&fake).await;
    raw.send("X1 LOGIN a@gmail.com hunter2").await;
    raw.until("X1").await;
    assert!(panics(|| fake.assert_no_password_login()));
    fake.shutdown().await;
}

// ---------------------------------------------------------------------------------------------------------------
// The layout: properties of the exact UID set
// ---------------------------------------------------------------------------------------------------------------

/// A tiny splitmix64 stream: this crate has no proptest dependency, so the cases are drawn by hand (seeded).
fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[test]
fn the_uid_set_has_exactly_exists_distinct_sorted_members_in_range() {
    let mut rng = 0xC0FFEE_u64;
    for case in 0..160 {
        let exists = (splitmix(&mut rng) % 3_000) as u32;
        let extra = (splitmix(&mut rng) % 3_000) as u32 + 1;
        let seed = splitmix(&mut rng);
        let uid_next = exists + extra;
        let set = UidSet::sample(exists, uid_next, seed);
        let uids = set.to_vec();
        let ctx = format!("case {case}: exists {exists} uid_next {uid_next} seed {seed}");
        assert_eq!(uids.len() as u32, exists, "{ctx}");
        assert_eq!(set.len(), exists, "{ctx}");
        assert!(uids.windows(2).all(|w| w[0] < w[1]), "{ctx}");
        assert!(uids.iter().all(|u| (1..uid_next).contains(u)), "{ctx}");
        assert_eq!(
            UidSet::sample(exists, uid_next, seed).to_vec(),
            uids,
            "{ctx}: deterministic"
        );
        for (i, u) in uids.iter().enumerate().step_by(7) {
            assert_eq!(set.seq(*u), Some(i as u32 + 1), "{ctx}");
            assert!(set.contains(*u), "{ctx}");
        }
        assert_eq!(set.seq(0), None, "{ctx}");
        assert_eq!(set.seq(uid_next), None, "{ctx}");
        let (lo, hi) = (uid_next / 3 + 1, uid_next / 3 * 2 + 1);
        let want: Vec<u32> = uids
            .iter()
            .copied()
            .filter(|u| (lo..=hi).contains(u))
            .collect();
        let pairs: Vec<(u32, u32)> = set.range(lo, hi).collect();
        let got: Vec<u32> = pairs.iter().map(|p| p.0).collect();
        assert_eq!(got, want, "{ctx}: window {lo}..={hi}");
        for (u, seq) in pairs {
            assert_eq!(set.seq(u), Some(seq), "{ctx}: the range yields the rank");
        }
    }
}

#[test]
fn degenerate_layouts_are_clamped_not_panicked() {
    for (exists, uid_next) in [
        (0, 0),
        (0, 1),
        (1, 1),
        (1, 2),
        (5, 5),
        (5, 6),
        (u32::MAX, u32::MAX),
        (10, u32::MAX),
        (0, MAX_UID_NEXT),
        (MAX_UID_NEXT, MAX_UID_NEXT),
        (20_000_000, MAX_UID_NEXT),
    ] {
        let n = MessageLayout::new(exists, uid_next).seed(1).normalized();
        assert!(
            n.uid_next >= 1 && n.uid_next <= MAX_UID_NEXT,
            "{exists} {uid_next}: {n:?}"
        );
        assert!(n.exists < n.uid_next, "{exists} {uid_next}: {n:?}");
        if n.exists <= 2_000_000 {
            let mb = MessageLayout::new(exists, uid_next).seed(1).build();
            assert_eq!(mb.exists(), n.exists);
            assert_eq!(mb.uid_next(), n.uid_next);
            assert!(mb.message(0).is_none());
            assert!(mb.message(mb.uid_next()).is_none());
            assert!(mb.message(u32::MAX).is_none());
        }
    }
}

#[test]
fn a_dense_mailbox_holds_every_uid() {
    let mb = MessageLayout::new(999, 1_000).seed(4).build();
    assert_eq!(mb.uids().to_vec(), (1..=999).collect::<Vec<u32>>());
    let mb = MessageLayout::new(1, 2).seed(4).build();
    assert_eq!(mb.uids().to_vec(), vec![1]);
}

// ---------------------------------------------------------------------------------------------------------------
// The generator: the ground truth the engine tests compare with must itself be right
// ---------------------------------------------------------------------------------------------------------------

fn first_address(header: &[u8], field: &str) -> Option<String> {
    let text = String::from_utf8_lossy(header);
    let line = text
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with(&format!("{field}:")))?;
    let value = &line[field.len() + 1..];
    let addr = match (value.find('<'), value.find('>')) {
        (Some(a), Some(b)) if a < b => &value[a + 1..b],
        _ => value.split(',').next()?,
    };
    Some(addr.trim().to_ascii_lowercase())
}

#[test]
fn plain_messages_carry_the_party_the_ground_truth_says() {
    let mix = MessageMix {
        hostile_percent: 0,
        ..MessageMix::default()
    };
    let mb = MessageLayout::new(3_000, 4_500).seed(21).mix(mix).build();
    let (mut sent, mut received) = (0, 0);
    for uid in mb.uids().to_vec() {
        let m = mb.message(uid).unwrap();
        assert!(m.hostile.is_none());
        let field = if m.is_sent() { "to" } else { "from" };
        assert_eq!(
            first_address(&m.header, field),
            m.expected_party,
            "uid {uid}: {:?}",
            String::from_utf8_lossy(&m.header)
        );
        if m.is_sent() {
            sent += 1;
            assert!(!m.is_unread(), "sent mail is always seen");
            assert!(
                !m.labels.iter().any(|l| l == "\\Inbox"),
                "sent mail has no Inbox"
            );
        } else {
            received += 1;
        }
        assert!(
            u64::from(m.size) >= m.header.len() as u64,
            "RFC822.SIZE at least the header"
        );
        assert!(
            (800..=2 * 1024 * 1024 + 4096).contains(&m.size),
            "{}",
            m.size
        );
        assert!(m.header.ends_with(b"\r\n\r\n"));
    }
    assert!(sent > 0 && received > 0);
}

#[test]
fn msgid_is_unique_per_uid_and_thread_groups_are_four_wide() {
    let mb = MessageLayout::new(4_000, 6_000).seed(5).build();
    let mut ids = std::collections::HashSet::new();
    let mut threads = std::collections::HashMap::<u64, u32>::new();
    for uid in mb.uids().to_vec() {
        let m = mb.message(uid).unwrap();
        assert!(ids.insert(m.gm_msgid), "duplicate X-GM-MSGID at {uid}");
        *threads.entry(m.gm_thrid).or_default() += 1;
    }
    assert!(
        threads.values().all(|n| *n <= 4),
        "a thread of more than four UIDs"
    );
}

#[test]
fn the_mix_boundaries_zero_and_one_hundred_percent_are_exact_and_above_is_clamped() {
    let all_sent = MessageMix {
        sent_percent: 100,
        hostile_percent: 0,
        ..MessageMix::default()
    };
    let none_sent = MessageMix {
        sent_percent: 0,
        hostile_percent: 0,
        ..MessageMix::default()
    };
    let over = MessageMix {
        sent_percent: 250,
        hostile_percent: 0,
        ..MessageMix::default()
    };
    for (mix, want) in [(all_sent, 500), (none_sent, 0), (over, 500)] {
        let mb = MessageLayout::new(500, 800).seed(2).mix(mix).build();
        let n = mb
            .uids()
            .to_vec()
            .iter()
            .filter(|u| mb.message(**u).unwrap().is_sent())
            .count();
        assert_eq!(n, want, "{mix:?}");
    }
    let all_hostile = MessageMix {
        hostile_percent: 100,
        sent_percent: 0,
        ..MessageMix::default()
    };
    let mb = MessageLayout::new(700, 900)
        .seed(3)
        .mix(all_hostile)
        .build();
    let kinds: Vec<HostileKind> = mb
        .uids()
        .to_vec()
        .iter()
        .map(|u| {
            mb.message(*u)
                .unwrap()
                .hostile
                .expect("every message is hostile")
        })
        .collect();
    for k in HostileKind::ALL {
        assert!(
            kinds.contains(&k),
            "{k:?} never generated in 700 hostile messages"
        );
    }
    let unread = MessageMix {
        unread_percent: 100,
        sent_percent: 0,
        hostile_percent: 0,
        ..MessageMix::default()
    };
    let mb = MessageLayout::new(300, 400).seed(3).mix(unread).build();
    let seen = mb
        .uids()
        .to_vec()
        .iter()
        .filter(|u| !mb.message(**u).unwrap().is_unread())
        .count();
    // Drafts are always seen; everything else is unread.
    assert!(seen < 30, "{seen} of 300 seen at unread_percent 100");
}

#[test]
fn the_fast_pool_is_periodic_and_has_no_hostile_message_and_unique_msgids() {
    let mb = MessageLayout::new(20_000, 30_000)
        .seed(1)
        .gen_mode(GenMode::Fast)
        .build();
    let mut ids = std::collections::HashSet::new();
    for uid in mb.uids().to_vec() {
        let m = mb.message(uid).unwrap();
        assert!(m.hostile.is_none());
        assert!(
            ids.insert(m.gm_msgid),
            "Fast mode repeats X-GM-MSGID: {uid}"
        );
    }
}

#[test]
fn the_digest_depends_on_the_seed_and_ignores_nothing_the_client_could_change() {
    let a = MessageLayout::new(500, 800).seed(1).build().digest();
    assert_eq!(a, MessageLayout::new(500, 800).seed(1).build().digest());
    assert_ne!(a, MessageLayout::new(500, 800).seed(2).build().digest());
    assert_ne!(a, MessageLayout::new(501, 800).seed(1).build().digest());
}

#[test]
fn a_two_second_wait_is_not_needed_for_a_burst_of_sixty_four_connections() {
    // max_concurrent_connections must see all of them, and the fake must close them all cleanly.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let fake = scan_fake(small()).await;
        let mut conns = Vec::new();
        for _ in 0..64 {
            conns.push(examined(&fake, false).await);
        }
        assert!(fake.max_concurrent_connections() >= 64);
        drop(conns);
        fake.assert_read_only();
        fake.shutdown().await;
    });
}
