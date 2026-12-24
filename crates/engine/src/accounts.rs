//! The accounts registry over the store (spec 03 section 7): which Gmail accounts exist, which of them still have
//! credentials, and how a caller designates one.
//!
//! No schema migration: accounts live in the `accounts` table and the provider mark in `meta`
//! (`account.<id>.provider = google`), which separates real accounts from the demo account that
//! `demo generate` records. Every store call here blocks, so it runs in `spawn_blocking`.

use std::path::Path;

use whosmailing_auth::AccountEmail;
use whosmailing_bridge::{AccountMethod, ConnectedAccount};
use whosmailing_store::{Store, StoreError};

use crate::error::EngineError;
use crate::view::connected_account;
use crate::{Shared, blocking};

/// The value of the provider mark of a Google account.
pub(crate) const PROVIDER_GOOGLE: &str = "google";

/// How a caller designates an account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountRef {
    /// The `accounts.id` of the store.
    Id(u32),
    /// The e-mail address (parsed and lowercased by the engine).
    Email(String),
}

/// An account found in the store: its id and its parsed address.
#[derive(Clone, Debug)]
pub(crate) struct Resolved {
    /// `accounts.id`.
    pub id: u32,
    /// The lowercase address.
    pub email: AccountEmail,
}

/// The `meta` key of the provider mark of account `id`.
pub(crate) fn provider_key(id: u32) -> String {
    format!("account.{id}.provider")
}

/// The `meta` key of the method mark of account `id` (spec 09 D4): `oauth` or `apppassword`.
pub(crate) fn auth_key(id: u32) -> String {
    format!("account.{id}.auth")
}

/// The value of the method mark of an OAuth account.
pub(crate) const AUTH_OAUTH: &str = "oauth";
/// The value of the method mark of an app-password account.
pub(crate) const AUTH_APP_PASSWORD: &str = "apppassword";

/// What the method mark of an account says (spec 09 I65). The store holds text; anything but the two known
/// values is `Unknown`, which means "credentials missing, nothing is sent" (I74).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MethodMark {
    /// `oauth`, or no mark at all (every account stored before step 9).
    OAuth,
    /// `apppassword`.
    AppPassword,
    /// Any other value: a hostile or newer database.
    Unknown,
}

impl MethodMark {
    /// Reads a mark value: `None` is `oauth`.
    pub(crate) fn parse(value: Option<&str>) -> MethodMark {
        match value {
            None | Some(AUTH_OAUTH) => MethodMark::OAuth,
            Some(AUTH_APP_PASSWORD) => MethodMark::AppPassword,
            Some(_) => MethodMark::Unknown,
        }
    }

    /// The text written for a method.
    pub(crate) fn text(method: AccountMethod) -> &'static str {
        match method {
            AccountMethod::OAuth => AUTH_OAUTH,
            AccountMethod::AppPassword => AUTH_APP_PASSWORD,
        }
    }

    /// The method shown on the wire: an unknown mark shows as `oauth` (with credentials `missing`).
    pub(crate) fn wire(self) -> AccountMethod {
        match self {
            MethodMark::AppPassword => AccountMethod::AppPassword,
            MethodMark::OAuth | MethodMark::Unknown => AccountMethod::OAuth,
        }
    }
}

/// The method mark of account `id`.
pub(crate) fn read_mark(store: &Store, id: u32) -> Result<MethodMark, StoreError> {
    Ok(MethodMark::parse(store.meta(&auth_key(id))?.as_deref()))
}

/// The method mark of the account with this address: `None` when there is no database or no such account.
pub(crate) fn read_method_of_email(
    path: &Path,
    email: &str,
) -> Result<Option<MethodMark>, StoreError> {
    let Some(store) = open_read_only(path)? else {
        return Ok(None);
    };
    let Some(id) = store.account_by_email(email)? else {
        return Ok(None);
    };
    Ok(Some(read_mark(&store, id)?))
}

