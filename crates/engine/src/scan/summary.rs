//! What the database says about the scan of an account (spec `docs/specs/04-scan.md` sections 6.7 and 8.1):
//! local, no network, no lock.

use whosmailing_bridge::ScanSummary;
use whosmailing_store::{ChunkSummary, MailboxState, Store, StoreError};

/// `mailboxes.name` of the scanned mailbox, whatever the account's language (spec 04 D13).
pub(crate) const ALL_MAIL_NAME: &str = "[Gmail]/All Mail";
/// `mailboxes.special_use` of the scanned mailbox.
pub(crate) const ALL_MAIL_ROLE: &str = "all";

/// The summary from the two things the store knows.
///
/// `messages` is `exists_count` (the live rows the database held at the end of the last run that ended well)
/// when the scan is `complete`, else the rows the done chunks persisted (`rows_done`, the progress of an
/// incomplete scan). `scan_chunks.fetched` is never a live count after a sync: deleted rows stay in it (spec 05
/// D8, section 20 item 2). A complete scan whose `exists_count` is missing (a forged or very old row) falls
/// back to `rows_done`.
///
/// `attachments_done_at` is `Store::attachments_done_at` of the mailbox (spec 06 D14): a hint, copied as it is.
pub(crate) fn summary_from(
    chunks: &ChunkSummary,
    state: &MailboxState,
    attachments_done_at: Option<i64>,
) -> ScanSummary {
    let complete = state.last_full_scan_at.is_some() && chunks.pending == 0 && chunks.failed == 0;
    let messages = match (complete, state.exists_count) {
        (true, Some(live)) => u64::from(live),
        _ => chunks.rows_done,
    };
    ScanSummary {
        messages,
        complete,
        last_scan_at: state.last_full_scan_at,
        last_sync_at: state.last_sync_at,
        attachments_done_at,
        chunks_pending: chunks.pending,
        chunks_failed: chunks.failed,
        trash: None,
    }
}

/// The summary of the scan of account `account_id`; `None` when it was never scanned (no scanned mailbox, or
/// one with no chunk and no completed scan).
///
/// Errors: `Store(..)` (`Corrupt`, `Timeout`, ...).
pub(crate) fn summary_of(
    store: &Store,
    account_id: u32,
) -> Result<Option<ScanSummary>, StoreError> {
    for mailbox in store.list_mailboxes()? {
        if mailbox.account_id != account_id || mailbox.name != ALL_MAIL_NAME {
            continue;
        }
        let chunks = store.chunk_summary(mailbox.id)?;
        let planned = chunks.pending + chunks.done + chunks.failed;
        if planned == 0 && mailbox.state.last_full_scan_at.is_none() {
            return Ok(None);
        }
        let done_at = store.attachments_done_at(mailbox.id)?;
        return Ok(Some(summary_from(&chunks, &mailbox.state, done_at)));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_needs_a_scan_time_and_no_pending_or_failed_chunk() {
        let chunks = ChunkSummary {
            done: 3,
            rows_done: 100,
            ..ChunkSummary::default()
        };
        let mut state = MailboxState::default();
        assert!(!summary_from(&chunks, &state, None).complete);
        state.last_full_scan_at = Some(5);
        let s = summary_from(&chunks, &state, None);
        assert!(s.complete);
        assert_eq!((s.messages, s.last_scan_at), (100, Some(5)));
        assert_eq!(s.last_sync_at, None);
        let pending = ChunkSummary {
            pending: 1,
            ..chunks
        };
        assert!(!summary_from(&pending, &state, None).complete);
        let failed = ChunkSummary {
            failed: 1,
            ..chunks
        };
        assert!(!summary_from(&failed, &state, None).complete);
    }

    #[test]
    fn messages_come_from_exists_count_when_complete_and_from_the_chunks_otherwise() {
        // After a sync that deleted 40 rows: the chunks still say 100 fetched, the database holds 60.
        let chunks = ChunkSummary {
            done: 3,
            rows_done: 100,
            ..ChunkSummary::default()
        };
        let state = MailboxState {
            last_full_scan_at: Some(5),
            last_sync_at: Some(9),
            exists_count: Some(60),
            ..MailboxState::default()
        };
        let s = summary_from(&chunks, &state, None);
        assert_eq!(
            (s.messages, s.complete, s.last_sync_at),
            (60, true, Some(9))
        );
        // A complete scan without exists_count falls back to the chunks.
        let no_count = MailboxState {
            exists_count: None,
            ..state.clone()
        };
        assert_eq!(summary_from(&chunks, &no_count, None).messages, 100);
        // An incomplete one shows its progress, whatever exists_count says.
        let pending = ChunkSummary {
            pending: 1,
            ..chunks
        };
        let s = summary_from(&pending, &state, None);
        assert_eq!((s.messages, s.complete), (100, false));
        // Never scanned to completion: the chunks, not a stale count.
        let never = MailboxState {
            last_full_scan_at: None,
            ..state
        };
        assert_eq!(summary_from(&chunks, &never, None).messages, 100);
    }

    #[test]
    fn the_attachments_completion_time_is_copied_from_the_hint() {
        let chunks = ChunkSummary::default();
        let state = MailboxState::default();
        assert_eq!(
            summary_from(&chunks, &state, Some(77)).attachments_done_at,
            Some(77)
        );
        assert_eq!(
            summary_from(&chunks, &state, None).attachments_done_at,
            None
        );
        let mut store = Store::open_in_memory().unwrap();
        let id = store.ensure_account("a@gmail.com").unwrap();
        let mb = store.ensure_mailbox(id, ALL_MAIL_NAME, 7).unwrap();
        store.plan_chunks(mb, 7, &[(1, 10)]).unwrap();
        store.set_attachments_done_at(mb, 1_234).unwrap();
        let s = summary_of(&store, id).unwrap().expect("planned");
        assert_eq!(s.attachments_done_at, Some(1_234));
    }

    #[test]
    fn a_database_without_the_scanned_mailbox_has_no_summary() {
        let mut store = Store::open_in_memory().unwrap();
        let id = store.ensure_account("a@gmail.com").unwrap();
        assert_eq!(summary_of(&store, id).unwrap(), None);
        let mb = store.ensure_mailbox(id, ALL_MAIL_NAME, 7).unwrap();
        assert_eq!(summary_of(&store, id).unwrap(), None, "no chunk yet");
        store.plan_chunks(mb, 7, &[(1, 10)]).unwrap();
        let s = summary_of(&store, id).unwrap().expect("planned");
        assert_eq!((s.chunks_pending, s.messages, s.complete), (1, 0, false));
        let other = store.ensure_account("b@gmail.com").unwrap();
        assert_eq!(summary_of(&store, other).unwrap(), None);
    }
}
