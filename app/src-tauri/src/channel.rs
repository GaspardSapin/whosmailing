//! Which version this process is, and the names it may use (spec `docs/specs/10-public-release.md` section 2.3, D4,
//! I113, I114). **The one place of the shell that names a default database, client file, web view folder or keyring
//! service.**
//!
//! The direct version (zip, installer) keeps the names it always had. The Microsoft Store version has its own, because
//! a packaged app modifies an existing AppData file in place while its new side files are private: two versions on one
//! database would lose or corrupt data. It is selected by the file [`MARKER_FILE`] next to the executable, which only
//! `scripts/msix.py` puts there. The marker fails closed: see [`detect`].

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use whosmailing_auth::{CLIENT_FILE_NAME, KEYRING_SERVICE};
use whosmailing_store::Store;

/// The name of the marker file, next to the executable of a Store package.
pub const MARKER_FILE: &str = "store-package";
/// The exact content of the marker: the same tracked file that `msix.py` copies into the package.
const MARKER: &[u8] = include_bytes!("../../../scripts/msix/store-package");
/// The largest marker that is read at all, in bytes.
const MAX_MARKER_BYTES: u64 = 64;
/// The qualifier of the folder names of both versions.
const DIRS_QUALIFIER: &str = "app";
/// The organization and application name of the Store version's folders: a top-level name no other build uses.
const STORE_NAME: &str = "WhosMailingStore";
/// The keyring service of the Store version.
pub const STORE_KEYRING_SERVICE: &str = "WhosMailing.Store";
/// The variable that overrides the web view's profile folder, whatever the program asks for. The Store version refuses
/// any value: no comparison of paths holds against a trailing dot, a short (8.3) name or a junction, and a user of the
/// Store package has no reason to set it.
const WEBVIEW_FOLDER_VARIABLE: &str = "WEBVIEW2_USER_DATA_FOLDER";

/// Which version this process is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    /// The zip or installer version (and every development build).
    Direct,
    /// The Microsoft Store package.
    Store,
}

/// The default names of a version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Places {
    /// The database used when nothing else is chosen; `None` when the user has no data folder.
    pub default_db: Option<PathBuf>,
    /// The OAuth client file; `None` means the direct version's own default.
    pub client_file: Option<PathBuf>,
    /// The web view's profile folder; `None` means Tauri's default.
    pub web_data: Option<PathBuf>,
    /// The keyring service of both kinds of credential.
    pub keyring_service: &'static str,
}

/// Why the process must end before anything is opened or created. No variant holds a path or a file content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkerError {
    /// The path of the running executable is unknown.
    NoExecutable,
    /// The marker is there and cannot be read.
    Unreadable,
    /// Something of that name is there and is not the marker: other bytes, too large, a directory or a link.
    NotTheMarker,
    /// The Store version has no user folders.
    NoUserFolders,
    /// The environment chooses the web view's folder, which the Store version does not allow.
    ForeignWebViewFolder,
}

impl fmt::Display for MarkerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoExecutable => "the path of the program is unknown",
            Self::Unreadable => "the package marker cannot be read",
            Self::NotTheMarker => "the package marker is not valid",
            Self::NoUserFolders => "the user folders are unknown",
            Self::ForeignWebViewFolder => {
                "the variable WEBVIEW2_USER_DATA_FOLDER must not be set for the Store version"
            }
        })
    }
}

impl std::error::Error for MarkerError {}

/// Reads the marker next to the executable: absent is [`Channel::Direct`], a regular file of exactly the marker's
/// bytes is [`Channel::Store`].
///
/// # Errors
/// Anything else of that name ([`MarkerError::NotTheMarker`], [`MarkerError::Unreadable`]): there is no fallback to
/// either set of names. Nothing is created or written.
pub fn detect(exe_dir: &Path) -> Result<Channel, MarkerError> {
    let path = exe_dir.join(MARKER_FILE);
    let found = match fs::symlink_metadata(&path) {
        Ok(found) => found,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Channel::Direct),
        Err(_) => return Err(MarkerError::Unreadable),
    };
    if !found.file_type().is_file() || found.len() > MAX_MARKER_BYTES {
        return Err(MarkerError::NotTheMarker);
    }
    let mut bytes = Vec::new();
    fs::File::open(&path)
        .and_then(|file| file.take(MAX_MARKER_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|_| MarkerError::Unreadable)?;
    if bytes == MARKER {
        Ok(Channel::Store)
    } else {
        Err(MarkerError::NotTheMarker)
    }
}

impl Places {
    /// The names of the direct version, as they always were. Nothing is created.
    pub fn direct() -> Places {
        Places {
            default_db: Store::default_path(),
            client_file: None,
            web_data: None,
            keyring_service: KEYRING_SERVICE,
        }
    }
}

