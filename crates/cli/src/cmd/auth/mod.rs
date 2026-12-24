//! `whosmailing auth client|login|status|logout` (spec `docs/specs/03-auth-imap.md` section 9).
//!
//! Everything goes through `whosmailing-engine`; the CLI only parses flags, shows the authorization URL on stderr,
//! watches Ctrl-C and prints the DTOs the engine returns (the same ones the desktop UI receives). No token ever
//! reaches this file: the engine returns none, and the one `Secret` in sight (the OAuth client secret) is never
//! read here.
//!
//! This file and `cmd/imap.rs` are the only callers of `EngineConfig::production` (invariant I5).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use whosmailing_auth::{
    AppPassword, AuthError, ClientSource, ConfigProblem, ImportError, OAuthClient,
    import_client_file,
};
use whosmailing_bridge::{
    AccountMethod, ConnectedAccount, CredentialState, FolderList, LoginPhase, LoginStatus,
    LogoutResult, ReplacedAccess, TokenStatusReason, TokenStatusView,
};
use whosmailing_engine::{
    AccountRef, BrowserMode, Engine, EngineConfig, EngineError, LoginHandle, LoginOptions,
};

use crate::args::{AuthClientArgs, AuthCommand, AuthLoginArgs, AuthLogoutArgs, AuthStatusArgs};
use crate::cmd::accounts::{
    Selector, account_line, build_config, canonical_email, client_id_tail, open_engine,
    pick_account, render_folders, run_async,
};
mod password_input;

use crate::error::CliError;
use crate::output::{Align, Table, display_path, emit, emit_json, fmt_int, sanitize};
pub use password_input::guard_arguments;

/// How often the login loop looks at the handle (URL ready, terminal phase, Ctrl-C).
const LOGIN_POLL: Duration = Duration::from_millis(100);

/// Runs an `auth` sub-command.
///
/// # Errors
/// Any [`CliError`]: usage (2), store (3), authentication (6), network (7), IMAP (8).
pub fn run(cmd: &AuthCommand, json: bool) -> Result<(), CliError> {
    match cmd {
        AuthCommand::Client(a) => client(a, json),
        AuthCommand::Login(a) => login(a, json),
        AuthCommand::Status(a) => status(a, json),
        AuthCommand::Logout(a) => logout(a, json),
    }
}

/// Where the OAuth client was found, for `auth client` and the `clientSource` of `auth login`.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ClientOrigin {
    /// The environment variables.
    Env,
    /// The file at this path.
    File(PathBuf),
    /// The fake Gmail's client (test build).
    Fake,
    /// Nothing is configured.
    None,
}

impl ClientOrigin {
    /// The `source` field.
    fn label(&self) -> &'static str {
        match self {
            Self::Env => "env",
            Self::File(_) => "file",
            Self::Fake => "fake",
            Self::None => "none",
        }
    }
}

/// Resolves the OAuth client the way the engine will (environment, then file) and reports where it came from.
fn resolve_client() -> Result<(OAuthClient, ClientOrigin), AuthError> {
    let (client, source) = OAuthClient::resolve(
        &|name| std::env::var(name).ok(),
        OAuthClient::default_file().as_deref(),
    )?;
    let origin = match source {
        ClientSource::Env => ClientOrigin::Env,
        ClientSource::File(path) => ClientOrigin::File(path),
    };
    Ok((client, origin))
}

/// JSON of `auth client`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ClientReport {
    /// `env`, `file`, `none` (or `fake` in a test build).
    source: &'static str,
    /// The file, for `file`.
    path: Option<String>,
    /// The tail of the client id; never the secret.
    client_id_suffix: Option<String>,
}

/// JSON of `auth client --import`: where the file went, never a secret.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ImportReportJson {
    imported: bool,
    folder: String,
    file: String,
    replaced: bool,
    client_id_suffix: String,
}

