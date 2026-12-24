//! Tauri-agnostic bodies of the three `scan_*` commands and of `backend_init({source: "account"})` (spec
//! `docs/specs/04-scan.md` section 10, decisions D8 and D14).
//!
//! The commands in `commands.rs` are thin `async` wrappers; everything they do is here, over the
//! [`ScanEngine`] trait, so the Rust tests drive it with an in-process fake engine (no webview, no network, no
//! keyring) and the running app drives it with the real [`Engine`].
//!
//! # What the webview gets and never gets (invariants I9, I12, I16)
//! It sends an account id and receives [`ScanStatus`] (numbers and enums). No command takes or returns a path, a
//! URL, a token, a mailbox name or a database name: the database is the shell's (`--db`, `WHOSMAILING_DB`, else
//! the default of this version, `channel.rs`), exactly like the accounts.
//!
//! # Polling
//! The UI polls [`status`] every 500 ms (D8): it reads the snapshot of the handle the shell keeps, never blocks
//! and never builds the engine. The scan itself runs inside the engine (its own tasks and writer thread); the
//! commands are futures run as tasks, never on the main thread.

use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

use whosmailing_bridge::text::sanitize_clip;
use whosmailing_bridge::{
    AccountInfo, BackendError, LiveSession, Mode, Queryable, ScanRequest, ScanRunRequest,
    ScanStatus, Session, SourceInfo,
};
use whosmailing_engine::{AccountRef, Engine, EngineError, RunMode, ScanHandle, ScanOptions};
use whosmailing_model::Model;
use whosmailing_store::Store;

use crate::accounts::{AccountsEngine, AccountsState, to_wire};
use crate::error::from_store_error;

/// Longest file name kept in `SourceInfo::Database.file` (characters).
const MAX_FILE_NAME_CHARS: usize = 256;

/// The control surface of a running scan: a cheap snapshot, a cancel and the live model.
pub trait ScanControl: Send + Sync + 'static {
    /// A snapshot of the progress. Never blocks the writer.
    fn status(&self) -> ScanStatus;
    /// Asks the scan to stop cleanly. Idempotent.
    fn cancel(&self);
    /// The live model: rows appear as chunks commit.
    fn model(&self) -> Arc<RwLock<Model>>;
}

/// The part of the engine the scan commands use. [`Engine`] implements it; the tests implement it with a fake.
/// The same engine value also implements `AccountsEngine`: one engine per process, so that a logout during a
/// scan is refused by the engine itself.
pub trait ScanEngine: Send + Sync + 'static {
    /// The handle of a running scan.
    type Scan: ScanControl;

    /// Starts the run `run` of `account` and returns once the start sequence is done (phase `scanning`).
    /// `Auto` is the scan or sync of steps 4 and 5; `Attachments` is the attachments pass of step 6. Nothing
    /// else about the run (rescan, window size, limit) comes from the webview.
    fn start_scan(
        &self,
        account: AccountRef,
        run: ScanRunRequest,
    ) -> impl Future<Output = Result<Self::Scan, EngineError>> + Send;
}

impl ScanControl for ScanHandle {
    fn status(&self) -> ScanStatus {
        ScanHandle::status(self)
    }

    fn cancel(&self) {
        ScanHandle::cancel(self);
    }

    fn model(&self) -> Arc<RwLock<Model>> {
        ScanHandle::model(self)
    }
}

impl ScanEngine for Engine {
    type Scan = ScanHandle;

    async fn start_scan(
        &self,
        account: AccountRef,
        run: ScanRunRequest,
    ) -> Result<ScanHandle, EngineError> {
        Engine::start_scan(self, account, options_of(run)).await
    }
}

/// The engine options of a request from the webview: the defaults, with the run mode the closed enum names
/// (spec 06 section 12.1). Nothing else is ever set from the webview.
pub fn options_of(run: ScanRunRequest) -> ScanOptions {
    let mode = match run {
        ScanRunRequest::Auto => RunMode::Auto,
        ScanRunRequest::Attachments => RunMode::Attachments,
    };
    ScanOptions {
        mode,
        ..ScanOptions::default()
    }
}

