//! HIR to plan.

use std::collections::BTreeSet;

use cyrs_hir::visit::for_each_child;
use cyrs_hir::{
    self as hir, Clause, ClauseKind, Degree, EdgePattern, ExprKind, GraphPattern, Initializer,
    ItemKind, LinearQuery, NodePattern, PathGroup, PathPattern, PathPrefix, PathStep, PathTerm,
    Program, Projection, ProjectionKind, Query, QueryPart, Session, TextRange,
};
use smol_str::SmolStr;

use crate::{
    Action, Aggregate, ApplyMode, BinaryOp, Column, Direction, Expr, FORMAT_VERSION, Field,
    LabelExpr, Literal, NewElement, ObjectRef, Op, OpId, PathMode, PathSearch, Plan, PlanError,
    Predicate, SetItem, SortKey, Statement, TypeRef, Var, VarId, VarKind,
};

/// Plan a program.
///
/// # Errors
/// If the program has syntax or name errors, or needs something no operator
/// expresses.
pub fn plan(program: &Program) -> Result<Plan, PlanError> {
    let broken = program.errors.iter().find(|e| e.kind.is_error());
    if let Some(error) = broken {
        return Err(PlanError {
            span: error.span,
            message: "the query has errors",
        });
    }
    if program.incomplete {
        return Err(PlanError {
            span: TextRange::default(),
            message: "the query has syntax errors",
        });
    }
    let mut planner = Planner {
        program,
        vars: program
            .vars
            .iter()
            .map(|v| Var {
                name: v.name.clone(),
                kind: v.kind,
                degree: v.degree,
            })
            .collect(),
        ops: Vec::new(),
        bound: BTreeSet::new(),
        params: BTreeSet::new(),
        error: None,
    };
    let mut statements = Vec::new();
    for item in &program.items {
        let action = planner.item(&item.kind);
        statements.push(Statement {
            ops: std::mem::take(&mut planner.ops),
            action,
            params: std::mem::take(&mut planner.params).into_iter().collect(),
        });
        planner.bound.clear();
    }
    match planner.error {
        Some(error) => Err(error),
        None => Ok(Plan {
            version: FORMAT_VERSION,
            statements,
            vars: planner.vars,
        }),
    }
}

struct Planner<'a> {
    program: &'a Program,
    vars: Vec<Var>,
    ops: Vec<Op>,
    /// Variables of the current row, outer ones included.
    bound: BTreeSet<VarId>,
    params: BTreeSet<SmolStr>,
    error: Option<PlanError>,
}

/// Matches of a graph pattern as they are assembled.
struct Match {
    op: OpId,
    /// Conditions waiting for variables.
    pending: Vec<hir::Expr>,
}