/// `auth client --import FILE` (spec 08 P8): validate the download, write `oauth-client.json` privately, print the
/// folder. The secret is read by `whosmailing-auth` and goes only to the one output file.
fn import_client(source: &Path, config_dir: Option<&Path>, json: bool) -> Result<(), CliError> {
    let dir = match config_dir {
        Some(d) => d.to_path_buf(),
        None => OAuthClient::default_file()
            .and_then(|f| f.parent().map(Path::to_path_buf))
            .ok_or_else(|| CliError::Usage("the config folder cannot be determined".to_owned()))?,
    };
    let report = import_client_file(source, &dir).map_err(|e| match e {
        ImportError::WriteFailed => CliError::store("io", e.to_string()),
        other => CliError::Usage(format!("{other}; nothing was written")),
    })?;
    let out = ImportReportJson {
        imported: true,
        folder: dir.to_string_lossy().into_owned(),
        file: report.file.to_string_lossy().into_owned(),
        replaced: report.replaced,
        client_id_suffix: client_id_tail(&report.client_id),
    };
    if json {
        return emit_json(&out);
    }
    let mut text = String::new();
    let _ = writeln!(
        text,
        "OAuth client imported ({}): {}",
        if report.replaced { "replaced" } else { "new" },
        display_path(&report.file)
    );
    let _ = writeln!(text, "Config folder: {}", display_path(&dir));
    let _ = writeln!(text, "Client id: {}", sanitize(&out.client_id_suffix));
    let _ = writeln!(
        text,
        "The client secret is never printed. The file you downloaded still holds it: delete that download \
         once you no longer need it (WhosMailing never deletes it for you)."
    );
    emit(&text)
}

fn client(a: &AuthClientArgs, json: bool) -> Result<(), CliError> {
    if let Some(source) = a.import.as_deref() {
        return import_client(source, a.config_dir.as_deref(), json);
    }
    let (origin, id) = match a.fake.fake_gmail.as_deref() {
        Some(file) => {
            // The same gate and file reading as every other command; the client is the fake's.
            let cfg = build_config(PathBuf::new(), Some(file), EngineConfig::production)?;
            (
                ClientOrigin::Fake,
                cfg.client.as_ref().map(|c| c.id.clone()),
            )
        }
        None => match resolve_client() {
            Ok((c, origin)) => (origin, Some(c.id.clone())),
            Err(AuthError::NotConfigured(ConfigProblem::Missing)) => (ClientOrigin::None, None),
            Err(e) => {
                return Err(CliError::from_engine(&EngineError::Auth(e), Path::new("")));
            }
        },
    };
    let report = ClientReport {
        source: origin.label(),
        path: match &origin {
            ClientOrigin::File(p) => Some(p.to_string_lossy().into_owned()),
            _ => None,
        },
        client_id_suffix: id.as_deref().map(client_id_tail),
    };
    if json {
        return emit_json(&report);
    }
    let mut out = String::new();
    match &origin {
        ClientOrigin::Env => {
            let _ = writeln!(
                out,
                "OAuth client: environment (WHOSMAILING_GOOGLE_CLIENT_ID, WHOSMAILING_GOOGLE_CLIENT_SECRET)"
            );
        }
        ClientOrigin::File(p) => {
            let _ = writeln!(out, "OAuth client: file {}", display_path(p));
        }
        ClientOrigin::Fake => {
            let _ = writeln!(out, "OAuth client: the fake Gmail's (test build)");
        }
        ClientOrigin::None => {
            let _ = writeln!(
                out,
                "OAuth client: none. Set WHOSMAILING_GOOGLE_CLIENT_ID and WHOSMAILING_GOOGLE_CLIENT_SECRET, or save \
                 the downloaded file as oauth-client.json in the WhosMailing config folder (see GOOGLE-SETUP.md: in \
                 docs/ of the source, beside the program in a package)."
            );
            if let Some(p) = OAuthClient::default_file() {
                let _ = writeln!(out, "Expected file: {}", display_path(&p));
            }
        }
    }
    if let Some(tail) = &report.client_id_suffix {
        let _ = writeln!(out, "Client id: {}", sanitize(tail));
    }
    emit(&out)
}

