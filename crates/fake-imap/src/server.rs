//! `FakeGmail`: the running fake. Two TLS listeners on `127.0.0.1` (IMAP and the OAuth endpoints), shared
//! state, accept loops, graceful shutdown.

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinSet;
use tokio_rustls::TlsAcceptor;

use crate::config::{Consent, DEFAULT_ACCOUNT, FakeAccount, FakeConfig, Fault};
use crate::faults::Behavior;
use crate::layout::ScanMailbox;
use crate::log::{
    AuthRecord, CommandLog, FetchRecord, LogMark, LoggedCommand, LoggedRequest, MoveRecord,
    SearchRecord, SelectRecord, TrashAllowed,
};
use crate::mailstore::GeneratedMessage;
use crate::mailstore::gmail_mailboxes;
use crate::mutate::{
    FakeError, MailboxChanges, MailboxCounters, Mutation, MutationPlan, MutationReport, Options,
};
use crate::oauth::{self, AUTH_PATH, REVOKE_PATH, TOKEN_PATH};
use crate::oracle::{self, ConservationReport, Snapshot};
use crate::state::{Account, Shared, lock};
use crate::tls;
use crate::tokens::TokenBook;
use crate::trash::mailbox::{TrashStore, TrashedMessage};

/// The host the fake binds and advertises. Never another interface.
const LOOPBACK_HOST: &str = "127.0.0.1";
/// Most connections served at once per listener; the next ones are closed at once.
const MAX_CONNECTIONS: usize = 256;
/// Time allowed for a TLS handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Public data a client needs to reach the fake (never a private key). Written by `write_connection_file` and
/// read by the CLI's hidden `--fake-gmail FILE` flag.
///
/// The OAuth endpoints live under `oauth_base_url`: `GET {base}/o/oauth2/v2/auth`, `POST {base}/token`,
/// `POST {base}/revoke` (`AUTH_PATH`, `TOKEN_PATH`, `REVOKE_PATH`).
///
/// `Debug` hides the client secret (a sentinel in leak tests) and the certificate text.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionInfo {
    /// IMAP host (`127.0.0.1`).
    pub imap_host: String,
    /// IMAP port.
    pub imap_port: u16,
    /// Base URL of the fake OAuth endpoints (`https://127.0.0.1:<port>`, no trailing slash).
    pub oauth_base_url: String,
    /// The test CA certificate, PEM (the only trust anchor to add; the private key never leaves the process).
    pub ca_pem: String,
    /// The OAuth client id the fake accepts.
    pub client_id: String,
    /// The OAuth client secret the fake accepts.
    pub client_secret: String,
    /// The addresses the fake knows.
    pub accounts: Vec<String>,
}

impl std::fmt::Debug for ConnectionInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionInfo")
            .field("imap_host", &self.imap_host)
            .field("imap_port", &self.imap_port)
            .field("oauth_base_url", &self.oauth_base_url)
            .field("ca_pem", &"<certificate>")
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .field("accounts", &self.accounts)
            .finish()
    }
}

impl ConnectionInfo {
    /// The authorization endpoint URL.
    pub fn auth_url(&self) -> String {
        format!("{}{AUTH_PATH}", self.oauth_base_url)
    }

    /// The token endpoint URL.
    pub fn token_url(&self) -> String {
        format!("{}{TOKEN_PATH}", self.oauth_base_url)
    }

    /// The revocation endpoint URL.
    pub fn revocation_url(&self) -> String {
        format!("{}{REVOKE_PATH}", self.oauth_base_url)
    }

    /// The DER bytes of the CA certificate (the first `CERTIFICATE` block of `ca_pem`). `None` when the PEM
    /// holds none or is not valid base64.
    pub fn ca_der(&self) -> Option<Vec<u8>> {
        let body = self
            .ca_pem
            .split("-----BEGIN CERTIFICATE-----")
            .nth(1)?
            .split("-----END CERTIFICATE-----")
            .next()?;
        let compact: String = body.chars().filter(|c| !c.is_whitespace()).collect();
        base64::engine::general_purpose::STANDARD
            .decode(compact)
            .ok()
    }
}

