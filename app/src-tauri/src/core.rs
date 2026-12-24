//! Tauri-agnostic core of the shell (spec `docs/specs/02-ui.md` sections 4.1 and 5.3).
//!
//! [`AppState`] holds the loaded [`Session`]; [`init`], [`query_level`] and [`node_detail`] are the
//! bodies of the three commands in `commands.rs`. Nothing here depends on the webview, so the Rust
//! tests run without one.
//!
//! **No JS-to-path channel.** The data source is chosen here, from the command line (`--db <path>`)
//! or the environment (`WHOSMAILING_DB`, `WHOSMAILING_DEMO_COUNT`), never from the `init` request, which
//! can only say `auto`, `demo` or `contract`. A database is opened with
//! `Store::open_read_only` and `load_model` (never `Store::open`): the shell creates no file and
//! no directory and writes nothing.

use std::ffi::OsString;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

use whosmailing_bridge::source::{DEFAULT_DEMO_COUNT, MAX_DEMO_COUNT};
use whosmailing_bridge::text::sanitize_clip;
use whosmailing_bridge::{
    AccountInfo, BackendError, BackendInfo, InitConfig, InitSource, LevelResult, Mode, NodeDetail,
    PathStep, Query, Queryable, Session, SourceInfo,
};
use whosmailing_engine::{Engine, ScanHandle};
use whosmailing_store::Store;

use crate::accounts::{self, AccountsState};
use crate::channel::{self, Channel, MarkerError, Places};
use crate::error::from_store_error;
use crate::scan::{self, ScanSlot};

/// Environment variable naming the database to open (`auto` source).
pub const ENV_DB: &str = "WHOSMAILING_DB";
/// Environment variable holding the demo size when the request has none.
pub const ENV_DEMO_COUNT: &str = "WHOSMAILING_DEMO_COUNT";

/// Longest file name kept in `SourceInfo::Database.file` (characters).
const MAX_FILE_NAME_CHARS: usize = 256;

/// What the shell was started with: the database path and the demo size, both unvalidated.
///
/// Bad values are not rejected at startup (the window must open to show the error): they are
/// reported by [`init`] as a `BackendError`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShellConfig {
    db: Option<PathBuf>,
    demo_count: Option<OsString>,
    args_error: Option<&'static str>,
    places: Places,
}

impl ShellConfig {
    /// Reads `--db <path>` (or `--db=<path>`) from `args` (the first item is the program name and
    /// is skipped; unknown arguments are ignored) and falls back to `WHOSMAILING_DB`. An empty value
    /// is `invalidInput` for the argument and "unset" for the environment variable.
    /// `WHOSMAILING_DEMO_COUNT` is kept as text and parsed when it is needed.
    pub fn from_args_env<A, E>(args: A, env: E) -> Self
    where
        A: IntoIterator<Item = OsString>,
        E: Fn(&str) -> Option<OsString>,
    {
        let mut cfg = ShellConfig::default();
        let mut db_arg: Option<PathBuf> = None;
        let mut it = args.into_iter().skip(1);
        while let Some(arg) = it.next() {
            if arg == "--db" {
                match it.next() {
                    Some(v) if !v.is_empty() => db_arg = Some(PathBuf::from(v)),
                    _ => cfg.args_error = Some("--db needs a non-empty path"),
                }
            } else if let Some(v) = arg.to_str().and_then(|s| s.strip_prefix("--db=")) {
                if v.is_empty() {
                    cfg.args_error = Some("--db needs a non-empty path");
                } else {
                    db_arg = Some(PathBuf::from(v));
                }
            }
        }
        cfg.db = db_arg.or_else(|| env(ENV_DB).filter(|v| !v.is_empty()).map(PathBuf::from));
        cfg.demo_count = env(ENV_DEMO_COUNT).filter(|v| !v.is_empty());
        cfg
    }

    /// The configuration of the running process.
    pub fn from_process() -> Self {
        Self::from_args_env(std::env::args_os(), |k| std::env::var_os(k))
    }