/// JSON of `auth login`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LoginReport<'a> {
    account: &'a ConnectedAccount,
    folders: &'a FolderList,
    /// The database path as resolved.
    database: String,
    /// `true` when this login created the file.
    created_database: bool,
    /// Where the OAuth client came from.
    client_source: Option<&'static str>,
}

/// `true` when no phase can follow `phase`.
fn is_terminal(phase: LoginPhase) -> bool {
    matches!(
        phase,
        LoginPhase::Done | LoginPhase::Failed | LoginPhase::Cancelled
    )
}

/// Prints the authorization URL on stderr: a sentence, or one JSON event with `--json` so stdout stays a single
/// document.
fn announce_url(url: &str, json: bool, browser: BrowserMode, timeout: Duration) {
    if json {
        let event = serde_json::json!({"event": "authUrl", "url": url});
        eprintln!("{event}");
        return;
    }
    let url = sanitize(url);
    match browser {
        BrowserMode::Skip => eprintln!("Open this URL in your browser: {url}"),
        _ => eprintln!("Open this URL if your browser does not open: {url}"),
    }
    eprintln!(
        "Waiting for the authorization (up to {} s). Press Ctrl-C to cancel.",
        timeout.as_secs()
    );
}

/// Starts the login, shows the URL, watches Ctrl-C and returns the final status.
async fn drive_login(
    engine: &Engine,
    email: &str,
    opts: LoginOptions,
    json: bool,
    db: &Path,
) -> Result<LoginStatus, CliError> {
    let handle: LoginHandle = engine
        .start_login(email, opts)
        .await
        .map_err(|e| CliError::from_engine(&e, db))?;
    watch_login(handle, opts, json, db).await
}

/// Starts an app-password login (no URL, no browser) and watches it like [`drive_login`].
async fn drive_password_login(
    engine: &Engine,
    email: &str,
    password: AppPassword,
    json: bool,
    db: &Path,
) -> Result<LoginStatus, CliError> {
    let opts = LoginOptions {
        browser: BrowserMode::Skip,
        ..LoginOptions::default()
    };
    let handle: LoginHandle = engine
        .start_app_password_login(email, password, opts)
        .await
        .map_err(|e| CliError::from_engine(&e, db))?;
    watch_login(handle, opts, json, db).await
}

/// Polls a started login until it ends; Ctrl-C cancels it (an app-password login honours that until the keyring
/// write).
async fn watch_login(
    handle: LoginHandle,
    opts: LoginOptions,
    json: bool,
    db: &Path,
) -> Result<LoginStatus, CliError> {
    // One listener for the whole wait: a signal between two polls must not be lost.
    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);
    let mut listening = true;
    let mut url_shown = false;
    loop {
        if !url_shown && let Some(url) = handle.auth_url() {
            announce_url(url.as_str(), json, opts.browser, opts.timeout);
            url_shown = true;
        }
        if is_terminal(handle.status().phase) {
            break;
        }
        tokio::select! {
            r = &mut ctrl_c, if listening => {
                listening = false;
                match r {
                    Ok(()) => handle.cancel(),
                    Err(e) => eprintln!("warning: cannot listen for Ctrl-C: {e}"),
                }
            }
            () = tokio::time::sleep(LOGIN_POLL) => {}
        }
    }
    handle
        .wait()
        .await
        .map_err(|e| CliError::from_engine(&e, db))
}