/// Opens the database for reading; a missing file is `None` (no account yet), not an error.
fn open_read_only(path: &Path) -> Result<Option<Store>, StoreError> {
    match Store::open_read_only(path) {
        Ok(store) => Ok(Some(store)),
        Err(StoreError::NotFound(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

impl Shared {
    /// Every Google account of the database with the state of its credentials. No network.
    pub(crate) async fn list_accounts(&self) -> Result<Vec<ConnectedAccount>, EngineError> {
        let path = self.config.db_path.clone();
        let rows = blocking(move || {
            let Some(store) = open_read_only(&path)? else {
                return Ok(Vec::new());
            };
            let mut google = Vec::new();
            for row in store.list_accounts()? {
                let mark = store.meta(&provider_key(row.id))?;
                if mark.as_deref() == Some(PROVIDER_GOOGLE) {
                    let scan = crate::scan::summary_of(&store, row.id)?;
                    let method = read_mark(&store, row.id)?;
                    google.push((row.id, row.email, scan, method));
                }
            }
            Ok(google)
        })
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for (id, email, scan, method) in rows {
            let state = self.credential_state_of_text(&email, method).await;
            let mut account = connected_account(id, &email, method.wire(), state);
            account.scan = scan;
            out.push(account);
        }
        Ok(out)
    }

    /// Finds the account a caller designates.
    ///
    /// Errors: `InvalidEmail` (an address that does not parse), `AccountNotFound` (no such id or address, no
    /// database yet, or an account without the Google mark), `Store(..)`.
    pub(crate) async fn resolve_account(
        &self,
        account: AccountRef,
    ) -> Result<Resolved, EngineError> {
        let wanted = match &account {
            AccountRef::Id(_) => None,
            AccountRef::Email(text) => Some(
                AccountEmail::parse(text)
                    .map_err(|_| EngineError::InvalidEmail)?
                    .as_str()
                    .to_owned(),
            ),
        };
        let path = self.config.db_path.clone();
        let (id, email) = blocking(move || {
            let Some(store) = open_read_only(&path)? else {
                return Err(EngineError::AccountNotFound);
            };
            let id = match (&account, &wanted) {
                (AccountRef::Id(id), _) => *id,
                (AccountRef::Email(_), Some(email)) => store
                    .account_by_email(email)?
                    .ok_or(EngineError::AccountNotFound)?,
                (AccountRef::Email(_), None) => return Err(EngineError::AccountNotFound),
            };
            let email = match store.account_email(id) {
                Ok(email) => email,
                Err(StoreError::NotFound(_)) => return Err(EngineError::AccountNotFound),
                Err(e) => return Err(e.into()),
            };
            if store.meta(&provider_key(id))?.as_deref() != Some(PROVIDER_GOOGLE) {
                return Err(EngineError::AccountNotFound);
            }
            Ok((id, email))
        })
        .await?;
        let email = AccountEmail::parse(&email).map_err(|_| {
            EngineError::Store(StoreError::Corrupt(
                "an account address in the database is not valid".into(),
            ))
        })?;
        Ok(Resolved { id, email })
    }

    /// The state of the credential of an address read from the database: a refresh token or an app password,
    /// by its method. An unreadable entry is `Missing`: the account needs a new login either way.
    async fn credential_state_of_text(
        &self,
        email: &str,
        mark: MethodMark,
    ) -> whosmailing_bridge::CredentialState {
        match AccountEmail::parse(email) {
            Ok(email) => self.credential_state_for(&email, mark).await,
            Err(_) => whosmailing_bridge::CredentialState::Missing,
        }
    }

    /// Refuses a change of the credentials of an existing account while a run holds it (a scan, a sync, an
    /// attachments pass or a trash move: spec 09 D4). An address with no account row passes, and so does a
    /// database that cannot be read: the later `record_account` meets the same problem and reports it after its
    /// own rollback, so this guard only ever answers "busy".
    ///
    /// Errors: `Scan(Busy)`.
    pub(crate) async fn refuse_while_running(
        &self,
        email: &AccountEmail,
    ) -> Result<(), EngineError> {
        let (path, text) = (self.config.db_path.clone(), email.as_str().to_owned());
        let id = blocking(move || {
            let found = match open_read_only(&path) {
                Ok(Some(store)) => store.account_by_email(&text).unwrap_or(None),
                Ok(None) | Err(_) => None,
            };
            Ok(found)
        })
        .await?;
        match id {
            Some(id) if self.scans.is_running_for(id) => Err(crate::scan::ScanProblem::Busy.into()),
            _ => Ok(()),
        }
    }

    /// Creates the database if needed and records the account with its method: the method mark first, the
    /// provider mark last and only for a new account (the provider mark is what makes an account known, so a
    /// failure in between leaves an invisible row, never a visible account without a method; for a known account
    /// the switch is the one write of the method mark).
    ///
    /// Output: the account id and the method the account had before (`None`: no provider mark, a new account).
    /// `Store::open` is the one place the database file is created (the step-3 rule: only a login creates it).
    pub(crate) async fn record_account(
        &self,
        email: &AccountEmail,
        method: AccountMethod,
    ) -> Result<Recorded, EngineError> {
        let path = self.config.db_path.clone();
        let email = email.as_str().to_owned();
        blocking(move || {
            let mut store = Store::open(&path)?;
            let id = store.ensure_account(&email)?;
            let known = store.meta(&provider_key(id))?.as_deref() == Some(PROVIDER_GOOGLE);
            let previous = if known {
                Some(read_mark(&store, id)?)
            } else {
                None
            };
            store.set_meta(&auth_key(id), MethodMark::text(method))?;
            if !known {
                store.set_meta(&provider_key(id), PROVIDER_GOOGLE)?;
            }
            Ok(Recorded { id, previous })
        })
        .await
    }
}

/// What `record_account` found and wrote.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Recorded {
    /// `accounts.id`.
    pub id: u32,
    /// The method of the account before this login, `None` for a new account.
    pub previous: Option<MethodMark>,
}

impl Shared {
    /// What the database says about the scan of `account` (local, no network, no lock).
    ///
    /// Errors: `AccountNotFound`, `InvalidEmail`, `Store(..)`.
    pub(crate) async fn scan_summary(
        &self,
        account: AccountRef,
    ) -> Result<Option<whosmailing_bridge::ScanSummary>, EngineError> {
        let account = self.resolve_account(account).await?;
        let path = self.config.db_path.clone();
        blocking(move || {
            let Some(store) = open_read_only(&path)? else {
                return Ok(None);
            };
            Ok(crate::scan::summary_of(&store, account.id)?)
        })
        .await
    }
}