/// Plaintext bytes written per kind of scan-mode command (`FakeGmail::command_bytes`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CommandBytes {
    /// The header fetches of the scan and of the recovery of missing messages.
    pub headers: u64,
    /// The `CHANGEDSINCE` fetches.
    pub changes: u64,
    /// The `UID SEARCH` commands.
    pub search: u64,
    /// The `(UID X-GM-MSGID FLAGS)` fetches of the Trash move.
    pub ids: u64,
    /// The `(UID BODYSTRUCTURE)` fetches of the attachments pass.
    pub structure: u64,
}

/// A running fake Gmail (two TLS listeners on `127.0.0.1`, ephemeral ports).
///
/// Dropping it without `shutdown` also stops the listeners and aborts the open connections. `Debug` prints
/// the connection info only (never the token book).
pub struct FakeGmail {
    info: ConnectionInfo,
    shared: Arc<Shared>,
    stop: watch::Sender<bool>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl std::fmt::Debug for FakeGmail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeGmail")
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

impl FakeGmail {
    /// Starts the fake. Input: its configuration (no account means the single account `a@gmail.com`).
    /// Output: the running fake, with both listeners bound and accepting. Errors: `io::Error` when a port
    /// cannot be bound or the test certificates cannot be generated. Call it from inside a Tokio runtime.
    pub async fn start(config: FakeConfig) -> io::Result<FakeGmail> {
        let material = tls::generate()?;
        let imap_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let https_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let imap_port = imap_listener.local_addr()?.port();
        let https_port = https_listener.local_addr()?.port();

        let mut accounts = config.accounts.clone();
        if accounts.is_empty() {
            accounts.push(FakeAccount::new(DEFAULT_ACCOUNT));
        }
        let accounts: Vec<Account> = accounts
            .into_iter()
            .map(|a| {
                let mailboxes = if a.mailboxes.is_empty() {
                    gmail_mailboxes(config.locale, crate::config::Profile::Standard)
                } else {
                    a.mailboxes
                };
                Account {
                    app_password: a
                        .app_password
                        .unwrap_or_else(|| crate::config::FAKE_APP_PASSWORD.to_owned()),
                    trash: Mutex::new(TrashStore::new(&mailboxes, config.trash_move.is_on())),
                    mailboxes,
                    email: a.email,
                }
            })
            .collect();
        let info = ConnectionInfo {
            imap_host: LOOPBACK_HOST.to_owned(),
            imap_port,
            oauth_base_url: format!("https://{LOOPBACK_HOST}:{https_port}"),
            ca_pem: material.ca_pem,
            client_id: config.client_id.clone(),
            client_secret: config.client_secret.clone(),
            accounts: accounts.iter().map(|a| a.email.clone()).collect(),
        };
        let shared = Arc::new(Shared {
            client_id: config.client_id,
            client_secret: config.client_secret,
            consent_account: config.consent_account,
            examine_reports_modseq: config.examine_reports_modseq,
            expunge_bumps_modseq: config.expunge_bumps_modseq,
            trash_move: config.trash_move,
            app_passwords: config.app_passwords,
            accounts,
            tokens: Mutex::new(TokenBook::new(
                config.seed,
                config.fixed_access_token,
                config.fixed_refresh_token,
            )),
            behavior: Mutex::new(Behavior::new(config.access_token_ttl, config.consent)),
            commands: Mutex::new(CommandLog::default()),
            requests: Mutex::new(Vec::new()),
            connections: AtomicU32::new(0),
            open_connections: AtomicU32::new(0),
            max_open_connections: AtomicU32::new(0),
            bytes_sent: AtomicU64::new(0),
        });
        let (stop, stopped) = watch::channel(false);
        let imap_task = tokio::spawn(accept_loop(
            imap_listener,
            material.imap,
            Arc::clone(&shared),
            stopped.clone(),
            Protocol::Imap,
        ));
        let https_task = tokio::spawn(accept_loop(
            https_listener,
            material.https,
            Arc::clone(&shared),
            stopped,
            Protocol::Https,
        ));
        Ok(FakeGmail {
            info,
            shared,
            stop,
            tasks: vec![imap_task, https_task],
        })
    }

    /// The data a client needs to connect.
    pub fn connection_info(&self) -> ConnectionInfo {
        self.info.clone()
    }

    /// Writes `connection_info()` as JSON (public data only), atomically (a temporary file, then a rename),
    /// creating the parent directory when missing. Errors: `io::Error`.
    pub fn write_connection_file(&self, path: &Path) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(&self.info).map_err(io::Error::other)?;
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let mut temp = path.as_os_str().to_owned();
        temp.push(".tmp");
        let temp = std::path::PathBuf::from(temp);
        std::fs::write(&temp, json)?;
        std::fs::rename(&temp, path)
    }

