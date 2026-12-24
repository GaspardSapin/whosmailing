//! `token_status`: one refresh of the access token, no IMAP (spec 03 section 7). For an app-password account
//! there is no token: one authentication through the credential seam answers instead (spec 09 D17).

use std::time::Instant;

use whosmailing_auth::AuthError;
use whosmailing_bridge::{TokenStatusReason, TokenStatusView};

use crate::Shared;
use crate::accounts::{AccountRef, MethodMark};
use crate::error::EngineError;

impl Shared {
    /// Forces one refresh for the account and reports the result.
    ///
    /// The cached token is dropped first so the answer comes from Google, not from memory. A refresh token that
    /// Google refuses (or that is missing) is `valid: false, reason: revoked`; a network or keyring failure is
    /// `valid: false, reason: unreachable`. Errors: `AccountNotFound`, `InvalidEmail`, `Auth(NotConfigured)` (no
    /// OAuth client to refresh with), `Store(..)`.
    ///
    /// For an app-password account Google's token endpoint is never contacted and no OAuth client is needed:
    /// the answer is one IMAP authentication (`LIST` is not even sent) through the seam, whose gate applies, so
    /// a password already refused in this process answers at once without a packet. `valid` is `true` when it
    /// authenticated (`expires_in_secs` is `None`: a password does not expire), `revoked` when the password is
    /// missing or was refused, `unreachable` for a network or keyring failure.
    pub(crate) async fn token_status(
        &self,
        account: AccountRef,
    ) -> Result<TokenStatusView, EngineError> {
        let account = self.resolve_account(account).await?;
        if self.method_mark(&account.email).await? != MethodMark::OAuth {
            return self.app_password_status(&account.email).await;
        }
        let provider = self.provider().await?;
        provider.invalidate(&account.email);
        match provider.access_token(&account.email).await {
            Ok(token) => {
                let left = token.expires_at.saturating_duration_since(Instant::now());
                Ok(TokenStatusView {
                    valid: true,
                    expires_in_secs: Some(u32::try_from(left.as_secs()).unwrap_or(u32::MAX)),
                    reason: None,
                })
            }
            Err(AuthError::Revoked) => Ok(TokenStatusView {
                valid: false,
                expires_in_secs: None,
                reason: Some(TokenStatusReason::Revoked),
            }),
            Err(error @ AuthError::NotConfigured(_)) => Err(error.into()),
            Err(_) => Ok(TokenStatusView {
                valid: false,
                expires_in_secs: None,
                reason: Some(TokenStatusReason::Unreachable),
            }),
        }
    }

    async fn app_password_status(
        &self,
        email: &whosmailing_auth::AccountEmail,
    ) -> Result<TokenStatusView, EngineError> {
        match self.connect_imap(email).await {
            Ok(session) => {
                let _ = session.logout().await;
                Ok(TokenStatusView {
                    valid: true,
                    expires_in_secs: None,
                    reason: None,
                })
            }
            Err(EngineError::AppPasswordRejected | EngineError::Auth(AuthError::Revoked)) => {
                Ok(TokenStatusView {
                    valid: false,
                    expires_in_secs: None,
                    reason: Some(TokenStatusReason::Revoked),
                })
            }
            Err(EngineError::Store(error)) => Err(error.into()),
            Err(_) => Ok(TokenStatusView {
                valid: false,
                expires_in_secs: None,
                reason: Some(TokenStatusReason::Unreachable),
            }),
        }
    }
}
