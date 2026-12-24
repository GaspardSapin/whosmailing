//! `axis=label` arguments → [`PathStep`]s, and query assembly.
//!
//! Parsing (`parse_axis`, `parse_label_step`) happens in clap and needs no
//! model; resolution (`resolve_step`) uses [`Model::resolve_key`]: Year =
//! decimal year, Message = decimal row id, Label = exact then ASCII
//! case-insensitive, other axes = exact after lowercasing.

use whosmailing_model::{Axis, Model, PathStep, Query};

use crate::args::QueryFlags;
use crate::error::CliError;

/// An `axis=label` argument before resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelStep {
    /// Axis named before `=`.
    pub axis: Axis,
    /// Everything after the first `=` (may be empty, may contain `=`).
    pub label: String,
}

/// Parses an axis name (`domain`, `sender`, `message`, `year`, `label`, `subdomain`).
pub fn parse_axis(s: &str) -> Result<Axis, String> {
    Axis::from_name(s).ok_or_else(|| {
        format!(
            "unknown axis `{s}` (expected one of: {})",
            Axis::ALL.map(Axis::name).join(", ")
        )
    })
}

/// Parses `<axis>=<label>`; splits on the first `=`.
pub fn parse_label_step(s: &str) -> Result<LabelStep, String> {
    let (axis, label) = s
        .split_once('=')
        .ok_or_else(|| format!("expected `<axis>=<label>`, got `{s}`"))?;
    Ok(LabelStep {
        axis: parse_axis(axis)?,
        label: label.to_owned(),
    })
}

/// Resolves one label to a key on its axis.
///
/// # Errors
/// [`CliError::UnknownLabel`] (exit 4) when the model has no such label.
pub fn resolve_step(model: &Model, step: &LabelStep) -> Result<PathStep, CliError> {
    model
        .resolve_key(step.axis, &step.label)
        .map(|key| PathStep {
            axis: step.axis,
            key,
        })
        .ok_or_else(|| CliError::UnknownLabel {
            axis: step.axis,
            label: step.label.clone(),
        })
}

/// Builds the model query from the command-line flags, resolving the path.
///
/// `generation` is always set to the model's current generation, so Message
/// keys (row ids) in the path or node are accepted.
///
/// # Errors
/// [`CliError::UnknownLabel`] for an unresolvable path label. Shape errors
/// (duplicate axes, path/axis mismatch) are left to the model (`QueryError`).
pub fn build_query(model: &Model, flags: &QueryFlags) -> Result<Query, CliError> {
    let path = flags
        .path
        .iter()
        .map(|s| resolve_step(model, s))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Query {
        surface: flags.surface.into(),
        box_filter: flags.box_filter.into(),
        read: flags.read.into(),
        sources: Vec::new(),
        group_by: flags.group_by.clone(),
        path,
        search: flags.search.clone().filter(|s| !s.is_empty()),
        limit: flags.limit,
        sort: flags.sort.into(),
        descending: !flags.asc,
        generation: Some(model.generation()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use whosmailing_model::{DemoConfig, generate};

    #[test]
    fn parse_steps() {
        assert_eq!(
            parse_label_step("domain=apple.com"),
            Ok(LabelStep {
                axis: Axis::Domain,
                label: "apple.com".into()
            })
        );
        assert_eq!(parse_label_step("Year=2019").unwrap().axis, Axis::Year);
        assert_eq!(parse_label_step("label=").unwrap().label, "");
        assert_eq!(parse_label_step("label=a=b").unwrap().label, "a=b");
        assert!(parse_label_step("domain").is_err());
        assert!(parse_label_step("planet=earth").is_err());
    }

    #[test]
    fn resolve_against_demo() {
        let m = generate(&DemoConfig {
            count: 2_000,
            ..DemoConfig::default()
        });
        let y = resolve_step(
            &m,
            &LabelStep {
                axis: Axis::Year,
                label: "2019".into(),
            },
        )
        .unwrap();
        assert_eq!(y.key, 2019);
        let d = resolve_step(
            &m,
            &LabelStep {
                axis: Axis::Domain,
                label: "Apple.COM".into(),
            },
        )
        .unwrap();
        assert_eq!(m.dict().domains().get(d.key), "apple.com");
        let err = resolve_step(
            &m,
            &LabelStep {
                axis: Axis::Domain,
                label: "no-such-domain.invalid".into(),
            },
        )
        .unwrap_err();
        assert_eq!(err.exit_code(), 4);
    }
}