    /// The configuration in the version this process is (spec 10 section 2.3). The Store version takes its default
    /// names from `places` and ignores `--db` and `WHOSMAILING_DB`, silently: either could name the direct version's
    /// database. The direct version is unchanged.
    pub fn for_channel(mut self, channel: Channel, places: Places) -> Self {
        if channel == Channel::Store {
            self.db = None;
            self.args_error = None;
        }
        self.places = places;
        self
    }

    /// The default names of this version.
    pub fn places(&self) -> &Places {
        &self.places
    }

    /// The database the shell will open for `auto`, if any.
    pub fn db(&self) -> Option<&Path> {
        self.db.as_deref()
    }
}

/// [`channel::start`] on the running process: which version this is and its names. `run` calls it before anything else.
///
/// # Errors
/// Every [`MarkerError`]; the process must then end.
pub fn detect_channel() -> Result<(Channel, Places), MarkerError> {
    channel::start(std::env::current_exe(), |name| std::env::var_os(name))
}

/// The shell state: the configuration and the loaded session.
pub struct AppState {
    config: ShellConfig,
    /// Serializes `init` (a second call reloads) without blocking queries during the load.
    gate: Mutex<()>,
    session: RwLock<Option<Arc<dyn Queryable>>>,
    /// The account side (spec 03 section 10.1): the lazily built engine and the latest login.
    accounts: AccountsState<Engine>,
    /// The scan side (spec 04 section 10): the handle of the latest scan of this process.
    scan: ScanSlot<ScanHandle>,
}

impl AppState {
    /// A state with no session loaded. The account engine is not built (and nothing is opened or created)
    /// until the first `account_*` command.
    pub fn new(config: ShellConfig) -> Self {
        let accounts =
            accounts::production_state(config.db().map(Path::to_path_buf), config.places().clone());
        Self {
            config,
            gate: Mutex::new(()),
            session: RwLock::new(None),
            accounts,
            scan: ScanSlot::new(),
        }
    }

    /// The account side: what the six `account_*` commands work on.
    pub fn accounts(&self) -> &AccountsState<Engine> {
        &self.accounts
    }

    /// The scan side: what the three `scan_*` commands and `init(account)` work on.
    pub fn scan(&self) -> &ScanSlot<ScanHandle> {
        &self.scan
    }

