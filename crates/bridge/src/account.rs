//! Account wire types of step 3 (spec 03-auth-imap.md section 8.1): the connected Gmail accounts, the login
//! progress, the folder list, the `EXAMINE` counters and the token status.
//!
//! Plain serde data, camelCase JSON, `Option` always serialized (as `null`). **No field holds a token, an
//! authorization URL, a client secret or a filesystem path** (invariant I9): the engine builds these types
//! from its domain values and the shell and the CLI print them as they are. `ConnectedAccount` is distinct from
//! `AccountInfo` of `source.rs` (a data source of the loaded model).
//!
//! Every server-provided string (`FolderView::name`, `wire_name`) is sanitized and clipped by the engine
//! (`view.rs`) before it reaches one of these types: the types themselves only carry the data.

use serde::{Deserialize, Serialize};

use crate::error::BackendError;
use crate::scan::ScanSummary;

/// A SPECIAL-USE role of a mailbox (RFC 6154), read from the `LIST` attribute, never from the name.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum SpecialUse {
    /// `\All`: every message (Gmail "All Mail").
    All,
    /// `\Archive`.
    Archive,
    /// `\Drafts`.
    Drafts,
    /// `\Flagged` (Gmail "Starred").
    Flagged,
    /// `\Important`.
    Important,
    /// `\Junk` (Spam).
    Junk,
    /// `\Sent`.
    Sent,
    /// `\Trash`.
    Trash,
}

/// One mailbox of the account, as shown to the user.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct FolderView {
    /// The decoded name, sanitized and clipped to 256 characters.
    pub name: String,
    /// The name as sent on the wire (ASCII, modified UTF-7), sanitized and clipped like `name`.
    pub wire_name: String,
    /// The hierarchy delimiter, when the server gives one.
    pub delimiter: Option<String>,
    /// The role, when the server declares one.
    pub special_use: Option<SpecialUse>,
    /// Whether this is `INBOX`.
    pub is_inbox: bool,
    /// `false` for `\Noselect` and `\NonExistent` mailboxes.
    pub selectable: bool,
}

/// The `LIST` result of one account.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct FolderList {
    /// The kept mailboxes, in server order.
    pub folders: Vec<FolderView>,
    /// Expected roles (`all`, `sent`, `trash`, `junk`, `drafts`) that no mailbox carries: the Gmail "Show in
    /// IMAP" setting hides them, and a scan would be partial.
    pub missing_special_use: Vec<SpecialUse>,
    /// Mailboxes dropped because their name was undecodable, invisible, over-long or duplicated.
    pub dropped: u32,
    /// The server capabilities (uppercase, sorted).
    pub capabilities: Vec<String>,
}

/// How an account signs in (spec 09 D4, D15): through Google's OAuth consent page or with an app password. One
/// method per account; an account stored before step 9 is `oauth`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum AccountMethod {
    /// `AUTHENTICATE XOAUTH2` with a token from Google's consent flow.
    #[serde(rename = "oauth")]
    OAuth,
    /// `AUTHENTICATE PLAIN` with a Google app password.
    AppPassword,
}

/// Whether the credential of an account (a refresh token or an app password) is usable.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum CredentialState {
    /// A usable entry exists.
    Present,
    /// No entry, or an unreadable one: the account needs a new login.
    Missing,
    /// Gmail refused the stored app password during this run of the program (kept in memory only, spec 09 D13):
    /// the account needs a new password. Never reported for an OAuth account.
    Rejected,
}

/// A Gmail account known to the store.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct ConnectedAccount {
    /// `accounts.id` of the store.
    pub id: u32,
    /// The lowercase address, sanitized.
    pub email: String,
    /// How the account signs in (`oauth` when the store has no mark).
    pub method: AccountMethod,
    /// The state of its credential: the refresh token or the app password.
    pub credentials: CredentialState,
    /// What the database says about its scan; `null` = never scanned (step 4, spec 04 section 8.1). Local: the
    /// account list never touches the network.
    pub scan: Option<ScanSummary>,
}

