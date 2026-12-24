//! The app-password login (spec 09 section 8.4, invariants I62, I63, I67).
//!
//! ```text
//! starting -> checkingMailbox -> done
//!        \_______________\--> failed | cancelled
//! ```
//!
//! There is no browser, no consent and no code exchange. The steps, in this order, each one undone if a later
//! one fails (invariant I67):
//!
//! 1. the address is parsed and the login slot taken (`authBusy` when another login runs);
//! 2. **check**: one connection with the typed password (`AUTHENTICATE PLAIN`), `LIST`, `LOGOUT`. A refusal is
//!    `appPasswordRejected`, one attempt was made, nothing is stored. A cancel is honoured up to here;
//! 3. an account of this address that a run holds is refused (`scanBusy`), before anything is written;
//! 4. the **keyring** write (`apppassword:<email>`); a failure keeps nothing;
//! 5. the **account row and the method mark**; a failure deletes the entry just written (unless the account
//!    already had an app password, which the new one only replaced);
//! 6. only now, when the address had the other method, the old credential is removed: the refresh token is
//!    revoked at Google (best effort, 10 s) and its entry deleted.
//!
//! The password is an [`AppPassword`] from the caller's first statement (the format was checked before any
//! network, keyring or database access, I62) and is never formatted: no error, `Debug` text or DTO holds it.

use std::sync::Arc;
use std::time::Duration;

use whosmailing_auth::{AccountEmail, AppPassword};
use whosmailing_bridge::{AccountMethod, CredentialState, FolderList, LoginPhase};
use whosmailing_net::Secret;

use crate::accounts::MethodMark;
use crate::error::EngineError;
use crate::login::{Done, LoginHandle, LoginOptions, LoginShared, TerminalGuard, claim_slot};
use crate::view::{connected_account, folder_list};
use crate::{Shared, blocking_auth};

/// How long the check may take: the deadline of an app-password login (spec 09 section 8.4).
const LOGIN_DEADLINE: Duration = Duration::from_secs(90);

/// Starts an app-password login (see [`crate::Engine::start_app_password_login`]).
///
/// Errors: `InvalidEmail`, `Auth(Busy)`, `Scan(Busy)` (the address has an account that a run holds).
pub(crate) async fn start(
    shared: &Arc<Shared>,
    email: &str,
    password: AppPassword,
    opts: LoginOptions,
) -> Result<LoginHandle, EngineError> {
    // The password becomes a plain `Secret` at once; `AppPassword` has no `Clone`.
    let secret = password.into_secret();
    let email = AccountEmail::parse(email).map_err(|_| EngineError::InvalidEmail)?;
    let deadline = opts
        .timeout
        .clamp(LoginOptions::MIN_TIMEOUT, LOGIN_DEADLINE);
    let login = Arc::new(LoginShared::new(deadline));
    claim_slot(shared, &login)?;
    // A switch is refused while a run holds the account, before the first connection.
    if let Err(error) = shared.refuse_while_running(&email).await {
        login.end_with(&error);
        return Err(error);
    }
    login.set_phase(LoginPhase::CheckingMailbox);
    let task = tokio::spawn({
        let shared = Arc::clone(shared);
        let login = Arc::clone(&login);
        async move {
            let _guard = TerminalGuard(Arc::clone(&login));
            match run(&shared, &login, &email, &secret, deadline).await {
                Ok(done) => login.finish_ok(done),
                Err(error) => login.finish_err(error),
            }
        }
    });
    Ok(LoginHandle::new(login, task))
}

/// The check, the save, the rollback and the switch.
async fn run(
    shared: &Arc<Shared>,
    login: &Arc<LoginShared>,
    email: &AccountEmail,
    password: &Secret,
    deadline: Duration,
) -> Result<Done, EngineError> {
    // 2. The check: the one attempt. Cancel and deadline end it; nothing is stored yet.
    let folders = tokio::select! {
        biased;
        () = login.cancel_token().cancelled() => {
            return Err(EngineError::Auth(whosmailing_auth::AuthError::Cancelled));
        }
        checked = tokio::time::timeout(deadline, check_mailbox(shared, email, password)) => {
            checked.map_err(|_| EngineError::Auth(whosmailing_auth::AuthError::TimedOut {
                secs: u32::try_from(deadline.as_secs()).unwrap_or(u32::MAX),
            }))??
        }
    };
    // A cancel is honoured until the keyring write; after it the login completes.
    if login.cancel_token().is_cancelled() {
        return Err(EngineError::Auth(whosmailing_auth::AuthError::Cancelled));
    }

    // 3. The account must be idle.
    shared.refuse_while_running(email).await?;

    // 4. The keyring. A failure keeps nothing: the entry was not written.
    let already_app_password = shared.method_mark(email).await? == MethodMark::AppPassword;
    {
        let (store, account, secret) = (
            Arc::clone(&shared.config.app_passwords),
            email.clone(),
            password.clone(),
        );
        blocking_auth(move || store.set(&account, &secret)).await?;
    }

    // 5. The row and the mark. The entry just written must not outlive an account that was not saved; an
    // account that already had an app password keeps the (working) new one it was replaced by.
    let recorded = match shared
        .record_account(email, AccountMethod::AppPassword)
        .await
    {
        Ok(recorded) => recorded,
        Err(error) => {
            if !already_app_password {
                shared.delete_app_password(email).await;
            }
            return Err(error);
        }
    };

    // 6. The method switch: the old credential goes last.
    let replaced = if recorded.previous == Some(MethodMark::OAuth) {
        Some(shared.remove_oauth_credential(email).await)
    } else {
        None
    };
    // The gate starts again from `Unknown`, and the seam forgets the method it remembered (D13).
    shared.credentials_changed(email);
    let account = connected_account(
        recorded.id,
        email.as_str(),
        AccountMethod::AppPassword,
        CredentialState::Present,
    );
    Ok((account, folders, replaced))
}

/// One connection with the typed password: `LIST`, `LOGOUT`.
async fn check_mailbox(
    shared: &Arc<Shared>,
    email: &AccountEmail,
    password: &Secret,
) -> Result<FolderList, EngineError> {
    let mut session = shared
        .connect_new_login(email, password, AccountMethod::AppPassword)
        .await?;
    let listed = session.list_mailboxes().await;
    let capabilities = session.capabilities().clone();
    let _ = session.logout().await;
    Ok(folder_list(&listed?, &capabilities))
}