fn login(a: &AuthLoginArgs, json: bool) -> Result<(), CliError> {
    // An app password is read and validated first: a bad one touches no network, keyring or database (I62).
    let password = if a.app_password_stdin {
        Some(password_input::from_stdin()?)
    } else if a.app_password_prompt {
        Some(password_input::from_prompt()?)
    } else {
        None
    };
    let (engine, db) = open_engine(&a.engine, EngineConfig::production)?;
    let created_database = !db.exists();
    let client_source = if password.is_some() {
        Some(ClientOrigin::None.label())
    } else if a.engine.fake.fake_gmail.is_some() {
        Some(ClientOrigin::Fake.label())
    } else {
        resolve_client().ok().map(|(_, origin)| origin.label())
    };
    let opts = LoginOptions {
        browser: if a.no_browser {
            BrowserMode::Skip
        } else {
            BrowserMode::Try
        },
        timeout: Duration::from_secs(a.timeout),
    };
    let status = match password {
        Some(password) => run_async(drive_password_login(&engine, &a.email, password, json, &db))?,
        None => run_async(drive_login(&engine, &a.email, opts, json, &db))?,
    };
    let (Some(account), Some(folders)) = (status.account.as_ref(), status.folders.as_ref()) else {
        return Err(CliError::Internal(anyhow::anyhow!(
            "the login finished without an account or a folder list"
        )));
    };
    let report = LoginReport {
        account,
        folders,
        database: db.to_string_lossy().into_owned(),
        created_database,
        client_source,
    };
    // A method switch: what became of the old access, on stderr in both modes (spec 09 D4).
    if let Some(note) = status.replaced.as_ref().and_then(replaced_note) {
        eprintln!("{note}");
    }
    if json {
        return emit_json(&report);
    }
    let mut out = String::new();
    let _ = writeln!(out, "account  {}", account_line(account));
    let _ = writeln!(
        out,
        "database: {}{}",
        display_path(&db),
        if created_database { " (created)" } else { "" }
    );
    out.push_str(&render_folders(folders));
    emit(&out)
}

/// The stderr note after a login that switched the method of the account (spec 09 D4): what is left of the old
/// access. `None` when nothing is left to do (an old Google grant that Google confirmed revoked and a local entry
/// removed). No URL is named, only the place in the user's Google account.
fn replaced_note(r: &ReplacedAccess) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    match r.method {
        AccountMethod::AppPassword => parts.push(
            "the previous app password is still valid until you delete it on the App passwords page of your \
             Google account: WhosMailing cannot revoke it",
        ),
        _ if !r.revoked_at_google => parts.push(
            "Google did not confirm that the previous sign-in was revoked: remove WhosMailing from the third-party \
             access of your Google account (Security) so that the old grant stops working",
        ),
        _ => {}
    }
    if !r.removed_here {
        parts.push("the old credential could not be removed from this computer");
    }
    if parts.is_empty() {
        None
    } else {
        Some(format!("note: {}.", parts.join("; ")))
    }
}

/// One account of `auth status`.
#[derive(Debug, Serialize)]
struct StatusEntry {
    account: ConnectedAccount,
    /// `None` without `--check`, or when the credentials are missing (nothing to refresh).
    token: Option<TokenStatusView>,
}

/// JSON of `auth status`.
#[derive(Debug, Serialize)]
struct StatusReport {
    database: String,
    accounts: Vec<StatusEntry>,
}

/// The TOKEN column of `auth status`.
fn token_text(entry: &StatusEntry, checked: bool) -> String {
    let app_password = entry.account.method == AccountMethod::AppPassword;
    match entry.account.credentials {
        CredentialState::Missing => return "no credentials: sign in again".to_owned(),
        CredentialState::Rejected => {
            return "Gmail refused the password: sign in again with a new one".to_owned();
        }
        CredentialState::Present => {}
    }
    match (&entry.token, checked) {
        (None, false) => "not checked (use --check)".to_owned(),
        (None, true) => "-".to_owned(),
        (Some(t), _) if t.valid => match t.expires_in_secs {
            Some(s) => format!("valid, expires in {} s", fmt_int(u64::from(s))),
            None => "valid".to_owned(),
        },
        (Some(t), _) => match t.reason {
            Some(TokenStatusReason::Revoked) if app_password => {
                "refused or missing: sign in again with a new app password".to_owned()
            }
            Some(TokenStatusReason::Revoked) => "revoked or expired: sign in again".to_owned(),
            Some(TokenStatusReason::Unreachable) => "unknown: Google is unreachable".to_owned(),
            None => "invalid".to_owned(),
        },
    }
}

