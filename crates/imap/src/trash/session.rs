//! `TrashMoveSession`: the write-capable connection of step 7 (spec `docs/specs/07-trash.md` D3, D16 and
//! sections 6.2 and 6.4). It has no method that takes a command string, no `fetch` and no `examine`.
//!
//! The connection runs under `Policy::TrashMove`: its guard releases only the closed grammar of
//! `command.rs`. The order is fixed by the guard as well as by the methods: [`TrashMoveSession::arm`] (capability
//! check, `LIST`, scope), [`TrashMoveSession::select_all`] (once), then [`TrashMoveSession::uid_move_to_trash`] any
//! number of times, then [`TrashMoveSession::logout`]. Outcomes are never read from the answer of a move: the
//! caller observes them on a read-only connection (spec 07 D8).
//!
//! `TrashMoveSession` is constructed only by `engine/src/trash/mover.rs` (a source scan of `make check-net`).

use std::ops::Range;
use std::sync::Arc;

use whosmailing_net::{ClientConfig, Endpoint};

use super::authorization::MoveAuthorization;
use super::command::TrashMoveCommand;
use super::response::{MoveOutcome, SelectedAll};
use super::scope::{TrashMoveScope, TrashTargets};
use crate::capability::Capabilities;
use crate::connect;
use crate::error::ImapError;
use crate::mailbox::SpecialUse;
use crate::options::{ConnectOptions, ImapCredentials};
use crate::session::ReadOnlySession;
use crate::wire::Policy;

/// The capability a Trash move run needs before any write connection does anything (spec 07 D4).
const MOVE_CAPABILITY: &str = "MOVE";

/// A connection that may write exactly two lines: `SELECT` of the armed `\All` and `UID MOVE` to the armed `\Trash`.
#[derive(Debug)]
pub struct TrashMoveSession {
    /// The authenticated connection; its guard policy is `TrashMove`. Private: nothing outside this file can
    /// reach the read-only methods of the inner session through it.
    inner: ReadOnlySession,
    /// The armed names, once `arm` succeeded.
    scope: Option<TrashMoveScope>,
    /// Whether the one `SELECT` was sent (a retry would be refused by the guard anyway).
    select_sent: bool,
    /// What the `SELECT` answered.
    selected: Option<SelectedAll>,
}

impl TrashMoveSession {
    /// Connects over implicit TLS with the trash move policy (same handshake as `ReadOnlySession::connect`, but the
    /// guard is the Trash move's, so no `ENABLE` is sent).
    ///
    /// Input: the endpoint, the TLS configuration, the credentials and the options. Errors as
    /// `ReadOnlySession::connect`.
    pub async fn connect(
        endpoint: &Endpoint,
        tls: Arc<ClientConfig>,
        creds: &ImapCredentials,
        opts: &ConnectOptions,
    ) -> Result<TrashMoveSession, ImapError> {
        let transport = connect::open_transport(endpoint, tls, opts).await?;
        let inner = connect::handshake(transport, creds, opts, Policy::TrashMove).await?;
        Ok(TrashMoveSession {
            inner,
            scope: None,
            select_sent: false,
            selected: None,
        })
    }

    /// The capabilities advertised after authentication.
    pub fn capabilities(&self) -> &Capabilities {
        self.inner.capabilities()
    }

    /// Checks the `MOVE` capability, runs `LIST "" "*"`, and installs the guard scope from the unique selectable
    /// `\All` and the unique selectable `\Trash`. Once per session; until it succeeds the guard refuses both write
    /// lines. Nothing is written.
    ///
    /// Errors: `MissingCapability("MOVE")` (checked first), `MissingMailbox`, `AmbiguousMailbox`, `Protocol`
    /// (also when called twice), `Timeout`, `Network`, `TooLarge`.
    pub async fn arm(&mut self) -> Result<TrashTargets, ImapError> {
        if self.scope.is_some() {
            return Err(ImapError::Protocol("the session is already armed"));
        }
        if !self.inner.capabilities().contains(MOVE_CAPABILITY) {
            return Err(ImapError::MissingCapability(MOVE_CAPABILITY));
        }
        let list = self.inner.list_mailboxes().await?;
        let scope = TrashMoveScope::from_list(&list)?;
        self.inner
            .wire()
            .arm(scope.clone())
            .map_err(|_| ImapError::Protocol("the session is already armed"))?;
        self.scope = Some(scope);
        Ok(TrashTargets {
            all_role: SpecialUse::All,
            trash_role: SpecialUse::Trash,
        })
    }

