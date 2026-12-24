//! `KeyringStore`: the refresh token in the OS keyring (service `WhosMailing`, or `WhosMailing.Store` in the Microsoft
//! Store version of the desktop app, user `google:<email>`).
//!
//! One entry per account, the raw token as the value (no JSON wrapper: nothing to version, and nothing to
//! parse from a value another program could have written). A value read back is validated (1 to 2,048 bytes
//! of visible ASCII) before it is used. There is no file fallback when no keyring exists (WSL, headless
//! Linux): that would put a token on disk, which invariant I3 forbids.
//!
//! Calls block (Windows API, D-Bus, a macOS prompt): the callers run them in `spawn_blocking`.

use whosmailing_net::Secret;

use crate::app_password::AppPassword;
use crate::email::AccountEmail;
use crate::error::{AuthError, KeyringProblem};
use crate::store::CredentialStore;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
use crate::store::check_storable;
use crate::store::is_valid_token_text;

/// The keyring service name.
pub const KEYRING_SERVICE: &str = "WhosMailing";
/// The prefix of the keyring user name of a refresh token: the provider, then the lowercase address.
const USER_PREFIX: &str = "google:";
/// The prefix of the keyring user name of an app password (spec 09 D3): same service, other user names.
const APP_PASSWORD_USER_PREFIX: &str = "apppassword:";

/// What an entry holds, which decides its user-name prefix and how a value is checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    /// A refresh token (`google:<email>`).
    OAuth,
    /// An app password (`apppassword:<email>`).
    AppPassword,
}

impl Slot {
    fn prefix(self) -> &'static str {
        match self {
            Slot::OAuth => USER_PREFIX,
            Slot::AppPassword => APP_PASSWORD_USER_PREFIX,
        }
    }

    /// Whether `value` may be stored or handed out for this slot: visible ASCII of bounded length for a refresh
    /// token, additionally exactly an app password for the second slot (a value another program wrote under that
    /// name is refused, never sent: invariant I64).
    fn accepts(self, value: &Secret) -> bool {
        let text_ok = is_valid_token_text(value.expose());
        match self {
            Slot::OAuth => text_ok,
            Slot::AppPassword => text_ok && AppPassword::from_secret(value).is_ok(),
        }
    }
}

/// The OS keyring (Windows Credential Manager, macOS Keychain, Linux Secret Service).
#[derive(Clone, Debug)]
pub struct KeyringStore {
    service: String,
    slot: Slot,
}

impl Default for KeyringStore {
    fn default() -> KeyringStore {
        KeyringStore::new()
    }
}

impl KeyringStore {
    /// A handle on the keyring service `WhosMailing` for refresh tokens (`google:<email>`). No I/O. Same as
    /// [`KeyringStore::for_oauth`].
    pub fn new() -> KeyringStore {
        KeyringStore::for_oauth()
    }

    /// The store of refresh tokens: service `WhosMailing`, user `google:<email>`. No I/O.
    pub fn for_oauth() -> KeyringStore {
        KeyringStore {
            service: KEYRING_SERVICE.to_owned(),
            slot: Slot::OAuth,
        }
    }

    /// The store of app passwords: service `WhosMailing`, user `apppassword:<email>` (spec 09 D3, I64). A value is
    /// stored only if it is an [`AppPassword`] and is handed out only if it still is one (`Keyring(BadValue)`
    /// otherwise). No I/O.
    pub fn for_app_passwords() -> KeyringStore {
        KeyringStore {
            service: KEYRING_SERVICE.to_owned(),
            slot: Slot::AppPassword,
        }
    }

    /// The refresh-token store on another service name: the desktop shell's per-version service (`channel.rs`, spec 10
    /// section 2.3), and a test's throwaway one (`WhosMailing.test.<pid>`), which never touches the real entries.
    /// No I/O.
    #[doc(hidden)]
    pub fn with_service(service: impl Into<String>) -> KeyringStore {
        KeyringStore {
            service: service.into(),
            slot: Slot::OAuth,
        }
    }

    /// The app-password store on another service name: the desktop shell's per-version service, and the throwaway one of
    /// `make test-keyring`. No I/O.
    #[doc(hidden)]
    pub fn for_app_passwords_with_service(service: impl Into<String>) -> KeyringStore {
        KeyringStore {
            service: service.into(),
            slot: Slot::AppPassword,
        }
    }

    /// The keyring user name of an account's refresh token: `google:<email>`.
    pub fn user_name(account: &AccountEmail) -> String {
        format!("{USER_PREFIX}{}", account.as_str())
    }

