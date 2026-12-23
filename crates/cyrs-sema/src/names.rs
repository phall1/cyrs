//! Diagnostics for what lowering found wrong (spec §6.2, §6.3).

use cyrs_diag::{DiagCode, Diagnostic};
use cyrs_hir::{HirError, HirErrorKind, VarKind};

use crate::{DialectMode, SemaOptions};

pub(crate) fn kind_name(kind: VarKind) -> &'static str {
    match kind {
        VarKind::Node => "node",
        VarKind::Edge => "relationship",
        VarKind::Path => "path",
        VarKind::Value => "value",
        VarKind::Graph => "graph",
        VarKind::Table => "table",
    }
}

/// `None` for findings that do not matter with these options.
pub(crate) fn diagnostic(error: &HirError, options: &SemaOptions) -> Option<Diagnostic> {
    use DiagCode as C;
    let (code, message) = match &error.kind {
        HirErrorKind::Shadowed(name) => {
            let message = format!("variable `{name}` shadows an outer binding");
            let warning = Diagnostic::warning(C::E1002, error.span, message);
            return options.warn_shadowing.then_some(warning);
        }
        HirErrorKind::OrBeforeXor => {
            let message = "read as `a OR (b XOR c)`, but GQL says `(a OR b) XOR c`; \
                           add parentheses";
            let warning = Diagnostic::warning(C::E4025, error.span, message);
            return (options.dialect == DialectMode::GqlAligned).then_some(warning);
        }
        HirErrorKind::Unresolved(name) => (C::E1001, format!("unresolved variable `{name}`")),
        HirErrorKind::AlreadyBound(name) => {
            (C::E1006, format!("variable `{name}` is already defined"))
        }
        HirErrorKind::KindConflict { name, bound, used } => (
            C::E2008,
            format!(
                "variable `{name}` is bound to a {} but is used as a {} here",
                kind_name(*bound),
                kind_name(*used)
            ),
        ),
        HirErrorKind::RepeatedEdge(name) => (
            C::E2014,
            format!("relationship variable `{name}` is used twice in one pattern"),
        ),
        HirErrorKind::DuplicateColumn(name) => {
            (C::E1007, format!("more than one column is named `{name}`"))
        }
        HirErrorKind::MissingAlias => (
            C::E1008,
            "this expression needs a name; add `AS name`".to_owned(),
        ),
        HirErrorKind::UnknownNodeType(name) => (
            C::E1009,
            format!("the graph type defines no node type `{name}`"),
        ),
        HirErrorKind::NothingToProject => (
            C::E2015,
            "`*` has no variables to stand for here".to_owned(),
        ),
        HirErrorKind::ColumnMismatch => (
            C::E2016,
            "every part of a combined query must return the same columns".to_owned(),
        ),
        HirErrorKind::MixedUnion => (
            C::E2017,
            "different set operators cannot be mixed in one query".to_owned(),
        ),
        HirErrorKind::Misplaced(what) => (C::E2018, (*what).to_owned()),
        HirErrorKind::NoResult => (
            C::E2019,
            "the query ends without returning a result or changing the graph".to_owned(),
        ),
        HirErrorKind::NumberOutOfRange => (C::E2020, "this number is out of range".to_owned()),
        HirErrorKind::MisplacedAggregate(name) => (
            C::E2021,
            format!("aggregate function `{name}` is not allowed here"),
        ),
        HirErrorKind::NestedAggregate(name) => (
            C::E2022,
            format!("aggregate function `{name}` cannot be used inside another aggregate"),
        ),
        HirErrorKind::NotGrouped => (
            C::E2023,
            "this value is neither aggregated nor one of the grouping keys".to_owned(),
        ),
        HirErrorKind::NotCreatable(what) => (C::E2024, (*what).to_owned()),
        HirErrorKind::NotConstant(what) => (
            C::E2025,
            format!("{what} cannot depend on the values of a row"),
        ),
        HirErrorKind::Negative(what) => (C::E2026, format!("{what} cannot be negative")),
        HirErrorKind::Invalid(what) => (C::E2027, (*what).to_owned()),
        other => (C::E2027, format!("{other:?}")),
    };
    Some(Diagnostic::error(code, error.span, message))
}
