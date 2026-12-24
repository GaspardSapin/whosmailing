//! The one credential seam (spec 09 section 8.2, invariants I66 and I68).
//!
//! Every operation that opens an IMAP connection (folders, examine, scan, sync, attachments, the Trash move's
//! read connections and its write connection, `auth status --check`) gets its credentials here and reports a
//! refusal here. No other file reads a credential-store entry, builds an `ImapCredentials`, invalidates a token
//! or decides whether a refusal may be retried: `tests/credential_seam_scan.rs` scans for it.
//!
//! * **OAuth** (`oauth`, and every account stored before step 9): the token provider as before, with its one
//!   retry after `AuthRejected` (the cached token is dropped, a fresh one is fetched, once).
//! * **App password** (`apppassword`): the entry of `config.app_passwords` is read, **re-validated** by
//!   `AppPassword::from_secret` (a value that is not 16 letters is treated as missing and never sent, I64), and
//!   passed through the account's [`AppPasswordGate`]. There is no retry and no refresh: a refusal marks the gate
//!   `Rejected`, and from then on every connection of the process fails at once, without a packet, until the
//!   user saves a new password (I66, D13).
//!
//! The method of an account is read once from `meta` (`account.<id>.auth`) and remembered per address; a login,
//! a logout or a method switch forgets it.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::OwnedMutexGuard;
use whosmailing_auth::RevokeOutcome;
use whosmailing_auth::{AccountEmail, AppPassword, AuthError, KeyringProblem};
use whosmailing_bridge::ReplacedAccess;
use whosmailing_bridge::{AccountMethod, CredentialState};
use whosmailing_imap::{ImapCredentials, ImapError, ReadOnlySession, Xoauth2};
use whosmailing_net::Secret;

use crate::accounts::{MethodMark, read_method_of_email};
use crate::error::EngineError;
use crate::{Shared, blocking_auth};

/// Budget of the revocation of an old OAuth grant after a method switch (as at logout).
const REVOKE_BUDGET: std::time::Duration = std::time::Duration::from_secs(10);

/// The method of an account (mirrors the bridge's [`AccountMethod`]).
pub type AuthMethod = AccountMethod;

/// What the engine knows about the last authentication of an app-password account in this process (spec 09 D13).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GateState {
    /// Nothing was tried yet: connections open one at a time until one succeeds.
    Unknown,
    /// An authentication succeeded: connections open concurrently.
    Good,
    /// Gmail refused the password: every connection fails at once, nothing is sent.
    Rejected,
}

/// Serializes the first authentications of an app-password account and remembers a refusal. Holds no secret.
#[derive(Debug)]
pub(crate) struct AppPasswordGate {
    state: Mutex<GateState>,
    serial: Arc<tokio::sync::Mutex<()>>,
}

impl AppPasswordGate {
    fn new() -> AppPasswordGate {
        AppPasswordGate {
            state: Mutex::new(GateState::Unknown),
            serial: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    /// The state. The lock is never held across an `await`.
    pub(crate) fn state(&self) -> GateState {
        *self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, state: GateState) {
        *self.state.lock().unwrap_or_else(PoisonError::into_inner) = state;
    }
}

/// What a caller must do after a refusal (`ImapError::AuthRejected`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// OAuth: the cached token was dropped; one new attempt with a fresh token is allowed.
    Retry,
    /// App password: the gate is `Rejected`; the run ends with `appPasswordRejected`.
    Stop,
}

/// The per-engine memory of the seam: the method of each address and the gate of each app-password address.
#[derive(Default)]
pub(crate) struct Seam {
    methods: Mutex<HashMap<String, MethodMark>>,
    gates: Mutex<HashMap<String, Arc<AppPasswordGate>>>,
}

impl Seam {
    fn methods(&self) -> MutexGuard<'_, HashMap<String, MethodMark>> {
        self.methods.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn gates(&self) -> MutexGuard<'_, HashMap<String, Arc<AppPasswordGate>>> {
        self.gates.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The gate of `email`, created on first use.
    fn gate(&self, email: &AccountEmail) -> Arc<AppPasswordGate> {
        Arc::clone(
            self.gates()
                .entry(email.as_str().to_owned())
                .or_insert_with(|| Arc::new(AppPasswordGate::new())),
        )
    }