/// The scan side of the shell state: the handle of the latest scan of this process (kept after it ends, so a
/// terminal snapshot stays readable and its model stays queryable until the next start).
pub struct ScanSlot<S: ScanControl> {
    handle: Mutex<Option<Arc<S>>>,
}

impl<S: ScanControl> Default for ScanSlot<S> {
    fn default() -> Self {
        Self {
            handle: Mutex::new(None),
        }
    }
}

impl<S: ScanControl> ScanSlot<S> {
    /// An empty slot: no scan in this process.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Option<Arc<S>>> {
        self.handle.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn current(&self) -> Option<Arc<S>> {
        self.lock().clone()
    }

    /// Keeps `handle` as the latest run of this process: `scan_status`, `scan_cancel` and the live `init` read it. A
    /// Trash move run (spec 07 section 11.1) lives in the same slot as a scan: one run per process.
    pub(crate) fn set(&self, handle: Arc<S>) {
        *self.lock() = Some(handle);
    }

    /// The live model of the latest scan of this process, if any.
    pub fn live_model(&self) -> Option<Arc<RwLock<Model>>> {
        self.current().map(|h| h.model())
    }
}

/// The snapshot reported while no scan has ever started in this process.
pub fn idle_status() -> ScanStatus {
    ScanStatus::default()
}

/// `scan_start`: starts the scan of `request.account_id` and returns the snapshot, which is at phase `scanning`
/// once the start sequence is done. The handle is kept for [`status`], [`cancel`] and the live `init`.
///
/// # Errors
/// `scanBusy` (a scan runs), `scanRefused` (`details.reason`: `allMailHidden`,
/// `sentHidden`, `demoDatabase`, `mailboxTooLarge`), `busy` (another run holds `<db>.lock`), `accountNotFound`,
/// the authentication, network and IMAP codes, the store codes.
pub async fn start<E: AccountsEngine + ScanEngine>(
    accounts: &AccountsState<E>,
    slot: &ScanSlot<E::Scan>,
    request: ScanRequest,
) -> Result<ScanStatus, BackendError> {
    let engine = accounts.engine()?;
    let handle = engine
        .start_scan(AccountRef::Id(request.account_id), request.run)
        .await
        .map_err(|e| to_wire(&e))?;
    let handle = Arc::new(handle);
    *slot.lock() = Some(Arc::clone(&handle));
    Ok(handle.status())
}

/// `scan_status`: the snapshot of the latest scan (`idle` when none ever started). Never blocks, never builds
/// the engine, cannot fail.
pub fn status<S: ScanControl>(slot: &ScanSlot<S>) -> ScanStatus {
    slot.current().map_or_else(idle_status, |h| h.status())
}

/// `scan_cancel`: asks the running scan to stop cleanly (idempotent; nothing running is a no-op) and returns the
/// snapshot. The UI keeps polling until the phase is `stopped`.
pub fn cancel<S: ScanControl>(slot: &ScanSlot<S>) -> ScanStatus {
    match slot.current() {
        Some(h) => {
            h.cancel();
            h.status()
        }
        None => idle_status(),
    }
}

/// The database of the shell read-only: its schema version, its accounts and, when `load` is set, its model.
struct Opened {
    schema_version: u32,
    accounts: Vec<AccountInfo>,
    model: Option<Model>,
}

fn open_database(path: &Path, load: bool) -> Result<Opened, BackendError> {
    let store = Store::open_read_only(path).map_err(|e| from_store_error(&e))?;
    let rows = store.list_accounts().map_err(|e| from_store_error(&e))?;
    let mailboxes = store.list_mailboxes().map_err(|e| from_store_error(&e))?;
    let accounts = rows
        .into_iter()
        .map(|a| AccountInfo {
            id: a.id,
            email: sanitize_clip(&a.email, MAX_FILE_NAME_CHARS),
            sources: mailboxes
                .iter()
                .filter(|m| m.account_id == a.id)
                .map(|m| m.id)
                .collect(),
        })
        .collect();
    let model = if load {
        Some(store.load_model().map_err(|e| from_store_error(&e))?)
    } else {
        None
    };
    Ok(Opened {
        schema_version: store.schema_version(),
        accounts,
        model,
    })
}