    /// An access token the fake accepts for `email` on IMAP (until it expires), for tests that skip OAuth.
    /// The address need not be a known account (the IMAP check then fails on the user).
    pub fn issue_access_token(&self, email: &str) -> String {
        let ttl = lock(&self.shared.behavior).token_ttl();
        lock(&self.shared.tokens).issue_access(email, ttl, None)
    }

    /// A refresh token the token endpoint accepts for `email`, for tests that skip the browser step.
    pub fn issue_refresh_token(&self, email: &str) -> String {
        lock(&self.shared.tokens).issue_refresh(email)
    }

    /// Revokes every refresh and access token of an account, as if the user removed the grant at Google.
    pub fn revoke_grants(&self, email: &str) {
        lock(&self.shared.tokens).revoke_account(email);
    }

    /// Expires every access token of an account at once (refresh tokens stay valid).
    pub fn expire_access_tokens(&self, email: &str) {
        lock(&self.shared.tokens).expire_account_access(email);
    }

    /// Every IMAP command received so far, in order.
    pub fn commands(&self) -> Vec<LoggedCommand> {
        lock(&self.shared.commands).entries()
    }

    /// The logged commands whose verb is `verb` (uppercase, `"UID FETCH"`).
    pub fn commands_with_verb(&self, verb: &str) -> Vec<LoggedCommand> {
        self.commands()
            .into_iter()
            .filter(|c| c.verb == verb)
            .collect()
    }

    /// Every HTTP request received by the OAuth endpoints so far, in order.
    pub fn http_requests(&self) -> Vec<LoggedRequest> {
        lock(&self.shared.requests).clone()
    }

    /// The number of IMAP connections accepted so far.
    pub fn imap_connections(&self) -> u32 {
        self.shared.connections.load(Ordering::SeqCst)
    }

    /// Every `UID FETCH` received on an `EXAMINE`d connection, in order of arrival: its range, its kind (scan
    /// headers, `CHANGEDSINCE` or `BODYSTRUCTURE`), whether the command was exactly one of the three lines the fake serves, what
    /// was sent and how it ended.
    pub fn fetch_log(&self) -> Vec<FetchRecord> {
        lock(&self.shared.commands).fetch_records()
    }

    /// Every `UID SEARCH` (and bare `SEARCH`) received on an `EXAMINE`d connection, in order of arrival: its
    /// window, whether the criteria were exactly `UID lo:hi`, the UIDs and bytes sent and how it ended.
    pub fn search_log(&self) -> Vec<SearchRecord> {
        lock(&self.shared.commands).search_records()
    }

    /// Plaintext bytes written per kind of scan-mode command, summed over the records the log kept (the sync
    /// byte targets of spec 05 section 13 read it): header fetches, `CHANGEDSINCE` fetches, searches. Each
    /// count includes the tagged lines, never the connection set-up (`LIST`, `EXAMINE`).
    pub fn command_bytes(&self) -> CommandBytes {
        let commands = lock(&self.shared.commands);
        let mut totals = CommandBytes::default();
        for fetch in commands.fetch_records() {
            match fetch.kind {
                crate::log::FetchKind::Headers => totals.headers += fetch.bytes,
                crate::log::FetchKind::Changes { .. } => totals.changes += fetch.bytes,
                crate::log::FetchKind::Structure => totals.structure += fetch.bytes,
                crate::log::FetchKind::Ids => totals.ids += fetch.bytes,
            }
        }
        totals.search = commands.search_records().iter().map(|s| s.bytes).sum();
        totals
    }

    /// Plaintext bytes written for the `(UID BODYSTRUCTURE)` fetches so far, tagged lines included, summed over
    /// the records the log kept: the bytes per message of the attachments pass (spec 06 B10) are this over the
    /// messages the pass fetched.
    pub fn structure_bytes(&self) -> u64 {
        self.command_bytes().structure
    }

    /// The most IMAP connections that were open at once (connections refused with `BYE Too many` do not
    /// count).
    pub fn max_concurrent_connections(&self) -> u32 {
        self.shared.max_open_connections.load(Ordering::SeqCst)
    }