impl Planner<'_> {
    fn push(&mut self, op: Op) -> OpId {
        let id = OpId(u32::try_from(self.ops.len()).expect("fewer operators than bytes"));
        self.ops.push(op);
        id
    }

    fn fail(&mut self, span: TextRange, message: &'static str) {
        self.error.get_or_insert(PlanError { span, message });
    }

    fn new_var(&mut self, kind: VarKind) -> VarId {
        let id = VarId(u32::try_from(self.vars.len()).expect("fewer variables than bytes"));
        self.vars.push(Var {
            name: SmolStr::default(),
            kind,
            degree: Degree::One,
        });
        id
    }

    /// Plan something that runs once per outer row, and return the variables
    /// it binds.
    fn nested<T>(&mut self, f: impl FnOnce(&mut Self, OpId) -> T) -> (T, Vec<VarId>) {
        let outer = self.bound.clone();
        let start = self.push(Op::Argument);
        let out = f(self, start);
        let inner = std::mem::replace(&mut self.bound, outer);
        let binds = inner.difference(&self.bound).copied().collect();
        (out, binds)
    }

    /// Lowers what sees variables that only an expression defines.
    fn within<T>(
        &mut self,
        vars: impl IntoIterator<Item = VarId>,
        f: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let outer = self.bound.clone();
        self.bound.extend(vars);
        let out = f(self);
        self.bound = outer;
        out
    }

    // --- Statements ----------------------------------------------------------

    fn item(&mut self, item: &ItemKind) -> Action {
        match item {
            ItemKind::Query(query) => {
                let start = self.push(Op::Argument);
                let root = self.query(query, start);
                Action::Query {
                    root,
                    columns: columns(query),
                }
            }
            ItemKind::Session(session) => self.session(session),
            ItemKind::StartTransaction { write } => Action::StartTransaction { write: *write },
            ItemKind::Commit => Action::Commit,
            ItemKind::Rollback => Action::Rollback,
        }
    }

    fn session(&mut self, session: &Session) -> Action {
        match session {
            Session::SetSchema(schema) => Action::SetSchema(self.object(schema)),
            Session::SetGraph(graph) => Action::SetGraph(self.object(graph)),
            Session::SetTimeZone(zone) => Action::SetTimeZone(zone.clone()),
            Session::SetParameter {
                name,
                if_not_exists,
                ty,
                value,
                kind,
            } => Action::SetParameter {
                name: name.clone(),
                if_not_exists: *if_not_exists,
                value: self.initializer(value, ty.as_ref(), *kind),
            },
            Session::Reset(target) => Action::Reset(target.clone()),
            Session::Close => Action::Close,
        }
    }

    fn object(&mut self, object: &ObjectRef) -> ObjectRef<Expr> {
        object.map(&mut |e| self.expr(e))
    }

    fn initializer(&mut self, value: &Initializer, ty: Option<&TypeRef>, kind: VarKind) -> Expr {
        let value = match value {
            Initializer::Value(e) => self.expr(e),
            Initializer::Object(object) if kind == VarKind::Graph => {
                Expr::Graph(Box::new(self.object(object)))
            }
            Initializer::Object(object) => Expr::Table(Box::new(self.object(object))),
            Initializer::Query(query) => {
                let (body, _) = self.nested(|cx, start| cx.query(query, start));
                Expr::TableQuery(body, columns(query))
            }
        };
        typed(value, ty)
    }

    // --- Queries ----------------------------------------------------------------

    fn query(&mut self, query: &Query, mut op: OpId) -> OpId {
        if let Some(schema) = &query.at_schema {
            let schema = self.object(schema);
            op = self.push(Op::UseSchema { input: op, schema });
        }
        for definition in &query.definitions {
            let kind = self.vars[definition.var.0 as usize].kind;
            let value = self.initializer(&definition.value, definition.ty.as_ref(), kind);
            op = self.extend(op, vec![(definition.var, value)]);
        }
        let mut previous: &[hir::Column] = &[];
        for part in &query.parts {
            op = self.query_part(part, previous, op);
            previous = &part.columns;
        }
        op
    }

    fn query_part(&mut self, part: &QueryPart, previous: &[hir::Column], mut op: OpId) -> OpId {
        let renamed: Vec<_> = part
            .yields
            .iter()
            .flatten()
            .enumerate()
            .filter_map(|(i, item)| {
                let source = hir::column_named(previous, &item.name, i)?;
                (source.var != item.var).then_some((item.var, Expr::Var(source.var)))
            })
            .collect();
        if !renamed.is_empty() {
            op = self.extend(op, renamed);
        }
        let start = self.bound.clone();
        let mut left = self.linear_query(&part.first, op);
        let pick = |columns: &[hir::Column]| -> Vec<VarId> {
            let names = part.columns.iter().enumerate();
            let found = names.filter_map(|(i, c)| hir::column_named(columns, &c.name, i));
            found.map(|c| c.var).collect()
        };
        let mut left_vars = pick(&part.first.columns);
        for (i, (kind, query)) in part.rest.iter().enumerate() {
            self.bound.clone_from(&start);
            let right = self.linear_query(query, op);
            let right_vars = pick(&query.columns);
            // Only the last operator produces the columns of the result.
            let last = i + 1 == part.rest.len();
            let mut outputs = Vec::new();
            for column in &part.columns {
                outputs.push(if last {
                    column.var
                } else {
                    self.new_var(self.vars[column.var.0 as usize].kind)
                });
            }
            let inputs = left_vars.into_iter().zip(right_vars);
            left = self.push(Op::SetOp {
                input: op,
                left,
                right,
                kind: *kind,
                columns: outputs
                    .iter()
                    .zip(inputs)
                    .map(|(out, (left, right))| (*out, left, right))
                    .collect(),
            });
            left_vars = outputs;
        }
        self.bound = start;
        self.bound.extend(part.columns.iter().map(|c| c.var));
        left
    }

    fn linear_query(&mut self, query: &LinearQuery, op: OpId) -> OpId {
        self.clauses(&query.clauses, op)
    }

    fn clauses(&mut self, clauses: &[Clause], op: OpId) -> OpId {
        clauses
            .iter()
            .fold(op, |op, clause| self.clause(clause, op))
    }

    fn clause(&mut self, clause: &Clause, input: OpId) -> OpId {
        match &clause.kind {
            ClauseKind::Match {
                optional: false,
                pattern,
            } => self.graph_pattern(pattern, input),
            ClauseKind::Match {
                optional: true,
                pattern,
            } => {
                let (body, binds) = self.nested(|cx, start| cx.graph_pattern(pattern, start));
                self.apply(input, body, ApplyMode::Optional, binds)
            }
            ClauseKind::OptionalBlock(clauses) => {
                let (body, binds) = self.nested(|cx, start| cx.clauses(clauses, start));
                self.apply(input, body, ApplyMode::Optional, binds)
            }
            ClauseKind::Subquery { optional, body, .. } => {
                let (nested, _) = self.nested(|cx, start| cx.query(body, start));
                let columns = body.columns().iter().map(|c| c.var);
                // A column that is an outer variable is already there.
                let binds: Vec<_> = columns.filter(|v| !self.bound.contains(v)).collect();
                let mode = match (*optional, body.columns().is_empty()) {
                    (_, true) => ApplyMode::Unit,
                    (true, _) => ApplyMode::Optional,
                    (false, _) => ApplyMode::Inner,
                };
                self.apply(input, nested, mode, binds)
            }
            ClauseKind::Filter(condition) => self.filter(input, condition),
            ClauseKind::Let(items) => {
                let items = self.let_items(items);
                self.extend(input, items)
            }
            ClauseKind::For { var, list, index } => {
                let list = self.expr(list);
                self.bound.insert(*var);
                self.bound.extend(index.map(|(_, var)| var));
                self.push(Op::Unnest {
                    input,
                    list,
                    var: *var,
                    index: *index,
                })
            }
            ClauseKind::Project(projection) => self.projection(projection, input),
            ClauseKind::Page(page) => self.page(page, input),
            ClauseKind::Call(call) => {
                let args = call.args.as_ref().map(|args| self.exprs(args));
                let yields = call.yields.as_ref().map(|items| {
                    let items = items.iter().map(|item| (item.name.clone(), item.var));
                    items.collect::<Vec<_>>()
                });
                self.bound
                    .extend(yields.iter().flatten().map(|(_, var)| *var));
                self.push(Op::Call {
                    input,
                    procedure: call.name.clone(),
                    args,
                    yields,
                    optional: call.optional,
                })
            }
            ClauseKind::Use(graph) => {
                let graph = self.object(graph);
                self.push(Op::UseGraph { input, graph })
            }
            ClauseKind::Create(paths) => paths.iter().fold(input, |op, path| {
                let elements = self.new_elements(path);
                let op = self.push(Op::Create {
                    input: op,
                    elements,
                });
                self.bind_path(path, op)
            }),
            ClauseKind::Merge {
                pattern,
                on_create,
                on_match,
            } => self.merge(pattern, on_create, on_match, input),
            ClauseKind::Set(items) => {
                let items = self.set_items(items);
                self.push(Op::Set { input, items })
            }
            ClauseKind::Remove(items) => {
                let items = items.iter().map(|i| i.map(&mut |e| self.expr(e)));
                let items = items.collect();
                self.push(Op::Remove { input, items })
            }
            ClauseKind::Delete { detach, targets } => {
                let targets = self.exprs(targets);
                self.push(Op::Delete {
                    input,
                    targets,
                    detach: *detach,
                })
            }
            ClauseKind::Finish => self.push(Op::Finish { input }),
            ClauseKind::Catalog(command) => {
                let command = command.map(&mut |e| self.expr(e));
                self.push(Op::Catalog { input, command })
            }
        }
    }

    fn apply(&mut self, input: OpId, body: OpId, mode: ApplyMode, binds: Vec<VarId>) -> OpId {
        self.bound.extend(binds.iter().copied());
        self.push(Op::Apply {
            input,
            body,
            mode,
            binds,
        })
    }

    fn extend(&mut self, input: OpId, items: Vec<(VarId, Expr)>) -> OpId {
        if items.is_empty() {
            return input;
        }
        self.bound.extend(items.iter().map(|(var, _)| *var));
        self.push(Op::Extend { input, items })
    }

    fn filter(&mut self, input: OpId, condition: &hir::Expr) -> OpId {
        let predicate = self.expr(condition);
        self.push(Op::Filter { input, predicate })
    }

    fn let_items(&mut self, items: &[hir::LetItem]) -> Vec<(VarId, Expr)> {
        let items = items.iter().map(|item| {
            let value = self.expr(&item.value);
            (item.var, typed(value, item.ty.as_ref()))
        });
        items.collect()
    }

    fn set_items(&mut self, items: &[SetItem]) -> Vec<SetItem<Expr>> {
        let items = items.iter().map(|item| item.map(&mut |e| self.expr(e)));
        items.collect()
    }

    // --- Projection -------------------------------------------------------------

    fn projection(&mut self, projection: &Projection, input: OpId) -> OpId {
        let mut items: Vec<(VarId, Expr)> = Vec::new();
        for item in &projection.items {
            items.push((item.var, self.expr(&item.expr)));
        }
        let mut filter = projection.filter.as_ref().map(|e| self.expr(e));
        let mut page = self.page_exprs(&projection.page);
        let mut op = input;
        if projection.aggregates {
            let keys = if let Some(keys) = &projection.group_by {
                self.exprs(keys)
            } else {
                let grouped = projection.items.iter().zip(&items);
                grouped
                    .filter(|(item, _)| !aggregates_rows(&item.expr))
                    .map(|(_, (_, value))| value.clone())
                    .collect()
            };
            let trailing = filter.iter_mut().chain(page.exprs_mut());
            op = self.aggregate(keys, &mut items, trailing, op);
        }
        if projection.kind != ProjectionKind::With
            && let Some(predicate) = filter.take()
        {
            // HAVING can name output columns.
            op = self.compute(&items, op);
            op = self.push(Op::Filter {
                input: op,
                predicate,
            });
            for (var, value) in &mut items {
                *value = Expr::Var(*var);
            }
        }
        let outputs: BTreeSet<VarId> = items.iter().map(|(var, _)| *var).collect();
        let mut used = BTreeSet::new();
        for expr in filter.iter().chain(page.exprs()) {
            variables(expr, &mut used);
        }
        let hidden = used.iter().any(|v| !outputs.contains(v));
        let narrow = |items: &[(VarId, Expr)]| {
            let same = items.iter().map(|(var, _)| (*var, Expr::Var(*var)));
            same.collect::<Vec<_>>()
        };
        let mut last = None;
        if projection.distinct || !hidden {
            op = self.push(Op::Project { input: op, items });
            if projection.distinct {
                op = self.push(Op::Distinct { input: op });
            }
        } else {
            // Sorting needs variables that the result does not have.
            op = self.compute(&items, op);
            last = Some(narrow(&items));
        }
        op = self.push_page(page, op);
        if let Some(predicate) = filter {
            op = self.push(Op::Filter {
                input: op,
                predicate,
            });
        }
        if let Some(items) = last {
            op = self.push(Op::Project { input: op, items });
        }
        self.bound.extend(outputs);
        op
    }

    /// Add output columns that are not there yet, keeping the input.
    fn compute(&mut self, items: &[(VarId, Expr)], op: OpId) -> OpId {
        let new = items
            .iter()
            .filter(|(var, value)| *value != Expr::Var(*var));
        let new: Vec<_> = new.cloned().collect();
        self.extend(op, new)
    }

    /// Group by `keys`. Rewrites the other expressions to use the results.
    fn aggregate<'e>(
        &mut self,
        keys: Vec<Expr>,
        items: &mut [(VarId, Expr)],
        trailing: impl Iterator<Item = &'e mut Expr>,
        input: OpId,
    ) -> OpId {
        let mut named: Vec<(VarId, Expr)> = Vec::new();
        for key in keys {
            if named.iter().any(|(_, known)| *known == key) {
                continue;
            }
            let var = match &key {
                Expr::Var(var) => *var,
                _ => self.new_var(VarKind::Value),
            };
            named.push((var, key));
        }
        let mut aggregates = Vec::new();
        for (_, value) in items.iter_mut() {
            self.replace_grouped(value, &named, &mut aggregates);
        }
        for value in trailing {
            self.replace_grouped(value, &named, &mut aggregates);
        }
        self.push(Op::Aggregate {
            input,
            keys: named,
            aggregates,
        })
    }

    fn replace_grouped(
        &mut self,
        expr: &mut Expr,
        keys: &[(VarId, Expr)],
        aggregates: &mut Vec<(VarId, Aggregate)>,
    ) {
        if let Some((var, _)) = keys.iter().find(|(_, key)| key == expr) {
            *expr = Expr::Var(*var);
            return;
        }
        if let Expr::Aggregate(aggregate) = expr
            && !self.within_row(aggregate)
        {
            let known = aggregates.iter().find(|(_, known)| *known == **aggregate);
            let var = if let Some((var, _)) = known {
                *var
            } else {
                let var = self.new_var(VarKind::Value);
                aggregates.push((var, (**aggregate).clone()));
                var
            };
            *expr = Expr::Var(var);
            return;
        }
        expr.for_each_child_mut(&mut |child| self.replace_grouped(child, keys, aggregates));
    }

    fn within_row(&self, aggregate: &Aggregate) -> bool {
        let mut used = BTreeSet::new();
        for arg in &aggregate.args {
            variables(arg, &mut used);
        }
        used.iter()
            .any(|v| self.vars[v.0 as usize].degree == Degree::Group)
    }

    fn page_exprs(&mut self, page: &hir::Page) -> PagePlan {
        PagePlan {
            keys: page
                .order_by
                .iter()
                .map(|key| SortKey {
                    expr: self.expr(&key.expr),
                    descending: key.descending,
                    nulls_first: key.nulls_first.unwrap_or(key.descending),
                })
                .collect(),
            offset: page.offset.as_ref().map(|e| self.expr(e)),
            limit: page.limit.as_ref().map(|e| self.expr(e)),
        }
    }

    fn page(&mut self, page: &hir::Page, input: OpId) -> OpId {
        let page = self.page_exprs(page);
        self.push_page(page, input)
    }

    fn push_page(&mut self, page: PagePlan, mut op: OpId) -> OpId {
        if !page.keys.is_empty() {
            op = self.push(Op::Sort {
                input: op,
                keys: page.keys,
            });
        }
        if let Some(count) = page.offset {
            op = self.push(Op::Skip { input: op, count });
        }
        if let Some(count) = page.limit {
            op = self.push(Op::Limit { input: op, count });
        }
        op
    }

    // --- Matching ------------------------------------------------------------------

    fn graph_pattern(&mut self, pattern: &GraphPattern, input: OpId) -> OpId {
        let mut state = Match {
            op: input,
            pending: Vec::new(),
        };
        let prefix = |path: &PathPattern| match (&path.prefix, &pattern.keep) {
            (own, Some(keep)) if *own == PathPrefix::default() => keep.clone(),
            (own, _) => own.clone(),
        };
        // Conditions in a selective path run before its paths are chosen, so
        // whatever they refer to comes first.
        let (selective, plain): (Vec<_>, Vec<_>) = pattern
            .paths
            .iter()
            .map(|path| (path, prefix(path)))
            .partition(|(_, prefix)| *prefix != PathPrefix::default());
        let distinct = pattern.mode != Some(hir::MatchMode::RepeatableElements);
        let mut edges = Vec::new();
        for (path, prefix) in plain.into_iter().chain(selective) {
            self.path_pattern(path, &prefix, distinct, &mut state, &mut edges);
        }
        self.finish_match(&mut state);
        if distinct {
            self.distinct_edges(&mut state, edges);
        }
        match &pattern.filter {
            Some(filter) => self.filter(state.op, filter),
            None => state.op,
        }
    }

    fn path_pattern(
        &mut self,
        path: &PathPattern,
        prefix: &PathPrefix,
        distinct: bool,
        state: &mut Match,
        edges: &mut Vec<Edges>,
    ) {
        if *prefix == PathPrefix::default() {
            let elements = self.term(&path.term, Start::Free, state, edges);
            if let Some(var) = path.var {
                state.op = self.extend(state.op, vec![(var, Expr::Path(elements))]);
            }
            return;
        }
        let var = path.var.unwrap_or_else(|| self.new_var(VarKind::Path));
        let mut own = Vec::new();
        let (body, binds) = self.nested(|cx, start| {
            let mut state = Match {
                op: start,
                pending: Vec::new(),
            };
            let elements = cx.term(&path.term, Start::Free, &mut state, &mut own);
            cx.finish_match(&mut state);
            if distinct {
                cx.distinct_edges(&mut state, own);
            }
            cx.extend(state.op, vec![(var, Expr::Path(elements))])
        });
        self.bound.extend(binds);
        edges.push(Edges::many(var));
        state.op = self.push(Op::SelectPaths {
            input: state.op,
            body,
            path: var,
            search: prefix.search.clone(),
            mode: prefix.mode.unwrap_or(PathMode::Walk),
        });
        self.flush(state);
    }

    fn distinct_edges(&mut self, state: &mut Match, edges: Vec<Edges>) {
        let several = edges.len() > 1 || edges.iter().any(|e| e.many);
        if several {
            state.op = self.push(Op::DistinctEdges {
                input: state.op,
                edges: edges.into_iter().map(|e| e.var).collect(),
            });
        }
    }

    /// Apply the conditions whose variables are all there.
    fn flush(&mut self, state: &mut Match) {
        let pending = std::mem::take(&mut state.pending);
        for condition in pending {
            if self.missing(&condition).is_none() {
                state.op = self.filter(state.op, &condition);
            } else {
                state.pending.push(condition);
            }
        }
    }

    fn finish_match(&mut self, state: &mut Match) {
        self.flush(state);
        if let Some(condition) = state.pending.first() {
            let span = self.missing(condition).unwrap_or(condition.span);
            self.fail(
                span,
                "a condition inside this path cannot use a variable that the pattern binds \
                 after it; move the condition to the WHERE of the MATCH",
            );
        }
    }

    /// Where a condition uses a variable that is not bound yet.
    fn missing(&self, condition: &hir::Expr) -> Option<TextRange> {
        fn walk(cx: &Planner<'_>, root: TextRange, e: &hir::Expr) -> Option<TextRange> {
            if let ExprKind::Var(var) = e.kind {
                // Variables of comprehensions are defined within.
                let local = root.contains_range(cx.program.var(var).def);
                return (!local && !cx.bound.contains(&var)).then_some(e.span);
            }
            let mut found = None;
            for_each_child(e, &mut |child| {
                found = found.or_else(|| walk(cx, root, child));
            });
            found
        }
        walk(self, condition.span, condition)
    }

    /// Match a path. Returns its elements.
    fn term(
        &mut self,
        term: &PathTerm,
        start: Start,
        state: &mut Match,
        edges: &mut Vec<Edges>,
    ) -> Vec<Expr> {
        self.node(&term.start, start, state);
        let mut from = term.start.var;
        let mut elements = vec![Expr::Var(from)];
        for (step, end) in &term.steps {
            match step {
                PathStep::Edge(edge) => {
                    self.expand(from, edge, end, state);
                    edges.push(Edges::one(edge.var));
                    elements.push(Expr::Var(edge.var));
                }
                PathStep::Same => self.node(end, Start::Is(from), state),
                PathStep::Group(group) => {
                    let path = self.group(from, group, end, state, edges);
                    elements.push(Expr::Var(path));
                }
                PathStep::Union { multiset, terms } => {
                    let path = self.branches(from, terms, !multiset, end, state);
                    edges.push(Edges::many(path));
                    elements.push(Expr::Var(path));
                }
            }
            from = end.var;
            elements.push(Expr::Var(from));
        }
        elements
    }

    /// Match a node on its own, or one that is known to be another variable.
    fn node(&mut self, node: &NodePattern, start: Start, state: &mut Match) {
        let is_bound = self.bound.contains(&node.var);
        let mut labels = node.labels.clone();
        match start {
            Start::Is(same) if same == node.var => {}
            Start::Is(same) if is_bound => {
                let predicate = equal(Expr::Var(node.var), Expr::Var(same));
                state.op = self.push(Op::Filter {
                    input: state.op,
                    predicate,
                });
            }
            Start::Is(same) => {
                state.op = self.extend(state.op, vec![(node.var, Expr::Var(same))]);
            }
            Start::Free if !is_bound => {
                self.bound.insert(node.var);
                state.op = self.push(Op::NodeScan {
                    input: state.op,
                    var: node.var,
                    labels: labels.take(),
                });
            }
            Start::Free => {}
        }
        self.conditions(node.var, labels, &node.props, node.filter.as_ref(), state);
    }

    /// Inline labels, properties and `WHERE` of a bound element.
    fn conditions(
        &mut self,
        var: VarId,
        labels: Option<LabelExpr>,
        props: &[(SmolStr, hir::Expr)],
        filter: Option<&hir::Expr>,
        state: &mut Match,
    ) {
        if let Some(labels) = labels {
            let predicate = Expr::Is {
                operand: Box::new(Expr::Var(var)),
                test: Box::new(Predicate::Labeled(labels)),
                negated: false,
            };
            state.op = self.push(Op::Filter {
                input: state.op,
                predicate,
            });
        }
        for (key, value) in props {
            let property = hir::Expr {
                kind: ExprKind::Prop(
                    Box::new(hir::Expr {
                        kind: ExprKind::Var(var),
                        span: value.span,
                    }),
                    key.clone(),
                ),
                span: value.span,
            };
            state.pending.push(hir::Expr {
                span: value.span,
                kind: ExprKind::Binary(BinaryOp::Eq, Box::new(property), Box::new(value.clone())),
            });
        }
        state.pending.extend(filter.cloned());
        self.flush(state);
    }

    fn expand(&mut self, from: VarId, edge: &EdgePattern, end: &NodePattern, state: &mut Match) {
        let into = !self.bound.insert(end.var);
        // `MATCH ()-[r]-() MATCH ()-[r]-()`: match, then compare.
        let known = !self.bound.insert(edge.var);
        let var = if known {
            self.new_var(VarKind::Edge)
        } else {
            edge.var
        };
        state.op = self.push(Op::Expand {
            input: state.op,
            from,
            edge: var,
            to: end.var,
            into,
            direction: edge.direction,
            labels: edge.labels.clone(),
            to_labels: end.labels.clone(),
        });
        if known {
            state.op = self.push(Op::Filter {
                input: state.op,
                predicate: equal(Expr::Var(var), Expr::Var(edge.var)),
            });
        }
        self.conditions(edge.var, None, &edge.props, edge.filter.as_ref(), state);
        self.conditions(end.var, None, &end.props, end.filter.as_ref(), state);
    }

    /// A parenthesised path. Returns a variable for the whole of it.
    fn group(
        &mut self,
        from: VarId,
        group: &PathGroup,
        end: &NodePattern,
        state: &mut Match,
        edges: &mut Vec<Edges>,
    ) -> VarId {
        if let Some(mode) = group.mode {
            return self.restricted_group(from, group, mode, end, state, edges);
        }
        let Some(quantifier) = group.quantifier else {
            let elements = self.term(&group.term, Start::Is(from), state, edges);
            let last = last_node(&group.term);
            self.node(end, Start::Is(last), state);
            let var = group.var.unwrap_or_else(|| self.new_var(VarKind::Path));
            state.op = self.extend(state.op, vec![(var, Expr::Path(elements))]);
            state.pending.extend(group.filter.clone());
            self.flush(state);
            return var;
        };
        let start = group.term.start.var;
        let mut inner = Vec::new();
        let (body, _) = self.nested(|cx, argument| cx.repetition(group, argument, &mut inner));
        let path = self.new_var(VarKind::Path);
        let into = !self.bound.insert(end.var);
        self.bound.insert(path);
        let mut exports = Vec::new();
        let mut same_list = Vec::new();
        for &(inner, outer) in &group.exports {
            if self.bound.insert(outer) {
                exports.push((inner, outer));
            } else {
                // A list of edges that is already known.
                let list = self.new_var(VarKind::Edge);
                exports.push((inner, list));
                same_list.push(equal(Expr::Var(list), Expr::Var(outer)));
            }
        }
        let degree = |&(_, outer): &(VarId, VarId)| self.vars[outer.0 as usize].degree;
        let lists = !exports.iter().any(|e| degree(e) == Degree::Optional);
        state.op = self.push(Op::Repeat {
            input: state.op,
            from,
            to: end.var,
            into,
            body,
            start,
            end: last_node(&group.term),
            min: quantifier.min,
            max: quantifier.max,
            path,
            exports,
            lists,
        });
        for predicate in same_list {
            state.op = self.push(Op::Filter {
                input: state.op,
                predicate,
            });
        }
        let once = quantifier.max.is_some_and(|max| max <= 1);
        if !(inner.is_empty() || quantifier.max == Some(0)) {
            let many = !once || inner.len() > 1 || inner.iter().any(|e| e.many);
            edges.push(Edges { var: path, many });
        }
        self.conditions(
            end.var,
            end.labels.clone(),
            &end.props,
            end.filter.as_ref(),
            state,
        );
        path
    }

    /// One repetition of a quantified path, from its given first node.
    fn repetition(&mut self, group: &PathGroup, argument: OpId, edges: &mut Vec<Edges>) -> OpId {
        let mut state = Match {
            op: argument,
            pending: Vec::new(),
        };
        let start = group.term.start.var;
        self.bound.insert(start);
        let elements = self.term(&group.term, Start::Is(start), &mut state, edges);
        if let Some(var) = group.var {
            state.op = self.extend(state.op, vec![(var, Expr::Path(elements))]);
        }
        state.pending.extend(group.filter.clone());
        self.finish_match(&mut state);
        state.op
    }

    /// `(TRAIL …)`: a group with its own path mode.
    fn restricted_group(
        &mut self,
        from: VarId,
        group: &PathGroup,
        mode: PathMode,
        end: &NodePattern,
        state: &mut Match,
        edges: &mut Vec<Edges>,
    ) -> VarId {
        let plain = PathGroup {
            mode: None,
            ..group.clone()
        };
        // GQL applies the mode to each repetition, so it goes inside.
        if group.quantifier.is_some() {
            let once = PathGroup {
                quantifier: None,
                mode: Some(mode),
                exports: Vec::new(),
                ..group.clone()
            };
            let last = last_node(&group.term);
            let end_node = plain_node(last, end);
            let outer = PathGroup {
                var: None,
                filter: None,
                mode: None,
                term: PathTerm {
                    start: plain_node(group.term.start.var, end),
                    steps: vec![(PathStep::Group(Box::new(once)), end_node)],
                },
                quantifier: group.quantifier,
                exports: group.exports.clone(),
            };
            return self.group(from, &outer, end, state, edges);
        }
        let mut path = VarId(0);
        let mut own = Vec::new();
        let (body, binds) = self.nested(|cx, start| {
            let mut state = Match {
                op: start,
                pending: Vec::new(),
            };
            path = cx.group(from, &plain, end, &mut state, &mut own);
            cx.finish_match(&mut state);
            state.op
        });
        self.bound.extend(binds);
        edges.push(Edges::many(path));
        state.op = self.push(Op::SelectPaths {
            input: state.op,
            body,
            path,
            search: PathSearch::All,
            mode,
        });
        path
    }

    /// Path alternatives. Returns a variable for the path taken.
    fn branches(
        &mut self,
        from: VarId,
        terms: &[PathTerm],
        distinct: bool,
        end: &NodePattern,
        state: &mut Match,
    ) -> VarId {
        let path = self.new_var(VarKind::Path);
        let mut branches = Vec::new();
        let mut all_binds = BTreeSet::new();
        for term in terms {
            let (branch, binds) = self.nested(|cx, start| {
                let mut state = Match {
                    op: start,
                    pending: Vec::new(),
                };
                let elements = cx.term(term, Start::Is(from), &mut state, &mut Vec::new());
                cx.node(end, Start::Is(last_node(term)), &mut state);
                cx.finish_match(&mut state);
                cx.extend(state.op, vec![(path, Expr::Path(elements))])
            });
            branches.push(branch);
            all_binds.extend(binds);
        }
        self.bound.extend(all_binds);
        state.op = self.push(Op::Branch {
            input: state.op,
            branches,
            distinct,
        });
        self.flush(state);
        path
    }

    // --- Writing --------------------------------------------------------------------------

    fn new_elements(&mut self, path: &PathPattern) -> Vec<NewElement> {
        let mut out = Vec::new();
        self.new_node(&path.term.start, &mut out);
        let mut from = path.term.start.var;
        for (step, end) in &path.term.steps {
            self.new_node(end, &mut out);
            if let PathStep::Edge(edge) = step {
                let (source, target) = match edge.direction {
                    Direction::Left => (end.var, from),
                    _ => (from, end.var),
                };
                let labels = edge.labels.iter().flat_map(LabelExpr::names);
                out.push(NewElement::Edge {
                    var: edge.var,
                    labels: labels.cloned().collect(),
                    from: source,
                    to: target,
                    directed: edge.direction != Direction::Undirected,
                    props: self.props(&edge.props),
                });
                self.bound.insert(edge.var);
            }
            from = end.var;
        }
        out
    }

    fn new_node(&mut self, node: &NodePattern, out: &mut Vec<NewElement>) {
        if !self.bound.insert(node.var) {
            return;
        }
        let labels = node.labels.iter().flat_map(LabelExpr::names);
        out.push(NewElement::Node {
            var: node.var,
            labels: labels.cloned().collect(),
            props: self.props(&node.props),
        });
    }

    fn props(&mut self, props: &[(SmolStr, hir::Expr)]) -> Vec<(SmolStr, Expr)> {
        let props = props.iter().map(|(k, v)| (k.clone(), self.expr(v)));
        props.collect()
    }

    /// `p = …` over a created path.
    fn bind_path(&mut self, path: &PathPattern, op: OpId) -> OpId {
        let Some(var) = path.var else { return op };
        let mut elements = vec![Expr::Var(path.term.start.var)];
        for (step, end) in &path.term.steps {
            if let PathStep::Edge(edge) = step {
                elements.push(Expr::Var(edge.var));
            }
            elements.push(Expr::Var(end.var));
        }
        self.extend(op, vec![(var, Expr::Path(elements))])
    }

    fn merge(
        &mut self,
        path: &PathPattern,
        on_create: &[SetItem],
        on_match: &[SetItem],
        input: OpId,
    ) -> OpId {
        let (body, binds) = self.nested(|cx, start| {
            let mut state = Match {
                op: start,
                pending: Vec::new(),
            };
            let mut edges = Vec::new();
            cx.term(&path.term, Start::Free, &mut state, &mut edges);
            cx.finish_match(&mut state);
            cx.distinct_edges(&mut state, edges);
            state.op
        });
        let elements = self.new_elements(path);
        let on_create = self.set_items(on_create);
        let on_match = self.set_items(on_match);
        let op = self.push(Op::Merge {
            input,
            body,
            binds,
            elements,
            on_create,
            on_match,
        });
        self.bind_path(path, op)
    }

    // --- Expressions --------------------------------------------------------------------------

    fn exprs(&mut self, exprs: &[hir::Expr]) -> Vec<Expr> {
        exprs.iter().map(|e| self.expr(e)).collect()
    }

    fn boxed(&mut self, expr: &hir::Expr) -> Box<Expr> {
        Box::new(self.expr(expr))
    }

    fn optional(&mut self, expr: Option<&hir::Expr>) -> Option<Box<Expr>> {
        expr.map(|e| self.boxed(e))
    }

    fn expr(&mut self, expr: &hir::Expr) -> Expr {
        match &expr.kind {
            ExprKind::Error => {
                self.fail(expr.span, "the query has errors");
                Expr::Literal(Literal::Null)
            }
            ExprKind::Literal(literal) => Expr::Literal(literal.clone()),
            ExprKind::Var(var) => Expr::Var(*var),
            ExprKind::Param(name) => {
                self.params.insert(name.clone());
                Expr::Param(name.clone())
            }
            ExprKind::CaseOperand => Expr::CaseOperand,
            ExprKind::Prop(base, key) => Expr::Prop(self.boxed(base), key.clone()),
            ExprKind::Index(base, index) => Expr::Index(self.boxed(base), self.boxed(index)),
            ExprKind::Slice(base, from, to) => Expr::Slice(
                self.boxed(base),
                self.optional(from.as_deref()),
                self.optional(to.as_deref()),
            ),
            ExprKind::List(items) => Expr::List(self.exprs(items)),
            ExprKind::Path(items) => Expr::Path(self.exprs(items)),
            ExprKind::Map(entries) => Expr::Map(
                entries
                    .iter()
                    .map(|(key, value)| Field::Entry(key.clone(), self.expr(value)))
                    .collect(),
            ),
            ExprKind::MapProjection(base, items) => Expr::Map(
                items
                    .iter()
                    .map(|item| match item {
                        hir::MapItem::AllProperties => Field::All(self.expr(base)),
                        hir::MapItem::Entry(key, value) => {
                            Field::Entry(key.clone(), self.expr(value))
                        }
                    })
                    .collect(),
            ),
            ExprKind::Call {
                name,
                args,
                distinct,
            } => Expr::Call {
                name: name.clone(),
                args: self.exprs(args),
                distinct: *distinct,
            },
            ExprKind::Aggregate(aggregate) => Expr::Aggregate(Box::new(Aggregate {
                name: aggregate.name.clone(),
                args: self.exprs(&aggregate.args),
                distinct: aggregate.distinct,
            })),
            ExprKind::Binary(op, lhs, rhs) => Expr::Binary(*op, self.boxed(lhs), self.boxed(rhs)),
            ExprKind::Unary(op, operand) => Expr::Unary(*op, self.boxed(operand)),
            ExprKind::Is {
                operand,
                test,
                negated,
            } => Expr::Is {
                operand: self.boxed(operand),
                test: Box::new(test.map(&mut |e| self.expr(e))),
                negated: *negated,
            },
            ExprKind::Cast(operand, ty) => Expr::Cast(self.boxed(operand), ty.clone()),
            ExprKind::Case {
                operand,
                arms,
                otherwise,
            } => Expr::Case {
                operand: self.optional(operand.as_deref()),
                arms: arms
                    .iter()
                    .map(|(condition, value)| (self.expr(condition), self.expr(value)))
                    .collect(),
                otherwise: self.optional(otherwise.as_deref()),
            },
            ExprKind::ListComprehension {
                var,
                list,
                filter,
                value,
            } => Expr::ListComprehension {
                var: *var,
                list: self.boxed(list),
                filter: self.within([*var], |cx| cx.optional(filter.as_deref())),
                value: self.within([*var], |cx| cx.optional(value.as_deref())),
            },
            ExprKind::ListPredicate {
                kind,
                var,
                list,
                filter,
            } => Expr::ListPredicate {
                kind: *kind,
                var: *var,
                list: self.boxed(list),
                filter: self.within([*var], |cx| cx.optional(filter.as_deref())),
            },
            ExprKind::Let(items, value) => {
                let vars = items.iter().map(|item| item.var);
                self.within(vars, |cx| Expr::Let(cx.let_items(items), cx.boxed(value)))
            }
            ExprKind::PatternComprehension { pattern, value } => {
                let ((body, value), _) = self.nested(|cx, start| {
                    let body = cx.graph_pattern(pattern, start);
                    (body, cx.boxed(value))
                });
                Expr::Collect(body, value)
            }
            ExprKind::Exists(pattern) => {
                let (body, _) = self.nested(|cx, start| cx.graph_pattern(pattern, start));
                Expr::Exists(body)
            }
            ExprKind::ExistsQuery(query) => {
                let (body, _) = self.nested(|cx, start| cx.query(query, start));
                Expr::Exists(body)
            }
            ExprKind::ValueQuery(query) => {
                let (body, _) = self.nested(|cx, start| cx.query(query, start));
                if let [column] = query.columns() {
                    Expr::Scalar(body, column.var)
                } else {
                    self.fail(expr.span, "a value query returns a single column");
                    Expr::Literal(Literal::Null)
                }
            }
            ExprKind::Graph(graph) => Expr::Graph(Box::new(self.object(graph))),
            ExprKind::Table(table) => self.initializer(table, None, VarKind::Table),
        }
    }
}

