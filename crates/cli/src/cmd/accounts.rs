//! Plumbing shared by `auth` and `imap` (spec `docs/specs/03-auth-imap.md` section 9): the database path, the gate
//! of the hidden `--fake-gmail` flag, the engine configuration, the async runtime, the account selector and the
//! human table of mailboxes.
//!
//! This file never calls `EngineConfig::production`: invariant I5 allows that call only in `cmd/auth/mod.rs`,
//! `cmd/imap.rs` and `cmd/scan.rs`, so [`build_config`] receives the production constructor from them.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use whosmailing_bridge::{ConnectedAccount, CredentialState, FolderList, FolderView};
use whosmailing_engine::{Engine, EngineConfig};
use whosmailing_store::Store;

use crate::args::{AccountArgs, EngineArgs};
use crate::error::CliError;
use crate::output::{Align, Table, display_path, sanitize};

/// Whether this binary may honour `--fake-gmail`: built with the CLI feature `fake-endpoints` **and** linked
/// against a `whosmailing-net` that says so. A test build can have the second without the first (Cargo unifies the
/// features of the dev-dependencies), and then the fake code is simply not there.
pub const FAKE_GMAIL_AVAILABLE: bool =
    cfg!(feature = "fake-endpoints") && whosmailing_net::FAKE_ENDPOINTS_COMPILED;

/// Longest tail of the OAuth client id that `auth client` prints.
const CLIENT_ID_TAIL_CHARS: usize = 32;

/// Refuses `--fake-gmail` unless `compiled` (spec 03 section 9.1). A pure function so that the refusal is unit
/// tested with `false` even in a build where the feature is on.
///
/// # Errors
/// [`CliError::Usage`] (exit 2) when `compiled` is `false`.
pub fn check_fake_allowed(compiled: bool) -> Result<(), CliError> {
    if compiled {
        Ok(())
    } else {
        Err(fake_refused())
    }
}

/// The usage error of a refused `--fake-gmail`.
fn fake_refused() -> CliError {
    CliError::Usage(
        "--fake-gmail is only available in a test build (cargo feature `fake-endpoints`);          this build talks to Google only"
            .to_owned(),
    )
}

/// The database to use: `--db` or the per-user default (`Store::default_path`).
///
/// # Errors
/// [`CliError::Usage`] when `--db` is absent and the system has no data directory.
pub fn resolve_db(db: Option<&Path>) -> Result<PathBuf, CliError> {
    match db {
        Some(p) => Ok(p.to_path_buf()),
        None => Store::default_path().ok_or_else(|| {
            CliError::Usage(
                "this system has no per-user data directory: pass --db <PATH>".to_owned(),
            )
        }),
    }
}

/// The engine configuration of a command: the fake Gmail when `--fake-gmail` is given (and allowed), otherwise
/// `production(db)`, which only `cmd/auth/mod.rs`, `cmd/imap.rs` and `cmd/scan.rs` may pass (invariant I5).
///
/// # Errors
/// Exit 2 when `--fake-gmail` is refused or its file is unusable.
pub fn build_config(
    db: PathBuf,
    fake: Option<&Path>,
    production: fn(PathBuf) -> EngineConfig,
) -> Result<EngineConfig, CliError> {
    match fake {
        None => Ok(production(db)),
        Some(file) => {
            check_fake_allowed(FAKE_GMAIL_AVAILABLE)?;
            fake_config(file, db)
        }
    }
}

/// The directory of the plaintext test credentials: `<FILE>.credentials` next to the connection file.
#[cfg(any(feature = "fake-endpoints", test))]
fn credentials_dir(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".credentials");
    PathBuf::from(name)
}

#[cfg(feature = "fake-endpoints")]
fn fake_config(file: &Path, db: PathBuf) -> Result<EngineConfig, CliError> {
    let conn = whosmailing_engine::FakeConnection::from_file(file).map_err(|e| {
        CliError::Usage(format!(
            "cannot use the fake Gmail file {}: {}",
            crate::output::display_path(file),
            e.to_backend_error().message
        ))
    })?;
    let dir = credentials_dir(file);
    std::fs::create_dir_all(&dir).map_err(|e| {
        CliError::Usage(format!(
            "cannot create the test credentials directory {}: {e}",
            crate::output::display_path(&dir)
        ))
    })?;
    Ok(EngineConfig::fake(&conn, &dir, db))
}