    /// Plaintext bytes the IMAP side wrote to clients so far (before TLS).
    pub fn bytes_sent(&self) -> u64 {
        self.shared.bytes_sent.load(Ordering::SeqCst)
    }

    /// Applies mutations to the generated mailbox named `mailbox` (decoded name) of the account `email`,
    /// atomically: either every operation is applied or, on an error, none. Mailboxes that share one
    /// `ScanMailbox` (an `Arc` given to several accounts) share the change.
    ///
    /// Errors: `FakeError::{UnknownAccount, UnknownMailbox, NoScanLayout}` for the lookup, `UnknownUid`,
    /// `InvalidLabel`, `InvalidCounter` and `UidSpaceExhausted` for an operation. Safe to call while clients are
    /// connected: a command already running answers from the state it started with.
    pub fn mutate(
        &self,
        email: &str,
        mailbox: &str,
        ops: &[Mutation],
    ) -> Result<MutationReport, FakeError> {
        let (scan, options) = self.mutable(email, mailbox)?;
        scan.mutate(ops, options)
    }

    /// Expands a seeded `MutationPlan` on the current state of the mailbox and applies it as one batch.
    /// Deterministic: the same plan on the same layout gives the same mutations, in any process. Errors as
    /// `mutate`.
    pub fn mutate_plan(
        &self,
        email: &str,
        mailbox: &str,
        plan: &MutationPlan,
    ) -> Result<MutationReport, FakeError> {
        let (scan, options) = self.mutable(email, mailbox)?;
        scan.mutate_plan(plan, options)
    }

    /// The scan mailbox to mutate and how to mutate it.
    fn mutable(
        &self,
        email: &str,
        mailbox: &str,
    ) -> Result<(Arc<ScanMailbox>, Options), FakeError> {
        let account = self
            .shared
            .account(email)
            .ok_or(FakeError::UnknownAccount)?;
        let found = account
            .mailboxes
            .iter()
            .find(|m| m.name == mailbox)
            .ok_or(FakeError::UnknownMailbox)?;
        let scan = found.scan.clone().ok_or(FakeError::NoScanLayout)?;
        Ok((
            scan,
            Options {
                base_highest: found.highest_modseq.unwrap_or(1),
                expunge_bumps_modseq: self.shared.expunge_bumps_modseq,
            },
        ))
    }

    /// The counters the fake reports now for the first mailbox named `mailbox` that has a scan layout
    /// (`EXAMINE` and `STATUS` without faults): the expected `exists`, `uid_next`, `uid_validity` and
    /// `highest_modseq` of the next sync.
    pub fn mailbox_counters(&self, mailbox: &str) -> Option<MailboxCounters> {
        let Some(found) = self
            .shared
            .accounts
            .iter()
            .flat_map(|a| a.mailboxes.iter())
            .find(|m| m.name == mailbox && m.scan.is_some())
        else {
            return self.trash_counters(mailbox);
        };
        let mut counters = found.clone();
        if let Some(scan) = counters.scan.clone() {
            scan.apply_counters(&mut counters);
        }
        Some(MailboxCounters {
            exists: counters.messages,
            uid_next: counters.uid_next,
            uid_validity: counters.uid_validity,
            highest_modseq: counters.highest_modseq,
        })
    }

    /// The counters of the Trash of a trash-enabled fake, `None` for any other mailbox.
    fn trash_counters(&self, mailbox: &str) -> Option<MailboxCounters> {
        self.shared.accounts.iter().find_map(|a| {
            let store = lock(&a.trash);
            let named = store.mailbox.and_then(|i| a.mailboxes.get(i))?;
            if !store.active || named.name != mailbox {
                return None;
            }
            let mut counters = named.clone();
            store.apply_counters(&mut counters);
            Some(MailboxCounters {
                exists: counters.messages,
                uid_next: counters.uid_next,
                uid_validity: counters.uid_validity,
                highest_modseq: counters.highest_modseq,
            })
        })
    }

    /// What the mutations changed in the scan mailbox named `mailbox` since it was built (touched, appended
    /// and deleted UIDs, ascending): the expected difference between the database of the first scan and the
    /// one after a sync.
    pub fn mailbox_changes(&self, mailbox: &str) -> Option<MailboxChanges> {
        self.scan_mailbox(mailbox).map(|m| m.changes())
    }