    /// The current session (a fixed [`Session`] or a live one), if `init` succeeded.
    pub fn session(&self) -> Option<Arc<dyn Queryable>> {
        self.session
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn replace(&self, next: Arc<dyn Queryable>) {
        *self.session.write().unwrap_or_else(PoisonError::into_inner) = Some(next);
    }

    fn lock_gate(&self) -> MutexGuard<'_, ()> {
        self.gate.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Where `init` will load from, after resolution.
#[derive(Debug, PartialEq, Eq)]
pub enum Resolved {
    /// A WhosMailing database, opened read-only.
    Database(PathBuf),
    /// Generated data (demo or contract fixture), with the final request.
    Generated(InitConfig),
}

fn demo_count_from_env(raw: &OsString) -> Result<u32, BackendError> {
    let bad = || {
        BackendError::bad_request(&format!(
            "{ENV_DEMO_COUNT} must be an integer in 1..={MAX_DEMO_COUNT}"
        ))
    };
    let text = raw.to_str().ok_or_else(bad)?.trim();
    if text.is_empty() || text.len() > 10 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    let n: u32 = text.parse().map_err(|_| bad())?;
    if (1..=MAX_DEMO_COUNT).contains(&n) {
        Ok(n)
    } else {
        Err(bad())
    }
}

/// Decides what `init` loads (spec 5.3).
///
/// `auto`: `--db`, else `WHOSMAILING_DB`, else the demo. `demo` and `contract` are explicit. The demo
/// size is the request's `demoCount`, else `WHOSMAILING_DEMO_COUNT`, else 1,000,000 (the bridge
/// checks the request's own value).
///
/// # Errors
/// `invalidInput` for an unusable `--db`; `badRequest` for an unusable `WHOSMAILING_DEMO_COUNT`
/// (only when it is the value in use).
pub fn resolve_source(cfg: &InitConfig, shell: &ShellConfig) -> Result<Resolved, BackendError> {
    if cfg.source == InitSource::Contract {
        return Ok(Resolved::Generated(cfg.clone()));
    }
    if cfg.source == InitSource::Auto {
        if let Some(msg) = shell.args_error {
            return Err(BackendError::new("invalidInput", msg));
        }
        if let Some(db) = &shell.db {
            return Ok(Resolved::Database(db.clone()));
        }
    }
    let demo_count = match (cfg.demo_count, &shell.demo_count) {
        (Some(n), _) => Some(n),
        (None, Some(raw)) => Some(demo_count_from_env(raw)?),
        (None, None) => None,
    };
    Ok(Resolved::Generated(InitConfig {
        source: InitSource::Demo,
        demo_count: demo_count.or(Some(DEFAULT_DEMO_COUNT)),
        demo_seed: cfg.demo_seed.clone(),
    }))
}

/// Sorted distinct mailbox ids of the rows (the sidebar's source list).
fn mailbox_ids(model: &whosmailing_model::Model) -> Vec<u16> {
    let mut seen = vec![false; usize::from(u16::MAX) + 1];
    for &s in model.columns().src() {
        seen[usize::from(s)] = true;
    }
    (0..=u16::MAX).filter(|&i| seen[usize::from(i)]).collect()
}

/// Opens `path` read-only, loads the model and wraps it in a session.
fn load_database(path: &Path) -> Result<Session, BackendError> {
    let started = std::time::Instant::now();
    let store = Store::open_read_only(path).map_err(|e| from_store_error(&e))?;
    let schema_version = store.schema_version();
    let model = store.load_model().map_err(|e| from_store_error(&e))?;
    drop(store);
    let file = path
        .file_name()
        .map(|n| sanitize_clip(&n.to_string_lossy(), MAX_FILE_NAME_CHARS))
        .unwrap_or_default();
    let accounts = vec![AccountInfo {
        id: 0,
        email: String::new(),
        sources: mailbox_ids(&model),
    }];
    let load_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(Session::from_model(
        model,
        SourceInfo::Database {
            file,
            schema_version,
        },
        accounts,
        Mode::Tauri,
        load_ms,
    ))
}

/// Runs `f`, turning a panic into `internal`.
fn guarded<T>(f: impl FnOnce() -> Result<T, BackendError>) -> Result<T, BackendError> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(p) => Err(BackendError::from_panic(p)),
    }
}

/// `backend_init`: resolves the source, loads it and replaces the session. A failed load keeps the
/// previous session. Calls are serialized; queries are served from the old session until the new
/// one is ready.
///
/// # Errors
/// `badRequest`, `invalidInput`, the store codes of spec 5.1, or `internal`.
pub fn init(state: &AppState, config: InitConfig) -> Result<BackendInfo, BackendError> {
    let _gate = state.lock_gate();
    if config.source == InitSource::Account {
        return init_account(state);
    }
    let resolved = resolve_source(&config, &state.config)?;
    let session = guarded(|| match &resolved {
        Resolved::Database(path) => load_database(path),
        Resolved::Generated(cfg) => Session::from_config(cfg, Mode::Tauri),
    })?;
    let info = session.info().clone();
    state.replace(Arc::new(session));
    Ok(info)
}

