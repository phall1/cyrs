//! Schema-file linter (spec 0002 §9).
//!
//! A small pass over an [`InMemorySchema`] that surfaces issues a schema
//! author wants to know about after the file has loaded successfully.
//! Load-time errors (duplicate labels, unknown label references in rel
//! endpoints, malformed type strings) are not repeated here — those are
//! fatal and caught by [`crate::file::load_from_toml_str`]. The linter
//! returns only **post-load** issues that should not block loading but
//! are still worth surfacing.
//!
//! # Checks at v0
//!
//! | Code    | Severity | Check                                         |
//! | ------- | -------- | --------------------------------------------- |
//! | `E3010` | Error    | Property or parameter type is an opaque v0    |
//! |         |          | type (`DURATION`, `POINT`, `MAP`) whose       |
//! |         |          | structural meaning is deferred.               |
//! | `W6010` | Warning  | Label declared but not referenced by any      |
//! |         |          | relationship type endpoint.                   |
//!
//! Diagnostic codes are registered in
//! `crates/cyrs-diag/src/codes.rs` per AGENTS.md §7. The linter
//! carries the code as a `&'static str` rather than the [`DiagCode`]
//! enum itself so `cyrs-schema` can keep its single-edge dependency
//! on `cyrs-syntax` (spec 0001 §3.1).
//!
//! [`DiagCode`]: https://docs.rs/cyrs-diag

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::{InMemorySchema, PropertyType};

/// Severity assigned to a [`SchemaLint`] issue.
///
/// Mirrors the `E` / `W` letter derived from the diagnostic-code range
/// (spec 0001 §10.2) without forcing a dependency on `cyrs-diag`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[non_exhaustive]
pub enum LintSeverity {
    /// A fatal issue — callers exit non-zero.
    Error,
    /// A non-fatal advisory — callers log and continue.
    Warning,
}

impl LintSeverity {
    /// Render as lowercase (`error`, `warning`) for text output.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

/// A single issue surfaced by the schema linter.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[non_exhaustive]
pub struct SchemaLint {
    /// Stable diagnostic code (`E3010`, `W6010`, …). Registered in
    /// `cyrs-diag`.
    pub code: &'static str,
    /// Severity classification.
    pub severity: LintSeverity,
    /// Human-readable message. Stable wording for snapshot testing.
    pub message: String,
}

impl SchemaLint {
    fn error(code: &'static str, message: String) -> Self {
        Self {
            code,
            severity: LintSeverity::Error,
            message,
        }
    }

    fn warning(code: &'static str, message: String) -> Self {
        Self {
            code,
            severity: LintSeverity::Warning,
            message,
        }
    }
}

impl core::fmt::Display for SchemaLint {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "{sev}[{code}]: {msg}",
            sev = self.severity.as_str(),
            code = self.code,
            msg = self.message,
        )
    }
}

/// Run every v0 check against `schema` and return the resulting lint
/// list. Order is deterministic: checks run in registry order, each
/// check emits its findings in sorted-name order.
#[must_use]
pub fn lint(schema: &InMemorySchema) -> Vec<SchemaLint> {
    let mut out = Vec::new();
    lint_opaque_types(schema, &mut out);
    lint_unreachable_labels(schema, &mut out);
    out
}

/// `E3010`: types the format reserves but does not define (spec 0002 §4, §20).
fn lint_opaque_types(schema: &InMemorySchema, out: &mut Vec<SchemaLint>) {
    let mut check = |what: String, ty: &PropertyType| {
        if let Some(name) = opaque_type_name(ty) {
            let message = format!(
                "{what} has opaque type `{name}`; \
                 v0 does not yet resolve `{name}` structurally (spec 0002 §4, §20)"
            );
            out.push(SchemaLint::error("E3010", message));
        }
    };
    for (label, properties) in &schema.labels {
        for p in properties {
            check(format!("property `{label}.{}`", p.name), &p.ty);
        }
    }
    for rel in schema.rel_types() {
        for p in &rel.properties {
            let what = format!("relationship `{}` property `{}`", rel.name, p.name);
            check(what, &p.ty);
        }
    }
    for p in schema.parameters() {
        check(format!("parameter `${}`", p.name), &p.ty);
    }
}

fn opaque_type_name(ty: &PropertyType) -> Option<&str> {
    match ty {
        PropertyType::Opaque(name) => Some(name),
        PropertyType::List(element) => opaque_type_name(element),
        _ => None,
    }
}

/// `W6010`: labels that no relationship type connects.
fn lint_unreachable_labels(schema: &InMemorySchema, out: &mut Vec<SchemaLint>) {
    let ends = || {
        schema
            .rel_types()
            .flat_map(|r| [&r.start_labels, &r.end_labels])
    };
    // No labels at all stand for every label.
    if ends().any(Vec::is_empty) {
        return;
    }
    for label in schema.labels.keys() {
        if !ends().any(|labels| labels.contains(label)) {
            let message = format!(
                "label `{label}` is declared but not used by any relationship type; \
                 confirm this is intentional (spec 0002 §9)"
            );
            out.push(SchemaLint::warning("W6010", message));
        }
    }
}