    /// Every message of the scan mailbox named `mailbox` as it is now, ascending by UID: the expected content
    /// of the database after a sync. Allocates every message: for mailboxes of thousands, not millions.
    pub fn messages(&self, mailbox: &str) -> Vec<GeneratedMessage> {
        let Some(scan) = self.scan_mailbox(mailbox) else {
            return Vec::new();
        };
        let state = scan.snapshot();
        state
            .uids
            .range(1, u32::MAX)
            .map(|(uid, _)| state.compose_full(&scan, uid))
            .collect()
    }

    /// The generated messages of the first mailbox named `mailbox` (decoded name, `[Gmail]/All Mail`) that
    /// has a scan layout, in any account.
    pub fn scan_mailbox(&self, mailbox: &str) -> Option<Arc<ScanMailbox>> {
        self.shared
            .accounts
            .iter()
            .flat_map(|a| a.mailboxes.iter())
            .find(|m| m.name == mailbox && m.scan.is_some())
            .and_then(|m| m.scan.clone())
    }

    /// The ground truth of one message: what the fake serves for `uid` of the mailbox named `mailbox` now,
    /// mutations included. `None` when the mailbox has no scan layout or the UID does not exist.
    pub fn message(&self, mailbox: &str, uid: u32) -> Option<GeneratedMessage> {
        self.scan_mailbox(mailbox)?.message(uid)
    }

    /// The UIDs that exist in a scan mailbox, ascending (empty when it has no layout).
    pub fn existing_uids(&self, mailbox: &str) -> Vec<u32> {
        self.scan_mailbox(mailbox)
            .map(|m| m.uids().to_vec())
            .unwrap_or_default()
    }

    /// A hash of the UIDs, flags and labels of every message of a scan mailbox now: equal before and after a
    /// scan or a sync (a mutation moves it).
    /// O(`exists`): about a second at 1,000,000 messages in Rich mode.
    pub fn mailbox_digest(&self, mailbox: &str) -> Option<u64> {
        if let Some(scan) = self.scan_mailbox(mailbox) {
            return Some(scan.digest());
        }
        // The Trash of a trash-enabled fake: its content, not its configured counters.
        self.shared.accounts.iter().find_map(|a| {
            let store = lock(&a.trash);
            let named = store
                .mailbox
                .and_then(|i| a.mailboxes.get(i))
                .is_some_and(|m| m.name == mailbox);
            (store.active && named).then(|| store.digest())
        })
    }

    /// Fails the test (panics) when two `UID FETCH` commands asked for overlapping UID ranges (the same range
    /// twice, or two connections on the same UIDs): a clean run fetches every range once.
    pub fn assert_ranges_disjoint(&self) {
        lock(&self.shared.commands).assert_ranges_disjoint();
    }

    /// Fails the test (panics) listing every command that is neither `Read` nor `Auth`, every `UID FETCH` that
    /// is not exactly the scan line, the changes line (`UID FETCH lo:hi (UID FLAGS X-GM-LABELS) (CHANGEDSINCE
    /// n)`) or the structure line (`UID FETCH lo:hi (UID BODYSTRUCTURE)`) or that would set `\Seen`, and every
    /// `SEARCH` that is not exactly `UID SEARCH UID lo:hi`.
    pub fn assert_read_only(&self) {
        lock(&self.shared.commands).assert_read_only();
    }

    /// Fails the test (panics) when a `UID FETCH` could have read message bytes (spec 06 I25): any fetch that is
    /// not one of the three exact lines, or that names `BODY[`, `BODY.PEEK[`, `BINARY` or `RFC822` other than the
    /// scan's own header line (a pass test runs after a scan, whose `BODY.PEEK[HEADER.FIELDS (FROM TO DATE)]`
    /// reads three header fields and is allowed).
    pub fn assert_no_body_bytes(&self) {
        lock(&self.shared.commands).assert_no_body_bytes();
    }

    /// Fails the test (panics) when the digest of the scan mailbox named `mailbox` is not `before` (taken with
    /// `mailbox_digest` before the run): no flag, label or UID moved, so the client wrote nothing. Mutations made
    /// by the test itself in between count as moves: take `before` after them.
    pub fn assert_mailbox_digest_unchanged(&self, mailbox: &str, before: u64) {
        let now = self.mailbox_digest(mailbox);
        assert!(
            now == Some(before),
            "the digest of {mailbox:?} moved: {before:#x} before, {now:x?} now"
        );
    }

