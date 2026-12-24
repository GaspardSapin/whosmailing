//! `ReadOnlySession`: the only user of `async_imap::Session` (spec 03 section 6.1).
//!
//! The session has no method that takes a command string. Every command it can cause is one of
//! `LIST "" "*"` (a constant: the user's text is never a pattern), `EXAMINE "<listed name>"`, `STATUS "<listed name>" (HIGHESTMODSEQ)`, `CAPABILITY`, `LOGOUT` and the
//! constant `ENABLE CONDSTORE` of `raw.rs`, and the write guard on the stream checks each line again.

use std::ops::ControlFlow;
use std::sync::Arc;

use async_imap::Session;
use async_imap::imap_proto::{MailboxDatum, NameAttribute, Response, Status};
use tokio::io::AsyncWriteExt;
use whosmailing_net::{ClientConfig, Endpoint, NetError};

use crate::capability::Capabilities;
use crate::command::ReadOnlyCommand;
use crate::connect::{self, Transport, within};
use crate::error::{Context, ImapError};
use crate::fetch::{
    COMMAND_TOTAL_TIMEOUT, ChangedMessage, CommandTimeouts, FETCH_REFUSED, FetchOutcome,
    FetchReader, FetchSummary, FetchedMessage, IdRecord, SEARCH_REFUSED, SEARCH_WINDOW,
    SEARCH_WINDOW_UIDS, Scratch, SearchSummary, StructuredMessage, UidRange, UidSet,
};
use crate::mailbox::{ListBuilder, MailboxInfo, MailboxList, RawEntry, unescape_quoted};
use crate::options::{ConnectOptions, ImapCredentials};
use crate::status::{MAX_HIGHEST_MODSEQ, MailboxStatus, check_modseq};
use crate::trash::{self, MoveOutcome, SelectedAll};
use crate::wire::{GuardedStream, Policy, WireHandle};

/// The tag of the `LIST` the session sends itself (the tags of `async-imap` start with `A`).
const LIST_TAG: &str = "LST1";
/// The `STATUS` items of the `HIGHESTMODSEQ` fallback.
const STATUS_MODSEQ_ITEMS: &str = "(HIGHESTMODSEQ)";

/// The tag prefix of the commands sent in scan mode (the tags of `async-imap` start with `A`).
const SCAN_TAG_PREFIX: &str = "SC";

/// Who reads the connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// `async-imap` reads responses (`LIST`, `EXAMINE`, `STATUS`).
    Framed,
    /// The `FetchReader` reads responses, from the first `uid_fetch_headers` on. There is no way back.
    Raw,
}

/// A connected, authenticated session that cannot send any write command. It has no method that takes a
/// command string.
#[derive(Debug)]
pub struct ReadOnlySession {
    session: Session<GuardedStream<Transport>>,
    wire: WireHandle,
    capabilities: Capabilities,
    opts: ConnectOptions,
    /// Set after a failure that leaves the connection in an unknown state.
    broken: bool,
    mode: Mode,
    /// Bytes read from the socket past the end of the last scan-mode command (normally none).
    pending: Vec<u8>,
    /// The number of the next tag of scan mode.
    next_tag: u32,
}

impl ReadOnlySession {
    /// Connects over implicit TLS, reads the greeting, authenticates and reads the capabilities. The mechanism is
    /// the one of the credentials: `AUTHENTICATE XOAUTH2` for a token, `AUTHENTICATE PLAIN` (continuation form,
    /// never `LOGIN`) for an app password; the write guard is bound to it for the life of the connection.
    ///
    /// Input: the endpoint, the TLS configuration from `Endpoints::tls()`, the credentials and the options.
    /// Output: the session, with `ENABLE CONDSTORE` done when the server advertises it. Errors: `Network` (DNS,
    /// connect, TLS), `Timeout`, `ServerBye`, `AuthRejected` (`NO` to the credentials), `MissingCapability`
    /// (`IMAP4rev1`, `AUTH=XOAUTH2` or `AUTH=PLAIN`; checked before any credential is built), `Protocol`,
    /// `TooLarge`, `Refused` (credentials with a control character). A refusal of an app password is
    /// `AuthRejected` too; the text of the server's `NO` is never read.
    pub async fn connect(
        endpoint: &Endpoint,
        tls: Arc<ClientConfig>,
        creds: &ImapCredentials,
        opts: &ConnectOptions,
    ) -> Result<ReadOnlySession, ImapError> {
        let transport = connect::open_transport(endpoint, tls, opts).await?;
        connect::handshake(transport, creds, opts, Policy::ReadOnly).await
    }

    /// Wraps an authenticated session.
    pub(crate) fn new(
        session: Session<GuardedStream<Transport>>,
        wire: WireHandle,
        capabilities: Capabilities,
        opts: ConnectOptions,
    ) -> ReadOnlySession {
        ReadOnlySession {
            session,
            wire,
            capabilities,
            opts,
            broken: false,
            mode: Mode::Framed,
            pending: Vec::new(),
            next_tag: 0,
        }
    }

    /// The capabilities advertised after authentication.
    pub fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    /// `LIST "" "*"`: every mailbox with its attributes and SPECIAL-USE role.
    ///
    /// Output: the kept mailboxes in server order and the count of dropped ones. Errors: `TooLarge` (more than
    /// 10,000 entries, an over-long line), `Protocol` (an empty answer: Gmail always lists `INBOX`), `Timeout`,
    /// `Network`.
    pub async fn list_mailboxes(&mut self) -> Result<MailboxList, ImapError> {
        self.ready()?;
        self.framed()?;
        let result = within(self.opts.timeouts.command, "command", self.read_list()).await;
        let list = self.settle(result.and_then(|inner| inner))?;
        if list.mailboxes.is_empty() && list.dropped == 0 {
            // `async-imap` ends the list silently on a tagged NO: an account without INBOX does not exist.
            self.broken = true;
            return Err(ImapError::Protocol("LIST returned no mailbox"));
        }
        Ok(list)
    }

    /// Sends `LIST "" "*"` through the guarded stream (`ReadOnlyCommand` is the text) and reads every answer up to
    /// the tagged one, so a tagged `NO` or `BAD` is an error, never an empty list.
    async fn read_list(&mut self) -> Result<MailboxList, ImapError> {
        let line = format!("{}\r\n", ReadOnlyCommand::List.encode(LIST_TAG));
        let stream = self.session.get_mut();
        stream
            .write_all(line.as_bytes())
            .await
            .map_err(|e| ImapError::from_io(&e))?;
        stream.flush().await.map_err(|e| ImapError::from_io(&e))?;

        let mut builder = ListBuilder::new(self.opts.limits.max_mailboxes);
        loop {
            let response = self
                .session
                .read_response()
                .await
                .map_err(|e| ImapError::from_io(&e))?
                .ok_or(ImapError::Network(NetError::Closed))?;
            match response.parsed() {
                Response::MailboxData(MailboxDatum::List(entry)) => {
                    builder.push(RawEntry {
                        attributes: entry.name_attributes.iter().map(attribute_text).collect(),
                        delimiter: entry.delimiter.as_deref().map(unescape_quoted),
                        name: unescape_quoted(&entry.name),
                    })?;
                }
                Response::Done { tag, status, .. } if tag.0 == LIST_TAG => {
                    return match status {
                        Status::Ok => {
                            self.finish_command()?;
                            Ok(builder.finish())
                        }
                        _ => Err(ImapError::Protocol("LIST was refused")),
                    };
                }
                Response::Data {
                    status: Status::Bye,
                    ..
                } => return Err(ImapError::ServerBye),
                // Anything else is an unsolicited response of no interest here.
                _ => {}
            }
        }
    }

    /// `EXAMINE` one listed mailbox (never `SELECT`) and returns its counters.
    ///
    /// Input: a mailbox obtained from `list_mailboxes`. When the server sends no `HIGHESTMODSEQ` and advertises
    /// `CONDSTORE`, one `STATUS ... (HIGHESTMODSEQ)` follows. Errors: `No` (the name vanished), `Protocol`
    /// (a counter out of range or missing), `Timeout`, `Network`, `TooLarge`.
    pub async fn examine(&mut self, mailbox: &MailboxInfo) -> Result<MailboxStatus, ImapError> {
        self.ready()?;
        self.framed()?;
        let result = within(
            self.opts.timeouts.command,
            "command",
            self.read_examine(mailbox),
        )
        .await;
        self.settle(result.and_then(|inner| inner))
    }

    async fn read_examine(&mut self, mailbox: &MailboxInfo) -> Result<MailboxStatus, ImapError> {
        let wire_name = mailbox.name.wire();
        self.wire.clear_read_only();
        let examined = self
            .session
            .examine(wire_name)
            .await
            .map_err(|e| ImapError::from_async(e, Context::Examine))?;
        self.finish_command()?;
        let mut status = MailboxStatus::from_mailbox(&examined, self.wire.read_only_seen())?;
        if status.highest_modseq.is_none() && self.capabilities.contains("CONDSTORE") {
            let fallback = self
                .session
                .status(wire_name, STATUS_MODSEQ_ITEMS)
                .await
                .map_err(|e| ImapError::from_async(e, Context::Other))?;
            self.finish_command()?;
            status.highest_modseq = fallback.highest_modseq.map(check_modseq).transpose()?;
        }
        Ok(status)
    }