struct PagePlan {
    keys: Vec<SortKey>,
    offset: Option<Expr>,
    limit: Option<Expr>,
}

impl PagePlan {
    /// Only the sort keys see rows.
    fn exprs(&self) -> impl Iterator<Item = &Expr> {
        self.keys.iter().map(|key| &key.expr)
    }

    fn exprs_mut(&mut self) -> impl Iterator<Item = &mut Expr> {
        self.keys.iter_mut().map(|key| &mut key.expr)
    }
}

/// Where the first node of a path comes from.
#[derive(Clone, Copy)]
enum Start {
    /// Anywhere, or its own variable if that is bound.
    Free,
    /// It is this node.
    Is(VarId),
}

/// A variable that holds one edge, or possibly many.
struct Edges {
    var: VarId,
    many: bool,
}

impl Edges {
    fn one(var: VarId) -> Self {
        Self { var, many: false }
    }

    fn many(var: VarId) -> Self {
        Self { var, many: true }
    }
}

fn last_node(term: &PathTerm) -> VarId {
    term.steps.last().map_or(term.start.var, |(_, end)| end.var)
}

/// A node pattern that only names a variable.
fn plain_node(var: VarId, like: &NodePattern) -> NodePattern {
    NodePattern {
        var,
        labels: None,
        props: Vec::new(),
        filter: None,
        span: like.span,
    }
}

fn typed(value: Expr, ty: Option<&TypeRef>) -> Expr {
    match ty {
        Some(ty) => Expr::Typed(Box::new(value), ty.clone()),
        None => value,
    }
}

fn equal(lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary(BinaryOp::Eq, Box::new(lhs), Box::new(rhs))
}

fn columns(query: &Query) -> Vec<Column> {
    let columns = query.columns().iter();
    columns
        .map(|c| Column {
            name: c.name.clone(),
            var: c.var,
        })
        .collect()
}

fn aggregates_rows(expr: &hir::Expr) -> bool {
    hir::visit::any_expr(
        expr,
        &mut |e| matches!(&e.kind, ExprKind::Aggregate(a) if !a.within_row),
    )
}

/// Every variable an expression mentions, not looking into nested plans.
fn variables(expr: &Expr, out: &mut BTreeSet<VarId>) {
    if let Expr::Var(var) = expr {
        out.insert(*var);
    }
    expr.for_each_child(&mut |child| variables(child, out));
}
