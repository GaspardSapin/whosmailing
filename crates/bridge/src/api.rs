//! `dispatch`: JSON text in, JSON text out, shared by `crates/wasm` and the golden tests
//! (spec 02-ui.md section 3.3). The result is an envelope: `{"ok": ...}` or `{"error": ...}`.
//!
//! Operations: `queryLevel` (payload: a `Query`) and `nodeDetail` (payload: a
//! [`NodeDetailRequest`], `{"query": Query, "node": PathStep}`). `init` has its own entry point,
//! [`init_with`], because it creates the session.

use std::panic::{AssertUnwindSafe, catch_unwind};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::dto::{Mode, PathStep, Query};
use crate::error::BackendError;
use crate::session::Session;
use crate::source::{self, InitConfig};

/// The payload of `nodeDetail`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "bindings.ts")
)]
pub struct NodeDetailRequest {
    /// The level the node belongs to.
    pub query: Query,
    /// The node.
    pub node: PathStep,
}

#[derive(Serialize)]
enum Envelope<'a, T: Serialize> {
    #[serde(rename = "ok")]
    Ok(&'a T),
    #[serde(rename = "error")]
    Err(&'a BackendError),
}

const FALLBACK: &str =
    r#"{"error":{"code":"internal","message":"response serialization failed","details":null}}"#;

/// `{"ok": <value>}`.
pub fn envelope_ok<T: Serialize>(v: &T) -> String {
    serde_json::to_string(&Envelope::Ok(v)).unwrap_or_else(|_| FALLBACK.to_owned())
}

/// `{"error": <BackendError>}`.
pub fn envelope_err(e: &BackendError) -> String {
    serde_json::to_string(&Envelope::<()>::Err(e)).unwrap_or_else(|_| FALLBACK.to_owned())
}

fn parse<T: DeserializeOwned>(payload: &str) -> Result<T, BackendError> {
    serde_json::from_str(payload).map_err(|e| BackendError::bad_request(&e.to_string()))
}

fn run(session: Option<&Session>, op: &str, payload: &str) -> Result<String, BackendError> {
    if op != "queryLevel" && op != "nodeDetail" {
        return Err(BackendError::bad_request(&format!("unknown op `{op}`")));
    }
    let session = session.ok_or_else(BackendError::not_initialized)?;
    match op {
        "queryLevel" => {
            let q: Query = parse(payload)?;
            Ok(envelope_ok(&session.query_level(&q)?))
        }
        _ => {
            let r: NodeDetailRequest = parse(payload)?;
            Ok(envelope_ok(&session.node_detail(&r.query, &r.node)?))
        }
    }
}

/// Runs `op` (`"queryLevel"` or `"nodeDetail"`) with a JSON `payload` and returns the envelope text.
///
/// Never panics on any input (a panic of the model is caught on native targets and becomes
/// `internal`; on wasm32 panics abort, which the model's no-panic guarantee makes unreachable).
/// An unknown `op` is `badRequest`; a missing `session` is `notInitialized`; malformed JSON, a
/// wrong field type, an unknown field or an out-of-range integer is `badRequest`.
pub fn dispatch(session: Option<&Session>, op: &str, payload: &str) -> String {
    match catch_unwind(AssertUnwindSafe(|| run(session, op, payload))) {
        Ok(Ok(text)) => text,
        Ok(Err(e)) => envelope_err(&e),
        Err(p) => envelope_err(&BackendError::from_panic(p)),
    }
}

/// The `init` operation: parses and validates `config_json`, calls `before_load` (the wasm glue
/// drops its previous session there, so two models never coexist), then builds the session.
///
/// Returns the envelope text (`{"ok": BackendInfo}` or `{"error": ...}`) and the new session on
/// success. A rejected request never calls `before_load`.
pub fn init_with(
    config_json: &str,
    mode: Mode,
    before_load: impl FnOnce(),
) -> (String, Option<Session>) {
    let attempt = catch_unwind(AssertUnwindSafe(|| -> Result<Session, BackendError> {
        let cfg: InitConfig = parse(config_json)?;
        // Refused before `before_load`: a rejected request must not drop the current session.
        if cfg.source == crate::source::InitSource::Account {
            return Err(BackendError::unsupported());
        }
        if cfg.source != crate::source::InitSource::Contract {
            source::validate(&cfg)?;
        }
        before_load();
        Session::from_config(&cfg, mode)
    }));
    match attempt {
        Ok(Ok(session)) => (envelope_ok(session.info()), Some(session)),
        Ok(Err(e)) => (envelope_err(&e), None),
        Err(p) => (envelope_err(&BackendError::from_panic(p)), None),
    }
}

/// [`init_with`] without a hook.
pub fn init(config_json: &str, mode: Mode) -> (String, Option<Session>) {
    init_with(config_json, mode, || {})
}

/// Normalizes a response for the golden files: `elapsedUs` and `loadMs` become 0, the `mode` and
/// `version` of a `BackendInfo` become `"*"` (the same golden serves both transports), keys are sorted and the
/// text is pretty-printed (2 spaces). Text that is not JSON is returned unchanged.
pub fn normalize_response(text: &str) -> String {
    fn walk(v: &mut Value) {
        match v {
            Value::Object(map) => {
                let is_info = map.contains_key("palette") && map.contains_key("mode");
                for (k, child) in map.iter_mut() {
                    if k == "elapsedUs" || k == "loadMs" {
                        *child = Value::from(0);
                    } else if is_info && (k == "mode" || k == "version") {
                        *child = Value::from("*");
                    } else {
                        walk(child);
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(walk),
            _ => {}
        }
    }
    match serde_json::from_str::<Value>(text) {
        Ok(mut v) => {
            walk(&mut v);
            serde_json::to_string_pretty(&v).unwrap_or_else(|_| text.to_owned())
        }
        Err(_) => text.to_owned(),
    }
}
