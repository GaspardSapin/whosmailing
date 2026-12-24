//! `Queryable` and `LiveSession` (spec 04-scan.md section 8.3): queries over a model that a scan keeps growing.
//!
//! Native only (`cfg(not(target_arch = "wasm32"))`): the wasm build has no threads and no scan. A
//! [`LiveSession`] shares the model with the scan writer through `Arc<RwLock<Model>>`; every query takes the read
//! lock for the duration of the call and never keeps it. The writer takes the write lock only to append one chunk,
//! and appends never change `Model::generation` (only `compact` does), so the keys of a level stay valid while
//! the model grows. A poisoned lock (a writer panicked) is `internal`, never a panic here.

use std::sync::{Arc, RwLock};

use whosmailing_model::Model;

use crate::convert;
use crate::dto::{BackendInfo, LevelResult, Mode, ModelStats, NodeDetail, PathStep, Query};
use crate::error::BackendError;
use crate::session::{Session, check_query};
use crate::source::{self, AccountInfo, SourceInfo};

/// What the data commands need from a data holder: a fixed [`Session`] or a [`LiveSession`].
pub trait Queryable: Send + Sync {
    /// What `init` returns. Owned: a live session recomputes its statistics at every call.
    fn info(&self) -> BackendInfo;

    /// One level of the drill-down.
    ///
    /// # Errors
    /// `badRequest` for a `search` over 256 characters, the `QueryError` code (`emptyGroupBy`, `unknownKey`,
    /// `staleGeneration`, ...), or `internal` for a poisoned lock.
    fn query_level(&self, q: &Query) -> Result<LevelResult, BackendError>;

    /// Detail of one node of the level described by `q`.
    ///
    /// # Errors
    /// Same as [`Queryable::query_level`], plus `pathAxisMismatch` or `unknownKey` for a bad node.
    fn node_detail(&self, q: &Query, node: &PathStep) -> Result<NodeDetail, BackendError>;
}

impl Queryable for Session {
    fn info(&self) -> BackendInfo {
        Session::info(self).clone()
    }

    fn query_level(&self, q: &Query) -> Result<LevelResult, BackendError> {
        Session::query_level(self, q)
    }

    fn node_detail(&self, q: &Query, node: &PathStep) -> Result<NodeDetail, BackendError> {
        Session::node_detail(self, q, node)
    }
}

/// A session over a model shared with a running scan.
pub struct LiveSession {
    model: Arc<RwLock<Model>>,
    /// The info built at construction; `info()` replaces its statistics by fresh ones.
    base: BackendInfo,
}

impl LiveSession {
    /// Wraps the live model of a scan. `source` and `accounts` describe it (the shell gives the database file
    /// name, never a path); the statistics are read from the model, here and at every `info()` call.
    pub fn new(
        model: Arc<RwLock<Model>>,
        source: SourceInfo,
        accounts: Vec<AccountInfo>,
        mode: Mode,
    ) -> LiveSession {
        let stats = match model.read() {
            Ok(m) => convert::stats(&m.stats()),
            Err(_) => empty_stats(),
        };
        let base = BackendInfo {
            mode,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            source,
            stats,
            accounts,
            palette: source::palette(),
            load_ms: 0,
        };
        LiveSession { model, base }
    }

    /// The shared model, for the shell and the tests.
    pub fn model(&self) -> &Arc<RwLock<Model>> {
        &self.model
    }

    fn poisoned() -> BackendError {
        BackendError::internal("the model lock is poisoned")
    }
}

/// Statistics of no model at all (a poisoned lock at construction).
fn empty_stats() -> ModelStats {
    ModelStats {
        rows: 0,
        live_rows: 0,
        bytes: 0,
        unread: 0,
        addresses: 0,
        domains: 0,
        hosts: 0,
        labels: 0,
        label_sets: 0,
        sources: 0,
        generation: 0,
    }
}

impl Queryable for LiveSession {
    /// The construction-time info with fresh statistics; when the lock is poisoned, the statistics of the
    /// construction are kept (a later query reports `internal`).
    fn info(&self) -> BackendInfo {
        let mut info = self.base.clone();
        if let Ok(m) = self.model.read() {
            info.stats = convert::stats(&m.stats());
        }
        info
    }