    /// The write mode this fake runs with.
    pub fn trash_move_mode(&self) -> crate::config::TrashMoveMode {
        self.shared.trash_move
    }

    /// The point "now" in the order of logged commands. Pass it in `TrashAllowed::confirmed_at` to demand that
    /// no `SELECT` and no `UID MOVE` happened before it (take it right before the confirmed apply).
    pub fn log_mark(&self) -> LogMark {
        lock(&self.shared.commands).mark()
    }

    /// Every `UID MOVE` received, in order of arrival, whatever it answered: the set, the destination, the UIDs
    /// that really moved and how it ended.
    pub fn move_records(&self) -> Vec<MoveRecord> {
        lock(&self.shared.commands).move_records()
    }

    /// Every `SELECT` received on a trash-enabled fake, in order of arrival.
    pub fn select_records(&self) -> Vec<SelectRecord> {
        lock(&self.shared.commands).select_records()
    }

    /// Fails the test (panics) unless the log shows only what the Trash move may do: reads of the read-only
    /// grammar, a `SELECT` of `\All` at most once per connection, `UID MOVE` to `\Trash` of canonical sets of at
    /// most 500 UIDs inside `allowed.confirmed_uids`, nothing before `allowed.confirmed_at`, no `MOVE` on a fake
    /// without the capability. Any `STORE`, `COPY`, `EXPUNGE`, `CLOSE`, `UNSELECT`, `DELETE`, `CREATE`, `RENAME`,
    /// `APPEND`, a second or other `SELECT`, a move elsewhere or of an unconfirmed UID fails it, and so does a log
    /// that overflowed. `assert_read_only` stays the oracle of every other test and still fails on any write.
    pub fn assert_trash_moves_only(&self, allowed: &TrashAllowed) {
        lock(&self.shared.commands).assert_trash_moves_only(allowed, self.shared.trash_move);
    }

    /// What an account holds now (All Mail and Trash by `X-GM-MSGID`, every other mailbox by digest). `None` for an
    /// unknown address. O(messages): about 0.1 s at 100,000.
    pub fn snapshot(&self, email: &str) -> Option<Snapshot> {
        oracle::snapshot(&self.shared, email)
    }

    /// Fails the test (panics, listing every violation) unless, since `before`, exactly the messages `moved` (their
    /// UIDs in All Mail) went from All Mail to Trash and nothing else changed place: every message is in All Mail
    /// or Trash exactly once, nothing was expunged, nothing ever left Trash, no UID was reused and a moved message
    /// kept its flags. Output: the counts.
    pub fn assert_conservation(&self, before: &Snapshot, moved: &[u32]) -> ConservationReport {
        self.assert_conservation_allowing(before, moved, &[])
    }

    /// Like `assert_conservation`, for a test that also deleted the messages `external_deleted` itself (with
    /// `mutate` or `Fault::ExternalDelete`).
    pub fn assert_conservation_allowing(
        &self,
        before: &Snapshot,
        moved: &[u32],
        external_deleted: &[u32],
    ) -> ConservationReport {
        let now = self.snapshot(before.account());
        assert!(
            now.is_some(),
            "the account of the snapshot is unknown to this fake"
        );
        let now = now.unwrap_or_else(|| before.clone());
        let result = before.check_conservation(&now, moved, external_deleted);
        assert!(
            result.is_ok(),
            "conservation violated:\n{:#?}",
            result.as_ref().err()
        );
        result.unwrap_or_default()
    }

    /// Fails the test (panics) when, since `before`, anything but the move changed: the list of mailboxes and
    /// their attributes, any other mailbox (counters and content), the `UIDVALIDITY` of Trash, or the flags and
    /// labels of a message that stayed in All Mail.
    pub fn assert_no_other_write(&self, before: &Snapshot) {
        self.assert_no_other_write_allowing(before, &[]);
    }

    /// Like `assert_no_other_write`, for a test that changed the flags or labels of the All Mail UIDs `touched`
    /// itself.
    pub fn assert_no_other_write_allowing(&self, before: &Snapshot, touched: &[u32]) {
        let now = self.snapshot(before.account());
        assert!(
            now.is_some(),
            "the account of the snapshot is unknown to this fake"
        );
        let now = now.unwrap_or_else(|| before.clone());
        let result = before.check_no_other_write(&now, touched);
        assert!(
            result.is_ok(),
            "another write happened:\n{:#?}",
            result.as_ref().err()
        );
    }