    /// The gate of `email` if an app-password connection was ever asked for it.
    fn existing_gate(&self, email: &AccountEmail) -> Option<Arc<AppPasswordGate>> {
        self.gates().get(email.as_str()).cloned()
    }
}

/// The state of a gate, for the account list: `Rejected` only when this process saw a refusal.
pub(crate) fn rejected_in_this_process(shared: &Shared, email: &AccountEmail) -> bool {
    shared
        .seam
        .existing_gate(email)
        .is_some_and(|gate| gate.state() == GateState::Rejected)
}

/// Credentials in hand for one connection attempt, with the permit of the gate when it serializes.
pub(crate) struct Acquired {
    /// What the connection signs in with.
    pub(crate) creds: ImapCredentials,
    ticket: Ticket,
}

enum Ticket {
    OAuth,
    AppPassword {
        gate: Arc<AppPasswordGate>,
        /// Held while the gate is `Unknown`: one authentication at a time until one succeeds.
        permit: Option<OwnedMutexGuard<()>>,
    },
}

impl Acquired {
    /// The connection authenticated: an `Unknown` gate becomes `Good` and lets the next connection through.
    fn succeeded(self) {
        if let Ticket::AppPassword { gate, permit } = self.ticket {
            if gate.state() == GateState::Unknown {
                gate.set(GateState::Good);
            }
            drop(permit);
        }
    }
}

impl Shared {
    /// The method of `email`: the mark of the store, read once and remembered. An address with no account row
    /// (a login in progress) is `oauth`.
    ///
    /// Errors: `Store(..)`.
    pub(crate) async fn method_mark(
        &self,
        email: &AccountEmail,
    ) -> Result<MethodMark, EngineError> {
        if let Some(mark) = self.seam.methods().get(email.as_str()).copied() {
            return Ok(mark);
        }
        let (path, text) = (self.config.db_path.clone(), email.as_str().to_owned());
        let found = crate::blocking(move || Ok(read_method_of_email(&path, &text)?)).await?;
        match found {
            Some(mark) => {
                self.seam.methods().insert(email.as_str().to_owned(), mark);
                Ok(mark)
            }
            None => Ok(MethodMark::OAuth),
        }
    }

    /// Forgets what the seam knows about `email`: its remembered method and its gate. Called when a login saved
    /// a credential, when a method switched and at logout, so the next connection starts from the store.
    pub(crate) fn credentials_changed(&self, email: &AccountEmail) {
        self.seam.methods().remove(email.as_str());
        self.seam.gates().remove(email.as_str());
    }

    /// Reads and re-validates the stored app password of `email` (I64).
    ///
    /// Errors: `Auth(Revoked)` (no entry, or a value that is not an app password: treated as missing and never
    /// sent, and reported as OAuth reports a missing refresh token: nothing was sent to Gmail, so it is not a
    /// refusal), `Auth(Keyring(..))` (the keyring itself failed).
    pub(crate) async fn read_app_password(
        &self,
        email: &AccountEmail,
    ) -> Result<AppPassword, EngineError> {
        let (store, account) = (Arc::clone(&self.config.app_passwords), email.clone());
        let stored = blocking_auth(move || store.get(&account)).await;
        match stored {
            Ok(Some(secret)) => {
                AppPassword::from_secret(&secret).map_err(|_| EngineError::Auth(AuthError::Revoked))
            }
            Ok(None) | Err(EngineError::Auth(AuthError::Keyring(KeyringProblem::BadValue))) => {
                Err(EngineError::Auth(AuthError::Revoked))
            }
            Err(error) => Err(error),
        }
    }

    /// Credentials for one connection attempt of `email` (spec 09 section 8.2).
    ///
    /// Errors: OAuth: `Auth(NotConfigured(..) | Revoked | ..)` as the token provider reports; app password:
    /// `AppPasswordRejected` (gate `Rejected`: Gmail refused it earlier in this process), `Auth(Revoked)` (no
    /// entry, an unreadable entry, an unknown method mark: credentials missing, nothing is sent),
    /// `Auth(Keyring(..))`; `Store(..)`.
    pub(crate) async fn acquire(&self, email: &AccountEmail) -> Result<Acquired, EngineError> {
        match self.method_mark(email).await? {
            MethodMark::OAuth => {
                let provider = self.provider().await?;
                let token = provider.access_token(email).await?;
                Ok(Acquired {
                    creds: ImapCredentials::Xoauth2(Xoauth2 {
                        user: email.as_str().to_owned(),
                        access_token: token.secret,
                    }),
                    ticket: Ticket::OAuth,
                })
            }
            MethodMark::AppPassword => {
                let gate = self.seam.gate(email);
                let permit = pass_gate(&gate).await?;
                let password = self.read_app_password(email).await?;
                Ok(Acquired {
                    creds: ImapCredentials::AppPassword {
                        user: email.as_str().to_owned(),
                        password: password.into_secret(),
                    },
                    ticket: Ticket::AppPassword { gate, permit },
                })
            }
            // A mark nobody wrote (a hostile or newer database): credentials missing, nothing is sent (I74).
            MethodMark::Unknown => Err(EngineError::Auth(AuthError::Revoked)),
        }
    }

