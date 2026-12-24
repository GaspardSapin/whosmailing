//! WhosMailing browser mode (spec `docs/specs/02-ui.md` section 4.2): the three `wasm-bindgen` exports
//! `init`, `call` and `version`, thin glue over `whosmailing-bridge`. JSON text goes in and out; every
//! reply is an envelope `{"ok": ...}` or `{"error": BackendError}`.
//!
//! State is one `thread_local!` `Session`. A reload (`init`) drops the previous session before the
//! new data is built, so two models never coexist; a rejected request keeps the old session.
//!
//! The `wasm-bindgen` crate is pinned with `=` in the root `Cargo.toml` and must equal the
//! `wasm-bindgen` CLI version (`make wasm-pkg` checks it). Panics abort on wasm32: the model never
//! panics on a query (spec 01 section 11).

use std::cell::RefCell;

use wasm_bindgen::prelude::wasm_bindgen;
use whosmailing_bridge::{Mode, Session, dispatch, init_with};

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

/// Loads the data described by `config_json` (an `InitConfig`) and returns the envelope with the
/// `BackendInfo`. Idempotent: a second call reloads.
#[wasm_bindgen]
pub fn init(config_json: &str) -> String {
    let (reply, session) = init_with(config_json, Mode::Wasm, || {
        // Free the old model before the new one is built (a wasm heap never shrinks).
        let old = SESSION.with(|s| s.borrow_mut().take());
        drop(old);
    });
    if let Some(session) = session {
        SESSION.with(|s| *s.borrow_mut() = Some(session));
    }
    reply
}

/// Runs `op` (`"queryLevel"` or `"nodeDetail"`) on the loaded data and returns the envelope.
#[wasm_bindgen]
pub fn call(op: &str, payload_json: &str) -> String {
    SESSION.with(|s| dispatch(s.borrow().as_ref(), op, payload_json))
}

/// Version of the engine (the bridge crate).
#[wasm_bindgen]
pub fn version() -> String {
    whosmailing_bridge::VERSION.to_owned()
}
