//! Style and performance hints: valid queries that rarely mean what they say
//! (spec 0003 §6).

use std::collections::BTreeSet;

use cyrs_diag::{Applicability, DiagCode, Diagnostic, DiagnosticsSink, FixIt, TextEdit};
use cyrs_hir::visit::{Element, any_expr, for_each_child, for_each_clause_expr};
use cyrs_hir::{
    Clause, ClauseKind, Definition, Expr, ExprKind, GraphPattern, Initializer, LinearQuery,
    PathPattern, PathStep, Predicate, Program, Projection, ProjectionKind, Query, TextRange, VarId,
    VarKind,
};
use cyrs_schema::SchemaProvider;
use smol_str::SmolStr;

use crate::names::kind_name;

/// Thresholds of [`run_lints`].
#[derive(Debug, Clone)]
pub struct LintOptions {
    /// `RETURN *` with more variables than this is reported (`W6015`).
    pub return_star_max_bindings: usize,
}

impl Default for LintOptions {
    fn default() -> Self {
        Self {
            return_star_max_bindings: 5,
        }
    }
}

/// Runs every lint. `W6013` needs a schema.
pub fn run_lints(
    program: &Program,
    schema: Option<&dyn SchemaProvider>,
    options: &LintOptions,
    sink: &mut DiagnosticsSink,
) {
    let mut linear = Vec::new();
    for query in program.queries() {
        collect(query, &mut linear);
    }
    let mut lints = Lints { program, sink };
    lints.unused_variables(&linear);
    for clauses in linear {
        lints.redundant_match(clauses);
        lints.cartesian_product(clauses);
        lints.filtered_optional(clauses);
        lints.wide_star(clauses, options.return_star_max_bindings);
        if let Some(schema) = schema {
            lints.unrestricted_pattern(clauses, schema);
        }
    }
}

/// Every clause list in `query`, those of nested queries included.
fn collect<'a>(query: &'a Query, out: &mut Vec<&'a [Clause]>) {
    for Definition { value, .. } in &query.definitions {
        if let Initializer::Query(query) = value {
            collect(query, out);
        }
    }
    for part in &query.parts {
        let arms = part.rest.iter().map(|(_, arm)| arm);
        for LinearQuery { clauses, .. } in std::iter::once(&part.first).chain(arms) {
            collect_clauses(clauses, out);
        }
    }
}

fn collect_clauses<'a>(clauses: &'a [Clause], out: &mut Vec<&'a [Clause]>) {
    out.push(clauses);
    for clause in clauses {
        match &clause.kind {
            ClauseKind::Subquery { body, .. } => collect(body, out),
            ClauseKind::OptionalBlock(clauses) => collect_clauses(clauses, out),
            _ => {}
        }
    }
}

struct Lints<'a> {
    program: &'a Program,
    sink: &'a mut DiagnosticsSink,
}

fn vars_of(expr: &Expr, out: &mut BTreeSet<VarId>) {
    if let ExprKind::Var(var) = expr.kind {
        out.insert(var);
    }
    for_each_child(expr, &mut |child| vars_of(child, out));
}

fn paths(clause: &Clause) -> &[PathPattern] {
    match &clause.kind {
        ClauseKind::Match { pattern, .. } => &pattern.paths,
        _ => &[],
    }
}

fn required_match(clause: &Clause) -> Option<&GraphPattern> {
    match &clause.kind {
        ClauseKind::Match {
            optional: false,
            pattern,
        } => Some(pattern),
        _ => None,
    }
}

fn pattern_vars(pattern: &GraphPattern) -> BTreeSet<VarId> {
    let mut vars = BTreeSet::new();
    for path in &pattern.paths {
        vars.extend(path.var);
        vars.extend(path.term.elements().into_iter().map(Element::var));
    }
    vars
}

