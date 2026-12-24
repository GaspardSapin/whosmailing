//! `examine`: `EXAMINE` one listed mailbox and report its counters (read-only, no message is fetched).

use whosmailing_bridge::{CredentialState, ExamineView};
use whosmailing_imap::ImapError;

use crate::Shared;
use crate::accounts::AccountRef;
use crate::error::EngineError;
use crate::folders::MailboxTarget;
use crate::view::{connected_account, examine_view};

impl Shared {
    /// Lists the mailboxes, resolves `target` against that list (an unlisted name is never examined) and
    /// `EXAMINE`s it.
    ///
    /// Errors: `AccountNotFound`, `InvalidEmail`, `Auth(..)`, `Imap(No)` (`mailboxNotFound`: the name or role is
    /// not listed, or not selectable), `Imap(..)`, `Store(..)`.
    pub(crate) async fn examine(
        &self,
        account: AccountRef,
        target: MailboxTarget,
    ) -> Result<ExamineView, EngineError> {
        let account = self.resolve_account(account).await?;
        let mut session = self.connect_imap(&account.email).await?;
        let outcome = async {
            let list = session.list_mailboxes().await?;
            let mailbox = match &target {
                MailboxTarget::Name(name) => list.resolve(name),
                MailboxTarget::Special(role) => list.find_special(*role).filter(|m| m.selectable),
            }
            .ok_or(ImapError::No)?;
            let status = session.examine(mailbox).await?;
            Ok::<_, ImapError>((mailbox.clone(), status))
        }
        .await;
        let capabilities = session.capabilities().clone();
        let _ = session.logout().await;
        let (mailbox, status) = outcome?;
        // The connection just authenticated: the credentials are usable.
        let method = self.method_mark(&account.email).await?.wire();
        let view = connected_account(
            account.id,
            account.email.as_str(),
            method,
            CredentialState::Present,
        );
        Ok(examine_view(view, &mailbox, &status, &capabilities))
    }
}