/// A build without the feature has no fake code: `build_config` has already refused, this is the safety net.
#[cfg(not(feature = "fake-endpoints"))]
fn fake_config(_file: &Path, _db: PathBuf) -> Result<EngineConfig, CliError> {
    Err(fake_refused())
}

/// Builds the engine of a command from its flags.
///
/// # Errors
/// See [`build_config`] and [`resolve_db`].
pub fn open_engine(
    args: &EngineArgs,
    production: fn(PathBuf) -> EngineConfig,
) -> Result<(Engine, PathBuf), CliError> {
    let db = resolve_db(args.db.as_deref())?;
    let cfg = build_config(db.clone(), args.fake.fake_gmail.as_deref(), production)?;
    Ok((Engine::new(cfg), db))
}

/// Runs `fut` on a fresh runtime with two worker threads (spec 03 section 9: one runtime per command).
///
/// # Errors
/// [`CliError::Internal`] when the runtime cannot be built; otherwise whatever `fut` returns.
pub fn run_async<T>(
    fut: impl std::future::Future<Output = Result<T, CliError>>,
) -> Result<T, CliError> {
    run_async_with(2, fut)
}

/// Runs `fut` on a fresh multi-thread runtime with `workers` worker threads (`scan` sizes it by the machine).
///
/// # Errors
/// [`CliError::Internal`] when the runtime cannot be built; otherwise whatever `fut` returns.
pub fn run_async_with<T>(
    workers: usize,
    fut: impl std::future::Future<Output = Result<T, CliError>>,
) -> Result<T, CliError> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .enable_all()
        .build()
        .map_err(|e| {
            CliError::Internal(anyhow::Error::new(e).context("cannot start the runtime"))
        })?;
    rt.block_on(fut)
}

/// The tail of an OAuth client id for display: at most [`CLIENT_ID_TAIL_CHARS`] characters, with a leading `...`
/// when something was cut. The client id is not secret, but the front of it identifies the Cloud project.
pub fn client_id_tail(id: &str) -> String {
    let n = id.chars().count();
    if n <= CLIENT_ID_TAIL_CHARS {
        return id.to_owned();
    }
    let tail: String = id.chars().skip(n - CLIENT_ID_TAIL_CHARS).collect();
    format!("...{tail}")
}

/// How the user designates an account on the command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selector {
    /// `--email`, canonicalized.
    Email(String),
    /// `--account`.
    Id(u32),
    /// Neither: the database must hold exactly one account.
    Only,
}

impl Selector {
    /// Reads the flags. The address is parsed and lowercased exactly like the engine does.
    ///
    /// # Errors
    /// Exit 2 (`invalidEmail`) when the address is not valid.
    pub fn from_args(a: &AccountArgs, db: &Path) -> Result<Selector, CliError> {
        match (&a.email, a.account) {
            (Some(email), _) => Ok(Selector::Email(canonical_email(email, db)?)),
            (None, Some(id)) => Ok(Selector::Id(id)),
            (None, None) => Ok(Selector::Only),
        }
    }
}

/// The canonical form of an address typed by the user.
///
/// # Errors
/// Exit 2 (`invalidEmail`).
pub fn canonical_email(typed: &str, db: &Path) -> Result<String, CliError> {
    whosmailing_auth::AccountEmail::parse(typed)
        .map(|e| e.as_str().to_owned())
        .map_err(|_| CliError::from_engine(&whosmailing_engine::EngineError::InvalidEmail, db))
}

/// Picks the account a selector designates among the accounts of the database.
///
/// # Errors
/// `accountNotFound` (exit 3) when the address or id is unknown or the database is empty; a usage error
/// (exit 2) when nothing was given and the database holds several accounts.
pub fn pick_account(
    accounts: Vec<ConnectedAccount>,
    selector: &Selector,
) -> Result<ConnectedAccount, CliError> {
    match selector {
        Selector::Email(email) => accounts
            .into_iter()
            .find(|a| a.email.eq_ignore_ascii_case(email))
            .ok_or_else(|| CliError::account_not_found("no account with that address")),
        Selector::Id(id) => accounts
            .into_iter()
            .find(|a| a.id == *id)
            .ok_or_else(|| CliError::account_not_found("no account with that id")),
        Selector::Only => {
            let mut it = accounts.into_iter();
            match (it.next(), it.next()) {
                (Some(only), None) => Ok(only),
                (None, _) => Err(CliError::account_not_found(
                    "this database holds no account; run `whosmailing auth login --email ADDRESS`",
                )),
                (Some(_), Some(_)) => Err(CliError::Usage(
                    "this database holds several accounts: pass --email ADDRESS or --account ID"
                        .to_owned(),
                )),
            }
        }
    }
}

