//! `Session`: a loaded `Model` plus its `BackendInfo` (spec 02-ui.md section 3.3).

use whosmailing_model::Model;
use whosmailing_model::demo::{DemoConfig, generate};

use crate::convert;
use crate::dto::{BackendInfo, LevelResult, Mode, NodeDetail, PathStep, Query};
use crate::error::BackendError;
use crate::fixture::contract_model;
use crate::source::{self, AccountInfo, InitConfig, InitSource, SourceInfo};

/// Account of the demo and contract sources.
pub const DEMO_EMAIL: &str = "demo@gmail.com";

/// Longest `Query.search`, in Unicode scalar values (the UI caps its input at the same value). A
/// longer needle is `badRequest`: the cost of a needle is its length times the number of non-ASCII
/// names (SECURITY.md S2-3).
pub const MAX_SEARCH_CHARS: usize = 256;

/// Rejects a query the bridge refuses to run, before any model work. `O(MAX_SEARCH_CHARS)`.
pub(crate) fn check_query(q: &Query) -> Result<(), BackendError> {
    if let Some(search) = &q.search
        && search.chars().nth(MAX_SEARCH_CHARS).is_some()
    {
        return Err(BackendError::bad_request(&format!(
            "search is longer than {MAX_SEARCH_CHARS} characters"
        )));
    }
    Ok(())
}

/// A loaded model and the information the UI needs about it. `Send + Sync`: the Tauri shell keeps
/// it in an `Arc` behind a lock, the wasm build in a `thread_local!`.
pub struct Session {
    model: Model,
    info: BackendInfo,
}

