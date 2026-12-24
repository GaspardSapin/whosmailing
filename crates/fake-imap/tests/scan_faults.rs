//! Conformance of the fake's faults for the scan (spec 04 section 12, milestone M2): each one does what its
//! documentation says, and clearing the faults restores the normal answers.

mod common;

use std::time::{Duration, Instant};

use common::{ALL_MAIL, ME, Raw, STEP, examined, last, read_fetch, scan_fake, uid_fetch};
use whosmailing_fake_imap::{FakeGmail, Fault, FetchStatus, MessageLayout, MessageMix, PoisonKind};

fn layout() -> MessageLayout {
    MessageLayout::new(400, 600).seed(9).mix(MessageMix {
        hostile_percent: 0,
        ..MessageMix::default()
    })
}

/// Everything the server sends until it closes the connection (or `STEP` passes without a byte).
async fn until_closed(raw: &mut Raw) -> Vec<u8> {
    let mut all = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = raw.read_some(&mut buf).await;
        if n == 0 {
            return all;
        }
        all.extend_from_slice(&buf[..n]);
    }
}

fn count(haystack: &[u8], needle: &str) -> usize {
    String::from_utf8_lossy(haystack).matches(needle).count()
}

async fn first_uids(fake: &FakeGmail, n: usize) -> Vec<u32> {
    fake.existing_uids(ALL_MAIL).into_iter().take(n).collect()
}

