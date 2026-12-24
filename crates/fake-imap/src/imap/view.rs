//! A session's own view of the scan mailbox it opened, in trash move mode (spec 07 D8, amendment of 2026-12-22).
//!
//! A real server may keep showing a session the mailbox as it was when the session opened it, until the session
//! sends a `NOOP` (or opens the mailbox again): Gmail answered `UID FETCH` for messages another connection had
//! just moved. The fake used to share one state between all connections instantly, so no test could see that. With
//! `TrashMoveMode::On` every `EXAMINE` and `SELECT` of a scan mailbox now takes a snapshot (the `Arc<Overlay>` the
//! mailbox swaps on every change: existence **and** flags), the ids fetch reads that snapshot, and:
//!
//! * `NOOP` takes a new snapshot and answers one `* n EXPUNGE` line per message the session saw that is gone
//!   (ascending, the sequence number shifting as each one is removed, as a real server sends them);
//! * `Fault::ViewNewConnectionOnly` makes `NOOP` leave the snapshot alone: only a new connection sees the change;
//! * a `UID MOVE` refreshes the session that sent it (its own `EXPUNGE` lines tell it);
//! * the faults that fire "before the answer" (`ExternalDelete`, `ExternalStar`, `ExternalDraft`) refresh the
//!   session they fire on, so their documented meaning (visible to that very answer) is unchanged;
//!   `ExternalStarAfterVerify` does not: the session that was just answered keeps its old view.
//!
//! With `TrashMoveMode::Off` nothing here applies: every read sees the live state, as before step 7.

use std::io;
use std::sync::Arc;

use tokio::io::{AsyncRead, AsyncWrite};

use super::{Connection, Flow};
use crate::layout::ScanMailbox;
use crate::mutate::Overlay;
use crate::state::lock;

impl<S: AsyncRead + AsyncWrite + Unpin> Connection<S> {
    /// The scan layout of the mailbox `mailbox` of the account this session is in.
    fn scan_of(&self, account: usize, mailbox: usize) -> Option<Arc<ScanMailbox>> {
        self.shared
            .accounts
            .get(account)?
            .mailboxes
            .get(mailbox)?
            .scan
            .clone()
    }

    /// Takes the view of a mailbox the session just opened (`EXAMINE` or `SELECT`). No effect with
    /// `TrashMoveMode::Off` or on a mailbox without a scan layout.
    pub(super) fn open_view(&mut self, account: usize, mailbox: usize) {
        self.view = None;
        if !self.shared.trash_move.is_on() {
            return;
        }
        if let Some(scan) = self.scan_of(account, mailbox) {
            self.view = Some((mailbox, scan.snapshot()));
        }
    }

    /// What the session sees of `scan` (the mailbox `mailbox`): its own view in trash move mode, the live state
    /// otherwise.
    pub(super) fn seen(&self, mailbox: usize, scan: &ScanMailbox) -> Arc<Overlay> {
        match &self.view {
            Some((open, overlay)) if *open == mailbox => Arc::clone(overlay),
            _ => scan.snapshot(),
        }
    }

    /// Takes a new view of the open mailbox and returns the `(uid, sequence number)` of what the session had
    /// seen that is now gone, in the order a server sends the `EXPUNGE` lines (ascending UID, each sequence number
    /// already lowered by the removals before it). Empty without a view.
    pub(super) fn refresh_view(&mut self, account: usize) -> Vec<(u32, u32)> {
        let Some((mailbox, old)) = self.view.clone() else {
            return Vec::new();
        };
        let Some(scan) = self.scan_of(account, mailbox) else {
            return Vec::new();
        };
        let new = scan.snapshot();
        let gone = if Arc::ptr_eq(&old, &new) {
            Vec::new()
        } else {
            old.uids.removed_in(&new.uids)
        };
        self.view = Some((mailbox, new));
        gone.into_iter()
            .enumerate()
            .map(|(removed_before, (uid, seq))| {
                let lowered = seq.saturating_sub(u32::try_from(removed_before).unwrap_or(u32::MAX));
                (uid, lowered)
            })
            .collect()
    }

    /// `NOOP`: answers the pending `EXPUNGE` lines of the session's view (see the module text).
    pub(super) async fn noop(&mut self, tag: &str) -> io::Result<Flow> {
        let stale = lock(&self.shared.behavior).view_new_connection_only();
        let mut out = String::new();
        if !stale && let Some(account) = self.account_index() {
            for (_, seq) in self.refresh_view(account) {
                out.push_str(&format!("* {seq} EXPUNGE\r\n"));
            }
        }
        out.push_str(&format!("{tag} OK NOOP completed (Success)\r\n"));
        self.reply(out.into_bytes()).await
    }
}
