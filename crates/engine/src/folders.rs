//! IMAP access for one account: the connection through the credential seam, and `folders`.
//!
//! Each call opens one connection, works, and logs out (spec 03 section 7). The credentials and the rule about a
//! refusal belong to `credentials.rs` (spec 09): an OAuth account is tried **once** more with a fresh token, an
//! app-password account is never tried twice; any other failure is reported, not hidden.

use whosmailing_auth::AccountEmail;
use whosmailing_bridge::FolderList;
use whosmailing_imap::{ConnectOptions, Limits, ReadOnlySession, SpecialUse};

use crate::Shared;
use crate::accounts::AccountRef;
use crate::error::EngineError;
use crate::view::folder_list;

/// Which mailbox to examine: a listed display name or a role (works in any language).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MailboxTarget {
    /// A name the user typed, resolved against the `LIST` result (`MailboxList::resolve`).
    Name(String),
    /// A SPECIAL-USE role.
    Special(SpecialUse),
}

impl Shared {
    /// The connection options of a scan: the engine's, with the silence allowed per command lowered to the scan's
    /// `ScanTimeouts::idle` when that is shorter.
    pub(crate) fn scan_imap_options(&self, idle: std::time::Duration) -> ConnectOptions {
        let mut opts = self.imap_options();
        opts.timeouts.command = opts.timeouts.command.min(idle);
        opts
    }

    /// The connection options of this engine: its time budgets and the default size bounds.
    pub(crate) fn imap_options(&self) -> ConnectOptions {
        ConnectOptions {
            timeouts: self.config.timeouts,
            limits: Limits::default(),
        }
    }

    /// Connects and authenticates as `email` through the credential seam.
    ///
    /// Errors: `Auth(..)` (no usable refresh token, network), `Imap(AuthRejected)` after the one OAuth retry,
    /// `AppPasswordRejected` for an app password, `Imap(..)` otherwise.
    pub(crate) async fn connect_imap(
        &self,
        email: &AccountEmail,
    ) -> Result<ReadOnlySession, EngineError> {
        self.connect_imap_with(email, self.imap_options()).await
    }

    /// [`Shared::connect_imap`] with explicit connection options (the scan passes its own idle budget).
    pub(crate) async fn connect_imap_with(
        &self,
        email: &AccountEmail,
        opts: ConnectOptions,
    ) -> Result<ReadOnlySession, EngineError> {
        let (endpoint, tls) = (self.config.endpoints.imap(), self.config.endpoints.tls());
        self.authenticate(email, |creds| {
            let tls = std::sync::Arc::clone(&tls);
            async move { ReadOnlySession::connect(endpoint, tls, &creds, &opts).await }
        })
        .await
    }

    /// `LIST` of one account: every mailbox with its role, the roles Gmail hides, the server capabilities.
    ///
    /// Errors: `AccountNotFound`, `InvalidEmail`, `Auth(..)`, `Imap(..)`, `Store(..)`.
    pub(crate) async fn folders(&self, account: AccountRef) -> Result<FolderList, EngineError> {
        let account = self.resolve_account(account).await?;
        let mut session = self.connect_imap(&account.email).await?;
        let listed = session.list_mailboxes().await;
        let capabilities = session.capabilities().clone();
        // A failed logout changes nothing for the caller: the answer is already in hand.
        let _ = session.logout().await;
        Ok(folder_list(&listed?, &capabilities))
    }
}