#[tokio::test]
async fn throttled_refuses_a_window_of_fetch_commands_then_recovers() {
    let fake = scan_fake(layout()).await;
    fake.set_faults(vec![Fault::Throttled {
        after_fetches: 1,
        count: 2,
    }]);
    let mut raw = examined(&fake, false).await;
    let mut outcomes = Vec::new();
    for i in 0..5 {
        let (responses, tagged) = uid_fetch(&mut raw, &format!("T{i}"), "1:100").await;
        outcomes.push((!responses.is_empty(), tagged));
    }
    let text = |i: usize| outcomes[i].1.clone();
    assert!(outcomes[0].0 && text(0) == "T0 OK Success");
    assert_eq!(
        text(1),
        "T1 NO [THROTTLED] Account exceeded command or bandwidth limits. (Failure)"
    );
    assert!(!outcomes[1].0 && !outcomes[2].0);
    assert!(text(2).starts_with("T2 NO [THROTTLED]"));
    assert!(outcomes[3].0 && outcomes[4].0);
    let statuses: Vec<FetchStatus> = fake.fetch_log().iter().map(|r| r.status).collect();
    assert_eq!(
        statuses,
        [
            FetchStatus::Completed,
            FetchStatus::Throttled,
            FetchStatus::Throttled,
            FetchStatus::Completed,
            FetchStatus::Completed
        ]
    );
    // The connection survives a throttle (Gmail keeps it open).
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn throttling_counts_commands_over_all_connections() {
    let fake = scan_fake(layout()).await;
    fake.set_faults(vec![Fault::Throttled {
        after_fetches: 0,
        count: 2,
    }]);
    let mut a = examined(&fake, false).await;
    let mut b = examined(&fake, false).await;
    assert!(
        uid_fetch(&mut a, "A1", "1:10")
            .await
            .1
            .contains("[THROTTLED]")
    );
    assert!(
        uid_fetch(&mut b, "B1", "1:10")
            .await
            .1
            .contains("[THROTTLED]")
    );
    assert_eq!(uid_fetch(&mut a, "A2", "1:10").await.1, "A2 OK Success");
    fake.shutdown().await;
}

#[tokio::test]
async fn bye_too_many_refuses_connections_above_the_limit_and_does_not_count_them() {
    let fake = scan_fake(layout()).await;
    fake.set_faults(vec![Fault::ByeTooMany { over: 2 }]);
    let (a, greeting_a) = Raw::connect(&fake).await;
    let (b, greeting_b) = Raw::connect(&fake).await;
    assert!(greeting_a.starts_with("* OK") && greeting_b.starts_with("* OK"));
    let (mut c, greeting_c) = Raw::connect(&fake).await;
    assert_eq!(greeting_c, "* BYE Too many simultaneous connections.");
    assert!(c.closes_within(STEP).await);
    assert_eq!(fake.max_concurrent_connections(), 2);
    // A slot frees up: the next connection is welcome again.
    drop(a);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (_d, greeting_d) = Raw::connect(&fake).await;
    assert!(greeting_d.starts_with("* OK"), "{greeting_d}");
    assert_eq!(fake.max_concurrent_connections(), 2);
    drop(b);
    fake.set_faults(Vec::new());
    let (_e, greeting_e) = Raw::connect(&fake).await;
    assert!(greeting_e.starts_with("* OK"));
    fake.shutdown().await;
}

#[tokio::test]
async fn drop_mid_fetch_closes_inside_a_literal_after_n_complete_messages() {
    let fake = scan_fake(layout()).await;
    fake.set_faults(vec![Fault::DropMidFetch {
        after_messages: 3,
        times: 1,
    }]);
    let mut raw = examined(&fake, false).await;
    raw.send(&format!("D1 UID FETCH 1:300 {}", common::SCAN_ITEMS))
        .await;
    let bytes = until_closed(&mut raw).await;
    assert_eq!(count(&bytes, "\r\n\r\n)\r\n"), 3, "three complete messages");
    assert_eq!(
        count(&bytes, " FETCH (UID "),
        4,
        "and the head of the fourth"
    );
    assert!(!String::from_utf8_lossy(&bytes).contains("D1 OK"));
    let log = fake.fetch_log();
    assert_eq!(
        (log[0].messages_sent, log[0].status),
        (3, FetchStatus::Interrupted)
    );
    assert!(log[0].bytes > 0);
    // `times` is spent: the next command is served in full, on a new connection.
    let mut again = examined(&fake, false).await;
    let (responses, tagged) = uid_fetch(&mut again, "D2", "1:300").await;
    assert!(responses.len() > 3);
    assert_eq!(tagged, "D2 OK Success");
    fake.shutdown().await;
}

#[tokio::test]
async fn drop_mid_fetch_spares_commands_shorter_than_the_cut() {
    let fake = scan_fake(layout()).await;
    fake.set_faults(vec![Fault::DropMidFetch {
        after_messages: 50,
        times: 5,
    }]);
    let mut raw = examined(&fake, false).await;
    let uids = first_uids(&fake, 10).await;
    let (responses, tagged) = uid_fetch(&mut raw, "D1", &format!("{}:{}", uids[0], uids[9])).await;
    assert_eq!(responses.len(), 10);
    assert_eq!(tagged, "D1 OK Success");
    fake.shutdown().await;
}

#[tokio::test]
async fn uid_validity_change_applies_from_the_given_examine_on() {
    let fake = scan_fake(layout()).await;
    let validity = |reply: &[String]| {
        reply
            .iter()
            .find_map(|l| {
                l.split_once("[UIDVALIDITY ")
                    .map(|(_, r)| r.split(']').next().unwrap().parse::<u32>().unwrap())
            })
            .expect("UIDVALIDITY")
    };
    let mut raw = Raw::logged_in(&fake, ME).await;
    let real = validity(&raw.cmd("X0", &format!("EXAMINE \"{ALL_MAIL}\"")).await);
    fake.set_faults(vec![Fault::UidValidityChange {
        after_examines: 1,
        new_value: 777,
    }]);
    assert_eq!(
        validity(&raw.cmd("X1", &format!("EXAMINE \"{ALL_MAIL}\"")).await),
        real
    );
    assert_eq!(
        validity(&raw.cmd("X2", &format!("EXAMINE \"{ALL_MAIL}\"")).await),
        777
    );
    let mut other = Raw::logged_in(&fake, ME).await;
    assert_eq!(
        validity(&other.cmd("X3", &format!("EXAMINE \"{ALL_MAIL}\"")).await),
        777
    );
    // Other mailboxes keep their value.
    let inbox = other.cmd("X4", "EXAMINE INBOX").await;
    assert_ne!(validity(&inbox), 777);
    fake.set_faults(Vec::new());
    assert_eq!(
        validity(&other.cmd("X5", &format!("EXAMINE \"{ALL_MAIL}\"")).await),
        real
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn exists_lie_changes_the_report_and_never_the_messages() {
    let fake = scan_fake(layout()).await;
    fake.set_faults(vec![Fault::ExistsLie { reported: 123_456 }]);
    let mut raw = Raw::logged_in(&fake, ME).await;
    let reply = raw.cmd("E1", &format!("EXAMINE \"{ALL_MAIL}\"")).await;
    assert!(reply.contains(&"* 123456 EXISTS".to_owned()), "{reply:?}");
    assert!(reply.iter().any(|l| l.contains("[UIDNEXT 600]")));
    let (responses, _) = uid_fetch(&mut raw, "F1", "1:*").await;
    assert_eq!(responses.len(), 400, "the real messages");
    let inbox = raw.cmd("E2", "EXAMINE INBOX").await;
    assert!(!inbox.contains(&"* 123456 EXISTS".to_owned()));
    fake.shutdown().await;
}

async fn poisoned(kind: PoisonKind) -> (FakeGmail, Raw, Vec<u32>) {
    let fake = scan_fake(layout()).await;
    let uids = first_uids(&fake, 10).await;
    fake.set_faults(vec![Fault::PoisonUid { uid: uids[4], kind }]);
    let raw = examined(&fake, false).await;
    (fake, raw, uids)
}

fn range(uids: &[u32]) -> String {
    format!("{}:{}", uids[0], uids[9])
}

#[tokio::test]
async fn poison_garbage_replaces_one_response_with_a_line_that_is_not_imap() {
    let (fake, mut raw, uids) = poisoned(PoisonKind::Garbage).await;
    raw.send(&format!(
        "P1 UID FETCH {} {}",
        range(&uids),
        common::SCAN_ITEMS
    ))
    .await;
    let lines = raw.until("P1").await;
    let garbage: Vec<&String> = lines.iter().filter(|l| l.contains('\u{1}')).collect();
    assert_eq!(garbage.len(), 1, "{lines:?}");
    assert!(garbage[0].contains(&format!("(UID {} ", uids[4])) && garbage[0].contains("(((("));
    assert!(last(&lines).starts_with("P1 OK"));
    fake.shutdown().await;
}

#[tokio::test]
async fn poison_duplicate_uid_sends_the_message_twice() {
    let (fake, mut raw, uids) = poisoned(PoisonKind::DuplicateUid).await;
    let (responses, _) = uid_fetch(&mut raw, "P1", &range(&uids)).await;
    let seen: Vec<u32> = responses.iter().map(|r| r.uid).collect();
    assert_eq!(seen.len(), 11);
    assert_eq!(seen.iter().filter(|u| **u == uids[4]).count(), 2);
    assert!(seen.windows(2).all(|w| w[0] <= w[1]));
    fake.shutdown().await;
}

#[tokio::test]
async fn poison_out_of_range_uid_sends_a_stray_response_above_the_range() {
    let (fake, mut raw, uids) = poisoned(PoisonKind::OutOfRangeUid).await;
    let (responses, _) = uid_fetch(&mut raw, "P1", &range(&uids)).await;
    let stray: Vec<u32> = responses
        .iter()
        .map(|r| r.uid)
        .filter(|u| *u > uids[9])
        .collect();
    assert_eq!(stray, vec![uids[9] + 1]);
    assert_eq!(responses.len(), 11);
    fake.shutdown().await;
}

#[tokio::test]
async fn poison_bad_number_makes_rfc822_size_not_a_number() {
    let (fake, mut raw, uids) = poisoned(PoisonKind::BadNumber).await;
    let (responses, _) = uid_fetch(&mut raw, "P1", &range(&uids)).await;
    let bad: Vec<&common::Fetched> = responses
        .iter()
        .filter(|r| r.word("RFC822.SIZE") == Some("4x2"))
        .collect();
    assert_eq!(bad.len(), 1);
    assert_eq!(bad[0].uid, uids[4]);
    fake.shutdown().await;
}

#[tokio::test]
async fn poison_unknown_item_adds_a_deeply_nested_item_and_keeps_the_rest() {
    let (fake, mut raw, uids) = poisoned(PoisonKind::UnknownItem).await;
    let (responses, _) = uid_fetch(&mut raw, "P1", &range(&uids)).await;
    let odd: Vec<&common::Fetched> = responses
        .iter()
        .filter(|r| {
            r.head
                .contains("X-FAKE-UNKNOWN (((((((a b) c) d) e) f) g) h)")
        })
        .collect();
    assert_eq!(odd.len(), 1);
    assert_eq!(odd[0].uid, uids[4]);
    assert_eq!(responses.len(), 10);
    fake.shutdown().await;
}

#[tokio::test]
async fn poison_oversize_literal_announces_two_gibibytes_and_closes() {
    let (fake, mut raw, uids) = poisoned(PoisonKind::OversizeLiteral).await;
    raw.send(&format!(
        "P1 UID FETCH {} {}",
        range(&uids),
        common::SCAN_ITEMS
    ))
    .await;
    let bytes = until_closed(&mut raw).await;
    assert_eq!(count(&bytes, "{2147483648}"), 1);
    assert!(bytes.len() >= 64 * 1024);
    assert!(!String::from_utf8_lossy(&bytes).contains("P1 OK"));
    assert_eq!(
        count(&bytes, "\r\n\r\n)\r\n"),
        4,
        "four complete messages before it"
    );
    let log = fake.fetch_log();
    assert_eq!(
        (log[0].messages_sent, log[0].status),
        (4, FetchStatus::Interrupted)
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn a_poison_on_another_uid_or_an_absent_one_changes_nothing() {
    let fake = scan_fake(layout()).await;
    let uids = first_uids(&fake, 10).await;
    let gap = (1..600)
        .find(|u| !fake.existing_uids(ALL_MAIL).contains(u))
        .unwrap();
    fake.set_faults(vec![
        Fault::PoisonUid {
            uid: gap,
            kind: PoisonKind::Garbage,
        },
        Fault::PoisonUid {
            uid: 599_999,
            kind: PoisonKind::Garbage,
        },
    ]);
    let mut raw = examined(&fake, false).await;
    let (responses, _) = uid_fetch(&mut raw, "P1", &format!("1:{}", uids[9].max(gap))).await;
    assert!(
        responses
            .iter()
            .all(|r| r.head.is_ascii() && !r.head.contains('\u{1}'))
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn fetch_delay_waits_before_the_first_byte_and_delay_waits_too() {
    let fake = scan_fake(layout()).await;
    let mut raw = examined(&fake, false).await;
    fake.set_faults(vec![Fault::FetchDelay(300)]);
    let started = Instant::now();
    let (responses, _) = uid_fetch(&mut raw, "F1", "1:50").await;
    assert!(
        started.elapsed() >= Duration::from_millis(280),
        "{:?}",
        started.elapsed()
    );
    assert!(!responses.is_empty());
    // The other commands are not delayed by FetchDelay.
    let started = Instant::now();
    raw.cmd("N1", "NOOP").await;
    assert!(started.elapsed() < Duration::from_millis(250));
    // The generic Delay hits the FETCH answer as well.
    fake.set_faults(vec![Fault::Delay(200)]);
    let started = Instant::now();
    uid_fetch(&mut raw, "F2", "1:50").await;
    assert!(started.elapsed() >= Duration::from_millis(180));
    fake.shutdown().await;
}

#[tokio::test]
async fn a_slow_link_paces_the_response() {
    let fake = scan_fake(layout()).await;
    let mut raw = examined(&fake, false).await;
    let fast = Instant::now();
    let (responses, _) = uid_fetch(&mut raw, "F1", "1:60").await;
    let fast = fast.elapsed();
    let size: usize = responses
        .iter()
        .map(|r| r.head.len() + r.header.len() + 5)
        .sum();
    // 50 KB/s: the response takes size / 50,000 seconds.
    fake.set_faults(vec![Fault::SlowLink {
        bytes_per_sec: 50_000,
    }]);
    let started = Instant::now();
    let (again, tagged) = uid_fetch(&mut raw, "F2", "1:60").await;
    let slow = started.elapsed();
    assert_eq!(again.len(), responses.len());
    assert_eq!(tagged, "F2 OK Success");
    let expected = Duration::from_secs_f64(size as f64 / 50_000.0);
    assert!(
        slow >= expected.mul_f64(0.7),
        "{slow:?} for {size} bytes, fast was {fast:?}"
    );
    assert!(slow > fast);
    fake.shutdown().await;
}

#[tokio::test]
async fn the_generic_response_faults_wrap_a_whole_fetch_answer() {
    let fake = scan_fake(layout()).await;
    let mut raw = examined(&fake, false).await;
    fake.set_faults(vec![Fault::OversizeLine]);
    let (responses, tagged) = uid_fetch(&mut raw, "F1", "1:30").await;
    // The 1 MiB `* OK xxx` line comes first, then the complete answer.
    assert!(responses.iter().any(|r| r.head.len() > 1_000_000));
    assert!(responses.iter().filter(|r| r.uid != 0).count() > 3);
    assert_eq!(tagged, "F1 OK Success");

    fake.set_faults(vec![Fault::Truncate]);
    raw.send(&format!("F2 UID FETCH 1:30 {}", common::SCAN_ITEMS))
        .await;
    let bytes = until_closed(&mut raw).await;
    assert!(!String::from_utf8_lossy(&bytes).contains("F2 OK"));
    fake.shutdown().await;
}

#[tokio::test]
async fn clearing_the_faults_restores_normal_answers() {
    let fake = scan_fake(layout()).await;
    let uids = first_uids(&fake, 10).await;
    fake.set_faults(vec![
        Fault::Throttled {
            after_fetches: 0,
            count: 100,
        },
        Fault::PoisonUid {
            uid: uids[0],
            kind: PoisonKind::Garbage,
        },
        Fault::ExistsLie { reported: 5 },
    ]);
    let mut raw = examined(&fake, false).await;
    assert!(
        uid_fetch(&mut raw, "F1", "1:50")
            .await
            .1
            .contains("[THROTTLED]")
    );
    fake.set_faults(Vec::new());
    let (responses, tagged) = uid_fetch(&mut raw, "F2", "1:50").await;
    assert_eq!(tagged, "F2 OK Success");
    assert!(responses.iter().all(|r| !r.head.contains('\u{1}')));
    let reply = raw.cmd("E2", &format!("EXAMINE \"{ALL_MAIL}\"")).await;
    assert!(reply.contains(&"* 400 EXISTS".to_owned()));
    fake.shutdown().await;
}

#[tokio::test]
async fn read_fetch_helper_reads_a_cut_free_answer_to_the_end() {
    // Guards the helper the other suites share: a full answer is read to its tagged line.
    let fake = scan_fake(layout()).await;
    let mut raw = examined(&fake, false).await;
    raw.send(&format!("H1 UID FETCH 1:* {}", common::SCAN_ITEMS))
        .await;
    let (responses, tagged) = read_fetch(&mut raw, "H1").await;
    assert_eq!(responses.len(), 400);
    assert_eq!(tagged, "H1 OK Success");
    fake.shutdown().await;
}