impl Lints<'_> {
    fn name(&self, var: VarId) -> &str {
        &self.program.var(var).name
    }

    /// `W6011`: a named pattern variable that nothing refers to.
    fn unused_variables(&mut self, queries: &[&[Clause]]) {
        let mut used: BTreeSet<VarId> = BTreeSet::new();
        let refs = self.program.refs.iter();
        used.extend(refs.filter(|r| !r.is_def).map(|r| r.var));
        let mut named = Vec::new();
        for clause in queries.iter().copied().flatten() {
            if let ClauseKind::Project(projection) = &clause.kind
                && projection.star.is_some()
            {
                for item in &projection.items {
                    vars_of(&item.expr, &mut used);
                }
            }
            for path in paths(clause) {
                named.extend(path.var);
                named.extend(path.term.elements().into_iter().map(Element::var));
            }
        }
        let mut seen = BTreeSet::new();
        for var in named {
            let info = self.program.var(var);
            let is_pattern = matches!(info.kind, VarKind::Node | VarKind::Edge | VarKind::Path);
            if !is_pattern || info.name.is_empty() || used.contains(&var) || !seen.insert(var) {
                continue;
            }
            let (kind, name) = (kind_name(info.kind), &info.name);
            let message = format!("{kind} variable `{name}` is bound but never used");
            let note = format!(
                "remove the unused binder — `{name}` is not referenced in any WHERE, RETURN, \
                 or other downstream clause"
            );
            self.sink
                .push(Diagnostic::warning(DiagCode::W6011, info.def, message).with_note(note));
        }
    }

    /// `W6012`: a `MATCH` that repeats an earlier one.
    fn redundant_match(&mut self, clauses: &[Clause]) {
        let mut seen: Vec<(&GraphPattern, TextRange)> = Vec::new();
        for clause in clauses {
            let Some(pattern) = required_match(clause) else {
                continue;
            };
            if let Some((_, first)) = seen.iter().find(|(earlier, _)| same(earlier, pattern)) {
                let message =
                    "redundant MATCH — this pattern is already matched by an earlier MATCH";
                let lint = Diagnostic::warning(DiagCode::W6012, clause.span, message)
                    .with_label(*first, "first matched here")
                    .with_note(
                        "delete this MATCH clause; it binds the same variables and adds no new \
                         constraint",
                    );
                self.sink.push(lint);
            } else {
                seen.push((pattern, clause.span));
            }
        }
    }

    /// `W6013`: a pattern element that matches every node or relationship.
    fn unrestricted_pattern(&mut self, clauses: &[Clause], schema: &dyn SchemaProvider) {
        let (labels, types) = (schema.labels(), schema.relationship_types());
        let elements = clauses
            .iter()
            .flat_map(paths)
            .flat_map(|path| path.term.elements());
        for element in elements {
            let info = self.program.var(element.var());
            let is_first_use = element.span().contains_range(info.def);
            let (declared, kind, missing, hint) = match element {
                Element::Node(_) => (
                    !labels.is_empty(),
                    "node",
                    "no label — the pattern will scan every node",
                    "add a label (e.g. `(n:Label)`) to restrict the match to the intended node \
                     kind",
                ),
                Element::Edge(_) => (
                    !types.is_empty(),
                    "relationship",
                    "no relationship type — the pattern will scan every relationship",
                    "add a relationship type (e.g. `-[r:TYPE]->`) to restrict the match to the \
                     intended relationship kind",
                ),
            };
            if element.labels().is_some() || !declared || !is_first_use {
                continue;
            }
            let who = match info.name.as_str() {
                "" => format!("anonymous {kind} pattern"),
                name => format!("{kind} pattern `{name}`"),
            };
            let message = format!("{who} has {missing}");
            let lint = Diagnostic::warning(DiagCode::W6013, element.span(), message);
            self.sink.push(lint.with_note(hint));
        }
    }

    /// `W6014`: two `MATCH` clauses that nothing relates.
    fn cartesian_product(&mut self, clauses: &[Clause]) {
        for stage in clauses.split(|c| matches!(c.kind, ClauseKind::Project(_))) {
            // Sets of variables that a pattern or a condition ties together.
            let mut related: Vec<BTreeSet<VarId>> = Vec::new();
            for clause in stage {
                if let Some(pattern) = required_match(clause) {
                    related.push(pattern_vars(pattern));
                }
                for_each_clause_expr(clause, &mut |e| {
                    let mut vars = BTreeSet::new();
                    vars_of(e, &mut vars);
                    related.push(vars);
                });
            }
            let mut matches = stage
                .iter()
                .filter_map(|c| Some((required_match(c)?, c.span)));
            let Some((first, first_span)) = matches.next() else {
                continue;
            };
            let mut reached = pattern_vars(first);
            for (pattern, span) in matches {
                while let Some(i) = related
                    .iter()
                    .position(|vars| !vars.is_disjoint(&reached) && !vars.is_subset(&reached))
                {
                    reached.extend(related.swap_remove(i));
                }
                if pattern_vars(pattern).is_disjoint(&reached) {
                    let message = "implicit cartesian product — this MATCH shares no variable or \
                                   join predicate with an earlier MATCH";
                    let lint = Diagnostic::warning(DiagCode::W6014, span, message)
                        .with_label(first_span, "disjoint from this MATCH")
                        .with_note(
                            "add a relationship pattern or a WHERE predicate relating the two \
                             MATCH clauses, or merge them into one pattern",
                        );
                    self.sink.push(lint);
                    return;
                }
            }
        }
    }

    /// `W6015`: `RETURN *` over many variables.
    fn wide_star(&mut self, clauses: &[Clause], most: usize) {
        for clause in clauses {
            let ClauseKind::Project(projection) = &clause.kind else {
                continue;
            };
            let (Some(star), ProjectionKind::Return) = (projection.star, projection.kind) else {
                continue;
            };
            let count = projection.items.len();
            if count <= most {
                continue;
            }
            let names: Vec<&str> = projection.items.iter().map(|i| i.name.as_str()).collect();
            let names = names.join(", ");
            let message =
                format!("`RETURN *` expands to {count} variables — prefer an explicit projection");
            let fix = FixIt {
                id: SmolStr::new("cy-fix.expand-return-star"),
                title: SmolStr::new("expand `*` to the bound variables"),
                applicability: Applicability::MaybeIncorrect,
                edits: vec![TextEdit {
                    range: star,
                    replacement: SmolStr::new(&names),
                }],
            };
            let lint = Diagnostic::warning(DiagCode::W6015, star, message)
                .with_note(format!(
                    "replace `*` with the columns you need, e.g. `RETURN {names}`"
                ))
                .with_fix(fix);
            self.sink.push(lint);
        }
    }

    /// `W6016`: a filter that drops the rows an `OPTIONAL MATCH` kept.
    ///
    /// The `WHERE` of the `OPTIONAL MATCH` itself is part of the pattern and
    /// does not do that; a later `FILTER` or `WITH … WHERE` does.
    fn filtered_optional(&mut self, clauses: &[Clause]) {
        let mut optional: Vec<(BTreeSet<VarId>, TextRange)> = Vec::new();
        for clause in clauses {
            let filter = match &clause.kind {
                ClauseKind::Match {
                    optional: true,
                    pattern,
                } => {
                    let is_new =
                        |var: &VarId| clause.span.contains_range(self.program.var(*var).def);
                    let vars = pattern_vars(pattern).into_iter().filter(is_new).collect();
                    optional.push((vars, clause.span));
                    continue;
                }
                ClauseKind::Filter(filter) => filter,
                ClauseKind::Project(projection) => {
                    follow_projection(projection, &mut optional);
                    match &projection.filter {
                        Some(filter) if !projection.aggregates => filter,
                        _ => continue,
                    }
                }
                _ => continue,
            };
            self.constrained_optional(filter, &optional);
        }
    }

    fn constrained_optional(&mut self, filter: &Expr, optional: &[(BTreeSet<VarId>, TextRange)]) {
        if any_expr(filter, &mut handles_null) {
            return;
        }
        let mut read = BTreeSet::new();
        vars_of(filter, &mut read);
        for (vars, span) in optional {
            let names: Vec<String> = vars
                .intersection(&read)
                .map(|var| format!("`{}`", self.name(*var)))
                .collect();
            if names.is_empty() {
                continue;
            }
            let message = format!(
                "this condition constrains the OPTIONAL MATCH binding {} — it discards unmatched \
                 rows, defeating OPTIONAL",
                names.join(", ")
            );
            let lint = Diagnostic::warning(DiagCode::W6016, filter.span, message)
                .with_label(*span, "OPTIONAL MATCH here")
                .with_note(
                    "move the predicate into the OPTIONAL MATCH (`OPTIONAL MATCH (...) WHERE \
                     ...`) to keep unmatched rows, or drop OPTIONAL if a strict MATCH was \
                     intended",
                );
            self.sink.push(lint);
        }
    }
}