fn status(a: &AuthStatusArgs, json: bool) -> Result<(), CliError> {
    let (engine, db) = open_engine(&a.engine, EngineConfig::production)?;
    let selector = match &a.email {
        Some(email) => Some(Selector::Email(canonical_email(email, &db)?)),
        None => None,
    };
    let entries = run_async(async {
        let mut accounts = engine
            .accounts()
            .await
            .map_err(|e| CliError::from_engine(&e, &db))?;
        if let Some(sel) = &selector {
            accounts = vec![pick_account(accounts, sel)?];
        }
        let mut entries = Vec::with_capacity(accounts.len());
        for account in accounts {
            let token = if a.check && account.credentials == CredentialState::Present {
                let t = engine
                    .token_status(AccountRef::Id(account.id))
                    .await
                    .map_err(|e| CliError::from_engine(&e, &db))?;
                Some(t)
            } else {
                None
            };
            entries.push(StatusEntry { account, token });
        }
        Ok(entries)
    })?;
    let report = StatusReport {
        database: db.to_string_lossy().into_owned(),
        accounts: entries,
    };
    if json {
        return emit_json(&report);
    }
    let mut out = String::new();
    let _ = writeln!(out, "database: {}", display_path(&db));
    if report.accounts.is_empty() {
        let _ = writeln!(
            out,
            "no account; run `whosmailing auth login --email ADDRESS`"
        );
        return emit(&out);
    }
    let mut table = Table::new(&[
        ("ID", Align::Right),
        ("EMAIL", Align::Left),
        ("METHOD", Align::Left),
        ("CREDENTIALS", Align::Left),
        ("TOKEN", Align::Left),
    ]);
    for e in &report.accounts {
        let creds = match e.account.credentials {
            CredentialState::Present => "present",
            CredentialState::Missing => "missing",
            CredentialState::Rejected => "rejected",
        };
        table.row(vec![
            e.account.id.to_string(),
            e.account.email.clone(),
            match e.account.method {
                AccountMethod::AppPassword => "app password",
                _ => "google",
            }
            .to_owned(),
            creds.to_owned(),
            token_text(e, a.check),
        ]);
    }
    table.render(&mut out);
    emit(&out)
}

/// JSON of `auth logout`: `LogoutResult` plus the address.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LogoutReport {
    email: String,
    #[serde(flatten)]
    result: LogoutResult,
}

/// The stderr note of `auth logout` for an app-password account: Google offers an IMAP client no way to revoke it.
const APP_PASSWORD_NOTE: &str = "note: WhosMailing cannot revoke an app password. To remove it at Google, open the app passwords page of your Google account (Security, 2-Step Verification, App passwords) and delete the one you created for WhosMailing.";