    /// A connection of `email` was refused after it authenticated (`ImapError::AuthRejected` on an open session,
    /// or on a connect that did not go through [`Shared::authenticate`]). OAuth drops the cached token and
    /// allows one retry; an app password marks the gate `Rejected` and stops (I66).
    pub(crate) async fn refused(&self, email: &AccountEmail) -> Refusal {
        if let Some(gate) = self.seam.existing_gate(email) {
            gate.set(GateState::Rejected);
            return Refusal::Stop;
        }
        if let Ok(provider) = self.provider().await {
            provider.invalidate(email);
        }
        Refusal::Retry
    }

    /// Opens a connection for `email` with `connect`, handing it the credentials, and applies the rules of the
    /// seam: the gate for an app password (one attempt, never a retry), the single token retry for OAuth.
    ///
    /// `connect` may be called twice for OAuth, never twice for an app password. Errors: those of
    /// [`Shared::acquire`], `Imap(AuthRejected)` for an OAuth account refused twice, `AppPasswordRejected` for
    /// an app password refused, `Imap(..)` otherwise.
    pub(crate) async fn authenticate<T, F, Fut>(
        &self,
        email: &AccountEmail,
        connect: F,
    ) -> Result<T, EngineError>
    where
        F: Fn(ImapCredentials) -> Fut,
        Fut: Future<Output = Result<T, ImapError>>,
    {
        let mut retried = false;
        loop {
            let acquired = self.acquire(email).await?;
            match connect(acquired.creds.clone()).await {
                Ok(connected) => {
                    acquired.succeeded();
                    return Ok(connected);
                }
                Err(ImapError::AuthRejected) => {
                    // The permit of the gate is released with `acquired`, after the verdict is recorded.
                    let refusal = self.refused(email).await;
                    drop(acquired);
                    match refusal {
                        Refusal::Retry if !retried => retried = true,
                        Refusal::Retry => return Err(ImapError::AuthRejected.into()),
                        Refusal::Stop => return Err(EngineError::AppPasswordRejected),
                    }
                }
                // Not a verdict on the credentials (network, TLS, a capability): the gate stays as it was.
                Err(error) => return Err(error.into()),
            }
        }
    }

    /// Connects once with credentials that are not stored yet: the first access token of a login in progress, or
    /// the app password the user just typed (no gate, no retry, no keyring read). Nothing is remembered.
    ///
    /// Errors: `AppPasswordRejected` (an app password Gmail refused), `Imap(..)` otherwise (`AuthRejected` for a
    /// refused token, as before step 9).
    pub(crate) async fn connect_new_login(
        &self,
        email: &AccountEmail,
        secret: &Secret,
        method: AccountMethod,
    ) -> Result<ReadOnlySession, EngineError> {
        let creds = match method {
            AccountMethod::OAuth => ImapCredentials::Xoauth2(Xoauth2 {
                user: email.as_str().to_owned(),
                access_token: secret.clone(),
            }),
            AccountMethod::AppPassword => ImapCredentials::AppPassword {
                user: email.as_str().to_owned(),
                password: secret.clone(),
            },
        };
        let connected = ReadOnlySession::connect(
            self.config.endpoints.imap(),
            self.config.endpoints.tls(),
            &creds,
            &self.imap_options(),
        )
        .await;
        match (connected, method) {
            (Ok(session), _) => Ok(session),
            (Err(ImapError::AuthRejected), AccountMethod::AppPassword) => {
                Err(EngineError::AppPasswordRejected)
            }
            (Err(error), _) => Err(error.into()),
        }
    }

    /// The stored refresh token of `email`, for the revocation at logout and a method switch. An unreadable or
    /// absent entry is `None` (it is still deleted by the caller).
    pub(crate) async fn stored_refresh_token(&self, email: &AccountEmail) -> Option<Secret> {
        let (store, account) = (Arc::clone(&self.config.credentials), email.clone());
        blocking_auth(move || store.get(&account))
            .await
            .ok()
            .flatten()
    }