/// `WITH b AS c`: `c` is as optional as `b`.
fn follow_projection(projection: &Projection, optional: &mut [(BTreeSet<VarId>, TextRange)]) {
    for (vars, _) in optional {
        for item in &projection.items {
            if matches!(item.expr.kind, ExprKind::Var(var) if vars.contains(&var)) {
                vars.insert(item.var);
            }
        }
    }
}

/// Whether an expression can be true for a missing value.
fn handles_null(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Is { test, .. } => matches!(test, Predicate::Null | Predicate::Truth(_)),
        ExprKind::Call { name, .. } => name.eq_ignore_ascii_case("coalesce"),
        ExprKind::Case { .. } | ExprKind::Exists(_) | ExprKind::ExistsQuery(_) => true,
        _ => false,
    }
}

/// Whether two patterns match the same rows over the same variables.
fn same(a: &GraphPattern, b: &GraphPattern) -> bool {
    let same_path = |(a, b): (&PathPattern, &PathPattern)| {
        let (left, right) = (a.term.elements(), b.term.elements());
        a.prefix == b.prefix
            && is_flat(a)
            && is_flat(b)
            && left.len() == right.len()
            && left.iter().zip(&right).all(|(a, b)| same_element(*a, *b))
    };
    a.paths.len() == b.paths.len()
        && a.filter == b.filter
        && a.paths.iter().zip(&b.paths).all(same_path)
}

fn is_flat(path: &PathPattern) -> bool {
    let mut steps = path.term.steps.iter();
    steps.all(|(step, _)| matches!(step, PathStep::Edge(_)))
}

fn same_element(a: Element<'_>, b: Element<'_>) -> bool {
    let same_direction = match (a, b) {
        (Element::Edge(a), Element::Edge(b)) => a.direction == b.direction,
        (Element::Node(_), Element::Node(_)) => true,
        _ => false,
    };
    same_direction
        && a.var() == b.var()
        && a.labels() == b.labels()
        && a.props() == b.props()
        && a.filter() == b.filter()
}
