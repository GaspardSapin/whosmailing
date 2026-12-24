//! `whosmailing-model`: the pure, wasm-compatible core of WhosMailing.
//!
//! Holds mailbox metadata as a struct of arrays (one `Vec` per field), interns
//! every repeated string, and answers aggregation queries (group-by, drill-down,
//! top-N, detail) over up to a few million messages. Also hosts the deterministic
//! demo generator. See `docs/specs/01-core-model.md` §1–3 and §6.
//!
//! Cargo features:
//! - `parallel` (default): fold row chunks with `rayon`; sequential otherwise (wasm).
//! - `serde` (default): `Serialize`/`Deserialize` on the public query types.
//!
//! Entry points: [`Model`] (mutations, [`Model::query_level`],
//! [`Model::node_detail`], [`Model::select_rows`]) and [`demo::generate`].

#![warn(missing_docs)]

pub mod attach;
pub mod color;
pub mod columns;
pub mod dates;
pub mod demo;
pub mod dict;
mod exec;
pub mod flags;
pub mod intern;
mod model;
pub mod query;
mod uid_index;

pub use attach::{AttachKind, AttachSummary, AttachTable};
pub use color::{
    Color, OTHERS_COLOR, PALETTE, TILE_INK, TILE_INK_SECONDARY_ALPHA, UNKNOWN_COLOR, domain_color,
    palette_index, text_color,
};
pub use columns::Columns;
pub use demo::{DemoConfig, generate};
pub use dict::{Dictionaries, INBOX_LABEL, LabelSets, PartyInput};
pub use exec::{CHUNK_ROWS, SCRATCH_BUDGET};
pub use flags::Flags;
pub use intern::{InternError, StrPool};
pub use model::{IdKind, MessageInput, Model, ModelError, RawRow};
pub use query::{
    AttachStat, AttachmentSplit, Axis, BoxFilter, LevelResult, ModelStats, Node, NodeDetail,
    OthersBucket, PathStep, Query, QueryError, ReadFilter, SortKey, Surface, Totals, YearBucket,
};

#[cfg(test)]
mod tests {
    #[test]
    fn model_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<crate::Model>();
    }
}