    /// Removes the OAuth credential of an account that now signs in with an app password: the grant is revoked at
    /// Google when that is possible (best effort, within [`REVOKE_BUDGET`]), then the entry is deleted. Nothing
    /// here can fail the login that called it: the new credential already works and is recorded.
    ///
    /// Output: what happened, for the login status. `revoked_at_google` is `true` only when Google confirmed (an
    /// already-invalid token counts); with no OAuth client, no network or no stored token it is `false`.
    /// `removed_here` is `true` when no old credential is left on this computer (it was deleted, or there was
    /// none) and `false` only when the deletion failed.
    pub(crate) async fn remove_oauth_credential(&self, email: &AccountEmail) -> ReplacedAccess {
        let mut revoked = false;
        if let Some(token) = self.stored_refresh_token(email).await
            && let Ok(provider) = self.provider().await
        {
            let outcome = tokio::time::timeout(REVOKE_BUDGET, provider.revoke(&token)).await;
            revoked = matches!(
                outcome,
                Ok(Ok(RevokeOutcome::Revoked | RevokeOutcome::AlreadyInvalid))
            );
            provider.invalidate(email);
        }
        let (store, account) = (Arc::clone(&self.config.credentials), email.clone());
        let removed = blocking_auth(move || store.delete(&account)).await.is_ok();
        ReplacedAccess {
            method: AccountMethod::OAuth,
            removed_here: removed,
            revoked_at_google: revoked,
        }
    }

    /// Deletes the stored app password of `email`, best effort (a method switch that already succeeded does not
    /// fail because the old secret could not be removed). Output: `true` when no app password is left (deleted,
    /// or there was none), `false` only when the deletion failed.
    pub(crate) async fn delete_app_password(&self, email: &AccountEmail) -> bool {
        let (store, account) = (Arc::clone(&self.config.app_passwords), email.clone());
        blocking_auth(move || store.delete(&account)).await.is_ok()
    }

    /// The state of the credential of `email` for the account list, local only (no network).
    pub(crate) async fn credential_state_for(
        &self,
        email: &AccountEmail,
        mark: MethodMark,
    ) -> CredentialState {
        match mark {
            MethodMark::OAuth => {
                let store = Arc::clone(&self.config.credentials);
                let email = email.clone();
                match tokio::task::spawn_blocking(move || store.get(&email)).await {
                    Ok(Ok(Some(_))) => CredentialState::Present,
                    _ => CredentialState::Missing,
                }
            }
            MethodMark::AppPassword => {
                if rejected_in_this_process(self, email) {
                    return CredentialState::Rejected;
                }
                match self.read_app_password(email).await {
                    Ok(_) => CredentialState::Present,
                    Err(_) => CredentialState::Missing,
                }
            }
            MethodMark::Unknown => CredentialState::Missing,
        }
    }
}

/// Lets a connection through the gate: `Rejected` stops it, `Good` lets it pass, `Unknown` makes it wait for its
/// turn and look again (the one before it may have settled the question).
async fn pass_gate(gate: &AppPasswordGate) -> Result<Option<OwnedMutexGuard<()>>, EngineError> {
    match gate.state() {
        GateState::Rejected => return Err(EngineError::AppPasswordRejected),
        GateState::Good => return Ok(None),
        GateState::Unknown => {}
    }
    let permit = Arc::clone(&gate.serial).lock_owned().await;
    match gate.state() {
        GateState::Rejected => Err(EngineError::AppPasswordRejected),
        GateState::Good => Ok(None),
        GateState::Unknown => Ok(Some(permit)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_unknown_gate_lets_one_connection_through_at_a_time_and_a_refusal_stops_the_rest() {
        let gate = Arc::new(AppPasswordGate::new());
        let first = pass_gate(&gate).await.unwrap();
        assert!(first.is_some(), "the first connection holds the turn");
        let waiting = {
            let gate = Arc::clone(&gate);
            tokio::spawn(async move { pass_gate(&gate).await.map(|p| p.is_some()) })
        };
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished(), "the second waits for the first");
        gate.set(GateState::Rejected);
        drop(first);
        let second = waiting.await.unwrap();
        assert!(matches!(second, Err(EngineError::AppPasswordRejected)));
        assert!(matches!(
            pass_gate(&gate).await,
            Err(EngineError::AppPasswordRejected)
        ));
    }

    #[tokio::test]
    async fn a_good_gate_does_not_serialize() {
        let gate = AppPasswordGate::new();
        gate.set(GateState::Good);
        let a = pass_gate(&gate).await.unwrap();
        let b = pass_gate(&gate).await.unwrap();
        assert!(a.is_none() && b.is_none());
    }

    #[tokio::test]
    async fn a_connection_that_waited_sees_a_gate_that_became_good() {
        let gate = Arc::new(AppPasswordGate::new());
        let first = pass_gate(&gate).await.unwrap();
        let waiting = {
            let gate = Arc::clone(&gate);
            tokio::spawn(async move { pass_gate(&gate).await.map(|p| p.is_some()) })
        };
        tokio::task::yield_now().await;
        gate.set(GateState::Good);
        drop(first);
        assert!(
            !waiting.await.unwrap().unwrap(),
            "it passes without a permit"
        );
    }

    #[test]
    fn the_gate_holds_no_secret_in_its_debug_text() {
        let text = format!("{:?}", AppPasswordGate::new());
        assert!(text.contains("Unknown"), "{text}");
    }
}
