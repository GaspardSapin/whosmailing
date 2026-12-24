//! The daily download budget (spec 04 section 6.5, invariant I15): the scan stops at 90 % of the limit, the
//! counter equals the bytes downloaded, and the next UTC day starts a fresh counter.

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use crate::common::*;
use whosmailing_engine::{AccountRef, ScanPhase, ScanStopReason};
use whosmailing_fake_imap::Fault;
use whosmailing_store::Store;

/// The injected clock: Unix seconds, set by each test (the tests of this file run one after the other).
static CLOCK: AtomicI64 = AtomicI64::new(0);
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn clock() -> i64 {
    CLOCK.load(Ordering::SeqCst)
}

/// Day 20,000 (2024-10-04) at 12:00 UTC.
const DAY: u32 = 20_000;

fn at(day: u32) {
    CLOCK.store(i64::from(day) * 86_400 + 43_200, Ordering::SeqCst);
}

#[tokio::test]
async fn a_small_limit_stops_at_ninety_percent_and_the_counter_equals_the_bytes() {
    let _serial = SERIAL.lock().await;
    at(DAY);
    let env = scan_env(2_000, 3_000, 5).await;
    let mut o = opts();
    o.unix_clock = clock;
    o.daily_limit_bytes = 1_000_000;
    o.connections = 2;
    let report = scan(&env, o).await.expect("a budget stop is not an error");
    let st = &report.status;
    assert_eq!(st.phase, ScanPhase::Stopped);
    assert_eq!(st.stop_reason, Some(ScanStopReason::DailyBudget));
    assert!(
        st.messages_done > 0 && st.messages_done < 2_000,
        "{}",
        st.messages_done
    );
    assert!(
        st.bytes_downloaded <= 1_000_000,
        "never past the limit: {}",
        st.bytes_downloaded
    );
    assert!(st.bytes_downloaded >= 500_000, "{}", st.bytes_downloaded);
    assert_eq!(st.bytes_today, st.bytes_downloaded);
    assert_eq!(st.daily_limit_bytes, 1_000_000);
    let store = Store::open_read_only(&env.db).unwrap();
    assert_eq!(store.imap_bytes(1, DAY).unwrap(), st.bytes_downloaded);
    assert_eq!(u64::from(reload(&env).len()), st.messages_done);
    env.finish().await;
}

#[tokio::test]
async fn the_next_utc_day_resumes_with_a_fresh_counter_and_completes() {
    let _serial = SERIAL.lock().await;
    at(DAY);
    let env = scan_env(2_000, 3_000, 5).await;
    let mut o = opts();
    o.unix_clock = clock;
    o.daily_limit_bytes = 1_000_000;
    o.connections = 2;
    let first = scan(&env, o.clone()).await.unwrap();
    assert_eq!(first.status.stop_reason, Some(ScanStopReason::DailyBudget));
    // The same day again: nothing more may be downloaded.
    let same_day = scan(&env, o.clone()).await.unwrap();
    assert_eq!(
        same_day.status.stop_reason,
        Some(ScanStopReason::DailyBudget)
    );
    assert_eq!(same_day.status.messages_done, first.status.messages_done);

    at(DAY + 1);
    let second = scan(&env, o).await.unwrap();
    assert_eq!(second.status.phase, ScanPhase::Done, "{:?}", second.status);
    assert!(second.status.resumed);
    assert_eq!(second.status.messages_done, 2_000);
    assert_eq!(second.status.bytes_today, second.status.bytes_downloaded);
    let store = Store::open_read_only(&env.db).unwrap();
    assert!(store.imap_bytes(1, DAY).unwrap() >= first.status.bytes_downloaded);
    assert_eq!(
        store.imap_bytes(1, DAY + 1).unwrap(),
        second.status.bytes_downloaded
    );
    assert_rows_match(&env, &reload(&env), &env.fake.existing_uids(FAKE_ALL_MAIL));
    env.finish().await;
}

#[tokio::test]
async fn a_cancel_in_the_middle_of_chunks_still_counts_the_bytes_it_downloaded() {
    let _serial = SERIAL.lock().await;
    at(DAY);
    let env = scan_env(3_000, 4_500, 6).await;
    env.fake.set_faults(vec![Fault::FetchDelay(10)]);
    let mut o = opts();
    o.unix_clock = clock;
    o.connections = 3;
    let handle = env.engine.start_scan(AccountRef::Id(1), o).await.unwrap();
    while handle.status().messages_done < 600 {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    handle.cancel();
    let report = handle.wait().await.unwrap();
    assert_eq!(report.status.stop_reason, Some(ScanStopReason::Cancelled));
    let store = Store::open_read_only(&env.db).unwrap();
    assert_eq!(
        store.imap_bytes(1, DAY).unwrap(),
        report.status.bytes_downloaded
    );
    env.fake.set_faults(Vec::new());
    env.finish().await;
}