impl Session {
    /// Builds the session of an `init` request: `auto` and `demo` generate the demo, `contract`
    /// builds the contract fixture. `info().load_ms` is the wall time of the generation, 0 on wasm
    /// (no clock there: the frontend measures it).
    ///
    /// # Errors
    /// `badRequest` for a demo count outside `1..=5_000_000` or an unreadable seed; `unsupported` for
    /// `InitSource::Account` (only the native shell serves it).
    pub fn from_config(cfg: &InitConfig, mode: Mode) -> Result<Session, BackendError> {
        #[cfg(not(target_arch = "wasm32"))]
        let started = std::time::Instant::now();
        let (model, source, sources) = match cfg.source {
            InitSource::Contract => (contract_model(), SourceInfo::Contract, vec![0, 1]),
            // The scan results come from the shell (a live model or a database), never from this generator.
            InitSource::Account => return Err(BackendError::unsupported()),
            InitSource::Auto | InitSource::Demo => {
                let p = source::validate(cfg)?;
                let model = generate(&DemoConfig {
                    seed: p.seed,
                    count: p.count,
                    ..DemoConfig::default()
                });
                let source = SourceInfo::Demo {
                    count: p.count,
                    seed: p.seed.to_string(),
                };
                (model, source, vec![0])
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        let load_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        #[cfg(target_arch = "wasm32")]
        let load_ms = 0;
        let accounts = vec![AccountInfo {
            id: 0,
            email: DEMO_EMAIL.to_owned(),
            sources,
        }];
        Ok(Session::from_model(model, source, accounts, mode, load_ms))
    }

    /// Wraps an already loaded model (the shell, after `Store::load_model`).
    pub fn from_model(
        model: Model,
        source: SourceInfo,
        accounts: Vec<AccountInfo>,
        mode: Mode,
        load_ms: u64,
    ) -> Session {
        let info = BackendInfo {
            mode,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            source,
            stats: convert::stats(&model.stats()),
            accounts,
            palette: source::palette(),
            load_ms,
        };
        Session { model, info }
    }

    /// What `init` returns.
    pub fn info(&self) -> &BackendInfo {
        &self.info
    }

    /// The loaded model (read-only; tests and the shell).
    pub fn model(&self) -> &Model {
        &self.model
    }

    /// One level of the drill-down.
    ///
    /// # Errors
    /// `badRequest` for a `search` over 256 characters, or the `QueryError` code (`emptyGroupBy`,
    /// `unknownKey`, `staleGeneration`, ...).
    pub fn query_level(&self, q: &Query) -> Result<LevelResult, BackendError> {
        check_query(q)?;
        let r = self.model.query_level(&convert::query(q))?;
        Ok(convert::level(&r))
    }

    /// Detail of one node of the level described by `q`.
    ///
    /// # Errors
    /// Same as [`Session::query_level`], plus `pathAxisMismatch` or `unknownKey` for a bad node.
    pub fn node_detail(&self, q: &Query, node: &PathStep) -> Result<NodeDetail, BackendError> {
        check_query(q)?;
        let d = self.model.node_detail(&convert::query(q), (*node).into())?;
        Ok(convert::detail(&d))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_is_send_and_sync() {
        fn check<T: Send + Sync>() {}
        check::<Session>();
    }

    #[test]
    fn search_cap_counts_characters_not_bytes() {
        let cfg = InitConfig {
            source: InitSource::Contract,
            demo_count: None,
            demo_seed: None,
        };
        let s = Session::from_config(&cfg, Mode::Wasm).unwrap();
        let query = |search: String| -> Query {
            serde_json::from_value(serde_json::json!({
                "surface": "size", "box": "all", "read": "all", "sources": [],
                "groupBy": ["domain", "message"], "path": [], "search": search, "limit": 10,
                "sort": "surface", "descending": true, "generation": null
            }))
            .unwrap()
        };
        // 256 two-byte chars (512 bytes) are accepted, 257 chars are not; 4-byte chars count once.
        assert!(
            s.query_level(&query("\u{e9}".repeat(MAX_SEARCH_CHARS)))
                .is_ok()
        );
        assert!(
            s.query_level(&query("\u{1F600}".repeat(MAX_SEARCH_CHARS)))
                .is_ok()
        );
        for bad in ["\u{e9}".repeat(MAX_SEARCH_CHARS + 1), "x".repeat(1 << 20)] {
            let e = s.query_level(&query(bad.clone())).unwrap_err();
            assert_eq!(e.code, "badRequest");
            assert!(e.message.contains("256"), "{}", e.message);
            let node = PathStep {
                axis: crate::dto::Axis::Domain,
                key: 1,
            };
            assert_eq!(
                s.node_detail(&query(bad), &node).unwrap_err().code,
                "badRequest"
            );
        }
    }

    #[test]
    fn the_account_source_is_unsupported_off_the_native_shell() {
        let cfg = InitConfig {
            source: InitSource::Account,
            demo_count: None,
            demo_seed: None,
        };
        assert_eq!(
            Session::from_config(&cfg, Mode::Wasm).err().unwrap().code,
            "unsupported"
        );
        // `init` refuses it before the hook that drops the previous session.
        let mut hook_called = false;
        let (text, session) = crate::api::init_with(
            r#"{"source":"account","demoCount":null,"demoSeed":null}"#,
            Mode::Wasm,
            || {
                hook_called = true;
            },
        );
        assert!(session.is_none());
        assert!(!hook_called);
        assert!(text.contains(r#""code":"unsupported""#), "{text}");
    }

    #[test]
    fn contract_session_info() {
        let cfg = InitConfig {
            source: InitSource::Contract,
            demo_count: None,
            demo_seed: None,
        };
        let s = Session::from_config(&cfg, Mode::Wasm).unwrap();
        assert_eq!(s.info().source, SourceInfo::Contract);
        assert_eq!(s.info().stats.rows, 2_000);
        assert_eq!(s.info().accounts.len(), 1);
        assert_eq!(s.info().palette.colors.len(), 11);
    }

    #[test]
    fn demo_session_info() {
        let cfg = InitConfig {
            source: InitSource::Auto,
            demo_count: Some(1_000),
            demo_seed: Some("0x2A".into()),
        };
        let s = Session::from_config(&cfg, Mode::Tauri).unwrap();
        assert_eq!(
            s.info().source,
            SourceInfo::Demo {
                count: 1_000,
                seed: "42".into()
            }
        );
        assert_eq!(s.info().stats.rows, 1_000);
        assert_eq!(s.info().accounts[0].email, DEMO_EMAIL);
        let bad = InitConfig {
            demo_count: Some(0),
            ..cfg
        };
        assert_eq!(
            Session::from_config(&bad, Mode::Tauri).err().unwrap().code,
            "badRequest"
        );
    }
}