    /// The messages of the Trash of `email`, ascending by Trash UID (empty for an unknown address, a fake without
    /// the write mode or an account without `\Trash`).
    pub fn trash_messages(&self, email: &str) -> Vec<TrashedMessage> {
        self.shared
            .account(email)
            .map(|a| lock(&a.trash).messages())
            .unwrap_or_default()
    }

    /// Fails the test (panics) when a plain `LOGIN` was received.
    pub fn assert_no_password_login(&self) {
        lock(&self.shared.commands).assert_no_password_login();
    }

    /// How many `AUTHENTICATE` commands (any mechanism, any outcome) the fake received, over all connections.
    pub fn auth_attempts(&self) -> usize {
        lock(&self.shared.commands).authenticate_count()
    }

    /// The `AUTHENTICATE PLAIN` attempts, in order: decoded user, whether `AUTH=PLAIN` had been announced on
    /// the connection, whether the response was inline, how many response lines and how it ended. No password.
    pub fn plain_attempts(&self) -> Vec<AuthRecord> {
        lock(&self.shared.commands).auth_records()
    }

    /// Fails the test (panics) unless exactly `n` `AUTHENTICATE` commands were received (`auth_attempts`).
    pub fn assert_auth_attempts(&self, n: usize) {
        let seen = self.auth_attempts();
        assert_eq!(seen, n, "AUTHENTICATE attempts");
    }

    /// Fails the test (panics) when `secret` (as sent, in base64, or inside a PLAIN blob of a recorded user)
    /// appears in any logged command line or auth record.
    pub fn assert_secret_not_logged(&self, secret: &str) {
        lock(&self.shared.commands).assert_secret_not_logged(secret);
    }

    /// Fails the test (panics) when an `AUTHENTICATE PLAIN` came on a connection that had not read a
    /// `CAPABILITY` answer announcing `AUTH=PLAIN` (spec 09 I60).
    pub fn assert_plain_only_after_capability(&self) {
        lock(&self.shared.commands).assert_plain_only_after_capability();
    }

    /// Fails the test (panics) when a PLAIN response travelled on the command line (SASL-IR) instead of
    /// after a `+` (spec 09 I60: the continuation form only).
    pub fn assert_plain_continuation_only(&self) {
        lock(&self.shared.commands).assert_plain_continuation_only();
    }

    /// Replaces the injected faults (counters restart). `set_faults(Vec::new())` clears them.
    pub fn set_faults(&self, faults: Vec<Fault>) {
        lock(&self.shared.behavior).set_faults(faults);
    }

    /// Changes what the authorization endpoint does with the next consent requests.
    pub fn set_consent(&self, consent: Consent) {
        lock(&self.shared.behavior).set_consent(consent);
    }

    /// Stops the listeners, aborts the open connections and waits for the tasks to end.
    pub async fn shutdown(self) {
        let _ = self.stop.send(true);
        for handle in self.tasks {
            let _ = handle.await;
        }
    }
}

/// Which service a listener runs.
#[derive(Clone, Copy)]
enum Protocol {
    Imap,
    Https,
}

/// Accepts connections until the stop signal (or the handle's drop), then aborts the connection tasks.
async fn accept_loop(
    listener: TcpListener,
    acceptor: TlsAcceptor,
    shared: Arc<Shared>,
    mut stopped: watch::Receiver<bool>,
    protocol: Protocol,
) {
    let limit = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut tasks: JoinSet<()> = JoinSet::new();
    loop {
        tokio::select! {
            changed = stopped.changed() => {
                if changed.is_err() || *stopped.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                let Ok((socket, peer)) = accepted else { continue };
                // Reap finished connections so the set does not grow.
                while tasks.try_join_next().is_some() {}
                if !is_loopback(peer) {
                    continue;
                }
                let Ok(permit) = Arc::clone(&limit).try_acquire_owned() else {
                    continue;
                };
                let acceptor = acceptor.clone();
                let shared = Arc::clone(&shared);
                tasks.spawn(async move {
                    let _permit = permit;
                    run_connection(socket, acceptor, shared, protocol).await;
                });
            }
        }
    }
    tasks.abort_all();
    while tasks.join_next().await.is_some() {}
}

