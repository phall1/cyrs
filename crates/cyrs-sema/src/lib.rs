//! Semantic analysis for Cypher and GQL (spec 0001 §7).
//!
//! [`analyse`] reports everything that is wrong with a query: syntax, names,
//! types, grouping, dialect and, given a [`SchemaProvider`], labels,
//! properties, functions and procedures.
//! [`run_lints`] adds opt-in hints about valid queries.
//!
//! ```
//! let parse = cyrs_syntax::parse("MATCH (n:Person) RETURN n.age AND m");
//! let program = cyrs_hir::lower(&parse, Default::default());
//! let found = cyrs_sema::analyse(&parse, &program, None, &Default::default()).diagnostics;
//! assert_eq!(found.len(), 1);
//! assert_eq!(found[0].message, "unresolved variable `m`");
//! ```
//!
//! | Pass | Codes |
//! | ---- | ----- |
//! | parser, reported here | `E0xxx` |
//! | lowering (`cyrs-hir`), reported here | `E1xxx`, `E2008`, `E2014`–`E2027` |
//! | types | `E2007`–`E2013`, `E2028`, `E5xxx` |
//! | schema | `E3xxx`, `E4023` |
//! | dialect | `E4010`–`E4024` |
//! | lints | `W6011`–`W6016` |

#![forbid(unsafe_code)]

mod check;
mod dialect;
mod lints;
mod names;
mod ty;

pub use cyrs_hir::DialectMode;
pub use dialect::check_dialect;
pub use lints::{LintOptions, run_lints};
pub use ty::Type;

use cyrs_diag::{DiagCode, Diagnostic, DiagnosticsSink, Severity};
use cyrs_hir::Program;
use cyrs_schema::SchemaProvider;
use cyrs_syntax::{Parse, TextRange};
use smol_str::SmolStr;

/// Settings of [`analyse`].
#[derive(Debug, Default, Clone)]
pub struct SemaOptions {
    /// Types of query parameters, by name without `$`.
    pub parameter_hints: Vec<(SmolStr, Type)>,
    /// Warn when a name hides an outer one (`E1002`).
    pub warn_shadowing: bool,
    /// The dialect to hold the query to.
    pub dialect: DialectMode,
}

/// What [`analyse`] found.
#[derive(Debug, Clone, Default)]
pub struct Analysis {
    /// Everything wrong with the query, in source order.
    pub diagnostics: Vec<Diagnostic>,
    /// Type of each variable, indexed by [`cyrs_hir::VarId`].
    pub types: Vec<Type>,
}

impl Analysis {
    /// Whether there are no errors; there may be warnings.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.diagnostics
            .iter()
            .all(|d| d.severity != Severity::Error)
    }

    /// Reports why a query has no plan, unless it has errors already.
    pub fn no_plan(&mut self, span: TextRange, message: &str) {
        if self.is_valid() {
            let error = Diagnostic::error(DiagCode::E2027, span, message);
            self.diagnostics.push(error);
        }
    }
}

/// Reports every error in `program`, which `parse` lowered to.
#[must_use]
pub fn analyse(
    parse: &Parse,
    program: &Program,
    schema: Option<&dyn SchemaProvider>,
    options: &SemaOptions,
) -> Analysis {
    let mut sink = DiagnosticsSink::new();
    sink.extend(parse.errors().iter().map(|error| {
        let at = TextRange::empty(error.offset);
        Diagnostic::error(error.into(), at, error.message.clone())
    }));
    let found = program.errors.iter();
    sink.extend(found.filter_map(|error| names::diagnostic(error, options)));
    check_dialect(&parse.syntax(), options.dialect, &mut sink);
    let types = check::Checker::new(program, schema, &options.parameter_hints, &mut sink).run();
    let mut diagnostics = sink.into_sorted();
    diagnostics.dedup();
    Analysis { diagnostics, types }
}
