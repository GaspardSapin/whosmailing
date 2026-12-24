//! `logout`: revoke at Google, then delete the local credentials, whatever the outcome of the revocation
//! (spec 03 section 5.3: local deletion never waits on Google being reachable). An app-password account has
//! nothing to revoke: WhosMailing deletes the entry and says so (spec 09 D6, I69).

use std::sync::Arc;

use whosmailing_auth::RevokeOutcome;
use whosmailing_bridge::LogoutResult;

use crate::accounts::AccountRef;
use crate::error::EngineError;
use crate::{Shared, blocking_auth};

impl Shared {
    /// Deletes **both** keyring entries of the address (the refresh token and the app password), whatever the
    /// method mark says, and revokes the OAuth grant when there is one. The `accounts` row stays (and the scanned
    /// data): the account then shows `credentials: missing`.
    ///
    /// Output: `revoked` is `true` only when Google confirmed a revocation (an already-invalid token counts), so
    /// it is `false` for an app password, which WhosMailing cannot revoke; `credentials_deleted` is `true` when an
    /// entry was removed from either store; `method` is the account's mark (an unknown mark shows `oauth`).
    /// Errors: `AccountNotFound`, `InvalidEmail`, `Store(..)`, `Auth(Keyring(..))` when an entry cannot be
    /// deleted (the other store is still tried first), `Scan(Busy)`.
    pub(crate) async fn logout(&self, account: AccountRef) -> Result<LogoutResult, EngineError> {
        let account = self.resolve_account(account).await?;
        // A running scan holds this account's credentials (spec 04 section 17, point 18).
        if self.scans.is_running_for(account.id) {
            return Err(crate::scan::ScanProblem::Busy.into());
        }
        // The cached model belongs to the account that is leaving (spec 05 section 7.9).
        self.live_models.clear();
        let mark = self.method_mark(&account.email).await?;

        // Both entries of the address go, whatever the mark says (an unknown mark and an entry left behind by a
        // kill between the keyring write and the marks must not survive a logout, spec 09 I69). The grant is
        // revoked only when there is one.
        let refresh = self.stored_refresh_token(&account.email).await;
        let mut revoked = false;
        if let Some(token) = refresh {
            // Without an OAuth client there is nothing to revoke with: the local deletion goes on.
            if let Ok(provider) = self.provider().await {
                revoked = matches!(
                    provider.revoke(&token).await,
                    Ok(RevokeOutcome::Revoked | RevokeOutcome::AlreadyInvalid)
                );
                provider.invalidate(&account.email);
            }
        }
        let (oauth, passwords) = (
            Arc::clone(&self.config.credentials),
            Arc::clone(&self.config.app_passwords),
        );
        let (email_a, email_b) = (account.email.clone(), account.email.clone());
        let oauth_deleted = blocking_auth(move || oauth.delete(&email_a)).await;
        let password_deleted = blocking_auth(move || passwords.delete(&email_b)).await;
        self.credentials_changed(&account.email);
        // A failure on one store does not stop the other; the first one is reported.
        let credentials_deleted = oauth_deleted? | password_deleted?;
        Ok(LogoutResult {
            revoked,
            credentials_deleted,
            method: mark.wire(),
        })
    }
}