/// `backend_init({source: "account"})` (D14): a session over the scan results.
///
/// With a live model (a scan of this process exists) the session is a [`LiveSession`] over it: queries see the
/// rows as chunks commit. Without one, the shell's database `db` is opened read-only and loaded like the `auto`
/// source. Either way the sidebar accounts come from `list_accounts` and `list_mailboxes` (one entry per account
/// with its address and mailbox ids), and the source is `Database { file }` with the file name only.
///
/// # Errors
/// The store codes (`notFound` for a missing database, `schemaTooNew`, `corrupt`, `timeout`...).
pub fn account_session(
    live: Option<Arc<RwLock<Model>>>,
    db: &Path,
) -> Result<Arc<dyn Queryable>, BackendError> {
    let started = std::time::Instant::now();
    let opened = open_database(db, live.is_none())?;
    let file = db
        .file_name()
        .map(|n| sanitize_clip(&n.to_string_lossy(), MAX_FILE_NAME_CHARS))
        .unwrap_or_default();
    let source = SourceInfo::Database {
        file,
        schema_version: opened.schema_version,
    };
    match (live, opened.model) {
        (Some(model), _) => Ok(Arc::new(LiveSession::new(
            model,
            source,
            opened.accounts,
            Mode::Tauri,
        ))),
        (None, Some(model)) => {
            let load_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            Ok(Arc::new(Session::from_model(
                model,
                source,
                opened.accounts,
                Mode::Tauri,
                load_ms,
            )))
        }
        // `load` is set exactly when there is no live model.
        (None, None) => Err(BackendError::internal("the database was not loaded")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use whosmailing_bridge::ScanPhase;
    use whosmailing_engine::ScanProblem;

    #[test]
    fn a_refusal_carries_its_reason_and_other_problems_do_not() {
        for (problem, reason) in [
            (ScanProblem::AllMailHidden, "allMailHidden"),
            (ScanProblem::SentHidden, "sentHidden"),
            (ScanProblem::DemoDatabase, "demoDatabase"),
            (ScanProblem::MailboxTooLarge, "mailboxTooLarge"),
        ] {
            let e = to_wire(&EngineError::Scan(problem));
            assert_eq!(e.code, "scanRefused");
            let details = e.details.expect("a reason");
            assert_eq!(
                details.get("reason"),
                Some(&whosmailing_bridge::DetailValue::Text(reason.to_owned()))
            );
        }
        let busy = to_wire(&EngineError::Scan(ScanProblem::Busy));
        assert_eq!((busy.code.as_str(), busy.details), ("scanBusy", None));
        let moved = to_wire(&EngineError::Scan(ScanProblem::UidValidityChanged));
        assert_eq!(moved.code, "imapProtocol");
        assert_eq!(to_wire(&EngineError::DatabaseBusy).code, "busy");
    }

    #[test]
    fn the_run_of_the_request_picks_only_the_mode() {
        let auto = options_of(ScanRunRequest::Auto);
        assert_eq!(auto.mode, RunMode::Auto);
        assert_eq!(format!("{auto:?}"), format!("{:?}", ScanOptions::default()));
        let pass = options_of(ScanRunRequest::Attachments);
        assert_eq!(pass.mode, RunMode::Attachments);
        let expected = ScanOptions {
            mode: RunMode::Attachments,
            ..ScanOptions::default()
        };
        assert_eq!(format!("{pass:?}"), format!("{expected:?}"));
    }

    #[test]
    fn the_idle_status_is_the_default() {
        let s = idle_status();
        assert_eq!(s.phase, ScanPhase::Idle);
        assert_eq!(s.account_id, None);
    }
}
