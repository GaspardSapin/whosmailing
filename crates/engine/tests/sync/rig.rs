//! What every sync suite needs on top of the scan rig: a database that holds a complete scan, helpers to
//! pick messages and to compare the database with the fake's ground truth.

#![allow(dead_code)]

pub use crate::common::*;

use whosmailing_engine::{EngineError, ScanReport};
use whosmailing_store::{MailboxState, Store};

/// A signed-in rig whose first scan is complete (a fake of `exists` messages among `uid_next - 1` UIDs).
pub async fn base(exists: u32, uid_next: u32, seed: u64) -> (Env, ScanReport) {
    let env = scan_env(exists, uid_next, seed).await;
    let report = scan(&env, opts()).await.expect("the first scan");
    assert!(report.summary.complete, "the base must be a complete scan");
    (env, report)
}

/// A run after the first scan: with a complete database, `Auto` syncs (spec 05 D1).
pub async fn sync(env: &Env) -> Result<ScanReport, EngineError> {
    scan(env, opts()).await
}

/// The stored state of the one mailbox of the database.
pub fn state(env: &Env) -> MailboxState {
    let boxes = Store::open_read_only(&env.db)
        .expect("open")
        .list_mailboxes()
        .expect("mailboxes");
    assert_eq!(boxes.len(), 1, "one mailbox");
    boxes[0].state.clone()
}

/// The first `n` messages of the fake that are unread (or read), ascending.
pub fn pick(env: &Env, unread: bool, n: usize) -> Vec<u32> {
    env.fake
        .existing_uids(FAKE_ALL_MAIL)
        .into_iter()
        .filter(|&uid| {
            env.fake
                .message(FAKE_ALL_MAIL, uid)
                .is_some_and(|m| m.is_unread() == unread && !m.is_sent())
        })
        .take(n)
        .collect()
}

/// The database, reloaded, equals the fake row by row (flags, labels, size, party) and holds no stranger.
pub fn assert_db_equals_fake(env: &Env) {
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);
    let model = reload(env);
    assert_rows_match(env, &model, &uids);
}

/// Changes something the fingerprint of the model cache covers, so that the next run reloads the model from
/// the database instead of reusing the one the last run left (another process writing between two runs).
pub fn invalidate_model_cache(env: &Env) {
    let mut store = Store::open(&env.db).expect("open");
    let mut state = store.mailbox_state(0).expect("state");
    state.last_sync_at = Some(state.last_sync_at.map_or(1, |t| t + 1));
    store.set_mailbox_state(0, &state).expect("write");
}

/// Removes messages from the database by hand (another tool, a lost chunk), and invalidates the model cache.
pub fn lose_rows(env: &Env, uids: &[u32]) {
    let mut store = Store::open(&env.db).expect("open");
    let keys: Vec<(u16, u32)> = uids.iter().map(|&u| (0, u)).collect();
    assert_eq!(
        store.delete_messages(&keys).expect("delete") as usize,
        uids.len()
    );
    drop(store);
    invalidate_model_cache(env);
}

/// The counters the fake reports now.
pub fn counters(env: &Env) -> whosmailing_fake_imap::MailboxCounters {
    env.fake.mailbox_counters(FAKE_ALL_MAIL).expect("counters")
}
