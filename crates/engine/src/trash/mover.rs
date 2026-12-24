//! The write connection of a Trash move run (spec 07 section 8.3 step 3, D3, D16, I33, I36).
//!
//! This is the only file outside `crates/imap` that names `TrashMoveSession` and `MoveAuthorization::new`
//! (`make check-net`, check 7). The connection is created last, after the batch is confirmed and verified (I37),
//! and does three things only: `LIST` and arm, `SELECT` of `\All`, `UID MOVE` of a slice of the authorization.
//! It reads nothing else: the outcome of a move is observed on the read connection (`observe.rs`).

use std::ops::Range;
use std::sync::Arc;

use whosmailing_auth::AccountEmail;
use whosmailing_imap::{
    ConnectOptions, ImapError, MoveAuthorization, MoveOutcome, SpecialUse, TrashMoveSession,
};

use super::problem::TrashProblem;
use crate::Shared;
use crate::error::EngineError;
use crate::scan::LOGOUT_BUDGET;

/// The capability name a refused arming reports (`MissingCapability`).
const MOVE_CAPABILITY: &str = "MOVE";

/// The authorized UIDs and the connection that may move them.
pub(crate) struct Mover {
    shared: Arc<Shared>,
    email: AccountEmail,
    options: ConnectOptions,
    auth: MoveAuthorization,
    session: Option<TrashMoveSession>,
    /// Plaintext bytes of the sessions already closed.
    bytes: u64,
}

impl Mover {
    /// Builds the authorization of this run: the plan's `UIDVALIDITY` and the UIDs verified in this run.
    ///
    /// Errors: `Internal` when the list is empty, not ascending or too long (the verification produces none of
    /// these: a bug if it happens).
    pub(crate) fn new(
        shared: &Arc<Shared>,
        email: AccountEmail,
        options: ConnectOptions,
        uidvalidity: u32,
        uids: Vec<u32>,
    ) -> Result<Mover, EngineError> {
        let auth = MoveAuthorization::new(uidvalidity, uids)
            .map_err(|_| EngineError::Internal("the move authorization is not valid"))?;
        Ok(Mover {
            shared: Arc::clone(shared),
            email,
            options,
            auth,
            session: None,
            bytes: 0,
        })
    }

    /// The authorized UIDs, ascending.
    pub(crate) fn uids(&self) -> &[u32] {
        self.auth.uids()
    }

    /// Connects (through the credential seam: one retry after a rejected OAuth token, none for an app password), arms the scope from `LIST`, and `SELECT`s `\All`, refusing
    /// when its `UIDVALIDITY` is not the plan's: nothing is sent in that case.
    async fn establish(&mut self) -> Result<(), EngineError> {
        let (endpoint, tls) = (
            self.shared.config.endpoints.imap(),
            self.shared.config.endpoints.tls(),
        );
        let options = self.options;
        let mut session = self
            .shared
            .authenticate(&self.email, |creds| {
                let tls = Arc::clone(&tls);
                async move { TrashMoveSession::connect(endpoint, tls, &creds, &options).await }
            })
            .await?;
        let armed = async {
            session.arm().await.map_err(|e| match e {
                ImapError::MissingMailbox(SpecialUse::All) => {
                    EngineError::from(TrashProblem::AllMailHidden)
                }
                ImapError::MissingMailbox(SpecialUse::Trash) => TrashProblem::TrashHidden.into(),
                ImapError::MissingCapability(MOVE_CAPABILITY) => {
                    TrashProblem::MoveUnsupported.into()
                }
                other => other.into(),
            })?;
            let selected = session.select_all().await?;
            if selected.uidvalidity != self.auth.uidvalidity() {
                return Err(TrashProblem::UidValidityChanged.into());
            }
            if !selected.read_write {
                return Err(ImapError::Protocol("All Mail was not opened read-write").into());
            }
            Ok::<(), EngineError>(())
        }
        .await;
        match armed {
            Ok(()) => {
                self.session = Some(session);
                Ok(())
            }
            Err(e) => {
                self.bytes = self.bytes.saturating_add(session.bytes_received());
                let _ = tokio::time::timeout(LOGOUT_BUDGET, session.logout()).await;
                Err(e)
            }
        }
    }

    /// Sends `UID MOVE` for the slice `range` of the authorized UIDs, connecting first when there is no live
    /// connection. The answer is returned for the counters only: the outcome is observed, never read from it.
    ///
    /// After an error other than `Throttled` the connection is dropped and the outcome of the command is
    /// unknown (D8): the caller observes the slice.
    ///
    /// Errors: `Trash(..)` from the arming, `Auth(..)`, `Imap(..)` (`Throttled`, `MoveRefused`, a lost
    /// connection, ...).
    pub(crate) async fn send(&mut self, range: Range<usize>) -> Result<MoveOutcome, EngineError> {
        if self.session.is_none() {
            self.establish().await?;
        }
        let Some(session) = self.session.as_mut() else {
            return Err(EngineError::Internal(
                "the trash move write connection is closed",
            ));
        };
        match session.uid_move_to_trash(&self.auth, range).await {
            Ok(outcome) => Ok(outcome),
            Err(ImapError::Throttled) => Err(ImapError::Throttled.into()),
            Err(e) => {
                self.drop_session();
                Err(e.into())
            }
        }
    }

    /// Drops the connection without a `LOGOUT` (it is broken or about to be replaced).
    pub(crate) fn drop_session(&mut self) {
        if let Some(session) = self.session.take() {
            self.bytes = self.bytes.saturating_add(session.bytes_received());
        }
    }

    /// `LOGOUT`s and returns the plaintext bytes the write connection received in the run.
    pub(crate) async fn close(&mut self) -> u64 {
        if let Some(session) = self.session.take() {
            self.bytes = self.bytes.saturating_add(session.bytes_received());
            let _ = tokio::time::timeout(LOGOUT_BUDGET, session.logout()).await;
        }
        self.bytes
    }
}