/// `backend_init({source: "account"})` (spec 04 decision D14): a live session over the model of the scan of this
/// process if there is one, else the shell's database loaded read-only. The database is the shell's (`--db`,
/// `WHOSMAILING_DB`, else the default of this version), never a request field. Called with the gate held.
fn init_account(state: &AppState) -> Result<BackendInfo, BackendError> {
    if let Some(msg) = state.config.args_error {
        return Err(BackendError::new("invalidInput", msg));
    }
    let path = state
        .config
        .db()
        .map(Path::to_path_buf)
        .or_else(|| state.config.places.default_db.clone())
        .ok_or_else(|| BackendError::new("io", "no data directory for the account database"))?;
    let live = state.scan.live_model();
    let session = guarded(|| scan::account_session(live, &path))?;
    let info = session.info();
    state.replace(session);
    Ok(info)
}

/// `backend_query_level`.
///
/// # Errors
/// `notInitialized` before `init`; the `QueryError` codes; `internal` on a panic.
pub fn query_level(state: &AppState, query: &Query) -> Result<LevelResult, BackendError> {
    let session = state.session().ok_or_else(BackendError::not_initialized)?;
    guarded(|| session.query_level(query))
}

/// `backend_node_detail`.
///
/// # Errors
/// As [`query_level`].
pub fn node_detail(
    state: &AppState,
    query: &Query,
    node: &PathStep,
) -> Result<NodeDetail, BackendError> {
    let session = state.session().ok_or_else(BackendError::not_initialized)?;
    guarded(|| session.node_detail(query, node))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(s: &str) -> OsString {
        OsString::from(s)
    }

    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |k| pairs.iter().find(|(n, _)| n == k).map(|(_, v)| os(v))
    }

    fn auto() -> InitConfig {
        InitConfig {
            source: InitSource::Auto,
            demo_count: None,
            demo_seed: None,
        }
    }

    fn cfg_of(args: &[&str], env: &[(&str, &str)]) -> ShellConfig {
        ShellConfig::from_args_env(args.iter().map(|a| os(a)), env_of(env))
    }

    #[test]
    fn db_argument_beats_environment() {
        let c = cfg_of(&["app", "--db", "a.db"], &[(ENV_DB, "b.db")]);
        assert_eq!(c.db(), Some(Path::new("a.db")));
        let c = cfg_of(&["app", "--db=c d.db"], &[(ENV_DB, "b.db")]);
        assert_eq!(c.db(), Some(Path::new("c d.db")));
        let c = cfg_of(&["app"], &[(ENV_DB, "b.db")]);
        assert_eq!(c.db(), Some(Path::new("b.db")));
        let c = cfg_of(&["app"], &[]);
        assert_eq!(c.db(), None);
    }

    #[test]
    fn empty_env_is_unset_and_unknown_args_are_ignored() {
        let c = cfg_of(
            &["app", "--flag", "x"],
            &[(ENV_DB, ""), (ENV_DEMO_COUNT, "")],
        );
        assert_eq!(c, ShellConfig::default());
    }

    #[test]
    fn bad_db_argument_is_an_error_not_a_panic() {
        for args in [
            &["app", "--db"][..],
            &["app", "--db", ""],
            &["app", "--db="],
        ] {
            let c = cfg_of(args, &[]);
            let e = resolve_source(&auto(), &c).unwrap_err();
            assert_eq!(e.code, "invalidInput", "{args:?}");
        }
        // An explicit demo does not care about a bad --db.
        let c = cfg_of(&["app", "--db"], &[]);
        let demo = InitConfig {
            source: InitSource::Demo,
            ..auto()
        };
        assert!(resolve_source(&demo, &c).is_ok());
    }

    #[test]
    fn auto_prefers_the_database_and_demo_ignores_it() {
        let c = cfg_of(&["app", "--db", "x.db"], &[]);
        assert_eq!(
            resolve_source(&auto(), &c),
            Ok::<_, BackendError>(Resolved::Database(PathBuf::from("x.db")))
        );
        let demo = InitConfig {
            source: InitSource::Demo,
            ..auto()
        };
        assert!(matches!(
            resolve_source(&demo, &c),
            Ok(Resolved::Generated(_))
        ));
    }

    #[test]
    fn demo_count_resolution_order_and_bounds() {
        let none = ShellConfig::default();
        let count = |r: Result<Resolved, BackendError>| match r.unwrap() {
            Resolved::Generated(c) => c.demo_count,
            Resolved::Database(_) => panic!("database"),
        };
        assert_eq!(count(resolve_source(&auto(), &none)), Some(1_000_000));
        let env = cfg_of(&["app"], &[(ENV_DEMO_COUNT, " 5000 ")]);
        assert_eq!(count(resolve_source(&auto(), &env)), Some(5_000));
        let request = InitConfig {
            demo_count: Some(7),
            ..auto()
        };
        assert_eq!(count(resolve_source(&request, &env)), Some(7));
        // The request's own value is the bridge's to check; the environment is checked here.
        for bad in [
            "0",
            "5000001",
            "-1",
            "1e6",
            "12abc",
            "99999999999999999999",
            "\u{202E}5",
            "0x10",
        ] {
            let c = cfg_of(&["app"], &[(ENV_DEMO_COUNT, bad)]);
            let e = resolve_source(&auto(), &c).unwrap_err();
            assert_eq!(e.code, "badRequest", "{bad:?}");
        }
        // A bad environment value is ignored when the request carries its own count.
        let bad_env = cfg_of(&["app"], &[(ENV_DEMO_COUNT, "nope")]);
        assert!(resolve_source(&request, &bad_env).is_ok());
        for ok in ["1", "5000000"] {
            let c = cfg_of(&["app"], &[(ENV_DEMO_COUNT, ok)]);
            assert!(resolve_source(&auto(), &c).is_ok(), "{ok}");
        }
    }

    #[test]
    fn contract_source_passes_through() {
        let cfg = InitConfig {
            source: InitSource::Contract,
            ..auto()
        };
        let bad_env = cfg_of(&["app", "--db"], &[(ENV_DEMO_COUNT, "nope")]);
        assert_eq!(
            resolve_source(&cfg, &bad_env),
            Ok::<_, BackendError>(Resolved::Generated(cfg))
        );
    }

    #[test]
    fn queries_before_init_are_not_initialized() {
        let state = AppState::new(ShellConfig::default());
        let q = Query {
            surface: whosmailing_bridge::Surface::Size,
            box_filter: whosmailing_bridge::BoxFilter::All,
            read: whosmailing_bridge::ReadFilter::All,
            sources: vec![],
            group_by: vec![whosmailing_bridge::Axis::Domain],
            path: vec![],
            search: None,
            limit: 10,
            sort: whosmailing_bridge::SortKey::Surface,
            descending: true,
            generation: None,
        };
        assert_eq!(query_level(&state, &q).unwrap_err().code, "notInitialized");
        let node = PathStep {
            axis: whosmailing_bridge::Axis::Domain,
            key: 1,
        };
        assert_eq!(
            node_detail(&state, &q, &node).unwrap_err().code,
            "notInitialized"
        );
    }

    #[test]
    fn guarded_turns_a_panic_into_internal() {
        let e = guarded::<()>(|| panic!("boom")).unwrap_err();
        assert_eq!(e.code, "internal");
        assert!(e.message.contains("boom"));
    }

    #[test]
    fn the_store_version_ignores_the_database_argument_and_variable() {
        let store = Channel::Store.places().expect("places");
        let planted = [(ENV_DB, "C:/other/whosmailing.db")];
        for args in [
            &["app", "--db", "C:/other/whosmailing.db"][..],
            &["app", "--db=C:/other/whosmailing.db"],
            &["app", "--db"],
            &["app"],
        ] {
            let cfg = cfg_of(args, &planted).for_channel(Channel::Store, store.clone());
            assert_eq!(cfg.db(), None, "{args:?}");
            assert_eq!(cfg.args_error, None, "{args:?}");
            assert_eq!(cfg.places(), &store);
        }
        let direct = cfg_of(&["app"], &planted);
        assert_eq!(
            direct
                .clone()
                .for_channel(Channel::Direct, Places::direct()),
            direct
        );
    }
}