/// The phase of the login state machine.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum LoginPhase {
    /// No login yet.
    Idle,
    /// Validating the address, binding the loopback listener, opening the browser.
    Starting,
    /// Waiting for the user's consent in the browser.
    WaitingForBrowser,
    /// Exchanging the authorization code for tokens.
    ExchangingCode,
    /// Connecting to IMAP and listing the mailboxes.
    CheckingMailbox,
    /// The account is saved.
    Done,
    /// The login failed (see `LoginStatus::error`).
    Failed,
    /// The user cancelled it.
    Cancelled,
}

/// The request of `account_login_start`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct LoginRequest {
    /// The Gmail address, as typed.
    pub email: String,
}

/// A snapshot of the login state machine. Never holds the authorization URL.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct LoginStatus {
    /// Where the login is.
    pub phase: LoginPhase,
    /// Seconds since the login started.
    pub elapsed_secs: u32,
    /// Seconds the login may wait for the browser.
    pub timeout_secs: u32,
    /// The saved account, in phase `done`.
    pub account: Option<ConnectedAccount>,
    /// The folders read during the mailbox check, in phase `done`.
    pub folders: Option<FolderList>,
    /// Why the login ended, in phase `failed` or `cancelled`.
    pub error: Option<BackendError>,
    /// In phase `done`, what happened to the access this login replaced (a method switch, spec 09 D4); `null`
    /// when the address had no account or already used this method.
    pub replaced: Option<ReplacedAccess>,
}

/// What became of the old access of an account whose method was switched. Best effort: the login never fails
/// because of it, so a `false` here is a thing to tell the user, not an error.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct ReplacedAccess {
    /// The method the account had before the switch.
    pub method: AccountMethod,
    /// Whether no old credential (refresh token or app password) is left on this computer: `true` when it was
    /// deleted or when there was none, `false` only when the deletion failed.
    pub removed_here: bool,
    /// Whether Google confirmed that the old OAuth grant is revoked. Always `false` for an old app password:
    /// WhosMailing cannot revoke one, the user does it on Google's page.
    pub revoked_at_google: bool,
}

/// What `account_logout` did.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct LogoutResult {
    /// Whether Google confirmed the revocation (`false`: unreachable, revoke by hand).
    pub revoked: bool,
    /// Whether a local credential entry was removed.
    pub credentials_deleted: bool,
    /// The method of the account that was signed out: an app password cannot be revoked by WhosMailing, so for
    /// `appPassword` `revoked` is always `false`.
    pub method: AccountMethod,
}

/// The counters of one `EXAMINE`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct ExamineView {
    /// The account.
    pub account: ConnectedAccount,
    /// The mailbox that was examined.
    pub mailbox: FolderView,
    /// Whether the server answered `[READ-ONLY]` (always expected).
    pub read_only: bool,
    /// `EXISTS`.
    pub exists: u32,
    /// `RECENT`.
    pub recent: u32,
    /// `UIDVALIDITY`.
    pub uid_validity: u32,
    /// `UIDNEXT`.
    pub uid_next: u32,
    /// `HIGHESTMODSEQ`, below 2^53, when the server reports it.
    #[serde(rename = "highestModSeq")]
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub highest_modseq: Option<u64>,
    /// The server capabilities (uppercase, sorted).
    pub capabilities: Vec<String>,
}

/// Why a token is not usable.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub enum TokenStatusReason {
    /// Google refused the refresh token (`invalid_grant`): expired, revoked or password changed.
    Revoked,
    /// The check could not reach Google, or the credentials could not be read.
    Unreachable,
}

