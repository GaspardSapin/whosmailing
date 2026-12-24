//! `whosmailing detail`: detail of one node (`Model::node_detail`).
//! JSON = `NodeDetail`.

use crate::args::DetailArgs;
use crate::cmd::load_source;
use crate::error::CliError;
use crate::output::{emit, emit_json, render_detail};
use crate::resolve::{build_query, resolve_step};

/// Runs `detail`.
///
/// # Errors
/// Store errors (3), unknown labels and rejected queries/nodes (4).
pub fn run(a: &DetailArgs, json: bool) -> Result<(), CliError> {
    let model = load_source(&a.source)?;
    let q = build_query(&model, &a.query)?;
    let node = resolve_step(&model, &a.node)?;
    let d = model.node_detail(&q, node)?;
    if json {
        emit_json(&d)
    } else {
        emit(&render_detail(&d))
    }
}