    /// `SELECT "<armed All>"`. Returns `UIDVALIDITY`, `EXISTS` and whether the answer said `[READ-WRITE]`. Once per
    /// session.
    ///
    /// Errors: `Protocol` (not armed, called twice, an answer without `UIDVALIDITY` or `EXISTS`, a counter out of
    /// range), `No` (tagged `NO`), `Throttled`, `AuthRejected`, `ServerBye`, `Timeout`, `TooLarge`, `Network`.
    pub async fn select_all(&mut self) -> Result<SelectedAll, ImapError> {
        let scope = self
            .scope
            .as_ref()
            .ok_or(ImapError::Protocol("the session is not armed"))?;
        if self.select_sent {
            return Err(ImapError::Protocol("the mailbox was already selected"));
        }
        self.select_sent = true;
        let command = TrashMoveCommand::SelectAll {
            mailbox: scope.all().to_owned(),
        };
        let selected = self
            .inner
            .run_select_line(|tag| command.encode(tag))
            .await?;
        self.selected = Some(selected);
        Ok(selected)
    }

    /// `UID MOVE <slice of auth.uids()> "<armed Trash>"`. `range` indexes `auth.uids()`, at most 500 long.
    ///
    /// Nothing is sent when the `UIDVALIDITY` of the authorization differs from the one `SELECT` answered, when the
    /// mailbox was not opened read-write, or when the range is empty, reaches past the list or is longer than 500.
    ///
    /// Errors: `UidValidityChanged`, `Protocol` (no `SELECT` yet, a bad range, `[READ-WRITE]` missing, more
    /// `EXPUNGE` lines than UIDs, a `COPYUID` source outside the set sent, past 1,000 `EXPUNGE` lines), `Throttled`,
    /// `MoveRefused` (tagged `NO` or `BAD`), `ServerBye`, `Timeout` (120 s in all, the command timeout of silence),
    /// `TooLarge`, `Network`. After `Throttled` the connection is usable; after any other error it is broken and the
    /// outcome of the command is unknown (D8).
    pub async fn uid_move_to_trash(
        &mut self,
        auth: &MoveAuthorization,
        range: Range<usize>,
    ) -> Result<MoveOutcome, ImapError> {
        let selected = self
            .selected
            .ok_or(ImapError::Protocol("no mailbox is selected"))?;
        let scope = self
            .scope
            .as_ref()
            .ok_or(ImapError::Protocol("the session is not armed"))?;
        if auth.uidvalidity() != selected.uidvalidity {
            return Err(ImapError::UidValidityChanged);
        }
        if !selected.read_write {
            return Err(ImapError::Protocol("the mailbox was not opened read-write"));
        }
        let set = auth.set_for(range)?;
        let command = TrashMoveCommand::UidMove {
            set: set.clone(),
            mailbox: scope.trash().to_owned(),
        };
        self.inner
            .run_move_line(|tag| command.encode(tag), set)
            .await
    }

    /// Plaintext bytes read so far on this connection.
    pub fn bytes_received(&self) -> u64 {
        self.inner.bytes_received()
    }

    /// `LOGOUT` and close. Errors: `Timeout`, `Network` (the server dropped the connection before answering).
    pub async fn logout(self) -> Result<(), ImapError> {
        self.inner.logout().await
    }
}