    /// Bytes received on this connection so far (the quota counter of step 4).
    pub fn bytes_received(&self) -> u64 {
        self.wire.bytes_received()
    }

    /// `LOGOUT` and closes the connection. Errors: `Timeout`, `Network` (the server dropped the connection
    /// before answering).
    pub async fn logout(mut self) -> Result<(), ImapError> {
        if self.broken {
            // The connection is in an unknown state: dropping it closes the socket.
            return Ok(());
        }
        if self.mode == Mode::Raw {
            return self.logout_raw().await;
        }
        let result = within(self.opts.timeouts.command, "command", self.session.logout()).await;
        match result {
            Err(e) => Err(e),
            Ok(Err(e)) => Err(ImapError::from_async(e, Context::Other)),
            Ok(Ok(())) => Ok(()),
        }
    }

    /// `UID FETCH lo:hi (...)` on the examined mailbox (spec 04 section 5.2): sends the one command of
    /// invariant I10 and calls `on_message` once per accepted response, in arrival order.
    ///
    /// The first call switches the session to scan mode for good: a `NOOP` is sent and every earlier byte is
    /// discarded up to its tagged answer (this resynchronizes with whatever `async-imap` had half read after
    /// `EXAMINE`), then the `FetchReader` reads every response; `list_mailboxes` and `examine` fail with
    /// `Protocol("session in scan mode")` from then on.
    ///
    /// Input: the UID range (which must lie in the examined mailbox) and the callback. The callback may stop the
    /// command early with `ControlFlow::Break`: the session is then marked broken (the rest of the response
    /// stream is not read) and must be dropped; the counts so far are returned. Output: the counts, only after
    /// the tagged `OK` was read (or a `Break`). Errors: `Throttled` (tagged `NO [THROTTLED]`, `[UNAVAILABLE]` or
    /// `[OVERQUOTA]`), `AuthRejected` (`NO [AUTHENTICATIONFAILED]`: the token is no longer valid), `ServerBye`,
    /// `Timeout { op: "command" }` (60 s of silence, 300 s in all), `TooLarge`, `Protocol` (`BAD`, a tagged `NO`
    /// without a known code, a session in the wrong mode), `Network`. Messages already delivered stay delivered:
    /// the caller discards the whole chunk on any error. After `Throttled`, `AuthRejected` and a refused
    /// command the connection is still in sync and usable; after any other error it is broken.
    pub async fn uid_fetch_headers<F>(
        &mut self,
        range: UidRange,
        on_message: F,
    ) -> Result<FetchSummary, ImapError>
    where
        F: FnMut(FetchedMessage<'_>) -> ControlFlow<()> + Send,
    {
        self.ready()?;
        let result = self.run_fetch(range, on_message).await;
        let outcome = self.settle_scan(result)?;
        if outcome.stopped_early {
            self.broken = true;
        }
        Ok(outcome.summary)
    }

    /// `UID FETCH lo:hi (UID FLAGS X-GM-LABELS) (CHANGEDSINCE since)` on the examined mailbox (spec 05 section 6.2):
    /// the flags and labels of the messages whose mod-sequence is above `since`.
    ///
    /// Input: a window of at most 100,000 UIDs, the sync base `since` (`1..=2^53 - 1`) and a callback invoked for
    /// each accepted response in arrival order (a response may repeat a UID, and unsolicited updates of other
    /// messages inside the window are data: the later answer wins). Like [`ReadOnlySession::uid_fetch_headers`], the
    /// first scan-mode command switches the session to raw mode for good: `list_mailboxes` and `examine` come
    /// first. The callback may stop the command with `ControlFlow::Break`: the session is then broken and must be
    /// dropped. Output: the counts, only after the tagged `OK` (or a `Break`). Errors: `Protocol("bad modseq")`
    /// for a `since` outside the range (nothing is sent, the session stays usable), then those of
    /// [`ReadOnlySession::uid_fetch_headers`]: `Throttled`, `AuthRejected`, `ServerBye`, `Timeout`, `TooLarge`,
    /// `Protocol` (`BAD`, other `NO`, a session that failed earlier), `Network`. After `Throttled`,
    /// `AuthRejected` and a refused command the connection is still in sync and usable; after any other error it
    /// is broken.
    pub async fn uid_fetch_changes<F>(
        &mut self,
        range: UidRange,
        since: u64,
        on_change: F,
    ) -> Result<FetchSummary, ImapError>
    where
        F: FnMut(ChangedMessage<'_>) -> ControlFlow<()> + Send,
    {
        self.ready()?;
        if !(1..=MAX_HIGHEST_MODSEQ).contains(&since) {
            return Err(ImapError::Protocol("bad modseq"));
        }
        let result = self.run_changes(range, since, on_change).await;
        let outcome = self.settle_scan(result)?;
        if outcome.stopped_early {
            self.broken = true;
        }
        Ok(outcome.summary)
    }

    /// `UID SEARCH UID lo:hi` on the examined mailbox (spec 05 section 6.2): the UIDs of the window, ascending.
    ///
    /// Input: a window of at most `SEARCH_WINDOW_UIDS` (20,000) UIDs and the vector to fill (cleared first and
    /// reserved to the window width, never more than that many UIDs). A session in framed mode switches to raw
    /// mode as in [`ReadOnlySession::uid_fetch_headers`]. Output: the counts, only after the tagged `OK`. The
    /// list is exact or an error. Errors: `Protocol("SEARCH window")` for a window that is too wide (nothing is
    /// sent, the session stays usable), `Protocol("SEARCH response")` for any anomaly of the answer (not
    /// ascending, a duplicate, outside the window, a number that breaks the grammar, more than four lines, a
    /// literal: `out` is then unspecified and the connection is broken), `Protocol("SEARCH refused")` for a
    /// tagged `NO` or `BAD` (the session stays usable), and those of [`ReadOnlySession::uid_fetch_headers`]:
    /// `Throttled`, `AuthRejected`, `ServerBye`, `Timeout`, `TooLarge`, `Network`.
    pub async fn uid_search_range(
        &mut self,
        range: UidRange,
        out: &mut Vec<u32>,
    ) -> Result<SearchSummary, ImapError> {
        self.ready()?;
        if range.hi() - range.lo() >= SEARCH_WINDOW_UIDS {
            return Err(ImapError::Protocol(SEARCH_WINDOW));
        }
        let result = self.run_search(range, out).await;
        self.settle_scan(result)
    }

    /// Switches a session in framed mode to raw mode, for good: a `NOOP` resynchronizes (the answer ends
    /// whatever `async-imap` had half read after `EXAMINE`), then the `FetchReader` owns the socket. No effect
    /// on a session already in raw mode.
    async fn ensure_raw(&mut self, timeouts: CommandTimeouts) -> Result<(), ImapError> {
        if self.mode == Mode::Framed {
            while self.session.unsolicited_responses.try_recv().is_ok() {}
            let tag = self.send(&ReadOnlyCommand::Noop).await?;
            self.mode = Mode::Raw;
            self.read_completion(&tag, false, timeouts).await?;
        }
        Ok(())
    }

    /// The time budgets of one command of scan mode.
    fn scan_timeouts(&self) -> CommandTimeouts {
        CommandTimeouts {
            idle: self.opts.timeouts.command,
            total: COMMAND_TOTAL_TIMEOUT,
        }
    }

    /// Marks the session broken after any failure of a scan-mode command that leaves the connection out of sync.
    /// `Throttled`, `AuthRejected` and a refused command (a tagged answer that was read in full) do not.
    fn settle_scan<T>(&mut self, result: Result<T, ImapError>) -> Result<T, ImapError> {
        if let Err(error) = &result
            && !matches!(
                error,
                ImapError::Throttled
                    | ImapError::AuthRejected
                    | ImapError::Protocol(FETCH_REFUSED | SEARCH_REFUSED)
            )
        {
            self.broken = true;
        }
        result
    }

    /// `UID FETCH lo:hi (UID BODYSTRUCTURE)` on the examined mailbox (spec 06 section 6.2).
    ///
    /// Input: a window of at most 100,000 UIDs and a callback invoked for each accepted response, in arrival
    /// order, UIDs strictly increasing and inside the range. Output: the counts, only after the tagged `OK`
    /// (`accepted` counts delivered messages, readable or not). A structure the parser cannot read is delivered
    /// as `Structure::Unreadable(reason)`, never an error. Errors as [`ReadOnlySession::uid_fetch_headers`]:
    /// `Throttled`, `AuthRejected`, `ServerBye`, `Timeout`, `TooLarge`, `Protocol` (`BAD`, other `NO`, a session
    /// in the wrong mode), `Network`. The first scan-mode command of a session switches it to raw mode for good.
    ///
    /// Like [`ReadOnlySession::uid_fetch_changes`], the callback may stop the command with `ControlFlow::Break`:
    /// the session is then broken and must be dropped. The only caller is `engine/src/attachments/worker.rs`
    /// (spec 06 invariant I31).
    pub async fn uid_fetch_structure<F>(
        &mut self,
        range: UidRange,
        on_message: F,
    ) -> Result<FetchSummary, ImapError>
    where
        F: FnMut(StructuredMessage<'_>) -> ControlFlow<()> + Send,
    {
        self.ready()?;
        let result = self.run_structure(range, on_message).await;
        let outcome = self.settle_scan(result)?;
        if outcome.stopped_early {
            self.broken = true;
        }
        Ok(outcome.summary)
    }

    /// `UID FETCH <set> (UID X-GM-MSGID FLAGS)` on the examined mailbox: the verification and observation read of
    /// step 7 (spec 07 sections 5.1 and 6.2).
    ///
    /// Input: a canonical set of at most 500 UIDs and a callback invoked for each accepted response, in arrival
    /// order, UIDs inside the set. A response without a UID or an `X-GM-MSGID`, a UID outside the set or a repeated
    /// item is skipped and counted. Errors and the switch to scan mode exactly as
    /// [`ReadOnlySession::uid_fetch_headers`].
    ///
    /// The only callers are `engine/src/trash/verify.rs` and `observe.rs` (`make check-net`, check 7). The
    /// callback may stop the command with `ControlFlow::Break`: the session is then broken and must be dropped.
    pub async fn uid_fetch_ids<F>(
        &mut self,
        set: &UidSet,
        on_record: F,
    ) -> Result<FetchSummary, ImapError>
    where
        F: FnMut(IdRecord) -> ControlFlow<()> + Send,
    {
        self.ready()?;
        let result = self.run_ids(set, on_record).await;
        let outcome = self.settle_scan(result)?;
        if outcome.stopped_early {
            self.broken = true;
        }
        Ok(outcome.summary)
    }

    /// `NOOP` on the examined mailbox, in any mode: asks the server to bring this session's view of the mailbox up
    /// to date (spec 07 section 5.4, D8). Gmail shows a session the mailbox as it was at `EXAMINE` or at its last
    /// `NOOP`, so the observation of a move starts with it.
    ///
    /// No new line shape: `NOOP` is a `ReadOnlyCommand` and the guard is unchanged. The answer may hold many
    /// untagged lines (one `* n EXPUNGE` per message gone): they are read by the framing reader, which bounds each
    /// response and the whole command (128 MiB, 60 s idle, 300 s total), and dropped as they arrive, never kept.
    /// A session in framed mode switches to scan mode for good, exactly as the first fetch does (that switch is
    /// itself a `NOOP`, so none is sent twice). Output: the bytes the answer took. Errors: `Throttled`,
    /// `AuthRejected`, `ServerBye`, `Timeout`, `TooLarge`, `Protocol` (a refused `NOOP` or a failed session),
    /// `Network`; after any error other than `Throttled` and `AuthRejected` the connection is broken.
    pub async fn refresh_view(&mut self) -> Result<u64, ImapError> {
        self.ready()?;
        let before = self.bytes_received();
        let timeouts = self.scan_timeouts();
        let result = if self.mode == Mode::Framed {
            self.ensure_raw(timeouts).await
        } else {
            self.noop_raw(timeouts).await
        };
        self.settle_scan(result)?;
        Ok(self.bytes_received().saturating_sub(before))
    }

    /// Sends one `NOOP` in scan mode and reads its answer up to the tagged line.
    async fn noop_raw(&mut self, timeouts: CommandTimeouts) -> Result<(), ImapError> {
        let tag = self.send(&ReadOnlyCommand::Noop).await?;
        self.read_completion(&tag, false, timeouts).await
    }

    async fn run_fetch<F>(
        &mut self,
        range: UidRange,
        on_message: F,
    ) -> Result<FetchOutcome, ImapError>
    where
        F: FnMut(FetchedMessage<'_>) -> ControlFlow<()>,
    {
        let timeouts = self.scan_timeouts();
        self.ensure_raw(timeouts).await?;
        let tag = self
            .send(&ReadOnlyCommand::UidFetchHeaders { range })
            .await?;
        let pending = std::mem::take(&mut self.pending);
        let mut reader =
            FetchReader::with_pending(self.session.get_mut(), &self.opts.limits, &pending);
        let outcome = reader.fetch(&tag, range, timeouts, on_message).await;
        self.pending = reader.into_pending();
        outcome
    }

    async fn run_changes<F>(
        &mut self,
        range: UidRange,
        since: u64,
        on_change: F,
    ) -> Result<FetchOutcome, ImapError>
    where
        F: FnMut(ChangedMessage<'_>) -> ControlFlow<()>,
    {
        let timeouts = self.scan_timeouts();
        self.ensure_raw(timeouts).await?;
        let tag = self
            .send(&ReadOnlyCommand::UidFetchChanges { range, since })
            .await?;
        let pending = std::mem::take(&mut self.pending);
        let mut reader =
            FetchReader::with_pending(self.session.get_mut(), &self.opts.limits, &pending);
        let outcome = reader.changes(&tag, range, timeouts, on_change).await;
        self.pending = reader.into_pending();
        outcome
    }

    async fn run_structure<F>(
        &mut self,
        range: UidRange,
        on_message: F,
    ) -> Result<FetchOutcome, ImapError>
    where
        F: FnMut(StructuredMessage<'_>) -> ControlFlow<()>,
    {
        let timeouts = self.scan_timeouts();
        self.ensure_raw(timeouts).await?;
        let tag = self
            .send(&ReadOnlyCommand::UidFetchStructure { range })
            .await?;
        let pending = std::mem::take(&mut self.pending);
        let mut reader =
            FetchReader::with_pending(self.session.get_mut(), &self.opts.limits, &pending);
        let mut scratch = Scratch::new();
        let outcome = reader
            .structure(&tag, range, timeouts, &mut scratch, on_message)
            .await;
        self.pending = reader.into_pending();
        outcome
    }

    async fn run_ids<F>(&mut self, set: &UidSet, on_record: F) -> Result<FetchOutcome, ImapError>
    where
        F: FnMut(IdRecord) -> ControlFlow<()>,
    {
        let timeouts = self.scan_timeouts();
        self.ensure_raw(timeouts).await?;
        let tag = self
            .send(&ReadOnlyCommand::UidFetchIds { set: set.clone() })
            .await?;
        let pending = std::mem::take(&mut self.pending);
        let mut reader =
            FetchReader::with_pending(self.session.get_mut(), &self.opts.limits, &pending);
        let outcome = reader.ids(&tag, set, timeouts, on_record).await;
        self.pending = reader.into_pending();
        outcome
    }

    /// The handle of the guarded stream (the Trash move arms its scope through it).
    pub(crate) fn wire(&self) -> &WireHandle {
        &self.wire
    }

    /// Sends the line `make` builds (a `SELECT`, written by the Trash move) and reads its answer. The first raw
    /// command of a session switches it to raw mode for good, as the fetches do.
    ///
    /// Errors: `Throttled`, `AuthRejected`, `No` (tagged `NO`), `ServerBye`, `Timeout`, `TooLarge`, `Protocol`,
    /// `Network`, `Refused` (the guard refused the line). A connection that failed is broken.
    pub(crate) async fn run_select_line(
        &mut self,
        make: impl FnOnce(&str) -> String,
    ) -> Result<SelectedAll, ImapError> {
        self.ready()?;
        let result = self.select_line(make).await;
        self.settle_scan(result)
    }

    async fn select_line(
        &mut self,
        make: impl FnOnce(&str) -> String,
    ) -> Result<SelectedAll, ImapError> {
        let timeouts = self.scan_timeouts();
        self.ensure_raw(timeouts).await?;
        let tag = self.send_text(make).await?;
        let pending = std::mem::take(&mut self.pending);
        let mut reader =
            FetchReader::with_pending(self.session.get_mut(), &self.opts.limits, &pending);
        let answer = trash::read_select(&mut reader, &tag, timeouts).await;
        self.pending = reader.into_pending();
        answer
    }

    /// Sends the line `make` builds (a `UID MOVE` of the set `sent`, written by the Trash move) and reads its
    /// answer under 120 s in all and the command timeout of silence.
    ///
    /// Errors: as [`ReadOnlySession::run_select_line`] with `MoveRefused` for a tagged `NO` or `BAD`; after
    /// `Throttled` the connection is usable, after any other error it is broken.
    pub(crate) async fn run_move_line(
        &mut self,
        make: impl FnOnce(&str) -> String,
        sent: UidSet,
    ) -> Result<MoveOutcome, ImapError> {
        self.ready()?;
        let result = self.move_line(make, sent).await;
        self.settle_scan(result)
    }

    async fn move_line(
        &mut self,
        make: impl FnOnce(&str) -> String,
        sent: UidSet,
    ) -> Result<MoveOutcome, ImapError> {
        let timeouts = trash::move_timeouts(self.opts.timeouts.command);
        self.ensure_raw(self.scan_timeouts()).await?;
        let tag = self.send_text(make).await?;
        let pending = std::mem::take(&mut self.pending);
        let mut reader =
            FetchReader::with_pending(self.session.get_mut(), &self.opts.limits, &pending);
        let answer = trash::read_move(&mut reader, &tag, sent, timeouts).await;
        self.pending = reader.into_pending();
        answer
    }

    async fn run_search(
        &mut self,
        range: UidRange,
        out: &mut Vec<u32>,
    ) -> Result<SearchSummary, ImapError> {
        let timeouts = self.scan_timeouts();
        self.ensure_raw(timeouts).await?;
        let tag = self
            .send(&ReadOnlyCommand::UidSearchRange { range })
            .await?;
        let pending = std::mem::take(&mut self.pending);
        let mut reader =
            FetchReader::with_pending(self.session.get_mut(), &self.opts.limits, &pending);
        let summary = reader.search(&tag, range, timeouts, out).await;
        self.pending = reader.into_pending();
        summary
    }

    /// Reads the responses up to the tagged completion of `tag`, discarding the rest.
    async fn read_completion(
        &mut self,
        tag: &str,
        tolerate_bye: bool,
        timeouts: CommandTimeouts,
    ) -> Result<(), ImapError> {
        let pending = std::mem::take(&mut self.pending);
        let mut reader =
            FetchReader::with_pending(self.session.get_mut(), &self.opts.limits, &pending);
        let result = reader.await_completion(tag, tolerate_bye, timeouts).await;
        self.pending = reader.into_pending();
        result
    }

    /// Writes one command through the guarded stream under a fresh tag; returns the tag.
    async fn send(&mut self, command: &ReadOnlyCommand) -> Result<String, ImapError> {
        self.send_text(|tag| command.encode(tag)).await
    }

    /// Writes the line `make` builds from a fresh tag through the guarded stream; returns the tag. The guard under
    /// the stream, not this method, decides whether the line may leave: `trash/session.rs` is the one caller
    /// that builds a line of its own, from `TrashMoveCommand`.
    async fn send_text(&mut self, make: impl FnOnce(&str) -> String) -> Result<String, ImapError> {
        self.next_tag = self.next_tag.wrapping_add(1);
        let tag = format!("{SCAN_TAG_PREFIX}{:06}", self.next_tag);
        let line = format!("{}\r\n", make(&tag));
        let stream = self.session.get_mut();
        let written = within(self.opts.timeouts.command, "command", async {
            stream.write_all(line.as_bytes()).await?;
            stream.flush().await
        })
        .await?;
        written.map_err(|e| ImapError::from_io(&e))?;
        Ok(tag)
    }

    /// `LOGOUT` in scan mode: the `FetchReader` reads the `BYE` and the tagged `OK`.
    async fn logout_raw(&mut self) -> Result<(), ImapError> {
        let timeouts = CommandTimeouts {
            idle: self.opts.timeouts.command,
            total: self.opts.timeouts.command,
        };
        let tag = self.send(&ReadOnlyCommand::Logout).await?;
        self.read_completion(&tag, true, timeouts).await
    }

    /// Refuses a command that needs `async-imap` to read, once the session is in scan mode.
    fn framed(&self) -> Result<(), ImapError> {
        if self.mode == Mode::Framed {
            Ok(())
        } else {
            Err(ImapError::Protocol("session in scan mode"))
        }
    }

    /// Refuses a command on a connection that failed earlier.
    fn ready(&self) -> Result<(), ImapError> {
        if self.broken {
            Err(ImapError::Protocol("the session failed earlier"))
        } else {
            Ok(())
        }
    }

    /// Marks the session broken after any failure except a clean tagged `NO` to `EXAMINE`.
    fn settle<T>(&mut self, result: Result<T, ImapError>) -> Result<T, ImapError> {
        if let Err(error) = &result
            && !matches!(error, ImapError::No)
        {
            self.broken = true;
        }
        result
    }

    /// After a command: drains the unsolicited responses (a full channel would stall the connection) and fails
    /// when the server closed the connection before the tagged answer.
    fn finish_command(&mut self) -> Result<(), ImapError> {
        while self.session.unsolicited_responses.try_recv().is_ok() {}
        if self.wire.eof_seen() {
            return Err(ImapError::Network(NetError::Closed));
        }
        Ok(())
    }
}

/// The text of a `LIST` attribute, with its backslash.
fn attribute_text(attribute: &NameAttribute<'_>) -> String {
    match attribute {
        NameAttribute::NoInferiors => "\\Noinferiors".to_owned(),
        NameAttribute::NoSelect => "\\Noselect".to_owned(),
        NameAttribute::Marked => "\\Marked".to_owned(),
        NameAttribute::Unmarked => "\\Unmarked".to_owned(),
        NameAttribute::All => "\\All".to_owned(),
        NameAttribute::Archive => "\\Archive".to_owned(),
        NameAttribute::Drafts => "\\Drafts".to_owned(),
        NameAttribute::Flagged => "\\Flagged".to_owned(),
        NameAttribute::Junk => "\\Junk".to_owned(),
        NameAttribute::Sent => "\\Sent".to_owned(),
        NameAttribute::Trash => "\\Trash".to_owned(),
        NameAttribute::Extension(text) => text.to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mailbox::SpecialUse;
    use crate::options::{ImapCredentials, Limits, Timeouts};
    use crate::testing::{
        Behavior, GREETING, Reply, TOKEN, connect_to, creds, fast_options, gmail, lines, spawn_peer,
    };
    use whosmailing_net::TlsKind;

    fn opts() -> ConnectOptions {
        ConnectOptions::default()
    }

    async fn session(behavior: Behavior) -> (ReadOnlySession, crate::testing::Log) {
        let (result, log, _task) = connect_to(GREETING, gmail(behavior), opts()).await;
        (result.expect("connect"), log)
    }

    #[tokio::test]
    async fn the_full_conversation_is_exactly_the_read_only_sequence() {
        let (mut s, log) = session(Behavior::default()).await;
        assert!(s.capabilities().contains("SPECIAL-USE"));
        assert!(!s.capabilities().contains("AUTH=XOAUTH2"), "post-auth list");

        let list = s.list_mailboxes().await.unwrap();
        assert_eq!(list.dropped, 0);
        assert_eq!(list.mailboxes.len(), 10);
        let all = list.find_special(SpecialUse::All).unwrap();
        assert_eq!(all.name.display(), "[Gmail]/Tous les messages");
        let sent = list.find_special(SpecialUse::Sent).unwrap();
        assert_eq!(sent.name.display(), "[Gmail]/Messages envoy\u{e9}s");
        assert_eq!(sent.name.wire(), "[Gmail]/Messages envoy&AOk-s");
        assert!(list.missing_expected().is_empty());
        assert!(list.mailboxes.iter().any(|m| !m.selectable));

        let status = s.examine(all).await.unwrap();
        assert_eq!(
            status,
            MailboxStatus {
                exists: 12,
                recent: 0,
                uid_validity: 7,
                uid_next: 13,
                highest_modseq: Some(900),
                read_only: true,
            }
        );
        assert!(s.bytes_received() > 500);
        s.logout().await.unwrap();

        let sent: Vec<String> = lines(&log)
            .into_iter()
            .map(|l| {
                // Tags and SASL data are not the point.
                match l.split_once(' ') {
                    Some((_, rest)) => rest.to_owned(),
                    None => "<sasl>".to_owned(),
                }
            })
            .collect();
        assert_eq!(
            sent,
            [
                "CAPABILITY",
                "AUTHENTICATE XOAUTH2",
                "<sasl>",
                "CAPABILITY",
                "ENABLE CONDSTORE",
                "LIST \"\" \"*\"",
                "EXAMINE \"[Gmail]/Tous les messages\"",
                "LOGOUT",
            ]
        );
    }

    #[tokio::test]
    async fn the_token_is_sent_only_as_the_sasl_response() {
        let (s, log) = session(Behavior::default()).await;
        drop(s);
        for line in lines(&log) {
            assert!(!line.contains(TOKEN), "{line}");
        }
    }

    #[tokio::test]
    async fn a_rejected_token_is_auth_rejected_and_the_challenge_is_answered_with_an_empty_line() {
        let behavior = Behavior {
            token: "another-token",
            ..Behavior::default()
        };
        let (result, log, _task) = connect_to(GREETING, gmail(behavior), opts()).await;
        assert!(matches!(result, Err(ImapError::AuthRejected)), "{result:?}");
        let sent = lines(&log);
        // CAPABILITY, AUTHENTICATE, the credentials, then the empty answer to the error challenge.
        assert_eq!(sent.len(), 4, "{sent:?}");
        assert_eq!(sent.last().map(String::as_str), Some(""));
    }

    #[tokio::test]
    async fn a_bye_or_preauth_greeting_is_refused() {
        let (result, _log, _task) = connect_to(
            b"* BYE Too many connections\r\n",
            gmail(Behavior::default()),
            opts(),
        )
        .await;
        assert!(matches!(result, Err(ImapError::ServerBye)), "{result:?}");
        let (result, _log, _task) =
            connect_to(b"* PREAUTH welcome\r\n", gmail(Behavior::default()), opts()).await;
        assert!(matches!(result, Err(ImapError::Protocol(_))), "{result:?}");
        let (result, _log, _task) =
            connect_to(b"garbage\r\n", gmail(Behavior::default()), opts()).await;
        assert!(matches!(result, Err(ImapError::Protocol(_))), "{result:?}");
    }

    #[tokio::test]
    async fn a_server_without_xoauth2_is_a_missing_capability_and_no_credential_is_sent() {
        let behavior = Behavior {
            caps_before: "IMAP4rev1 AUTH=PLAIN",
            ..Behavior::default()
        };
        let (result, log, _task) = connect_to(GREETING, gmail(behavior), opts()).await;
        assert!(
            matches!(result, Err(ImapError::MissingCapability("AUTH=XOAUTH2"))),
            "{result:?}"
        );
        assert_eq!(lines(&log).len(), 1, "only the CAPABILITY went out");
        let behavior = Behavior {
            caps_before: "AUTH=XOAUTH2",
            ..Behavior::default()
        };
        let (result, _log, _task) = connect_to(GREETING, gmail(behavior), opts()).await;
        // `imap-proto` does not even parse a capability list without `IMAP4rev1`: either way it is refused.
        assert!(
            matches!(
                result,
                Err(ImapError::MissingCapability("IMAP4rev1") | ImapError::Protocol(_))
            ),
            "{result:?}"
        );
    }

    #[tokio::test]
    async fn credentials_with_a_control_character_never_reach_the_wire() {
        let mut bad = creds();
        bad.user = "me@gmail.com\x01auth=Bearer x".to_owned();
        let (client, log, _task) = spawn_peer(GREETING, gmail(Behavior::default()));
        let result = connect::handshake(
            Transport::Duplex(client),
            &ImapCredentials::Xoauth2(bad),
            &opts(),
            Policy::ReadOnly,
        )
        .await;
        assert!(matches!(result, Err(ImapError::Refused(_))), "{result:?}");
        assert!(lines(&log).is_empty());
    }

    #[tokio::test]
    async fn a_silent_server_is_a_timeout_at_each_step() {
        // No greeting at all.
        let (result, _log, _task) = connect_to(b"", |_, _| Reply::Silent, fast_options()).await;
        assert!(
            matches!(result, Err(ImapError::Timeout { op: "greeting" })),
            "{result:?}"
        );
        // A greeting, then silence to CAPABILITY.
        let (result, _log, _task) =
            connect_to(GREETING, |_, _| Reply::Silent, fast_options()).await;
        assert!(
            matches!(result, Err(ImapError::Timeout { op: "command" })),
            "{result:?}"
        );
        // A server that answers everything but LIST.
        let mut inner = gmail(Behavior::default());
        let (result, _log, _task) = connect_to(
            GREETING,
            move |head, rest| {
                if rest.starts_with("LIST") {
                    Reply::Silent
                } else {
                    inner(head, rest)
                }
            },
            fast_options(),
        )
        .await;
        let mut s = result.unwrap();
        assert!(matches!(
            s.list_mailboxes().await,
            Err(ImapError::Timeout { op: "command" })
        ));
        // After a failure the session refuses to talk on.
        assert!(matches!(
            s.list_mailboxes().await,
            Err(ImapError::Protocol(_))
        ));
    }

    #[tokio::test]
    async fn the_server_closing_during_the_handshake_is_a_network_error() {
        let (result, _log, _task) =
            connect_to(GREETING, |_, _| Reply::SendAndClose(Vec::new()), opts()).await;
        assert!(
            matches!(result, Err(ImapError::Network(NetError::Closed))),
            "{result:?}"
        );
    }

    #[tokio::test]
    async fn a_tagged_no_to_list_is_an_error_not_an_empty_list() {
        let mut inner = gmail(Behavior::default());
        let (result, _log, _task) = connect_to(
            GREETING,
            move |head, rest| {
                if rest.starts_with("LIST") {
                    Reply::Send(format!("{head} NO [CANNOT] nope\r\n").into_bytes())
                } else {
                    inner(head, rest)
                }
            },
            opts(),
        )
        .await;
        let mut s = result.unwrap();
        assert!(matches!(
            s.list_mailboxes().await,
            Err(ImapError::Protocol("LIST was refused"))
        ));
    }

    #[tokio::test]
    async fn hostile_names_are_dropped_and_counted_never_trusted() {
        let mut list: Vec<String> = vec!["* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n".to_owned()];
        list.push("* LIST () \"/\" \"caf\u{e9}\"\r\n".to_owned()); // raw non-ASCII
        list.push("* LIST () \"/\" \"a&ICs-b\"\r\n".to_owned()); // invisible character
        list.push("* LIST () \"/\" \"&AOk\"\r\n".to_owned()); // undecodable
        list.push("* LIST () \"/\" \"INBOX\"\r\n".to_owned()); // duplicate
        list.push("* LIST () \"/\" {5}\r\nLabel\r\n".to_owned()); // a literal name
        let behavior = Behavior {
            list,
            ..Behavior::default()
        };
        let (mut s, _log) = session(behavior).await;
        let list = s.list_mailboxes().await.unwrap();
        assert_eq!(list.dropped, 4);
        let names: Vec<&str> = list.mailboxes.iter().map(|m| m.name.display()).collect();
        assert_eq!(names, ["INBOX", "Label"]);
    }

    #[tokio::test]
    async fn more_than_ten_thousand_mailboxes_is_too_large() {
        let list: Vec<String> = (0..=10_000)
            .map(|i| format!("* LIST () \"/\" \"label{i}\"\r\n"))
            .collect();
        let behavior = Behavior {
            list,
            ..Behavior::default()
        };
        let (mut s, _log) = session(behavior).await;
        assert!(matches!(
            s.list_mailboxes().await,
            Err(ImapError::TooLarge(_))
        ));
    }

    #[tokio::test]
    async fn exactly_ten_thousand_mailboxes_parse() {
        let list: Vec<String> = (0..10_000)
            .map(|i| format!("* LIST () \"/\" \"label{i}\"\r\n"))
            .collect();
        let behavior = Behavior {
            list,
            ..Behavior::default()
        };
        let (mut s, _log) = session(behavior).await;
        let list = s.list_mailboxes().await.unwrap();
        assert_eq!(list.mailboxes.len(), 10_000);
    }

    #[tokio::test]
    async fn an_endless_line_and_a_giant_literal_are_too_large() {
        let mut huge = String::from("* LIST () \"/\" \"");
        huge.push_str(&"x".repeat(300 * 1024));
        huge.push_str("\"\r\n");
        let behavior = Behavior {
            list: vec![huge],
            ..Behavior::default()
        };
        let (mut s, _log) = session(behavior).await;
        assert!(matches!(
            s.list_mailboxes().await,
            Err(ImapError::TooLarge("response line"))
        ));

        let behavior = Behavior {
            list: vec!["* LIST () \"/\" {2000000}\r\n".to_owned()],
            ..Behavior::default()
        };
        let (mut s, _log) = session(behavior).await;
        assert!(matches!(
            s.list_mailboxes().await,
            Err(ImapError::TooLarge("literal"))
        ));
    }

    #[tokio::test]
    async fn examine_clamps_every_counter() {
        for (examine, why) in [
            (
                "* 50000001 EXISTS\r\n* OK [UIDVALIDITY 7] ok\r\n* OK [UIDNEXT 13] ok\r\n",
                "EXISTS out of range",
            ),
            (
                "* 1 EXISTS\r\n* OK [UIDVALIDITY 0] ok\r\n* OK [UIDNEXT 13] ok\r\n",
                "UIDVALIDITY missing or zero",
            ),
            (
                "* 1 EXISTS\r\n* OK [UIDNEXT 13] ok\r\n",
                "UIDVALIDITY missing or zero",
            ),
            (
                "* 1 EXISTS\r\n* OK [UIDVALIDITY 7] ok\r\n* OK [UIDNEXT 0] ok\r\n",
                "UIDNEXT missing or zero",
            ),
            (
                "* 1 EXISTS\r\n* OK [UIDVALIDITY 7] ok\r\n* OK [UIDNEXT 2] ok\r\n* OK [HIGHESTMODSEQ 9007199254740992] ok\r\n",
                "HIGHESTMODSEQ out of range",
            ),
        ] {
            let behavior = Behavior {
                examine: examine.to_owned(),
                ..Behavior::default()
            };
            let (mut s, _log) = session(behavior).await;
            let list = s.list_mailboxes().await.unwrap();
            let inbox = list.resolve("INBOX").unwrap();
            match s.examine(inbox).await {
                Err(ImapError::Protocol(got)) => assert_eq!(got, why),
                other => panic!("{why}: {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn the_edges_of_the_clamps_are_accepted() {
        let behavior = Behavior {
            examine: "* 50000000 EXISTS\r\n* 0 RECENT\r\n* OK [UIDVALIDITY 4294967295] ok\r\n* OK [UIDNEXT 4294967295] ok\r\n* OK [HIGHESTMODSEQ 9007199254740991] ok\r\n".to_owned(),
            ..Behavior::default()
        };
        let (mut s, _log) = session(behavior).await;
        let list = s.list_mailboxes().await.unwrap();
        let status = s.examine(list.resolve("INBOX").unwrap()).await.unwrap();
        assert_eq!(status.exists, 50_000_000);
        assert_eq!(status.highest_modseq, Some((1 << 53) - 1));
    }

    #[tokio::test]
    async fn a_missing_highestmodseq_falls_back_to_status() {
        let behavior = Behavior {
            examine:
                "* 3 EXISTS\r\n* 0 RECENT\r\n* OK [UIDVALIDITY 7] ok\r\n* OK [UIDNEXT 4] ok\r\n"
                    .to_owned(),
            status_modseq: Some(321),
            ..Behavior::default()
        };
        let (mut s, log) = session(behavior).await;
        let list = s.list_mailboxes().await.unwrap();
        let status = s.examine(list.resolve("INBOX").unwrap()).await.unwrap();
        assert_eq!(status.highest_modseq, Some(321));
        let last = lines(&log).pop().unwrap();
        assert!(last.ends_with("STATUS \"INBOX\" (HIGHESTMODSEQ)"), "{last}");
        // A server that answers STATUS without the item leaves it absent.
        let behavior = Behavior {
            examine: "* 3 EXISTS\r\n* OK [UIDVALIDITY 7] ok\r\n* OK [UIDNEXT 4] ok\r\n".to_owned(),
            status_modseq: None,
            ..Behavior::default()
        };
        let (mut s, _log) = session(behavior).await;
        let list = s.list_mailboxes().await.unwrap();
        let status = s.examine(list.resolve("INBOX").unwrap()).await.unwrap();
        assert_eq!(status.highest_modseq, None);
    }

    #[tokio::test]
    async fn a_modseq_above_two_to_the_53_from_status_is_refused() {
        let behavior = Behavior {
            examine: "* 3 EXISTS\r\n* OK [UIDVALIDITY 7] ok\r\n* OK [UIDNEXT 4] ok\r\n".to_owned(),
            status_modseq: Some(u64::MAX),
            ..Behavior::default()
        };
        let (mut s, _log) = session(behavior).await;
        let list = s.list_mailboxes().await.unwrap();
        assert!(matches!(
            s.examine(list.resolve("INBOX").unwrap()).await,
            Err(ImapError::Protocol("HIGHESTMODSEQ out of range"))
        ));
    }

    #[tokio::test]
    async fn read_only_comes_from_the_server_answer() {
        let behavior = Behavior {
            read_only: false,
            ..Behavior::default()
        };
        let (mut s, _log) = session(behavior).await;
        let list = s.list_mailboxes().await.unwrap();
        let status = s.examine(list.resolve("INBOX").unwrap()).await.unwrap();
        assert!(!status.read_only);
    }

    #[tokio::test]
    async fn a_tagged_no_to_examine_is_no_and_the_session_stays_usable() {
        let mut inner = gmail(Behavior::default());
        let (result, _log, _task) = connect_to(
            GREETING,
            move |head, rest| {
                if rest.starts_with("EXAMINE \"Gone\"") {
                    Reply::Send(format!("{head} NO [NONEXISTENT] Unknown Mailbox\r\n").into_bytes())
                } else {
                    inner(head, rest)
                }
            },
            opts(),
        )
        .await;
        let mut s = result.unwrap();
        let mut list = s.list_mailboxes().await.unwrap();
        let mut ghost = list.mailboxes[0].clone();
        ghost.name = crate::mailbox::MailboxName::from_wire("Gone").unwrap();
        assert!(matches!(s.examine(&ghost).await, Err(ImapError::No)));
        // A clean NO does not poison the connection.
        let inbox = list.mailboxes.remove(0);
        assert!(s.examine(&inbox).await.is_ok());
    }

    #[tokio::test]
    async fn a_connection_cut_before_the_tagged_answer_is_not_a_result() {
        let mut inner = gmail(Behavior::default());
        let (result, _log, _task) = connect_to(
            GREETING,
            move |head, rest| {
                if rest.starts_with("EXAMINE") {
                    // Every counter arrives, the tagged OK never does.
                    Reply::SendAndClose(
                        b"* 5 EXISTS\r\n* OK [UIDVALIDITY 7] ok\r\n* OK [UIDNEXT 9] ok\r\n* OK [HIGHESTMODSEQ 3] ok\r\n".to_vec(),
                    )
                } else {
                    inner(head, rest)
                }
            },
            opts(),
        )
        .await;
        let mut s = result.unwrap();
        let list = s.list_mailboxes().await.unwrap();
        let inbox = list.resolve("INBOX").unwrap();
        assert!(matches!(
            s.examine(inbox).await,
            Err(ImapError::Network(NetError::Closed))
        ));
    }

    #[tokio::test]
    async fn unsolicited_responses_are_drained_and_do_not_stall() {
        // 500 unsolicited lines around a command: the channel of `async-imap` holds 100.
        let mut inner = gmail(Behavior::default());
        let (result, _log, _task) = connect_to(
            GREETING,
            move |head, rest| {
                if rest.starts_with("EXAMINE") {
                    let noise: String = (0..500)
                        .map(|i| format!("* {i} EXISTS\r\n* 1 RECENT\r\n"))
                        .collect();
                    let Reply::Send(bytes) = inner(head, rest) else {
                        return Reply::Silent;
                    };
                    let mut out = noise.into_bytes();
                    // The 500th EXISTS is the real one: 12 is sent by the default script after the noise.
                    out.extend(bytes);
                    Reply::Send(out)
                } else {
                    inner(head, rest)
                }
            },
            opts(),
        )
        .await;
        let mut s = result.unwrap();
        let list = s.list_mailboxes().await.unwrap();
        let status = s.examine(list.resolve("INBOX").unwrap()).await.unwrap();
        assert_eq!(status.exists, 12);
        s.logout().await.unwrap();
    }

    #[tokio::test]
    async fn a_hostile_capability_list_is_bounded() {
        let many: Vec<String> = (0..500).map(|i| format!("X-CAP-{i}")).collect();
        let long = "Z".repeat(100);
        let caps = format!("IMAP4rev1 AUTH=XOAUTH2 {} {long}", many.join(" "));
        let leaked: &'static str = Box::leak(caps.into_boxed_str());
        let behavior = Behavior {
            caps_before: leaked,
            ..Behavior::default()
        };
        let (s, _log) = session(behavior).await;
        assert!(s.capabilities().as_slice().len() <= 128);
        assert!(s.capabilities().as_slice().iter().all(|c| c.len() <= 64));
    }

    #[tokio::test]
    async fn the_connection_options_are_honoured() {
        let tiny = ConnectOptions {
            timeouts: Timeouts::default(),
            limits: Limits {
                max_line: 64,
                max_literal: 64,
                max_response: 128,
                max_mailboxes: 3,
            },
        };
        let (result, _log, _task) = connect_to(GREETING, gmail(Behavior::default()), tiny).await;
        // The post-auth capability line is longer than 64 bytes.
        assert!(matches!(result, Err(ImapError::TooLarge(_))), "{result:?}");
        let _ = TlsKind::Other;
    }

    // ---- scan mode (spec 04 section 5.2) ----

    /// One response of the scan, in Gmail's shape, with a 9-byte header.
    fn fetch_response(uid: u32) -> String {
        format!(
            "* {uid} FETCH (UID {uid} RFC822.SIZE 10 FLAGS (\\Seen) X-GM-LABELS (\\Inbox) BODY[HEADER.FIELDS (FROM TO DATE)] {{9}}\r\nFrom: a\r\n)\r\n"
        )
    }

    /// A Gmail-like peer that also answers `NOOP` and the scan's `UID FETCH`. `fragment` is appended to the
    /// answer of `EXAMINE` after its tagged line (an unsolicited response cut in two reads); `throttle_first`
    /// answers the first FETCH with `NO [THROTTLED]`.
    fn scan_peer(
        fragment: &'static str,
        noop_prefix: &'static str,
        throttle_first: bool,
    ) -> impl FnMut(&str, &str) -> Reply + Send + 'static {
        let mut inner = gmail(Behavior::default());
        let mut throttled = !throttle_first;
        move |tag, rest| {
            if rest == "NOOP" {
                return Reply::Send(format!("{noop_prefix}{tag} OK Success\r\n").into_bytes());
            }
            if rest.starts_with("UID FETCH ") {
                if !throttled {
                    throttled = true;
                    return Reply::Send(format!("{tag} NO [THROTTLED] slow down\r\n").into_bytes());
                }
                let mut out = String::new();
                for uid in [3, 4, 5] {
                    out.push_str(&fetch_response(uid));
                }
                out.push_str(&format!("{tag} OK Success\r\n"));
                return Reply::Send(out.into_bytes());
            }
            match inner(tag, rest) {
                Reply::Send(mut bytes) if rest.starts_with("EXAMINE ") => {
                    bytes.extend_from_slice(fragment.as_bytes());
                    Reply::Send(bytes)
                }
                other => other,
            }
        }
    }

    async fn scan_session(
        fragment: &'static str,
        noop_prefix: &'static str,
        throttle_first: bool,
    ) -> (ReadOnlySession, crate::testing::Log) {
        let (result, log, _task) = connect_to(
            GREETING,
            scan_peer(fragment, noop_prefix, throttle_first),
            opts(),
        )
        .await;
        let mut s = result.expect("connect");
        let list = s.list_mailboxes().await.unwrap();
        let all = list.find_special(SpecialUse::All).unwrap().clone();
        s.examine(&all).await.unwrap();
        (s, log)
    }

    fn range(lo: u32, hi: u32) -> UidRange {
        UidRange::new(lo, hi).unwrap()
    }

    #[tokio::test]
    async fn the_first_fetch_resynchronizes_after_an_unsolicited_line_split_across_examine() {
        // The first half of `* 13 EXISTS` is read with the EXAMINE answer, the second half comes with the NOOP.
        let (mut s, log) = scan_session("* 13 EX", "ISTS\r\n", false).await;
        let mut uids = Vec::new();
        let summary = s
            .uid_fetch_headers(range(1, 10), |m| {
                uids.push(m.uid);
                ControlFlow::Continue(())
            })
            .await
            .unwrap();
        assert_eq!(uids, [3, 4, 5]);
        assert_eq!((summary.accepted, summary.skipped), (3, 0));
        assert!(summary.bytes > 100);
        // A second command goes straight through, and so does LOGOUT.
        let again = s
            .uid_fetch_headers(range(1, 10), |_| ControlFlow::Continue(()))
            .await
            .unwrap();
        assert_eq!(again.accepted, 3);
        s.logout().await.unwrap();
        let sent: Vec<String> = lines(&log)
            .into_iter()
            .skip_while(|l| !l.contains("EXAMINE"))
            .map(|l| l.split_once(' ').map(|(_, r)| r.to_owned()).unwrap_or(l))
            .collect();
        assert_eq!(sent.len(), 5, "{sent:?}");
        assert!(sent[0].starts_with("EXAMINE "));
        assert_eq!(sent[1], "NOOP");
        assert!(sent[2].starts_with("UID FETCH 1:10 (UID RFC822.SIZE"));
        assert_eq!(sent[2], sent[3]);
        assert_eq!(sent[4], "LOGOUT");
    }

    #[tokio::test]
    async fn refresh_view_is_one_noop_in_framed_mode_and_one_per_call_in_raw_mode() {
        let (mut s, log) = scan_session("", "", false).await;
        s.refresh_view().await.unwrap();
        // Raw mode now: each call is one more `NOOP`, and a fetch still works after them.
        s.refresh_view().await.unwrap();
        s.refresh_view().await.unwrap();
        let mut uids = Vec::new();
        s.uid_fetch_headers(range(1, 10), |m| {
            uids.push(m.uid);
            ControlFlow::Continue(())
        })
        .await
        .unwrap();
        assert_eq!(uids, [3, 4, 5]);
        s.logout().await.unwrap();
        let sent: Vec<String> = lines(&log)
            .into_iter()
            .skip_while(|l| !l.contains("EXAMINE"))
            .map(|l| l.split_once(' ').map(|(_, r)| r.to_owned()).unwrap_or(l))
            .collect();
        let noops = sent.iter().filter(|l| l.as_str() == "NOOP").count();
        assert_eq!(noops, 3, "{sent:?}");
        assert!(sent.iter().all(|l| !l.contains("SELECT")));
    }

    #[tokio::test]
    async fn a_noop_answer_with_many_expunge_lines_is_streamed_and_dropped() {
        // 20,000 `* n EXPUNGE` lines (what a 20,000-message move leaves a stale session to be told).
        let lines: String = (1..=20_000u32)
            .map(|n| format!("* {n} EXPUNGE\r\n"))
            .collect();
        let prefix: &'static str = Box::leak(lines.into_boxed_str());
        let (mut s, _log) = scan_session("", prefix, false).await;
        let bytes = s.refresh_view().await.unwrap();
        assert!(bytes > 100_000, "{bytes}");
        // The session is still in step: a fetch right after reads its own answer.
        let mut uids = Vec::new();
        s.uid_fetch_headers(range(1, 10), |m| {
            uids.push(m.uid);
            ControlFlow::Continue(())
        })
        .await
        .unwrap();
        assert_eq!(uids, [3, 4, 5]);
    }

    #[tokio::test]
    async fn a_refused_noop_breaks_the_session_and_a_throttled_one_does_not() {
        let mut inner = gmail(Behavior::default());
        let mut noops = 0u32;
        let peer = move |tag: &str, rest: &str| {
            if rest == "NOOP" {
                noops += 1;
                // The first NOOP (the switch to raw mode) is fine; the second is throttled, the third refused.
                return Reply::Send(
                    match noops {
                        1 => format!("{tag} OK Success\r\n"),
                        2 => format!("{tag} NO [THROTTLED] slow down\r\n"),
                        _ => format!("{tag} BAD no\r\n"),
                    }
                    .into_bytes(),
                );
            }
            inner(tag, rest)
        };
        let (result, _log, _task) = connect_to(GREETING, peer, opts()).await;
        let mut s = result.expect("connect");
        let list = s.list_mailboxes().await.unwrap();
        let all = list.find_special(SpecialUse::All).unwrap().clone();
        s.examine(&all).await.unwrap();
        s.refresh_view().await.unwrap();
        assert!(matches!(s.refresh_view().await, Err(ImapError::Throttled)));
        assert!(s.refresh_view().await.is_err(), "the third is refused");
        assert!(s.refresh_view().await.is_err(), "and the session is broken");
    }

    #[tokio::test]
    async fn scan_mode_refuses_the_framed_commands() {
        let (mut s, _log) = scan_session("", "", false).await;
        s.uid_fetch_headers(range(1, 10), |_| ControlFlow::Continue(()))
            .await
            .unwrap();
        let list = s.list_mailboxes().await;
        assert!(
            matches!(list, Err(ImapError::Protocol("session in scan mode"))),
            "{list:?}"
        );
    }

    #[tokio::test]
    async fn a_throttled_fetch_is_a_typed_error_and_the_session_stays_usable() {
        let (mut s, _log) = scan_session("", "", true).await;
        let first = s
            .uid_fetch_headers(range(1, 10), |_| ControlFlow::Continue(()))
            .await;
        assert!(matches!(first, Err(ImapError::Throttled)), "{first:?}");
        let second = s
            .uid_fetch_headers(range(1, 10), |_| ControlFlow::Continue(()))
            .await
            .unwrap();
        assert_eq!(second.accepted, 3);
    }

    #[tokio::test]
    async fn break_returns_the_counts_and_breaks_the_session() {
        let (mut s, _log) = scan_session("", "", false).await;
        let summary = s
            .uid_fetch_headers(range(1, 10), |_| ControlFlow::Break(()))
            .await
            .unwrap();
        assert_eq!(summary.accepted, 1);
        let next = s
            .uid_fetch_headers(range(1, 10), |_| ControlFlow::Continue(()))
            .await;
        assert!(
            matches!(next, Err(ImapError::Protocol("the session failed earlier"))),
            "{next:?}"
        );
    }

    // ---- scan mode, step 5: the changes read and the windowed search (spec 05 section 6.2) ----

    /// How the sync peer answers one command.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Answer {
        Normal,
        Throttled,
        Refused,
        /// A `* SEARCH` list that is not ascending.
        Unsorted,
    }

    /// A peer that answers `NOOP`, the header fetch, the changes fetch and the search. `answers` is consumed one
    /// per scan-mode command (a command past the end is answered normally).
    fn sync_peer(answers: Vec<Answer>) -> impl FnMut(&str, &str) -> Reply + Send + 'static {
        let mut inner = gmail(Behavior::default());
        let mut answers = answers.into_iter();
        move |tag, rest| {
            if rest == "NOOP" {
                return Reply::Send(format!("{tag} OK Success\r\n").into_bytes());
            }
            let is_header_fetch = rest.starts_with("UID FETCH ") && !rest.contains("CHANGEDSINCE");
            let is_changes = rest.starts_with("UID FETCH ") && rest.contains("CHANGEDSINCE");
            let is_search = rest.starts_with("UID SEARCH ");
            if !(is_header_fetch || is_changes || is_search) {
                return inner(tag, rest);
            }
            let answer = answers.next().unwrap_or(Answer::Normal);
            match answer {
                Answer::Throttled => {
                    return Reply::Send(format!("{tag} NO [THROTTLED] slow down\r\n").into_bytes());
                }
                Answer::Refused => {
                    return Reply::Send(format!("{tag} NO [CANNOT] nope\r\n").into_bytes());
                }
                Answer::Normal | Answer::Unsorted => {}
            }
            let mut out = String::new();
            if is_header_fetch {
                // An unsolicited flags update between two messages: data for another command, noise here.
                out.push_str(&fetch_response(3));
                out.push_str("* 9 FETCH (UID 4 FLAGS (\\Seen) MODSEQ (950))\r\n");
                out.push_str(&fetch_response(5));
            } else if is_changes {
                out.push_str(
                    "* 1 FETCH (UID 4 FLAGS (\\Seen) X-GM-LABELS (\\Inbox) MODSEQ (901))\r\n",
                );
                out.push_str("* 2 FETCH (UID 4 FLAGS () MODSEQ (902))\r\n");
                out.push_str("* 3 FETCH (UID 7 X-GM-LABELS () MODSEQ (903))\r\n");
            } else if answer == Answer::Unsorted {
                out.push_str("* SEARCH 9 4\r\n");
            } else {
                out.push_str("* SEARCH 3 4 9\r\n");
            }
            out.push_str(&format!("{tag} OK Success\r\n"));
            Reply::Send(out.into_bytes())
        }
    }

    async fn sync_session(answers: Vec<Answer>) -> (ReadOnlySession, crate::testing::Log) {
        let (result, log, _task) = connect_to(GREETING, sync_peer(answers), opts()).await;
        let mut s = result.expect("connect");
        let list = s.list_mailboxes().await.unwrap();
        let all = list.find_special(SpecialUse::All).unwrap().clone();
        s.examine(&all).await.unwrap();
        (s, log)
    }

    /// What the callback of a changes read saw.
    type Changes = Vec<(u32, Option<u8>, Option<usize>, Option<u64>)>;

    async fn changes_of(
        s: &mut ReadOnlySession,
        window: UidRange,
        since: u64,
    ) -> (Changes, Result<FetchSummary, ImapError>) {
        let mut seen = Changes::new();
        let result = s
            .uid_fetch_changes(window, since, |c| {
                seen.push((
                    c.uid,
                    c.flags.map(|f| f.bits()),
                    c.labels.map(<[_]>::len),
                    c.modseq,
                ));
                ControlFlow::Continue(())
            })
            .await;
        (seen, result)
    }

    #[tokio::test]
    async fn changes_search_and_headers_share_one_connection() {
        let (mut s, log) = sync_session(vec![]).await;
        let (seen, result) = changes_of(&mut s, range(1, 100), 900).await;
        assert_eq!(
            seen,
            [
                (4, Some(1), Some(1), Some(901)),
                (4, Some(0), None, Some(902)),
                (7, None, Some(0), Some(903)),
            ]
        );
        let summary = result.unwrap();
        assert_eq!((summary.accepted, summary.skipped), (3, 0));
        assert!(summary.bytes > 100);
        let mut out = vec![1, 2, 3];
        let found = s.uid_search_range(range(1, 20), &mut out).await.unwrap();
        assert_eq!(out, [3, 4, 9]);
        assert_eq!((found.uids, found.lines), (3, 1));
        let mut uids = Vec::new();
        let headers = s
            .uid_fetch_headers(range(1, 10), |m| {
                uids.push(m.uid);
                ControlFlow::Continue(())
            })
            .await
            .unwrap();
        // The flags-only update inside the window is skipped, not a message of size 0.
        assert_eq!(uids, [3, 5]);
        assert_eq!((headers.accepted, headers.skipped), (2, 1));
        s.logout().await.unwrap();
        let sent: Vec<String> = lines(&log)
            .into_iter()
            .skip_while(|l| !l.contains("EXAMINE"))
            .map(|l| l.split_once(' ').map(|(_, r)| r.to_owned()).unwrap_or(l))
            .collect();
        assert_eq!(sent.len(), 6, "{sent:?}");
        assert_eq!(sent[1], "NOOP", "the switch to raw mode happens once");
        assert_eq!(
            sent[2],
            "UID FETCH 1:100 (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 900)"
        );
        assert_eq!(sent[3], "UID SEARCH UID 1:20");
        assert!(sent[4].starts_with("UID FETCH 1:10 (UID RFC822.SIZE"));
        assert_eq!(sent[5], "LOGOUT");
    }

    #[tokio::test]
    async fn a_search_first_switches_to_raw_mode_too() {
        let (mut s, log) = sync_session(vec![]).await;
        let mut out = Vec::new();
        s.uid_search_range(range(1, 20), &mut out).await.unwrap();
        let list = s.list_mailboxes().await;
        assert!(
            matches!(list, Err(ImapError::Protocol("session in scan mode"))),
            "{list:?}"
        );
        let sent = lines(&log);
        assert!(sent.iter().any(|l| l.ends_with("NOOP")));
    }

    #[tokio::test]
    async fn a_bad_since_and_a_wide_search_window_send_nothing_and_keep_the_session() {
        let (mut s, log) = sync_session(vec![]).await;
        let before = lines(&log).len();
        for since in [0, MAX_HIGHEST_MODSEQ + 1, u64::MAX] {
            let (seen, result) = changes_of(&mut s, range(1, 10), since).await;
            assert!(seen.is_empty());
            assert!(
                matches!(result, Err(ImapError::Protocol("bad modseq"))),
                "{result:?}"
            );
        }
        let mut out = Vec::new();
        let wide = s
            .uid_search_range(range(1, SEARCH_WINDOW_UIDS + 1), &mut out)
            .await;
        assert!(
            matches!(wide, Err(ImapError::Protocol("SEARCH window"))),
            "{wide:?}"
        );
        assert_eq!(lines(&log).len(), before, "nothing was sent");
        assert!(
            s.uid_search_range(range(1, SEARCH_WINDOW_UIDS), &mut out)
                .await
                .is_ok()
        );
        let (_, result) = changes_of(&mut s, range(1, 10), MAX_HIGHEST_MODSEQ).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn throttled_and_refused_commands_leave_the_session_usable() {
        let (mut s, _log) = sync_session(vec![
            Answer::Throttled,
            Answer::Refused,
            Answer::Throttled,
            Answer::Refused,
        ])
        .await;
        let (_, result) = changes_of(&mut s, range(1, 10), 5).await;
        assert!(matches!(result, Err(ImapError::Throttled)), "{result:?}");
        let (_, result) = changes_of(&mut s, range(1, 10), 5).await;
        assert!(
            matches!(result, Err(ImapError::Protocol("FETCH refused"))),
            "{result:?}"
        );
        let mut out = Vec::new();
        let result = s.uid_search_range(range(1, 20), &mut out).await;
        assert!(matches!(result, Err(ImapError::Throttled)), "{result:?}");
        let result = s.uid_search_range(range(1, 20), &mut out).await;
        assert!(
            matches!(result, Err(ImapError::Protocol("SEARCH refused"))),
            "{result:?}"
        );
        s.uid_search_range(range(1, 20), &mut out).await.unwrap();
        assert_eq!(out, [3, 4, 9]);
    }

    #[tokio::test]
    async fn a_malformed_search_answer_breaks_the_session() {
        let (mut s, _log) = sync_session(vec![Answer::Unsorted]).await;
        let mut out = Vec::new();
        let result = s.uid_search_range(range(1, 20), &mut out).await;
        assert!(
            matches!(result, Err(ImapError::Protocol("SEARCH response"))),
            "{result:?}"
        );
        let next = s.uid_search_range(range(1, 20), &mut out).await;
        assert!(
            matches!(next, Err(ImapError::Protocol("the session failed earlier"))),
            "{next:?}"
        );
    }

    #[tokio::test]
    async fn break_in_a_changes_read_breaks_the_session() {
        let (mut s, _log) = sync_session(vec![]).await;
        let summary = s
            .uid_fetch_changes(range(1, 100), 900, |_| ControlFlow::Break(()))
            .await
            .unwrap();
        assert_eq!(summary.accepted, 1);
        let (_, next) = changes_of(&mut s, range(1, 100), 900).await;
        assert!(
            matches!(next, Err(ImapError::Protocol("the session failed earlier"))),
            "{next:?}"
        );
    }
}
