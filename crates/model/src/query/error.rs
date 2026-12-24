//! `QueryError` (spec §2.1): every invalid query is reported, never a panic.

use super::types::Axis;

/// Why a query was rejected. With feature `serde`, serializes as
/// `{ "code": "<variantName>", "message": "<Display text>" }`.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum QueryError {
    /// `group_by` is empty.
    #[error("group_by must contain at least one axis")]
    EmptyGroupBy,
    /// An axis appears twice in `group_by`.
    #[error("axis `{0}` appears more than once in group_by")]
    DuplicateAxis(Axis),
    /// `Message` is present but not the last axis.
    #[error("the message axis must be the last axis of group_by")]
    MessageNotLast,
    /// `path` (plus the requested node) is as long as `group_by` or longer.
    #[error("path is deeper than group_by allows")]
    PathTooDeep,
    /// A path step (or node) does not use the axis expected at its depth.
    #[error("path step {depth}: expected axis `{expected}`, got `{got}`")]
    PathAxisMismatch {
        /// Depth of the offending step.
        depth: u32,
        /// Axis expected at that depth (`group_by[depth]`).
        expected: Axis,
        /// Axis received.
        got: Axis,
    },
    /// A key does not exist on its axis (unknown id, impossible year, removed row).
    #[error("unknown key {key} on axis `{axis}`")]
    UnknownKey {
        /// Axis of the key.
        axis: Axis,
        /// Offending key.
        key: u32,
    },
    /// The query was built against another model generation.
    #[error("stale generation: query has {expected}, model is at {current}")]
    StaleGeneration {
        /// Generation carried by the query.
        expected: u64,
        /// Current model generation.
        current: u64,
    },
    /// A `Message` key is referenced but `generation` is `None`.
    #[error("a message key requires the query generation")]
    MissingGeneration,
}

impl QueryError {
    /// Stable machine code (camelCase variant name).
    pub const fn code(&self) -> &'static str {
        match self {
            QueryError::EmptyGroupBy => "emptyGroupBy",
            QueryError::DuplicateAxis(_) => "duplicateAxis",
            QueryError::MessageNotLast => "messageNotLast",
            QueryError::PathTooDeep => "pathTooDeep",
            QueryError::PathAxisMismatch { .. } => "pathAxisMismatch",
            QueryError::UnknownKey { .. } => "unknownKey",
            QueryError::StaleGeneration { .. } => "staleGeneration",
            QueryError::MissingGeneration => "missingGeneration",
        }
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for QueryError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("QueryError", 2)?;
        st.serialize_field("code", self.code())?;
        st.serialize_field("message", &self.to_string())?;
        st.end()
    }
}