/// Lists the accounts through the engine and picks one.
///
/// # Errors
/// See [`pick_account`]; a database file that does not exist is `accountNotFound` too, with its own message;
/// engine failures map through [`CliError::from_engine`].
pub async fn select_account(
    engine: &Engine,
    selector: &Selector,
    db: &Path,
) -> Result<ConnectedAccount, CliError> {
    let accounts = engine
        .accounts()
        .await
        .map_err(|e| CliError::from_engine(&e, db))?;
    // The engine reads a missing file as "no account yet": say what is really missing.
    if accounts.is_empty() && !db.exists() {
        return Err(CliError::account_not_found(format!(
            "the database file does not exist: {}; sign in first to create it: `whosmailing auth login --email ADDRESS --db PATH`",
            display_path(db)
        )));
    }
    pick_account(accounts, selector)
}

/// `me@gmail.com  (id 1)` with the credential note when the sign-in is gone.
pub fn account_line(a: &ConnectedAccount) -> String {
    let note = match a.credentials {
        CredentialState::Present => "",
        CredentialState::Missing => ", credentials missing",
        CredentialState::Rejected => ", password refused",
    };
    format!("{}  (id {}{note})", sanitize(&a.email), a.id)
}

/// The role column of a mailbox: `inbox`, the SPECIAL-USE role, or `...`.
fn role_label(f: &FolderView) -> String {
    if let Some(role) = f.special_use {
        // The wire name of the role is its camelCase serialization.
        return serde_json::to_value(role)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| "?".to_owned());
    }
    if f.is_inbox {
        "inbox".to_owned()
    } else {
        "...".to_owned()
    }
}