/// The result of one token refresh (`auth status --check`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct TokenStatusView {
    /// Whether a fresh access token was obtained.
    pub valid: bool,
    /// Seconds before the access token expires, when valid.
    pub expires_in_secs: Option<u32>,
    /// Why the token is not valid.
    pub reason: Option<TokenStatusReason>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account() -> ConnectedAccount {
        ConnectedAccount {
            id: 1,
            email: "me@gmail.com".to_owned(),
            method: AccountMethod::OAuth,
            credentials: CredentialState::Present,
            scan: None,
        }
    }

    #[test]
    fn the_method_and_the_rejected_state_have_their_wire_words() {
        for (method, word) in [
            (AccountMethod::OAuth, "oauth"),
            (AccountMethod::AppPassword, "appPassword"),
        ] {
            assert_eq!(
                serde_json::to_string(&method).unwrap(),
                format!("\"{word}\"")
            );
            let back: AccountMethod = serde_json::from_str(&format!("\"{word}\"")).unwrap();
            assert_eq!(back, method);
        }
        assert_eq!(
            serde_json::to_string(&CredentialState::Rejected).unwrap(),
            "\"rejected\""
        );
        // An unknown method is a deserialization error, never a default (spec 15, bridge row).
        for bad in ["\"OAuth\"", "\"app_password\"", "\"password\"", "\"\"", "1"] {
            assert!(serde_json::from_str::<AccountMethod>(bad).is_err(), "{bad}");
        }
        // The method is a value of the `method` key; no DTO has a key that could carry the secret itself.
        let json = serde_json::to_string(&ConnectedAccount {
            method: AccountMethod::AppPassword,
            ..account()
        })
        .unwrap();
        assert!(json.contains(r#""method":"appPassword""#), "{json}");
        assert!(!json.contains(r#""password":"#), "{json}");
    }

    fn folder() -> FolderView {
        FolderView {
            name: "[Gmail]/Tous les messages".to_owned(),
            wire_name: "[Gmail]/Tous les messages".to_owned(),
            delimiter: Some("/".to_owned()),
            special_use: Some(SpecialUse::All),
            is_inbox: false,
            selectable: true,
        }
    }

    #[test]
    fn folder_list_serializes_like_the_spec_example() {
        let list = FolderList {
            folders: vec![folder()],
            missing_special_use: vec![SpecialUse::Junk],
            dropped: 2,
            capabilities: vec!["AUTH=XOAUTH2".to_owned(), "CONDSTORE".to_owned()],
        };
        assert_eq!(
            serde_json::to_string(&list).unwrap(),
            concat!(
                r#"{"folders":[{"name":"[Gmail]/Tous les messages","wireName":"[Gmail]/Tous les messages","#,
                r#""delimiter":"/","specialUse":"all","isInbox":false,"selectable":true}],"#,
                r#""missingSpecialUse":["junk"],"dropped":2,"capabilities":["AUTH=XOAUTH2","CONDSTORE"]}"#
            )
        );
    }

    #[test]
    fn the_replaced_access_has_its_wire_words() {
        let replaced = ReplacedAccess {
            method: AccountMethod::AppPassword,
            removed_here: true,
            revoked_at_google: false,
        };
        assert_eq!(
            serde_json::to_string(&replaced).unwrap(),
            r#"{"method":"appPassword","removedHere":true,"revokedAtGoogle":false}"#
        );
    }

    #[test]
    fn options_are_always_serialized_as_null() {
        let status = LoginStatus {
            phase: LoginPhase::WaitingForBrowser,
            elapsed_secs: 3,
            timeout_secs: 300,
            account: None,
            folders: None,
            error: None,
            replaced: None,
        };
        assert_eq!(
            serde_json::to_string(&status).unwrap(),
            r#"{"phase":"waitingForBrowser","elapsedSecs":3,"timeoutSecs":300,"account":null,"folders":null,"error":null,"replaced":null}"#
        );
        let token = TokenStatusView {
            valid: false,
            expires_in_secs: None,
            reason: Some(TokenStatusReason::Revoked),
        };
        assert_eq!(
            serde_json::to_string(&token).unwrap(),
            r#"{"valid":false,"expiresInSecs":null,"reason":"revoked"}"#
        );
    }

    #[test]
    fn every_phase_and_role_uses_its_camel_case_name() {
        let phases = [
            (LoginPhase::Idle, "idle"),
            (LoginPhase::Starting, "starting"),
            (LoginPhase::WaitingForBrowser, "waitingForBrowser"),
            (LoginPhase::ExchangingCode, "exchangingCode"),
            (LoginPhase::CheckingMailbox, "checkingMailbox"),
            (LoginPhase::Done, "done"),
            (LoginPhase::Failed, "failed"),
            (LoginPhase::Cancelled, "cancelled"),
        ];
        for (phase, name) in phases {
            assert_eq!(
                serde_json::to_string(&phase).unwrap(),
                format!("\"{name}\"")
            );
        }
        let roles = [
            (SpecialUse::All, "all"),
            (SpecialUse::Archive, "archive"),
            (SpecialUse::Drafts, "drafts"),
            (SpecialUse::Flagged, "flagged"),
            (SpecialUse::Important, "important"),
            (SpecialUse::Junk, "junk"),
            (SpecialUse::Sent, "sent"),
            (SpecialUse::Trash, "trash"),
        ];
        for (role, name) in roles {
            assert_eq!(serde_json::to_string(&role).unwrap(), format!("\"{name}\""));
        }
    }

    #[test]
    fn examine_view_serializes_every_counter() {
        let view = ExamineView {
            account: account(),
            mailbox: folder(),
            read_only: true,
            exists: 12,
            recent: 0,
            uid_validity: 7,
            uid_next: 13,
            highest_modseq: None,
            capabilities: Vec::new(),
        };
        let json = serde_json::to_value(&view).unwrap();
        assert_eq!(json["readOnly"], true);
        assert_eq!(json["uidValidity"], 7);
        assert_eq!(json["uidNext"], 13);
        // Spelled as the spec does (`highestModSeq`), and present (`null`) even when absent.
        assert_eq!(
            json.get("highestModSeq"),
            Some(&serde_json::Value::Null),
            "{json}"
        );
        assert!(json.get("highestModseq").is_none(), "{json}");
        assert_eq!(json["account"]["credentials"], "present");
    }

    #[test]
    fn login_request_rejects_unknown_fields() {
        assert!(serde_json::from_str::<LoginRequest>(r#"{"email":"a@gmail.com"}"#).is_ok());
        assert!(
            serde_json::from_str::<LoginRequest>(r#"{"email":"a@gmail.com","password":"x"}"#)
                .is_err()
        );
    }

    /// I9: the wire types have no field that could carry a secret, a URL or a path. Every DTO is serialized
    /// around sentinel-looking values and the JSON is scanned for the names a token would need.
    #[test]
    fn no_dto_has_a_field_named_like_a_secret_a_url_or_a_path() {
        let status = LoginStatus {
            phase: LoginPhase::Done,
            elapsed_secs: 1,
            timeout_secs: 300,
            account: Some(account()),
            folders: Some(FolderList {
                folders: vec![folder()],
                missing_special_use: Vec::new(),
                dropped: 0,
                capabilities: Vec::new(),
            }),
            error: Some(BackendError::new("authFailed", "failed")),
            replaced: Some(ReplacedAccess {
                method: AccountMethod::OAuth,
                removed_here: true,
                revoked_at_google: false,
            }),
        };
        let examine = ExamineView {
            account: account(),
            mailbox: folder(),
            read_only: true,
            exists: 1,
            recent: 0,
            uid_validity: 1,
            uid_next: 2,
            highest_modseq: Some(5),
            capabilities: Vec::new(),
        };
        let all = [
            serde_json::to_string(&status).unwrap(),
            serde_json::to_string(&examine).unwrap(),
            serde_json::to_string(&LogoutResult {
                revoked: true,
                credentials_deleted: true,
                method: AccountMethod::OAuth,
            })
            .unwrap(),
            serde_json::to_string(&TokenStatusView {
                valid: true,
                expires_in_secs: Some(3599),
                reason: None,
            })
            .unwrap(),
        ];
        for json in all {
            let lower = json.to_ascii_lowercase();
            for forbidden in [
                "token\"", "secret", "password", "\"url\"", "authurl", "\"path\"", "verifier",
                "bearer", "http",
            ] {
                assert!(!lower.contains(forbidden), "{forbidden} in {json}");
            }
        }
    }
}
