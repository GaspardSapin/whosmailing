//! `whosmailing query`: one level of the drill-down (`Model::query_level`).
//! JSON = `LevelResult`.

use crate::args::QueryArgs;
use crate::cmd::load_source;
use crate::error::CliError;
use crate::output::{emit, emit_json, render_level};
use crate::resolve::build_query;

/// Runs `query`.
///
/// # Errors
/// Store errors (3), unknown labels and rejected queries (4).
pub fn run(a: &QueryArgs, json: bool) -> Result<(), CliError> {
    let model = load_source(&a.source)?;
    let q = build_query(&model, &a.query)?;
    let r = model.query_level(&q)?;
    if json {
        emit_json(&r)
    } else {
        emit(&render_level(&r))
    }
}