/// Human table of a [`FolderList`] (spec section 9.1): role, name, then the roles Gmail did not list. Names come
/// from the server: every cell is escaped by `Table::row`.
pub fn render_folders(list: &FolderList) -> String {
    let mut table = Table::new(&[("ROLE", Align::Left), ("NAME", Align::Left)]);
    for f in &list.folders {
        let name = if f.selectable {
            f.name.clone()
        } else {
            format!("{}  (not selectable)", f.name)
        };
        table.row(vec![role_label(f), name]);
    }
    let mut out = String::new();
    table.render(&mut out);
    if !list.missing_special_use.is_empty() {
        let names: Vec<String> = list
            .missing_special_use
            .iter()
            .map(|r| {
                serde_json::to_value(r)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default()
            })
            .collect();
        let _ = writeln!(
            out,
            "missing special-use folders: {} (hidden in the Gmail IMAP settings: a scan would be incomplete)",
            names.join(", ")
        );
    }
    if list.dropped > 0 {
        let _ = writeln!(
            out,
            "{} mailbox names were dropped (undecodable, invisible characters or too long)",
            list.dropped
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use whosmailing_bridge::SpecialUse;

    fn acct(id: u32, email: &str) -> ConnectedAccount {
        ConnectedAccount {
            id,
            email: email.to_owned(),
            method: whosmailing_bridge::AccountMethod::OAuth,
            credentials: CredentialState::Present,
            scan: None,
        }
    }

    fn folder(name: &str, role: Option<SpecialUse>, inbox: bool, selectable: bool) -> FolderView {
        FolderView {
            name: name.to_owned(),
            wire_name: name.to_owned(),
            delimiter: Some("/".to_owned()),
            special_use: role,
            is_inbox: inbox,
            selectable,
        }
    }

    #[test]
    fn fake_gmail_is_refused_when_not_compiled() {
        let e = check_fake_allowed(false).unwrap_err();
        assert_eq!(e.exit_code(), 2);
        assert!(e.message().contains("--fake-gmail"));
        assert!(check_fake_allowed(true).is_ok());
    }

    /// The constant is the conjunction of two compile-time facts; without the CLI feature it is `false`, which
    /// `make check-net` keeps true of every release graph.
    #[cfg(not(feature = "fake-endpoints"))]
    #[test]
    fn a_default_build_cannot_honour_the_fake_flag() {
        const { assert!(!FAKE_GMAIL_AVAILABLE) };
    }

    #[test]
    fn credentials_dir_sits_next_to_the_file() {
        let d = credentials_dir(Path::new("a b/fake.json"));
        assert_eq!(d, PathBuf::from("a b/fake.json.credentials"));
    }

    #[test]
    fn client_id_tail_cuts_long_ids_only() {
        assert_eq!(client_id_tail("fake-client-id"), "fake-client-id");
        let long = format!(
            "123456789012-abcdefghijklmnop{}",
            ".apps.googleusercontent.com"
        );
        let tail = client_id_tail(&long);
        assert!(tail.starts_with("..."));
        assert_eq!(tail.chars().count(), CLIENT_ID_TAIL_CHARS + 3);
        assert!(tail.ends_with(".apps.googleusercontent.com"));
        assert!(!tail.contains("123456789012"));
    }

    #[test]
    fn the_only_account_is_picked_without_a_selector() {
        let a = pick_account(vec![acct(1, "a@gmail.com")], &Selector::Only).unwrap();
        assert_eq!(a.id, 1);
    }

    #[test]
    fn no_account_is_exit_3_and_two_accounts_are_exit_2() {
        let none = pick_account(vec![], &Selector::Only).unwrap_err();
        assert_eq!((none.code(), none.exit_code()), ("accountNotFound", 3));
        let two = pick_account(
            vec![acct(1, "a@gmail.com"), acct(2, "b@gmail.com")],
            &Selector::Only,
        )
        .unwrap_err();
        assert_eq!(two.exit_code(), 2);
        assert!(two.message().contains("--email"));
    }

    #[test]
    fn a_selector_finds_by_address_or_id_and_reports_unknowns() {
        let accounts = vec![acct(1, "a@gmail.com"), acct(7, "b@gmail.com")];
        let by_email = pick_account(accounts.clone(), &Selector::Email("b@gmail.com".into()));
        assert_eq!(by_email.unwrap().id, 7);
        let by_id = pick_account(accounts.clone(), &Selector::Id(1));
        assert_eq!(by_id.unwrap().email, "a@gmail.com");
        let unknown = pick_account(accounts, &Selector::Id(2)).unwrap_err();
        assert_eq!(
            (unknown.code(), unknown.exit_code()),
            ("accountNotFound", 3)
        );
    }

    #[test]
    fn folder_table_follows_the_spec_layout_and_escapes_names() {
        let list = FolderList {
            folders: vec![
                folder("INBOX", None, true, true),
                folder(
                    "[Gmail]/Tous les messages",
                    Some(SpecialUse::All),
                    false,
                    true,
                ),
                folder("Work/\u{1b}[31mred", None, false, true),
                folder("[Gmail]", None, false, false),
            ],
            missing_special_use: vec![SpecialUse::Junk],
            dropped: 2,
            capabilities: vec![],
        };
        let text = render_folders(&list);
        assert!(text.starts_with("ROLE"), "{text}");
        assert!(text.contains("inbox  INBOX"), "{text}");
        assert!(text.contains("all    [Gmail]/Tous les messages"), "{text}");
        assert!(text.contains("...    Work/\\u{1b}[31mred"), "{text}");
        assert!(text.contains("(not selectable)"), "{text}");
        assert!(text.contains("missing special-use folders: junk"), "{text}");
        assert!(text.contains("2 mailbox names were dropped"), "{text}");
        assert!(!text.contains('\u{1b}'));
    }

    #[test]
    fn account_line_notes_missing_credentials() {
        let mut a = acct(3, "me@gmail.com");
        assert_eq!(account_line(&a), "me@gmail.com  (id 3)");
        a.credentials = CredentialState::Missing;
        assert_eq!(
            account_line(&a),
            "me@gmail.com  (id 3, credentials missing)"
        );
    }
}