    fn query_level(&self, q: &Query) -> Result<LevelResult, BackendError> {
        check_query(q)?;
        let model = self.model.read().map_err(|_| Self::poisoned())?;
        let r = model.query_level(&convert::query(q))?;
        Ok(convert::level(&r))
    }

    fn node_detail(&self, q: &Query, node: &PathStep) -> Result<NodeDetail, BackendError> {
        check_query(q)?;
        let model = self.model.read().map_err(|_| Self::poisoned())?;
        let d = model.node_detail(&convert::query(q), (*node).into())?;
        Ok(convert::detail(&d))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::Axis;
    use crate::fixture::contract_model;
    use crate::session::MAX_SEARCH_CHARS;
    use whosmailing_model::{Flags, MessageInput};

    fn query(search: Option<String>) -> Query {
        serde_json::from_value(serde_json::json!({
            "surface": "size", "box": "all", "read": "all", "sources": [],
            "groupBy": ["domain", "message"], "path": [], "search": search, "limit": 10,
            "sort": "surface", "descending": true, "generation": null
        }))
        .unwrap()
    }

    fn live() -> LiveSession {
        LiveSession::new(
            Arc::new(RwLock::new(contract_model())),
            SourceInfo::Contract,
            Vec::new(),
            Mode::Tauri,
        )
    }

    #[test]
    fn live_session_is_send_and_sync() {
        fn check<T: Send + Sync>() {}
        check::<LiveSession>();
        check::<Box<dyn Queryable>>();
    }

    /// The JSON of a value with the timings zeroed (`elapsedUs` differs between two runs).
    fn json<T: serde::Serialize>(v: &T) -> String {
        crate::api::normalize_response(&serde_json::to_string(v).unwrap())
    }

    #[test]
    fn a_live_session_answers_like_a_session_over_the_same_model() {
        let live = live();
        let plain = Session::from_model(
            contract_model(),
            SourceInfo::Contract,
            Vec::new(),
            Mode::Tauri,
            0,
        );
        let q = query(None);
        let level = plain.query_level(&q).unwrap();
        assert_eq!(json(&live.query_level(&q).unwrap()), json(&level));
        let node = PathStep {
            axis: Axis::Domain,
            key: level.nodes[0].key,
        };
        assert_eq!(
            json(&Queryable::node_detail(&live, &q, &node).unwrap()),
            json(&Queryable::node_detail(&plain, &q, &node).unwrap())
        );
        assert_eq!(Queryable::info(&live).stats, Queryable::info(&plain).stats);
    }

    #[test]
    fn info_follows_an_append_and_the_generation_does_not_move() {
        let live = live();
        let before = live.info().stats;
        let labels: [&str; 0] = [];
        live.model().write().unwrap().append(&[MessageInput {
            src: 0,
            uid: 9_999_999,
            gm_msgid: 1,
            size: 1_000,
            day: 20_000,
            flags: Flags::default(),
            labels: &labels,
            party: None,
        }]);
        let after = live.info().stats;
        assert_eq!(after.rows, before.rows + 1);
        assert_eq!(after.bytes, before.bytes + 1_000);
        assert_eq!(after.generation, before.generation);
        // A level read before the append keeps its generation, so its keys stay valid.
        assert!(live.query_level(&query(None)).is_ok());
    }

    #[test]
    fn the_search_cap_is_shared_with_session() {
        let live = live();
        let e = live
            .query_level(&query(Some("x".repeat(MAX_SEARCH_CHARS + 1))))
            .unwrap_err();
        assert_eq!(e.code, "badRequest");
    }

    #[test]
    fn a_poisoned_lock_is_internal_not_a_panic() {
        let live = live();
        let model = Arc::clone(live.model());
        let _ = std::thread::spawn(move || {
            let _guard = model.write().unwrap();
            panic!("poison the lock");
        })
        .join();
        let e = live.query_level(&query(None)).unwrap_err();
        assert_eq!(e.code, "internal");
        let node = PathStep {
            axis: Axis::Domain,
            key: 0,
        };
        assert_eq!(
            live.node_detail(&query(None), &node).unwrap_err().code,
            "internal"
        );
        // `info` still answers, with the construction-time statistics.
        assert!(live.info().stats.rows > 0);
    }
}