fn logout(a: &AuthLogoutArgs, json: bool) -> Result<(), CliError> {
    let (engine, db) = open_engine(&a.engine, EngineConfig::production)?;
    let email = canonical_email(&a.email, &db)?;
    let result = run_async(async {
        engine
            .logout(AccountRef::Email(email.clone()))
            .await
            .map_err(|e| CliError::from_engine(&e, &db))
    })?;
    let report = LogoutReport { email, result };
    if json {
        emit_json(&report)?;
        if result.method == AccountMethod::AppPassword {
            eprintln!("{APP_PASSWORD_NOTE}");
        }
        return Ok(());
    }
    let yes_no = |b: bool| if b { "yes" } else { "no" };
    let mut out = String::new();
    let _ = writeln!(out, "account  {}", sanitize(&report.email));
    if result.method == AccountMethod::AppPassword {
        let _ = writeln!(
            out,
            "local app password deleted: {}",
            yes_no(result.credentials_deleted)
        );
        emit(&out)?;
        eprintln!("{APP_PASSWORD_NOTE}");
        return Ok(());
    }
    let _ = writeln!(out, "access revoked at Google: {}", yes_no(result.revoked));
    let _ = writeln!(
        out,
        "local credentials deleted: {}",
        yes_no(result.credentials_deleted)
    );
    if !result.revoked {
        let _ = writeln!(
            out,
            "Google did not confirm the revocation (unreachable, or the grant was already gone). The local \
             credentials are removed; to be sure, remove WhosMailing from the third-party access list in your \
             Google account settings."
        );
    }
    emit(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(creds: CredentialState, token: Option<TokenStatusView>) -> StatusEntry {
        StatusEntry {
            account: ConnectedAccount {
                id: 1,
                email: "me@gmail.com".to_owned(),
                method: whosmailing_bridge::AccountMethod::OAuth,
                credentials: creds,
                scan: None,
            },
            token,
        }
    }

    #[test]
    fn terminal_phases() {
        assert!(is_terminal(LoginPhase::Done));
        assert!(is_terminal(LoginPhase::Failed));
        assert!(is_terminal(LoginPhase::Cancelled));
        assert!(!is_terminal(LoginPhase::WaitingForBrowser));
        assert!(!is_terminal(LoginPhase::CheckingMailbox));
    }

    #[test]
    fn origin_labels_are_the_wire_words() {
        assert_eq!(ClientOrigin::Env.label(), "env");
        assert_eq!(ClientOrigin::File(PathBuf::from("x")).label(), "file");
        assert_eq!(ClientOrigin::None.label(), "none");
    }

    #[test]
    fn token_column_covers_every_state() {
        let ok = TokenStatusView {
            valid: true,
            expires_in_secs: Some(3599),
            reason: None,
        };
        let revoked = TokenStatusView {
            valid: false,
            expires_in_secs: None,
            reason: Some(TokenStatusReason::Revoked),
        };
        let unreachable = TokenStatusView {
            valid: false,
            expires_in_secs: None,
            reason: Some(TokenStatusReason::Unreachable),
        };
        let present = CredentialState::Present;
        assert_eq!(
            token_text(&entry(present, None), false),
            "not checked (use --check)"
        );
        assert_eq!(
            token_text(&entry(present, Some(ok)), true),
            "valid, expires in 3,599 s"
        );
        assert!(token_text(&entry(present, Some(revoked)), true).starts_with("revoked"));
        assert!(token_text(&entry(present, Some(unreachable)), true).contains("unreachable"));
        assert!(token_text(&entry(CredentialState::Missing, None), true).contains("sign in again"));
    }

    #[test]
    fn logout_report_flattens_the_result() {
        let r = LogoutReport {
            email: "me@gmail.com".to_owned(),
            result: LogoutResult {
                revoked: true,
                credentials_deleted: true,
                method: whosmailing_bridge::AccountMethod::OAuth,
            },
        };
        assert_eq!(
            serde_json::to_string(&r).unwrap(),
            r#"{"email":"me@gmail.com","revoked":true,"credentialsDeleted":true,"method":"oauth"}"#
        );
    }

    #[test]
    fn client_report_shape_never_has_a_secret_field() {
        let r = ClientReport {
            source: "env",
            path: None,
            client_id_suffix: Some("...apps.googleusercontent.com".to_owned()),
        };
        assert_eq!(
            serde_json::to_string(&r).unwrap(),
            r#"{"source":"env","path":null,"clientIdSuffix":"...apps.googleusercontent.com"}"#
        );
    }

    #[test]
    fn the_replaced_note_says_what_is_left_of_the_old_access() {
        let r = |method, removed_here, revoked_at_google| ReplacedAccess {
            method,
            removed_here,
            revoked_at_google,
        };
        let app = replaced_note(&r(AccountMethod::AppPassword, true, false)).expect("note");
        assert!(
            app.contains("still valid") && app.contains("App passwords page"),
            "{app}"
        );
        assert!(!app.contains("computer"), "{app}");
        let grant = replaced_note(&r(AccountMethod::OAuth, true, false)).expect("note");
        assert!(grant.contains("did not confirm"), "{grant}");
        assert!(replaced_note(&r(AccountMethod::OAuth, true, true)).is_none());
        let local = replaced_note(&r(AccountMethod::OAuth, false, true)).expect("note");
        assert!(
            local.contains("could not be removed from this computer"),
            "{local}"
        );
        assert!(!local.contains("http"), "no URL is ever printed");
    }
}