    /// The keyring user name of an account's app password: `apppassword:<email>`.
    pub fn app_password_user_name(account: &AccountEmail) -> String {
        format!("{APP_PASSWORD_USER_PREFIX}{}", account.as_str())
    }
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
impl KeyringStore {
    fn entry(&self, account: &AccountEmail) -> Result<keyring::Entry, AuthError> {
        let user = format!("{}{}", self.slot.prefix(), account.as_str());
        keyring::Entry::new(&self.service, &user).map_err(map_error)
    }
}

/// Maps a `keyring` error to a fixed [`KeyringProblem`]; the platform text and any bytes it holds are dropped.
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
fn map_error(error: keyring::Error) -> AuthError {
    let problem = match error {
        keyring::Error::NoStorageAccess(_) | keyring::Error::PlatformFailure(_) => {
            KeyringProblem::Unavailable
        }
        keyring::Error::BadEncoding(_) => KeyringProblem::BadValue,
        keyring::Error::TooLong(..) => KeyringProblem::TooLong,
        // `NoEntry` is handled by the callers; `Invalid`, `Ambiguous` and anything new are "other".
        _ => KeyringProblem::Other,
    };
    AuthError::Keyring(problem)
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
impl CredentialStore for KeyringStore {
    fn kind(&self) -> &'static str {
        "keyring"
    }

    fn get(&self, account: &AccountEmail) -> Result<Option<Secret>, AuthError> {
        match self.entry(account)?.get_password() {
            Ok(value) => {
                let secret = Secret::new(value);
                if self.slot.accepts(&secret) {
                    Ok(Some(secret))
                } else {
                    Err(AuthError::Keyring(KeyringProblem::BadValue))
                }
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(other) => Err(map_error(other)),
        }
    }

    fn set(&self, account: &AccountEmail, refresh_token: &Secret) -> Result<(), AuthError> {
        check_storable(refresh_token)?;
        if !self.slot.accepts(refresh_token) {
            return Err(AuthError::Keyring(KeyringProblem::BadValue));
        }
        self.entry(account)?
            .set_password(refresh_token.expose())
            .map_err(map_error)
    }

    fn delete(&self, account: &AccountEmail) -> Result<bool, AuthError> {
        match self.entry(account)?.delete_credential() {
            Ok(()) => Ok(true),
            Err(keyring::Error::NoEntry) => Ok(false),
            Err(other) => Err(map_error(other)),
        }
    }
}

/// On a platform without a keyring backend every call reports the keyring as unavailable.
#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
impl CredentialStore for KeyringStore {
    fn kind(&self) -> &'static str {
        "keyring"
    }

    fn get(&self, _account: &AccountEmail) -> Result<Option<Secret>, AuthError> {
        Err(AuthError::Keyring(KeyringProblem::Unavailable))
    }

    fn set(&self, _account: &AccountEmail, _refresh_token: &Secret) -> Result<(), AuthError> {
        Err(AuthError::Keyring(KeyringProblem::Unavailable))
    }

    fn delete(&self, _account: &AccountEmail) -> Result<bool, AuthError> {
        Err(AuthError::Keyring(KeyringProblem::Unavailable))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_name_is_google_then_the_lowercase_address() {
        let account = AccountEmail::parse("Me@Gmail.com").expect("valid");
        assert_eq!(KeyringStore::user_name(&account), "google:me@gmail.com");
        assert_eq!(KeyringStore::new().kind(), "keyring");
        assert_eq!(KEYRING_SERVICE, "WhosMailing");
    }

    #[test]
    fn the_two_stores_use_distinct_user_names_in_one_service() {
        let account = AccountEmail::parse("Me@Gmail.com").expect("valid");
        assert_eq!(
            KeyringStore::app_password_user_name(&account),
            "apppassword:me@gmail.com"
        );
        assert_ne!(
            KeyringStore::user_name(&account),
            KeyringStore::app_password_user_name(&account)
        );
        let oauth = KeyringStore::for_oauth();
        let apps = KeyringStore::for_app_passwords();
        assert_eq!(oauth.service, KEYRING_SERVICE);
        assert_eq!(apps.service, KEYRING_SERVICE);
        assert_eq!(oauth.slot.prefix(), "google:");
        assert_eq!(apps.slot.prefix(), "apppassword:");
        // `new()` and `default()` stay the OAuth store.
        assert_eq!(KeyringStore::new().slot, Slot::OAuth);
        assert_eq!(KeyringStore::default().slot, Slot::OAuth);
        assert_eq!(KeyringStore::with_service("x").slot, Slot::OAuth);
        assert_eq!(
            KeyringStore::for_app_passwords_with_service("x").slot,
            Slot::AppPassword
        );
    }

    #[test]
    fn the_app_password_slot_refuses_a_foreign_value_and_the_oauth_slot_does_not() {
        let token = Secret::new("1//refresh-token-looking-value");
        assert!(Slot::OAuth.accepts(&token));
        assert!(!Slot::AppPassword.accepts(&token));
        for foreign in [
            "ABCDEFGHIJKLMNOP",
            "abcdefghijklmno",
            "abcd efgh ijkl mnop",
            "",
            "caf\u{e9}",
        ] {
            assert!(
                !Slot::AppPassword.accepts(&Secret::new(foreign)),
                "{foreign:?}"
            );
        }
        assert!(Slot::AppPassword.accepts(&Secret::new("abcdefghijklmnop")));
    }

    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    #[test]
    fn errors_are_mapped_without_their_text() {
        let platform = keyring::Error::PlatformFailure("SENTINEL_PLATFORM_TEXT".into());
        let mapped = map_error(platform);
        assert!(matches!(
            mapped,
            AuthError::Keyring(KeyringProblem::Unavailable)
        ));
        assert!(!format!("{mapped:?} {mapped}").contains("SENTINEL"));

        let denied = map_error(keyring::Error::NoStorageAccess("locked".into()));
        assert!(matches!(
            denied,
            AuthError::Keyring(KeyringProblem::Unavailable)
        ));
        let bytes = map_error(keyring::Error::BadEncoding(b"SENTINEL_BYTES".to_vec()));
        assert!(matches!(
            bytes,
            AuthError::Keyring(KeyringProblem::BadValue)
        ));
        assert!(!format!("{bytes:?}").contains("SENTINEL"));
        let long = map_error(keyring::Error::TooLong("user".into(), 10));
        assert!(matches!(long, AuthError::Keyring(KeyringProblem::TooLong)));
        let invalid = map_error(keyring::Error::Invalid("a".into(), "b".into()));
        assert!(matches!(invalid, AuthError::Keyring(KeyringProblem::Other)));
        let ambiguous = map_error(keyring::Error::Ambiguous(Vec::new()));
        assert!(matches!(
            ambiguous,
            AuthError::Keyring(KeyringProblem::Other)
        ));
    }
}