/// A connection from anywhere but the loopback interface is dropped (defense in depth: the listener is bound
/// to 127.0.0.1 already).
fn is_loopback(peer: SocketAddr) -> bool {
    peer.ip().is_loopback()
}

async fn run_connection(
    socket: TcpStream,
    acceptor: TlsAcceptor,
    shared: Arc<Shared>,
    protocol: Protocol,
) {
    let _ = socket.set_nodelay(true);
    let tls_stream = match tokio::time::timeout(HANDSHAKE_TIMEOUT, acceptor.accept(socket)).await {
        Ok(Ok(stream)) => stream,
        _ => return,
    };
    match protocol {
        Protocol::Imap => {
            let id = shared
                .connections
                .fetch_add(1, Ordering::SeqCst)
                .saturating_add(1);
            crate::imap::serve(tls_stream, shared, id).await;
        }
        Protocol::Https => oauth::serve_connection(tls_stream, shared).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn starts_on_loopback_with_two_distinct_ports_and_stops() {
        let fake = FakeGmail::start(FakeConfig::default())
            .await
            .expect("starts");
        let info = fake.connection_info();
        assert_eq!(info.imap_host, "127.0.0.1");
        assert!(info.imap_port > 0);
        assert!(info.oauth_base_url.starts_with("https://127.0.0.1:"));
        assert!(!info.oauth_base_url.ends_with(':'));
        assert_eq!(info.accounts, vec![DEFAULT_ACCOUNT.to_owned()]);
        assert!(info.ca_pem.contains("BEGIN CERTIFICATE"));
        assert!(!info.ca_pem.contains("PRIVATE"));
        assert!(info.ca_der().is_some_and(|d| d.first() == Some(&0x30)));
        assert_eq!(
            info.auth_url(),
            format!("{}/o/oauth2/v2/auth", info.oauth_base_url)
        );
        fake.shutdown().await;
    }

    #[tokio::test]
    async fn debug_output_hides_secrets() {
        let fake = FakeGmail::start(
            FakeConfig::default()
                .client("id", "SENTINEL_CLIENT_SECRET")
                .fixed_tokens("ya29.SENTINEL_ACCESS", "1//SENTINEL_REFRESH"),
        )
        .await
        .expect("starts");
        fake.issue_access_token("a@gmail.com");
        let dump = format!("{fake:?} {:?}", fake.connection_info());
        assert!(
            !dump.contains("SENTINEL") && !dump.contains("BEGIN CERTIFICATE"),
            "{dump}"
        );
        fake.shutdown().await;
    }

    #[tokio::test]
    async fn connection_info_round_trips_as_camel_case_json() {
        let info = ConnectionInfo {
            imap_port: 993,
            ..ConnectionInfo::default()
        };
        let json = serde_json::to_string(&info).unwrap_or_default();
        assert!(json.contains("\"imapPort\":993"));
        assert!(json.contains("\"oauthBaseUrl\""));
        let back: Result<ConnectionInfo, _> = serde_json::from_str(&json);
        assert_eq!(back.ok(), Some(info));
    }

    #[tokio::test]
    async fn connection_file_holds_public_data_only() {
        let dir = std::env::temp_dir().join(format!("fake gmail test {}", std::process::id()));
        let path = dir.join("nested").join("conn.json");
        let fake = FakeGmail::start(FakeConfig::default())
            .await
            .expect("starts");
        fake.write_connection_file(&path).expect("writes");
        let text = std::fs::read_to_string(&path).expect("reads");
        let back: ConnectionInfo = serde_json::from_str(&text).expect("parses");
        assert_eq!(back, fake.connection_info());
        assert!(!text.contains("PRIVATE KEY"));
        assert!(!path.with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
        fake.shutdown().await;
    }

    #[tokio::test]
    async fn issued_tokens_are_distinct_and_deterministic_per_seed() {
        let a = FakeGmail::start(FakeConfig::default().seed(5))
            .await
            .expect("starts");
        let b = FakeGmail::start(FakeConfig::default().seed(5))
            .await
            .expect("starts");
        let ta = a.issue_access_token("x@gmail.com");
        assert_eq!(ta, b.issue_access_token("x@gmail.com"));
        assert_ne!(ta, a.issue_access_token("x@gmail.com"));
        a.shutdown().await;
        b.shutdown().await;
    }
}