impl Default for Places {
    fn default() -> Places {
        Places::direct()
    }
}

impl Channel {
    /// The default names of this version. Nothing is created.
    ///
    /// # Errors
    /// [`MarkerError::NoUserFolders`] for the Store version on a system without user folders.
    pub fn places(self) -> Result<Places, MarkerError> {
        match self {
            Channel::Direct => Ok(Places::direct()),
            Channel::Store => {
                let dirs = ProjectDirs::from(DIRS_QUALIFIER, STORE_NAME, STORE_NAME)
                    .ok_or(MarkerError::NoUserFolders)?;
                Ok(Places {
                    default_db: Some(dirs.data_dir().join("whosmailing.db")),
                    client_file: Some(dirs.config_dir().join(CLIENT_FILE_NAME)),
                    web_data: Some(dirs.data_local_dir().to_path_buf()),
                    keyring_service: STORE_KEYRING_SERVICE,
                })
            }
        }
    }
}

/// What `run` does first: the version of this process and its names, from the path of the executable and the
/// environment.
///
/// # Errors
/// Every [`MarkerError`]; the process must then end.
pub fn start(
    exe: std::io::Result<PathBuf>,
    env: impl Fn(&str) -> Option<OsString>,
) -> Result<(Channel, Places), MarkerError> {
    let exe = exe.map_err(|_| MarkerError::NoExecutable)?;
    let channel = detect(exe.parent().ok_or(MarkerError::NoExecutable)?)?;
    if channel == Channel::Store && env(WEBVIEW_FOLDER_VARIABLE).is_some() {
        return Err(MarkerError::ForeignWebViewFolder);
    }
    Ok((channel, channel.places()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use directories::BaseDirs;
    use std::path::Component;
    use whosmailing_auth::OAuthClient;

    /// Folder names of the direct version.
    const DIRECT_FOLDER_NAMES: [&str; 2] = ["WhosMailing", "local.whosmailing.desktop"];

    /// Whether a component of `path` is a folder name of the direct version (case ignored).
    fn names_direct_folder(path: &Path) -> bool {
        path.components().any(|component| {
            matches!(component, Component::Normal(name)
                if DIRECT_FOLDER_NAMES.iter().any(|direct| name.eq_ignore_ascii_case(direct)))
        })
    }

    /// A new empty folder under the temporary folder, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(label: &str) -> Scratch {
            // Under `target/`: this file reads no environment variable (`tests/confirm.rs`).
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/tmp")
                .join(format!("channel-{}-{label}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("scratch folder");
            Scratch(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn with_marker(label: &str, content: &[u8]) -> Scratch {
        let scratch = Scratch::new(label);
        fs::write(scratch.0.join(MARKER_FILE), content).expect("marker");
        scratch
    }

    #[test]
    fn the_marker_is_one_lf_line() {
        assert_eq!(MARKER, b"whosmailing-store-1\n");
    }

    #[test]
    fn without_a_marker_every_name_is_the_one_of_today() {
        let scratch = Scratch::new("absent");
        assert_eq!(detect(&scratch.0), Ok(Channel::Direct));
        let exe = scratch.0.join("whosmailing-app.exe");
        let (channel, places) = start(Ok(exe), |_| None).expect("direct");
        assert_eq!(channel, Channel::Direct);
        assert_eq!(places.default_db, Store::default_path());
        assert_eq!(places.client_file, None);
        assert_eq!(places.web_data, None);
        assert_eq!(places.keyring_service, "WhosMailing");
        // The web view variable is nobody's business in the direct version.
        assert!(
            start(Ok(scratch.0.join("a.exe")), |_| Some(
                "C:\\x\\local.whosmailing.desktop".into()
            ))
            .is_ok()
        );
    }

    #[test]
    fn the_exact_marker_is_the_store() {
        let scratch = with_marker("exact", MARKER);
        assert_eq!(detect(&scratch.0), Ok(Channel::Store));
        assert_eq!(fs::read_dir(&scratch.0).expect("list").count(), 1);
    }

    #[test]
    fn anything_else_stops() {
        let cases: [(&str, &[u8]); 5] = [
            ("empty", b""),
            ("other", b"whosmailing-store-2\n"),
            ("crlf", b"whosmailing-store-1\r\n"),
            ("longer", b"whosmailing-store-1\nx"),
            ("oversized", &[b'a'; 65]),
        ];
        for (label, content) in cases {
            let scratch = with_marker(label, content);
            assert_eq!(
                detect(&scratch.0),
                Err(MarkerError::NotTheMarker),
                "{label}"
            );
        }
        let folder = Scratch::new("directory");
        fs::create_dir(folder.0.join(MARKER_FILE)).expect("folder");
        assert_eq!(detect(&folder.0), Err(MarkerError::NotTheMarker));
    }

    #[test]
    fn no_executable_path_stops() {
        let error = std::io::Error::from(ErrorKind::Other);
        assert_eq!(start(Err(error), |_| None), Err(MarkerError::NoExecutable));
    }

    #[cfg(windows)]
    #[test]
    fn a_marker_that_cannot_be_read_stops() {
        use std::os::windows::fs::OpenOptionsExt;
        let scratch = with_marker("locked", MARKER);
        let _held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(scratch.0.join(MARKER_FILE))
            .expect("exclusive open");
        assert_eq!(detect(&scratch.0), Err(MarkerError::Unreadable));
    }

    /// A link to a file holding the exact bytes. Skipped where this account may not create links.
    #[test]
    fn a_linked_marker_stops() {
        let scratch = Scratch::new("link");
        let target = scratch.0.join("real");
        fs::write(&target, MARKER).expect("target");
        let link = scratch.0.join(MARKER_FILE);
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&target, &link);
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&target, &link);
        if made.is_ok() {
            assert_eq!(detect(&scratch.0), Err(MarkerError::NotTheMarker));
        } else {
            eprintln!("skipped: this account cannot create a link");
        }
    }

    #[test]
    fn no_store_name_reaches_a_folder_or_service_of_the_direct_version() {
        let store = Channel::Store.places().expect("places");
        let direct_folders: Vec<PathBuf> = [
            Store::default_path().and_then(|p| p.parent().map(Path::to_path_buf)),
            OAuthClient::default_file().and_then(|p| p.parent().map(Path::to_path_buf)),
            BaseDirs::new().map(|b| b.data_local_dir().join("local.whosmailing.desktop")),
        ]
        .into_iter()
        .flatten()
        .collect();
        assert_eq!(direct_folders.len(), 3);
        let paths = [&store.default_db, &store.client_file, &store.web_data];
        for path in paths {
            let path = path.as_ref().expect("every Store path is set");
            assert!(
                path.components()
                    .any(|c| c.as_os_str() == "WhosMailingStore"),
                "{path:?}"
            );
            assert!(!names_direct_folder(path), "{path:?}");
            for direct in &direct_folders {
                assert!(
                    !path.starts_with(direct) && !direct.starts_with(path),
                    "{path:?}"
                );
            }
        }
        assert_ne!(store.keyring_service, KEYRING_SERVICE);
        assert_eq!(store.keyring_service, "WhosMailing.Store");
    }

    #[test]
    fn the_store_version_refuses_any_web_view_folder_of_the_environment() {
        let scratch = with_marker("webview", MARKER);
        let exe = scratch.0.join("whosmailing-app.exe");
        for value in [
            "C:/p/AppData/Local/local.whosmailing.desktop.",
            "C:/p/AppData/Local/LOCALW~1.DES",
            "C:/t/whosmailing-smoke-1/webview2",
            "",
        ] {
            assert_eq!(
                start(Ok(exe.clone()), |_| Some(value.into())),
                Err(MarkerError::ForeignWebViewFolder),
                "{value}"
            );
        }
        assert!(start(Ok(exe), |_| None).is_ok());
    }

    /// The names of the direct version are spelled here and nowhere else in the shell.
    #[test]
    fn only_this_file_names_a_default() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let here = [
            "default_path",
            "default_file",
            "resolve_default",
            "KEYRING_SERVICE",
        ];
        let nowhere = [concat!("for_", "oauth"), concat!("for_app_", "passwords(")];
        let mut read = 0;
        for entry in fs::read_dir(src).expect("sources") {
            let path = entry.expect("entry").path();
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let text = fs::read_to_string(&path).expect("source");
            read += 1;
            for token in nowhere {
                assert!(!text.contains(token), "{token} in {path:?}");
            }
            if path.file_name().is_some_and(|n| n == "channel.rs") {
                continue;
            }
            for token in here {
                assert!(!text.contains(token), "{token} in {path:?}");
            }
        }
        assert!(read > 5);
    }

    /// Detection is the first thing `run` does, so a bad marker ends the process with nothing opened.
    #[test]
    fn run_detects_the_version_before_anything_else() {
        let lib = include_str!("lib.rs");
        let body = lib.split_once("pub fn run() {").expect("run").1;
        let detection = body.find("core::detect_channel()").expect("detection");
        for later in ["ShellConfig", "AppState", "tauri::Builder"] {
            assert!(body.find(later).expect(later) > detection, "{later}");
        }
        assert!(body.contains("std::process::exit(1)"));
        assert!(body.contains(".for_channel(channel, places)"));
    }
}
