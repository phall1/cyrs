//! One query, from text to plan.

use std::fmt;

use cyrs_diag::Diagnostic;
use cyrs_hir::Program;
use cyrs_plan::Plan;
use cyrs_schema::SchemaProvider;
use cyrs_sema::{DialectMode, SemaOptions, Type};

/// Settings of [`analyze`].
#[derive(Clone, Copy, Default)]
pub struct AnalyzeOptions<'a> {
    /// The dialect to hold the query to.
    pub dialect: DialectMode,
    /// What the graph contains, to check names and types against.
    pub schema: Option<&'a dyn SchemaProvider>,
}

impl fmt::Debug for AnalyzeOptions<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnalyzeOptions")
            .field("dialect", &self.dialect)
            .field("has_schema", &self.schema.is_some())
            .finish()
    }
}

/// What [`analyze`] found.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Analysis {
    /// Everything wrong with the query, in source order.
    pub diagnostics: Vec<Diagnostic>,
    /// The query with its names resolved.
    pub program: Program,
    /// Type of each variable of `program`.
    pub types: Vec<Type>,
    /// How to run it, unless it is too broken to say. Do not run the plan of
    /// a query with errors.
    pub plan: Option<Plan>,
}

/// Checks and plans a query.
///
/// To do so again after every edit, use a [`Database`](crate::Database).
#[must_use]
pub fn analyze(source: &str, options: &AnalyzeOptions<'_>) -> Analysis {
    let parse = cyrs_syntax::parse(source);
    let program = cyrs_hir::lower(&parse, options.dialect);
    let sema = SemaOptions {
        dialect: options.dialect,
        ..SemaOptions::default()
    };
    let mut found = cyrs_sema::analyse(&parse, &program, options.schema, &sema);
    let plan = cyrs_plan::plan(&program);
    if let Err(error) = &plan {
        found.no_plan(error.span, error.message);
    }
    Analysis {
        diagnostics: found.diagnostics,
        types: found.types,
        plan: plan.ok(),
        program,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(source: &str) -> Plan {
        let found = analyze(source, &AnalyzeOptions::default());
        assert_eq!(found.diagnostics, [], "{source}");
        found.plan.expect("a plan")
    }

    #[test]
    fn errors_mean_no_plan() {
        for source in ["MATCH (n", "RETURN n", "MATCH (n) CREATE (n)"] {
            let found = analyze(source, &AnalyzeOptions::default());
            assert!(found.plan.is_none(), "{source}");
            assert!(!found.diagnostics.is_empty(), "{source}");
        }
    }

    #[test]
    fn plans_say_what_they_do() {
        let statement = |source| plan(source).statements.remove(0);
        assert!(!statement("MATCH (n) RETURN n").writes());
        let write = statement("MATCH (n) CALL (n) { INSERT (n)-[:R]->() }");
        assert!(write.writes());
        let bodies = write.ops.iter().map(|op| op.bodies().len());
        assert_eq!(bodies.sum::<usize>(), 1);
    }
}
